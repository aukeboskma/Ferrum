"""The web page of the management VM. See docs/beheer-pagina.md.

Three processes, so that nothing that listens on the network can change a server by itself:

  web      HTTPS on port 443, as the user `skipper`. Passes requests on, decides nothing.
  worker   as root, on a socket that only `web` can reach. Checks who asks, and starts only
           what is in ACTIONS.
  run      one job, in a systemd unit of its own: an update also replaces and restarts the
           other two.

You log in with an account of this VM that may use sudo; there are no other passwords.
"""

import contextlib
import ctypes
import datetime
import grp
import hashlib
import hmac
import http.server
import importlib.util
import ipaddress
import json
import os
import pwd
import re
import secrets
import socket
import socketserver
import ssl
import subprocess
import sys
import threading
import time
from http.cookies import CookieError, SimpleCookie
from pathlib import Path

ETC = Path("/etc/skipper-fleet")
SOURCE = ETC / "source.json"  # written by setup-manage.sh: the clone, and whose it is
DATA = Path("/var/lib/skipper-fleet")
JOBS = DATA / "jobs"
HISTORY = DATA / "history.jsonl"
BACKUPS = DATA / "backups"
RUN = Path("/run/skipper-manage")
SESSIONS = RUN / "sessions.json"
HERE = Path(__file__).resolve().parent
PAGE = HERE / "manage"
UNIT = "skipper-job"
REBOOT = Path("/run/reboot-required")  # Ubuntu says so
FLEET = "/usr/bin/skipper-fleet"

KEEP_JOBS = 50
# Hosts are asked again when they are older than this and the page is open.
HOSTS_EVERY = 45
CHECK_EVERY = 6 * 3600
# The update server looks every quarter of an hour.
MIRROR_OLD = 3 * 3600
SESSION = 8 * 3600
# Like sudo: after this long a change asks for the password again.
FRESH = 15 * 60
LOCK_SECONDS = 300
LOCK_ADDRESS, LOCK_ALL = 5, 30


def now():
    return datetime.datetime.now().astimezone().isoformat(timespec="seconds")


def write(path, data):
    tmp = path.with_name(f"{path.name}.{secrets.token_hex(4)}")
    with open(os.open(tmp, os.O_CREAT | os.O_WRONLY | os.O_EXCL, 0o600), "w") as f:
        json.dump(data, f)
    tmp.replace(path)


def read(path, default=None):
    try:
        return json.loads(path.read_text())
    except (OSError, ValueError):
        return default


# --- who did what ------------------------------------------------------------------


def note(**entry):
    """One line in the history. Only ever added to."""
    HISTORY.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    line = json.dumps({"at": now(), **entry}, ensure_ascii=False) + "\n"
    fd = os.open(HISTORY, os.O_CREAT | os.O_WRONLY | os.O_APPEND, 0o600)
    try:
        os.write(fd, line.encode())
    finally:
        os.close(fd)


@contextlib.contextmanager
def recorded(action, detail=""):
    """Around a command of skipper-fleet that is typed, or started by a timer."""
    if os.environ.get("SKIPPER_JOB"):  # the page has this one already
        yield
        return
    user = os.environ.get("SUDO_USER")
    where = "timer" if not user and "INVOCATION_ID" in os.environ else "terminal"
    key, ok = secrets.token_hex(6), False
    note(id=key, action=action, detail=detail, by=user or "root", where=where)
    try:
        yield
        ok = True
    except SystemExit as e:
        ok = not e.code
        raise
    finally:
        note(id=key, ok=ok)


def history(limit=60):
    """Newest first; the line of the end is joined to that of the start."""
    try:
        with HISTORY.open("rb") as f:
            f.seek(max(0, f.seek(0, os.SEEK_END) - 200_000))
            lines = f.read().decode(errors="replace").splitlines()
    except OSError:
        return []
    out, open_ = [], {}
    for line in lines:
        try:
            e = json.loads(line)
        except ValueError:
            continue  # cut off by the seek
        if "action" in e:
            out.append(e)
            open_[e.get("id")] = e
        elif e.get("id") in open_:
            open_[e["id"]].update(ok=e.get("ok"), end=e["at"])
    return out[::-1][:limit]


# A later one of these, on all VMs, does the failed step as well. Not an update for `apply`:
# that passes over a VM that was not set up yet.
REDOES = {"apply": ("apply",), "rollout": ("update", "rollout")}


