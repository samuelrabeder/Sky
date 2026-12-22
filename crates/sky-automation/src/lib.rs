//! Sky's computer-use engine.
//!
//! - [`action`]: the validated action vocabulary a plan is made of.
//! - [`engine`]: runs plans with dry run, previews, permission checks, focus
//!   guards, step and time limits, the emergency stop, verification and undo.
//! - [`backend`]: traits each platform implements; calling them requires a
//!   grant that only the engine can create.
//! - [`platform`]: native backends. Implemented: Linux (X11 and AT-SPI).
//!   Windows and macOS are not implemented yet.
//! - [`policy`]: the permission interface, implemented in the app over the
//!   `sky-permissions` broker.
//!
//! The crate has no UI or Tauri dependency.

pub mod action;
pub mod backend;
pub mod cancel;
pub mod engine;
mod error;
pub mod geometry;
pub mod image;
pub mod key;
#[cfg(feature = "mock")]
pub mod mock;
pub mod model;
pub mod ocr;
pub mod platform;
pub mod policy;
pub mod preview;

pub use action::{Action, Capability, Expectation, FocusGuard, Mode, RegionSpec, Step, Target};
pub use backend::Backend;
pub use cancel::{Cancellation, KillSwitch, StopAction};
pub use engine::{
    Engine, EngineConfig, Journal, Limits, Outcome, RunEvent, RunObserver, RunOptions, RunReport,
    RunStatus, StepReport, StepStatus, WindowFilter,
};
pub use error::{AutomationError, LimitKind, Result};
pub use policy::{Authorization, Denial, GateRequest, PermissionGate};
