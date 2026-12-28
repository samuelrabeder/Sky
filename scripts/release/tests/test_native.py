from __future__ import annotations

import hashlib
import shutil
import tempfile
import unittest
from pathlib import Path

from _load import script

native = script("native")
notices = script("notices")
sbom = script("sbom")

LINUX = "x86_64-unknown-linux-gnu"
ROOT = Path(__file__).resolve().parents[3]


def data(content: bytes = b"archive") -> dict:
    sha = hashlib.sha256(content).hexdigest()
    return {
        "features": ["voice"],
        "crate": "c",
        "version": "1.0.0",
        "base_url": "https://example.org",
        "archives": {
            "on": {"enabled": True, "file": "a.tar.bz2", "sha256": sha},
            "off": {"enabled": False, "file": "b.tar.bz2", "sha256": sha},
            "unpinned": {"enabled": True, "file": "c.tar.bz2", "sha256": ""},
        },
        "components": [{"name": "x", "version": "1", "license": "MIT", "url": "https://example.org/x"}],
    }


class NativeTests(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.tmp)

    def test_features_and_components_only_where_enabled(self):
        self.assertEqual(native.features(data(), "on"), ["voice"])
        for target in ("off", "unknown"):
            self.assertEqual(native.features(data(), target), [])
            self.assertEqual(native.components(data(), target), [])

    def test_a_good_archive_is_kept_and_not_fetched_twice(self):
        calls = []

        def get(url, to):
            calls.append(url)
            to.write_bytes(b"archive")

        for _ in range(2):
            path = native.fetch(data(), "on", self.tmp, get)
        self.assertEqual(path.read_bytes(), b"archive")
        self.assertEqual(calls, ["https://example.org/a.tar.bz2"])

    def test_a_changed_archive_stops_the_build(self):
        with self.assertRaises(native.NativeError):
            native.fetch(data(), "on", self.tmp, lambda _, to: to.write_bytes(b"other"))
        self.assertEqual(list(self.tmp.iterdir()), [])

    def test_a_damaged_file_in_the_folder_is_replaced(self):
        (self.tmp / "a.tar.bz2").write_bytes(b"old")
        path = native.fetch(data(), "on", self.tmp, lambda _, to: to.write_bytes(b"archive"))
        self.assertEqual(path.read_bytes(), b"archive")

    def test_a_target_without_a_pin_is_refused(self):
        for target in ("unpinned", "unknown"):
            with self.assertRaises(native.NativeError):
                native.fetch(data(), target, self.tmp, lambda *_: self.fail("downloaded"))

    def test_another_crate_version_is_refused(self):
        lock = self.tmp / "Cargo.lock"
        lock.write_text('[[package]]\nname = "c"\nversion = "1.0.1"\n')
        with self.assertRaises(native.NativeError):
            native.check_lock(data(), lock)
        lock.write_text('[[package]]\nname = "c"\nversion = "1.0.0"\n')
        native.check_lock(data(), lock)


class RepositoryTests(unittest.TestCase):
    """The checked-in list fits the lock file and has every licence text."""

    def test_pins_versions_and_texts(self):
        real = native.load()
        native.check_lock(real, ROOT / "Cargo.lock")
        for target in real["archives"]:
            native.archive(real, target)
        packages = notices.native_packages(LINUX, native.TEXTS)
        self.assertEqual({p.name for p in packages}, {p.name for p in native.TEXTS.iterdir()})
        text, without = notices.render(packages)
        self.assertEqual(without, [])
        self.assertIn("Copyright (c) Microsoft Corporation", text)
        self.assertIn("THIRD PARTY SOFTWARE NOTICES", text)
        names = {c["name"] for c in sbom.native_components(real, LINUX)}
        self.assertEqual(names, {p.name for p in packages})


if __name__ == "__main__":
    unittest.main()