def solved(job, entries):
    """What later put right what this job failed to do: `{at, by, action}`, or None. The work
    often goes on in a terminal, which only leaves a line in the history."""
    if not job.get("exit"):
        return None
    when, step = datetime.datetime.fromisoformat, job["steps"][job["step"]][0]
    for e in reversed(entries):
        if not e.get("ok") or when(e["at"]) < when(job["end"]):
            continue
        if step in REDOES:
            # `apply plc-1a` is not all of it. The page puts the version behind an update.
            done = e["action"] in REDOES[step] and (not e.get("detail") or e["where"] == "page")
        else:
            done = e["action"] == job["action"] and e.get("detail", "").split() == job.get("names", [])
        if done:
            return {"at": e["at"], "by": e["by"], "action": e["action"]}
    return None


# --- accounts of this VM -------------------------------------------------------------


CRYPT = threading.Lock()  # crypt() has one buffer


def crypt(password, stored):
    lib = ctypes.CDLL("libcrypt.so.1")
    lib.crypt.restype = ctypes.c_char_p
    with CRYPT:
        return (lib.crypt(password.encode(), stored.encode()) or b"*").decode()


def shadow(name):
    """The stored password of an account that may use sudo and is not blocked, or None."""
    try:
        user, sudo = pwd.getpwnam(name), grp.getgrnam("sudo")
    except (KeyError, ValueError):
        return None
    if name not in sudo.gr_mem and user.pw_gid != sudo.gr_gid:
        return None
    for line in Path("/etc/shadow").read_text().splitlines():
        f = line.split(":")
        if f[0] == name:
            expired = f[7] and int(f[7]) <= time.time() // 86400
            return f[1] if f[1].startswith("$") and not expired else None
    return None


def password_ok(name, password):
    if not name or not password or "\0" in name + password or len(password) > 500:
        return False
    stored = shadow(name)
    # Takes as long for an unknown name.
    found = crypt(password, stored or "$6$skipperskipper$")
    return stored is not None and hmac.compare_digest(found, stored)


class Refused(Exception):
    def __init__(self, status, error, **more):
        super().__init__(error)
        self.status, self.body = status, {"error": error, **more}


class Door:
    """Sessions, and a pause after too many wrong passwords."""

    def __init__(self):
        self.lock = threading.Lock()
        self.wrong = []  # (time, address)
        self.sessions = read(SESSIONS, {})

    def check(self, name, password, address):
        with self.lock:
            t = time.time()
            self.wrong = [w for w in self.wrong if t - w[0] < LOCK_SECONDS]
            mine = [w for w in self.wrong if w[1] == address]
            if len(mine) >= LOCK_ADDRESS or len(self.wrong) >= LOCK_ALL:
                since = mine[0][0] if len(mine) >= LOCK_ADDRESS else self.wrong[0][0]
                raise Refused(429, "locked", seconds=int(since + LOCK_SECONDS - t) + 1)
            # Counts as wrong until it is right, also for attempts at the same moment.
            attempt = (t, address)
            self.wrong.append(attempt)
        if not password_ok(name, password):
            # Not a name that does not exist: people also type their password there.
            known = name if shadow(name) else "?"
            note(action="login", detail="", by=known, where="page", address=address, ok=False)
            raise Refused(401, "wrong")
        with self.lock:
            self.wrong = [w for w in self.wrong if w is not attempt]

    def login(self, name, password, address):
        self.check(name, password, address)
        token = secrets.token_urlsafe(32)
        with self.lock:
            t = time.time()
            self.sessions = {k: s for k, s in self.sessions.items() if t - s["at"] < SESSION}
            self.sessions[self.key(token)] = {"user": name, "at": t, "typed": t}
            write(SESSIONS, self.sessions)
        note(action="login", detail="", by=name, where="page", address=address, ok=True)
        return token

    @staticmethod
    def key(token):
        return hashlib.sha256(token.encode()).hexdigest()

    def session(self, token):
        with self.lock:
            s = self.sessions.get(self.key(token)) if token else None
        # Also out when the account is removed or may no longer use sudo.
        if not s or time.time() - s["at"] >= SESSION or shadow(s["user"]) is None:
            raise Refused(401, "session")
        return s

    def typed(self, session):
        with self.lock:
            session["typed"] = time.time()
            write(SESSIONS, self.sessions)

    def logout(self, token):
        with self.lock:
            self.sessions.pop(self.key(token), None)
            write(SESSIONS, self.sessions)


# --- is there something new ------------------------------------------------------------


def as_owner(user, *cmd, timeout=90):
    """Never as root: the clone belongs to a normal user."""
    return subprocess.run(
        ["sudo", "-n", "-u", user, "-H", "env", "GIT_TERMINAL_PROMPT=0", "LC_ALL=C.UTF-8",
         "GIT_SSH_COMMAND=ssh -o BatchMode=yes -o ConnectTimeout=10", *cmd],
        text=True, errors="replace", capture_output=True, stdin=subprocess.DEVNULL, timeout=timeout,
    )  # fmt: skip


