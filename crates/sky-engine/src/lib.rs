//! Pure, dependency-light building blocks for Sky's AI engine.
//!
//! Everything in this crate is deterministic and free of network and UI
//! code, so it can be unit-tested and benchmarked without a model server.
//! The modules are prototypes from the research track: none of them is wired
//! into the desktop app yet. Hardware detection and model sizing live in
//! `sky-hw`, resource budgets in `sky-resources`. See `docs/research/` for the measurements and
//! the integration plan.
//!
//! | Module | Purpose |
//! |---|---|
//! | [`tokens`] | Token estimation per script and calibration from real usage |
//! | [`context`] | Fitting a conversation into a token budget (truncate, drop, summarise plan) |
//! | [`cache`] | Prompt prefix stability and cache breakpoint planning |
//! | [`coalesce`] | Batching streamed text deltas before they cross the IPC boundary |
//! | [`routing`] | Capability- and locality-aware model selection with a trace |
//! | [`screen`] | Change gating and adaptive capture interval for screen frames |
//! | [`a11y`] | Compact, numbered element lists from accessibility trees |
//! | [`voice`] | Energy-based end-of-utterance detection |

pub mod a11y;
pub mod cache;
pub mod coalesce;
pub mod context;
pub mod routing;
pub mod screen;
pub mod tokens;
pub mod voice;
