"""Read-only accounts for other software. Run with: python3 deploy/fleet/test_readers.py"""

import contextlib
import io
import json
import sys
import tempfile
import unittest
from argparse import Namespace
from pathlib import Path
from unittest import mock

sys.dont_write_bytecode = True
from test_fleet import fleet, node  # noqa: E402

sys.modules.setdefault("fleet", fleet)  # as when it runs by itself

readers = fleet.part("skipper_readers")
VMS = {"conf-1": "conf", "hist-1": "hist", "plc-1a": "plc", "plc-1b": "plc"}


class Readers(unittest.TestCase):
    def setUp(self):
        d = tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        self.sent, self.version = {}, "2"
        vms = {n: {"role": r, "address": f"192.0.2.{i}"} for i, (n, r) in enumerate(VMS.items(), 1)}
        for name, value in {
            "ETC": Path(d.name), "STATE": Path(d.name) / "fleet.json", "TLS": Path(d.name) / "tls",
            "package_version": lambda: "2", "status": lambda vm: {"version": self.version},
            "remote": lambda address, command, data=None: self.sent.update({address: (command, json.loads(data))}),
        }.items():  # fmt: skip
            p = mock.patch.object(fleet, name, value)
            p.start()
            self.addCleanup(p.stop)
        fleet.save({"db_password": "x", "user": {}, "vms": vms})

    def run_it(self, action, name=None, address=None, sqlserver=False):
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            fleet.cmd_reader(Namespace(action=action, name=name, address=address, sqlserver=sqlserver))
        return out.getvalue()

    def test_add_and_remove(self):
        text = self.run_it("add", "sql-1", "192.0.2.50")
        self.assertIn("read_sql_1", text)
        # Only the historian: the configuration and the audit trail stay closed.
        self.assertEqual(list(self.sent), ["192.0.2.2"])
        command, settings = self.sent["192.0.2.2"]
        self.assertEqual((command, settings["readers"][0]["address"]), ("skipper-node apply", "192.0.2.50"))
        self.assertIn(settings["readers"][0]["password"], text)
        self.assertNotIn("readers", fleet.node_settings(fleet.load(), "conf-1"))
        with self.assertRaises(fleet.Failed):
            self.run_it("add", "sql-1", "192.0.2.51")
        self.run_it("remove", "sql-1")
        self.assertEqual((self.sent["192.0.2.2"][1]["readers"], fleet.load()["readers"]), ([], []))

    def test_nothing_is_kept_when_the_database_is_older(self):
        self.version = "1"
        with self.assertRaises(fleet.Failed):
            self.run_it("add", "sql", "192.0.2.50")
        self.assertNotIn("readers", fleet.load())

    def test_who_may_come_in(self):
        s = {"readers": [{"name": "sql", "address": "192.0.2.50", "password": "x"}]}
        self.assertEqual(readers.hba(s, node.DATABASES["hist"], "hostssl"), ["hostssl skipper_history read_sql 192.0.2.50/32 scram-sha-256"])
        self.assertEqual(readers.hba(s, node.DATABASES["conf"], "hostssl"), [])
        self.assertEqual(readers.hba({}, node.DATABASES["hist"], "hostssl"), [])

    def test_text_for_sql_server(self):
        f = fleet.load()
        f["vms"]["dwh-1"] = {"role": "dwh", "address": "192.0.2.9"}
        f["tls"] = "only"
        fleet.save(f)
        text = self.run_it("add", "sql", "192.0.2.50", sqlserver=True)
        for part in ("-----BEGIN CERTIFICATE-----", "'SSLmode' 'verify-full'", "'Database' 'skipper_history'", "'Servername' '192.0.2.9'",
                     "@server = N'SKIPPER_DWH'", "OPENQUERY(SKIPPER, "):  # fmt: skip
            self.assertIn(part, text)


if __name__ == "__main__":
    unittest.main()
