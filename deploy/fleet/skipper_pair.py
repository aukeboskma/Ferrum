"""Databases on two VMs, and the three votes that decide which one is active.
Part of `skipper-node`; runs on the VM itself, as root.

* The votes are etcd, on both VMs of the configuration database and on a VM with the role
  `witness`. The PLC servers use the same votes to decide who of a pair reads.
* Between the votes, and to them, everything is encrypted with the certificates of
  skipper_tls.py; the stages of a change-over are explained there.
* Patroni runs PostgreSQL: one VM is active, the other one follows. A change counts only when
  both have it, so a switch-over loses nothing. When the copy is away, the active one goes on
  alone after a few seconds.
"""

import base64
import importlib.util
import json
import os
import ssl
import pwd
import subprocess
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path

ETC = Path("/etc/skipper-votes")
VOTES_DATA = Path("/var/lib/skipper-votes/data")
PATRONI = Path("/etc/patroni/config.yml")
API = "127.0.0.1:8008"
# Between the votes. Encrypted has its own port: both are open during a change-over.
PEERS, PEERS_TLS = 2380, 2381


def load_tls():
    spec = importlib.util.spec_from_file_location("skipper_tls", Path(__file__).with_name("skipper_tls.py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


tls = load_tls()


def write(path, text, mode=0o644, owner="root"):
    """Write only when it changed; returns whether it did."""
    if path.exists() and path.read_text() == text:
        return False
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(path.name + ".new")
    tmp.touch(mode=0o600)
    tmp.write_text(text)
    user = pwd.getpwnam(owner)
    os.chown(tmp, user.pw_uid, user.pw_gid)
    tmp.chmod(mode)
    tmp.replace(path)
    return True


# --- who may come in -----------------------------------------------------------


def firewall_text(s):
    votes, clients = s["votes"]["members"].values(), s["votes"]["clients"]
    pair = s.get("cluster", {}).get("members", {}).values()
    allowed = {PEERS: votes, PEERS_TLS: votes, 2379: [*votes, *clients], 8008: pair}
    rules = "".join(
        f"        tcp dport {port} " + (f"ip saddr {{ {', '.join(sorted(set(who)))} }} accept\n" if who else "drop\n")
        for port, who in allowed.items()
    )
    return f"""# Written by skipper-fleet: change it on the management VM.
table inet skipper_fleet
delete table inet skipper_fleet
table inet skipper_fleet {{
    chain input {{
        type filter hook input priority 0; policy accept;
        iif lo accept
{rules}        tcp dport {{ 2379, {PEERS}, {PEERS_TLS}, 8008 }} drop
    }}
}}
"""


def firewall(node, s):
    if write(ETC / "firewall.nft", firewall_text(s)):
        node.run("systemctl", "restart", "skipper-firewall")
    node.run("systemctl", "enable", "-q", "--now", "skipper-firewall")


# --- votes ---------------------------------------------------------------------


def scheme(s):
    """How to talk to the votes in this stage."""
    return "https" if tls.uses(s) else "http"


def peer_url(s, address):
    return f"https://{address}:{PEERS_TLS}" if tls.uses(s) else f"http://{address}:{PEERS}"


def etcd_config(s, join):
    members, own = s["votes"]["members"], s["votes"]["members"][s["name"]]
    clients, peers, security = [], [], {}
    if not tls.only(s):
        clients, peers = ["http://0.0.0.0:2379"], [f"http://0.0.0.0:{PEERS}"]
    if tls.offers(s):
        clients, peers = [*clients, "https://0.0.0.0:2379"], [*peers, f"https://0.0.0.0:{PEERS_TLS}"]
        files = {"cert-file": str(tls.CERT), "key-file": str(tls.key_of("etcd")),
                 "trusted-ca-file": str(tls.CA), "client-cert-auth": True}  # fmt: skip
        security = {"client-transport-security": files, "peer-transport-security": files}
    return json.dumps({
        "name": s["name"],
        "data-dir": str(VOTES_DATA),
        "listen-client-urls": ",".join(clients),
        # Patroni takes the addresses from here: encrypted once everybody can.
        "advertise-client-urls": f"{'https' if tls.only(s) else 'http'}://{own}:2379",
        "listen-peer-urls": ",".join(peers),
        "initial-advertise-peer-urls": peer_url(s, own),
        "initial-cluster": ",".join(f"{n}={peer_url(s, a)}" for n, a in members.items()),
        "initial-cluster-token": "skipper",
        "initial-cluster-state": "existing" if join else "new",
        # Patroni and the PLC servers use this; it is off by default with a settings file.
        "enable-grpc-gateway": True,
        # A new leader within a second when a vote is lost: a PLC server has 2.4 seconds.
        "heartbeat-interval": 100,
        "election-timeout": 500,
        "auto-compaction-mode": "periodic",
        "auto-compaction-retention": "1h",
        "logger": "zap",
        "log-level": "warn",
        **security,
    }, indent=2) + "\n"  # fmt: skip


def etcdctl(scheme, addresses, *args):
    endpoints = ",".join(f"{scheme}://{a}:2379" for a in addresses)
    files = ["--cacert", tls.CA, "--cert", tls.CERT, "--key", tls.key_of("etcd")] if scheme == "https" else []
    return subprocess.run(
        ["etcdctl", "--endpoints", endpoints, *map(str, files), "--command-timeout", "4s", *args],
        text=True, capture_output=True, env={**os.environ, "ETCDCTL_API": "3"},
    )  # fmt: skip


def take_place(node, s):
    """A new VM instead of a lost one: tell the other two."""
    members, own = s["votes"]["members"], s["votes"]["members"][s["name"]]
    others = [a for n, a in members.items() if n != s["name"]]
    r = etcdctl(scheme(s), others, "member", "list", "-w", "json")
    if r.returncode:
        raise node.Failed("the other two votes do not answer; both must run before a vote can be replaced")
    known = json.loads(r.stdout)["members"]
    for m in known:
        urls = m.get("peerURLs", [])
        if any(f"//{a}:" in u for a in others for u in urls):
            continue
        if etcdctl(scheme(s), others, "member", "remove", f"{m['ID']:x}").returncode:
            raise node.Failed("could not remove the lost vote")
    # The others refuse a new member for a few seconds after a change.
    for _ in range(10):
        if etcdctl(scheme(s), others, "member", "add", s["name"], f"--peer-urls={peer_url(s, own)}").returncode == 0:
            return
        time.sleep(2)
    raise node.Failed("could not add the new vote")


def setup_votes(node, s):
    # Its own service, with a name and a place that Ubuntu's package does not touch.
    node.run("systemctl", "mask", "-q", "etcd")
    node.apt("install", "etcd-server", "etcd-client", "nftables")
    firewall(node, s)
    tls.install(s, "etcd")
    config = ETC / "etcd.json"
    if not VOTES_DATA.exists():
        join = s["votes"]["join"]
        if join:
            take_place(node, s)
        write(config, etcd_config(s, join))
    elif not config.exists() or json.loads(config.read_text())["name"] != s["name"]:
        raise node.Failed("this VM was another vote before; use a new VM")
    else:
        # After the start only its own address counts, and that stays.
        old = json.loads(config.read_text())
        own = s["votes"]["members"][s["name"]]
        if f"//{own}:" not in old["advertise-client-urls"]:
            raise node.Failed("the address of a vote cannot change; use a new VM for it")
        new = etcd_config(s, old["initial-cluster-state"] == "existing")
        address = {"listen-client-urls", "listen-peer-urls", "advertise-client-urls"}
        if any(old.get(k) != json.loads(new)[k] for k in address):
            restart_vote(node, s, config, new)
        else:
            # Other settings count from the next restart: never restart two votes at the same time.
            write(config, new)
        if tls.uses(s):
            move_peer(node, s)
    node.run("systemctl", "enable", "-q", "skipper-votes")
    # The first one waits for the second.
    node.run("systemctl", "start", "--no-block", "skipper-votes")


def restart_vote(node, s, config, new):
    """One at a time: with two of them away nobody can be active."""
    others = [a for n, a in s["votes"]["members"].items() if n != s["name"]]
    end = time.monotonic() + 60
    # A vote that restarted just now may still have to catch up.
    while any(etcdctl(scheme(s), [a], "endpoint", "health").returncode for a in others):
        if time.monotonic() > end:
            raise node.Failed("all three votes must run before one can restart")
        time.sleep(1)
    old = config.read_text()
    write(config, new)
    try:
        node.run("systemctl", "restart", "--no-block", "skipper-votes")
        time.sleep(1)
        check_votes(node)
    except node.Failed:
        write(config, old)
        node.run("systemctl", "restart", "--no-block", "skipper-votes")
        raise


def move_peer(node, s):
    """From now on the other votes reach this one encrypted."""
    everybody, own = s["votes"]["members"].values(), s["votes"]["members"][s["name"]]
    r = etcdctl("https", everybody, "member", "list", "-w", "json")
    if r.returncode:
        raise node.Failed("the votes do not answer")
    me = next(m for m in json.loads(r.stdout)["members"] if any(f"//{own}:" in u for u in m["peerURLs"]))
    if me["peerURLs"] == [peer_url(s, own)]:
        return
    if etcdctl("https", everybody, "member", "update", f"{me['ID']:x}", f"--peer-urls={peer_url(s, own)}").returncode:
        raise node.Failed("could not change the address of this vote")
    # The others make a new connection now.
    time.sleep(2)
    check_votes(node)


def vote_works():
    config = json.loads((ETC / "etcd.json").read_text())
    own = "https" if "https:" in config["listen-client-urls"] else "http"
    return etcdctl(own, ["127.0.0.1"], "endpoint", "health").returncode == 0


def check_votes(node, wait=60):
    end = time.monotonic() + wait
    while not vote_works():
        if time.monotonic() > end:
            raise node.Failed("the votes do not find each other; see: journalctl -u skipper-votes -n 50")
        time.sleep(1)


# --- databases -----------------------------------------------------------------


def tuning(memory_mb, disk_mb):
    """As deploy/tune-postgres.sh, which sets this for a single database."""
    return {
        "shared_buffers": f"{max(128, memory_mb // 4)}MB",
        "effective_cache_size": f"{max(256, memory_mb * 5 // 8)}MB",
        "wal_buffers": "64MB",
        "max_wal_size": f"{min(16384, max(1024, disk_mb // 10))}MB",
        "checkpoint_timeout": "15min",
        "wal_compression": "lz4",
        # So that a copy that was off for a while can catch up.
        "wal_keep_size": f"{min(16384, max(512, disk_mb // 20))}MB",
        # Notice a server that lost its power or network.
        "tcp_keepalives_idle": 10,
        "tcp_keepalives_interval": 5,
        "tcp_keepalives_count": 3,
        "wal_receiver_timeout": "15s",
        "wal_sender_timeout": "15s",
    }


def patroni_config(s, version, preload, memory_mb, disk_mb, readers=()):
    c = s["cluster"]
    own, pair = s["address"], sorted(c["members"].values())
    parameters = {"unix_socket_directories": "/var/run/postgresql", **tuning(memory_mb, disk_mb)}
    api, etcd, check = {}, {}, {}
    if tls.offers(s):
        parameters |= tls.postgres_settings()
        etcd = {"cacert": str(tls.CA)}
    if tls.uses(s):
        files = {"cert": str(tls.CERT), "key": str(tls.key_of("postgres"))}
        etcd |= {"protocol": "https", **files}
        api = {"certfile": files["cert"], "keyfile": files["key"]}
        check = {"sslmode": "verify-full", "sslrootcert": str(tls.CA)}
    host = "hostssl" if tls.only(s) else "host"
    if preload:
        parameters |= {"shared_preload_libraries": "timescaledb", "timescaledb.telemetry_level": "off"}
    return {
        "scope": c["scope"],
        "namespace": "/skipper/postgres/",
        "name": s["name"],
        "restapi": {
            "listen": "0.0.0.0:8008",
            "connect_address": f"{own}:8008",
            "authentication": {"username": "skipper-fleet", "password": c["password"]},
            **api,
        },
        # How Patroni looks at the other one.
        **({"ctl": {"cacert": str(tls.CA)}} if tls.offers(s) else {}),
        "etcd3": {"hosts": [f"{a}:2379" for a in s["votes"]["members"].values()], **etcd},
        "bootstrap": {
            "dcs": {
                # Takes over after 20 seconds at most; meanwhile the PLC servers keep their values.
                "ttl": 20,
                "loop_wait": 5,
                "retry_timeout": 5,
                "synchronous_mode": True,
                "postgresql": {
                    "use_pg_rewind": True,
                    "use_slots": True,
                    "parameters": {
                        "max_connections": s.get("connections", 200),
                        "max_worker_processes": 32,
                        "max_locks_per_transaction": 512,
                        "max_wal_senders": 10,
                        "max_replication_slots": 10,
                        "wal_level": "replica",
                        "wal_log_hints": "on",
                    },
                },
            },
            "initdb": [{"encoding": "UTF8"}, {"locale": "C.UTF-8"}, "data-checksums"],
        },
        "postgresql": {
            "listen": "0.0.0.0:5432",
            "connect_address": f"{own}:5432",
            "data_dir": f"/var/lib/postgresql/{version}/main",
            "bin_dir": f"/usr/lib/postgresql/{version}/bin",
            "pgpass": "/var/lib/postgresql/.pgpass_patroni",
            "use_unix_socket": True,
            "authentication": {
                "superuser": {"username": "postgres"},
                "replication": {"username": "replicator", "password": c["password"], **check},
                "rewind": {"username": "rewind", "password": c["password"], **check},
            },
            "parameters": parameters,
            # Without this, a new copy first waits up to 15 minutes for the next checkpoint.
            "basebackup": [{"checkpoint": "fast"}],
            # A copy that cannot follow any more is made again: the active one has everything.
            "remove_data_directory_on_rewind_failure": True,
            "remove_data_directory_on_diverged_timelines": True,
            "pg_hba": [
                "local all all peer",
                # Itself too: Patroni looks that way whether this database still fits the other one.
                "host replication replicator 127.0.0.1/32 scram-sha-256",
                *[f"{host} replication replicator {a}/32 scram-sha-256" for a in pair],
                *[f"{host} postgres rewind {a}/32 scram-sha-256" for a in pair],
                "host all skipper 127.0.0.1/32 scram-sha-256",
                *[f"{host} all skipper {a}/32 scram-sha-256" for a in s["allow"]],
                *readers,
            ],
        },
    }


def patroni_now():
    """The settings that Patroni has on this VM."""
    try:
        return json.loads(PATRONI.read_text())
    except (OSError, ValueError):
        return {}


def needs_restart(s):
    """Patroni reads how to reach the votes only when it starts. The database stops with it."""
    now = patroni_now().get("etcd3", {})
    return bool(now) and (now.get("protocol") == "https") != tls.uses(s)


def api(path, data=None, password=None, timeout=5):
    encrypted = "certfile" in patroni_now().get("restapi", {})
    request = urllib.request.Request(f"{'https' if encrypted else 'http'}://{API}{path}", data=json.dumps(data).encode() if data is not None else None)
    if password:
        token = base64.b64encode(f"skipper-fleet:{password}".encode()).decode()
        request.add_header("Authorization", f"Basic {token}")
    handlers = [urllib.request.ProxyHandler({})]
    if encrypted:
        handlers.append(urllib.request.HTTPSHandler(context=ssl.create_default_context(cafile=str(tls.CA))))
    opener = urllib.request.build_opener(*handlers)
    with opener.open(request, timeout=timeout) as r:
        return r.read().decode()


def members():
    """Name -> role and state of the databases of this pair; empty when Patroni does not answer."""
    try:
        return {m["name"]: m for m in json.loads(api("/cluster")).get("members", [])}
    except (OSError, ValueError):
        return {}


def leader(found=None):
    found = members() if found is None else found
    return next((n for n, m in found.items() if m["role"] == "leader" and m["state"] == "running"), None)


def follows(m):
    return m is not None and m["role"] in ("sync_standby", "replica") and m["state"] == "streaming"


def status(s):
    found = members()
    names = set(s["cluster"]["members"])
    up = leader(found)
    return {"holder": up, "copy": all(found.get(n, {}).get("role") == "sync_standby" and follows(found[n]) for n in names - {up})}


def setup_database(node, s, databases):
    # Without this, installing PostgreSQL also makes a database that Patroni does not know.
    conf = Path("/etc/postgresql-common/createcluster.d/skipper.conf")
    found = [x for x in Path("/etc/postgresql").glob("*/*") if x.is_dir()] if Path("/etc/postgresql").exists() else []
    if found:
        raise node.Failed("there is a single database on this VM; make a new VM for a database with a copy")
    write(conf, "# Written by skipper-fleet\ncreate_main_cluster = false\n")
    node.apt("install", "postgresql", "patroni", "nftables", "curl", "gnupg", "lsb-release")
    firewall(node, s)
    version = max(int(x.name) for x in Path("/usr/lib/postgresql").iterdir() if x.name.isdigit())
    history = "skipper_history" in databases
    compressed = history and node.timescale(str(version), tune=False)
    memory = int(next(x for x in Path("/proc/meminfo").read_text().splitlines() if x.startswith("MemTotal")).split()[1])
    disk = os.statvfs("/var/lib/postgresql")
    config = patroni_config(s, version, compressed, memory // 1024, disk.f_frsize * disk.f_blocks // 1048576,
                            node.readers().hba(s, databases, "hostssl" if tls.only(s) else "host"))  # fmt: skip
    certificate = tls.install(s, "postgres")
    restart = needs_restart(s)
    changed = write(PATRONI, json.dumps(config, indent=2) + "\n", 0o600, "postgres")
    node.run("systemctl", "enable", "-q", "patroni")
    if node.output("systemctl", "is-active", "patroni") != "active":
        node.run("systemctl", "start", "patroni")
    elif restart:
        node.run("systemctl", "restart", "patroni")
    elif changed or certificate:
        node.run("systemctl", "reload", "patroni")
    wait_ready(node, s)
    if restart:
        # The active one needs a few seconds more before this one may take over.
        end = time.monotonic() + 60
        while not status(s)["copy"]:
            if time.monotonic() > end:
                raise node.Failed("the copy does not keep up; see: journalctl -u patroni -n 50")
            time.sleep(1)
    if leader() == s["name"]:
        node.make_databases(s, databases, compressed)
    if tls.offers(s):
        tls.check_database(node, s)
    if history and not compressed and node.psql("SELECT 1 FROM pg_extension WHERE extname = 'timescaledb'", "skipper_history"):
        # It would follow, and then fail once it is the active one.
        raise node.Failed("the other database has TimescaleDB, and it cannot be installed here; try again later")


def wait_ready(node, s, wait=120):
    """Active, or a copy that follows. Making the copy may take long; that is not an error."""
    end = time.monotonic() + wait
    again = False
    while True:
        found = members()
        me = found.get(s["name"])
        if leader(found) == s["name"] or follows(me):
            return
        if me and me["state"] == "creating replica":
            print(f"{s['name']} copies the database ...", file=sys.stderr, flush=True)
            end = time.monotonic() + wait
            time.sleep(10)
            continue
        if time.monotonic() > end:
            # Off for so long that the active one no longer has what it missed.
            if not again and me and me["role"] != "leader" and leader(found):
                print(f"{s['name']} cannot catch up: copying everything again", file=sys.stderr, flush=True)
                api("/reinitialize", {"force": True}, s["cluster"]["password"], 60)
                again, end = True, time.monotonic() + wait
                continue
            raise node.Failed("the database does not start; see: journalctl -u patroni -n 50")
        time.sleep(1)


def hand_over(node, s, wait=60):
    """Make the other database active."""
    other = next(n for n in s["cluster"]["members"] if n != s["name"])
    try:
        api("/switchover", {"leader": s["name"], "candidate": other}, s["cluster"]["password"], wait)
    except urllib.error.HTTPError as e:
        raise node.Failed(f"no switch-over: {e.read().decode(errors='replace')}") from None
    end = time.monotonic() + wait
    while leader() != other or not follows(members().get(s["name"])):
        if time.monotonic() > end:
            raise node.Failed("the switch-over is not complete; see: journalctl -u patroni -n 50")
        time.sleep(1)
