# V6-9 latency measurements

Scenario definitions (MASTER_PLAN §0, V6-9). Only real runs are recorded here, and every row names the model and the hardware.

| Scenario | Measured from → to | Tool | State |
|---|---|---|---|
| First text | request sent → first non-empty answer chunk, at the provider layer (excludes WebView rendering) | `sky-bench latency` | Available |
| Visible Dot | app launch → Dot window mapped (the Dot is created at start, V6-3) | `sky-bench launch --window "Sky Dot"` | Available (X11) |
| First sound | end of request → first audio frame played | needs TTS | Not measurable yet |
| Confirmed click | user confirmation → click delivered and verified | needs V6-7 | Not measurable yet |

Run: `sky-bench latency --models a,b --runs 20 --out report.json`. Each model is unloaded first (`keep_alive: 0`), so run 0 is a cold start including the model load. Runs 1..N are warm. Errors and replies without text are counted and never dropped.

## 2026-12-20, Linux x64 container (no GPU), Ollama 0.40.24, commit ed18211+latency

Hardware: Intel Xeon @ 2.30 GHz, 4 logical cores, 15.7 GiB RAM, no GPU. Raw data: [first-text-sky-ci.json](first-text-sky-ci.json).

| Model | Size | Cold first text | Warm median | Warm p95 | n warm | Errors |
|---|---|---|---|---|---|---|
| `sky-ci` (test model built by `scripts/ci/make_test_model.py`) | 528 KB | 264 ms | 4 ms | 6 ms | 20 | 0 |

Interpretation: `sky-ci` is a tiny synthetic model, so these numbers show the overhead of the Sky provider path and the Ollama server, not the speed of a usable model. Numbers for real models (for example a 3–8 B model at Q4) are still open and need a machine with a GPU.

## 2026-12-21, visible Dot, Linux x64 container under Xvfb, commit 6f9fcdc

Release build (`tauri build --no-bundle`), fresh `HOME` per run, `dbus-run-session`, Xvfb 1920×1080 with software rendering, no GPU. The time is from process start until `xdotool search --onlyvisible --name "Sky Dot"` finds the window, which means the X11 window is mapped. Painting of the WebView content is not detected; polling adds up to 20 ms. Raw data: [launch-to-dot-xvfb.json](launch-to-dot-xvfb.json).

| Runs | Cold (run 1, empty file cache) | Warm median | Warm p95 | Errors |
|---|---|---|---|---|
| 12 | 3974 ms | 229 ms | 242 ms | 0 |

Open: the same measurement on a real X11 desktop with a GPU, on Wayland, Windows and macOS (no devices here), and a pixel check for "painted" instead of "mapped".

## 2026-12-27, first text with real models, Linux x64 container (no GPU), Ollama 0.40.24

Hardware: Intel Xeon @ 2.30 GHz, 4 logical cores, 15.7 GiB RAM, no GPU. Temperature 0, one short English prompt, one request at a time. Raw data: [without thinking](first-text-qwen-no-thinking.json) (24 tokens per reply), [with thinking](first-text-qwen3-thinking.json) (400 tokens per reply).

| Model (Q4_K_M) | Thinking | Cold first text | Warm median | Warm p95 | n warm | Errors |
|---|---|---|---|---|---|---|
| Qwen2.5 0.5B | not supported | 915 ms | 22 ms | 29 ms | 10 | 0 |
| Qwen3 1.7B | off | 1736 ms | 54 ms | 72 ms | 10 | 0 |
| Qwen3 1.7B | on | 7494 ms | 6131 ms | 6453 ms | 5 | 0 |

- With thinking on, the first reasoning text came after 143 to 239 ms when warm; the answer itself after about 6 s.
- The warm runs repeat the same prompt, so the server can reuse most of it. A new or long prompt takes longer; that is not measured here.
- These are small models. Larger ones and a GPU are still not measured.
