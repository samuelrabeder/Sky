# Performance research

Status: research track, 2026-12-19. All numbers below were measured in this environment unless marked otherwise. Environment: Linux x86_64 container, 4 logical cores (Intel Xeon @ 2.30 GHz, AVX2/AVX-512), 15.7 GiB RAM, **no GPU**, Xvfb display (software OpenGL through Mesa llvmpipe), WebKitGTK 4.1 (2.50.x, Ubuntu 24.04 package), release build of `sky-desktop` from the chapter 07 part 1 branch (`38d5e25`) built with `tauri build --no-bundle`. Results on a real desktop with a GPU will differ; see "Validity".

The general performance targets and method live in [../PERFORMANCE.md](../PERFORMANCE.md). This file covers the idle-memory investigation, the benchmark harness and the findings that feed chapter 17.

## 1. Idle memory: where the ~330 MB go

Measured on Linux with `sky-bench launch` (process tree PSS/USS from `/proc/<pid>/smaps_rollup`), 20–25 s after start, window visible, no conversation, median of 1 s samples.

| Configuration | Total PSS | `sky-desktop` | WebKit web process | WebKit network process | Total USS | Startup CPU |
|---|---|---|---|---|---|---|
| Default | **322 MB** (3 runs: 321.5–324.6) | 87 MB | 214 MB | 20.5 MB | 242 MB | 0.78 s |
| `WEBKIT_DISABLE_DMABUF_RENDERER=1` | **190 MB** (3 runs: 189.9–193.6) | 69 MB | 100 MB | 20.5 MB | 119 MB | 0.39 s |
| `WEBKIT_DISABLE_COMPOSITING_MODE=1` | 205 MB (2 runs) | 84 MB | 100 MB | 20.5 MB | – | – |
| Both variables | 190 MB (1 run) | 69 MB | 100 MB | 20.5 MB | – | – |
| `JSC_useJIT=false` | 310 MB (1 run) | 86 MB | 204 MB | 20.2 MB | – | – |

The default value reproduces the ~330 MB from chapter 04. Time to a visible window was 145–230 ms in every configuration (xdotool polling, ±20 ms), so none of the variants slows startup.

Rendering check: screenshots of the welcome screen in the default and the `WEBKIT_DISABLE_DMABUF_RENDERER=1` configuration are visually identical (ImageMagick counts 7,561 differing pixels out of 1,024,000, all on anti-aliased text edges).

### Attribution (largest mappings by PSS, default configuration)

| Process | Mapping | PSS |
|---|---|---|
| web process | anonymous memory | 58 MB → 14 MB without DMA-BUF renderer |
| web process | `libwebkit2gtk-4.1` code/data | 33–38 MB |
| web process | `libLLVM.so.20` (Mesa llvmpipe JIT) | 29 MB → 19 MB |
| web process | `libjavascriptcoregtk-4.1` | 10–16 MB |
| `sky-desktop` | `libLLVM.so.20` | 19–21 MB |
| `sky-desktop` | heap | 18 MB → 4.6 MB without DMA-BUF renderer |
| `sky-desktop` | `libwebkit2gtk-4.1` | 12–13 MB |
| `sky-desktop` | own binary | 6–7 MB |

Conclusions:

1. **About 130 MB of the 322 MB are the hardware-accelerated rendering path running on a software rasteriser.** The DMA-BUF renderer allocates GPU-style buffers in both the UI process and the web process; under Xvfb these are ordinary memory, and Mesa's llvmpipe loads LLVM (~38 MB PSS across both processes) to compile shaders on the CPU.
2. **Most of the rest is shared library code** (WebKit, JavaScriptCore, GTK, LLVM). It is file-backed, shared with any other WebKitGTK application, and reclaimable by the kernel. Sky's private memory (USS) with the DMA-BUF renderer off is 119 MB.
3. The JavaScript bundle (507 KB minified JS + 39 KB CSS) is small; disabling the JIT saves ~10 MB and is not worth the slower UI.
4. Idle CPU after startup was 0 % in every run.

### Validity

- On a real desktop the accelerated path uses the GPU driver: buffers live in video memory or driver-managed memory, and LLVM is only loaded by drivers that use it (llvmpipe, radeonsi). The 130 MB saving is therefore an **upper bound** that must be re-measured on real hardware before any default changes.
- The DMA-BUF renderer is also the source of known blank-window and flicker problems with some NVIDIA drivers on Linux, which is why many WebKitGTK applications already offer a switch for it. Turning it off loses GPU compositing (smoother animations, video).
- Windows (WebView2) and macOS (WKWebView) have different process models; nothing here transfers. `sky-bench launch` only works on Linux today.

