#!/usr/bin/env python3
"""Make a Tauri-built .deb correct and reproducible.

Tauri copies the SemVer version into the Debian control file unchanged. For a
pre-release such as ``0.2.0-beta.1`` dpkg reads ``beta.1`` as the Debian
*revision*, which sorts ABOVE the final ``0.2.0``: after installing the beta,
the final release would look like a downgrade. Debian's convention is ``~``
(``0.2.0~beta.1`` sorts below ``0.2.0``). This script rewrites the control
file accordingly and rebuilds the archive with every timestamp clamped to
``SOURCE_DATE_EPOCH`` so identical inputs give an identical .deb.

    normalize-deb.py IN.deb [--out-dir DIR]     (needs dpkg-deb; SOURCE_DATE_EPOCH)

Prints the path of the new file. Stdlib only.
"""

from __future__ import annotations

import argparse
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path


def debian_version(semver: str) -> str:
    """``1.2.3-beta.1`` -> ``1.2.3~beta.1``; plain versions are unchanged."""
    return re.sub(r"^(\d+\.\d+\.\d+)-", r"\1~", semver, count=1)


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("deb", type=Path)
    ap.add_argument("--out-dir", type=Path)
    args = ap.parse_args()
    if shutil.which("dpkg-deb") is None:
        print("error: dpkg-deb is required", file=sys.stderr)
        return 2
    epoch = os.environ.get("SOURCE_DATE_EPOCH")
    if not epoch or not epoch.isdigit():
        print("error: SOURCE_DATE_EPOCH must be set (unix seconds)", file=sys.stderr)
        return 2

    with tempfile.TemporaryDirectory() as tmp:
        tree = Path(tmp) / "tree"
        subprocess.run(["dpkg-deb", "-R", str(args.deb), str(tree)], check=True)
        control = tree / "DEBIAN" / "control"
        text = control.read_text(encoding="utf-8")
        m = re.search(r"^Version: (\S+)$", text, re.M)
        if not m:
            print("error: no Version field in control file", file=sys.stderr)
            return 2
        new_version = debian_version(m.group(1))
        control.write_text(text[: m.start(1)] + new_version + text[m.end(1):], encoding="utf-8")

        arch = re.search(r"^Architecture: (\S+)$", text, re.M)
        name = re.search(r"^Package: (\S+)$", text, re.M)
        if not arch or not name:
            print("error: control file lacks Package or Architecture", file=sys.stderr)
            return 2
        out_dir = args.out_dir or args.deb.parent
        out_dir.mkdir(parents=True, exist_ok=True)
        out = out_dir / f"{name.group(1)}_{new_version}_{arch.group(1)}.deb"
        env = dict(os.environ, SOURCE_DATE_EPOCH=epoch)
        subprocess.run(
            ["dpkg-deb", "--root-owner-group", "-Zxz", "--build", str(tree), str(out)],
            check=True,
            env=env,
            stdout=subprocess.DEVNULL,
        )
    print(out)
    return 0


if __name__ == "__main__":
    sys.exit(main())
