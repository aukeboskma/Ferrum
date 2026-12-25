"""The MQTT broker and its accounts. Run with: python3 deploy/fleet/test_mqtt.py

The last test starts a real Mosquitto, when it is installed."""

import contextlib
import io
import json
import os
import pwd
import shutil
import ssl
import subprocess
import sys
import tempfile
import time
import tomllib
import unittest
from argparse import Namespace
from pathlib import Path
from unittest import mock

sys.dont_write_bytecode = True
from test_fleet import fleet, node  # noqa: E402

sys.modules.setdefault("fleet", fleet)  # as when it runs by itself
sys.modules.setdefault("node", node)

mqtt, tls = fleet.part("skipper_mqtt"), fleet.part("skipper_tls")
VMS = {"conf-1": "conf", "hist-1": "hist", "mqtt-1": "mqtt", "plc-1a": "plc", "plc-1b": "plc", "scherm-1": "scherm", "dwh-1": "dwh"}
MOSQUITTO = shutil.which("mosquitto") or shutil.which("mosquitto", path="/usr/sbin")


class Broker(unittest.TestCase):
    def setUp(self):
        d = tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        self.dir, self.sent, self.role = Path(d.name), {}, "mqtt"
        vms = {n: {"role": r, "address": f"192.0.2.{i}"} for i, (n, r) in enumerate(VMS.items(), 1)}
        for name, value in {
            "ETC": self.dir, "STATE": self.dir / "fleet.json", "TLS": self.dir / "tls", "EXTRA": self.dir / "extra.toml",
            "status": lambda vm: {"role": self.role},
            "remote": lambda address, command, data=None: self.sent.update({address: (command, json.loads(data))}),
        }.items():  # fmt: skip
            p = mock.patch.object(fleet, name, value)
            p.start()
            self.addCleanup(p.stop)
        self.fleet = {"db_password": "x", "user": {"name": "u", "hash": "h"}, "vms": vms, "tls": "only"}
        self.assertTrue(mqtt.ensure(self.fleet))
        fleet.save(self.fleet)

    def run_it(self, action, name=None, read=(), write=()):
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            fleet.cmd_mqtt(Namespace(action=action, name=name, read=list(read), write=list(write)))
        return out.getvalue()

    def settings(self, name):
        return fleet.node_settings(fleet.load(), name)

    def test_order_and_number(self):
        order = fleet.order(self.fleet)
        self.assertLess(order.index("mqtt-1"), order.index("plc-1a"))
        fleet.check_list(self.fleet)
        self.fleet["vms"]["mqtt-2"] = {"role": "mqtt", "address": "192.0.2.99"}
        with self.assertRaises(fleet.Failed):
            fleet.check_list(self.fleet)
        self.assertFalse(mqtt.ensure(self.fleet), "the accounts are there already")

    def test_skipper_connects_by_itself(self):
        for name in ("plc-1a", "scherm-1"):
            s = self.settings(name)
            t = tomllib.loads(node.runtime_toml(s))["mqtt"]
            self.assertEqual((t["host"], t["port"], t["username"]), ("192.0.2.3", 8883, "skipper"))
            self.assertEqual(t["password"], "${SKIPPER_MQTT_PASSWORD}")
            self.assertIn(f"SKIPPER_MQTT_PASSWORD={s['mqtt']['password']}\n", node.env_text(s, []))
            # Nobody but the broker needs the other accounts.
            self.assertNotIn("accounts", s["mqtt"])
        for name in ("conf-1", "hist-1", "dwh-1"):
            self.assertNotIn("mqtt", self.settings(name))
        # Own settings win.
        fleet.EXTRA.write_text('[mqtt]\nhost = "other"\n')
        self.assertEqual(tomllib.loads(node.runtime_toml(self.settings("plc-1a")))["mqtt"], {"host": "other"})

    def test_nothing_changes_without_a_broker(self):
        f = fleet.load()
        del f["vms"]["mqtt-1"], f["mqtt"]
        self.assertFalse(mqtt.ensure(f))
        s = fleet.node_settings(f, "plc-1a")
        self.assertNotIn("mqtt", tomllib.loads(node.runtime_toml(s)))
        self.assertNotIn("MQTT", node.env_text(s, []))

    def test_agent_reads_the_load(self):
        a = tomllib.loads(node.agent_toml(self.settings("mqtt-1")))
        self.assertEqual((a["services"], a["broker"]["address"], a["broker"]["user"]), (["mosquitto"], "127.0.0.1:1883", "skipper-monitor"))
        self.assertNotIn("broker", tomllib.loads(node.agent_toml(self.settings("plc-1a"))))

    def test_accounts(self):
        text = self.run_it("add", "camera", write=["hal1/#", "hal2/deur"])
        self.assertEqual(list(self.sent), ["192.0.2.3"])
        command, s = self.sent["192.0.2.3"]
        a = s["mqtt"]["accounts"][-1]
        self.assertEqual((command, a["name"], a["write"]), ("skipper-node apply", "camera", ["hal1/#", "hal2/deur"]))
        self.assertIn(a["password"], text)
        rights = mqtt.files(node, s)[mqtt.RIGHTS]
        self.assertIn("user camera\ntopic write hal1/#\ntopic write hal2/deur\n", rights)
        self.run_it("password", "camera")
        self.assertNotEqual(self.sent["192.0.2.3"][1]["mqtt"]["accounts"][-1]["password"], a["password"])
        self.run_it("remove", "camera")
        self.assertNotIn("camera", self.run_it("list"))

    def test_what_is_refused(self):
        for kw in ({}, {"write": ["#"]}, {"write": ["+/x"]}, {"read": ["a/#/b"]}, {"read": ["a#"]}, {"read": ["$SYS/#"]}, {"read": ["a\ntopic write #"]}):
            with self.assertRaises(fleet.Failed, msg=kw):
                self.run_it("add", "camera", **kw)
        for action, name in [("add", "skipper"), ("add", "A b"), ("remove", "skipper-in"), ("password", "skipper"), ("show", "nobody"), ("unencrypted", None)]:
            with self.assertRaises(fleet.Failed, msg=(action, name)):
                self.run_it(action, name, read=["x"])
        self.role = None  # not set up yet: nothing is kept
        with self.assertRaises(fleet.Failed):
            self.run_it("add", "camera", read=["#"])
        self.assertEqual((self.sent, len(fleet.load()["mqtt"]["accounts"])), ({}, 3))

    @unittest.skipUnless(MOSQUITTO, "mosquitto is not installed")
    def test_with_a_real_broker(self):
        self.run_it("add", "camera", write=["hal1/#"])
        s = self.settings("mqtt-1")
        me = pwd.getpwuid(os.getuid()).pw_name
        ca, cert, key = (self.dir / x for x in ("ca", "cert", "key"))
        for path, text in ((ca, "ca"), (cert, "cert"), (key, "key")):
            path.write_text(s["tls"][text])
            path.chmod(0o600)
        files = mqtt.files(node, s)
        replace = {
            str(mqtt.PASSWORDS): str(self.dir / "passwd"), str(mqtt.RIGHTS): str(self.dir / "acl"),
            str(tls.CERT): str(cert), str(tls.key_of("mosquitto")): str(key),
            "listener 8883": "listener 18883 127.0.0.1", "listener 1883": "listener 11883",
        }  # fmt: skip
        conf = files[mqtt.CONF]
        for a, b in replace.items():
            self.assertIn(a, conf)
            conf = conf.replace(a, b)
        for name, text in (("passwd", files[mqtt.PASSWORDS]), ("acl", files[mqtt.RIGHTS]), ("conf", f"user {me}\n{conf}")):
            (self.dir / name).write_text(text)
            (self.dir / name).chmod(0o600)
        p = subprocess.Popen([MOSQUITTO, "-c", str(self.dir / "conf")], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.addCleanup(p.wait)
        self.addCleanup(p.terminate)
        password = {a["name"]: a["password"] for a in s["mqtt"]["accounts"]}
        context = ssl.create_default_context(cafile=str(ca))
        for _ in range(50):
            with contextlib.suppress(OSError):
                mqtt.login("127.0.0.1", 11883, "x", "x")
                break
            time.sleep(0.1)
        for name in password:
            self.assertEqual(mqtt.login("127.0.0.1", 18883, name, password[name], context), 0, name)
        self.assertEqual(mqtt.login("127.0.0.1", 11883, "camera", password["camera"]), 0)
        self.assertNotEqual(mqtt.login("127.0.0.1", 18883, "camera", "wrong", context), 0)


if __name__ == "__main__":
    unittest.main()
