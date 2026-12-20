# ADR 0021: Dynamic resource management

- Status: Accepted (planning milestone, chapters 14 and 17)
- Date: 2026-12-19

## Context

Idle RAM was measured at about 330 MB PSS on Linux under Xvfb with software rendering (Sky process 86 MB, WebKit web process 224 MB, network process 20 MB). The owner decided that the 150 MB figure is an optimisation goal for the base application, not a hard cap. Stability, speed and functionality come first. Sky should adapt to the hardware instead of enforcing fixed limits. Several modules will hold large amounts of memory: language and vision models, speech-to-text, text-to-speech, OCR and local embeddings.

## Decision

- One crate, `sky-resources`, owns accounting and decisions. `sky-hw` owns hardware detection and size estimates.
- Every module that holds memory implements `ResourceReporter`. It reports components by category (backend, WebView, inference, speech-to-text, text-to-speech, vision/OCR, embeddings), with RAM and VRAM, in-use state and idle time. It also unloads on request. Modules never unload each other.
- `ResourceGovernor` takes a snapshot, decides and then acts. The decision step (`evaluate`) is pure and table-tested. The rules apply in this order:
  1. Idle timeout.
  2. Maximum number of loaded models.
  3. RAM budget, then VRAM budget, least recently used first.
  4. System memory pressure.
- Before unloading, the governor re-checks whether the component is in use. Warnings are debounced per kind for 60 s unless the pressure rises.
- There are four profiles: Eco, Balanced (default), Performance and Custom. A profile resolves against the detected hardware to concrete limits: RAM and VRAM budgets, idle-unload time, maximum loaded models, context cap and split offload on or off. Custom overrides budgets and idle time in MiB and seconds.
- The model plan (`plan_model`) picks, in order:
  1. Full GPU.
  2. GPU/CPU split. Its RAM share must fit the RAM budget.
  3. CPU.
  
  At each step it shrinks the context to the budget before it gives up. Memory held by other loaded models is subtracted. Every reduction produces a user-visible notice, so nothing is degraded silently.
- What Sky enforces per request with Ollama:
  - `num_ctx` and `num_gpu` (in `options`).
  - `keep_alive` for server-side idle unload.
  - Explicit unload (`keep_alive: 0`).
  
  KV cache type and parallel slots are server-wide settings in Ollama. Sky uses them for estimates only. It may suggest a Q8 KV cache, but it never claims or changes it.
- When the OS does not report RAM, limits derive from an assumed 8 GiB and are labelled as estimates. Unknown RAM is never reported as memory pressure.
- Resource events use the `resources.*` topics of the app event bus.

## Consequences

- One place to reason about memory. New memory-holding modules must implement a reporter.
- Estimates must be labelled until they are validated on real models and hardware. The CI test model is too small to validate sizing.
- The trait is blocking. The app runs governor ticks on a blocking thread and shares the governor behind a lock.
- WebView memory is accounted for but cannot be unloaded. Reducing it is separate work (ch17), for example the DMA-BUF renderer finding from the research track.

## Verification (2026-12-19, Linux x64, Ollama 0.40.24, CPU)

- 38 unit tests in `sky-resources` and 27 in `sky-hw` pass.
- Live checks against Ollama with the CI test model `sky-ci`:
  - `num_ctx` 256 was applied (`/api/ps` `context_length` 256).
  - `keep_alive: "5s"` unloaded the model after idle.
  - `keep_alive: -1` kept it loaded.
  - `keep_alive: 0` unloaded it at once.
- `sky-bench ollama` refuses non-loopback URLs unless `--allow-remote` is passed.
- Not verified: size estimates on real models (no model download possible in this environment), GPU offload, macOS and Windows detection.
