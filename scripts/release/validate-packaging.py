#!/usr/bin/env python3
"""Validate rendered package-manager files before anyone submits them.

    validate-packaging.py --dir dist/packaging --version V --winget-schemas DIR

``--dir`` is the output of ``render-packaging.py``. Every check must pass; a
missing validator tool is an error, not a skip.

- WinGet: the three manifests against Microsoft's official 1.9.0 JSON schemas
  (``DIR`` holds ``installer.json``, ``defaultLocale.json`` and
  ``version.json``; their SHA-256 must match ``winget-schemas.sha256``), plus
  identifier/version/locale agreement, HTTPS installer URLs and upper-case
  SHA-256 values. YAML scalars are checked as typed by a YAML loader, so an
  unquoted date or an all-digit hash shows up as the wrong type.
- AppStream and desktop entry: ``appstreamcli validate --no-net`` and
  ``desktop-file-validate`` (any output fails).
- Flatpak: ``flatpak-builder --show-manifest`` (an unknown property is only a
  warning there, so any warning fails), app-id = metainfo id = desktop file
  name, HTTPS sources with SHA-256.
- Homebrew cask: ``ruby -c`` plus version, URL and SHA-256 checks.

Needs PyYAML and jsonschema (both MIT); everything else is stdlib.
"""

from __future__ import annotations

import argparse
import hashlib
import re
import shutil
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET
from pathlib import Path

HERE = Path(__file__).resolve().parent
SCHEMA_SUMS = HERE / "winget-schemas.sha256"
HEX64 = re.compile(r"[0-9A-Fa-f]{64}")
WINGET_FILES = {
    "version": "SamuelRabeder.Sky.yaml",
    "defaultLocale": "SamuelRabeder.Sky.locale.en-US.yaml",
    "installer": "SamuelRabeder.Sky.installer.yaml",
}
APP_ID = "dev.sky.desktop"


class Report:
    def __init__(self) -> None:
        self.errors: list[str] = []

    def check(self, ok: bool, where: str, message: str) -> None:
        if not ok:
            self.errors.append(f"{where}: {message}")

    def error(self, where: str, message: str) -> None:
        self.errors.append(f"{where}: {message}")


def run_tool(report: Report, where: str, cmd: list[str]) -> subprocess.CompletedProcess | None:
    if shutil.which(cmd[0]) is None:
        report.error(where, f"{cmd[0]} is not installed")
        return None
    # Some tools (flatpak-builder) leave state in the working directory.
    with tempfile.TemporaryDirectory(prefix="sky-validate-") as scratch:
        return subprocess.run(cmd, capture_output=True, encoding="utf-8", errors="replace", check=False, cwd=scratch)


def is_https(value: object) -> bool:
    return isinstance(value, str) and value.startswith("https://") and " " not in value


def load_yaml(report: Report, path: Path):
    import yaml

    try:
        return yaml.safe_load(path.read_text(encoding="utf-8"))
    except (OSError, yaml.YAMLError) as exc:
        report.error(path.name, f"cannot read YAML: {exc}")
        return None


def verify_schema_files(report: Report, schemas: Path) -> bool:
    expected: dict[str, str] = {}
    for line in SCHEMA_SUMS.read_text(encoding="utf-8").splitlines():
        if line.strip() and not line.startswith("#"):
            digest, _, name = line.partition("  ")
            expected[name.strip()] = digest.strip().lower()
    ok = True
    for name, digest in expected.items():
        path = schemas / name
        if not path.is_file():
            report.error("winget", f"schema {path} is missing")
            ok = False
        elif hashlib.sha256(path.read_bytes()).hexdigest() != digest:
            report.error("winget", f"schema {path} does not match {SCHEMA_SUMS.name}")
            ok = False
    return ok


