"""The order in which `skipper-fleet` touches the servers of a pair, without real VMs.
Run with: python3 deploy/fleet/test_fleet.py"""

import argparse
import contextlib
import importlib.machinery
import importlib.util
import io
import json
import sys
import tempfile
import tarfile
import tempfile
import tomllib
import unittest
from pathlib import Path
from unittest import mock

sys.dont_write_bytecode = True


def load(name):
    loader = importlib.machinery.SourceFileLoader(name, str(Path(__file__).with_name(f"skipper-{name}")))
    module = importlib.util.module_from_spec(importlib.util.spec_from_loader(name, loader))
    loader.exec_module(module)
    return module


fleet, node = load("fleet"), load("node")
fleet.SHARE = node.SHARE = Path(__file__).parent
sys.path.insert(0, str(Path(__file__).parent))
sys.dont_write_bytecode = True
import skipper_create  # noqa: E402

VMS = {"conf-1": "conf", "hist-1": "hist", "plc-1a": "plc", "plc-1b": "plc", "dwh-1": "dwh"}


class Monitoring(unittest.TestCase):
    def settings(self, name):
        vms = {**VMS, "hmi-1": "hmi"}
        f = {"vms": {n: {"role": r, "address": n} for n, r in vms.items()}, "db_password": "pw", "user": {}}
        return fleet.node_settings(f, name)

    def test_every_vm_reaches_the_monitoring_database(self):
        conf = self.settings("conf-1")
        self.assertEqual(sorted(conf["allow"]), ["conf-1", "dwh-1", "hist-1", "hmi-1", "plc-1a", "plc-1b"])
        self.assertEqual(self.settings("hist-1")["hosts"]["monitor"], "conf-1")

    def test_connections_of_a_database(self):
        for said, found in (("96 297\n", [96, 297]), ("", None)):
            with mock.patch.object(node.subprocess, "run", return_value=argparse.Namespace(stdout=said)):
                self.assertEqual(node.connections(), found)
        f = {"vms": {"conf-1": {"role": "conf", "address": "x"}}}
        st = {"role": "conf", "down": [], "connections": [96, 297]}
        with mock.patch.object(fleet, "status", return_value=st):
            self.assertEqual(fleet.overview(f, None)["vms"][0]["connections"], [96, 297])
            out = io.StringIO()
            with mock.patch.object(fleet, "load", return_value=f), contextlib.redirect_stdout(out):
                fleet.cmd_list(argparse.Namespace(json=False))
        self.assertIn("conf-1 96 van 297 in gebruik, 201 vrij", out.getvalue())

    def test_the_databases_have_room_for_every_vm(self):
        self.assertEqual(self.settings("conf-1")["connections"], 300)
        many = {"vms": {f"plc-{i}{x}": {"role": "plc", "address": "x"} for i in range(30) for x in "ab"}}
        self.assertEqual(fleet.connections(many), 1900)
        for error, holder in (("FATAL:  sorry, too many clients already", "!"), ("FATAL:  remaining connection slots are reserved for roles with the SUPERUSER attribute", "!"), ("timeout", "?")):
            r = argparse.Namespace(returncode=2, stderr=error, stdout="")
            with mock.patch.object(node.subprocess, "run", return_value=r), mock.patch.object(node, "conn", lambda *_: ""):
                self.assertEqual(node.lease_holder({"pair": "plc-1"}), holder)
        self.assertIn("vrije verbindingen", fleet.problem({"role": "plc", "down": [], "holder": "?", "full": True}))

    def test_agent_settings_per_role(self):
        a = tomllib.loads(node.agent_toml(self.settings("plc-1a")))
        self.assertEqual((a["node"], a["role"], a["services"]), ("plc-1a", "plc", ["skipper-runtime"]))
        self.assertIn("host=conf-1", a["conn"])
        self.assertNotIn("postgres", a)
        h = tomllib.loads(node.agent_toml(self.settings("hist-1")))
        self.assertEqual(h["services"], ["postgresql"])
        self.assertIn("host=127.0.0.1", h["postgres"])

    def test_runtime_reports_to_the_monitoring_database(self):
        s = self.settings("plc-1a")
        s["user"] = {"name": "u", "hash": "h"}
        t = tomllib.loads(node.runtime_toml(s))
        self.assertIn("dbname=skipper_monitor", t["monitor"]["conn"])
        del s["hosts"]["monitor"]  # settings from before the monitoring
        self.assertIn("host=conf-1", tomllib.loads(node.runtime_toml(s))["monitor"]["conn"])


