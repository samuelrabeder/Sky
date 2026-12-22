from __future__ import annotations

import shutil
import tarfile
import tempfile
import unittest
import zipfile
from pathlib import Path

from _load import run


class PortableTests(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.tmp)
        self.notices = self.tmp / "notices.txt"
        self.notices.write_text("licence texts", encoding="utf-8")

    def build(self, out: str, *args: str):
        return run("portable", "--version", "1.2.3", "--out", str(self.tmp / out), "--notices", str(self.notices), *args,
                   env={"SOURCE_DATE_EPOCH": "1766275200"})

    def test_windows_zip_is_reproducible(self):
        exe = self.tmp / "sky-desktop.exe"
        exe.write_bytes(b"MZ")
        first = self.build("a", "--os", "windows", "--arch", "x64", "--binary", str(exe))
        second = self.build("b", "--os", "windows", "--arch", "x64", "--binary", str(exe))
        self.assertEqual(first.returncode, 0, first.stderr)
        a = self.tmp / "a/Sky-1.2.3-windows-x64-portable.zip"
        self.assertEqual(a.read_bytes(), (self.tmp / "b/Sky-1.2.3-windows-x64-portable.zip").read_bytes())
        with zipfile.ZipFile(a) as z:
            folder = "Sky-1.2.3-windows-x64-portable/"
            self.assertEqual(sorted(z.namelist()), [folder + n for n in ("LICENSE", "README.txt", "Sky.exe", "THIRD_PARTY_NOTICES.txt", "sky-portable")])
            self.assertEqual(z.read(folder + "Sky.exe"), b"MZ")
            self.assertEqual(z.read(folder + "THIRD_PARTY_NOTICES.txt"), b"licence texts")

    def test_macos_app_folder(self):
        app = self.tmp / "Sky.app/Contents/MacOS"
        app.mkdir(parents=True)
        (app / "sky-desktop").write_bytes(b"bin")
        (app / "sky-desktop").chmod(0o755)
        r = self.build("m", "--os", "macos", "--arch", "arm64", "--app", str(self.tmp / "Sky.app"))
        self.assertEqual(r.returncode, 0, r.stderr)
        with zipfile.ZipFile(self.tmp / "m/Sky-1.2.3-macos-arm64-portable.zip") as z:
            info = z.getinfo("Sky-1.2.3-macos-arm64-portable/Sky.app/Contents/MacOS/sky-desktop")
            self.assertEqual(info.external_attr >> 16 & 0o777, 0o755)

    def test_linux_tarball_keeps_appimage_executable(self):
        appimage = self.tmp / "Sky-1.2.3-linux-x64.AppImage"
        appimage.write_bytes(b"\x7fELF")
        r = self.build("l", "--os", "linux", "--arch", "x64", "--appimage", str(appimage))
        self.assertEqual(r.returncode, 0, r.stderr)
        with tarfile.open(self.tmp / "l/Sky-1.2.3-linux-x64-portable.tar.gz") as t:
            member = t.getmember("Sky-1.2.3-linux-x64-portable/Sky-1.2.3-linux-x64.AppImage")
            self.assertEqual(member.mode, 0o755)
            self.assertEqual(member.mtime, 1766275200)
            self.assertIn("Sky-1.2.3-linux-x64-portable/sky-portable", t.getnames())

    def test_missing_program_is_an_error(self):
        r = self.build("x", "--os", "linux", "--arch", "x64")
        self.assertEqual(r.returncode, 2)

    def test_missing_notices_are_an_error(self):
        self.notices.unlink()
        exe = self.tmp / "sky-desktop.exe"
        exe.write_bytes(b"MZ")
        r = self.build("x", "--os", "windows", "--arch", "x64", "--binary", str(exe))
        self.assertEqual(r.returncode, 2)
        self.assertIn("notices.py", r.stderr)


if __name__ == "__main__":
    unittest.main()
