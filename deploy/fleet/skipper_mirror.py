"""The update server that the management VM made itself, and the test of any update server.
See docs/updateserver.md.

It is not in the list of VMs: it runs no Skipper, stands in another network, and `apply`,
`update` and `os-update` have nothing to do there.
"""

import datetime
import json
import shlex
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

FILE = Path("/etc/skipper-fleet/update-server.json")  # name, address, host; `code` once it works
ROLE = "update"
# Older than this and the copy of Skipper is no longer kept up; it looks every quarter.
OLD = 3 * 3600

# One small file of everything that the VMs get there.
PARTS = [
    ("Skipper", "skipper.git/info/refs"),
    ("Ubuntu-updates", "ubuntu/dists/noble-updates/InRelease"),
    ("Beveiligingsupdates van Ubuntu", "ubuntu-security/dists/noble-security/InRelease"),
    ("TimescaleDB", "timescale/ubuntu/dists/noble/InRelease"),
    ("Rust", "rust/dist/channel-rust-stable.toml.sha256"),
    ("Bibliotheken om te bouwen", "crates/index/se/rd/serde"),
    ("Ubuntu voor een nieuwe VM", "images/noble/SHA256SUMS"),
]

SETUP = r"""
set -euo pipefail
exec >&2
export GIT_TERMINAL_PROMPT=0
home="$(getent passwd skipper-fleet | cut -d: -f6)"
owner() { sudo -u skipper-fleet -H "$@"; }
command -v git >/dev/null || DEBIAN_FRONTEND=noninteractive apt-get -q -y -o DPkg::Lock::Timeout=300 install git
if [ -n "$key" ]; then
    printf '%s\n' "$key" | owner sh -c 'umask 077; cat > ~/.ssh/skipper_deploy'
    printf 'Host github.com\n    IdentityFile ~/.ssh/skipper_deploy\n    StrictHostKeyChecking accept-new\n' | owner sh -c 'umask 077; cat > ~/.ssh/config'
fi
cd "$home"
[ -d Skipper ] || owner git clone -q "$origin" Skipper
owner git -C Skipper remote set-url origin "$origin"
owner git -C Skipper pull -q --ff-only
Skipper/deploy/setup-update-server.sh "$address" | sed '/^Heb je al een beheer-VM/,$d'
"""


def made():
    try:
        return json.loads(FILE.read_text())
    except (OSError, ValueError):
        return None


def save(server):
    tmp = FILE.with_suffix(".new")
    tmp.touch(mode=0o600)
    tmp.write_text(json.dumps(server, indent=2) + "\n")
    tmp.replace(FILE)


def with_it(vms):
    """The VMs of the list and the update server, for a name or address that is still free."""
    m = made()
    return {**vms, m["name"]: {"role": ROLE, "address": m["address"], "host": m["host"]}} if m else vms


def check_new(fl, names):
    if len(names) > 1:
        raise fl.Failed("maak de updateserver apart, zonder andere VM's erbij")
    if fl.part("skipper_updates").current():
        raise fl.Failed("deze VM gebruikt al een updateserver; ga eerst terug met: sudo skipper-fleet update-server internet")


def source(fl):
    """(where Skipper comes from, the key to read it when the repository is private)"""
    page = fl.part("skipper_manage")
    s = page.read(page.SOURCE)
    if not s:
        raise fl.Failed("geef op deze VM eerst: sudo deploy/setup-beheer.sh")
    origin = (fl.part("skipper_updates").current() or {}).get("origin")
    if not origin:
        origin = page.as_owner(s["user"], "git", "-C", s["repo"], "remote", "get-url", "origin").stdout.strip()
    key = page.as_owner(s["user"], "sh", "-c", "cat ~/.ssh/skipper_deploy").stdout.strip() if origin.startswith("git@") else ""
    return origin, key


