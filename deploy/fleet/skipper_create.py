"""`skipper-fleet create`: makes VMs with Ubuntu on a Proxmox server and adds them to the list.

The work on the Proxmox server is in deploy/proxmox/skipper-vm.sh, which this sends over SSH.
Nothing stays behind there but the VMs and the Ubuntu image, and the password of Proxmox is
only asked, never stored. A server that is linked on the page of the management VM has that
script already, and needs no password (skipper_hosts.py).
"""

import base64
import contextlib
import importlib.util
import ipaddress
import json
import re
import shlex
import socket
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

SCRIPT = Path("/usr/share/skipper/skipper-vm.sh")
PREPARE = Path("/usr/share/skipper/prepare-template.sh")
# Cores, memory (MB) and disk (GB): enough for a test. More memory or disk goes in Proxmox.
SIZES = {
    "hmi": (2, 1536, 20),  # first: what the page proposes
    "witness": (1, 1024, 15),
    "db": (2, 3072, 100),
    "conf": (2, 2048, 20),
    "hist": (2, 3072, 100),
    "mqtt": (1, 1024, 15),
    "plc-sim": (1, 1024, 15),
    "plc": (2, 1536, 20),
    "ide": (2, 3072, 20),
    "script": (2, 1536, 20),
    "dwh": (2, 2048, 40),
    "update": (2, 2048, 120),  # skipper_mirror.py
}
# Two servers of a pair never on the same Proxmox server.
SETS = [
    ("Testopstelling, eerste Proxmox-server", ["conf-1", "hist-1", "plc-1a", "plc-2a", "hmi-1"]),
    ("Testopstelling, tweede Proxmox-server", ["plc-sim", "plc-1b", "plc-2b", "ide-1"]),
]


