"""The management page: who gets in, what can be started, and what it says about updates.
Run with: python3 deploy/fleet/test_manage.py"""

import contextlib
import json
import os
import re
import subprocess
import sys
import tempfile
import threading
import time
import unittest
import urllib.error
import urllib.request
from pathlib import Path
from unittest import mock

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).parent))
import skipper_manage as manage  # noqa: E402

COMMIT = "c" * 40


class Lab(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        d = self.d = Path(tmp.name)
        for x in ("etc", "run", "data", "data/backups"):
            (d / x).mkdir()
        p = mock.patch.multiple(
            manage, ETC=d / "etc", SOURCE=d / "etc/source.json", DATA=d / "data", JOBS=d / "data/jobs", HISTORY=d / "data/history.jsonl",
            BACKUPS=d / "data/backups", RUN=d / "run", SESSIONS=d / "run/sessions.json",
            shadow=lambda name: {"auke": "stored", "eva": "stored"}.get(name), password_ok=lambda n, p: n in ("auke", "eva") and p == "right",
        )  # fmt: skip
        p.start()
        self.addCleanup(p.stop)
        (d / "etc/source.json").write_text(json.dumps({"repo": "/home/auke/Skipper", "user": "auke"}))
        (d / "etc/fleet.json").write_text(json.dumps({"vms": {n: {} for n in ("conf-1", "plc-1a", "plc-1b")}}))
        self.started, self.active = [], False
        self.w = manage.Worker(start=self.started.append, active=lambda: self.active)
        self.w.refresh = lambda: None
        self.w.after = lambda: None
        self.w.source = {"commit": COMMIT}

    def ask(self, method, path, body=None, token=None, address="192.0.2.5"):
        return self.w.handle({"method": method, "path": path, "body": body or {}, "token": token, "address": address})

    def login(self):
        status, _, token = self.ask("POST", "login", {"user": "auke", "password": "right"})
        self.assertEqual(status, 200)
        return token


class Entrance(Lab):
    def test_nothing_without_a_session(self):
        for method, path in [("GET", "state"), ("GET", "log"), ("POST", "check"), ("POST", "start"), ("POST", "logout")]:
            for token in (None, "", "x"):
                self.assertEqual(self.ask(method, path, {"action": "backup"}, token)[:2], (401, {"error": "session"}))
        self.assertEqual(self.started, [])

    def test_a_pause_after_wrong_passwords(self):
        for _ in range(manage.LOCK_ADDRESS):
            self.assertEqual(self.ask("POST", "login", {"user": "auke", "password": "x"})[0], 401)
        status, body, _ = self.ask("POST", "login", {"user": "auke", "password": "right"})
        self.assertEqual((status, body["error"]), (429, "locked"))
        # Somebody else can still get in.
        self.assertEqual(self.ask("POST", "login", {"user": "auke", "password": "right"}, address="192.0.2.6")[0], 200)

    def test_a_password_typed_as_name_is_not_kept(self):
        self.ask("POST", "login", {"user": "MySecret1", "password": "x"})
        self.assertNotIn("MySecret1", manage.HISTORY.read_text())

    def test_sessions_survive_a_restart_but_not_logout_or_time(self):
        token = self.login()
        self.assertNotIn(token, manage.SESSIONS.read_text())
        self.w.door = manage.Door()
        self.assertEqual(self.ask("GET", "state", token=token)[0], 200)
        with mock.patch.object(manage, "shadow", lambda name: None):  # may no longer use sudo
            self.assertEqual(self.ask("GET", "state", token=token)[0], 401)
        other = self.login()
        self.assertEqual(self.ask("POST", "logout", token=token)[2], "")
        self.assertEqual(self.ask("GET", "state", token=token)[0], 401)
        with mock.patch.object(manage.time, "time", lambda t=time.time: t() + manage.SESSION):
            self.assertEqual(self.ask("GET", "state", token=other)[0], 401)


class Starting(Lab):
    def start(self, token, **body):
        return self.ask("POST", "start", body, token)[:2]

    def test_only_known_work(self):
        token = self.login()
        for body in [{"action": "restore"}, {"action": ["backup"]}, {"action": "backup", "names": ["conf-1"]}, {"action": "os-update", "names": ["--help"]},
                     {"action": "os-update", "names": "conf-1"}, {"action": "os-update", "names": [["conf-1"]]}, {"action": "switch"}, {"action": "switch", "names": ["plc-1a"]}]:  # fmt: skip
            self.assertEqual(self.start(token, **body)[0], 400, body)
        self.assertEqual(self.started, [])
        self.assertEqual(self.start(token, action="switch", names=["plc-1"])[0], 200)
        job = manage.read(manage.JOBS / f"{self.started[0]}.json")
        self.assertEqual(job["steps"], [["switch", [manage.FLEET, "switch", "plc-1"]]])

    def test_an_update_is_what_was_shown(self):
        token = self.login()
        self.assertEqual(self.start(token, action="update", commit="d" * 40), (409, {"error": "stale"}))
        self.assertEqual(self.start(token, action="update"), (409, {"error": "stale"}))
        self.assertEqual(self.start(token, action="update", commit=COMMIT)[0], 200)
        steps = manage.read(manage.JOBS / f"{self.started[0]}.json")["steps"]
        self.assertEqual([s[0] for s in steps], ["fetch", "build", "rollout"])
        self.assertEqual(steps[0][1][-1], COMMIT)

    def test_one_at_a_time(self):
        token = self.login()
        self.start(token, action="backup")
        self.active = True
        self.assertEqual(self.start(token, action="backup"), (409, {"error": "busy"}))
        # This VM went off halfway.
        self.active = False
        self.assertEqual(self.ask("GET", "state", token=token)[1]["job"]["exit"], -1)
        self.assertEqual(self.start(token, action="backup")[0], 200)

    def test_the_password_again_after_a_while(self):
        token = self.login()
        with mock.patch.object(manage.time, "time", lambda t=time.time: t() + manage.FRESH):
            self.assertFalse(self.ask("GET", "state", token=token)[1]["fresh"])
            self.assertEqual(self.start(token, action="backup"), (403, {"error": "password"}))
            self.assertEqual(self.start(token, action="backup", password="x"), (401, {"error": "wrong"}))
            self.assertEqual(self.start(token, action="backup", password="right")[0], 200)
            self.assertTrue(self.ask("GET", "state", token=token)[1]["fresh"])

    def test_a_job_stops_at_the_first_mistake(self):
        token = self.login()
        self.start(token, action="backup")
        path = manage.JOBS / f"{self.started[0]}.json"
        py = lambda code: [sys.executable, "-c", code]  # noqa: E731
        job = manage.read(path) | {"steps": [["a", py("print('één')")], ["b", py("import sys; sys.exit('no')")], ["c", py("print('never')")]]}
        path.write_text(json.dumps(job))
        self.assertEqual(manage.run_job(job["id"]), 1)
        state = self.ask("GET", "state", token=token)[1]
        self.assertEqual((state["job"]["exit"], state["job"]["step"]), (1, 1))
        h = state["history"][0]
        self.assertEqual((h["action"], h["by"], h["address"], h["ok"]), ("backup", "auke", "192.0.2.5", False))
        text, at = "", 0
        with mock.patch.object(manage, "FLEET", "x"):
            while (a := self.ask("GET", "log", {"job": job["id"], "from": str(at)}, token)[1])["text"]:
                text, at = text + a["text"], a["next"]
        self.assertEqual(text, "één\nno\n")
        for bad in ("../etc/source", "", job["id"] + "/"):
            self.assertEqual(self.ask("GET", "log", {"job": bad}, token)[0], 404)

    def test_restarting(self):
        self.assertEqual(manage.steps("restart", ["plc-1a"], None)[0][1][1:], ["restart", "plc-1a"])
        self.assertEqual(manage.steps("restart-self", [], None)[0][1][1:], ["restart", "--self"])
        token = self.login()
        self.assertEqual(self.start(token, action="restart", names=["--self"])[0], 400)
        self.assertEqual(self.start(token, action="restart-self", names=["conf-1"])[0], 400)
        self.assertEqual(self.start(token, action="restart", names=["conf-1"])[0], 200)
        self.assertIn("reboot", self.ask("GET", "state", token=token)[1]["own"])

    def test_a_failure_that_was_put_right_later(self):
        job = {"id": "20261226-094500-abcd", "action": "create", "names": ["ide-1"], "step": 1, "exit": 1, "at": "2026-12-26T09:45:00+01:00",
               "end": "2026-12-26T09:50:00+01:00", "steps": [["create", []], ["apply", []]]}  # fmt: skip
        e = {"action": "apply", "detail": "", "by": "auke", "where": "terminal", "ok": True, "at": "2026-12-26T09:20:00+00:00"}
        self.assertEqual(manage.solved(job, [e])["by"], "auke")
        for other in ({"ok": False}, {"detail": "plc-1a"}, {"at": "2026-12-26T09:40:00+01:00"}, {"action": "backup"}):
            self.assertIsNone(manage.solved(job, [{**e, **other}]))
        self.assertIsNone(manage.solved({**job, "step": 0}, [e]))
        self.assertIsNone(manage.solved({**job, "exit": 0}, [e]))
        manage.write(manage.JOBS / f"{job['id']}.json", job)
        token = self.login()
        self.assertEqual(self.ask("GET", "state", token=token)[1]["job"]["id"], job["id"])
        self.ask("POST", "close", {"job": job["id"]}, token)
        self.assertIsNone(self.ask("GET", "state", token=token)[1]["job"])

    def test_typed_commands_are_in_the_history(self):
        with mock.patch.dict(os.environ, {"SUDO_USER": "eva"}):
            os.environ.pop("SKIPPER_JOB", None)
            with contextlib.suppress(SystemExit), manage.recorded("switch", "plc-1"):
                sys.exit(None)
            with self.assertRaises(ValueError), manage.recorded("backup"):
                raise ValueError
            with mock.patch.dict(os.environ, {"SKIPPER_JOB": "x"}), manage.recorded("demo"):
                pass
        self.assertEqual([(h["action"], h["by"], h["ok"]) for h in manage.history()], [("backup", "eva", False), ("switch", "eva", True)])


class NewVm(Lab):
    VM = {"host": "192.0.2.10", "name": "hmi-2", "address": "192.0.2.80", "storage": "local-lvm", "bridge": "vmbr0", "cores": 2, "memory": 2048, "disk": 20}

    def setUp(self):
        super().setUp()
        p = mock.patch.object(manage.hosts, "linked", lambda: {"192.0.2.10": {"node": "pve1", "cluster": None}})
        p.start()
        self.addCleanup(p.stop)

    def start(self, token, **vm):
        return self.ask("POST", "start", {"action": "create", "vm": {**self.VM, **vm}, "setup": True}, token)[:2]

    def test_only_what_makes_sense(self):
        token = self.login()
        for wrong in ({"host": "192.0.2.11"}, {"name": "conf-1"}, {"name": "--plan"}, {"name": "x y"}, {"address": "x"}, {"storage": "a:0,import-from=/etc/shadow"},
                      {"bridge": "vmbr0,tag=1"}, {"cores": "2"}, {"cores": 0}, {"memory": True}, {"disk": 10**9}):  # fmt: skip
            self.assertEqual(self.start(token, **wrong)[0], 400, wrong)
        self.assertEqual(self.ask("POST", "start", {"action": "create"}, token)[0], 400)
        self.assertEqual(self.started, [])
        self.assertEqual(self.start(token)[0], 200)
        steps = manage.read(manage.JOBS / f"{self.started[0]}.json")["steps"]
        self.assertEqual([s[0] for s in steps], ["create", "apply"])
        self.assertEqual(steps[0][1][1:6], ["create", "192.0.2.10", "hmi-2", "--first", "192.0.2.80"])
        self.assertIn("hmi-2", manage.HISTORY.read_text())

    def test_an_update_server(self):
        token = self.login()
        made = {"name": "update-1", "address": "192.0.2.90", "host": "192.0.2.10", "code": "x"}
        mirror = manage.module("skipper_mirror")
        code = "-".join(["0123abcd"] * 8)
        go = lambda action="connect", **b: self.ask("POST", "start", {"action": action, **b}, token)[:2]  # noqa: E731
        steps = lambda: manage.read(manage.JOBS / f"{self.started[-1]}.json")["steps"]  # noqa: E731

        def with_made(server):
            mirror.made = lambda: server
            real = module
            return mock.patch.object(manage, "module", lambda name: mirror if name == "skipper_mirror" else real(name))

        module = manage.module
        with with_made(None):
            for wrong in ({}, {"address": "192.0.2.5"}, {"address": "192.0.2.5", "code": code[:-1]}, {"address": "--code", "code": code}, {"address": "192.0.2.5", "code": code + "\n--x"}):
                self.assertEqual(go(**wrong)[0], 400, wrong)
            self.assertEqual(go(address="192.0.2.5", code=f" {code}\n")[0], 200)
        self.assertEqual(steps(), [["connect", [manage.FLEET, "update-server", "192.0.2.5", "--code", code]], ["apply", [manage.FLEET, "apply"]], ["mirror-check", [manage.FLEET, "update-server", "check"]]])
        with with_made(made):
            self.assertEqual(go("connect")[0], 200)
            self.assertEqual(steps()[0][1], [manage.FLEET, "update-server", "192.0.2.90"])
            self.assertEqual(go(address="192.0.2.5")[0], 400)
        # Made like another VM, and then connected.
        self.assertEqual(self.start(token, name="update-1", address="192.0.2.90")[0], 200)
        self.assertEqual([s[0] for s in steps()], ["create", "connect", "apply", "mirror-check"])
        self.assertEqual(steps()[1][1], [manage.FLEET, "update-server", "192.0.2.90"])

    def test_the_password_of_proxmox_is_not_kept(self):
        token = self.login()

        def link(address, password):
            self.assertEqual(password, "TopSecret")
            raise manage.hosts.Failed("password")

        with mock.patch.object(manage.hosts, "link", link):
            self.assertEqual(self.ask("POST", "link", {"address": "192.0.2.10", "root": "TopSecret"}, token)[:2], (400, {"error": "host-password", "detail": ""}))
        for f in self.d.rglob("*"):
            self.assertFalse(f.is_file() and "TopSecret" in f.read_text(), f)
        self.assertFalse(manage.history()[0]["ok"])

    def test_names(self):
        free = lambda role, *taken: manage.free_name(role, set(taken))  # noqa: E731
        self.assertEqual([free("hmi"), free("hmi", "hmi-1"), free("plc", "plc-1a"), free("plc", "plc-1a", "plc-1b")], ["hmi-1", "hmi-2", "plc-1b", "plc-2a"])
        self.assertEqual([free("conf"), free("conf", "conf-1a"), free("plc-sim")], ["conf-1", "conf-1b", "plc-sim"])
        self.assertEqual([free("hmi", "scherm-1"), free("witness", "stem-1")], ["hmi-2", "witness-2"])


class Hosts(unittest.TestCase):
    ANSWER = {
        "about": "pve1\nabc", "node": '{"memory": {"used": 95, "total": 100}, "rootfs": {"used": 1, "total": 4}, "cpuinfo": {"cpus": 8}, "loadavg": ["1.0", "0", "0"], "pveversion": "pve-manager/9.0.3/x"}',
        "resources": json.dumps([{"type": "node", "node": "pve1", "cpu": 0.5}, {"type": "qemu", "node": "pve1", "name": "plc-1a", "status": "running", "cpu": 0.25, "maxcpu": 2, "mem": 1, "maxmem": 2},
                                 {"type": "qemu", "node": "pve2", "name": "other", "status": "running"}]),  # fmt: skip
        "storage": '[{"storage": "local-lvm", "active": 1, "used": 96, "total": 100}, {"storage": "nas", "active": 0}]',
        "disks": '[{"devpath": "/dev/sda", "health": "PASSED", "wearout": 5}, {"devpath": "/dev/sdb", "health": "FAILED!", "wearout": "N/A"}, {"devpath": "/dev/sdc", "health": "SMART Disabled"}]',
        "cluster": '[{"type": "cluster", "quorate": 0}, {"type": "node", "name": "pve2", "online": 0}]', "pools": "rpool\tDEGRADED\ntank\tONLINE",
        "failed": "x.service loaded failed failed X", "tasks": '[{"type": "vzdump", "id": "", "status": "no space", "starttime": 5}]',
        "rrd": json.dumps([{"time": 900 * i + j, "cpu": 0.9, "iowait": 0, "memused": 1, "memtotal": 2} for i in range(8) for j in (0, 60)] + [{"time": 9000}]),
        "journal": "\n".join(json.dumps({"MESSAGE": m, "SYSLOG_IDENTIFIER": "kernel", "_TRANSPORT": "kernel", "__REALTIME_TIMESTAMP": "5000000"}) for m in ("I/O error, dev sda, sector 1", "I/O error, dev sda, sector 22", "harmless")),
    }  # fmt: skip

    def text(self, **change):
        return "".join(f"\n== {k}\n{v}\n" for k, v in {**self.ANSWER, **change}.items())

    def test_what_is_wrong(self):
        h = manage.hosts.read(self.text())
        found = {(p["key"], p.get("name"), p["level"]) for p in h["problems"]}
        self.assertEqual(found, {("quorum", None, "bad"), ("node-away", "pve2", "bad"), ("disk-worn", "/dev/sda", "warn"), ("disk", "/dev/sdb", "bad"), ("pool", "rpool", "bad"),
                                 ("storage-full", "local-lvm", "bad"), ("storage-away", "nas", "bad"), ("memory", None, "warn"), ("cpu", None, "warn"), ("service", "x.service", "warn"),
                                 ("task", "vzdump", "warn"), ("kernel", None, "bad")})  # fmt: skip
        self.assertEqual((h["cpu"], h["proxmox"], [v["name"] for v in h["vms"]], len(h["day"])), (50.0, "9.0.3", ["plc-1a"], 8))
        self.assertEqual([(e["count"], e["text"][-2:]) for e in h["journal"]], [(2, "22"), (1, "ss")])
        # The page has words for all of them.
        texts = (Path(__file__).parent / "manage/texts.js").read_text()
        for key in {p["key"] for p in h["problems"]} | {"no-answer", "wait"}:
            self.assertEqual(texts.count(f"'problem.{key}'"), 2, key)

    def test_half_an_answer_is_still_shown(self):
        h = manage.hosts.read("\n== about\npve1\nabc\n== node\n== rrd\nnot json\n", disks=[{"name": "a", "health": "OK", "left": 3}])
        self.assertEqual([p["key"] for p in h["problems"]], ["no-answer", "disk-worn"])

    def test_members(self):
        text = '{"nodename": "pve1", "cluster": {"name": "lab"}, "nodelist": {"pve1": {"ip": "192.0.2.1"}, "pve2": {"ip": "192.0.2.2"}, "x": {}}}'
        self.assertEqual(manage.hosts.members(text), ({"pve1": "192.0.2.1", "pve2": "192.0.2.2"}, "lab"))
        self.assertEqual(manage.hosts.members('{"nodename": "pve1", "version": 3}'), ({}, None))
        self.assertEqual(manage.hosts.members(""), ({}, None))

    def test_the_key_can_do_nothing_else(self):
        script = Path(__file__).parent.parent / "proxmox/skipper-host.sh"
        good = "make plc-3a 2 1536 20 192.0.2.80/24 192.0.2.1 192.0.2.1 local-lvm vmbr0 skipper-fleet"
        for asked in ("", "bash", "updates", "updates $(id)", "updates 192.0.2.1/../x", "sh -c id", "status;id", "facts $(id)", good.replace("local-lvm", "x:0,import-from=/etc/shadow"), good.replace("vmbr0", "vmbr0,x=1"),
                      good.replace("skipper-fleet", "root"), good + " x"):  # fmt: skip
            r = subprocess.run(["bash", str(script)], env={"SSH_ORIGINAL_COMMAND": asked, "PATH": os.environ["PATH"]}, capture_output=True, text=True)
            self.assertIn("FOUT: ", r.stderr, asked)
            self.assertNotIn("skipper-vm.sh", r.stderr, asked)
        r = subprocess.run(["bash", str(script)], env={"SSH_ORIGINAL_COMMAND": good, "PATH": os.environ["PATH"]}, capture_output=True, text=True)
        self.assertIn("skipper-vm.sh", r.stderr)  # it is not on this machine


class Updates(Lab):
    def git(self, where, *args):
        env = {**os.environ, "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_AUTHOR_NAME": "a", "GIT_AUTHOR_EMAIL": "a", "GIT_COMMITTER_NAME": "a", "GIT_COMMITTER_EMAIL": "a"}
        return subprocess.run(["git", "-C", where, *args], check=True, text=True, capture_output=True, env=env).stdout.strip()

    def commit(self, files):
        for name, text in files.items():
            path = self.d / "origin" / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text) if text else path.unlink()
        self.git(self.d / "origin", "add", "-A")
        self.git(self.d / "origin", "commit", "-qm", "x")

    def test_what_is_new(self):
        (self.d / "origin").mkdir()
        self.git(self.d / "origin", "init", "-q", "-b", "main")
        self.commit({"changelog.d/old.md": "### Toegevoegd\n- Oud.\n", "CHANGELOG.md": "# x\n"})
        self.git(self.d, "clone", "-q", "origin", "clone")
        (self.d / "etc/source.json").write_text(json.dumps({"repo": str(self.d / "clone"), "user": "u"}))
        plain = lambda user, *cmd, timeout=90: subprocess.run(cmd, text=True, capture_output=True, timeout=timeout)  # noqa: E731
        with mock.patch.object(manage, "as_owner", plain):
            self.assertEqual((manage.look()["behind"], manage.look()["changes"]), (0, []))
            # A release moves the old entry; that is not news.
            self.commit({"changelog.d/old.md": "", "CHANGELOG.md": "# x\n### Toegevoegd\n- Oud.\n",
                         "changelog.d/new.md": "### Opgelost\n- Een regel\n  en de rest.\n- Nog een.\n", "changelog.d/README.md": "- niet dit\n"})  # fmt: skip
            s = manage.look()
            self.assertEqual((s["error"], s["behind"], s["commit"]), (None, 1, self.git(self.d / "origin", "rev-parse", "HEAD")))
            self.assertEqual(s["changes"], [{"kind": "Opgelost", "text": "Een regel en de rest."}, {"kind": "Opgelost", "text": "Nog een."}])
            # An update server that has lost GitHub looks up to date, and is not.
            fresh, old = {"ok": True, "at": manage.now()}, {"ok": False, "at": "2026-01-02T03:04:05+01:00"}
            for m, error in ((fresh, None), (old, "old-mirror"), ({"ok": False, "at": ""}, "old-mirror"), (None, None)):
                with mock.patch.object(manage, "mirror", lambda m=m: m):
                    self.assertEqual(manage.look()["error"], error)
            # Without a connection it still knows what it saw last.
            (self.d / "origin").rename(self.d / "away")
            s = manage.look()
            self.assertEqual((s["error"], s["behind"], "checked" in s), ("no-connection", 1, False))


