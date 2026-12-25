"""An MQTT broker (Mosquitto) on a VM of its own. Part of `skipper-fleet`, which keeps the
accounts, and of `skipper-node`, which sets up the broker. See docs/mqtt-broker.md.

Everything here is made again from the list on the management VM, so a new broker needs no
backup: the devices and Skipper send their values again.
"""

import base64
import hashlib
import os
import pwd
import re
import secrets
import socket
import ssl
import struct
import time
import tomllib
from pathlib import Path

PORT, PLAIN_PORT = 8883, 1883
CONF = Path("/etc/mosquitto/conf.d/skipper.conf")
PASSWORDS = Path("/etc/mosquitto/skipper.passwd")
RIGHTS = Path("/etc/mosquitto/skipper.acl")

# Made by themselves: Skipper publishes with the first one, an engineer types the second one for
# a device "MQTT (receive)", and the agent on the broker reads its figures with the third one.
PUBLISH, RECEIVE, MONITOR = "skipper", "skipper-in", "skipper-monitor"
OWN = {
    PUBLISH: {"read": ["#"], "write": ["#"]},
    RECEIVE: {"read": ["#"], "write": []},
    MONITOR: {"read": ["$SYS/#"], "write": []},
}


# --- on the broker ----------------------------------------------------------------


def hashed(name, password):
    """As mosquitto_passwd makes it, but the same every time, so that nothing changes when
    nothing changed. The passwords are random, so the salt need not be."""
    salt = hashlib.sha256(f"{name}:{password}".encode()).digest()[:12]
    digest = hashlib.pbkdf2_hmac("sha512", password.encode(), salt, 101)
    return "$7$101$" + "$".join(base64.b64encode(x).decode() for x in (salt, digest))


def files(node, s):
    """What belongs on the broker: path -> text."""
    accounts, tls = s["mqtt"]["accounts"], node.tls()
    rights = []
    for a in accounts:
        rights += [f"user {a['name']}", *[f"topic read {t}" for t in a["read"]], *[f"topic write {t}" for t in a["write"]], ""]
    plain = f"listener {PLAIN_PORT}" + ("" if s["mqtt"]["plain"] else " 127.0.0.1")
    conf = f"""# {node.MARK}: change it on the management VM.
per_listener_settings false
allow_anonymous false
password_file {PASSWORDS}
acl_file {RIGHTS}

listener {PORT}
certfile {tls.CERT}
keyfile {tls.key_of("mosquitto")}
tls_version tlsv1.2

# Not encrypted. Only for this VM itself, unless it was opened for devices that cannot do better.
{plain}

# For the page Logs of Skipper.
log_dest syslog

# What one client can ask for. A camera may send a picture.
max_queued_messages 10000
message_size_limit 33554432
persistent_client_expiration 14d
"""
    return {
        PASSWORDS: "".join(f"{a['name']}:{hashed(a['name'], a['password'])}\n" for a in accounts),
        RIGHTS: "\n".join(rights),
        CONF: conf,
    }


def same(path, text):
    return path.exists() and path.read_text() == text


def needs_apply(node, s):
    return not all(same(p, t) for p, t in files(node, s).items())


def apply(node, s):
    if not node.tls().offers(s):
        raise node.Failed("the broker needs a certificate; first run: sudo skipper-fleet update")
    if not Path("/usr/sbin/mosquitto").exists():
        node.apt("install", "mosquitto")
    user = pwd.getpwnam("mosquitto")
    changed = node.tls().install(s, "mosquitto")
    restart = False
    for path, text in files(node, s).items():
        # Mosquitto reads them again as its own user.
        new = node.tls().put(path, text, 0o600, user.pw_uid, user.pw_gid)
        changed |= new
        restart |= new and path == CONF
    node.run("systemctl", "enable", "-q", "mosquitto")
    if restart or node.output("systemctl", "is-active", "mosquitto") != "active":
        node.run("systemctl", "restart", "mosquitto")
    elif changed:
        # Nobody who may stay is disconnected by this.
        node.run("systemctl", "reload", "mosquitto")
    node.check(s)
    try_login(node, s)


