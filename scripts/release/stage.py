#!/usr/bin/env python3
"""Collect the installers one build produced under canonical names.

    stage.py --os linux|windows|macos --arch x64|arm64 --version V \
             --bundle-dir target/<triple>/release/bundle --out dist

Tauri's own file names differ per platform (``Sky_0.1.0_amd64.deb``,
``Sky_0.1.0_x64-setup.exe``, ...). Release files are renamed to
``Sky-<version>-<os>-<arch>[-setup].<ext>`` so checksums, manifests and the
package-manager recipes can refer to them predictably. A missing expected
installer is an error: a release must not silently lose a format.

Debian packages are passed through ``normalize-deb.py`` (pre-release
ordering, reproducible timestamps). Updater signatures (``.sig``) are copied
along when present. Stdlib only.
"""

from __future__ import annotations

import argparse
import shutil
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent

# (sub-folder of the bundle dir, glob, canonical suffix, signed when a key is configured)
EXPECTED = {
    "linux": [
        ("deb", "*.deb", ".deb", False),
        ("rpm", "*.rpm", ".rpm", False),
        ("appimage", "*.AppImage", ".AppImage", True),
    ],
    "windows": [
        ("nsis", "*-setup.exe", "-setup.exe", True),
        ("msi", "*.msi", ".msi", True),
    ],
    "macos": [
        ("dmg", "*.dmg", ".dmg", False),
        ("macos", "*.app.tar.gz", ".app.tar.gz", True),
    ],
}


def pick(directory: Path, pattern: str) -> Path:
    matches = sorted(directory.glob(pattern))
    if len(matches) != 1:
        raise SystemExit(f"error: expected exactly one {pattern} in {directory}, found {len(matches)}")
    return matches[0]


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--os", required=True, choices=sorted(EXPECTED))
    ap.add_argument("--arch", required=True, choices=["x64", "arm64"])
    ap.add_argument("--version", required=True)
    ap.add_argument("--bundle-dir", required=True, type=Path)
    ap.add_argument("--out", required=True, type=Path)
    ap.add_argument("--only", nargs="*", help="restrict to these formats (folder names)")
    args = ap.parse_args()

    args.out.mkdir(parents=True, exist_ok=True)
    stem = f"Sky-{args.version}-{args.os}-{args.arch}"
    for folder, pattern, suffix, signed in EXPECTED[args.os]:
        if args.only and folder not in args.only:
            continue
        source = pick(args.bundle_dir / folder, pattern)
        target = args.out / f"{stem}{suffix}"
        if folder == "deb":
            made = subprocess.run(
                [sys.executable, str(HERE / "normalize-deb.py"), str(source), "--out-dir", str(args.out / ".deb-tmp")],
                check=True,
                capture_output=True,
                encoding="utf-8",
            ).stdout.strip()
            shutil.move(made, target)
            shutil.rmtree(args.out / ".deb-tmp", ignore_errors=True)
        else:
            shutil.copy2(source, target)
        print(f"staged {target.name}")
        sig = Path(f"{source}.sig")
        if sig.is_file():
            shutil.copy2(sig, Path(f"{target}.sig"))
            print(f"staged {target.name}.sig")
    return 0


if __name__ == "__main__":
    sys.exit(main())
