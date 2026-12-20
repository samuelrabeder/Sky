//! Hardware detection and local model sizing.
//!
//! * [`detect`]: CPU, RAM and GPU profile of the machine (vendor tools and
//!   `/proc`/sysfs), with pure parsers for each source.
//! * [`recommend`]: memory estimates (weights, KV cache, overhead), where a
//!   model fits (GPU, split, CPU), decode speed bounds and the largest context
//!   or number of parallel sequences that fit a budget.
//!
//! Every number from [`recommend`] is an estimate until it is compared with a
//! measurement (`sky-bench ollama`); the UI must label it as such.

pub mod detect;
pub mod recommend;

pub use detect::{detect, CpuInfo, GpuInfo, GpuVendor, HardwareProfile};
pub use recommend::{Fit, KvType, MemoryEstimate, ModelArch, ModelSpec};