def login(address, port, name, password, context=None, timeout=5):
    """The answer of the broker to one login: 0 is welcome."""
    text = lambda t: struct.pack("!H", len(t.encode())) + t.encode()  # noqa: E731
    body = text("MQTT") + bytes([4, 0xC2, 0, 10]) + text("skipper-check") + text(name) + text(password)
    if len(body) > 127:
        raise ValueError("name or password too long")
    with socket.create_connection((address, port), timeout) as plain:
        s = context.wrap_socket(plain, server_hostname=address) if context else plain
        with s:
            s.sendall(bytes([0x10, len(body)]) + body)
            answer = s.recv(4)
            s.sendall(b"\xe0\x00")
    if len(answer) < 4 or answer[0] != 0x20:
        raise OSError("no answer of an MQTT broker")
    return answer[3]


def try_login(node, s, wait=15):
    """Mosquitto also runs with a certificate or a list that nobody can use."""
    context = ssl.create_default_context(cafile=str(node.tls().CA))
    monitor = next(a for a in s["mqtt"]["accounts"] if a["name"] == MONITOR)
    end = time.monotonic() + wait
    while True:
        try:
            code = login("127.0.0.1", PORT, monitor["name"], monitor["password"], context)
            if code == 0:
                return
            why = f"login refused ({code})"
        except (OSError, ValueError) as e:
            why = str(e)
        if time.monotonic() > end:
            raise node.Failed(f"the broker does not let anybody in: {why}")
        time.sleep(1)


def agent_toml(s):
    """For the agent on the broker: where to read the load."""
    if s["role"] != "mqtt":
        return ""
    monitor = next(a for a in s["mqtt"]["accounts"] if a["name"] == MONITOR)
    return f'broker = {{ address = "127.0.0.1:{PLAIN_PORT}", user = "{MONITOR}", password = "{monitor["password"]}" }}\n'


# --- on the servers that publish ------------------------------------------------------


def runtime_env(s):
    m = s.get("mqtt") or {}
    return f"SKIPPER_MQTT_PASSWORD={m['password']}\n" if "password" in m else ""


def runtime_toml(s, ca):
    """The connection to the broker. Own settings on the management VM win."""
    m = s.get("mqtt") or {}
    try:
        own = tomllib.loads(s.get("extra", ""))
    except tomllib.TOMLDecodeError:
        return ""  # the runtime says what is wrong with it
    if "password" not in m or "mqtt" in own:
        return ""
    return (f'\n[mqtt]\nhost = "{m["host"]}"\nport = {PORT}\nusername = "{PUBLISH}"\n'
            f'password = "${{SKIPPER_MQTT_PASSWORD}}"\nca_file = "{ca}"\n')  # fmt: skip


# --- on the management VM ---------------------------------------------------------------


def ensure(fleet):
    """The accounts of Skipper itself; whether something was added."""
    if not any(vm["role"] == "mqtt" for vm in fleet["vms"].values()):
        return False
    accounts = fleet.setdefault("mqtt", {"accounts": [], "plain": False})["accounts"]
    there = {a["name"] for a in accounts}
    accounts += [{"name": n, "password": secrets.token_hex(16), **r} for n, r in OWN.items() if n not in there]
    return there != {a["name"] for a in accounts}


def for_node(fleet, role):
    broker = next((vm["address"] for vm in fleet["vms"].values() if vm["role"] == "mqtt"), None)
    if not broker or "mqtt" not in fleet:
        return {}
    if role == "mqtt":
        return {"mqtt": fleet["mqtt"]}
    if role in ("plc", "scherm", "ide"):
        password = next(a["password"] for a in fleet["mqtt"]["accounts"] if a["name"] == PUBLISH)
        return {"mqtt": {"host": broker, "password": password}}
    return {}


def topic(tool, text, write):
    """A topic, with the wildcards of MQTT where they are allowed."""
    levels = text.split("/")
    good = text and len(text) <= 200 and not re.search(r"[\x00-\x1f\x7f]", text) and text == text.strip()
    good = good and all(x in ("#", "+") or not re.search(r"[#+]", x) for x in levels) and "#" not in levels[:-1]
    if not good:
        raise tool.Failed(f"geen geldig topic: {text!r}; bijvoorbeeld hal1/sensor3 of hal1/#")
    if text.startswith("$"):
        raise tool.Failed("topics die met $ beginnen, zijn van de broker zelf")
    if write and levels[0] in ("#", "+"):
        raise tool.Failed("een account dat overal mag schrijven, kan ook de waarden van Skipper vervangen; begin met een vaste naam, zoals hal1/#")
    return text


