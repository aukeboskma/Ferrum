"""The Proxmox servers on the page of the management VM: how busy they are, what is wrong,
and making a VM there.

Linking a server asks for the password of root once and does not keep it. What stays is a key
of its own that can only start deploy/proxmox/skipper-host.sh there. In a cluster the other
servers are linked along, when they have the same password.
"""

import base64
import hashlib
import json
import os
import re
import shlex
import subprocess
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ETC = Path("/etc/skipper-fleet")
LIST = ETC / "proxmox.json"
KEY = ETC / "proxmox_ed25519"
SHARE = Path("/usr/share/skipper")
DISKS_EVERY = 600


class Failed(Exception):
    """`code` for the page, `detail` for who wants to know more."""

    def __init__(self, code, detail=""):
        super().__init__(f"{code}: {detail}" if detail else code)
        self.code, self.detail = code, detail


def linked():
    try:
        return json.loads(LIST.read_text())
    except (OSError, ValueError):
        return {}


def save(hosts):
    tmp = LIST.with_suffix(".new")
    tmp.touch(mode=0o600)
    tmp.write_text(json.dumps(hosts, indent=2) + "\n")
    tmp.replace(LIST)


def options():
    return ["-o", f"UserKnownHostsFile={ETC}/known_hosts", "-o", "StrictHostKeyChecking=accept-new", "-o", "ConnectTimeout=6",
            "-o", "ServerAliveInterval=10", "-o", "ServerAliveCountMax=6"]  # fmt: skip


def command(address, *args):
    """ssh with the key of the page: all it can do there is start skipper-host."""
    return ["ssh", "-i", str(KEY), "-o", "IdentitiesOnly=yes", "-o", "BatchMode=yes", *options(), f"root@{address}", " ".join(args)]


def use_updates(address, server):
    """Where this Proxmox server gets the Ubuntu for a new VM: the update server, or the internet
    without one. What went wrong, or None."""
    args = ("updates", server["address"] if server else "internet")
    try:
        r = subprocess.run(command(address, *args), input=server["ca"] if server else "", text=True, capture_output=True, timeout=60)
    except subprocess.TimeoutExpired:
        return "niet bereikbaar"
    if r.returncode and "dit mag de beheer-VM hier niet" in r.stderr:
        # Linked before this existed; without an update server nothing is different then.
        return "heeft nog het vorige script; kies op de beheerpagina Opnieuw koppelen" if server else None
    return r.stderr.strip().removeprefix("FOUT: ")[-300:] or "mislukt" if r.returncode else None


def scripts():
    return {"vm": (SHARE / "skipper-vm.sh").read_text(), "host": (SHARE / "skipper-host.sh").read_text()}


def version():
    return hashlib.sha256("".join(scripts().values()).encode()).hexdigest()[:12]


INSTALL = r"""
set -euo pipefail
[ "$(id -u)" = 0 ] && command -v pvesh >/dev/null || { echo NO-PROXMOX; exit 0; }
dir=/usr/local/lib/skipper keys=/root/.ssh/authorized_keys from="${SSH_CLIENT%% *}"
install -d -m 755 "$dir"
base64 -d <<< "$vm" > "$dir/skipper-vm.sh"
base64 -d <<< "$host" > /usr/local/sbin/skipper-host
chmod 755 /usr/local/sbin/skipper-host
echo "$version" > "$dir/version"
echo "$key" > "$dir/key"
install -d -m 700 /root/.ssh
# In a cluster this is a link to a file that all servers share: write in it, keep the link.
rest="$(grep -vF "$key" "$keys" 2>/dev/null || true)"
{ [ -z "$rest" ] || printf '%s\n' "$rest"; echo "from=\"$from\",restrict,command=\"/usr/local/sbin/skipper-host\" $key skipper-beheer"; } > "$dir/keys"
cat "$dir/keys" > "$keys"
rm "$dir/keys"
echo "NODE $(hostname -s)"
cat /etc/pve/.members 2>/dev/null || true
"""