def changes(diff):
    """The new entries of changelog.d in a diff: [{kind, text}]. What a release only moves to
    CHANGELOG.md is not new."""
    out, gone, kind, last = [], set(), "", None
    for line in diff.splitlines():
        if line.startswith(("+++", "---", "@@", "diff ")):
            kind, last = ("" if line.startswith("diff ") else kind), None
        elif line.startswith("-- "):
            gone.add(line[3:].strip())
        elif line.startswith("+### "):
            kind, last = line[5:].strip(), None
        elif line.startswith("+- "):
            last = {"kind": kind, "text": line[3:].strip(), "first": line[3:].strip()}
            out.append(last)
        elif last and line.startswith("+  "):
            last["text"] += " " + line[1:].strip()
        else:
            last = None
    return [{"kind": e["kind"], "text": e["text"][:600]} for e in out if e["first"] not in gone][:200]


def mirror():
    spec = importlib.util.spec_from_file_location("skipper_updates", HERE / "skipper_updates.py")
    updates = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(updates)
    return updates.mirror()


def stale(at):
    try:
        return time.time() - datetime.datetime.fromisoformat(at).timestamp() > MIRROR_OLD
    except (TypeError, ValueError):
        return True


def look(fetch=True):
    """Compares the clone with where it came from: GitHub, or another server when the
    address of `origin` says so. Without a connection the rest of the answer still holds."""
    source = read(SOURCE)
    if not source:
        return {"error": "no-source"}
    repo, user = source["repo"], source["user"]

    def git(*args, **kw):
        r = as_owner(user, "git", "-C", repo, *args, **kw)
        if r.returncode:
            raise RuntimeError((r.stderr.strip() or f"git {args[0]}")[-400:])
        return r.stdout.strip()

    out = {"error": None}
    try:
        # Without a name or password that may be in it.
        out["origin"] = re.sub(r"//[^/@]*@", "//", git("remote", "get-url", "origin"))
        out["head"], out["build"] = git("rev-parse", "HEAD"), git("rev-parse", "--short=7", "HEAD")
        if fetch:
            try:
                git("fetch", "-q", "origin")
                out["checked"] = now()
                # An update server answers, but may itself have lost GitHub.
                if (m := mirror()) and stale(m.get("at")):
                    out.update(error="old-mirror", mirrored=m.get("at") or None)
            except (RuntimeError, subprocess.TimeoutExpired) as e:
                out.update(error="no-connection", message=str(e)[-400:])
        out["commit"] = git("rev-parse", "@{upstream}")
        out["behind"] = int(git("rev-list", "--count", "HEAD..@{upstream}"))
        out["date"] = git("log", "-1", "--format=%cI", "@{upstream}")
        out["changes"] = changes(git("diff", "--no-color", "--no-ext-diff", "-U0", "HEAD...@{upstream}", "--",
                                     "changelog.d", "CHANGELOG.md", ":!changelog.d/README.md"))  # fmt: skip
    except (RuntimeError, subprocess.TimeoutExpired) as e:
        out.update(error="git", message=str(e)[-400:])
    return out


# --- what can be started ------------------------------------------------------------------


def module(name):
    """Another file of this package."""
    spec = importlib.util.spec_from_file_location(name, HERE / f"{name}.py")
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


hosts = module("skipper_hosts")


def update_server():
    """The one in use, and the one that this VM made; mostly the same."""
    updates, made = module("skipper_updates"), module("skipper_mirror").made()
    s = updates.current()
    return {"address": s and s["address"], "status": updates.mirror(), "made": made and {**made, "ready": "code" in made}}


def connecting(vms, address, code=None):
    """This VM first; the others only when there are any."""
    return [("connect", [FLEET, "update-server", address, *(["--code", code] if code else [])]),
            *([("apply", [FLEET, "apply"])] if vms else []), ("mirror-check", [FLEET, "update-server", "check"])]  # fmt: skip


def new_vm(b, vms):
    """The arguments of `skipper-fleet create` for one VM, from what was filled in."""
    v = b.get("vm")
    if not isinstance(v, dict):
        raise Refused(400, "unknown")
    text = {k: str(v.get(k, "")) for k in ("host", "name", "address", "storage", "bridge")}
    if text["host"] not in hosts.linked():
        raise Refused(400, "unknown")
    if not re.fullmatch(r"[a-z][a-z0-9-]{0,30}[a-z0-9]", text["name"]) or text["name"] in vms:
        raise Refused(400, "vm-name")
    try:
        ipaddress.IPv4Address(text["address"])
    except ValueError:
        raise Refused(400, "vm-address") from None
    if not all(re.fullmatch(r"[A-Za-z][A-Za-z0-9._-]*", text[k]) for k in ("storage", "bridge")):
        raise Refused(400, "unknown")
    sizes = []
    for k, low, high in (("cores", 1, 128), ("memory", 512, 1_048_576), ("disk", 10, 10_000)):
        if type(v.get(k)) is not int or not low <= v[k] <= high:
            raise Refused(400, "vm-size")
        sizes += [f"--{k}", str(v[k])]
    return [text["host"], text["name"], "--first", text["address"], "--storage", text["storage"], "--bridge", text["bridge"], *sizes, "--yes"]