class ScreenServer(unittest.TestCase):
    def toml(self, name, extra=""):
        vms = {**VMS, "hmi-1": "hmi"}
        f = {"vms": {n: {"role": r, "address": f"addr-{n}"} for n, r in vms.items()}, "db_password": "pw",
             "user": {"name": "u", "hash": "h"}}  # fmt: skip
        with mock.patch.object(fleet, "EXTRA", mock.Mock(exists=lambda: True, read_text=lambda: extra)):
            return tomllib.loads(node.runtime_toml(fleet.node_settings(f, name)))

    def test_dutch_and_names_of_the_database_servers(self):
        t = self.toml("hmi-1")
        self.assertEqual(t["i18n"], {"default_language": "nl"})
        self.assertEqual(t["environments"]["servers"], {"addr-conf-1": "conf-1", "addr-hist-1": "hist-1"})
        # A change there means a switch-over.
        self.assertNotIn("i18n", self.toml("plc-1a"))

    def test_plc_servers_know_the_screen_servers(self):
        self.assertEqual(self.toml("plc-1a")["api"]["screens"], ["https://addr-hmi-1:8443"])
        self.assertNotIn("screens", self.toml("hmi-1")["api"])
        # Without a screen server they keep their own screens.
        f = {"vms": {n: {"role": r, "address": n} for n, r in VMS.items()}, "db_password": "pw", "user": {"name": "u", "hash": "h"}}
        self.assertNotIn("screens", tomllib.loads(node.runtime_toml(fleet.node_settings(f, "plc-1a")))["api"])

    def test_own_settings_win(self):
        t = self.toml("hmi-1", '[i18n]\ndefault_language = "de"\n[environments]\nenabled = false\n')
        self.assertEqual((t["i18n"]["default_language"], t["environments"]), ("de", {"enabled": False}))


class EngineeringServer(unittest.TestCase):
    def setUp(self):
        vms = {**VMS, "hmi-1": "hmi", "hmi-2": "hmi", "ide-1": "ide"}
        self.list = {"vms": {n: {"role": r, "address": f"addr-{n}"} for n, r in vms.items()}, "db_password": "pw",
                     "user": {"name": "u", "hash": "h"}}  # fmt: skip

    def toml(self, name):
        return tomllib.loads(node.runtime_toml(fleet.node_settings(self.list, name)))

    def test_engineering_leaves_the_screen_servers_once_the_other_one_works(self):
        fleet.check_list(self.list)
        self.assertNotIn("engineering", self.toml("hmi-1")["api"])
        self.list["vms"]["ide-1"]["ready"] = True
        for n in ("hmi-1", "hmi-2"):
            self.assertEqual(self.toml(n)["api"]["engineering"], "https://addr-ide-1:8443")
        for n in ("ide-1", "plc-1a"):
            self.assertNotIn("engineering", self.toml(n)["api"])
        # Without it they do engineering again.
        del self.list["vms"]["ide-1"]
        self.assertNotIn("engineering", self.toml("hmi-1")["api"])

    def test_what_it_is_itself(self):
        t = self.toml("ide-1")
        self.assertEqual((t["config_db"]["node"], t["config_db"]["screen"]), ("ide-1", True))
        self.assertEqual((t["api"]["discovery"], t["i18n"]["default_language"]), (False, "nl"))
        self.assertIn("addr-conf-1", t["environments"]["servers"])
        for db in ("conf-1", "hist-1"):
            self.assertIn("addr-ide-1", fleet.node_settings(self.list, db)["allow"])
        # Operators do not go there.
        self.assertEqual(self.toml("plc-1a")["api"]["screens"], ["https://addr-hmi-1:8443", "https://addr-hmi-2:8443"])

    def test_one_and_only_with_a_screen_server(self):
        self.list["vms"]["ide-2"] = {"role": "ide", "address": "x"}
        with self.assertRaises(fleet.Failed):
            fleet.check_list(self.list)
        del self.list["vms"]["ide-2"], self.list["vms"]["hmi-1"], self.list["vms"]["hmi-2"]
        with self.assertRaises(fleet.Failed):
            fleet.check_list(self.list)

    def move(self, answers):
        log = []

        def remote(address, command, data=None, **_):
            log.append((address, command.removeprefix("skipper-node "), data))
            r = answers.get((address, command.removeprefix("skipper-node ")), b"")
            if r is None:
                raise fleet.Failed("no")
            return mock.Mock(returncode=0, stdout=r)

        with mock.patch.object(fleet, "remote", remote), contextlib.redirect_stdout(io.StringIO()):
            fleet.move_environments(self.list)
        return log

    def test_extra_environments_go_along(self):
        self.assertEqual(self.move({}), [])  # not set up yet
        self.list["vms"]["ide-1"]["ready"] = True
        start = "systemctl start skipper-runtime"
        self.assertEqual(self.move({("addr-hmi-1", "environments-out"): b"tar"}), [
            ("addr-hmi-1", "environments-out", None), ("addr-ide-1", "environments-in", b"tar"),
            ("addr-hmi-1", "environments-gone", None), ("addr-hmi-1", start, None),
            ("addr-ide-1", "check", None), ("addr-hmi-1", "check", None),
            ("addr-hmi-2", "environments-out", None), ("addr-hmi-2", start, None),
        ])  # fmt: skip

    def test_they_stay_when_the_other_server_refuses(self):
        self.list["vms"]["ide-1"]["ready"] = True
        with mock.patch.object(fleet, "say"), self.assertRaises(fleet.Failed):
            self.move({("addr-hmi-1", "environments-out"): b"tar", ("addr-ide-1", "environments-in"): None})

    def test_files_on_both_sides(self):
        def make(d, name, port):
            (d / name / "spool").mkdir(parents=True)
            (d / name / "environment.json").write_text(json.dumps({"id": name, "port": port}))

        calls = []
        own = node.run

        def run(*cmd, **kw):
            calls.append(cmd[:2])
            return own(*cmd, **kw) if cmd[0] == "tar" else None

        with tempfile.TemporaryDirectory() as a, tempfile.TemporaryDirectory() as b, mock.patch.object(node, "run", run):
            a, b = Path(a) / "environments", Path(b) / "environments"
            with tempfile.TemporaryFile() as out, mock.patch.object(node, "ENVIRONMENTS", a), contextlib.redirect_stdout(out):
                node.environments_out()
                self.assertEqual(calls, [])  # nothing there, so Skipper goes on
            make(a, "sim", 8444)
            make(a, "test", 8445)
            make(b, "other", 8444)
            tar = Path(a.parent) / "x.tar"
            with mock.patch.object(node, "ENVIRONMENTS", a), tar.open("wb") as out:
                with mock.patch.object(node, "run", lambda *c, **k: run(*c, **({"stdout": out} if c[0] == "tar" else {}))):
                    node.environments_out()
            with mock.patch.object(node, "ENVIRONMENTS", b), tar.open("rb") as f, mock.patch.object(node.sys, "stdin", mock.Mock(buffer=f)):
                node.environments_in()
                self.assertEqual({n: m["port"] for n, m in node.environments().items()}, {"other": 8444, "sim": 8445, "test": 8446})
                self.assertTrue((b / "sim" / "spool").is_dir())
                f.seek(0)
                with self.assertRaises(node.Failed):
                    node.environments_in()
                self.assertEqual(sorted(p.name for p in b.iterdir()), ["other", "sim", "test"])
            with mock.patch.object(node, "ENVIRONMENTS", a):
                node.environments_gone()
                self.assertEqual(node.environments(), {})


