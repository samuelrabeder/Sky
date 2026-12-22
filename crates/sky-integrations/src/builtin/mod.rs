//! Built-in reference integrations.
//!
//! - [`filesystem`]: local files inside folders the user shared.
//! - [`github`]: read-only access to the GitHub REST API.
//! - [`mcp`]: a local Model Context Protocol server over stdio; also the
//!   runtime for user-installed extensions.

pub mod filesystem;
pub mod github;
pub mod mcp;

use serde::de::DeserializeOwned;
use serde_json::Value;
use sky_integration_sdk::IntegrationError;

/// Deserializes tool arguments into a typed struct, rejecting unknown keys
/// when the struct says so.
pub(crate) fn parse_args<T: DeserializeOwned>(args: Value) -> Result<T, IntegrationError> {
    serde_json::from_value(args)
        .map_err(|e| IntegrationError::invalid_input(format!("invalid arguments: {e}")))
}
