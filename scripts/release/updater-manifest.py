#!/usr/bin/env python3
"""Write the static update manifest (``latest.json``) for one release.

    updater-manifest.py --dir dist --version V --tag vV --base-url https://host/owner/repo/releases \
                        [--notes-file NOTES.md] [--out dist/latest.json]

For every updater artifact in ``--dir`` that has a ``.sig`` file next to it,
one platform entry is written (format of ``tauri-plugin-updater``). Entries
use the bundle-type keys the plugin looks up first
(``linux-x86_64-appimage``, ``windows-x86_64-nsis``, ``windows-x86_64-msi``,
``darwin-aarch64-app``) plus the plain ``<os>-<arch>`` fallback, which points
at the same file. Only installs Sky updates itself are listed; ``.deb`` and
``.rpm`` are updated by the system package manager and never appear here.

The script refuses to write a manifest without any signed artifact, and
never invents a signature. Stdlib only.
"""

from __future__ import annotations

import argparse
import json
import os
import sys
from datetime import datetime, timezone
from pathlib import Path

# canonical suffix -> (updater os, bundle type, fallback for the plain key?)
ARTIFACTS = [
    ("linux", "appimage", ".AppImage", "appimage", True),
    ("windows", "nsis", "-setup.exe", "nsis", True),
    ("windows", "msi", ".msi", "msi", False),
    ("macos", "app", ".app.tar.gz", "app", True),
]
OS_KEY = {"linux": "linux", "windows": "windows", "macos": "darwin"}
ARCH_KEY = {"x64": "x86_64", "arm64": "aarch64"}


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--dir", required=True, type=Path)
    ap.add_argument("--version", required=True)
    ap.add_argument("--tag", required=True, help="release tag the files are published under")
    ap.add_argument("--base-url", required=True, help="releases page, e.g. https://host/owner/repo/releases")
    ap.add_argument("--notes-file", type=Path)
    ap.add_argument("--out", type=Path)
    args = ap.parse_args()

    if not args.base_url.startswith("https://"):
        print("error: --base-url must be https", file=sys.stderr)
        return 2
    download = f"{args.base_url.rstrip('/')}/download/{args.tag}"
    platforms: dict[str, dict[str, str]] = {}
    for os_name, _bundle, suffix, bundle_key, fallback in ARTIFACTS:
        for arch, arch_key in ARCH_KEY.items():
            name = f"Sky-{args.version}-{os_name}-{arch}{suffix}"
            artifact, sig = args.dir / name, args.dir / f"{name}.sig"
            if not artifact.is_file():
                continue
            if not sig.is_file():
                print(f"note: {name} has no signature, left out of the manifest", file=sys.stderr)
                continue
            entry = {"url": f"{download}/{name}", "signature": sig.read_text(encoding="utf-8").strip()}
            platforms[f"{OS_KEY[os_name]}-{arch_key}-{bundle_key}"] = entry
            if fallback:
                platforms[f"{OS_KEY[os_name]}-{arch_key}"] = entry
    if not platforms:
        print("error: no signed updater artifacts found; not writing a manifest", file=sys.stderr)
        return 1

    epoch = os.environ.get("SOURCE_DATE_EPOCH", "")
    when = datetime.fromtimestamp(int(epoch), timezone.utc) if epoch.isdigit() else datetime.now(timezone.utc)
    manifest = {
        "version": args.version,
        "notes": args.notes_file.read_text(encoding="utf-8").strip() if args.notes_file else "",
        "pub_date": when.strftime("%Y-%m-%dT%H:%M:%SZ"),
        "platforms": dict(sorted(platforms.items())),
    }
    out = args.out or args.dir / "latest.json"
    out.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {out} with {len(platforms)} platform keys")
    return 0


if __name__ == "__main__":
    sys.exit(main())
