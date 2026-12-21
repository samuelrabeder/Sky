from __future__ import annotations

import os
import shutil
import subprocess
import tempfile
import time
import unittest
from pathlib import Path

from _load import run, script

normalize = script("normalize-deb")


class DebianVersionTests(unittest.TestCase):
    def test_prerelease_uses_tilde(self):
        self.assertEqual(normalize.debian_version("0.2.0-beta.1"), "0.2.0~beta.1")
        self.assertEqual(normalize.debian_version("0.2.0-alpha.nightly.20261221"), "0.2.0~alpha.nightly.20261221")
        self.assertEqual(normalize.debian_version("0.2.0"), "0.2.0")

    @unittest.skipIf(shutil.which("dpkg") is None, "dpkg not installed")
    def test_beta_sorts_below_release(self):
        lower = subprocess.run(["dpkg", "--compare-versions", normalize.debian_version("0.2.0-beta.1"), "lt", "0.2.0"])
        self.assertEqual(lower.returncode, 0)


@unittest.skipIf(shutil.which("dpkg-deb") is None, "dpkg-deb not installed")
class NormalizeDebTests(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.tmp)
        tree = self.tmp / "tree"
        (tree / "DEBIAN").mkdir(parents=True)
        (tree / "usr/bin").mkdir(parents=True)
        (tree / "DEBIAN/control").write_text(
            "Package: sky\nVersion: 1.2.3-beta.4\nArchitecture: amd64\nMaintainer: test <test@example.invalid>\n"
            "Description: test\n"
        )
        (tree / "usr/bin/sky").write_bytes(b"bin")
        self.deb = self.tmp / "Sky_1.2.3-beta.4_amd64.deb"
        subprocess.run(["dpkg-deb", "--build", str(tree), str(self.deb)], check=True, stdout=subprocess.DEVNULL)

    def normalize(self, out: str):
        return run("normalize-deb", str(self.deb), "--out-dir", str(self.tmp / out), env={"SOURCE_DATE_EPOCH": "1766275200"})

    def test_rewrites_version_and_is_reproducible(self):
        first = self.normalize("a")
        self.assertEqual(first.returncode, 0, first.stderr)
        made = Path(first.stdout.strip())
        self.assertEqual(made.name, "sky_1.2.3~beta.4_amd64.deb")
        field = subprocess.run(["dpkg-deb", "-f", str(made), "Version"], capture_output=True, text=True, check=True)
        self.assertEqual(field.stdout.strip(), "1.2.3~beta.4")
        time.sleep(1.1)  # a later run must not change any timestamp
        os.utime(self.deb)
        second = self.normalize("b")
        self.assertEqual(made.read_bytes(), Path(second.stdout.strip()).read_bytes())

    def test_requires_source_date_epoch(self):
        env = {k: v for k, v in os.environ.items() if k != "SOURCE_DATE_EPOCH"}
        r = subprocess.run([os.sys.executable, str(Path(normalize.__file__)), str(self.deb)], capture_output=True, text=True, env=env)
        self.assertEqual(r.returncode, 2)
        self.assertIn("SOURCE_DATE_EPOCH", r.stderr)


if __name__ == "__main__":
    unittest.main()