class Backup(unittest.TestCase):
    def backup(self, *databases):
        """`skipper-fleet backup` with these dumps from the VM; the names in the kept file."""
        data = io.BytesIO()
        with tarfile.open(fileobj=data, mode="w") as t:
            for db in databases:
                info = tarfile.TarInfo(f"{db}.dump")
                info.size = 1
                t.addfile(info, io.BytesIO(b"x"))
        answer = mock.Mock(stdout=data.getvalue())
        f = {"vms": {"conf-1": {"role": "conf", "address": "conf-1"}}}
        with tempfile.TemporaryDirectory() as d, mock.patch.multiple(
            fleet, BACKUPS=Path(d), load=lambda: f, remote=lambda *a, **k: answer
        ), contextlib.redirect_stdout(io.StringIO()):
            fleet.cmd_backup(None)
            (kept,) = Path(d).iterdir()
            with tarfile.open(kept) as t:
                return t.getnames()

    def test_what_the_vm_sends_is_kept(self):
        for role in ("conf", "db"):
            dumps = []

            def run(*cmd, **_):
                dumps.extend(c for c in cmd if c.startswith("skipper_") and "." not in c)

            there = ["skipper_audit", "skipper_audit_sim", "skipper_config", "skipper_config_new", "skipper_config_old",
                     "skipper_config_sim", "skipper_config_sim_old", "skipper_history_sim", "skipper_monitor"]  # fmt: skip
            with mock.patch.multiple(node, run=run, psql=lambda _: "\n".join(there), settings=lambda role=role: {"role": role}):
                node.backup()
            self.assertEqual(sorted(dumps), ["skipper_audit", "skipper_audit_sim", "skipper_config", "skipper_config_sim"])
            self.backup(*dumps)

    def restore(self, environment, *databases, audit=False):
        """What `skipper-fleet restore` asks of which VM."""
        asked = []
        f = {"vms": {n: {"role": r, "address": n} for n, r in {**VMS, "hmi-1": "hmi"}.items()}}
        with tempfile.TemporaryDirectory() as d, mock.patch.multiple(
            fleet, BACKUPS=Path(d), load=lambda: f, remote=lambda a, c, **_: asked.append((a, c)), check_list=lambda _: None
        ), mock.patch("builtins.input", return_value="ja"), contextlib.redirect_stdout(io.StringIO()):
            with tarfile.open(Path(d) / "x.tar", "w") as t:
                for db in databases:
                    t.addfile(tarfile.TarInfo(f"{db}.dump"))
            fleet.cmd_restore(mock.Mock(file="x.tar", audit=audit, environment=environment))
        return asked

    def test_restore(self):
        asked = self.restore(None, "skipper_config", "skipper_audit")
        self.assertIn(("conf-1", "skipper-node restore skipper_config"), asked)
        self.assertIn(("plc-1a", "systemctl stop skipper-runtime"), asked)

    def test_an_extra_environment_leaves_the_plc_servers_alone(self):
        dumps = [f"skipper_{x}" for x in ("config", "audit", "config_sim", "audit_sim")]
        asked = self.restore("sim", *dumps, audit=True)
        self.assertIn(("conf-1", "skipper-node restore skipper_config_sim skipper_audit_sim"), asked)
        self.assertEqual({a for a, _ in asked}, {"conf-1", "hmi-1"})
        for wrong in ("other", "sim; reboot"):
            with self.assertRaises(fleet.Failed):
                self.restore(wrong, *dumps)

    def test_a_vm_with_an_older_package(self):
        self.assertIn("skipper_monitor.dump", self.backup("skipper_config", "skipper_audit", "skipper_monitor"))

    def test_an_incomplete_backup_is_refused(self):
        with self.assertRaises(fleet.Failed):
            self.backup("skipper_config")