### Recommendation

| Option | Benefit | Effort | Risk | Measurable result |
|---|---|---|---|---|
| Set `WEBKIT_DISABLE_DMABUF_RENDERER=1` before GTK initialises **when the session has no hardware GL** (llvmpipe/softpipe, Xvfb, VMs, remote desktops) | −132 MB PSS, −123 MB USS, −50 % startup CPU in those environments | Small (detect `GL_RENDERER`/`LIBGL_ALWAYS_SOFTWARE`/`XDG_SESSION_TYPE` before `tauri::Builder`) | Low; must not override a value the user already set | PSS ≤ 200 MB under Xvfb |
| Offer it as a setting ("Reduce memory use: software rendering") on Linux | Same saving on real desktops at the cost of GPU compositing | Small (setting read before window creation, restart required) | Low | PSS on a real GPU desktop, before/after |
| Redefine the idle target per platform as **USS** (private) plus PSS, measured on real desktops | Targets that measure Sky rather than shared libraries | Docs only | None | Target table in `docs/PERFORMANCE.md` |
| Lazy-load settings and model manager code | A few MB of JS heap | Medium | Low | Web process PSS after idle |

The 150 MB target is reachable on Linux only with the DMA-BUF renderer off; with it on, the WebKit baseline alone exceeds it in this environment. This needs the real-desktop measurement (chapter 17) before deciding.

### Update 2026-12-22: Dot window and the renderer switch

The Dot (V6-3) is a second WebView. Idle memory in this environment rose from 322 MB to 455 MB PSS since the first measurement, mostly because of that second web process. Sky now turns the DMA-BUF renderer off by itself when the machine has no GPU render node (`/dev/dri/renderD*`). Machines with a GPU keep WebKitGTK's default, and a value the user sets always wins. Code: `apps/desktop/src-tauri/src/rendering.rs`.

| Release build, one run at a time | Total PSS | Total USS | CPU in 24 s after start |
|---|---|---|---|
| Before (c1e1182), 2 runs | 455–456 MB | 326–327 MB | 4.6–4.8 s |
| After, 2 runs | 219 MB | 117 MB | 0.6–0.7 s |
| After, renderer forced on with `WEBKIT_DISABLE_DMABUF_RENDERER=0`, 1 run | 455 MB | not evaluated | 5.1 s |

The last row shows that the switch alone explains the difference. The Dot and the welcome screen look the same in both modes (screenshots of the same build compared; only faint differences on text edges).

**15-minute idle soak (c1e1182, renderer on):** after a 60 s warm-up, memory stayed between 452 and 457 MB, trend -0.5 MB per hour, 5.9 s of CPU in total. No sign of a leak at idle. Raw data: [idle-memory-xvfb.json](../benchmarks/v6/idle-memory-xvfb.json).

**Chat soak (9031d01, renderer off):** one app process, 374 scripted messages in 16 minutes against the test model, a new chat after every 10. Raw data: [chat-soak-xvfb.json](../benchmarks/v6/chat-soak-xvfb.json).

| | Total PSS |
|---|---|
| Before the first message | 228 MB |
| Round 1, after 1 minute | 262 MB |
| Round 1, end (187 messages) | 281 MB, 274 MB shortly after |
| Round 2, after 2 minutes | 282 MB |
| Round 2, end (374 messages) | 288 MB |

Growth slows from about 18 MB over the last seven minutes of round 1 to about 6 MB over the last six minutes of round 2. Most of it is in the chat WebView. This does not look like a leak per message, but 16 minutes cannot rule out a slow one. Replies were only 16 tokens long; long replies, images and hours of use are not covered.

Not verified: a real desktop without a GPU, virtual machines with a paravirtual GPU (they may have a render node, then nothing changes), and streaming smoothness with the renderer off.

## 2. Benchmark harness: `sky-bench`

`crates/sky-bench` is a standalone binary. It never starts automatically and needs no network except the loopback mock and, for `ollama`, the local Ollama server.

