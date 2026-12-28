# Recommendations (research track)

Status: 2026-12-22 at `9615b91`. Ratings: benefit and effort High/Medium/Low; "measured" means a number from this branch, "estimate" means not yet validated on hardware.

| # | Recommendation | Benefit | Effort | Risk | Measurable result | Evidence |
|---|---|---|---|---|---|---|
| 1 | Disable the WebKitGTK DMA-BUF renderer automatically when the session has no hardware GL; offer it as a Linux setting otherwise | High (−132 MB PSS, −123 MB USS, −50 % startup CPU under software GL) | Low | Low; never override a user-set env var | PSS ≤ 200 MB under Xvfb; real-desktop before/after | Measured, [PERFORMANCE.md](PERFORMANCE.md) §1 |
| 2 | Adopt `sky-resources` (profiles, budgets, idle unloading, warnings) and wire Ollama `num_ctx`, `num_gpu`, `keep_alive` and explicit unload through it | High (no out-of-memory, no silent spill, user-visible trade-offs) | Medium (core: settings fields, provider options, event bus) | Medium: estimates can be off; needs the live check | Profile switch changes `num_ctx`/`num_gpu` on a real server; idle model unloaded after timeout | 29 unit tests; practical run against the real app's process tree |
| 3 | Coalesce streamed deltas (16 ms) before IPC | Medium (half the IPC events at 100 tok/s, 6× fewer at 400 tok/s) | Low | Low; first token still immediate | WebView long tasks / FPS while streaming | `sky-bench stream` |
| 4 | Quantise the KV cache (q8_0) before shrinking the context on 12 GB GPUs | Medium (≈ half the cache; 14B at Q4 keeps a long context on the GPU) | Low (Ollama: flash attention + `OLLAMA_KV_CACHE_TYPE`, server-wide) | Low quality cost; server-wide setting | Max context on GPU, before/after | Estimate (`sky-hw` tests) |
| 5 | Keep the prompt prefix stable (system prompt without clock/date, tools sorted, memory after system) | Medium (KV prefix reuse locally, cache discounts on hosted APIs) | Low | None | Prompt eval time of turn N+1 | `sky-engine::cache` + tests |
| 6 | Calibrate token estimates with server-reported counts | Medium (fewer context-overflow errors) | Low | None | Estimate error per model | `sky-engine::tokens` |
| 7 | Router with hard capability/consent filters and a visible trace; no automatic cloud fallback | Medium | Medium | Low | Fixture accuracy ≥ 90 % (met on 11 prompts) | `sky-engine::routing` |
| 8 | Change-gated, settle-aware screen capture with exponential back-off | High for vision cost and latency | Low (prototype exists; 0.26 ms per 1080p frame) | Low | Frames sent per task | `sky-engine::screen` (handover to desktop automation) |
| 9 | Numbered accessibility element lists with secure-field masking as the primary screen representation | High | Medium (platform trees) | Untrusted text: names sanitised, block marked as data | Tokens per screen, task success | `sky-engine::a11y` (handover to desktop automation) |
| 10 | Energy endpointing as fallback before a neural VAD | Low–Medium | Low | False triggers in noise | False start rate on recorded audio | `sky-engine::voice` (handover to voice engine) |

## What the app uses today

| # | State |
|---|---|
| 1 | In the app. Sky picks the shared-memory path when `/dev/dri` has no render node: 455 MB to 219 MB when idle under Xvfb. A desktop with a GPU is not measured. |
| 2 | In the app, for Ollama on this computer. |
| 3 | Partly: the window merges events per frame, after they crossed the bridge. The backend still sends each one. |
| 4 | Not used. It is a setting of the Ollama server that Sky cannot change per request. |
| 5, 6, 7 | Prototypes in `sky-engine`, used only by `sky-bench`. The app estimates tokens with fixed rules, and the user picks the model. |
| 8 | Prototype only; the app does not capture the screen. |
| 9 | Element model with masked protected fields in `sky-automation`; not connected to the chat. |
| 10 | In `sky-voice`: the energy detector is the default, Silero comes with the `sherpa` feature. |

Hardware guidance for 12 GB GPUs (estimates from `sky-hw`, to be validated): dense 7–9B at Q4–Q8 fit with 16k+ context; 14B at Q4_K_M fits with ~8–12k context at f16 KV and roughly twice that with q8_0 KV; 24–32B dense at Q4 need a GPU/CPU split (Balanced/Performance) and are refused in Eco.