def is_update(name):
    return module("skipper_create").role_of(name) == "update"


def server_of(b):
    """(address, code) of an update server: what was filled in, or the one that was made here."""
    made = module("skipper_mirror").made() or {}
    address, code = str(b.get("address") or made.get("address", "")), re.sub(r"\s", "", str(b.get("code") or ""))
    try:
        ipaddress.IPv4Address(address)
    except ValueError:
        raise Refused(400, "vm-address") from None
    if not re.fullmatch(r"[0-9a-f]{8}(-[0-9a-f]{8}){7}", code) and (code or address != made.get("address")):
        raise Refused(400, "mirror-code")
    return address, code


def steps(action, names, commit, vm=None, setup=False, vms=(), server=()):
    """The commands of a job. Nothing from the browser gets in here unchecked, and there is
    no shell."""
    fleet = lambda *a: [FLEET, *a]  # noqa: E731
    new = []
    if action in ("prepare", "update"):
        s = read(SOURCE)
        # Exactly what the page showed, also when something newer came in since.
        new = [("fetch", ["sudo", "-n", "-u", s["user"], "-H", "git", "-C", s["repo"], "merge", "--ff-only", commit]),
               ("build", [f"{s['repo']}/deploy/setup-manage.sh"])]  # fmt: skip
    return {
        "prepare": lambda: new,
        "create": lambda: [("create", fleet("create", *vm)), *([] if not setup else connecting(vms, vm[3]) if is_update(vm[1]) else [("apply", fleet("apply"))])],
        "connect": lambda: connecting(vms, *server),
        "internet": lambda: [("internet", fleet("update-server", "internet")), *([("apply", fleet("apply"))] if vms else [])],
        "mirror-check": lambda: [("mirror-check", fleet("update-server", "check"))],
        "mirror-setup": lambda: [("mirror-setup", fleet("update-server", "setup"))],
        "update": lambda: [*new, ("rollout", fleet("update"))],
        "rollout": lambda: [("rollout", fleet("update"))],
        "os-update": lambda: [("os-update", fleet("os-update", *names))],
        "restart": lambda: [("restart", fleet("restart", *names))],
        "restart-self": lambda: [("restart", fleet("restart", "--self"))],
        "switch": lambda: [("switch", fleet("switch", *names))],
        "apply": lambda: [("apply", fleet("apply"))],
        "backup": lambda: [("backup", fleet("backup"))],
        "demo": lambda: [("demo", fleet("demo"))],
    }[action]()


ACTIONS = ("prepare", "update", "rollout", "os-update", "restart", "restart-self", "switch", "apply", "backup", "demo", "create",
           "connect", "internet", "mirror-check", "mirror-setup")  # fmt: skip


def unit_active():
    r = subprocess.run(["systemctl", "is-active", f"{UNIT}.service"], text=True, capture_output=True)
    return r.stdout.strip() in ("active", "activating", "deactivating")


def start_unit(job_id):
    r = subprocess.run(
        ["systemd-run", "--quiet", "--collect", f"--unit={UNIT}", "--property=Type=exec",
         "--description=Skipper: job of the management page", sys.executable, str(Path(__file__).resolve()), "run", job_id],
        text=True, capture_output=True,
    )  # fmt: skip
    if r.returncode:
        raise RuntimeError(r.stderr.strip())


def run_job(job_id):
    """In a unit of its own."""
    path = JOBS / f"{job_id}.json"
    job = read(path)
    source = read(SOURCE, {})
    env = {
        "PATH": "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin", "HOME": "/root", "LANG": "C.UTF-8",
        "PYTHONUNBUFFERED": "1", "SKIPPER_JOB": job_id, "SUDO_USER": source.get("user", "root"),
    }  # fmt: skip
    code = 1
    try:
        with open(JOBS / f"{job_id}.log", "ab", buffering=0) as log:
            for i, (name, cmd) in enumerate(job["steps"]):
                job.update(step=i)
                write(path, job)
                try:
                    code = subprocess.run(cmd, stdin=subprocess.DEVNULL, stdout=log, stderr=log, env=env, cwd="/").returncode
                except OSError as e:
                    log.write(f"{e}\n".encode())
                    code = 1
                if code:
                    break
    finally:
        job.update(exit=code, end=now())
        write(path, job)
        note(id=job_id, ok=code == 0)
    return code


