"""The order in which `ferrum-fleet` touches the servers of a pair, without real VMs.
Run with: python3 deploy/fleet/test_fleet.py"""

import contextlib
import importlib.machinery
import importlib.util
import io
import sys
import tomllib
import unittest
from pathlib import Path

sys.dont_write_bytecode = True


def load(name):
    loader = importlib.machinery.SourceFileLoader(name, str(Path(__file__).with_name(f"ferrum-{name}")))
    module = importlib.util.module_from_spec(importlib.util.spec_from_loader(name, loader))
    loader.exec_module(module)
    return module


fleet, node = load("fleet"), load("node")

VMS = {"conf-1": "conf", "hist-1": "hist", "plc-1a": "plc", "plc-1b": "plc", "dwh-1": "dwh"}


class Rolling(unittest.TestCase):
    def setUp(self):
        self.list = {"vms": {n: {"role": r, "address": n} for n, r in VMS.items()}}
        self.active, self.broken, self.log = "plc-1a", set(), []
        fleet.status = self.status
        fleet.remote = self.remote

    def status(self, vm):
        n = vm["address"]
        return {"role": self.list["vms"][n]["role"], "name": n, "down": ["ferrum-runtime"] if n in self.broken else [], "holder": self.active}

    def remote(self, address, command, **_):
        self.assertEqual((address, command), (self.active, "ferrum-node release"))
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
        self.list["vms"]["scherm-1"] = {"role": "scherm", "address": "192.0.2.9"}
        self.assertEqual(fleet.order(self.list)[-2:], ["scherm-1", "dwh-1"])
        for db in ("conf-1", "hist-1"):
            self.assertIn("192.0.2.9", fleet.node_settings(self.list, db)["allow"])
        fleet.check_list(self.list)

        config = tomllib.loads(node.runtime_toml(fleet.node_settings(self.list, "scherm-1")))
        self.assertEqual((config["config_db"]["node"], config["config_db"]["screen"]), ("scherm-1", True))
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


if __name__ == "__main__":
    unittest.main()
