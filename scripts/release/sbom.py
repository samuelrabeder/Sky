#!/usr/bin/env python3
"""Write a CycloneDX 1.5 SBOM (JSON) of what one Sky build ships.

    sbom.py --target x86_64-unknown-linux-gnu --version V --out dist/Sky-V-linux-x64.cdx.json

Components:

* Rust crates linked into ``sky-desktop`` for ``--target``: the normal and
  build dependencies that ``cargo metadata --locked --filter-platform`` resolves
  from ``sky-desktop`` (dev-only crates are left out). Crates from crates.io get
  a ``pkg:cargo`` purl and the SHA-256 recorded in ``Cargo.lock``; workspace
  crates are listed without a purl because they are not published.
* What the prebuilt library of voice input contains, for targets that use it
  (``native.py``). Cargo does not know these.
* npm packages bundled into the web view: entries of
  ``apps/desktop/package-lock.json`` that are not development-only, with a
  ``pkg:npm`` purl and the lockfile's SHA-512 integrity.

Licences are copied from the manifests as SPDX expressions; a package that
declares none is listed without one (nothing is guessed). ``SOURCE_DATE_EPOCH``
sets the timestamp and the serial number is derived from the content, so the
same inputs give the same file. Needs ``cargo`` on PATH. Stdlib only
(Python 3.11+ for ``tomllib``).
"""

from __future__ import annotations

import argparse
import base64
import hashlib
import importlib.util
import json
import os
import subprocess
import sys
import tomllib
import uuid
from datetime import datetime, timezone
from pathlib import Path
from urllib.parse import quote

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]

_spec = importlib.util.spec_from_file_location("sky_release_native_base", HERE / "native.py")
assert _spec and _spec.loader
native = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(native)

ROOT_CRATE = "sky-desktop"
CRATES_IO = "registry+https://github.com/rust-lang/crates.io-index"


class SbomError(Exception):
    pass


def cargo_metadata(target: str, manifest_dir: Path) -> dict:
    cmd = ["cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", target]
    if enabled := native.features(native.load(), target):
        cmd += ["--features", ",".join(f"{ROOT_CRATE}/{f}" for f in enabled)]
    try:
        done = subprocess.run(cmd, cwd=manifest_dir, check=True, capture_output=True, encoding="utf-8")
    except FileNotFoundError as e:
        raise SbomError("cargo is not on PATH") from e
    except subprocess.CalledProcessError as e:
        raise SbomError(f"cargo metadata failed: {e.stderr.strip()}") from e
    return json.loads(done.stdout)


def lock_checksums(cargo_lock: Path) -> dict[tuple[str, str], str]:
    data = tomllib.loads(cargo_lock.read_text(encoding="utf-8"))
    return {
        (p["name"], p["version"]): p["checksum"]
        for p in data.get("package", [])
        if "checksum" in p
    }


def shipped_crates(meta: dict) -> tuple[list[dict], dict[str, list[str]]]:
    """Packages reachable from the root crate without dev edges, plus the edges."""
    packages = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    roots = [pid for pid, p in packages.items() if p["name"] == ROOT_CRATE and pid in meta["workspace_members"]]
    if len(roots) != 1:
        raise SbomError(f"expected one workspace crate named {ROOT_CRATE}, found {len(roots)}")
    edges: dict[str, list[str]] = {}
    seen: set[str] = set()
    queue = [roots[0]]
    while queue:
        pid = queue.pop()
        if pid in seen:
            continue
        seen.add(pid)
        out = []
        for dep in nodes[pid]["deps"]:
            if any(k.get("kind") != "dev" for k in dep["dep_kinds"]):
                out.append(dep["pkg"])
                queue.append(dep["pkg"])
        edges[pid] = sorted(set(out))
    return [packages[pid] for pid in sorted(seen)], edges


def crate_ref(pkg: dict) -> str:
    """Stable reference without local paths (cargo ids embed the checkout path)."""
    if pkg.get("source") == CRATES_IO:
        return f"pkg:cargo/{pkg['name']}@{pkg['version']}"
    return f"cargo:{pkg['name']}@{pkg['version']}"