def validate_winget(report: Report, folder: Path, version: str, schemas: Path) -> None:
    import json

    import jsonschema

    docs = {}
    for kind, name in WINGET_FILES.items():
        path = folder / name
        if not path.is_file():
            report.error(f"winget/{name}", "missing")
            continue
        doc = load_yaml(report, path)
        if not isinstance(doc, dict):
            report.check(doc is None, f"winget/{name}", "is not a YAML mapping")
            continue
        docs[kind] = doc
        report.check(doc.get("ManifestType") == kind, f"winget/{name}", f"ManifestType must be {kind}")

    if verify_schema_files(report, schemas):
        for kind, doc in docs.items():
            schema = json.loads((schemas / f"{kind}.json").read_text(encoding="utf-8"))
            validator = jsonschema.Draft7Validator(schema, format_checker=jsonschema.FormatChecker())
            for err in sorted(validator.iter_errors(doc), key=lambda e: list(e.absolute_path)):
                location = "/".join(str(p) for p in err.absolute_path) or "(root)"
                report.error(f"winget/{WINGET_FILES[kind]}", f"schema: {location}: {err.message}")

    for kind, doc in docs.items():
        where = f"winget/{WINGET_FILES[kind]}"
        report.check(doc.get("PackageIdentifier") == "SamuelRabeder.Sky", where, "PackageIdentifier must be SamuelRabeder.Sky")
        report.check(doc.get("PackageVersion") == version, where, f"PackageVersion must be the string {version!r}")
        report.check(doc.get("ManifestVersion") == "1.9.0", where, "ManifestVersion must be 1.9.0")

    if "version" in docs and "defaultLocale" in docs:
        report.check(docs["version"].get("DefaultLocale") == docs["defaultLocale"].get("PackageLocale"),
                     "winget", "DefaultLocale in the version manifest must match PackageLocale")
    if "defaultLocale" in docs:
        for key in ("PackageUrl", "LicenseUrl"):
            report.check(is_https(docs["defaultLocale"].get(key)), f"winget/{WINGET_FILES['defaultLocale']}",
                         f"{key} must be an https URL")
    if "installer" in docs:
        where = f"winget/{WINGET_FILES['installer']}"
        installers = docs["installer"].get("Installers") or []
        report.check(bool(installers), where, "no installers")
        arches = [i.get("Architecture") for i in installers if isinstance(i, dict)]
        report.check(len(arches) == len(set(arches)), where, "an architecture is listed twice")
        for item in installers:
            if not isinstance(item, dict):
                continue
            arch = item.get("Architecture")
            url = item.get("InstallerUrl")
            digest = item.get("InstallerSha256")
            report.check(is_https(url), where, f"{arch}: InstallerUrl must be an https URL")
            report.check(isinstance(url, str) and url.endswith(f"/Sky-{version}-windows-{arch}-setup.exe"),
                         where, f"{arch}: InstallerUrl must point at Sky-{version}-windows-{arch}-setup.exe")
            report.check(isinstance(digest, str) and HEX64.fullmatch(digest) is not None and digest == digest.upper(),
                         where, f"{arch}: InstallerSha256 must be 64 upper-case hex characters")


