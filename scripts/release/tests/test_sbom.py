from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from _load import ROOT, script

sbom = script("sbom")


class NpmComponentTests(unittest.TestCase):
    def test_only_shipped_packages_with_purls_and_hashes(self):
        lock = {
            "lockfileVersion": 3,
            "packages": {
                "": {"name": "sky", "version": "1.0.0"},
                "node_modules/react": {"version": "19.0.0", "license": "MIT", "integrity": "sha512-AAAA"},
                "node_modules/@tauri-apps/api": {"version": "2.0.0", "license": "Apache-2.0 OR MIT"},
                "node_modules/a/node_modules/b": {"version": "1.0.0"},
                "node_modules/vitest": {"version": "3.0.0", "dev": True},
                "node_modules/fsevents": {"version": "2.0.0", "devOptional": True},
                "node_modules/local": {"link": True, "resolved": "../local"},
            },
        }
        tmp = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, tmp)
        (tmp / "package-lock.json").write_text(json.dumps(lock))
        comps = {c["name"]: c for c in sbom.npm_components(tmp / "package-lock.json")}
        self.assertEqual(sorted(comps), ["@tauri-apps/api", "b", "react"])
        self.assertEqual(comps["@tauri-apps/api"]["purl"], "pkg:npm/%40tauri-apps/api@2.0.0")
        self.assertEqual(comps["react"]["hashes"], [{"alg": "SHA-512", "content": "000000"}])
        self.assertEqual(comps["@tauri-apps/api"]["licenses"], [{"expression": "Apache-2.0 OR MIT"}])
        self.assertNotIn("licenses", comps["b"])

    def test_old_lockfile_is_refused(self):
        tmp = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, tmp)
        (tmp / "package-lock.json").write_text(json.dumps({"lockfileVersion": 1, "dependencies": {}}))
        with self.assertRaises(sbom.SbomError):
            sbom.npm_components(tmp / "package-lock.json")


class ToolOutputEncodingTests(unittest.TestCase):
    def test_cargo_output_is_read_as_utf8_whatever_the_code_page(self):
        # Windows runners decode with cp1252 by default, which has no byte 0x81.
        done = subprocess.CompletedProcess([], 0, stdout='{"authors": "\u00c1"}', stderr="")
        with mock.patch.object(sbom.subprocess, "run", return_value=done) as run:
            sbom.cargo_metadata("x86_64-pc-windows-msvc", ROOT)
        self.assertEqual(run.call_args.kwargs.get("encoding"), "utf-8")

    def test_no_release_script_reads_text_with_the_platform_encoding(self):
        text_io = re.compile(r"text=True|universal_newlines|\.(?:read|write)_text\((?![^\n]*encoding=)")
        for path in sorted((ROOT / "scripts/release").glob("*.py")):
            for number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
                self.assertIsNone(text_io.search(line), f"{path.name}:{number}: {line.strip()}")


@unittest.skipIf(shutil.which("cargo") is None, "cargo not installed")
class RepositorySbomTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        with mock.patch.dict(os.environ, {"SOURCE_DATE_EPOCH": "1766275200"}):
            cls.linux = sbom.build("x86_64-unknown-linux-gnu", "1.2.3")
            cls.linux_again = sbom.build("x86_64-unknown-linux-gnu", "1.2.3")
            cls.windows = sbom.build("x86_64-pc-windows-msvc", "1.2.3")

    def names(self, bom):
        return {c["name"] for c in bom["components"]}

    def test_reproducible(self):
        self.assertEqual(self.linux, self.linux_again)
        self.assertEqual(self.linux["metadata"]["timestamp"], "2025-12-21T00:00:00Z")

    def test_shape(self):
        bom = self.linux
        self.assertEqual((bom["bomFormat"], bom["specVersion"]), ("CycloneDX", "1.5"))
        self.assertTrue(bom["serialNumber"].startswith("urn:uuid:"))
        app = bom["metadata"]["component"]
        self.assertEqual((app["name"], app["version"], app["type"]), ("sky-desktop", "1.2.3", "application"))
        refs = {c["bom-ref"] for c in bom["components"]} | {app["bom-ref"]}
        for dep in bom["dependencies"]:
            self.assertIn(dep["ref"], refs)
            self.assertTrue(set(dep["dependsOn"]) <= refs, dep["ref"])

    def test_dev_only_dependencies_are_left_out(self):
        names = self.names(self.linux)
        for dev_only in ("wiremock", "vitest", "eslint", "@playwright/test", "typescript"):
            self.assertNotIn(dev_only, names)
        for shipped in ("tauri", "rusqlite", "react", "@tauri-apps/api"):
            self.assertIn(shipped, names)

    def test_platform_specific_crates(self):
        self.assertIn("webkit2gtk", self.names(self.linux))
        self.assertNotIn("webkit2gtk", self.names(self.windows))
        self.assertIn("webview2-com", self.names(self.windows))

    def test_registry_crates_carry_lockfile_hash_and_no_local_paths(self):
        text = json.dumps(self.linux)
        self.assertNotIn(str(ROOT), text)
        self.assertNotIn("path+file", text)
        for c in self.linux["components"]:
            if c.get("purl", "").startswith("pkg:cargo/"):
                self.assertEqual(c["hashes"][0]["alg"], "SHA-256")
                self.assertRegex(c["hashes"][0]["content"], r"^[0-9a-f]{64}$")


if __name__ == "__main__":
    unittest.main()
