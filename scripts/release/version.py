#!/usr/bin/env python3
"""Single source of truth for Sky's version, plus release-channel resolution.

The version lives in ``[workspace.package] version`` in ``Cargo.toml``. Every
other place that repeats it (``apps/desktop/package.json``, its lockfile,
the workspace members in ``Cargo.lock``) is kept in step by this script, and
``tauri.conf.json`` deliberately has no ``version`` so Tauri reads Cargo's.

The committed version is always the *next release*, for example ``0.2.0``.
Channels derive their build versions from it:

========  ==============================  ======================================
Channel   Build version                   SemVer order
========  ==============================  ======================================
nightly   ``0.2.0-alpha.nightly.20261219``  lowest
beta      ``0.2.0-beta.3``                  above every nightly of the same base
stable    ``0.2.0``                         above every pre-release
========  ==============================  ======================================

Commands (stdlib only, Python 3.11+)::

    version.py get
    version.py check [--tag vX.Y.Z[-pre]]
    version.py set X.Y.Z[-pre]
    version.py bump major|minor|patch
    version.py resolve --channel stable|beta|nightly [--beta N] [--date YYYYMMDD]
    version.py msi-version X.Y.Z[-pre]
"""

from __future__ import annotations

import argparse
import json
import re
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CARGO_TOML = ROOT / "Cargo.toml"
CARGO_LOCK = ROOT / "Cargo.lock"
PACKAGE_JSON = ROOT / "apps/desktop/package.json"
PACKAGE_LOCK = ROOT / "apps/desktop/package-lock.json"
TAURI_CONF = ROOT / "apps/desktop/src-tauri/tauri.conf.json"

# Official semver.org regular expression.
SEMVER = re.compile(
    r"^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)"
    r"(?:-((?:0|[1-9]\d*|\d*[a-zA-Z-][0-9a-zA-Z-]*)"
    r"(?:\.(?:0|[1-9]\d*|\d*[a-zA-Z-][0-9a-zA-Z-]*))*))?"
    r"(?:\+([0-9a-zA-Z-]+(?:\.[0-9a-zA-Z-]+)*))?$"
)


class VersionError(Exception):
    pass


def parse(version: str) -> tuple[int, int, int, str | None]:
    m = SEMVER.match(version)
    if not m:
        raise VersionError(f"not a valid semantic version: {version!r}")
    if m.group(5):
        raise VersionError("build metadata (+...) is not used by Sky releases")
    return int(m.group(1)), int(m.group(2)), int(m.group(3)), m.group(4)


def base_of(version: str) -> str:
    major, minor, patch, _ = parse(version)
    return f"{major}.{minor}.{patch}"


_WORKSPACE_VERSION = re.compile(
    r"(\[workspace\.package\][^\[]*?^version\s*=\s*\")([^\"]+)(\")", re.M | re.S
)


def read_cargo_version() -> str:
    m = _WORKSPACE_VERSION.search(CARGO_TOML.read_text(encoding="utf-8"))
    if not m:
        raise VersionError("no [workspace.package] version in Cargo.toml")
    return m.group(2)


def workspace_crates() -> list[str]:
    """Names of the workspace members that inherit ``[workspace.package] version``.

    Read from ``Cargo.toml`` each time, so a new crate is covered without
    editing this script (a fixed list silently missed eight crates).
    """
    workspace = tomllib.loads(CARGO_TOML.read_text(encoding="utf-8")).get("workspace", {})
    names: list[str] = []
    for member in workspace.get("members", []):
        if any(c in member for c in "*?["):
            raise VersionError(f"workspace member globs are not supported: {member!r}")
        manifest = tomllib.loads((ROOT / member / "Cargo.toml").read_text(encoding="utf-8"))
        package = manifest.get("package", {})
        version = package.get("version")
        if isinstance(version, dict) and version.get("workspace") is True:
            names.append(package["name"])
    if not names:
        raise VersionError("no workspace member inherits the workspace version")
    return sorted(names)


def _write_if_changed(path: Path, text: str) -> None:
    if path.read_text(encoding="utf-8") != text:
        path.write_text(text, encoding="utf-8", newline="\n")


