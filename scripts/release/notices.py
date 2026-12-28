#!/usr/bin/env python3
"""Write the licence texts of the third-party code one Sky build ships.

    notices.py --target x86_64-unknown-linux-gnu --out dist/THIRD_PARTY_NOTICES.txt

Covers the same packages as ``sbom.py``: the crates linked into
``sky-desktop`` for ``--target`` (without dev-only ones), the parts of the
prebuilt library behind voice input (``native.py``) and the npm packages
bundled into the web view. The texts are the licence, copyright and notice
files in each package's own source; equal texts are printed once with all
packages they belong to.

A package without such a file is listed separately with its declared licence
and its authors. A package without file and without declared licence is an
error: it must not ship.

Run ``cargo fetch`` and ``npm ci`` first. The same lock files give the
same output. Stdlib only.
"""

from __future__ import annotations

import argparse
import importlib.util
import json
import re
import sys
from collections import defaultdict
from dataclasses import dataclass, field
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]

_spec = importlib.util.spec_from_file_location("sky_release_sbom_base", HERE / "sbom.py")
assert _spec and _spec.loader
sbom = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(sbom)

NOTICE_FILE = re.compile(r"^(licen[sc]es?|copying|copyright|notice|thirdpartynotices|unlicense)([-_. ].*)?$", re.IGNORECASE)
# `LICENSE.rs` or `license.js` would be code, not a text.
CODE_SUFFIXES = {".rs", ".js", ".ts", ".json", ".toml", ".html", ".yml", ".yaml", ".spdx"}
RULE = "=" * 78

HEADER = """\
Third-party notices for Sky
===========================

Sky is released under the MIT licence (see LICENSE). It contains the packages
listed below, which stay under their own licences. The source code of every
package is available at the address given with it.
"""


class NoticesError(Exception):
    pass


@dataclass
class Package:
    name: str
    version: str
    license: str | None
    url: str
    folder: Path
    license_file: str | None = None
    authors: list[str] = field(default_factory=list)

    @property
    def label(self) -> str:
        return f"{self.name} {self.version}"


def cargo_packages(target: str, root: Path) -> list[Package]:
    crates, _ = sbom.shipped_crates(sbom.cargo_metadata(target, root))
    result = []
    for p in crates:
        if not p.get("source"):
            continue  # Sky's own crates
        result.append(
            Package(
                name=p["name"],
                version=p["version"],
                license=p.get("license"),
                url=f"https://crates.io/crates/{p['name']}/{p['version']}",
                folder=Path(p["manifest_path"]).parent,
                license_file=p.get("license_file"),
                authors=p.get("authors") or [],
            )
        )
    return result


def native_packages(target: str, texts: Path) -> list[Package]:
    result = []
    for c in sbom.native.components(sbom.native.load(), target):
        folder = texts / c["name"]
        package = Package(c["name"], c["version"], c["license"], c["url"], folder)
        if not folder.is_dir() or not notice_texts(package):
            raise NoticesError(f"no licence text for {package.label} in {folder}")
        result.append(package)
    return result


def names_only(authors: list[str]) -> list[str]:
    """Author names without mail and web addresses."""
    names = (re.sub(r"\s*(<[^>]*>|\([^)]*\))", "", a).strip() for a in authors)
    return [n for n in names if n]


def npm_author(manifest: dict) -> list[str]:
    author = manifest.get("author")
    if isinstance(author, dict):
        author = author.get("name")
    return [author] if isinstance(author, str) and author else []


def npm_packages(app: Path) -> list[Package]:
    lock = json.loads((app / "package-lock.json").read_text(encoding="utf-8"))
    result = []
    for path, entry in sorted(lock["packages"].items()):
        if not path or entry.get("link") or entry.get("dev") or entry.get("devOptional"):
            continue
        folder = app / path
        if not (folder / "package.json").is_file():
            if entry.get("optional"):
                continue  # not installed on this platform, so not bundled
            raise NoticesError(f"{path} is not installed; run npm ci first")
        manifest = json.loads((folder / "package.json").read_text(encoding="utf-8"))
        name = entry.get("name") or path.rsplit("node_modules/", 1)[-1]
        declared = entry.get("license") or manifest.get("license")
        result.append(
            Package(
                name=name,
                version=entry["version"],
                license=declared if isinstance(declared, str) else None,
                url=f"https://www.npmjs.com/package/{name}/v/{entry['version']}",
                folder=folder,
                authors=npm_author(manifest),
            )
        )
    return result


def read_text(path: Path) -> str:
    text = path.read_bytes().decode("utf-8-sig", errors="replace")
    lines = [line.rstrip() for line in text.replace("\r\n", "\n").replace("\r", "\n").split("\n")]
    return "\n".join(lines).strip("\n")


def notice_texts(package: Package) -> list[str]:
    files = [
        p
        for p in sorted(package.folder.iterdir())
        if NOTICE_FILE.match(p.name) and p.suffix.lower() not in CODE_SUFFIXES
    ]
    texts = []
    for p in files:
        # Some packages keep their texts in a LICENSES folder.
        inner = [p] if p.is_file() else sorted(q for q in p.iterdir() if q.is_file())
        texts += [read_text(q) for q in inner]
    if package.license_file:
        named = package.folder / package.license_file
        if named.is_file():
            texts.append(read_text(named))
    return [t for t in dict.fromkeys(texts) if t]


def render(packages: list[Package]) -> tuple[str, list[Package]]:
    """The document and the packages that ship no licence file."""
    order = sorted(packages, key=lambda p: (p.name.lower(), p.version, p.url))
    by_text: dict[str, list[str]] = defaultdict(list)
    without: list[Package] = []
    for p in order:
        texts = notice_texts(p)
        if not texts:
            if not p.license:
                raise NoticesError(f"{p.label} has neither a licence file nor a declared licence")
            without.append(p)
        for t in texts:
            if p.label not in by_text[t]:
                by_text[t].append(p.label)

    out = [HEADER, "Packages", "--------", ""]
    for p in order:
        out.append(f"{p.label}  ({p.license or 'see text'})  {p.url}")
    out.append("")
    if without:
        out += [
            "Packages whose source contains no licence file",
            "----------------------------------------------",
            "",
            "They declare the licence shown here; its standard text is printed with other",
            "packages below or available at https://spdx.org/licenses/.",
            "",
        ]
        for p in without:
            authors = names_only(p.authors)
            by = f"  by {', '.join(authors)}" if authors else ""
            out.append(f"{p.label}  ({p.license}){by}")
        out.append("")
    for text, labels in sorted(by_text.items(), key=lambda kv: (kv[1][0].lower(), kv[0])):
        out += [RULE, ", ".join(labels), RULE, "", text, ""]
    return "\n".join(out), without


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--target", required=True, help="Rust target triple of the build")
    ap.add_argument("--out", required=True, type=Path)
    args = ap.parse_args(argv)
    try:
        packages = cargo_packages(args.target, ROOT) + native_packages(args.target, sbom.native.TEXTS)
        packages += npm_packages(ROOT / "apps/desktop")
        text, without = render(packages)
    except (NoticesError, sbom.SbomError, OSError, KeyError, ValueError) as e:
        print(f"error: {e}", file=sys.stderr)
        return 2
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(text, encoding="utf-8", newline="\n")
    print(f"wrote {args.out}: {len(packages)} packages, {len(without)} without a licence file")
    return 0


if __name__ == "__main__":
    sys.exit(main())
