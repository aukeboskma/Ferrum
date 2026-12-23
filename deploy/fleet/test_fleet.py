"""The order in which `ferrum-fleet` touches the servers of a pair, without real VMs.
Run with: python3 deploy/fleet/test_fleet.py"""

import contextlib
import importlib.machinery
import importlib.util
import io
import sys
import unittest
from pathlib import Path

sys.dont_write_bytecode = True
loader = importlib.machinery.SourceFileLoader("fleet", str(Path(__file__).with_name("ferrum-fleet")))
fleet = importlib.util.module_from_spec(importlib.util.spec_from_loader("fleet", loader))
loader.exec_module(fleet)

VMS = {"conf-1": "conf", "hist-1": "hist", "plc-1a": "plc", "plc-1b": "plc", "dwh-1": "dwh"}


class Rolling(unittest.TestCase):
    def setUp(self):
        self.list = {"vms": {n: {"role": r, "address": n} for n, r in VMS.items()}}
        self.active, self.broken, self.log = "plc-1a", set(), []
        fleet.status = self.status
        fleet.remote = self.remote

    def status(self, vm):
        n = vm["address"]
        return {"role": VMS[n], "name": n, "down": ["ferrum-runtime"] if n in self.broken else [], "holder": self.active}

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

    def test_one_pair_only(self):
        self.list["vms"]["plc-2a"] = {"role": "plc", "address": "x"}
        with self.assertRaisesRegex(fleet.Failed, "één paar"):
            fleet.check_list(self.list)


if __name__ == "__main__":
    unittest.main()