class Network(Lab):
    """The https side, without the encryption."""

    def setUp(self):
        super().setUp()
        self.seen = []

        class Web(manage.Web):
            def handle(web):  # noqa: N805
                with contextlib.suppress(OSError):
                    super().handle()

        Web.ask = staticmethod(lambda q: self.seen.append(q) or {"status": 200, "body": {}, "cookie": "tok"})
        server = manage.http.server.ThreadingHTTPServer(("127.0.0.1", 0), Web)
        self.url = f"127.0.0.1:{server.server_port}"
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)

    def send(self, path, data=None, **headers):
        try:
            with urllib.request.urlopen(urllib.request.Request(f"http://{self.url}{path}", data, headers), timeout=5) as r:
                return r.status, r.headers, r.read()
        except urllib.error.HTTPError as e:
            return e.code, e.headers, e.read()

    def test_only_from_the_page_itself(self):
        good = {"Origin": f"https://{self.url}", "X-Skipper": "1"}
        self.assertEqual(self.send("/api/start", b"{}")[0], 403)
        self.assertEqual(self.send("/api/start", b"{}", **{**good, "Origin": "https://evil.example"})[0], 403)
        self.assertEqual(self.send("/api/start", b"{}", Origin=good["Origin"])[0], 403)
        self.assertEqual(self.send("/api/start", b"x", **good)[0], 400)
        self.assertEqual(self.send("/api/start", b"{}" + b" " * 20000, **good)[0], 400)
        self.assertEqual(self.seen, [])
        status, headers, _ = self.send("/api/start", b'{"action":"backup"}', **good, Cookie=f"{manage.COOKIE}=abc")
        self.assertEqual((status, self.seen[0]["token"], self.seen[0]["address"]), (200, "abc", "127.0.0.1"))
        for word in ("Secure", "HttpOnly", "SameSite=Strict"):
            self.assertIn(word, headers["Set-Cookie"])

    def test_only_the_files_of_the_page(self):
        with mock.patch.object(manage, "PAGE", Path(__file__).parent / "manage"):
            status, headers, body = self.send("/")
            self.assertEqual(status, 200)
            self.assertIn("default-src 'none'", headers["Content-Security-Policy"])
            self.assertIn(b"manage.js", body)
            for path in ("/../skipper_manage.py", "/etc/passwd", "/manage.html/", "/api"):
                self.assertEqual(self.send(path)[0], 404, path)


