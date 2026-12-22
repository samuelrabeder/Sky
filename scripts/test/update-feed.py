#!/usr/bin/env python3
"""A local HTTPS update feed for testing the in-app updater end to end.

    update-feed.py prepare --base-url https://localhost:8443/o/r/releases --out FEED \
                           --release DIR_N --release DIR_N1 [--stable VERSION]
    update-feed.py serve --root FEED --cert server.pem --key server.key [--port 8443] [--log requests.log]

``prepare`` lays the signed AppImages (``Sky-<v>-linux-x64.AppImage`` and its
``.sig``) out the way the real releases page serves them:

    <path>/download/v<version>/Sky-<version>-linux-x64.AppImage(.sig)
    <path>/download/v<version>/latest.json        (rollback to that version)
    <path>/latest/download/latest.json           (stable channel)

Each ``latest.json`` is written by ``scripts/release/updater-manifest.py``, so
the test also covers that script with real signatures. ``--stable`` picks the
version the stable feed offers (default: the highest).

``serve`` serves that tree over HTTPS only and logs every request, so a test
can show which files the app fetched. Test use only: the certificate must
come from a throw-away CA that only the test process trusts (``SSL_CERT_FILE``).
"""

from __future__ import annotations

import argparse
import http.server
import shutil
import ssl
import subprocess
import sys
from functools import partial
from pathlib import Path
from urllib.parse import urlparse

ROOT = Path(__file__).resolve().parents[2]
MANIFEST = ROOT / "scripts" / "release" / "updater-manifest.py"


def version_key(version: str) -> tuple:
    core = version.split("-", 1)[0].split("+", 1)[0]
    return tuple(int(p) for p in core.split("."))


def prepare(args: argparse.Namespace) -> int:
    url = urlparse(args.base_url)
    if url.scheme != "https" or not url.hostname:
        print("error: --base-url must be an https URL", file=sys.stderr)
        return 2
    site = args.out / url.path.strip("/")
    versions: list[str] = []
    for release in args.release:
        images = sorted(release.glob("Sky-*-linux-x64.AppImage"))
        if len(images) != 1:
            print(f"error: {release} must hold exactly one Sky-<version>-linux-x64.AppImage", file=sys.stderr)
            return 2
        image = images[0]
        version = image.name[len("Sky-"):-len("-linux-x64.AppImage")]
        sig = image.with_name(image.name + ".sig")
        if not sig.is_file():
            print(f"error: {sig.name} is missing; build with createUpdaterArtifacts and a signing key", file=sys.stderr)
            return 2
        target = site / "download" / f"v{version}"
        target.mkdir(parents=True, exist_ok=True)
        shutil.copy2(image, target / image.name)
        shutil.copy2(sig, target / sig.name)
        result = subprocess.run(
            [sys.executable, str(MANIFEST), "--dir", str(target), "--version", version, "--tag", f"v{version}",
             "--base-url", args.base_url, "--out", str(target / "latest.json")],
            capture_output=True, text=True, check=False,
        )
        if result.returncode != 0:
            print(f"error: updater-manifest.py failed for {version}:\n{result.stderr}", file=sys.stderr)
            return 1
        versions.append(version)
    stable = args.stable or max(versions, key=version_key)
    if stable not in versions:
        print(f"error: --stable {stable} is not one of {versions}", file=sys.stderr)
        return 2
    latest = site / "latest" / "download"
    latest.mkdir(parents=True, exist_ok=True)
    shutil.copy2(site / "download" / f"v{stable}" / "latest.json", latest / "latest.json")
    print(f"feed in {args.out}: versions {', '.join(versions)}; stable offers {stable}")
    return 0


class Handler(http.server.SimpleHTTPRequestHandler):
    log_path: Path | None = None

    def log_message(self, format: str, *args) -> None:  # noqa: A002 - signature from the base class
        line = f"{self.log_date_time_string()} {format % args}\n"
        sys.stderr.write(line)
        if self.log_path:
            with self.log_path.open("a", encoding="utf-8") as log:
                log.write(line)


def serve(args: argparse.Namespace) -> int:
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.minimum_version = ssl.TLSVersion.TLSv1_2
    context.load_cert_chain(args.cert, args.key)
    Handler.log_path = args.log
    handler = partial(Handler, directory=str(args.root))
    with http.server.ThreadingHTTPServer(("127.0.0.1", args.port), handler) as server:
        server.socket = context.wrap_socket(server.socket, server_side=True)
        print(f"serving {args.root} on https://localhost:{args.port}/", flush=True)
        try:
            server.serve_forever()
        except KeyboardInterrupt:
            pass
    return 0


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="command", required=True)
    p = sub.add_parser("prepare")
    p.add_argument("--base-url", required=True)
    p.add_argument("--out", required=True, type=Path)
    p.add_argument("--release", required=True, type=Path, action="append")
    p.add_argument("--stable")
    s = sub.add_parser("serve")
    s.add_argument("--root", required=True, type=Path)
    s.add_argument("--cert", required=True, type=Path)
    s.add_argument("--key", required=True, type=Path)
    s.add_argument("--port", type=int, default=8443)
    s.add_argument("--log", type=Path)
    args = ap.parse_args()
    return prepare(args) if args.command == "prepare" else serve(args)


if __name__ == "__main__":
    sys.exit(main())
