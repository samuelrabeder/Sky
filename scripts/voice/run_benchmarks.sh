#!/usr/bin/env bash
# Reproduces the voice benchmarks. See docs/VOICE.md ("Reproducing the benchmarks").
# Required: MODELS (extracted sherpa-onnx model folders + silero_vad.onnx), CORPUS (parent of de/ and en/,
# built with build_fleurs_subset.py), OUT (result directory). Optional: LIMIT (default 30), THREADS (default 4).
set -euo pipefail
: "${MODELS:?}" "${CORPUS:?}" "${OUT:?}"
LIMIT="${LIMIT:-30}"; THREADS="${THREADS:-4}"
cd "$(dirname "$0")/../.."
export SHERPA_ONNX_ARCHIVE_DIR="${SHERPA_ONNX_ARCHIVE_DIR:-}"
cargo build --release -p sky-voice --features sherpa,bench
B=target/release/sky-voice-bench
mkdir -p "$OUT"
for e in sherpa-whisper:tiny sherpa-whisper:base sherpa-whisper:small sherpa-parakeet; do
  n="${e//[:]/-}"
  $B stt --engine "$e" --models "$MODELS" --corpus "$CORPUS/de,$CORPUS/en" --limit "$LIMIT" --threads "$THREADS" --out "$OUT/stt-$n.json" 2>/dev/null
done
$B vad --models "$MODELS" --corpus "$CORPUS/de" --limit 10 --out "$OUT/vad.json" 2>/dev/null
$B tts --models "$MODELS" --threads "$THREADS" --out "$OUT/tts.json" 2>/dev/null
$B e2e --models "$MODELS" --corpus "$CORPUS/de" --stt sherpa-parakeet --tts piper-de --runs 5 --clips 3 \
  --llm-first-token-ms 0 --llm-tps 30 --threads "$THREADS" --out "$OUT/e2e-parakeet-piper.json" 2>/dev/null
