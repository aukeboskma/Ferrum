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
        page = (Path(__file__).parent / "manage/manage.js").read_text() + (Path(__file__).parent / "manage/manage.html").read_text()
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