def push(tool, fleet):
    """Only the broker, and only the accounts: nobody else is disconnected."""
    (name,) = tool.by_role(fleet, "mqtt")
    if tool.status(fleet["vms"][name]).get("role") != "mqtt":
        raise tool.Failed(f"{name} is nog niet ingericht of niet bereikbaar. Geef eerst: sudo skipper-fleet apply")
    tool.remote(tool.address_of(fleet, name), "skipper-node apply", data=tool.json.dumps(tool.node_settings(fleet, name)).encode())


def arguments(parser):
    parser.add_argument("action", choices=["list", "add", "show", "password", "remove", "unencrypted"])
    parser.add_argument("name", nargs="?")
    parser.add_argument("--read", nargs="+", action="extend", default=[], metavar="topic")
    parser.add_argument("--write", nargs="+", action="extend", default=[], metavar="topic")


def command(tool, args):
    fleet = tool.load()
    if not tool.by_role(fleet, "mqtt"):
        raise tool.Failed("er is nog geen MQTT-broker; maak een VM met de rol mqtt, bijvoorbeeld mqtt-1, en geef daarna: sudo skipper-fleet apply")
    ensure(fleet)
    accounts = fleet["mqtt"]["accounts"]
    if args.action == "list":
        for a in accounts:
            print(f"{a['name']:20} leest: {', '.join(a['read']) or '-'}   schrijft: {', '.join(a['write']) or '-'}")
        print("\nOnversleuteld verbinden op poort 1883: " + ("aan" if fleet["mqtt"]["plain"] else "uit"))
        return
    if args.action == "unencrypted":
        if args.name not in ("on", "off"):
            raise tool.Failed("geef on of off: sudo skipper-fleet mqtt unencrypted on")
        fleet["mqtt"]["plain"] = args.name == "on"
        push(tool, fleet)
        tool.save(fleet)
        print("Apparaten kunnen nu ook zonder TLS verbinden, op poort 1883. Hun wachtwoord en waarden zijn dan leesbaar op het netwerk."
              if args.name == "on" else "Verbinden kan alleen nog versleuteld, op poort 8883.")  # fmt: skip
        return
    if not args.name:
        raise tool.Failed(f"geef een naam: sudo skipper-fleet mqtt {args.action} <naam>")
    found = next((a for a in accounts if a["name"] == args.name), None)
    if args.action == "add":
        if not re.fullmatch(r"[a-z][a-z0-9-]{0,30}", args.name):
            raise tool.Failed("gebruik in een naam alleen kleine letters, cijfers en streepjes")
        if found:
            raise tool.Failed(f"{args.name} bestaat al; haal hem eerst weg met: sudo skipper-fleet mqtt remove {args.name}")
        if not args.read and not args.write:
            raise tool.Failed("geef aan wat dit account mag: --read voor wie waarden leest, --write voor een sensor of camera die ze stuurt")
        found = {"name": args.name, "password": secrets.token_hex(16),
                 "read": [topic(tool, t, False) for t in args.read], "write": [topic(tool, t, True) for t in args.write]}  # fmt: skip
        accounts.append(found)
    elif not found:
        raise tool.Failed(f"{args.name} staat niet in de lijst; kijk met: sudo skipper-fleet mqtt list")
    elif args.action in ("remove", "password") and args.name in (PUBLISH, MONITOR) or args.action == "remove" and args.name in OWN:
        raise tool.Failed(f"{args.name} is van Skipper zelf en blijft zoals het is")
    if args.action == "remove":
        accounts.remove(found)
    if args.action == "password":
        found["password"] = secrets.token_hex(16)
    if args.action != "show":
        # Saved only when the broker took it, so that a mistake can simply be tried again.
        push(tool, fleet)
        tool.save(fleet)
        print("klaar\n")
    if args.action != "remove":
        show(tool, fleet, found)


def show(tool, fleet, a):
    print(f"MQTT-account {a['name']}:\n\n  Broker      {tool.host_of(fleet, 'mqtt')}\n  Poort       {PORT}, versleuteld (TLS)")
    if fleet["mqtt"]["plain"]:
        print(f"              {PLAIN_PORT}, onversleuteld")
    print(f"  Gebruiker   {a['name']}\n  Wachtwoord  {a['password']}\n  Leest       {', '.join(a['read']) or '-'}\n  Schrijft    {', '.join(a['write']) or '-'}\n")
    ca = tool.TLS / "ca.crt"
    if ca.exists():
        print(f"Certificaat van de CA, voor het apparaat dat verbindt:\n\n{ca.read_text().strip()}")