class Worker:
    def __init__(self, start=start_unit, active=unit_active):
        self.door = Door()
        self.start_unit, self.active = start, active
        self.jobs = threading.Lock()
        self.looking = threading.Lock()
        self.source = {"error": None}
        self.listing = threading.Lock()
        self.vms, self.vms_at = None, 0
        self.watch, self.watching = hosts.Watch(), threading.Lock()
        self.hosts, self.hosts_at = None, 0
        self.mirror = None
        JOBS.mkdir(mode=0o700, parents=True, exist_ok=True)

    # What does not come from the disk is fetched in the background: a VM that is off takes a while.

    def check(self):
        with self.looking:
            new = look()
            new.setdefault("checked", self.source.get("checked"))
            self.source = new

    def keep_checking(self):
        while True:
            try:
                self.check()
            except Exception as e:  # noqa: BLE001  the next round may work
                print(f"check: {e}", flush=True)
            time.sleep(CHECK_EVERY)

    def refresh(self):
        if time.monotonic() - self.vms_at < 20 and self.vms or not self.listing.acquire(blocking=False):
            return

        def work():
            try:
                r = subprocess.run([FLEET, "list", "--json"], text=True, capture_output=True, timeout=180, stdin=subprocess.DEVNULL)
                self.vms = json.loads(r.stdout) if r.stdout else {"error": r.stderr.strip()[-400:]}
            except (OSError, ValueError, subprocess.TimeoutExpired) as e:
                self.vms = {"error": str(e)[-400:]}
            finally:
                self.vms_at = time.monotonic()
                self.listing.release()
            self.look_at_mirror()

        threading.Thread(target=work, daemon=True).start()

    def look_at_mirror(self):
        was, self.mirror = self.mirror, update_server()
        if was and was["address"] != self.mirror["address"]:
            self.check()  # Skipper itself now comes from somewhere else

    def refresh_hosts(self, wait=False):
        if wait:
            self.watching.acquire()
        elif time.monotonic() - self.hosts_at < HOSTS_EVERY and self.hosts is not None or not self.watching.acquire(blocking=False):
            return

        def work():
            try:
                self.hosts = self.watch.all()
            except Exception as e:  # noqa: BLE001  an odd answer of one server does not stop the page
                print(f"hosts: {type(e).__name__}: {e}", flush=True)
            finally:
                self.hosts_at = time.monotonic()
                self.watching.release()

        if wait:
            work()
        else:
            threading.Thread(target=work, daemon=True).start()

    def last_job(self):
        with self.jobs:
            return self._last_job()

    def _last_job(self):
        files = sorted(JOBS.glob("*.json"))
        job = read(files[-1]) if files else None
        if job and "exit" not in job and not self.active():
            job = read(files[-1])  # it may have ended just now
            if "exit" not in job:  # this VM was switched off, for example
                job.update(exit=-1, end=now())
                write(files[-1], job)
                note(id=job["id"], ok=False)
        return job

    # --- requests -------------------------------------------------------------------

    def handle(self, q):
        """(status, answer, new cookie or None)"""
        try:
            route = {("POST", "login"): self.login, ("POST", "logout"): self.logout, ("GET", "state"): self.state,
                     ("GET", "log"): self.log, ("POST", "check"): self.check_now, ("POST", "start"): self.start, ("POST", "close"): self.close,
                     ("POST", "facts"): self.facts, ("POST", "plan"): self.plan, ("POST", "link"): self.link, ("POST", "unlink"): self.unlink}  # fmt: skip
            f = route.get((q["method"], q["path"]))
            if not f:
                raise Refused(404, "unknown")
            if not isinstance(q.get("body"), dict):
                raise Refused(400, "unknown")
            session = None if q["path"] == "login" else self.door.session(q.get("token"))
            answer = f(q, session)
            return (200, *answer) if isinstance(answer, tuple) else (200, answer, None)
        except Refused as e:
            return e.status, e.body, None

    def login(self, q, _):
        b = q["body"]
        return {}, self.door.login(str(b.get("user", "")), str(b.get("password", "")), q["address"])

    def logout(self, q, _):
        self.door.logout(q["token"])
        return {}, ""

    def state(self, q, session):
        self.refresh()
        self.refresh_hosts()
        job, done = self.last_job(), history()
        if job:
            job = None if job.get("closed") else {**job, "solved": solved(job, done), "steps": [s[0] for s in job["steps"]]}
        backups = sorted(p.stem for p in BACKUPS.glob("*.tar"))
        return {
            "user": session["user"], "fresh": time.time() - session["typed"] < FRESH, "page": page_version(),
            "own": {"name": socket.gethostname(), "reboot": REBOOT.exists()},
            "vms": self.vms, "source": self.source, "job": job, "history": done,
            "backup": backups[-1] if backups else None, "hosts": self.hosts, "unlinked": self.unlinked(), "mirror": self.mirror,
        }  # fmt: skip

    def log(self, q, _):
        job = str(q["body"].get("job", ""))
        try:
            start = max(0, int(q["body"].get("from", 0)))
        except ValueError:
            raise Refused(400, "unknown") from None
        if not re.fullmatch(r"\d{8}-\d{6}-[0-9a-f]{4}", job) or not (JOBS / f"{job}.json").exists():
            raise Refused(404, "unknown")
        data = b""
        with contextlib.suppress(FileNotFoundError), (JOBS / f"{job}.log").open("rb") as f:
            f.seek(start)
            data = f.read(200_000)
        # Not in the middle of a letter.
        text = data.decode(errors="ignore")
        used = len(data)
        for cut in range(1, 4):
            with contextlib.suppress(UnicodeDecodeError):
                data.decode()
                break
            with contextlib.suppress(UnicodeDecodeError):
                text, used = data[:-cut].decode(), len(data) - cut
                break
        return {"text": text, "next": start + used}

    def close(self, q, _):
        """The report of the last job leaves the page, for everybody; the history keeps its line."""
        with self.jobs:
            job = self._last_job()
            if job and job["id"] == q["body"].get("job") and "exit" in job:
                write(JOBS / f"{job['id']}.json", {**job, "closed": True})
        return {}

    def check_now(self, q, _):
        self.check()
        return {}

    # --- Proxmox ----------------------------------------------------------------------

    def vm_list(self):
        return (read(ETC / "fleet.json") or {}).get("vms", {})

    def unlinked(self):
        """Servers that `skipper-fleet create` was used for before."""
        return sorted({v["host"] for v in self.vm_list().values() if v.get("host")} - set(hosts.linked()))

    def confirmed(self, q, session):
        """Like sudo: the password again when the last time is a while ago."""
        if time.time() - session["typed"] < FRESH:
            return
        if not q["body"].get("password"):
            raise Refused(403, "password")
        self.door.check(session["user"], str(q["body"]["password"]), q["address"])
        self.door.typed(session)

    def link(self, q, session):
        try:
            address = str(ipaddress.IPv4Address(str(q["body"].get("address", ""))))
        except ValueError:
            raise Refused(400, "vm-address") from None
        secret = str(q["body"].get("root", ""))
        if not secret or "\n" in secret or "\0" in secret:
            raise Refused(400, "host-password")
        self.confirmed(q, session)
        ok = False
        try:
            done = hosts.link(address, secret)
            ok = True
        except hosts.Failed as e:
            raise Refused(400, f"host-{e.code}", detail=e.detail) from None
        finally:
            note(action="link", detail=address, by=session["user"], where="page", address=q["address"], ok=ok)
        self.refresh_hosts(wait=True)
        return {"missed": [e for e in done.values() if e]}

    def unlink(self, q, session):
        address = q["body"].get("address")
        if not isinstance(address, str) or address not in hosts.linked():
            raise Refused(400, "unknown")
        self.confirmed(q, session)
        try:
            clean = hosts.unlink(address)
        except subprocess.TimeoutExpired:
            raise Refused(400, "host-unreachable") from None
        note(action="unlink", detail=address, by=session["user"], where="page", address=q["address"], ok=True)
        self.refresh_hosts(wait=True)
        return {"clean": clean}

    def facts(self, q, _):
        """What there is to choose from for a new VM."""
        host = q["body"].get("host")
        if not isinstance(host, str) or host not in hosts.linked():
            raise Refused(400, "unknown")
        make = module("skipper_create")
        r = subprocess.run(hosts.command(host, "facts"), text=True, capture_output=True, timeout=60, stdin=subprocess.DEVNULL)
        if r.returncode:
            raise Refused(400, "host-unreachable", detail=r.stderr.strip()[-300:])
        f, vms = make.parse_facts(r.stdout), self.vm_list()
        vms = module("skipper_mirror").with_it(vms)
        taken = f["name"] | set(vms)
        return {"storage": f["storage"], "bridge": [b for b, _ in f["bridge"]], "memory": f.get("memory"), "cores": f.get("cores"),
                "sizes": make.SIZES, "names": {role: free_name(role, taken) for role in make.SIZES},
                "address": make.next_address({"vms": vms}, make.own_address(host))}  # fmt: skip

    def plan(self, q, _):
        """Looks whether it can be made, without making it."""
        args = new_vm(q["body"], self.vm_list())
        r = subprocess.run([FLEET, "create", *args, "--plan"], text=True, capture_output=True, timeout=90, stdin=subprocess.DEVNULL,
                           env={**os.environ, "SKIPPER_JOB": "plan"})  # fmt: skip
        if r.returncode:
            lines = [x.removeprefix("FOUT: ") for x in r.stderr.strip().splitlines()]
            raise Refused(400, "plan", detail=" ".join(lines)[-500:])
        return json.loads(r.stdout.strip().splitlines()[-1])

    def start(self, q, session):
        b = q["body"]
        action, names = b.get("action"), b.get("names") or []
        if action not in ACTIONS or not isinstance(names, list) or (names and action not in ("os-update", "restart", "switch")):
            raise Refused(400, "unknown")
        # A name never looks like an option.
        vms = self.vm_list()
        known = {n[:-1] for n in vms} if action == "switch" else set(vms)
        if any(not isinstance(n, str) or n not in known for n in names) or (action == "switch" and len(names) != 1):
            raise Refused(400, "unknown")
        commit = None
        if action in ("prepare", "update"):
            commit = self.source.get("commit")
            if not commit or commit != b.get("commit"):
                raise Refused(409, "stale")
        vm = new_vm(b, vms) if action == "create" else None
        if vm:
            names = [vm[1]]
        server = server_of(b) if action == "connect" else ()
        if server:
            names = [server[0]]
        self.confirmed(q, session)
        with self.jobs:
            last = self._last_job()
            if (last and "exit" not in last) or self.active():
                raise Refused(409, "busy")
            job_id = f"{datetime.datetime.now():%Y%m%d-%H%M%S}-{secrets.token_hex(2)}"
            job = {"id": job_id, "action": action, "names": names, "by": session["user"], "at": now(),
                   "steps": steps(action, names, commit, vm, b.get("setup") is True, vms, server), "step": 0}  # fmt: skip
            write(JOBS / f"{job_id}.json", job)
            note(id=job_id, action=action, detail=" ".join(names) or (commit or "")[:7], by=session["user"], where="page", address=q["address"])
            try:
                self.start_unit(job_id)
            except (OSError, RuntimeError) as e:
                job.update(exit=1, end=now())
                write(JOBS / f"{job_id}.json", job)
                (JOBS / f"{job_id}.log").write_text(f"{e}\n")
                note(id=job_id, ok=False)
            for old in sorted(JOBS.glob("*.json"))[:-KEEP_JOBS]:
                old.unlink()
                old.with_suffix(".log").unlink(missing_ok=True)
        if commit:
            threading.Thread(target=self.after, daemon=True).start()
        return {"id": job_id}

    def after(self):
        """Once the new source is in, the page no longer offers it."""
        time.sleep(5)
        with self.looking:
            self.source = {**self.source, **look(fetch=False), "checked": self.source.get("checked")}


