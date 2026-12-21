"""Tests for validate-packaging.py.

The WinGet schema checks need Microsoft's schema files (see
winget-schemas.sha256); point SKY_WINGET_SCHEMAS at a folder that holds them.
Checks that need appstreamcli, desktop-file-validate, flatpak-builder or ruby
are skipped when the tool is not installed; the release-preview job in
bundles.yml installs all of them and runs the validator for real.
"""

from __future__ import annotations

import os
import shutil
import tempfile
import unittest
from pathlib import Path

from _load import run, script

try:
    import jsonschema  # noqa: F401
    import yaml  # noqa: F401

    HAVE_MODULES = True
except ImportError:
    HAVE_MODULES = False

vp = script("validate-packaging")
SCHEMAS = Path(os.environ["SKY_WINGET_SCHEMAS"]) if os.environ.get("SKY_WINGET_SCHEMAS") else None
FILES = ["linux-x64.deb", "linux-arm64.deb", "windows-x64-setup.exe", "windows-arm64-setup.exe",
         "macos-arm64.dmg", "macos-x64.dmg"]


def tools(*names: str) -> bool:
    return all(shutil.which(n) for n in names)


@unittest.skipUnless(HAVE_MODULES, "needs PyYAML and jsonschema")
class ValidatePackagingTests(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.tmp)
        release = self.tmp / "release"
        release.mkdir()
        lines = [f"{i:064x}  Sky-1.0-{name}" for i, name in enumerate(FILES, 1)]
        (release / "SHA256SUMS").write_text("\n".join(lines) + "\n")
        self.out = self.tmp / "out"
        # 1.0 and an all-digit hash are what a YAML loader would type as numbers if unquoted.
        r = run("render-packaging", "--release-dir", str(release), "--version", "1.0", "--tag", "v1.0",
                "--base-url", "https://example.invalid/o/r/releases", "--out", str(self.out),
                env={"SOURCE_DATE_EPOCH": "1766275200"})
        self.assertEqual(r.returncode, 0, r.stderr)

    def edit(self, relative: str, old: str, new: str) -> None:
        path = self.out / relative
        text = path.read_text()
        self.assertIn(old, text)
        path.write_text(text.replace(old, new, 1))

    def errors(self, part: str) -> list[str]:
        report = vp.Report()
        if part == "winget":
            vp.validate_winget(report, self.out / "winget", "1.0", SCHEMAS or self.tmp / "no-schemas")
        elif part == "flatpak":
            vp.validate_flatpak(report, self.out / "flatpak", "1.0")
        else:
            vp.validate_homebrew(report, self.out / "homebrew", "1.0")
        return report.errors

    # WinGet

    @unittest.skipUnless(SCHEMAS, "SKY_WINGET_SCHEMAS not set")
    def test_rendered_winget_manifests_match_the_official_schemas(self):
        self.assertEqual(self.errors("winget"), [])

    @unittest.skipUnless(SCHEMAS, "SKY_WINGET_SCHEMAS not set")
    def test_invalid_installer_type_is_caught_by_the_schema(self):
        self.edit("winget/SamuelRabeder.Sky.installer.yaml", "InstallerType: nullsoft", "InstallerType: nsis")
        self.assertTrue(any("InstallerType" in e for e in self.errors("winget")))

    @unittest.skipUnless(SCHEMAS, "SKY_WINGET_SCHEMAS not set")
    def test_unquoted_date_and_version_are_caught(self):
        self.edit("winget/SamuelRabeder.Sky.installer.yaml", 'ReleaseDate: "2025-12-21"', "ReleaseDate: 2025-12-21")
        self.edit("winget/SamuelRabeder.Sky.yaml", 'PackageVersion: "1.0"', "PackageVersion: 1.0")
        errors = self.errors("winget")
        self.assertTrue(any("ReleaseDate" in e for e in errors), errors)
        self.assertTrue(any("SamuelRabeder.Sky.yaml" in e and "PackageVersion" in e for e in errors), errors)

    def test_cross_file_checks_need_no_schema(self):
        self.edit("winget/SamuelRabeder.Sky.locale.en-US.yaml", "PackageLocale: en-US", "PackageLocale: de-AT")
        self.edit("winget/SamuelRabeder.Sky.installer.yaml", "https://example.invalid", "http://example.invalid")
        errors = self.errors("winget")
        self.assertTrue(any("DefaultLocale" in e for e in errors), errors)
        self.assertTrue(any("x64: InstallerUrl must be an https URL" in e for e in errors), errors)

    def test_schema_files_must_match_the_pinned_hashes(self):
        schemas = self.tmp / "schemas"
        schemas.mkdir()
        for name in ("installer.json", "defaultLocale.json", "version.json"):
            (schemas / name).write_text("{}")
        report = vp.Report()
        self.assertFalse(vp.verify_schema_files(report, schemas))
        self.assertEqual(len(report.errors), 3)
        report = vp.Report()
        self.assertFalse(vp.verify_schema_files(report, self.tmp / "missing"))
        self.assertTrue(all("missing" in e for e in report.errors))

    # Flatpak, AppStream, desktop entry

    @unittest.skipUnless(tools("appstreamcli", "desktop-file-validate", "flatpak-builder"), "validators not installed")
    def test_rendered_flatpak_files_are_valid(self):
        self.assertEqual(self.errors("flatpak"), [])

    @unittest.skipUnless(tools("appstreamcli", "desktop-file-validate", "flatpak-builder"), "validators not installed")
    def test_unknown_flatpak_property_fails_although_flatpak_builder_exits_zero(self):
        self.edit("flatpak/dev.sky.desktop.yml", "command: sky-desktop", "command: sky-desktop\nfinish-argz: []")
        self.assertTrue(any("finish-argz" in e for e in self.errors("flatpak")))

    @unittest.skipUnless(tools("appstreamcli", "desktop-file-validate", "flatpak-builder"), "validators not installed")
    def test_broken_metainfo_and_desktop_entry_are_reported(self):
        self.edit("flatpak/dev.sky.desktop.metainfo.xml", "<id>dev.sky.desktop</id>", "")
        self.edit("flatpak/dev.sky.desktop.desktop", "[Desktop Entry]", "[Desktop Entry]\nBogusKey=1")
        errors = self.errors("flatpak")
        self.assertTrue(any("appstreamcli" in e for e in errors), errors)
        self.assertTrue(any("desktop-file-validate" in e for e in errors), errors)

    def test_missing_validator_is_an_error_not_a_skip(self):
        report = vp.Report()
        self.assertIsNone(vp.run_tool(report, "x", ["sky-no-such-validator", "--version"]))
        self.assertEqual(report.errors, ["x: sky-no-such-validator is not installed"])

    # Homebrew

    @unittest.skipUnless(tools("ruby"), "ruby not installed")
    def test_rendered_cask_is_valid(self):
        self.assertEqual(self.errors("homebrew"), [])

    @unittest.skipUnless(tools("ruby"), "ruby not installed")
    def test_cask_problems_are_reported(self):
        self.edit("homebrew/Casks/sky.rb", 'version "1.0"', 'version "1.1"')
        self.edit("homebrew/Casks/sky.rb", 'sha256 arm:   "', 'sha256 arm:   "00')
        self.edit("homebrew/Casks/sky.rb", "\nend\n", "\n")
        errors = self.errors("homebrew")
        self.assertTrue(any("ruby -c" in e for e in errors), errors)
        self.assertTrue(any("version must be" in e for e in errors), errors)
        self.assertTrue(any("sha256 arm" in e for e in errors), errors)

    # Command line

    @unittest.skipUnless(SCHEMAS and tools("appstreamcli", "desktop-file-validate", "flatpak-builder", "ruby"),
                         "needs schemas and every validator")
    def test_command_line_passes_on_rendered_files(self):
        r = run("validate-packaging", "--dir", str(self.out), "--version", "1.0", "--winget-schemas", str(SCHEMAS))
        self.assertEqual(r.returncode, 0, r.stderr)

    def test_command_line_fails_on_a_wrong_version(self):
        r = run("validate-packaging", "--dir", str(self.out), "--version", "9.9",
                "--winget-schemas", str(SCHEMAS or self.tmp / "no-schemas"))
        self.assertEqual(r.returncode, 1)
        self.assertIn("PackageVersion must be the string '9.9'", r.stderr)


if __name__ == "__main__":
    unittest.main()
