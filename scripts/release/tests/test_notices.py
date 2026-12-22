from __future__ import annotations

import json
import shutil
import tempfile
import unittest
from pathlib import Path

from _load import script

notices = script("notices")


class NoticesTests(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.tmp)

    def package(self, name: str, files: dict[str, str], license: str | None = "MIT", **extra):
        folder = self.tmp / name
        folder.mkdir()
        for file, text in files.items():
            (folder / file).parent.mkdir(exist_ok=True)
            (folder / file).write_bytes(text.encode())
        return notices.Package(name, "1.0.0", license, f"https://example.org/{name}", folder, **extra)

    def test_equal_texts_are_printed_once_with_every_package(self):
        a = self.package("a", {"LICENSE": "Copyright A\nterms\n"})
        b = self.package("b", {"license.txt": "Copyright A  \r\nterms\r\n", "NOTICE": "notice of b"})
        text, without = notices.render([b, a])
        self.assertEqual(text.count("Copyright A\nterms"), 1)
        self.assertIn("a 1.0.0, b 1.0.0", text)
        self.assertIn("notice of b", text)
        self.assertEqual(without, [])

    def test_finds_the_usual_names_but_no_code(self):
        p = self.package("a", {
            "LICENSE-MIT": "mit", "LICENCE.md": "british", "COPYING": "copying", "UNLICENSE": "un",
            "LICENSES/BSD.txt": "bsd", "license.rs": "code", "licensing.md": "about", "README.md": "readme",
        })
        self.assertEqual(sorted(notices.notice_texts(p)), ["british", "bsd", "copying", "mit", "un"])

    def test_the_licence_file_of_the_manifest_counts(self):
        p = self.package("a", {"docs.txt": "special terms"}, license=None, license_file="docs.txt")
        self.assertEqual(notices.notice_texts(p), ["special terms"])

    def test_a_package_without_a_file_is_listed_without_addresses(self):
        p = self.package("a", {}, authors=["Ann Example <ann@example.org>"])
        text, without = notices.render([p])
        self.assertEqual(without, [p])
        self.assertIn("a 1.0.0  (MIT)  by Ann Example\n", text)
        self.assertNotIn("ann@example.org", text)

    def test_a_package_without_any_licence_stops_the_release(self):
        with self.assertRaises(notices.NoticesError):
            notices.render([self.package("a", {}, license=None)])

    def test_npm_packages_that_ship(self):
        app = self.tmp / "app"
        lock = {"packages": {
            "": {"name": "app"},
            "node_modules/ship": {"version": "1.0.0", "license": "MIT"},
            "node_modules/tool": {"version": "1.0.0", "dev": True},
            "node_modules/other-os": {"version": "1.0.0", "optional": True},
        }}
        (app / "node_modules/ship").mkdir(parents=True)
        (app / "node_modules/ship/package.json").write_text("{}")
        (app / "package-lock.json").write_text(json.dumps(lock))
        self.assertEqual([p.name for p in notices.npm_packages(app)], ["ship"])
        shutil.rmtree(app / "node_modules/ship")
        with self.assertRaises(notices.NoticesError):
            notices.npm_packages(app)


if __name__ == "__main__":
    unittest.main()