def free_name(role, taken):
    """The next name for a role: plc-2b when plc-2a is there, hmi-2 after hmi-1 or scherm-1."""
    taken = {module("skipper_roles").current(n) for n in taken}
    if role in ("plc-sim",):
        return role
    ends = ("a", "b") if role in ("plc", "script") else ("",)
    # Next to one that is doubled, such as conf-1a, comes conf-1b.
    if any(f"{role}-1{x}" in taken for x in "ab"):
        ends = ("a", "b")
    return next(n for i in range(1, 1000) for x in ends if (n := f"{role}-{i}{x}") not in taken)


def page_version():
    return hashlib.sha256(b"".join(p.read_bytes() for p in sorted(PAGE.iterdir()))).hexdigest()[:12]


def certificate():
    """From the authority that also makes those of the other VMs."""
    c = module("skipper_tls").for_node(ETC / "tls", socket.gethostname().split(".")[0], address())
    for name, text in (("cert.pem", c["cert"]), ("key.pem", c["key"])):
        path = RUN / name
        path.unlink(missing_ok=True)
        path.touch(mode=0o600)
        path.write_text(text)
        path.chmod(0o640)  # the group is that of `web`


def address():
    found = subprocess.run(["hostname", "-I"], text=True, capture_output=True).stdout.split()
    return next((a for a in found if ":" not in a), "127.0.0.1")