def set_version(version: str) -> list[str]:
    """Rewrites every file that repeats the version. Returns changed files."""
    parse(version)
    before = {p: p.read_text(encoding="utf-8") for p in (CARGO_TOML, CARGO_LOCK, PACKAGE_JSON, PACKAGE_LOCK)}

    text = before[CARGO_TOML]
    text, n = _WORKSPACE_VERSION.subn(lambda m: m.group(1) + version + m.group(3), text, count=1)
    if n != 1:
        raise VersionError("could not find the workspace version in Cargo.toml")
    _write_if_changed(CARGO_TOML, text)

    lock = before[CARGO_LOCK]
    for crate in workspace_crates():
        pattern = re.compile(rf'(\[\[package\]\]\nname = "{re.escape(crate)}"\nversion = ")[^"]+(")')
        lock, n = pattern.subn(lambda m: m.group(1) + version + m.group(2), lock)
        if n == 0:
            raise VersionError(f"{crate} not found in Cargo.lock")
    _write_if_changed(CARGO_LOCK, lock)

    for path in (PACKAGE_JSON, PACKAGE_LOCK):
        data = json.loads(before[path])
        data["version"] = version
        if "packages" in data and "" in data["packages"]:
            data["packages"][""]["version"] = version
        out = json.dumps(data, indent=2, ensure_ascii=False) + "\n"
        _write_if_changed(path, out)

    return [str(p.relative_to(ROOT)) for p, old in before.items() if p.read_text(encoding="utf-8") != old]


def check_consistency() -> list[str]:
    """Returns a list of problems; empty means every file agrees."""
    problems: list[str] = []
    version = read_cargo_version()
    try:
        parse(version)
    except VersionError as e:
        problems.append(f"Cargo.toml: {e}")

    try:
        crates = workspace_crates()
    except (VersionError, OSError, KeyError, tomllib.TOMLDecodeError) as e:
        problems.append(f"Cargo.toml workspace: {e}")
        crates = []
    lock_text = CARGO_LOCK.read_text(encoding="utf-8")
    for crate in crates:
        m = re.search(rf'\[\[package\]\]\nname = "{re.escape(crate)}"\nversion = "([^"]+)"', lock_text)
        if m is None:
            problems.append(f"Cargo.lock: {crate} missing")
        elif m.group(1) != version:
            problems.append(f"Cargo.lock: {crate} is {m.group(1)}, Cargo.toml says {version}")

    pkg = json.loads(PACKAGE_JSON.read_text(encoding="utf-8"))
    if pkg.get("version") != version:
        problems.append(f"package.json is {pkg.get('version')}, Cargo.toml says {version}")
    lock = json.loads(PACKAGE_LOCK.read_text(encoding="utf-8"))
    for where, value in (("version", lock.get("version")), ("packages[''].version", lock["packages"][""].get("version"))):
        if value != version:
            problems.append(f"package-lock.json {where} is {value}, Cargo.toml says {version}")

    conf = json.loads(TAURI_CONF.read_text(encoding="utf-8"))
    if "version" in conf:
        problems.append("tauri.conf.json must not set 'version' (Cargo.toml is the single source)")
    return problems


def bump(part: str) -> str:
    major, minor, patch, _ = parse(read_cargo_version())
    if part == "major":
        major, minor, patch = major + 1, 0, 0
    elif part == "minor":
        minor, patch = minor + 1, 0
    elif part == "patch":
        patch += 1
    else:
        raise VersionError(f"unknown part {part!r}")
    return f"{major}.{minor}.{patch}"


