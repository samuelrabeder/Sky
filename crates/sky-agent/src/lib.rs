//! Agent building blocks for Sky.
//!
//! - [`tool`]: tool specs, the registry, and the validation that turns a
//!   model's tool call into an [`Action`]. Nothing there executes anything.
//! - [`exec`]: the [`Tool`] trait an executable tool implements and the
//!   [`ToolSet`] that holds the tools a chat may offer.
//! - [`run`]: the loop between model and tools. Every call is validated, put
//!   to the permission broker, checked again right before it runs, and its
//!   result goes back to the model as untrusted content (ADR 0014).
//! - [`relax`]: fits the argument schemas of external servers to the subset
//!   [`schema`] can check.
//! - [`builtin`]: the tools Sky ships with.
//! - [`workspace`]: the folder of a task, and taking changes back (ADR 0023).

pub mod builtin;
pub mod exec;
pub mod relax;
pub mod run;
pub mod schema;
pub mod tool;
pub mod workspace;

pub use exec::{FailureKind, Need, Plan, Tool, ToolFailure, ToolOutput, ToolSet};
pub use relax::relax;
pub use run::{
    run, Host, Limits, RunEvent, RunOutcome, Session, Steer, StepReason, StepStatus, ToolStep,
};
pub use schema::{Violation, MAX_PATH_CHARS, MAX_REPORTED_ERRORS};
pub use tool::{
    Action, Effect, PermissionHint, ToolError, ToolRegistry, ToolSpec, MAX_CAPABILITY_NAME_LEN,
    MAX_HINT_CAPABILITIES,
};
