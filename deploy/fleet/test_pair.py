"""Databases on two VMs and the three votes: settings and order, without real VMs.
Run with: python3 deploy/fleet/test_pair.py"""

import contextlib
import importlib.machinery
import importlib.util
import io
import json
import sys
import tomllib
import unittest
from pathlib import Path

sys.dont_write_bytecode = True


def load(name, file):
    loader = importlib.machinery.SourceFileLoader(name, str(Path(__file__).with_name(file)))
    module = importlib.util.module_from_spec(importlib.util.spec_from_loader(name, loader))
    loader.exec_module(module)
    return module


fleet, node, pair = load("fleet", "skipper-fleet"), load("node", "skipper-node"), load("pair", "skipper_pair.py")
fleet.SHARE = node.SHARE = Path(__file__).parent


class Pairs(unittest.TestCase):
    """Databases on two VMs, with three votes."""

    def setUp(self):
        roles = {"witness-1": "witness", "conf-1a": "conf", "conf-1b": "conf", "hist-1a": "hist", "hist-1b": "hist"}
        roles |= {"plc-1a": "plc", "plc-1b": "plc", "hmi-1": "hmi"}
        vms = {n: {"role": r, "address": f"192.0.2.{i}"} for i, (n, r) in enumerate(roles.items(), 1)}
        user = {"name": "auke", "hash": "y"}
        self.list = {"db_password": "x", "cluster_password": "z", "user": user, "vms": vms}

    def settings(self, name):
        return fleet.node_settings(self.list, name)

    def refused(self, *without, **more):
        vms = {n: v for n, v in self.list["vms"].items() if n not in without}
        vms |= {n.replace("_", "-"): {"role": r, "address": n} for n, r in more.items()}
        with self.assertRaises(fleet.Failed):
            fleet.check_list({**self.list, "vms": vms})

    def test_list(self):
        fleet.check_list(self.list)
        self.refused("witness-1")
        self.refused("conf-1a")
        self.refused("conf-1b", "hist-1b")  # a vote without a pair
        self.refused(witness_2="witness")
        self.refused(conf_1c="conf")
        self.refused("conf-1b", conf_2b="conf")
        self.assertEqual(fleet.order(self.list)[:3], ["witness-1", "conf-1a", "conf-1b"])

    def test_plc_server(self):
        config = tomllib.loads(node.runtime_toml(self.settings("plc-1a")))
        self.assertEqual(config["redundancy"]["votes"], ["192.0.2.2:2379", "192.0.2.3:2379", "192.0.2.1:2379"])
        self.assertIn("host=192.0.2.2,192.0.2.3 ", config["config_db"]["conn"])
        self.assertIn("host=192.0.2.4,192.0.2.5 ", config["historian"]["conn"])
        self.assertIn("target_session_attrs=read-write", node.conn(self.settings("plc-1a"), "history"))
        self.assertEqual(node.services(self.settings("plc-1a")), ["skipper-runtime"])

    def test_script_server(self):
        self.list["vms"] |= {n: {"role": "script", "address": n} for n in ("script-1a", "script-1b")}
        fleet.check_list(self.list)
        config = tomllib.loads(node.runtime_toml(self.settings("script-1a")))
        self.assertEqual(len(config["redundancy"]["votes"]), 3)
        self.assertIn("script-1b", self.settings("witness-1")["votes"]["clients"])

    def test_votes(self):
        for name, services in [
            ("witness-1", ["skipper-votes"]),
            ("conf-1b", ["patroni", "skipper-votes"]),
            ("hist-1a", ["patroni"]),
        ]:
            self.assertEqual(node.services(self.settings(name)), services)
        config = json.loads(pair.etcd_config(self.settings("conf-1b"), False))
        self.assertEqual(config["initial-cluster-state"], "new")
        self.assertEqual(config["initial-cluster"].count("="), 3)

    def test_who_may_come_in(self):
        rules = {x.split()[2]: x for x in pair.firewall_text(self.settings("conf-1a")).splitlines() if " dport " in x and "{ 2379" not in x}
        self.assertEqual(rules["2380"].count("192.0.2."), 3)
        self.assertEqual(rules["2379"].count("192.0.2."), 7)  # not the screen server
        self.assertEqual(rules["8008"].count("192.0.2."), 2)
        self.assertIn("tcp dport 8008 drop", pair.firewall_text(self.settings("witness-1")))

    def test_encrypted_votes_and_databases(self):
        found = {}
        for stage in (None, "offer", "use", "only"):
            s = self.settings("conf-1a")
            if stage:
                s["tls"] = {"stage": stage}
            votes, base = json.loads(pair.etcd_config(s, False)), pair.patroni_config(s, 16, False, 4096, 100000)
            found[stage] = votes
            hba = [x for x in base["postgresql"]["pg_hba"] if "192.0.2." in x]
            self.assertEqual({x.split()[0] for x in hba}, {"hostssl" if stage == "only" else "host"})
            self.assertEqual(base["postgresql"]["parameters"].get("ssl"), "on" if stage else None)
            uses = stage in ("use", "only")
            self.assertEqual("certfile" in base["restapi"], uses)
            self.assertEqual(base["etcd3"].get("protocol"), "https" if uses else None)
            self.assertEqual(base["postgresql"]["authentication"]["replication"].get("sslmode"), "verify-full" if uses else None)
        self.assertNotIn("https", json.dumps(found[None]))
        for stage in ("offer", "use"):  # both, for who has not changed over yet
            self.assertEqual(found[stage]["listen-client-urls"], "http://0.0.0.0:2379,https://0.0.0.0:2379")
            self.assertEqual(found[stage]["listen-peer-urls"], "http://0.0.0.0:2380,https://0.0.0.0:2381")
        self.assertNotIn("http:", json.dumps(found["only"]))
        self.assertTrue(found["only"]["client-transport-security"]["client-cert-auth"])

    def test_databases(self):
        config = pair.patroni_config(self.settings("hist-1b"), 16, True, 4096, 100000)
        self.assertEqual((config["scope"], config["name"]), ("hist-1", "hist-1b"))
        self.assertTrue(config["bootstrap"]["dcs"]["synchronous_mode"])
        self.assertIn("host all skipper 192.0.2.8/32 scram-sha-256", config["postgresql"]["pg_hba"])
        # Without this a database that lost its network never follows again.
        self.assertIn("host replication replicator 127.0.0.1/32 scram-sha-256", config["postgresql"]["pg_hba"])
        self.assertEqual(config["postgresql"]["parameters"]["shared_buffers"], "1024MB")

    def test_copy_first(self):
        self.active, self.log = {"conf-1": "conf-1a", "hist-1": "hist-1b", "plc-1": "plc-1a"}, []
        names = {v["address"]: n for n, v in self.list["vms"].items()}

        def status(vm):
            n = names[vm["address"]]
            out = {"role": vm["role"], "name": n, "down": []}
            return out | ({"holder": self.active[n[:-1]]} if n[:-1] in self.active else {})

        def release(address, command, **_):
            n = names[address]
            self.assertEqual((self.active[n[:-1]], command), (n, "skipper-node release"))
            self.active[n[:-1]] = n[:-1] + ("b" if n.endswith("a") else "a")
            self.log.append("switch")

        fleet.status, fleet.remote = status, release
        with contextlib.redirect_stdout(io.StringIO()):
            fleet.rolling(self.list, fleet.order(self.list, ["witness-1", "conf-1a", "conf-1b", "hist-1a", "hist-1b"]), self.log.append)
        self.assertEqual(
            self.log, ["witness-1", "conf-1b", "switch", "conf-1a", "hist-1a", "switch", "hist-1b"]
        )


if __name__ == "__main__":
    unittest.main()