| Command | Measures | Platforms |
|---|---|---|
| `hw` | Hardware profile; with `--params/--quant/--ctx` the memory estimate, fit, decode speed bound and largest GPU context of a model | Linux full; macOS/Windows partial (untested) |
| `engine` | Median/p95/max of the engine's hot functions | All |
| `stream` | Sky's own streaming overhead against a loopback mock: time-to-first-token overhead, UI events with and without coalescing, client CPU, cancel latency | All (CPU figure on Windows and macOS: CI only) |
| `launch -- <cmd>` | Time to visible window (X11 via `xdotool`; Windows via window titles; not on macOS), process-tree memory over time (Linux PSS, Windows private working set, macOS physical footprint; `metric` in the JSON says which), CPU time, trend after warm-up (leak check) | Linux/X11; Windows and macOS: CI only (2026-12-21) |
| `mem --pid` | Same for a running process (long soaks) | Linux; Windows and macOS: CI only |
| `power` | CPU package power (RAPL), NVIDIA power (`nvidia-smi`), AMD power (`hwmon`) | Linux; Apple needs `powermetrics` (root), not implemented |
| `ollama --model` | Live: time to first token (cold and warm), decode tokens/s from server timings, memory Ollama reports (`/api/ps`) vs. the estimate | Any with Ollama |

Every command takes `--json` and prints one JSON object on the last line, so CI or a script can collect results.

Reproduce the idle-memory table:

```sh
cd apps/desktop && npx tauri build --no-bundle && cd ../..   # a plain `cargo build` embeds the dev URL, not the UI
cargo build --release -p sky-bench
xvfb-run -a dbus-run-session -- target/release/sky-bench launch --duration 25 --window Sky -- target/release/sky-desktop
WEBKIT_DISABLE_DMABUF_RENDERER=1 xvfb-run -a dbus-run-session -- target/release/sky-bench launch --duration 25 --window Sky -- target/release/sky-desktop
```

Pitfall found on the way: `cargo build --release -p sky-desktop` produces a binary that loads `http://localhost:1420` and shows "Could not connect"; its memory (269 MB) is not Sky's. Always measure a `tauri build` binary.

## 3. Results of the other benchmarks

### Engine functions (`sky-bench engine`, release, 200 repetitions)

| Operation | Median | p95 |
|---|---|---|
| Token estimate, 100 KB text | 184 µs | 247 µs |
| Context plan, 200 messages → 4k budget | 517 µs | 621 µs |
| Route among 50 candidates | 10 µs | 11 µs |
| Screen signature, 1920×1080 frame | 260 µs | 335 µs |
| Screen signature, 3840×2160 frame | 276 µs | 370 µs |
| Accessibility list from 5,000 nodes | 1.34 ms | 1.46 ms |
| End-of-utterance detector, 20 ms frame | 0.25 µs | 0.29 µs |
| Delta coalescer push | 0.06 µs | 0.07 µs |

All are far below their per-event budgets (a screen frame every 250 ms, an audio frame every 20 ms, a token every 7–30 ms).

### Streaming overhead (`sky-bench stream`, 500 tokens at a 10 ms interval, 5 runs, median)

| Mode | Extra time to first token | UI events | Client CPU |
|---|---|---|---|
| One event per token | 2.1 ms | 500 | 130 ms |
| Coalesced, 16 ms | 1.8 ms | 251 | 130 ms |

Cancel (drop the stream) → mock server sees the closed connection: median 21.7 ms, max 23.8 ms; bounded by two token intervals because a peer only notices a closed socket on its next write.

Notes: the CPU figure has 10 ms resolution and includes the mock server in the same process, so it cannot show the coalescer's saving on the Rust side; the saving that matters is on the WebView side (half the IPC messages and React renders at 100 tokens/s, 6× fewer at 400 tokens/s), which this harness does not measure. The end-to-end time includes the mock's timer granularity (~1.2 ms per token) and is not reported as Sky overhead.

## 4. Long-term stability

The 15-minute idle soak is recorded in section 1 (update 2026-12-22). A soak with real conversations needs a model server; it is part of the live checklist below.

## 5. Not measured here (needs hardware)

| Metric | Why not | How |
|---|---|---|
| VRAM, GPU utilisation, GPU power | No GPU in the container | `sky-bench power` and `nvidia-smi` while `sky-bench ollama` runs |
| Model load time, TTFT, tokens/s of real models | No Ollama binary/registry access in the container | `sky-bench ollama --model <m> --runs 5` |
| Energy per answer | RAPL not exposed in the container | `sky-bench power --duration 60` during a scripted chat |
| Memory on Windows/macOS | Different WebView; `launch` is Linux-only | Task Manager private working set / `footprint` on macOS; port `procfs` later |
| Frame rate while streaming | No GPU and no WebView profiler in CI | WebKit Web Inspector timeline in a debug build |
