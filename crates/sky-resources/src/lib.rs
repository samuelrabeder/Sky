//! Dynamic resource management (ADR 0020).
//!
//! * [`profile`]: the four resource profiles (Eco, Balanced, Performance,
//!   Custom) resolved against the detected hardware into concrete limits, and
//!   the per-model plan (context window, KV cache type, GPU offload) derived
//!   from those limits, with user-facing notices whenever a limit reduces
//!   what the user asked for.
//! * [`governor`]: per-category accounting through the [`ResourceReporter`]
//!   trait, idle unloading, budget enforcement and low-memory warnings. The
//!   governor decides; reporters act. Modules never unload each other.
//! * [`procmem`]: memory of Sky's own process tree (backend vs. WebView):
//!   Linux PSS, Windows private working set, macOS physical footprint.
//! * [`ollama`]: inference memory as reported by an Ollama server.
//!
//! The 150 MB idle figure is an optimisation goal for the base app, not a
//! hard limit: the governor prefers stability and functionality, and it never
//! disables a feature without telling the user.

pub mod governor;
pub mod ollama;
pub mod procmem;
pub mod profile;

pub use governor::{
    Action, Category, ComponentReport, Pressure, ResourceEvent, ResourceGovernor, ResourceReporter,
    Snapshot, SystemMemory, Usage,
};
pub use profile::{Limits, ModelPlan, Notice, Profile};