def setup(fl):
    """Makes the VM the update server, or brings it up to date. Safe to repeat."""
    server = made()
    if not server:
        raise fl.Failed("deze VM heeft geen updateserver gemaakt; zie docs/updateserver.md")
    origin, key = source(fl)
    if "code" not in server:
        fl.say("Ubuntu start en werkt zichzelf bij (een paar minuten)")
        fl.creator().prepare(fl, server["name"], server["address"], Path(f"{fl.KEY}.pub").read_text().strip(), again="update-server setup")
    values = {"origin": origin, "key": key, "address": server["address"]}
    script = "".join(f"{k}={shlex.quote(v)}\n" for k, v in values.items()) + SETUP
    fl.remote(server["address"], "bash -s", data=script.encode())
    ca = fl.remote(server["address"], "cat /etc/skipper-update-server/ca.pem").stdout.decode()
    save({**server, "code": fl.part("skipper_updates").code(ca)})
    fl.say(f"{server['name']} is klaar")
    print(f"Koppelen: sudo skipper-fleet update-server {server['address']} en daarna: sudo skipper-fleet apply")


def one_part(updates, s, path):
    """What is wrong with one part, or None."""
    try:
        body, headers = updates.fetch(s["address"], path, s["ca"], timeout=60)
    except (OSError, ValueError) as e:
        return str(getattr(e, "reason", e))
    if not body:
        return "leeg antwoord"
    # The update server still has it, but could not ask whether there is something newer.
    return "alleen nog uit de voorraad; hij krijgt geen antwoord van internet" if headers.get("X-Skipper-Cache") == "STALE" else None


def github(status):
    try:
        age = datetime.datetime.now().timestamp() - datetime.datetime.fromisoformat(status["at"]).timestamp()
    except (TypeError, KeyError, ValueError):
        return "nog nooit gelukt"
    return f"voor het laatst gelukt op {status['at'][:16].replace('T', ' ')}" if age > OLD or not status.get("ok") else None


def one_vm(fl, address, s):
    r = fl.remote(address, "python3 -I /usr/share/skipper/skipper_updates.py check", quiet=True, check=False)
    if r.returncode == 255:
        return "niet bereikbaar"
    try:
        found = json.loads(r.stdout)
    except ValueError:
        return "heeft nog een oude versie van Skipper; werk die eerst bij"
    if found["address"] != s["address"]:
        return "haalt zijn updates nog ergens anders; geef: sudo skipper-fleet apply"
    if found["error"]:
        return f"kan de updateserver niet bereiken ({found['error']}); laat de firewall poort 443 toe?"
    return f"heeft ook een eigen pakketbron: {', '.join(found['strangers'])}" if found["strangers"] else None


def check(fl, fleet):
    """Gets something of everything through the update server, and asks every VM to reach it."""
    updates, hosts = fl.part("skipper_updates"), fl.part("skipper_hosts")
    s = updates.current()
    if not s:
        raise fl.Failed("deze VM gebruikt geen updateserver")
    bad = 0

    def show(name, error):
        nonlocal bad
        bad += error is not None
        print(f"  {'✕' if error else '✓'} {name}{': ' + error if error else ''}", flush=True)

    fl.say(f"Updateserver {s['address']}")
    show("Verbinding met GitHub", github(updates.mirror()))
    with ThreadPoolExecutor(8) as pool:
        for (name, _), error in zip(PARTS, pool.map(lambda p: one_part(updates, s, p[1]), PARTS)):
            show(name, error)
        if fleet["vms"]:
            fl.say("VM's")
            for name, error in zip(fleet["vms"], pool.map(lambda v: one_vm(fl, v["address"], s), fleet["vms"].values())):
                show(name, error)
        if linked := hosts.linked():
            fl.say("Proxmox-servers")
            for h, error in zip(linked.values(), pool.map(lambda a: hosts.use_updates(a, s), linked)):
                show(h["node"], error)
    if bad:
        raise fl.Failed("niet alles werkt; zie de regels met ✕ hierboven")
    fl.say("Alles werkt")
