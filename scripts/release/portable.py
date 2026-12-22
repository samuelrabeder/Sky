#!/usr/bin/env python3
"""Build the portable archive of a release.

    portable.py --os windows --arch x64 --version V --binary PATH/sky-desktop.exe --notices N --out dist
    portable.py --os macos   --arch arm64 --version V --app PATH/Sky.app --notices N --out dist
    portable.py --os linux   --arch x64 --version V --appimage PATH/Sky.AppImage --notices N --out dist

The archive holds the program, a ``sky-portable`` marker file (which makes
Sky keep its data in ``sky-data/`` next to it, see docs/DISTRIBUTION.md), a
README, the licence and the third-party notices. Entries are sorted and timestamped with
``SOURCE_DATE_EPOCH`` so the same inputs give the same archive.
Stdlib only.
"""

from __future__ import annotations

import argparse
import gzip
import io
import os
import stat
import sys
import tarfile
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]

README = """\
Sky (portable)
==============

Run the program in this folder. The file "sky-portable" next to it makes Sky
keep its settings, conversations and update state in the "sky-data" folder
here, instead of your user profile. Move or delete the folder as a whole.

What stays outside the folder
  * API keys: they live in the operating system's credential store, never in
    files. Remove them in Settings > Providers before deleting the folder.
  * macOS: the web view keeps its storage in your user Library (WebKit
    offers no way to move it). On Windows and Linux it stays in "sky-data".
  * Sky does not start with your computer and does not update itself in
    portable mode; download a newer portable build to update.

Windows needs the Microsoft Edge WebView2 runtime (part of Windows 11 and of
current Windows 10 updates).
"""


def epoch() -> int:
    value = os.environ.get("SOURCE_DATE_EPOCH", "")
    return int(value) if value.isdigit() else 315532800  # 1980-01-01, the zip minimum


def add_zip(z: zipfile.ZipFile, name: str, data: bytes, mode: int = 0o644) -> None:
    import time

    t = time.gmtime(max(epoch(), 315532800))
    info = zipfile.ZipInfo(name, date_time=t[:6])
    info.create_system = 3
    info.external_attr = (stat.S_IFREG | mode) << 16
    info.compress_type = zipfile.ZIP_DEFLATED
    z.writestr(info, data)


def files_of(path: Path):
    if path.is_dir():
        for p in sorted(path.rglob("*")):
            if p.is_file() and not p.is_symlink():
                yield p, p.relative_to(path.parent).as_posix()
    else:
        yield path, path.name


def build_zip(out: Path, items: list[tuple[str, bytes, int]]) -> None:
    with zipfile.ZipFile(out, "w") as z:
        for name, data, mode in sorted(items):
            add_zip(z, name, data, mode)


def build_targz(out: Path, items: list[tuple[str, bytes, int]]) -> None:
    raw = io.BytesIO()
    with tarfile.open(fileobj=raw, mode="w", format=tarfile.PAX_FORMAT) as t:
        for name, data, mode in sorted(items):
            info = tarfile.TarInfo(name)
            info.size = len(data)
            info.mode = mode
            info.mtime = epoch()
            info.uid = info.gid = 0
            info.uname = info.gname = ""
            t.addfile(info, io.BytesIO(data))
    with out.open("wb") as f, gzip.GzipFile(fileobj=f, mode="wb", mtime=0) as g:
        g.write(raw.getvalue())


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--os", required=True, choices=["windows", "macos", "linux"])
    ap.add_argument("--arch", required=True, choices=["x64", "arm64"])
    ap.add_argument("--version", required=True)
    ap.add_argument("--binary", type=Path)
    ap.add_argument("--app", type=Path)
    ap.add_argument("--appimage", type=Path)
    ap.add_argument("--notices", required=True, type=Path, help="THIRD_PARTY_NOTICES.txt from notices.py")
    ap.add_argument("--out", required=True, type=Path)
    args = ap.parse_args()

    program = {"windows": args.binary, "macos": args.app, "linux": args.appimage}[args.os]
    if program is None or not program.exists():
        print(f"error: the program for {args.os} was not given or does not exist: {program}", file=sys.stderr)
        return 2

    if not args.notices.is_file():
        print(f"error: {args.notices} does not exist; run notices.py first", file=sys.stderr)
        return 2

    items: list[tuple[str, bytes, int]] = []
    folder = f"Sky-{args.version}-{args.os}-{args.arch}-portable"
    for path, name in files_of(program):
        mode = 0o755 if os.access(path, os.X_OK) or args.os == "linux" else 0o644
        target = f"{folder}/{name}"
        if args.os == "windows":
            target = f"{folder}/Sky.exe"  # one program file; name it nicely
        items.append((target, path.read_bytes(), mode))
    items.append((f"{folder}/sky-portable", b"", 0o644))
    items.append((f"{folder}/README.txt", README.encode(), 0o644))
    items.append((f"{folder}/LICENSE", (ROOT / "LICENSE").read_bytes(), 0o644))
    items.append((f"{folder}/THIRD_PARTY_NOTICES.txt", args.notices.read_bytes(), 0o644))

    args.out.mkdir(parents=True, exist_ok=True)
    if args.os == "linux":
        out = args.out / f"{folder}.tar.gz"
        build_targz(out, items)
    else:
        out = args.out / f"{folder}.zip"
        build_zip(out, items)
    print(out)
    return 0


if __name__ == "__main__":
    sys.exit(main())