def serve_worker():
    worker = Worker()
    certificate()

    class Request(socketserver.StreamRequestHandler):
        timeout = 100

        def handle(self):
            try:
                status, body, cookie = worker.handle(json.loads(self.rfile.readline(100_000)))
            except Exception as e:  # noqa: BLE001  one bad request does not stop the rest
                print(f"request: {type(e).__name__}: {e}", flush=True)
                status, body, cookie = 500, {"error": "internal"}, None
            self.wfile.write(json.dumps({"status": status, "body": body, "cookie": cookie}).encode())

    class Server(socketserver.ThreadingMixIn, socketserver.UnixStreamServer):
        daemon_threads = True

    path = RUN / "socket"
    path.unlink(missing_ok=True)
    server = Server(str(path), Request)
    path.chmod(0o660)
    threading.Thread(target=worker.keep_checking, daemon=True).start()
    server.serve_forever()


# --- the side of the network ------------------------------------------------------------------


FILES = {"/": ("manage.html", "text/html"), "/manage.js": ("manage.js", "text/javascript"), "/texts.js": ("texts.js", "text/javascript"),
         "/hosts.js": ("hosts.js", "text/javascript"), "/mirror.js": ("mirror.js", "text/javascript"),
         "/manage.css": ("manage.css", "text/css"), "/logo.svg": ("logo.svg", "image/svg+xml")}  # fmt: skip