class Demo(unittest.TestCase):
    EXAMPLES = Path(__file__).parent.parent / "examples"

    def setUp(self):
        self.demo = json.loads((self.EXAMPLES / "demo-plant" / "demo-plant.json").read_text())
        self.old = json.loads((self.EXAMPLES / "redundancy-test.json").read_text())

    def test_adds_only_what_is_missing(self):
        new = node.demo_changes(self.old, self.demo)
        self.assertEqual(new["devices"], [])
        tank = next(t for t in new["templates"] if t["name"] == "TP_Tank")
        own = self.old["templates"][0]
        self.assertEqual({**tank, "attributes": tank["attributes"][: len(own["attributes"])], "batch": None}, {**own, "batch": None})
        self.assertEqual(tank["batch"]["batch_id"], "BatchID")
        # An object from before the areas gets its place, and is the same for the rest.
        own = next(i for i in self.old["instances"] if i["name"] == "TA100100")
        self.assertIn({**own, "parent": "Intake"}, new["instances"])
        self.assertIn("PV100101", [i["name"] for i in new["instances"]])
        self.assertFalse(any(node.demo_changes(self.demo, self.demo).values()))

    def test_own_batches_stay(self):
        for t in self.demo["templates"]:
            t.get("batch", {}).pop("recipe", None)
        self.assertFalse(any(node.demo_changes(self.demo, json.loads(json.dumps(self.demo))).values()))

    def test_an_object_stays_where_somebody_put_it(self):
        old = json.loads(json.dumps(self.demo))
        next(i for i in old["instances"] if i["name"] == "TA100100")["parent"] = "Storage"
        self.assertFalse(any(node.demo_changes(old, self.demo).values()))

    def test_a_setpoint_becomes_a_parameter(self):
        old = json.loads(json.dumps(self.demo))
        sp = next(t for t in old["templates"] if t["name"] == "Demo_Controller")["attributes"][0]
        del sp["parameter"]
        sp["operate"] = {"function": "value.write", "confirm": "password"}
        new = node.demo_changes(old, self.demo)
        self.assertEqual([t["name"] for t in new["templates"]], ["Demo_Controller"])
        got = new["templates"][0]["attributes"][0]
        self.assertEqual(got, {**sp, "parameter": True, "operate": {"function": "parameter.write", "confirm": "password"}})
        # A right that somebody chose stays.
        sp["operate"]["function"] = "own.right"
        self.assertFalse(any(node.demo_changes(old, self.demo).values()))

    def test_demo_users_only_with_simulated_plcs(self):
        model = {"devices": [{"name": "PLC1", "address": "192.0.2.5:1102"}]}
        self.assertTrue(node.only_simulated(model, "192.0.2.5"))
        self.assertTrue(node.only_simulated({"devices": []}, "192.0.2.5"))
        model["devices"].append({"name": "PLC9", "address": "192.0.2.50:102"})
        self.assertFalse(node.only_simulated(model, "192.0.2.5"))

    def test_empty_configuration(self):
        new = node.demo_changes({"devices": [], "templates": [], "instances": []}, self.demo)
        self.assertEqual(new, {k: self.demo[k] for k in new})

    def test_never_on_a_real_plc(self):
        self.old["devices"][0]["address"] = "192.0.2.10:102"
        with self.assertRaisesRegex(node.Failed, "PLC1"):
            node.demo_changes(self.old, self.demo)

    def test_another_template_with_the_same_name(self):
        self.old["templates"][0]["attributes"].pop()
        with self.assertRaisesRegex(node.Failed, "TP_Tank"):
            node.demo_changes(self.old, self.demo)