def install_script():
    if not KEY.exists():
        subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-C", "skipper-beheer", "-f", str(KEY)], check=True)
    pack = lambda t: base64.b64encode(t.encode()).decode()  # noqa: E731
    values = {**{k: pack(v) for k, v in scripts().items()}, "version": version(),
              "key": " ".join(Path(f"{KEY}.pub").read_text().split()[:2])}  # fmt: skip
    return "".join(f"{k}={shlex.quote(v)}\n" for k, v in values.items()) + INSTALL


def link_one(address, password):
    """(name of the server, {other name: address} of its cluster, name of the cluster)"""
    try:
        r = subprocess.run(
            ["ssh", "-o", "PubkeyAuthentication=no", "-o", "PreferredAuthentications=password,keyboard-interactive",
             "-o", "NumberOfPasswordPrompts=1", *options(), f"root@{address}", "bash -s"],
            input=install_script(), text=True, capture_output=True, timeout=60,
            env={**os.environ, "SSH_ASKPASS": str(SHARE / "askpass"), "SSH_ASKPASS_REQUIRE": "force", "SKIPPER_PASSWORD": password},
        )  # fmt: skip
    except subprocess.TimeoutExpired:
        raise Failed("unreachable") from None
    if r.returncode == 255:
        if "Permission denied" in r.stderr:
            raise Failed("password")
        raise Failed("identity" if "HOST IDENTIFICATION HAS CHANGED" in r.stderr else "unreachable", r.stderr.strip()[-300:])
    if r.returncode:
        raise Failed("failed", r.stderr.strip()[-300:])
    if "NO-PROXMOX" in r.stdout:
        raise Failed("no-proxmox")
    first, _, rest = r.stdout.partition("\n")
    return first.removeprefix("NODE ").strip(), *members(rest)


def members(text):
    """Of /etc/pve/.members. A server on its own has no list of nodes."""
    try:
        d = json.loads(text)
        nodes = {n: v["ip"] for n, v in d.get("nodelist", {}).items() if re.fullmatch(r"[0-9.]+", v.get("ip", ""))}
        return nodes, d.get("cluster", {}).get("name")
    except (ValueError, AttributeError, KeyError, TypeError):
        return {}, None


def link(address, password):
    """Links this server and the others of its cluster. {address: None or what went wrong}"""
    name, others, cluster = link_one(address, password)
    hosts = linked()
    done = {address: None}
    hosts[address] = {"node": name, "cluster": cluster}
    for other, ip in others.items():
        if other == name or ip in done:
            continue
        try:
            node, _, _ = link_one(ip, password)
            hosts[ip] = {"node": node, "cluster": cluster}
            done[ip] = None
        except Failed as e:
            done[ip] = {"node": other, "code": e.code}
    # The same server under an older address.
    names = {(hosts[a]["node"], cluster) for a, e in done.items() if not e}
    hosts = {a: h for a, h in hosts.items() if a in done or (h["node"], h["cluster"]) not in names}
    save(hosts)
    return done


def unlink(address):
    hosts = linked()
    h = hosts.pop(address)
    # The key is shared by the cluster: it goes with the last server of it.
    last = not h["cluster"] or all(x["cluster"] != h["cluster"] for x in hosts.values())
    r = subprocess.run(command(address, "forget", *(["key"] if last else [])), capture_output=True, text=True, timeout=30)
    save(hosts)
    return r.returncode == 0


# --- how they are --------------------------------------------------------------------


def sections(text):
    out, name = {}, None
    for line in text.splitlines():
        if line.startswith("== "):
            name = line[3:]
            out[name] = []
        elif name and line:
            out[name].append(line)
    return out


def values(lines):
    try:
        return json.loads("\n".join(lines))
    except ValueError:
        return None


def part(used, total):
    return round(100 * used / total, 1) if total else None