def roles():
    """skipper_roles.py, next to this file."""
    spec = importlib.util.spec_from_file_location("skipper_roles", Path(__file__).with_name("skipper_roles.py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def role_of(name):
    """conf-1 is conf, plc-1a is plc, plc-sim is plc-sim."""
    name = roles().current(name)
    for role in sorted(SIZES, key=len, reverse=True):
        if name == role or name.startswith(role + "-"):
            return role
    return None


def parse_facts(text):
    facts = {"storage": [], "bridge": [], "name": set(), "inuse": set(), "gateway": "", "dns": ""}
    for line in text.splitlines():
        key, _, value = line.partition("=")
        if key == "storage":
            name, free = value.rsplit(" ", 1)
            facts["storage"].append((name, int(free)))
        elif key == "bridge":
            name, _, address = value.partition(" ")
            facts["bridge"].append((name, address))
        elif key in ("name", "inuse"):
            facts[key].add(value)
        elif key in ("memory", "cores"):
            facts[key] = int(value)
        else:
            facts[key] = value
    return facts


def ask(text, default=""):
    return input(f"{text} [{default}]: " if default else f"{text}: ").strip() or default


def choose(text, options):
    """Index of the choice."""
    if len(options) == 1:
        return 0
    print(text)
    for i, o in enumerate(options, 1):
        print(f"  {i}) {o}")
    while True:
        v = ask("Nummer", "1")
        if v.isdigit() and 1 <= int(v) <= len(options):
            return int(v) - 1


def addresses_from(first, count):
    start = ipaddress.IPv4Address(first)
    return [str(start + i) for i in range(count)]


def pick(fl, fleet, args):
    """Names with their sizes, from the command line or from a menu."""
    if args.names:
        names = args.names
    else:
        i = choose("Wat wil je maken?", [f"{t}: {', '.join(n)}" for t, n in SETS] + ["Zelf kiezen"])
        if i < len(SETS):
            there = {roles().current(n) for n in fleet["vms"]}
            names = [n for n in SETS[i][1] if n not in there]
            if not names:
                raise fl.Failed("die VM's staan allemaal al in de lijst")
        else:
            print("Het begin van een naam bepaalt de functie: " + ", ".join(SIZES))
            names = ask("Namen, met spaties ertussen, bijvoorbeeld plc-3a hmi-2").split()
    vms = {}
    for n in names:
        role = role_of(n)
        if role is None:
            raise fl.Failed(f"{n}: begin de naam met de functie: {', '.join(SIZES)}")
        vms[n] = [role, *(own or usual for own, usual in zip((args.cores, args.memory, args.disk), SIZES[role]))]
    if not vms:
        raise fl.Failed("geen namen gegeven")
    return vms


def shorten(stream, out):
    """Passes on what Proxmox says, but of its hundred lines `transferred ...` only each quarter."""

    def give(text):
        out.write(text)
        out.flush()

    line, quarter = b"", 1
    while c := stream.read(1):
        line += c
        # Anything else goes on at once: it may be a bar that rewrites its own line.
        if b"transferred "[: len(line)] != line[:12]:
            give(line)
            line = b""
            while c not in (b"", b"\n", b"\r"):
                c = stream.read(1)
                give(c)
        elif c == b"\n":
            done = re.search(rb"\((\d+)", line)
            if not done or int(done[1]) >= 25 * quarter:
                give(line)
                quarter = int(done[1]) // 25 + 1 if done else quarter
            line = b""
    give(line)


def run_short(command, data):
    p = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    talk = threading.Thread(target=shorten, args=(p.stderr, sys.stderr.buffer))
    talk.start()
    # Both are small; what is long goes to stderr.
    with contextlib.suppress(BrokenPipeError), p.stdin:
        p.stdin.write(data.encode())
    with p.stdout, p.stderr:
        out = p.stdout.read().decode()
        code = p.wait()
        talk.join()
    return subprocess.CompletedProcess(command, code, out)


class Proxmox:
    """One SSH connection to root on a Proxmox server; the password is asked once."""

    def __init__(self, fl, address, directory):
        self.fl, self.address = fl, address
        self.options = [
            *fl.ssh_options(), "-o", "ControlMaster=auto", "-o", f"ControlPath={directory}/c", "-o", "ControlPersist=yes",
            f"root@{address}",
        ]  # fmt: skip
        self.script = SCRIPT.read_text()
        if u := fl.part("skipper_updates").for_node():
            self.script = f"SKIPPER_UPDATES={shlex.quote(u['address'])}\nSKIPPER_UPDATES_CA={shlex.quote(u['ca'])}\n{self.script}"

    def __enter__(self):
        return self

    def __exit__(self, *_):
        subprocess.run(["ssh", "-O", "exit", *self.options], capture_output=True)

    def run(self, *args, data=""):
        command = " ".join(shlex.quote(a) for a in ("bash", "-c", self.script, "skipper-vm", *args))
        r = run_short(["ssh", *self.options, command], data)
        if r.returncode == 255:
            raise self.fl.Failed(f"kan niet inloggen op {self.address} als root; klopt het adres van Proxmox?")
        if r.returncode:
            raise self.fl.Failed(f"mislukt op Proxmox-server {self.address}; zie de melding hierboven")
        return r.stdout


class Linked(Proxmox):
    """A server that is linked on the page: the script is there, and is all that may be started."""

    def __init__(self, fl, address):
        self.fl, self.address = fl, address

    def __exit__(self, *_):
        pass

    def run(self, *args, data=""):
        hosts = self.fl.part("skipper_hosts")
        if args[0] == "make" and (error := hosts.use_updates(self.address, self.fl.part("skipper_updates").for_node())):
            raise self.fl.Failed(f"Proxmox-server {self.address} en de updateserver: {error}")
        command = hosts.command(self.address, *args)
        r = run_short(command, data)
        if r.returncode:
            raise self.fl.Failed(f"mislukt op Proxmox-server {self.address}; zie de melding hierboven")
        return r.stdout


def server(fl, address, directory):
    return Linked(fl, address) if address in fl.part("skipper_hosts").linked() else Proxmox(fl, address, directory)


def own_address(host):
    """The address of this VM on the way to the Proxmox server; sends nothing."""
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as s:
        s.connect((host, 22))
        return s.getsockname()[0]


def next_address(fleet, own):
    """After the highest one in the list, counting this VM."""
    return str(max(ipaddress.IPv4Address(a) for a in [own, *(vm["address"] for vm in fleet["vms"].values())]) + 1)


def warnings(fleet, host, vms, facts, storage):
    out = []
    memory = sum(v[2] for v in vms.values())
    if memory > facts["memory"]:
        out.append(f"samen {memory} MB geheugen, en er is nu {facts['memory']} MB vrij")
    disk = sum(v[3] for v in vms.values())
    if disk > storage[1]:
        out.append(f"de schijven kunnen samen {disk} GB worden, en {storage[0]} heeft {storage[1]} GB vrij")
    here = set(vms) | {n for n, vm in fleet["vms"].items() if vm.get("host") == host}
    for n in sorted(here):
        if role_of(n) in ("plc", "script", "conf", "hist", "db") and n.endswith("a") and n[:-1] + "b" in here:
            out.append(f"{n} en {n[:-1]}b staan dan op dezelfde Proxmox-server en vallen samen uit")
        if role_of(n) == "witness" and (votes := [x for x in sorted(here) if role_of(x) in ("conf", "db")]):
            out.append(f"{n} en {votes[0]} staan dan op dezelfde Proxmox-server; valt die uit, dan stopt het lezen van de PLC's")
    return out


def create(fl, fleet, args):
    host = fl.valid_address(args.host or ask("Adres van de Proxmox-server"))
    vms = pick(fl, fleet, args)
    mirror = fl.part("skipper_mirror")
    update = any(role == mirror.ROLE for role, *_ in vms.values())
    if update:
        mirror.check_new(fl, vms)
    first = fl.valid_address(args.first or ask(
        f"Eerste vrije adres voor de VM's (er zijn er {len(vms)} op een rij nodig)", next_address({"vms": mirror.with_it(fleet["vms"])}, own_address(host))))  # fmt: skip
    where = dict(zip(vms, addresses_from(first, len(vms))))
    for n, (role, *_) in vms.items():
        fl.check_new(fleet, n, role, where[n])
    # The path of the control socket has to be short.
    with tempfile.TemporaryDirectory(prefix="fvm", dir="/run") as d, server(fl, host, d) as pve:
        if type(pve) is Proxmox:
            print(f"Inloggen op Proxmox-server {host} als root:", flush=True)
        facts = parse_facts(pve.run("facts", *where.values()))
        plan = settle(fl, facts, where, args)
        if args.plan:
            print(json.dumps(for_page(fl, fleet, host, vms, facts, where, plan)))
            return
        show(fleet, host, vms, facts, where, plan)
        if not args.yes and ask("Typ ja om deze VM's te maken").lower() != "ja":
            raise fl.Failed("niets gedaan")
        key = Path(f"{fl.KEY}.pub").read_text()
        for n, (role, cores, memory, disk) in vms.items():
            fl.say(n)
            pve.run("make", n, str(cores), str(memory), str(disk), f"{where[n]}/{plan['prefix']}", plan["gateway"],
                    plan["dns"], plan["storage"][0], plan["bridge"], fl.USER, data=key)  # fmt: skip
            if update:
                mirror.save({"name": n, "address": where[n], "host": host})
                fl.forget_key(where[n])
                break
            # In the list at once: when something goes wrong later, the VM is there.
            fleet["vms"][n] = {"role": role, "address": where[n], "host": host, "fresh": True}
            fl.save(fleet)
            fl.forget_key(where[n])
    if update:
        mirror.setup(fl)
        return
    finish(fl, fleet)
    fl.say("Klaar")
    print("Nog VM's op een andere Proxmox-server? Geef dan opnieuw: sudo skipper-fleet create")
    print("Staat alles er? Richt ze dan in met: sudo skipper-fleet apply")


def for_page(fl, fleet, host, vms, facts, where, plan):
    """The plan as the page shows it, before anything is made."""
    after = {**fleet, "vms": {**fleet["vms"], **{n: {"role": v[0], "address": where[n]} for n, v in vms.items()}}}
    incomplete = None
    try:
        if role_of(next(iter(vms))) != "update":  # that one is not in the list
            fl.check_list(after)
    except fl.Failed as e:
        incomplete = str(e)
    return {"storage": plan["storage"][0], "bridge": plan["bridge"], "gateway": plan["gateway"], "dns": plan["dns"],
            "warnings": warnings(fleet, host, vms, facts, plan["storage"]), "incomplete": incomplete}  # fmt: skip


def given(fl, options, name, what):
    """The one that was chosen on the page."""
    found = next((o for o in options if o[0] == name), None)
    if not found:
        raise fl.Failed(f"{what} {name} is er niet op deze Proxmox-server")
    return found


def settle(fl, facts, where, args=None):
    """Storage and network on this Proxmox server."""
    if facts["inuse"]:
        raise fl.Failed(f"al in gebruik: {', '.join(sorted(facts['inuse']))}; kies een ander eerste adres")
    if clash := facts["name"] & set(where):
        raise fl.Failed(f"op Proxmox bestaat al een VM met deze naam: {', '.join(sorted(clash))}")
    if not facts["storage"] or not facts["bridge"]:
        raise fl.Failed("Proxmox heeft geen opslag voor VM-schijven of geen netwerkbrug (vmbr0)")
    storages = facts["storage"]
    storage = given(fl, storages, args.storage, "opslag") if args and args.storage else storages[choose("Op welke opslag?", [f"{s} ({free} GB vrij)" for s, free in storages])]
    bridge, own = given(fl, facts["bridge"], args.bridge, "netwerk") if args and args.bridge else facts["bridge"][
        choose("Op welk netwerk?", [" ".join(b).strip() for b in facts["bridge"]])
    ]
    prefix = own.partition("/")[2] or "24"
    gateway = facts["gateway"]
    network = ipaddress.IPv4Network(f"{own or gateway + '/24'}", strict=False) if own or gateway else None
    if not gateway or network is None or ipaddress.IPv4Address(gateway) not in network:
        if args and args.yes:
            raise fl.Failed(f"het netwerk {bridge} heeft op deze server geen router; maak de VM met: sudo skipper-fleet create")
        gateway = fl.valid_address(ask("Adres van je router"))
    outside = [a for a in where.values() if network and ipaddress.IPv4Address(a) not in network]
    if outside:
        raise fl.Failed(f"{', '.join(outside)} hoort niet bij het netwerk van {bridge} ({network})")
    return {"storage": storage, "bridge": bridge, "prefix": prefix, "gateway": gateway, "dns": facts["dns"] or gateway}


def show(fleet, host, vms, facts, where, plan):
    print(f"\nNieuw op Proxmox-server {host}, opslag {plan['storage'][0]}, netwerk {plan['bridge']},"
          f" router {plan['gateway']}, DNS {plan['dns']}:\n")  # fmt: skip
    for n, (_, cores, memory, disk) in vms.items():
        print(f"  {n:10} {where[n]:15} {cores} cores  {memory:5} MB  {disk:4} GB")
    print("\nBestaande VM's blijven zoals ze zijn.")
    for w in warnings(fleet, host, vms, facts, plan["storage"]):
        print(f"LET OP: {w}")


def finish(fl, fleet):
    """What still has to be done on new VMs. Also after an interruption, by `apply`."""
    fl.say("Ubuntu start en werkt zichzelf bij (een paar minuten)")
    key = Path(f"{fl.KEY}.pub").read_text().strip()
    for n, vm in fleet["vms"].items():
        if vm.get("fresh"):
            prepare(fl, n, vm["address"], key)
            del vm["fresh"]
            fl.save(fleet)
            print(f"{n} is klaar", flush=True)


def prepare_script(fl):
    """With an update server the new VM has to know that one before it installs anything."""
    text = PREPARE.read_text()
    settings = fl.part("skipper_updates").for_node()
    if not settings:
        return text
    pack = lambda b: base64.b64encode(b).decode()  # noqa: E731
    script, settings = pack((fl.SHARE / "skipper_updates.py").read_bytes()), pack(json.dumps(settings).encode())
    return (f"base64 -d <<< {settings} | python3 -I -c \"$(base64 -d <<< {script})\" apply || exit 1\n{text}")


def prepare(fl, name, address, key, again="apply"):
    """Wait until Ubuntu is there, then close it for everything but this VM."""
    end = time.monotonic() + 900
    while fl.remote(address, "true", quiet=True, check=False).returncode:
        if time.monotonic() > end:
            raise fl.Failed(f"{name} antwoordt niet op {address}; kijk in Proxmox bij Console wat er staat")
        time.sleep(3)
    fl.remote(address, "cloud-init status --wait", quiet=True, check=False)
    command = f"bash -s -- {shlex.quote(key)}" + ' "${SSH_CLIENT%% *}" vm'
    r = fl.remote(address, command, data=prepare_script(fl).encode(), quiet=True, check=False)
    if r.returncode:
        print((r.stdout + r.stderr).decode(errors="replace")[-3000:])
        raise fl.Failed(f"{name} is nog niet klaar; los de melding hierboven op en geef: sudo skipper-fleet {again}")