class Encryption(unittest.TestCase):
    def setUp(self):
        d = tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        self.addCleanup(setattr, fleet, "TLS", fleet.TLS)
        fleet.TLS = Path(d.name) / "tls"
        vms = {n: {"role": r, "address": f"192.0.2.{i}"} for i, (n, r) in enumerate(VMS.items(), 1)}
        self.list = {"vms": vms, "db_password": "pw", "user": {"name": "u", "hash": "h"}, "secret_key": "k" * 64}

    def test_certificates(self):
        self.list["tls"] = "only"
        one, other = (fleet.node_settings(self.list, n)["tls"] for n in ("conf-1", "plc-1a"))
        self.assertEqual(one["ca"], other["ca"])
        self.assertNotEqual(one["key"], other["key"])
        self.assertEqual(one, fleet.node_settings(self.list, "conf-1")["tls"])  # kept
        openssl = fleet.encryption().openssl
        crt = fleet.TLS / "conf-1.crt"
        self.assertIn("OK", openssl("verify", "-CAfile", fleet.TLS / "ca.crt", "-verify_ip", "192.0.2.1", crt))
        with self.assertRaises(RuntimeError):
            openssl("verify", "-CAfile", fleet.TLS / "ca.crt", "-verify_ip", "192.0.2.2", crt)
        self.list["vms"]["conf-1"]["address"] = "192.0.2.10"
        self.assertNotEqual(one["cert"], fleet.node_settings(self.list, "conf-1")["tls"]["cert"])
        self.assertEqual((fleet.TLS / "ca.key").stat().st_mode & 0o777, 0o600)

    def test_who_connects_encrypted(self):
        for stage, encrypted in ((None, False), ("offer", False), ("use", True), ("only", True)):
            self.list["tls"] = stage
            s = fleet.node_settings(self.list, "plc-1a")
            config = tomllib.loads(node.runtime_toml(s))
            for conn in (config["historian"]["conn"], config["config_db"]["conn"], node.conn(s, "audit"),
                         tomllib.loads(node.agent_toml(s))["conn"]):  # fmt: skip
                self.assertEqual("sslmode=verify-full" in conn, encrypted, (stage, conn))
            self.assertEqual(config["secrets"]["key_file"], "/etc/skipper/secret.key")
        self.assertNotIn("sslmode", node.conn(s, "dwh"))  # on the same VM

    def stages(self, tls=None, **sts):
        self.list["tls"] = tls
        fine = {"role": "x", "tls": None}
        was = fleet.status
        self.addCleanup(setattr, fleet, "status", was)
        names = {vm["address"]: n for n, vm in self.list["vms"].items()}
        fleet.status = lambda vm: sts.get(names[vm["address"]].replace("-", "_"), sts.get("rest", fine))
        with contextlib.redirect_stdout(io.StringIO()):
            return fleet.stages(self.list)

    def test_change_over(self):
        self.assertEqual(self.stages(), ["offer", "use", "only"])
        self.assertEqual(self.stages("use"), ["use", "only"])  # was interrupted
        self.assertEqual(self.stages("only"), ["only"])
        self.assertEqual(self.stages(rest={"error": "nog geen Skipper"}), ["only"])  # nothing runs yet
        self.assertEqual(self.stages(plc_1b={"error": "nog geen Skipper"}), ["offer", "use", "only"])
        self.assertEqual(self.stages(plc_1b={"error": "niet bereikbaar"}), [None])
        self.assertEqual(self.stages(plc_1b={"role": "plc"}), [None])  # an older version


