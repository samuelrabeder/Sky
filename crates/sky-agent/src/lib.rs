//! Agent building blocks for Sky.
//!
//! Today this crate holds the tool interface ([`tool`]): tool specs, the
//! registry, and the validation that turns a model's tool call into an
//! [`Action`]. It never executes a tool; execution and permission decisions
//! belong to executors and the permission broker.

pub mod schema;
pub mod tool;

pub use schema::{Violation, MAX_PATH_CHARS, MAX_REPORTED_ERRORS};
pub use tool::{
    Action, Effect, PermissionHint, ToolError, ToolRegistry, ToolSpec, MAX_CAPABILITY_NAME_LEN,
    MAX_HINT_CAPABILITIES,
};
