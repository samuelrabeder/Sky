#!/usr/bin/env python3
"""Fill the package-manager templates in ``packaging/`` for one release.

    render-packaging.py --release-dir dist --version V --tag vV \
                        --base-url https://host/owner/repo/releases --out dist/packaging

Templates contain ``{{VERSION}}``, ``{{TAG}}``, ``{{DOWNLOAD_URL}}``, ``{{HOMEPAGE}}``, ``{{DATE}}``
and ``{{SHA256:<KEY>}}`` where ``<KEY>`` is the release file name without the
``Sky-<version>-`` prefix, upper-cased, non-alphanumerics as ``_``
(``windows-x64-setup.exe`` -> ``WINDOWS_X64_SETUP_EXE``). The hashes come from
``SHA256SUMS`` in the release directory. An unknown token or a hash for a file
that is not in the release is an error: nothing is guessed or left as a
placeholder. Stdlib only.
"""

from __future__ import annotations

import argparse
import os
import re
import sys
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
TOKEN = re.compile(r"\{\{\s*([A-Z0-9_]+(?::[A-Z0-9_]+)?)\s*\}\}")


def sums_by_key(release_dir: Path, version: str) -> dict[str, str]:
    result: dict[str, str] = {}
    prefix = f"Sky-{version}-"
    for line in (release_dir / "SHA256SUMS").read_text(encoding="utf-8").splitlines():
        digest, _, name = line.partition("  ")
        if name.startswith(prefix):
            key = re.sub(r"[^A-Za-z0-9]+", "_", name[len(prefix):]).upper()
            result[key] = digest.upper()  # WinGet wants upper-case hashes; others accept it
    return result


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--release-dir", required=True, type=Path)
    ap.add_argument("--version", required=True)
    ap.add_argument("--tag", required=True)
    ap.add_argument("--base-url", required=True)
    ap.add_argument("--templates", type=Path, default=ROOT / "packaging")
    ap.add_argument("--out", required=True, type=Path)
    args = ap.parse_args()

    hashes = sums_by_key(args.release_dir, args.version)
    epoch = os.environ.get("SOURCE_DATE_EPOCH", "")
    date = datetime.fromtimestamp(int(epoch), timezone.utc) if epoch.isdigit() else datetime.now(timezone.utc)
    simple = {
        "VERSION": args.version,
        "TAG": args.tag,
        "DOWNLOAD_URL": f"{args.base_url.rstrip('/')}/download/{args.tag}",
        "HOMEPAGE": re.sub(r"/releases/?$", "", args.base_url.rstrip("/")),
        "DATE": date.strftime("%Y-%m-%d"),
    }

    errors: list[str] = []

    def replace(m: re.Match[str], where: Path) -> str:
        token = m.group(1)
        if token.startswith("SHA256:"):
            key = token.split(":", 1)[1]
            if key not in hashes:
                errors.append(f"{where}: no release file for {{{{SHA256:{key}}}}}")
                return m.group(0)
            return hashes[key]
        if token in simple:
            return simple[token]
        errors.append(f"{where}: unknown token {{{{{token}}}}}")
        return m.group(0)

    # Render everything first and write only when nothing is missing, so a
    # failed run never leaves half-filled files behind.
    rendered: list[tuple[Path, str]] = []
    for template in sorted(args.templates.rglob("*")):
        if not template.is_file() or template.name == "README.md":
            continue
        rel = template.relative_to(args.templates)
        text = TOKEN.sub(lambda m: replace(m, rel), template.read_text(encoding="utf-8"))
        rendered.append((args.out / str(rel).replace("VERSION", args.version), text))
    for e in errors:
        print(f"error: {e}", file=sys.stderr)
    if errors:
        return 1
    for target, text in rendered:
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(text, encoding="utf-8", newline="\n")
    print(f"rendered {len(rendered)} files into {args.out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