class Rolling(unittest.TestCase):
    def setUp(self):
        self.list = {"vms": {n: {"role": r, "address": n} for n, r in VMS.items()}}
        self.active, self.broken, self.log = "plc-1a", set(), []
        fleet.status = self.status
        fleet.remote = self.remote

    def status(self, vm):
        n = vm["address"]
        return {"role": self.list["vms"][n]["role"], "name": n, "down": ["skipper-runtime"] if n in self.broken else [], "holder": self.active}

    def remote(self, address, command, **_):
        self.assertEqual((address, command), (self.active, "skipper-node release"))
        self.active = "plc-1b" if address == "plc-1a" else "plc-1a"
        self.log.append("switch")

    def roll(self, work=None, **kw):
        with contextlib.redirect_stdout(io.StringIO()):
            fleet.rolling(self.list, fleet.order(self.list), work or self.log.append, **kw)

    def test_standby_first(self):
        self.roll()
        self.assertEqual(self.log, ["conf-1", "hist-1", "plc-1b", "switch", "plc-1a", "dwh-1"])

    def test_standby_first_other_way(self):
        self.active = "plc-1b"
        self.roll()
        self.assertEqual(self.log, ["conf-1", "hist-1", "plc-1a", "switch", "plc-1b", "dwh-1"])

    def test_failure_leaves_the_active_server_alone(self):
        def work(name):
            self.log.append(name)
            if name == "plc-1b":
                raise fleet.Failed("broken")

        with self.assertRaises(fleet.Failed):
            self.roll(work)
        self.assertEqual(self.log, ["conf-1", "hist-1", "plc-1b"])
        self.assertEqual(self.active, "plc-1a")

    def test_does_not_start_with_a_broken_pair(self):
        self.broken = {"plc-1b"}
        with self.assertRaises(fleet.Failed):
            self.roll()
        self.assertEqual(self.log, ["conf-1", "hist-1"])

    def test_no_switch_without_reason(self):
        self.roll(interrupts=lambda name: False)
        self.assertNotIn("switch", self.log)

    def test_restarts_what_needs_it(self):
        need = {"conf-1", "plc-1a", "dwh-1"}
        own, said = fleet.status, io.StringIO()
        fleet.status = lambda vm: {**own(vm), "reboot": vm["address"] in need}

        def restart(names):
            self.log.clear()
            with mock.patch.multiple(fleet, load=lambda: self.list, restart=lambda f, n: self.log.append(n), wait_for=lambda vm: None):
                with contextlib.redirect_stdout(said):
                    fleet.cmd_restart(argparse.Namespace(names=names, own=False))
            return self.log

        self.assertEqual(restart([]), ["switch", "plc-1a", "dwh-1"])  # not conf-1, a single database
        self.assertIn("skipper-fleet restart conf-1", said.getvalue())
        self.active = "plc-1a"
        self.assertEqual(restart(["plc-1a", "plc-1b"]), ["plc-1b", "switch", "plc-1a"])
        self.assertEqual(restart(["conf-1"]), ["conf-1"])
        need.clear()
        self.assertEqual(restart([]), [])

    def test_pairs_one_after_the_other(self):
        self.list["vms"] |= {n: {"role": "plc", "address": n} for n in ("plc-2a", "plc-2b")}
        self.actives = {"plc-1": "plc-1a", "plc-2": "plc-2b"}
        own = self.status
        fleet.status = lambda vm: own(vm) | {"holder": self.actives.get(vm["address"][:-1])}

        def release(address, command, **_):
            pair = address[:-1]
            self.assertEqual(self.actives[pair], address)
            self.actives[pair] = pair + ("b" if address.endswith("a") else "a")
            self.log.append(f"switch {pair}")

        fleet.remote = release
        self.roll()
        self.assertEqual(
            self.log,
            ["conf-1", "hist-1", "plc-1b", "switch plc-1", "plc-1a", "plc-2a", "switch plc-2", "plc-2b", "dwh-1"],
        )

    def test_screen_server(self):
        self.list |= {"db_password": "x", "user": {"name": "auke", "hash": "y"}}
        self.list["vms"]["hmi-1"] = {"role": "hmi", "address": "192.0.2.9"}
        self.assertEqual(fleet.order(self.list)[-2:], ["hmi-1", "dwh-1"])
        for db in ("conf-1", "hist-1"):
            self.assertIn("192.0.2.9", fleet.node_settings(self.list, db)["allow"])
        fleet.check_list(self.list)

        config = tomllib.loads(node.runtime_toml(fleet.node_settings(self.list, "hmi-1")))
        self.assertEqual((config["config_db"]["node"], config["config_db"]["screen"]), ("hmi-1", True))
        self.assertNotIn("redundancy", config)
        config = tomllib.loads(node.runtime_toml(fleet.node_settings(self.list, "plc-1b")))
        self.assertEqual((config["config_db"]["node"], config["redundancy"]["node_id"]), ("plc-1", "plc-1b"))
        self.assertNotIn("screen", config["config_db"])

        for n in ("plc-1a", "plc-1b"):
            del self.list["vms"][n]
        with self.assertRaises(fleet.Failed):
            fleet.check_list(self.list)

    def test_script_servers(self):
        self.list |= {"db_password": "x", "user": {"name": "auke", "hash": "y"}}
        self.list["vms"] |= {n: {"role": "script", "address": n} for n in ("script-1a", "script-1b")}
        self.assertIn("script-1b", fleet.node_settings(self.list, "hist-1")["allow"])
        fleet.check_list(self.list)
        config = tomllib.loads(node.runtime_toml(fleet.node_settings(self.list, "script-1b")))
        self.assertEqual((config["config_db"]["node"], config["config_db"]["scripts"]), ("script-1", True))
        self.assertEqual((config["redundancy"]["group"], config["redundancy"]["node_id"]), ("script-1", "script-1b"))
        config = tomllib.loads(node.runtime_toml(fleet.node_settings(self.list, "plc-1b")))
        self.assertNotIn("scripts", config["config_db"])

        # Standby first here too, after the PLC servers.
        self.actives = {"plc-1": "plc-1a", "script-1": "script-1a"}
        own = self.status
        fleet.status = lambda vm: own(vm) | {"holder": self.actives.get(vm["address"][:-1])}

        def release(address, command, **_):
            self.actives[address[:-1]] = address[:-1] + "b"
            self.log.append(f"switch {address[:-1]}")

        fleet.remote = release
        self.roll()
        self.assertEqual(self.log[2:-1], ["plc-1b", "switch plc-1", "plc-1a", "script-1b", "switch script-1", "script-1a"])

        self.list["vms"]["script-2a"] = {"role": "script", "address": "192.0.2.8"}
        with self.assertRaises(fleet.Failed):
            fleet.check_list(self.list)