def crate_component(pkg: dict, checksums: dict[tuple[str, str], str]) -> dict:
    comp: dict = {
        "type": "application" if pkg["name"] == ROOT_CRATE else "library",
        "bom-ref": crate_ref(pkg),
        "name": pkg["name"],
        "version": pkg["version"],
    }
    if pkg.get("license"):
        comp["licenses"] = [{"expression": pkg["license"]}]
    if pkg.get("source") == CRATES_IO:
        comp["purl"] = f"pkg:cargo/{pkg['name']}@{pkg['version']}"
        digest = checksums.get((pkg["name"], pkg["version"]))
        if digest is None:
            raise SbomError(f"Cargo.lock has no checksum for {pkg['name']} {pkg['version']}")
        comp["hashes"] = [{"alg": "SHA-256", "content": digest}]
    elif pkg.get("source"):
        comp["externalReferences"] = [{"type": "distribution", "url": pkg["source"]}]
    return comp


def npm_components(package_lock: Path) -> list[dict]:
    lock = json.loads(package_lock.read_text(encoding="utf-8"))
    if lock.get("lockfileVersion", 0) < 2:
        raise SbomError(f"{package_lock}: lockfileVersion 2 or 3 is required")
    result = []
    for path, entry in sorted(lock["packages"].items()):
        if not path or entry.get("link") or entry.get("dev") or entry.get("devOptional"):
            continue
        name = entry.get("name") or path.rsplit("node_modules/", 1)[-1]
        version = entry.get("version")
        if not version:
            raise SbomError(f"{package_lock}: {path} has no version")
        purl_name = "%40" + quote(name[1:], safe="/") if name.startswith("@") else quote(name, safe="")
        comp: dict = {
            "type": "library",
            "bom-ref": f"npm:{path}@{version}",
            "name": name,
            "version": version,
            "purl": f"pkg:npm/{purl_name}@{version}",
        }
        if isinstance(entry.get("license"), str):
            comp["licenses"] = [{"expression": entry["license"]}]
        integrity = entry.get("integrity", "")
        if integrity.startswith("sha512-"):
            comp["hashes"] = [{"alg": "SHA-512", "content": base64.b64decode(integrity[7:]).hex()}]
        result.append(comp)
    return result


def native_components(data: dict, target: str) -> list[dict]:
    return [
        {
            "type": "library",
            "bom-ref": f"native:{c['name']}@{c['version']}",
            "name": c["name"],
            "version": c["version"],
            "licenses": [{"license": {"name": c["license"]}}],
            "externalReferences": [{"type": "website", "url": c["url"]}],
        }
        for c in native.components(data, target)
    ]


def build(target: str, version: str, root: Path = ROOT) -> dict:
    meta = cargo_metadata(target, root)
    crates, edges = shipped_crates(meta)
    checksums = lock_checksums(root / "Cargo.lock")
    root_pkg = next(p for p in crates if p["name"] == ROOT_CRATE)
    components = [crate_component(p, checksums) for p in crates if p["id"] != root_pkg["id"]]
    refs = {p["id"]: crate_ref(p) for p in crates}
    if len(set(refs.values())) != len(refs):
        raise SbomError("two shipped crates share a name and version")
    components += native_components(native.load(), target)
    components += npm_components(root / "apps/desktop/package-lock.json")

    epoch = os.environ.get("SOURCE_DATE_EPOCH", "")
    when = datetime.fromtimestamp(int(epoch), timezone.utc) if epoch.isdigit() else datetime.now(timezone.utc)
    app = crate_component(root_pkg, checksums)
    app["version"] = version
    app["properties"] = [{"name": "sky:rust-target", "value": target}]
    bom = {
        "bomFormat": "CycloneDX",
        "specVersion": "1.5",
        "version": 1,
        "metadata": {
            "timestamp": when.strftime("%Y-%m-%dT%H:%M:%SZ"),
            "tools": {"components": [{"type": "application", "name": "scripts/release/sbom.py"}]},
            "component": app,
        },
        "components": components,
        "dependencies": sorted(
            ({"ref": refs[pid], "dependsOn": sorted(refs[d] for d in deps)} for pid, deps in edges.items()),
            key=lambda d: d["ref"],
        ),
    }
    body = json.dumps(bom, sort_keys=True).encode()
    bom["serialNumber"] = uuid.uuid5(uuid.NAMESPACE_URL, hashlib.sha256(body).hexdigest()).urn
    return bom


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--target", required=True, help="Rust target triple of the build")
    ap.add_argument("--version", required=True)
    ap.add_argument("--out", required=True, type=Path)
    args = ap.parse_args(argv)
    try:
        bom = build(args.target, args.version)
    except (SbomError, OSError, KeyError, ValueError) as e:
        print(f"error: {e}", file=sys.stderr)
        return 2
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(bom, indent=2) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {args.out} with {len(bom['components'])} components")
    return 0


if __name__ == "__main__":
    sys.exit(main())
