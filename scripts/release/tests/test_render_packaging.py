from __future__ import annotations

import re
import shutil
import tempfile
import unittest
from pathlib import Path

from _load import ROOT, run

FILES = [
    "linux-x64.deb", "linux-arm64.deb", "linux-x64.AppImage",
    "windows-x64-setup.exe", "windows-arm64-setup.exe", "windows-x64.msi",
    "macos-arm64.dmg", "macos-x64.dmg",
]


class RenderPackagingTests(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.tmp)
        self.release = self.tmp / "release"
        self.release.mkdir()
        lines = [f"{i:064x}  Sky-1.2.3-{name}" for i, name in enumerate(FILES, 1)]
        (self.release / "SHA256SUMS").write_text("\n".join(lines) + "\n")

    def render(self, templates: Path | None = None):
        args = ["--release-dir", str(self.release), "--version", "1.2.3", "--tag", "v1.2.3",
                "--base-url", "https://example.invalid/o/r/releases", "--out", str(self.tmp / "out")]
        if templates:
            args += ["--templates", str(templates)]
        return run("render-packaging", *args, env={"SOURCE_DATE_EPOCH": "1766275200"})

    def test_real_templates_render_completely(self):
        r = self.render()
        self.assertEqual(r.returncode, 0, r.stderr)
        rendered = sorted(p.relative_to(self.tmp / "out").as_posix() for p in (self.tmp / "out").rglob("*") if p.is_file())
        templates = sorted(p.relative_to(ROOT / "packaging").as_posix() for p in (ROOT / "packaging").rglob("*")
                           if p.is_file() and p.name != "README.md")
        self.assertEqual(rendered, templates)
        for path in (self.tmp / "out").rglob("*"):
            if path.is_file():
                self.assertIsNone(re.search(r"\{\{", path.read_text()), path)
        cask = (self.tmp / "out/homebrew/Casks/sky.rb").read_text()
        self.assertIn(f'arm:   "{7:064X}"', cask)
        self.assertIn('homepage "https://example.invalid/o/r"', cask)
        winget = (self.tmp / "out/winget/SamuelRabeder.Sky.installer.yaml").read_text()
        self.assertIn('ReleaseDate: "2025-12-21"', winget)
        self.assertIn("https://example.invalid/o/r/releases/download/v1.2.3/Sky-1.2.3-windows-x64-setup.exe", winget)

    def test_missing_hash_fails(self):
        (self.release / "SHA256SUMS").write_text(f"{1:064x}  Sky-1.2.3-linux-x64.deb\n")
        r = self.render()
        self.assertEqual(r.returncode, 1)
        self.assertIn("no release file for {{SHA256:LINUX_ARM64_DEB}}", r.stderr)
        self.assertFalse((self.tmp / "out").exists(), "a failed render must not write files")

    def test_unknown_token_fails(self):
        templates = self.tmp / "templates"
        templates.mkdir()
        (templates / "x.txt").write_text("{{VERSION}} {{SECRET}}")
        r = self.render(templates)
        self.assertEqual(r.returncode, 1)
        self.assertIn("unknown token {{SECRET}}", r.stderr)


if __name__ == "__main__":
    unittest.main()