class Update(unittest.TestCase):
    """New settings go along with an update: `apply` is not needed for them."""

    def setUp(self):
        vms = {**VMS, "hmi-1": "hmi"}
        self.list = {"vms": {n: {"role": r, "address": n} for n, r in vms.items()}, "tls": "only"}
        self.version = dict.fromkeys(vms, "1")
        self.behind, self.active, self.log = {"plc-1a", "plc-1b"}, "plc-1a", []
        self.fresh = set()
        for name, new in {"load": lambda: self.list, "check_list": lambda f: None, "package_version": lambda: "2", "send_package": lambda a: None,
                          "node_settings": lambda f, n: {"role": f["vms"][n]["role"]}, "status": self.status, "remote": self.remote}.items():  # fmt: skip
            self.addCleanup(setattr, fleet, name, getattr(fleet, name))
            setattr(fleet, name, new)

    def status(self, vm):
        n = vm["address"]
        role = None if n in self.fresh else self.list["vms"][n]["role"]
        return {"role": role, "version": self.version[n], "name": n, "down": [], "holder": self.active}

    def remote(self, address, command, **_):
        what = command.split()[1]
        if what == "changes":
            return mock.Mock(stdout=b"yes\n" if address in self.behind else b"no\n")
        if what == "install":
            self.version[address] = "2"
        elif what == "apply":
            self.behind.discard(address)
        elif what == "release":
            self.active = "plc-1b" if address == "plc-1a" else "plc-1a"
        if what != "check":
            self.log.append(f"{what} {address}")
        return mock.Mock(returncode=0)

    def update(self):
        with contextlib.redirect_stdout(io.StringIO()):
            fleet.cmd_update(None)

    def test_settings_and_version_with_one_switch_over(self):
        self.update()
        self.assertEqual(self.log, [
            "install conf-1", "install hist-1", "install plc-1b", "apply plc-1b", "release plc-1a",
            "install plc-1a", "apply plc-1a", "install hmi-1", "install dwh-1",
        ])  # fmt: skip
        self.log.clear()
        self.update()
        self.assertEqual(self.log, [])

    def test_settings_of_a_version_that_is_already_there(self):
        self.version = dict.fromkeys(self.version, "2")
        self.update()
        self.assertEqual(self.log, ["apply plc-1b", "release plc-1a", "apply plc-1a"])

    def test_a_vm_that_is_not_set_up_waits_for_apply(self):
        self.fresh, self.behind = {"hmi-1"}, {"hmi-1"}
        self.update()
        self.assertNotIn("apply hmi-1", self.log)


FACTS = """memory=15000
cores=4
bridge=vmbr0 192.0.2.5/24
gateway=192.0.2.1
dns=192.0.2.1
storage=local-lvm 900
name=other
"""


