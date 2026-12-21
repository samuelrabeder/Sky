from __future__ import annotations

import json
import shutil
import tempfile
import unittest
from pathlib import Path

from _load import run


class UpdaterManifestTests(unittest.TestCase):
    def setUp(self):
        self.dir = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.dir)
        for name in ("linux-x64.AppImage", "linux-x64.deb", "windows-x64-setup.exe", "windows-x64.msi", "macos-arm64.dmg"):
            (self.dir / f"Sky-1.2.3-{name}").write_bytes(b"x")

    def manifest(self, base: str = "https://example.invalid/o/r/releases"):
        return run("updater-manifest", "--dir", str(self.dir), "--version", "1.2.3", "--tag", "v1.2.3",
                   "--base-url", base, env={"SOURCE_DATE_EPOCH": "1766275200"})

    def test_unsigned_release_gets_no_manifest(self):
        r = self.manifest()
        self.assertEqual(r.returncode, 1)
        self.assertIn("no signed updater artifacts", r.stderr)
        self.assertFalse((self.dir / "latest.json").exists())

    def test_signed_artifacts_only(self):
        (self.dir / "Sky-1.2.3-linux-x64.AppImage.sig").write_text("SIG-APPIMAGE\n")
        (self.dir / "Sky-1.2.3-windows-x64.msi.sig").write_text("SIG-MSI")
        (self.dir / "Sky-1.2.3-linux-x64.deb.sig").write_text("never used")
        r = self.manifest()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("windows-x64-setup.exe has no signature", r.stderr)
        data = json.loads((self.dir / "latest.json").read_text())
        self.assertEqual(data["version"], "1.2.3")
        self.assertEqual(data["pub_date"], "2025-12-21T00:00:00Z")
        self.assertEqual(sorted(data["platforms"]), ["linux-x86_64", "linux-x86_64-appimage", "windows-x86_64-msi"])
        self.assertEqual(data["platforms"]["linux-x86_64"]["signature"], "SIG-APPIMAGE")
        self.assertEqual(
            data["platforms"]["windows-x86_64-msi"]["url"],
            "https://example.invalid/o/r/releases/download/v1.2.3/Sky-1.2.3-windows-x64.msi",
        )
        self.assertNotIn("deb", json.dumps(data))

    def test_plain_http_is_refused(self):
        self.assertEqual(self.manifest("http://example.invalid/releases").returncode, 2)


if __name__ == "__main__":
    unittest.main()
