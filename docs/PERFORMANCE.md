# Performance

Sky should feel instant and stay out of the way. This document sets the targets and the method. Every number below is a target. Where a value has been measured, the environment is stated; measurements under Xvfb (software rendering, no GPU) are indicative only.

## Targets

| Metric | Target | Measured |
|---|---|---|
| Cold start (launch to usable window) | < 3 s | Not yet measured |
| Compact window open (hotkey to visible, focused) | < 200 ms | Not yet measured |
| Idle CPU (window hidden, nothing running) | < 1 % | 0 % over 20 s (Linux x64, Xvfb, release build, window visible and idle) |
| Idle RAM (Sky process, window hidden) | < 150 MB | Linux x64 without a GPU, Xvfb, window visible: 219 MB PSS, 117 MB private, two WebViews (chat and Dot). Before 2026-12-22: 455 MB. No figure from a machine with a GPU yet. Target not met |
| UI frame rate while streaming | 60 FPS | Not yet measured |
| Cancel latency (Stop pressed to output stopped) | < 250 ms | ~70 ms from simulated click to server-side disconnect (one sample, mock NDJSON server, Xvfb) |

"Idle RAM" counts the Sky process and its WebView processes together. Local model processes are **not** part of Sky's budget (see below).

## Measuring local model processes separately

Ollama or any embedded inference engine can use many gigabytes of RAM or VRAM and substantial CPU while generating. That cost depends on the model, not on Sky. Report it separately:

- Sky process tree: Sky binary plus WebView helper processes.
- Model server: the Ollama process (and its runner child processes).
- GPU memory: reported by the vendor tool, attributed to the model server.

Model load time and first-token latency are properties of the model and hardware. Record them with the model name, size, quantisation and hardware so they are comparable.

## Planned benchmark method

Each measurement is recorded with: Sky commit, OS and version, CPU, RAM, GPU, display setup, WebView version, build profile (release), and the date. Run each measurement at least five times and report the median and the worst case. Do not measure debug builds for the targets above.

| Metric | Method |
|---|---|
| Cold start | Release build; start the process with the OS file cache warm and cold; time from process start to the first rendered frame of the chat UI (a startup timestamp logged by the app compared with the process start time) |
| Window open | Hotkey press to the WebView reporting visible and focused; timestamp at the shortcut handler and at window focus in the frontend |
| Idle CPU | Sky hidden for 10 minutes after a chat; sample CPU time of the process tree over at least 5 minutes with the platform's process tools |
| Idle RAM | Resident set (private working set on Windows) of the process tree after the same idle period; also after a long conversation |
| Frame rate | Browser performance tooling in the WebView during a long streamed reply; look at dropped frames and long tasks |
| Cancel latency | Time from the Stop click (or tray "Stop all generation") to the last delta shown, against a slow mock stream so the result does not depend on a model |
| Streaming throughput | Tokens per second reported by the provider, shown next to the model and hardware; not a Sky metric |

A stand-in provider (a mock that emits tokens at a fixed rate) is used wherever the measurement should not depend on a real model. Automated latency checks in CI are a goal for later chapters (voice, screen, agent).

## V6 latency (V6-9)

Time to first text is measured with `sky-bench latency` (cold start after an explicit unload, then warm runs; median, p95 and errors per model). Scenario definitions, method and raw data are in [benchmarks/v6/RESULTS.md](benchmarks/v6/RESULTS.md). So far only the 528 KB test model has been measured (warm median 4 ms, cold 264 ms; Linux x64 container without GPU). It shows pipeline overhead, not real model speed. Launch to visible Dot (V6-3, Xvfb, release build, 12 runs): cold 3974 ms, warm median 229 ms, p95 242 ms; the window is detected as mapped, not as painted. First sound and confirmed click become measurable once TTS and V6-7 exist.

## Frontend build output (chapter 07 part 2, release build)

| Asset | Size |
|---|---|
| Main JS | 551.61 kB (gzip 164.61 kB) |
| Lazy chunk, rehype-katex | 266.25 kB |
| Lazy chunk, rehype-highlight | 163.20 kB |
| CSS | 70.25 kB |
| Fonts | 20 woff2 files; no woff/ttf |

Before the fixes the main JS was 975 kB and 59 font files were emitted. KaTeX and the highlighter load on first use. Runtime memory was not re-measured.

## Known risks (hypotheses, not measurements)

- The message list re-renders the whole transcript for each streamed token and scrolls on every update; long conversations may drop frames.
- Status and model list are fetched every time the window gains focus.
- Linux WebKitGTK, Windows WebView2 and macOS WKWebView differ in memory use.

These will be checked when chapter 17 starts, and fixed only if measurements justify it.
