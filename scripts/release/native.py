#!/usr/bin/env python3
"""The prebuilt native library behind voice input: which builds use it, where
it comes from and what it contains.

    native.py features --target x86_64-unknown-linux-gnu
    native.py fetch --target x86_64-unknown-linux-gnu --out DIR

``sherpa-onnx-sys`` downloads a static library while it is built and does not
check it. ``fetch`` gets the same archive, compares it with the SHA-256 pinned
in ``native.json`` and leaves it in ``--out``; with ``SHERPA_ONNX_ARCHIVE_DIR``
set to that folder the crate uses it and downloads nothing. A target without a
pinned archive is an error, never a fallback.

``features`` prints the Cargo features of ``sky-desktop`` for a target, empty
where voice input is not enabled yet. ``cargo metadata`` does not see what is
inside the archive, so ``sbom.py`` and ``notices.py`` take the components from
here; their licence texts are in ``licenses/native/<name>/``.

Stdlib only.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import sys
import time
import tomllib
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
TEXTS = ROOT / "licenses/native"
MAX_BYTES = 500_000_000
ATTEMPTS = 4


class NativeError(Exception):
    pass


def load(path: Path = ROOT / "scripts/release/native.json") -> dict:
    return json.loads(path.read_text(encoding="utf-8"))


def archive(data: dict, target: str) -> dict:
    entry = data["archives"].get(target)
    if entry is None:
        raise NativeError(f"no archive is pinned for {target}")
    if not re.fullmatch(r"[0-9a-f]{64}", entry.get("sha256", "")):
        raise NativeError(f"the archive for {target} has no valid SHA-256")
    return entry


def features(data: dict, target: str) -> list[str]:
    entry = data["archives"].get(target)
    return list(data["features"]) if entry and entry["enabled"] else []


def components(data: dict, target: str) -> list[dict]:
    """What the archive for ``target`` links in; empty where it is not used."""
    return list(data["components"]) if features(data, target) else []


def check_lock(data: dict, cargo_lock: Path) -> None:
    """The archive must belong to the crate version that is built."""
    lock = tomllib.loads(cargo_lock.read_text(encoding="utf-8"))
    found = {p["version"] for p in lock.get("package", []) if p["name"] == data["crate"]}
    if found != {data["version"]}:
        raise NativeError(
            f"native.json describes {data['crate']} {data['version']}, "
            f"Cargo.lock has {', '.join(sorted(found)) or 'none'}"
        )


def digest(path: Path) -> str:
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def download(url: str, to: Path) -> None:
    for attempt in range(1, ATTEMPTS + 1):
        try:
            with urllib.request.urlopen(url, timeout=60) as response, to.open("wb") as f:
                size = 0
                while chunk := response.read(1 << 20):
                    size += len(chunk)
                    if size > MAX_BYTES:
                        raise NativeError(f"{url} is larger than expected")
                    f.write(chunk)
            return
        except OSError as e:
            if attempt == ATTEMPTS:
                raise NativeError(f"{url}: {e}") from e
            time.sleep(2**attempt)


def fetch(data: dict, target: str, out: Path, get=download) -> Path:
    entry = archive(data, target)
    out.mkdir(parents=True, exist_ok=True)
    path = out / entry["file"]
    if path.is_file() and digest(path) == entry["sha256"]:
        return path
    partial = path.with_name(path.name + ".partial")
    try:
        get(f"{data['base_url']}/{entry['file']}", partial)
        actual = digest(partial)
        if actual != entry["sha256"]:
            raise NativeError(f"{entry['file']}: expected SHA-256 {entry['sha256']}, got {actual}")
        os.replace(partial, path)
    finally:
        partial.unlink(missing_ok=True)
    return path


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="command", required=True)
    for name in ("features", "fetch"):
        p = sub.add_parser(name)
        p.add_argument("--target", required=True, help="Rust target triple of the build")
        if name == "fetch":
            p.add_argument("--out", required=True, type=Path)
    args = ap.parse_args(argv)
    try:
        data = load()
        if args.command == "features":
            print(",".join(features(data, args.target)))
        else:
            check_lock(data, ROOT / "Cargo.lock")
            print(f"verified {fetch(data, args.target, args.out)}")
    except (NativeError, OSError, KeyError, ValueError) as e:
        print(f"error: {e}", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
