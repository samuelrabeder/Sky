#!/usr/bin/env python3
"""Create and verify the ``SHA256SUMS`` file of a release directory.

    checksums.py generate DIR [--out SHA256SUMS]
    checksums.py verify   DIR [--sums SHA256SUMS]

The format is the one ``sha256sum -c`` reads (``<hex>  <name>``), so users
can verify a download without Sky's tooling. ``verify`` is strict: every
listed file must exist and match, and no file in the directory may be
missing from the list (apart from the checksum file and its signatures).
Stdlib only.
"""

from __future__ import annotations

import argparse
import hashlib
import re
import sys
from pathlib import Path

SUMS_NAME = "SHA256SUMS"
# Files that describe the release rather than belong to it.
UNLISTED_SUFFIXES = (".asc", ".minisig")
LINE = re.compile(r"^([0-9a-f]{64}) [ *](.+)$")


def sha256_of(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def release_files(directory: Path, sums_name: str) -> list[Path]:
    files = []
    for p in sorted(directory.iterdir(), key=lambda p: p.name):
        if not p.is_file() or p.is_symlink():
            continue
        if p.name == sums_name or p.name.endswith(UNLISTED_SUFFIXES):
            continue
        files.append(p)
    return files


def generate(directory: Path, out_name: str) -> int:
    files = release_files(directory, out_name)
    if not files:
        print(f"error: no files in {directory}", file=sys.stderr)
        return 2
    lines = [f"{sha256_of(p)}  {p.name}" for p in files]
    (directory / out_name).write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
    print("\n".join(lines))
    return 0


def parse_sums(text: str) -> dict[str, str]:
    entries: dict[str, str] = {}
    for n, raw in enumerate(text.splitlines(), 1):
        if not raw.strip():
            continue
        m = LINE.match(raw)
        if not m:
            raise ValueError(f"line {n} is not a valid checksum line")
        name = m.group(2)
        if "/" in name or "\\" in name or name in (".", "..") or name.startswith("."):
            raise ValueError(f"line {n}: unsafe file name {name!r}")
        if name in entries:
            raise ValueError(f"line {n}: duplicate entry for {name!r}")
        entries[name] = m.group(1)
    return entries


def verify(directory: Path, sums_name: str) -> int:
    sums_path = directory / sums_name
    try:
        entries = parse_sums(sums_path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as e:
        print(f"error: {sums_path}: {e}", file=sys.stderr)
        return 2
    if not entries:
        print(f"error: {sums_path} lists no files", file=sys.stderr)
        return 2
    failed = 0
    for name, expected in sorted(entries.items()):
        path = directory / name
        if not path.is_file():
            print(f"MISSING  {name}")
            failed += 1
        elif sha256_of(path) != expected:
            print(f"MISMATCH {name}")
            failed += 1
        else:
            print(f"ok       {name}")
    for p in release_files(directory, sums_name):
        if p.name not in entries:
            print(f"UNLISTED {p.name}")
            failed += 1
    return 1 if failed else 0


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    g = sub.add_parser("generate")
    g.add_argument("dir", type=Path)
    g.add_argument("--out", default=SUMS_NAME)
    v = sub.add_parser("verify")
    v.add_argument("dir", type=Path)
    v.add_argument("--sums", default=SUMS_NAME)
    args = ap.parse_args()
    if not args.dir.is_dir():
        print(f"error: {args.dir} is not a directory", file=sys.stderr)
        return 2
    return generate(args.dir, args.out) if args.cmd == "generate" else verify(args.dir, args.sums)


if __name__ == "__main__":
    sys.exit(main())