COOKIE = "__Host-skipper-manage"


def ask(q):
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as s:
        s.settimeout(120)
        s.connect(str(RUN / "socket"))
        s.sendall(json.dumps(q).encode() + b"\n")
        with s.makefile("rb") as f:
            return json.loads(f.read())


class Web(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    server_version, sys_version = "Skipper", ""
    timeout = 20
    ask = staticmethod(ask)

    def answer(self, status, data, kind, cookie=None):
        self.send_response(status)
        self.send_header("Content-Type", f"{kind}; charset=utf-8")
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Cache-Control", "no-store")
        self.send_header("X-Content-Type-Options", "nosniff")
        self.send_header("Referrer-Policy", "no-referrer")
        self.send_header("Content-Security-Policy", "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; "
                         "connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'")  # fmt: skip
        if cookie is not None:
            age = "" if cookie else "; Max-Age=0"
            self.send_header("Set-Cookie", f"{COOKIE}={cookie}; Path=/; Secure; HttpOnly; SameSite=Strict{age}")
        self.end_headers()
        self.wfile.write(data)

    def error(self, status, error):
        self.close_connection = True
        self.answer(status, json.dumps({"error": error}).encode(), "application/json")

    def do_GET(self):  # noqa: N802
        if self.path in FILES:
            name, kind = FILES[self.path]
            return self.answer(200, (PAGE / name).read_bytes(), kind)
        path, _, query = self.path.partition("?")
        body = dict(p.partition("=")[::2] for p in query.split("&") if p)
        return self.api("GET", path, body)

    def do_POST(self):  # noqa: N802
        # Only from this page, not from another site that the same browser has open.
        if self.headers.get("Origin") != f"https://{self.headers.get('Host')}" or self.headers.get("X-Skipper") != "1":
            return self.error(403, "origin")
        try:
            length = int(self.headers.get("Content-Length", ""))
            if not 0 <= length <= 10_000:
                raise ValueError
            body = json.loads(self.rfile.read(length))
        except ValueError:
            return self.error(400, "unknown")
        return self.api("POST", self.path, body)

    def api(self, method, path, body):
        if not path.startswith("/api/"):
            return self.error(404, "unknown")
        try:
            jar = SimpleCookie(self.headers.get("Cookie", ""))
            token = jar[COOKIE].value if COOKIE in jar else None
        except CookieError:
            token = None
        try:
            a = self.ask({"method": method, "path": path[5:], "body": body, "token": token, "address": self.client_address[0]})
        except (OSError, ValueError):
            return self.error(503, "restarting")  # during an update of this VM itself
        return self.answer(a["status"], json.dumps(a["body"]).encode(), "application/json", a["cookie"])

    def log_message(self, *_):
        pass  # what matters is in the history


class WebServer(http.server.ThreadingHTTPServer):
    daemon_threads = True

    def get_request(self):
        # The handshake happens in the thread of the connection, with its timeout.
        conn, address_ = super().get_request()
        return self.tls.wrap_socket(conn, server_side=True, do_handshake_on_connect=False), address_

    def handle_error(self, request, client_address):
        if not isinstance(sys.exc_info()[1], OSError):  # a browser that does not trust the certificate yet
            super().handle_error(request, client_address)


def serve_web(port=443):
    end = time.monotonic() + 30
    while not (RUN / "socket").exists():  # the worker makes the certificate first
        if time.monotonic() > end:
            sys.exit("the worker does not run")
        time.sleep(0.3)
    server = WebServer(("0.0.0.0", port), Web)
    server.tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    server.tls.minimum_version = ssl.TLSVersion.TLSv1_2
    server.tls.load_cert_chain(RUN / "cert.pem", RUN / "key.pem")
    server.serve_forever()


if __name__ == "__main__":
    what = sys.argv[1]
    if what == "worker":
        serve_worker()
    elif what == "web":
        serve_web()
    elif what == "run":
        sys.exit(run_job(sys.argv[2]))
    elif what == "address":
        print(f"https://{address()}/")