class Create(unittest.TestCase):
    def test_names(self):
        for name, role in {"conf-1": "conf", "plc-3b": "plc", "plc-sim": "plc-sim", "hmi-2": "hmi", "web-1": None}.items():
            self.assertEqual(skipper_create.role_of(name), role)
        for _, names in skipper_create.SETS:
            self.assertTrue(all(skipper_create.role_of(n) in fleet.ROLES for n in names))
        self.assertEqual(set(skipper_create.SIZES), {*fleet.ROLES, "update"})  # that one runs no Skipper

    def test_old_names(self):
        """VMs made before the roles had English names."""
        self.assertEqual([skipper_create.role_of(n) for n in ("scherm-1", "stem-1", "schermen-1")], ["hmi", "witness", None])
        args = argparse.Namespace(names=[], cores=None, memory=None, disk=None)
        there = {"vms": {"scherm-1": {"role": "hmi"}, "conf-1": {"role": "conf"}}}
        with mock.patch.object(skipper_create, "choose", lambda *_: 0):
            self.assertEqual(list(skipper_create.pick(fleet, there, args)), ["hist-1", "plc-1a", "plc-2a"])

    def test_old_roles(self):
        vms = {"plc-1a": "plc", "conf-1": "conf", "hist-1": "hist", "scherm-1": "scherm"}
        with tempfile.TemporaryDirectory() as d:
            state = Path(d, "fleet.json")
            state.write_text(json.dumps({"vms": {n: {"role": r, "address": n} for n, r in vms.items()}, "db_password": "pw", "user": {}}))
            with mock.patch.object(fleet, "STATE", state):
                known = fleet.load()
            self.assertEqual(known["vms"]["scherm-1"], {"role": "hmi", "address": "scherm-1"})
            fleet.check_list(known)
            # Not updated yet, updated, and not set up.
            for answer, sent in (({"role": "scherm"}, "scherm"), ({"role": "hmi"}, "hmi"), ({"error": "x"}, "hmi")):
                with mock.patch.object(fleet, "status", lambda vm: answer):
                    self.assertEqual(fleet.settings_for(known, "scherm-1")["role"], sent)
            with mock.patch.object(node, "SETTINGS", Path(d, "node.json")):
                node.SETTINGS.write_text('{"name": "scherm-1", "role": "scherm"}')
                self.assertEqual((node.settings()["role"], node.services(node.settings())), ("hmi", ["skipper-runtime"]))

    def settle(self, facts, **where):
        return skipper_create.settle(fleet, skipper_create.parse_facts(facts), where or {"conf-1": "192.0.2.61"})

    def test_network_of_the_proxmox_server(self):
        plan = self.settle(FACTS)
        self.assertEqual((plan["storage"], plan["bridge"], plan["prefix"]), (("local-lvm", 900), "vmbr0", "24"))
        self.assertEqual((plan["gateway"], plan["dns"]), ("192.0.2.1", "192.0.2.1"))

    def test_leaves_what_is_there_alone(self):
        with self.assertRaises(fleet.Failed):
            self.settle(FACTS + "inuse=192.0.2.61\n")
        with self.assertRaises(fleet.Failed):
            self.settle(FACTS + "name=conf-1\n")
        with self.assertRaises(fleet.Failed):
            self.settle(FACTS, x="198.51.100.4")

    def test_next_address(self):
        self.assertEqual(skipper_create.next_address({"vms": {}}, "192.0.2.60"), "192.0.2.61")
        there = {"vms": {"a": {"address": "192.0.2.9"}, "b": {"address": "192.0.2.70"}}}
        self.assertEqual(skipper_create.next_address(there, "192.0.2.60"), "192.0.2.71")

    def test_less_of_what_proxmox_says(self):
        copy = "".join(f"transferred {i} MiB of 100 MiB ({i}.00%)\n" for i in range(101)) + "transferred 100 MiB of 100 MiB (100.00%)\n"
        out = io.BytesIO()
        skipper_create.shorten(io.BytesIO(f"making\n{copy}##  5%\r### 9%\ntrans\nlast".encode()), out)
        kept = [f"transferred {i} MiB of 100 MiB ({i}.00%)" for i in (25, 50, 75, 100)]
        self.assertEqual(out.getvalue().decode(), "\n".join(["making", *kept, "##  5%\r### 9%", "trans", "last"]))
        r = skipper_create.run_short(["sh", "-c", "cat; exit 3"], "héé")
        self.assertEqual((r.returncode, r.stdout), (3, "héé"))

    def test_warnings(self):
        facts = skipper_create.parse_facts(FACTS)
        vms = {n: [r, *skipper_create.SIZES[r]] for n, r in (("plc-1b", "plc"), ("hist-1", "hist"))}
        there = {"vms": {"plc-1a": {"role": "plc", "address": "192.0.2.60", "host": "pve"}}}
        warn = lambda host, storage: skipper_create.warnings(there, host, vms, facts, storage)  # noqa: E731
        self.assertEqual(warn("other", ("x", 900)), [])
        self.assertIn("plc-1a en plc-1b", warn("pve", ("x", 900))[0])
        self.assertIn("120 GB", warn("other", ("x", 100))[0])
        vms = {n: [r, *skipper_create.SIZES[r]] for n, r in (("conf-1a", "conf"), ("witness-1", "witness"))}
        self.assertIn("witness-1 en conf-1a", warn("other", ("x", 900))[0])


if __name__ == "__main__":
    unittest.main()
