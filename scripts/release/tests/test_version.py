from __future__ import annotations

import json
import shutil
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from io import StringIO
from pathlib import Path
from unittest import mock

from _load import ROOT, script

version = script("version")


def quiet(fn, *args):
    out, err = StringIO(), StringIO()
    with redirect_stdout(out), redirect_stderr(err):
        code = fn(*args)
    return code, out.getvalue(), err.getvalue()


class ParseTests(unittest.TestCase):
    def test_accepts_release_and_prerelease(self):
        self.assertEqual(version.parse("1.2.3"), (1, 2, 3, None))
        self.assertEqual(version.parse("0.2.0-beta.3"), (0, 2, 0, "beta.3"))
        self.assertEqual(version.parse("0.2.0-alpha.nightly.20261219"), (0, 2, 0, "alpha.nightly.20261219"))

    def test_rejects_invalid_versions(self):
        for bad in ("1.2", "01.2.3", "1.2.3-", "1.2.3-01", "v1.2.3", "1.2.3 ", ""):
            with self.subTest(bad=bad), self.assertRaises(version.VersionError):
                version.parse(bad)

    def test_rejects_build_metadata(self):
        with self.assertRaises(version.VersionError):
            version.parse("1.2.3+build.5")

    def test_base_of_drops_prerelease(self):
        self.assertEqual(version.base_of("0.2.0-beta.1"), "0.2.0")


class MsiVersionTests(unittest.TestCase):
    def test_stable_has_three_fields(self):
        self.assertEqual(version.msi_version("1.2.3"), "1.2.3")

    def test_beta_maps_to_fourth_field(self):
        self.assertEqual(version.msi_version("0.2.0-beta.7"), "0.2.0.7")

    def test_nightly_counts_days_since_2024(self):
        self.assertEqual(version.msi_version("0.2.0-alpha.nightly.20240101"), "0.2.0.0")
        self.assertEqual(version.msi_version("0.2.0-alpha.nightly.20261219"), "0.2.0.1083")

    def test_numeric_prerelease(self):
        self.assertEqual(version.msi_version("1.0.0-4"), "1.0.0.4")

    def test_out_of_range(self):
        for bad in ("256.0.0", "1.256.0", "1.0.65536", "1.0.0-beta.65536"):
            with self.subTest(bad=bad), self.assertRaises(version.VersionError):
                version.msi_version(bad)

    def test_unmappable_prerelease(self):
        with self.assertRaises(version.VersionError):
            version.msi_version("1.0.0-rc.1")


class ChannelTests(unittest.TestCase):
    def setUp(self):
        patcher = mock.patch.object(version, "read_cargo_version", return_value="0.2.0")
        patcher.start()
        self.addCleanup(patcher.stop)

    def test_resolve_stable(self):
        r = version.resolve("stable", None, None)
        self.assertEqual(r, {"channel": "stable", "version": "0.2.0", "msi_version": "0.2.0", "prerelease": False, "tag": "v0.2.0"})

    def test_resolve_beta_requires_number(self):
        self.assertEqual(version.resolve("beta", 2, None)["version"], "0.2.0-beta.2")
        self.assertEqual(version.resolve("beta", 2, None)["tag"], "v0.2.0-beta.2")
        for bad in (None, 0, -1):
            with self.subTest(bad=bad), self.assertRaises(version.VersionError):
                version.resolve("beta", bad, None)

    def test_resolve_nightly_requires_date(self):
        r = version.resolve("nightly", None, "20261221")
        self.assertEqual((r["version"], r["tag"], r["prerelease"]), ("0.2.0-alpha.nightly.20261221", "channel-nightly", True))
        for bad in (None, "", "2026-12-21", "2026122"):
            with self.subTest(bad=bad), self.assertRaises(version.VersionError):
                version.resolve("nightly", None, bad)

    def test_channels_sort_nightly_beta_stable(self):
        # SemVer precedence: alpha.* < beta.* < release.
        nightly = version.parse(version.resolve("nightly", None, "20261221")["version"])[3]
        beta = version.parse(version.resolve("beta", 1, None)["version"])[3]
        self.assertLess(nightly, beta)

    def test_channel_of_tag(self):
        self.assertEqual(version.channel_of_tag("v1.0.0"), "stable")
        self.assertEqual(version.channel_of_tag("v1.0.0-beta.2"), "beta")
        for bad in ("1.0.0", "v1.0.0-alpha.nightly.20261221", "vnope"):
            with self.subTest(bad=bad), self.assertRaises(version.VersionError):
                version.channel_of_tag(bad)

    def test_bump(self):
        with mock.patch.object(version, "read_cargo_version", return_value="1.4.9-beta.2"):
            self.assertEqual(version.bump("patch"), "1.4.10")
            self.assertEqual(version.bump("minor"), "1.5.0")
            self.assertEqual(version.bump("major"), "2.0.0")