def msi_version(version: str) -> str:
    """Maps a SemVer version to what Windows Installer accepts.

    Windows Installer versions are ``major.minor.build[.revision]`` with
    major < 256, minor < 256 and build/revision < 65536. Tauri's WiX bundler
    only accepts a numeric pre-release identifier, so Sky passes an explicit
    ``bundle.windows.wix.version``. A pre-release is mapped to the fourth
    field. Note that Windows Installer ignores the fourth field when it
    decides whether a package is an upgrade, so beta and nightly MSI files
    are for testing, not for upgrading in place (the NSIS installer and the
    updater handle those channels).
    """
    major, minor, patch, pre = parse(version)
    if major > 255 or minor > 255 or patch > 65535:
        raise VersionError(f"{version} does not fit an MSI product version")
    if pre is None:
        return f"{major}.{minor}.{patch}"
    ids = pre.split(".")
    if ids[0] == "beta" and len(ids) == 2 and ids[1].isdigit():
        revision = int(ids[1])
    elif ids[0] == "alpha" and ids[-1].isdigit():
        # nightly: days since 2024-01-01 keeps the number below 65536 until 2203.
        from datetime import date

        d = ids[-1]
        revision = (date(int(d[:4]), int(d[4:6]), int(d[6:8])) - date(2024, 1, 1)).days if len(d) == 8 else int(d)
    elif len(ids) == 1 and ids[0].isdigit():
        revision = int(ids[0])
    else:
        raise VersionError(f"cannot map pre-release {pre!r} to an MSI revision")
    if not 0 <= revision <= 65535:
        raise VersionError(f"MSI revision {revision} out of range")
    return f"{major}.{minor}.{patch}.{revision}"


def resolve(channel: str, beta: int | None, date: str | None) -> dict:
    base = base_of(read_cargo_version())
    if channel == "stable":
        version = base
    elif channel == "beta":
        if beta is None or beta < 1:
            raise VersionError("--beta N (N >= 1) is required for the beta channel")
        version = f"{base}-beta.{beta}"
    elif channel == "nightly":
        if not date or not re.fullmatch(r"\d{8}", date):
            raise VersionError("--date YYYYMMDD is required for the nightly channel")
        version = f"{base}-alpha.nightly.{date}"
    else:
        raise VersionError(f"unknown channel {channel!r}")
    return {
        "channel": channel,
        "version": version,
        "msi_version": msi_version(version),
        "prerelease": channel != "stable",
        "tag": f"v{version}" if channel != "nightly" else "channel-nightly",
    }


def channel_of_tag(tag: str) -> str:
    if not tag.startswith("v"):
        raise VersionError(f"release tags start with 'v': {tag!r}")
    _, _, _, pre = parse(tag[1:])
    if pre is None:
        return "stable"
    if pre.startswith("beta."):
        return "beta"
    raise VersionError(f"tag {tag!r}: only stable and -beta.N tags are released; nightly builds are not tagged")


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    sub.add_parser("get")
    c = sub.add_parser("check")
    c.add_argument("--tag")
    s = sub.add_parser("set")
    s.add_argument("version")
    b = sub.add_parser("bump")
    b.add_argument("part", choices=["major", "minor", "patch"])
    r = sub.add_parser("resolve")
    r.add_argument("--channel", required=True, choices=["stable", "beta", "nightly"])
    r.add_argument("--beta", type=int)
    r.add_argument("--date")
    m = sub.add_parser("msi-version")
    m.add_argument("version")
    t = sub.add_parser("channel-of-tag")
    t.add_argument("tag")
    args = ap.parse_args(argv)

    try:
        if args.cmd == "get":
            print(read_cargo_version())
        elif args.cmd == "check":
            problems = check_consistency()
            if args.tag:
                channel = channel_of_tag(args.tag)
                tagged = args.tag[1:]
                if channel == "stable" and tagged != read_cargo_version():
                    problems.append(f"tag {args.tag} does not match Cargo.toml version {read_cargo_version()}")
                if channel == "beta" and base_of(tagged) != base_of(read_cargo_version()):
                    problems.append(f"tag {args.tag} base version differs from Cargo.toml {read_cargo_version()}")
            for p in problems:
                print(f"error: {p}", file=sys.stderr)
            if problems:
                return 1
            print(f"version {read_cargo_version()} is consistent")
        elif args.cmd == "set":
            for f in set_version(args.version):
                print(f"updated {f}")
        elif args.cmd == "bump":
            new = bump(args.part)
            for f in set_version(new):
                print(f"updated {f}")
            print(new)
        elif args.cmd == "resolve":
            print(json.dumps(resolve(args.channel, args.beta, args.date), indent=2))
        elif args.cmd == "msi-version":
            print(msi_version(args.version))
        elif args.cmd == "channel-of-tag":
            print(channel_of_tag(args.tag))
    except VersionError as e:
        print(f"error: {e}", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
