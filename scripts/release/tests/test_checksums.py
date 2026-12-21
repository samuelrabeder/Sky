from __future__ import annotations

import hashlib
import shutil
import tempfile
import unittest
from pathlib import Path

from _load import run, script

checksums = script("checksums")


class ChecksumTests(unittest.TestCase):
    def setUp(self):
        self.dir = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.dir)
        (self.dir / "Sky-1.0.0-linux-x64.deb").write_bytes(b"deb")
        (self.dir / "Sky-1.0.0-linux-x64.AppImage").write_bytes(b"appimage")
        (self.dir / "SHA256SUMS.asc").write_text("signature")

    def test_generate_then_verify(self):
        self.assertEqual(run("checksums", "generate", str(self.dir)).returncode, 0)
        text = (self.dir / "SHA256SUMS").read_text()
        self.assertEqual(
            text,
            f"{hashlib.sha256(b'appimage').hexdigest()}  Sky-1.0.0-linux-x64.AppImage\n"
            f"{hashlib.sha256(b'deb').hexdigest()}  Sky-1.0.0-linux-x64.deb\n",
        )
        self.assertEqual(run("checksums", "verify", str(self.dir)).returncode, 0)

    def test_custom_name(self):
        self.assertEqual(run("checksums", "generate", str(self.dir), "--out", "SHA256SUMS-linux").returncode, 0)
        self.assertEqual(run("checksums", "verify", str(self.dir), "--sums", "SHA256SUMS-linux").returncode, 0)

    def test_verify_detects_change_missing_and_unlisted(self):
        run("checksums", "generate", str(self.dir))
        (self.dir / "Sky-1.0.0-linux-x64.deb").write_bytes(b"tampered")
        r = run("checksums", "verify", str(self.dir))
        self.assertEqual(r.returncode, 1)
        self.assertIn("MISMATCH Sky-1.0.0-linux-x64.deb", r.stdout)

        (self.dir / "Sky-1.0.0-linux-x64.deb").unlink()
        (self.dir / "extra.bin").write_bytes(b"x")
        r = run("checksums", "verify", str(self.dir))
        self.assertIn("MISSING  Sky-1.0.0-linux-x64.deb", r.stdout)
        self.assertIn("UNLISTED extra.bin", r.stdout)

    def test_parse_rejects_unsafe_and_duplicate_names(self):
        digest = "0" * 64
        for bad in (f"{digest}  ../x", f"{digest}  a/b", f"{digest}  .hidden", f"{digest}  a\n{digest}  a", "nope  a"):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                checksums.parse_sums(bad)
        self.assertEqual(checksums.parse_sums(f"{digest} *a\n\n"), {"a": digest})

    def test_empty_directory_is_an_error(self):
        empty = self.dir / "empty"
        empty.mkdir()
        self.assertEqual(run("checksums", "generate", str(empty)).returncode, 2)


if __name__ == "__main__":
    unittest.main()