class RepositoryFilesTests(unittest.TestCase):
    """set/check against a copy of the real files, so the checkout is never touched."""

    FILES = ("Cargo.toml", "Cargo.lock", "apps/desktop/package.json", "apps/desktop/package-lock.json",
             "apps/desktop/src-tauri/tauri.conf.json")

    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.tmp)
        members = version.tomllib.loads((ROOT / "Cargo.toml").read_text())["workspace"]["members"]
        for rel in (*self.FILES, *(f"{m}/Cargo.toml" for m in members)):
            (self.tmp / rel).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(ROOT / rel, self.tmp / rel)
        paths = {
            "ROOT": self.tmp,
            "CARGO_TOML": self.tmp / "Cargo.toml",
            "CARGO_LOCK": self.tmp / "Cargo.lock",
            "PACKAGE_JSON": self.tmp / "apps/desktop/package.json",
            "PACKAGE_LOCK": self.tmp / "apps/desktop/package-lock.json",
            "TAURI_CONF": self.tmp / "apps/desktop/src-tauri/tauri.conf.json",
        }
        for name, value in paths.items():
            patcher = mock.patch.object(version, name, value)
            patcher.start()
            self.addCleanup(patcher.stop)

    def test_real_repository_is_consistent(self):
        self.assertEqual(version.check_consistency(), [])

    def test_set_updates_every_copy_and_stays_consistent(self):
        changed = version.set_version("9.8.7-beta.1")
        self.assertEqual(set(changed), {"Cargo.toml", "Cargo.lock", "apps/desktop/package.json", "apps/desktop/package-lock.json"})
        self.assertEqual(version.read_cargo_version(), "9.8.7-beta.1")
        self.assertEqual(version.check_consistency(), [])
        lock = json.loads((self.tmp / "apps/desktop/package-lock.json").read_text())
        self.assertEqual((lock["version"], lock["packages"][""]["version"]), ("9.8.7-beta.1", "9.8.7-beta.1"))
        self.assertEqual(version.set_version("9.8.7-beta.1"), [])  # idempotent

    def test_every_inheriting_member_is_covered(self):
        crates = version.workspace_crates()
        for expected in ("sky-desktop", "sky-permissions", "sky-memory", "sky-voice", "sky-update"):
            self.assertIn(expected, crates)
        version.set_version("9.8.7")
        lock = (self.tmp / "Cargo.lock").read_text()
        for crate in crates:
            self.assertIn(f'name = "{crate}"\nversion = "9.8.7"', lock)

    def test_check_reports_a_stale_member_in_the_lock(self):
        lock = self.tmp / "Cargo.lock"
        current = version.read_cargo_version()
        text = lock.read_text().replace(f'name = "sky-voice"\nversion = "{current}"', 'name = "sky-voice"\nversion = "0.0.9"')
        lock.write_text(text)
        self.assertEqual(version.check_consistency(), [f"Cargo.lock: sky-voice is 0.0.9, Cargo.toml says {current}"])

    def test_set_rejects_invalid_version_without_writing(self):
        before = (self.tmp / "Cargo.toml").read_text()
        with self.assertRaises(version.VersionError):
            version.set_version("9.8")
        self.assertEqual((self.tmp / "Cargo.toml").read_text(), before)

    def test_check_reports_drift(self):
        pkg = self.tmp / "apps/desktop/package.json"
        data = json.loads(pkg.read_text())
        data["version"] = "0.0.1"
        pkg.write_text(json.dumps(data))
        problems = version.check_consistency()
        self.assertEqual(len(problems), 1)
        self.assertIn("package.json is 0.0.1", problems[0])

    def test_check_refuses_version_in_tauri_conf(self):
        conf = self.tmp / "apps/desktop/src-tauri/tauri.conf.json"
        data = json.loads(conf.read_text())
        data["version"] = "0.0.1"
        conf.write_text(json.dumps(data))
        self.assertTrue(any("tauri.conf.json" in p for p in version.check_consistency()))

    def test_cli_check_with_tag(self):
        current = version.read_cargo_version()
        code, out, _ = quiet(version.main, ["check", "--tag", f"v{current}"])
        self.assertEqual(code, 0)
        self.assertIn("is consistent", out)
        code, _, err = quiet(version.main, ["check", "--tag", "v99.0.0"])
        self.assertEqual(code, 1)
        self.assertIn("does not match", err)
        code, _, err = quiet(version.main, ["check", "--tag", f"v{version.base_of(current)}-beta.4"])
        self.assertEqual(code, 0, err)

    def test_cli_errors_exit_2(self):
        code, _, err = quiet(version.main, ["msi-version", "1.0.0-rc.1"])
        self.assertEqual(code, 2)
        self.assertIn("error:", err)


if __name__ == "__main__":
    unittest.main()