class Texts(unittest.TestCase):
    def test_every_language_is_complete(self):
        text = (Path(__file__).parent / "manage/texts.js").read_text()
        nl, en = (set(re.findall(r"'([a-z_.A-Z-]+)': '", part)) for part in text.split("\n  en: {"))
        self.assertEqual(nl, en)
        page = (Path(__file__).parent / "manage/manage.js").read_text() + (Path(__file__).parent / "manage/hosts.js").read_text() + (Path(__file__).parent / "manage/mirror.js").read_text() + (Path(__file__).parent / "manage/manage.html").read_text()
        used = set(re.findall(r"(?<![\w.])t\('([\w.-]+)'[,)]", page)) | set(re.findall(r'data-t="([^"]+)"', page))
        self.assertEqual(used - nl, set())
        for a in manage.ACTIONS:
            self.assertLessEqual({f"action.{a}", f"ask.{a}", f"ask.{a}_text"}, nl)


class Account(unittest.TestCase):
    def test_crypt(self):
        stored = "$6$saltstring$svn8UoSVapNtMuq1ukKS4tPQd8iKwSMHWjl/O817G3uBnIFNjnQJuesI68u4OTLiBFdcbYEdFCoEOfaS35inz1"
        with mock.patch.object(manage, "shadow", lambda name: stored if name == "auke" else None):
            self.assertTrue(manage.password_ok("auke", "Hello world!"))
            self.assertFalse(manage.password_ok("auke", "Hello world"))
            self.assertFalse(manage.password_ok("eva", "Hello world!"))
            self.assertFalse(manage.password_ok("auke", ""))


if __name__ == "__main__":
    unittest.main()