def last_day(points, step=900):
    """One point for every quarter: Proxmox 9 gives one a minute, older ones one per half hour."""
    groups = {}
    for p in points:
        if p.get("cpu") is not None:
            groups.setdefault(p["time"] // step * step, []).append(p)
    out = []
    for at, group in sorted(groups.items()):
        mean = lambda k: sum(float(p.get(k) or 0) for p in group) / len(group)  # noqa: B023, E731
        out.append({"at": at, "cpu": round(100 * mean("cpu"), 1), "memory": part(mean("memused"), mean("memtotal")), "wait": round(100 * mean("iowait"), 1)})
    return out


SERIOUS = re.compile(r"I/O error|Hardware Error|Machine Check|EXT4-fs error|XFS .*(error|corruption)|critical medium error|"
                     r"Out of memory|uncorrect|watchdog: BUG|link is down", re.I)  # fmt: skip


def journal(lines):
    """The errors of the last day, the same ones together: [{text, from, count, at}]"""
    out = {}
    for line in lines:
        try:
            e = json.loads(line)
            text = e["MESSAGE"]
            text = bytes(text).decode(errors="replace") if isinstance(text, list) else str(text)
        except (ValueError, KeyError, TypeError):
            continue
        who = str(e.get("SYSLOG_IDENTIFIER", ""))
        key = (who, re.sub(r"\d+", "#", text)[:200])
        old = out.get(key, {"count": 0})
        out[key] = {"text": text[:300], "from": who, "count": old["count"] + 1, "at": int(e.get("__REALTIME_TIMESTAMP", 0)) // 1_000_000,
                    "kernel": e.get("_TRANSPORT") == "kernel"}  # fmt: skip
    return sorted(out.values(), key=lambda e: -e["at"])


def read(text, disks=None):
    """What the page shows, from the answer of skipper-host. `disks` is their last known state,
    which is not asked every time."""
    s = sections(text)
    about = s.get("about") or ["?", ""]
    node = about[0]
    n = values(s.get("node", [])) or {}
    resources = values(s.get("resources", [])) or []
    own = next((r for r in resources if r.get("type") == "node" and r.get("node") == node), {})
    if "disks" in s:
        disks = [{"name": d.get("devpath"), "model": d.get("model"), "health": str(d.get("health", "UNKNOWN")), "left": d.get("wearout")}
                 for d in values(s["disks"]) or []]  # fmt: skip
    memory, root = n.get("memory") or {}, n.get("rootfs") or {}
    out = {
        "node": node, "version": about[1] if len(about) > 1 else "", "proxmox": str(n.get("pveversion", "")).split("/")[1:2],
        "uptime": n.get("uptime"), "cores": (n.get("cpuinfo") or {}).get("cpus"), "model": (n.get("cpuinfo") or {}).get("model"),
        # The one of `status` is measured since the last question, which is nothing for a single one.
        "cpu": round(100 * own["cpu"], 1) if "cpu" in own else None,
        "load": n.get("loadavg"), "memory": part(memory.get("used", 0), memory.get("total")), "memory_total": memory.get("total"),
        "memory_free": memory.get("total", 0) - memory.get("used", 0),
        "storage": [{"name": "/", "used": part(root.get("used", 0), root.get("total")), "total": root.get("total"), "active": True}]
        + [{"name": x["storage"], "used": part(x.get("used", 0), x.get("total")), "total": x.get("total"), "active": bool(x.get("active"))}
           for x in values(s.get("storage", [])) or [] if x.get("enabled", 1)],
        "vms": sorted(({"name": r.get("name") or str(r.get("vmid")), "running": r.get("status") == "running", "cpu": round(100 * r.get("cpu", 0), 1),
                        "cores": r.get("maxcpu"), "memory": part(r.get("mem", 0), r.get("maxmem"))}
                       for r in resources if r.get("type") in ("qemu", "lxc") and r.get("node") == node and not r.get("template")),
                      key=lambda v: (-v["cpu"] * (v["cores"] or 1), v["name"])),
        "day": last_day(values(s.get("rrd", [])) or []),
        "disks": disks or [], "journal": journal(s.get("journal", [])),
    }  # fmt: skip
    out["proxmox"] = (out["proxmox"] or [""])[0]
    out["problems"] = problems(out, s)
    return out


def problems(h, s):
    """[{level, key, ...}], the worst first. The page has a text for every key."""
    out = []
    add = lambda level, key, **p: out.append({"level": level, "key": key, **p})  # noqa: E731
    if not s.get("node"):
        add("bad", "no-answer")
    cluster = values(s.get("cluster", [])) or []
    if any(c.get("type") == "cluster" and not c.get("quorate") for c in cluster):
        add("bad", "quorum")
    for c in cluster:
        if c.get("type") == "node" and not c.get("online"):
            add("bad", "node-away", name=c.get("name"))
    for d in h["disks"]:
        if d["health"].upper() not in ("PASSED", "OK", "UNKNOWN", "SMART DISABLED"):
            add("bad", "disk", name=d["name"], value=d["health"])
        # Proxmox gives what is left: 100 is new.
        elif isinstance(d["left"], (int, float)) and d["left"] <= 10:
            add("warn", "disk-worn", name=d["name"], value=d["left"])
    for line in s.get("pools", []):
        name, _, health = line.partition("\t")
        if health and health != "ONLINE":
            add("bad", "pool", name=name, value=health)
    for x in h["storage"]:
        if not x["active"]:
            add("bad", "storage-away", name=x["name"])
        elif (x["used"] or 0) >= 85:
            add("bad" if x["used"] >= 95 else "warn", "storage-full", name=x["name"], value=x["used"])
    if (h["memory"] or 0) >= 90:
        add("bad" if h["memory"] >= 97 else "warn", "memory", value=h["memory"])
    # A short peak is not a problem.
    recent = [p for p in h["day"] if p["at"] >= h["day"][-1]["at"] - 3600]
    if recent and min(p["cpu"] for p in recent) >= 85:
        add("warn", "cpu", value=recent[-1]["cpu"])
    if recent and min(p["wait"] for p in recent) >= 20:
        add("warn", "wait", value=recent[-1]["wait"])
    for line in s.get("failed", []):
        add("warn", "service", name=line.split()[0])
    for e in h["journal"]:
        if e["kernel"] and SERIOUS.search(e["text"]):
            add("bad", "kernel", value=e["text"], count=e["count"])
    for t in values(s.get("tasks", [])) or []:
        add("warn", "task", name=t.get("type"), id=t.get("id") or "", value=str(t.get("status", ""))[:200], at=t.get("starttime"))
    return sorted(out, key=lambda p: p["level"] != "bad")


class Watch:
    """Asks all linked servers at once, and remembers the disks for a while."""

    def __init__(self):
        self.disks = {}  # address: (time, disks)

    def one(self, address):
        at, disks = self.disks.get(address, (0, None))
        fresh = time.monotonic() - at < DISKS_EVERY and disks is not None
        try:
            r = subprocess.run(command(address, "status", *([] if fresh else ["disks"])), text=True, errors="replace",
                               capture_output=True, timeout=45, stdin=subprocess.DEVNULL)  # fmt: skip
        except subprocess.TimeoutExpired:
            return {"error": "unreachable"}
        if r.returncode:
            refused = "Permission denied" in r.stderr or r.returncode != 255
            return {"error": "refused" if refused else "unreachable", "detail": r.stderr.strip()[-300:]}
        h = read(r.stdout, disks)
        if not fresh:
            self.disks[address] = (time.monotonic(), h["disks"])
        h["old"] = h["version"] != version()
        return h

    def all(self):
        hosts = linked()
        if not hosts:
            return []
        with ThreadPoolExecutor(16) as pool:
            found = pool.map(self.one, hosts)
            return sorted(({"address": a, **h, **f} for (a, h), f in zip(hosts.items(), found)), key=lambda h: h["node"])
