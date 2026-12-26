"""What a VM changes to use the update server, and back again; without a real server.
Run with: python3 deploy/fleet/test_updates.py"""

import json
import re
import subprocess
import sys
import tempfile
import types
import unittest
from pathlib import Path
from unittest import mock

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import skipper_create  # noqa: E402
import skipper_hosts  # noqa: E402
import skipper_mirror  # noqa: E402
import skipper_updates as updates  # noqa: E402

SOURCES = """Types: deb
URIs: http://nl.archive.ubuntu.com/ubuntu/
Suites: noble noble-updates noble-backports
Components: main universe
Signed-By: /usr/share/keyrings/ubuntu-archive-keyring.gpg

Types: deb
URIs: http://security.ubuntu.com/ubuntu/
Suites: noble-security
Components: main universe
"""
TIMESCALE = "deb https://packagecloud.io/timescale/timescaledb/ubuntu/ noble main\n"


class Lists(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        d = self.d = Path(tmp.name)
        self.list = d / "apt/sources.list.d"
        self.list.mkdir(parents=True)
        (d / "cloud/cloud.cfg.d").mkdir(parents=True)
        (self.list / "ubuntu.sources").write_text(SOURCES)
        (self.list / "timescaledb.list").write_text(TIMESCALE)
        self.reached = []
        for p in (
            mock.patch.multiple(updates, ETC=d / "etc", APT=d / "apt", CLOUD=d / "cloud/cloud.cfg.d", TRUST=d / "trust.crt",
                                get=lambda address, path, ca=None: self.reached.append(address)),
            mock.patch.object(updates.subprocess, "run"),
        ):  # fmt: skip
            p.start()
            self.addCleanup(p.stop)

    def urls(self):
        return re.findall(r"https?://\S+", "".join(p.read_text() for p in sorted(self.list.iterdir())))

    def test_there_and_back(self):
        updates.use("192.0.2.5", "CA", origin="git@example:x.git")
        here = "https://192.0.2.5/"
        self.assertEqual(self.urls(), [f"{here}timescale/ubuntu/", f"{here}ubuntu/", f"{here}ubuntu-security/"])
        self.assertEqual(updates.timescale(), f"{here}timescale")
        self.assertEqual(updates.for_node(), {"address": "192.0.2.5", "ca": "CA"})
        # `apply` repeats it, and then the server may be away for a moment.
        updates.apply(updates.for_node())
        self.assertEqual((self.reached, updates.current()["origin"]), (["192.0.2.5"], "git@example:x.git"))
        # Another address.
        updates.use("192.0.2.6", "CB")
        self.assertEqual(self.urls()[1:], ["https://192.0.2.6/ubuntu/", "https://192.0.2.6/ubuntu-security/"])
        updates.apply(None)
        self.assertEqual(self.urls(), [f"{updates.TIMESCALE}/ubuntu/", "http://archive.ubuntu.com/ubuntu/", "http://security.ubuntu.com/ubuntu/"])
        self.assertEqual([p.name for p in self.d.rglob("*skipper*")], [])
        self.assertIsNone(updates.current())
        updates.apply(None)

    def test_nothing_changes_when_it_cannot_be_reached(self):
        def away(*_):
            raise TimeoutError("timed out")

        with mock.patch.object(updates, "get", away), self.assertRaises(updates.Failed):
            updates.use("192.0.2.5", "CA")
        self.assertEqual((self.list / "ubuntu.sources").read_text(), SOURCES)
        self.assertFalse((self.d / "etc").exists())

    def test_says_what_the_update_server_does_not_have(self):
        (self.list / "other.list").write_text("deb https://example.org/x noble main\n")
        (self.list / "off.list").write_text("# deb https://example.org/x noble main\n")
        updates.use("192.0.2.5", "CA")
        self.assertEqual(updates.strangers("192.0.2.5"), ["other.list"])


class NewVm(unittest.TestCase):
    """What `skipper-fleet create` runs on a VM that has nothing yet."""

    def script(self, settings):
        fl = types.SimpleNamespace(SHARE=HERE, part=lambda name: types.SimpleNamespace(for_node=lambda: settings))
        with mock.patch.object(skipper_create, "PREPARE", HERE / "prepare-template.sh"):
            return skipper_create.prepare_script(fl)

    def test_knows_the_update_server_before_it_installs(self):
        plain = (HERE / "prepare-template.sh").read_text()
        self.assertEqual(self.script(None), plain)
        settings = {"address": "192.0.2.5", "ca": "-----BEGIN\n'\"$x`"}
        first, rest = self.script(settings).split("\n", 1)
        self.assertEqual(rest, plain)
        # The shell gives Python the whole program, and the settings as they were.
        with tempfile.TemporaryDirectory() as d:
            fake = Path(d) / "python3"
            fake.write_text('#!/bin/bash\nprintf "%s" "$3" > "$OUT/program"; echo "$1 $2 $4" > "$OUT/args"; cat > "$OUT/settings"\n')
            fake.chmod(0o755)
            subprocess.run(["bash", "-c", first], check=True, env={"PATH": f"{d}:/usr/bin:/bin", "OUT": d})
            self.assertEqual((Path(d) / "program").read_text(), (HERE / "skipper_updates.py").read_text().rstrip("\n"))
            self.assertEqual((Path(d) / "args").read_text(), "-I -c apply\n")
            self.assertEqual(json.loads((Path(d) / "settings").read_text()), settings)


class Check(unittest.TestCase):
    """What the test of the update server says."""

    def test_the_copy_of_github(self):
        now = skipper_mirror.datetime.datetime.now().astimezone().isoformat(timespec="seconds")
        self.assertIsNone(skipper_mirror.github({"ok": True, "at": now}))
        self.assertIn("voor het laatst", skipper_mirror.github({"ok": False, "at": now}))
        self.assertIn("voor het laatst", skipper_mirror.github({"ok": True, "at": "2026-01-02T03:04:05+01:00"}))
        for nothing in (None, {}, {"ok": False, "at": ""}):
            self.assertEqual(skipper_mirror.github(nothing), "nog nooit gelukt")

    def test_what_it_passes_on(self):
        s = {"address": "192.0.2.5", "ca": "CA"}
        ask = lambda **kw: skipper_mirror.one_part(types.SimpleNamespace(fetch=mock.Mock(**kw)), s, "x")  # noqa: E731
        self.assertIsNone(ask(return_value=(b"x", {"X-Skipper-Cache": "HIT"})))
        self.assertIn("voorraad", ask(return_value=(b"x", {"X-Skipper-Cache": "STALE"})))
        self.assertIn("502", ask(side_effect=OSError("502")))

    def test_a_proxmox_server_with_the_script_of_before(self):
        old = types.SimpleNamespace(returncode=1, stderr="FOUT: dit mag de beheer-VM hier niet\n")
        with mock.patch.object(skipper_hosts.subprocess, "run", return_value=old):
            self.assertIsNone(skipper_hosts.use_updates("192.0.2.10", None))
            self.assertIn("Opnieuw koppelen", skipper_hosts.use_updates("192.0.2.10", {"address": "192.0.2.5", "ca": "CA"}))

    def test_a_vm(self):
        def ask(code=0, **found):
            out = json.dumps({"address": "192.0.2.5", "error": None, "strangers": [], **found}).encode() if not code else b""
            return skipper_mirror.one_vm(types.SimpleNamespace(remote=lambda *_, **__: types.SimpleNamespace(returncode=code, stdout=out)), "x", {"address": "192.0.2.5"})

        self.assertIsNone(ask())
        for word, kw in (("niet bereikbaar", {"code": 255}), ("oude versie", {"code": 1}), ("apply", {"address": None}), ("firewall", {"error": "x"}), ("other.list", {"strangers": ["other.list"]})):
            self.assertIn(word, ask(**kw))


if __name__ == "__main__":
    unittest.main()