def validate_flatpak(report: Report, folder: Path, version: str) -> None:
    manifest = folder / f"{APP_ID}.yml"
    metainfo = folder / f"{APP_ID}.metainfo.xml"
    desktop = folder / f"{APP_ID}.desktop"
    for path in (manifest, metainfo, desktop):
        report.check(path.is_file(), f"flatpak/{path.name}", "missing")
    if not all(p.is_file() for p in (manifest, metainfo, desktop)):
        return

    result = run_tool(report, "flatpak/metainfo", ["appstreamcli", "validate", "--no-net", "--pedantic", str(metainfo)])
    if result is not None:
        report.check(result.returncode == 0, f"flatpak/{metainfo.name}",
                     "appstreamcli validate failed:\n" + (result.stdout + result.stderr).strip())
    try:
        root = ET.parse(metainfo).getroot()
        report.check(root.findtext("id") == APP_ID, f"flatpak/{metainfo.name}", f"<id> must be {APP_ID}")
        report.check(root.findtext("launchable") == desktop.name, f"flatpak/{metainfo.name}",
                     f"<launchable> must be {desktop.name}")
        releases = [r.get("version") for r in root.iter("release")]
        report.check(version in releases, f"flatpak/{metainfo.name}", f"no <release> for {version}")
        homepage = [u.text for u in root.iter("url") if u.get("type") == "homepage"]
        report.check(bool(homepage) and all(is_https(u) for u in homepage), f"flatpak/{metainfo.name}",
                     "homepage URL must be https")
    except ET.ParseError as exc:
        report.error(f"flatpak/{metainfo.name}", f"invalid XML: {exc}")

    result = run_tool(report, "flatpak/desktop", ["desktop-file-validate", str(desktop)])
    if result is not None:
        output = (result.stdout + result.stderr).strip()
        report.check(result.returncode == 0 and not output, f"flatpak/{desktop.name}",
                     "desktop-file-validate: " + (output or f"exit {result.returncode}"))

    doc = load_yaml(report, manifest)
    if not isinstance(doc, dict):
        return
    report.check(doc.get("app-id") == APP_ID, f"flatpak/{manifest.name}", f"app-id must be {APP_ID}")
    remote = [s for m in doc.get("modules") or [] if isinstance(m, dict)
              for s in m.get("sources") or [] if isinstance(s, dict) and "url" in s]
    report.check(bool(remote), f"flatpak/{manifest.name}", "no downloaded sources")
    for source in remote:
        url = source.get("url")
        report.check(is_https(url) and f"/Sky-{version}-" in str(url), f"flatpak/{manifest.name}",
                     f"source {url!r} must be an https URL of version {version}")
        report.check(isinstance(source.get("sha256"), str) and HEX64.fullmatch(source["sha256"]) is not None,
                     f"flatpak/{manifest.name}", f"source {url!r} needs a 64-hex sha256")

    result = run_tool(report, "flatpak/manifest", ["flatpak-builder", "--show-manifest", str(manifest)])
    if result is not None:
        problems = [line for line in result.stderr.splitlines()
                    if "warning" in line.lower() or "unknown property" in line.lower() or "error" in line.lower()]
        report.check(result.returncode == 0 and not problems, f"flatpak/{manifest.name}",
                     "flatpak-builder --show-manifest: " + ("\n".join(problems) or f"exit {result.returncode}"))


def validate_homebrew(report: Report, folder: Path, version: str) -> None:
    cask = folder / "Casks" / "sky.rb"
    where = "homebrew/Casks/sky.rb"
    if not cask.is_file():
        report.error(where, "missing")
        return
    result = run_tool(report, where, ["ruby", "-c", str(cask)])
    if result is not None:
        report.check(result.returncode == 0, where, "ruby -c: " + (result.stdout + result.stderr).strip())
    text = cask.read_text(encoding="utf-8")
    found = re.search(r'^\s*version\s+"([^"]+)"', text, re.MULTILINE)
    report.check(bool(found) and found.group(1) == version, where, f"version must be {version!r}")
    digests = dict(re.findall(r'\b(arm|intel):\s*"([^"]*)"', text[text.find("sha256"):text.find("url ")]))
    for arch in ("arm", "intel"):
        report.check(HEX64.fullmatch(digests.get(arch, "")) is not None, where, f"sha256 {arch} must be 64 hex characters")
    for key in ("url", "homepage"):
        found = re.search(rf'^\s*{key}\s+"([^"]+)"', text, re.MULTILINE)
        report.check(bool(found) and is_https(found.group(1)), where, f"{key} must be an https URL")


def validate(folder: Path, version: str, schemas: Path) -> list[str]:
    report = Report()
    folder, schemas = folder.resolve(), schemas.resolve()  # tools run in a scratch directory
    validate_winget(report, folder / "winget", version, schemas)
    validate_flatpak(report, folder / "flatpak", version)
    validate_homebrew(report, folder / "homebrew", version)
    return report.errors


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--dir", required=True, type=Path, help="output of render-packaging.py")
    ap.add_argument("--version", required=True)
    ap.add_argument("--winget-schemas", required=True, type=Path)
    args = ap.parse_args()
    try:
        import jsonschema  # noqa: F401
        import yaml  # noqa: F401
    except ImportError as exc:
        print(f"error: {exc.name} is required (pip install pyyaml jsonschema)", file=sys.stderr)
        return 2
    if not args.dir.is_dir():
        print(f"error: {args.dir} is not a directory", file=sys.stderr)
        return 2
    errors = validate(args.dir, args.version, args.winget_schemas)
    for error in errors:
        print(f"error: {error}", file=sys.stderr)
    if errors:
        print(f"{len(errors)} problem(s) in {args.dir}", file=sys.stderr)
        return 1
    print(f"packaging files in {args.dir} are valid for {args.version}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
