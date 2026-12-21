#!/usr/bin/env python3
"""Builds a deterministic benchmark subset from the FLEURS test split (CC-BY-4.0).

Selection rule (reproducible, no randomness): sort all utterances by SHA-256 of their file
name and keep the first N. Output: <out>/<file>.wav plus <out>/manifest.json in the format
read by `sky-voice-bench` (see docs/VOICE.md).

Usage:
  build_fleurs_subset.py --lang de_de --tsv test.tsv --tar test.tar.gz --n 100 --out corpus/de
The two inputs are `data/<lang>/test.tsv` and `data/<lang>/audio/test.tar.gz` of the
`google/fleurs` dataset.
"""
import argparse
import hashlib
import json
import sys
import struct
import tarfile
from pathlib import Path


def wav_duration(data: bytes) -> float:
    """Duration of a RIFF/WAVE file (PCM or IEEE float), parsed by hand because Python's
    `wave` module rejects float32 files, which FLEURS uses."""
    if data[:4] != b"RIFF" or data[8:12] != b"WAVE":
        raise ValueError("not a WAVE file")
    pos, rate, block, size = 12, 0, 0, 0
    while pos + 8 <= len(data):
        cid, clen = data[pos : pos + 4], struct.unpack("<I", data[pos + 4 : pos + 8])[0]
        if cid == b"fmt ":
            _, ch, rate, _, block, _ = struct.unpack("<HHIIHH", data[pos + 8 : pos + 24])
        elif cid == b"data":
            size = min(clen, len(data) - pos - 8)
            break
        pos += 8 + clen + (clen & 1)
    if not rate or not block:
        raise ValueError("missing fmt chunk")
    return size / block / rate


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--lang", required=True, help="FLEURS language id, e.g. de_de or en_us")
    ap.add_argument("--tsv", required=True)
    ap.add_argument("--tar", required=True)
    ap.add_argument("--n", type=int, default=100)
    ap.add_argument("--out", required=True)
    a = ap.parse_args()

    rows = {}
    with open(a.tsv, encoding="utf-8") as f:
        for line in f:
            p = line.rstrip("\n").split("\t")
            if len(p) < 4:
                continue
            rows[p[1]] = p[2]  # file name -> raw (cased, punctuated) transcription
    chosen = sorted(rows, key=lambda n: hashlib.sha256(n.encode()).hexdigest())[: a.n]
    wanted = set(chosen)

    out = Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    found = {}
    with tarfile.open(a.tar, "r:gz") as t:
        for m in t:
            name = Path(m.name).name
            if name in wanted and m.isfile():
                data = t.extractfile(m).read()
                (out / name).write_bytes(data)
                found[name] = data
                if len(found) == len(wanted):
                    break
    missing = wanted - set(found)
    if missing:
        print(f"missing {len(missing)} files in archive", file=sys.stderr)
        return 1

    items = []
    lang = a.lang.split("_")[0]
    for name in chosen:
        dur = wav_duration(found[name])
        items.append(
            {
                "file": name,
                "language": lang,
                "reference": rows[name],
                "sha256": hashlib.sha256(found[name]).hexdigest(),
                "duration_s": round(dur, 3),
            }
        )
    manifest = {
        "name": f"fleurs-{a.lang}-test-first{a.n}-by-sha256",
        "source": "google/fleurs test split, CC-BY-4.0",
        "items": items,
    }
    (out / "manifest.json").write_text(json.dumps(manifest, ensure_ascii=False, indent=1), encoding="utf-8")
    total = sum(i["duration_s"] for i in items)
    print(f"{len(items)} utterances, {total/60:.1f} min -> {out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
