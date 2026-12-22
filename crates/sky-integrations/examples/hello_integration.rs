//! A complete in-process integration written against the SDK, registered
//! with a host and called. This is the example from
//! `docs/integrations/DEVELOPING.md`.
//!
//! ```sh
//! cargo run -p sky-integrations --example hello_integration
//! ```

use std::sync::Arc;

use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{json, Value};
use sky_integration_sdk::{
    ConnectionReport, ConnectionStatus, Entry, Integration, IntegrationContext, IntegrationError,
    Manifest, PermissionKind, PermissionRequest, Risk, ToolOutput, ToolSpec,
    MANIFEST_SCHEMA_VERSION,
};
use sky_integrations::{
    AuditQuery, CallOptions, HostConfig, IntegrationHost, IntegrationStore, LowRiskOnly,
    MemoryCredentialStore,
};

/// Counts words in text. Needs no permission besides being enabled, so it
/// declares a single optional request to show the format.
struct WordCount {
    manifest: Manifest,
}

impl WordCount {
    fn new() -> Self {
        Self {
            manifest: Manifest {
                schema_version: MANIFEST_SCHEMA_VERSION,
                id: "org.example.wordcount".into(),
                name: "Word count".into(),
                version: "1.0.0".into(),
                description: "Counts words and lines in text.".into(),
                author: Some("Example".into()),
                license: Some("MIT".into()),
                homepage: None,
                sdk: "^1.0".into(),
                entry: Entry::Builtin,
                permissions: vec![PermissionRequest {
                    kind: PermissionKind::FsRead,
                    scope: None,
                    reason: "Not used; shown as an example of an optional request".into(),
                    required: false,
                }],
                credentials: vec![],
                timeout_ms: Some(5_000),
            },
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CountArgs {
    text: String,
}

#[async_trait]
impl Integration for WordCount {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn tools(&self) -> Vec<ToolSpec> {
        vec![ToolSpec {
            name: "count_words".into(),
            description: "Count words and lines in a text.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {"text": {"type": "string", "maxLength": 100000}},
                "required": ["text"],
                "additionalProperties": false
            }),
            risk: Risk::Low,
            read_only: true,
            requires: vec![],
            timeout_ms: None,
        }]
    }

    async fn check_connection(
        &self,
        _ctx: &IntegrationContext,
    ) -> Result<ConnectionReport, IntegrationError> {
        Ok(ConnectionReport::new(
            ConnectionStatus::Connected,
            "runs locally",
        ))
    }

    async fn call_tool(
        &self,
        ctx: &IntegrationContext,
        tool: &str,
        args: Value,
    ) -> Result<ToolOutput, IntegrationError> {
        match tool {
            "count_words" => {
                let a: CountArgs = serde_json::from_value(args)
                    .map_err(|e| IntegrationError::invalid_input(e.to_string()))?;
                if a.text.len() > 100_000 {
                    return Err(IntegrationError::invalid_input(
                        "text is longer than 100 000 bytes",
                    ));
                }
                ctx.check_cancelled()?;
                ctx.note(format!("{} bytes", a.text.len()));
                Ok(ToolOutput::json(json!({
                    "words": a.text.split_whitespace().count(),
                    "lines": a.text.lines().count(),
                })))
            }
            other => Err(IntegrationError::not_found(format!(
                "unknown tool `{other}`"
            ))),
        }
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let host = IntegrationHost::new(
        IntegrationStore::open_in_memory()?,
        Arc::new(MemoryCredentialStore::default()),
        Arc::new(LowRiskOnly),
        HostConfig::default(),
    );
    host.register_builtin(Arc::new(WordCount::new()))?;
    host.enable("org.example.wordcount").await?;
    let result = host
        .call_tool(
            "org.example.wordcount",
            "count_words",
            json!({"text": "Sky reads this.\nTwo lines."}),
            CallOptions::default(),
        )
        .await?;
    println!("{}", serde_json::to_string_pretty(&result)?);
    for entry in host.audit_log(&AuditQuery::default())? {
        println!("log: {:?} {} {}", entry.event, entry.outcome, entry.detail);
    }
    Ok(())
}
