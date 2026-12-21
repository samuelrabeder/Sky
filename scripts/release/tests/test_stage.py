from __future__ import annotations

import shutil
import tempfile
import unittest
from pathlib import Path

from _load import run


class StageTests(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.tmp)
        self.bundle = self.tmp / "bundle"
        self.out = self.tmp / "dist"

    def put(self, rel: str, data: bytes = b"x") -> None:
        path = self.bundle / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)

    def stage(self, os_name: str, *extra: str):
        return run("stage", "--os", os_name, "--arch", "arm64", "--version", "1.2.3-beta.1",
                   "--bundle-dir", str(self.bundle), "--out", str(self.out), *extra)

    def test_windows_names_and_signatures(self):
        self.put("nsis/Sky_1.2.3-beta.1_arm64-setup.exe", b"nsis")
        self.put("nsis/Sky_1.2.3-beta.1_arm64-setup.exe.sig", b"sig")
        self.put("msi/Sky_1.2.3.1_arm64_en-US.msi", b"msi")
        r = self.stage("windows")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(
            sorted(p.name for p in self.out.iterdir()),
            ["Sky-1.2.3-beta.1-windows-arm64-setup.exe", "Sky-1.2.3-beta.1-windows-arm64-setup.exe.sig",
             "Sky-1.2.3-beta.1-windows-arm64.msi"],
        )
        self.assertEqual((self.out / "Sky-1.2.3-beta.1-windows-arm64-setup.exe").read_bytes(), b"nsis")

    def test_missing_format_is_an_error(self):
        self.put("nsis/Sky_1.2.3_arm64-setup.exe")
        r = self.stage("windows")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("expected exactly one *.msi", r.stderr)

    def test_two_candidates_are_an_error(self):
        self.put("dmg/Sky_1.dmg")
        self.put("dmg/Sky_2.dmg")
        r = self.stage("macos", "--only", "dmg")
        self.assertIn("found 2", r.stderr)

    def test_only_restricts_formats(self):
        self.put("dmg/Sky_1.2.3_aarch64.dmg", b"dmg")
        r = self.stage("macos", "--only", "dmg")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual([p.name for p in self.out.iterdir()], ["Sky-1.2.3-beta.1-macos-arm64.dmg"])


if __name__ == "__main__":
    unittest.main()
