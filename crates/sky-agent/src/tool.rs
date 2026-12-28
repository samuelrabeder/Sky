//! The one tool interface of Sky (MASTER_PLAN A5, ADR 0010).
//!
//! A [`ToolSpec`] describes a tool: its name, what it does, the JSON schema
//! of its arguments and a [`PermissionHint`]. The [`ToolRegistry`] holds the
//! specs, lists them as [`ToolDefinition`]s for a [`ChatRequest`] and turns
//! the model's [`ToolCall`]s into validated [`Action`]s.
//!
//! Nothing here executes anything. A tool call is untrusted model output; an
//! [`Action`] only says that the call names a registered tool and that its
//! arguments match the tool's schema. Whether it may run is decided by the
//! permission broker, and running it is the job of an executor.
//!
//! [`ChatRequest`]: sky_providers::ChatRequest

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sky_providers::{
    json_depth_at_most, json_len, validate_tool_name, ToolCall, ToolDefinition, MAX_JSON_DEPTH,
    MAX_SCHEMA_BYTES, MAX_TOOLS, MAX_TOOLS_BYTES, MAX_TOOL_ARGUMENTS_BYTES, MAX_TOOL_CALL_ID_LEN,
    MAX_TOOL_DESCRIPTION_CHARS,
};

use crate::schema::{quote, Schema, Violation};

/// Most capability names one [`PermissionHint`] may list.
pub const MAX_HINT_CAPABILITIES: usize = 16;
/// Longest capability name in a [`PermissionHint`].
pub const MAX_CAPABILITY_NAME_LEN: usize = 64;

/// What running a tool does to the user's data and devices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Effect {
    /// Only reads (files, screen, settings).
    ReadOnly,
    /// Changes something that can be changed back (writes a file, types
    /// text, changes a setting).
    Modifies,
    /// Changes something that cannot be undone (deletes, sends, pays).
    Destructive,
}

/// What a tool says about its own risk. It is data for the permission
/// broker, which may use it to pick a default prompt; it never grants or
/// skips a permission by itself, and a broker must not trust it more than
/// the code that registered the tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionHint {
    pub effect: Effect,
    /// The capabilities the tool needs, in the broker's naming (for example
    /// `fs.read` or `screen.capture`): 1 to 64 characters from
    /// `[a-z0-9._-]` each, at most [`MAX_HINT_CAPABILITIES`], no duplicates.
    #[serde(default)]
    pub capabilities: Vec<String>,
    /// Whether the tool sends data off this machine.
    #[serde(default)]
    pub leaves_device: bool,
}

impl PermissionHint {
    /// A tool that only reads and keeps everything on this machine.
    pub fn read_only(capabilities: &[&str]) -> Self {
        Self {
            effect: Effect::ReadOnly,
            capabilities: capabilities.iter().map(|c| (*c).to_owned()).collect(),
            leaves_device: false,
        }
    }

    fn check(&self) -> Result<(), String> {
        if self.capabilities.len() > MAX_HINT_CAPABILITIES {
            return Err(format!(
                "the permission hint lists more than {MAX_HINT_CAPABILITIES} capabilities"
            ));
        }
        for (i, c) in self.capabilities.iter().enumerate() {
            let ok = !c.is_empty()
                && c.len() <= MAX_CAPABILITY_NAME_LEN
                && c.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b));
            if !ok {
                return Err(format!(
                    "the capability {} must be 1 to {MAX_CAPABILITY_NAME_LEN} characters from a-z, 0-9, '.', '_' and '-'",
                    quote(c)
                ));
            }
            if self.capabilities[..i].contains(c) {
                return Err(format!("the capability {} is listed twice", quote(c)));
            }
        }
        Ok(())
    }
}

/// A tool as registered with the [`ToolRegistry`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolSpec {
    /// 1 to 64 characters from `[A-Za-z0-9_-]`, unique in the registry.
    pub name: String,
    /// What the tool does, written for the model.
    pub description: String,
    /// JSON schema of the arguments, in the subset documented in
    /// [`crate::schema`]. The root must be `"type": "object"`.
    pub parameters: Value,
    pub permission: PermissionHint,
}

impl ToolSpec {
    /// The definition sent to the model.
    pub fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: self.name.clone(),
            description: self.description.clone(),
            parameters: self.parameters.clone(),
        }
    }
}

/// A tool call that names a registered tool with arguments that match its
/// schema. Not yet permitted and never executed by this crate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Action {
    /// The [`ToolCall::id`] the result must answer.
    pub call_id: String,
    /// The registered tool's name.
    pub tool: String,
    pub arguments: Map<String, Value>,
}

/// Why a tool could not be registered or a call was refused. The messages
/// quote untrusted names only shortened and escaped, so they can be shown
/// to the user or returned to the model as a tool error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolError {
    /// The spec breaks a rule; nothing was registered.
    InvalidSpec { tool: String, reason: String },
    /// A tool with this name is already registered.
    Duplicate { tool: String },
    /// The registry already holds [`MAX_TOOLS`] tools, or their definitions
    /// together would exceed [`MAX_TOOLS_BYTES`].
    RegistryFull { reason: String },
    /// The call names no registered tool.
    UnknownTool { tool: String },
    /// The call id is missing or unusable.
    InvalidCallId { call_id: String },
    /// The arguments are not a JSON object (for example text the model left
    /// unfinished), nest too deeply or are too large.
    MalformedArguments { tool: String, reason: String },
    /// The arguments do not match the tool's schema.
    InvalidArguments {
        tool: String,
        violations: Vec<Violation>,
    },
}

impl ToolError {
    /// A stable code for the UI and logs.
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidSpec { .. } => "invalidToolSpec",
            Self::Duplicate { .. } => "duplicateTool",
            Self::RegistryFull { .. } => "toolRegistryFull",
            Self::UnknownTool { .. } => "unknownTool",
            Self::InvalidCallId { .. } => "invalidToolCallId",
            Self::MalformedArguments { .. } => "malformedToolArguments",
            Self::InvalidArguments { .. } => "invalidToolArguments",
        }
    }
}

impl fmt::Display for ToolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidSpec { tool, reason } => {
                write!(f, "tool {} cannot be registered: {reason}", quote(tool))
            }
            Self::Duplicate { tool } => write!(f, "tool {} is already registered", quote(tool)),
            Self::RegistryFull { reason } => write!(f, "no more tools can be registered: {reason}"),
            Self::UnknownTool { tool } => write!(f, "there is no tool named {}", quote(tool)),
            Self::InvalidCallId { call_id } => {
                write!(f, "the tool call id {} is not usable", quote(call_id))
            }
            Self::MalformedArguments { tool, reason } => {
                write!(f, "the arguments for tool {} {reason}", quote(tool))
            }
            Self::InvalidArguments { tool, violations } => {
                write!(f, "the arguments for tool {} are invalid: ", quote(tool))?;
                for (i, v) in violations.iter().enumerate() {
                    if i > 0 {
                        f.write_str("; ")?;
                    }
                    write!(f, "{v}")?;
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for ToolError {}

#[derive(Clone)]
struct Entry {
    spec: ToolSpec,
    schema: Schema,
    /// Bytes the definition adds to a request's tool budget.
    bytes: usize,
}

/// The registered tools, in registration order.
#[derive(Clone, Default)]
pub struct ToolRegistry {
    entries: Vec<Entry>,
    bytes: usize,
}

impl fmt::Debug for ToolRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list()
            .entries(self.entries.iter().map(|e| &e.spec.name))
            .finish()
    }
}

impl ToolRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Checks `spec` and adds it. Every rule a [`ChatRequest`] applies to
    /// tool definitions is checked here too, so [`ToolRegistry::definitions`]
    /// always forms a valid request; in addition the schema must stay within
    /// the supported subset.
    ///
    /// [`ChatRequest`]: sky_providers::ChatRequest
    pub fn register(&mut self, spec: ToolSpec) -> Result<(), ToolError> {
        let invalid = |reason: String| ToolError::InvalidSpec {
            tool: spec.name.clone(),
            reason,
        };
        validate_tool_name(&spec.name).map_err(|_| {
            invalid("the name must be 1 to 64 characters from A-Z, a-z, 0-9, _ and -".into())
        })?;
        if self.get(&spec.name).is_some() {
            return Err(ToolError::Duplicate {
                tool: spec.name.clone(),
            });
        }
        if spec.description.trim().is_empty() {
            return Err(invalid("the description is empty".into()));
        }
        if spec.description.chars().count() > MAX_TOOL_DESCRIPTION_CHARS {
            return Err(invalid(format!(
                "the description exceeds {MAX_TOOL_DESCRIPTION_CHARS} characters"
            )));
        }
        spec.permission.check().map_err(invalid)?;
        let params = &spec.parameters;
        if !json_depth_at_most(params, MAX_JSON_DEPTH) {
            return Err(invalid(format!(
                "the parameter schema nests deeper than {MAX_JSON_DEPTH} levels"
            )));
        }
        let schema_bytes = json_len(params);
        if schema_bytes > MAX_SCHEMA_BYTES {
            return Err(invalid(format!(
                "the parameter schema exceeds {} KiB",
                MAX_SCHEMA_BYTES / 1024
            )));
        }
        if params.get("type").and_then(Value::as_str) != Some("object") {
            return Err(invalid(
                "the parameter schema must be an object with \"type\": \"object\"".into(),
            ));
        }
        let schema = Schema::compile(params).map_err(|e| {
            let at = if e.path.is_empty() { "/" } else { &e.path };
            invalid(format!("parameter schema at {}: {}", quote(at), e.message))
        })?;
        if self.entries.len() >= MAX_TOOLS {
            return Err(ToolError::RegistryFull {
                reason: format!("the limit is {MAX_TOOLS} tools"),
            });
        }
        let bytes = schema_bytes + spec.name.len() + spec.description.len();
        if self.bytes + bytes > MAX_TOOLS_BYTES {
            return Err(ToolError::RegistryFull {
                reason: format!(
                    "all definitions together may take at most {} MiB",
                    MAX_TOOLS_BYTES / (1024 * 1024)
                ),
            });
        }
        self.bytes += bytes;
        self.entries.push(Entry {
            spec,
            schema,
            bytes,
        });
        Ok(())
    }

    /// Removes the tool `name`; returns its spec if it was registered.
    pub fn unregister(&mut self, name: &str) -> Option<ToolSpec> {
        let i = self.entries.iter().position(|e| e.spec.name == name)?;
        let entry = self.entries.remove(i);
        self.bytes -= entry.bytes;
        Some(entry.spec)
    }

    pub fn get(&self, name: &str) -> Option<&ToolSpec> {
        self.entries
            .iter()
            .find(|e| e.spec.name == name)
            .map(|e| &e.spec)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The registered specs, in registration order.
    pub fn specs(&self) -> impl Iterator<Item = &ToolSpec> {
        self.entries.iter().map(|e| &e.spec)
    }

    /// The definitions to put into [`ChatRequest::tools`], in registration
    /// order.
    ///
    /// [`ChatRequest::tools`]: sky_providers::ChatRequest::tools
    pub fn definitions(&self) -> Vec<ToolDefinition> {
        self.specs().map(ToolSpec::definition).collect()
    }

    /// Turns a model's tool call into an [`Action`]: the tool must be
    /// registered, the call id usable, and the arguments a JSON object of at
    /// most [`MAX_JSON_DEPTH`] levels and [`MAX_TOOL_ARGUMENTS_BYTES`] that
    /// matches the tool's schema. Never runs anything.
    ///
    /// This checks against the whole registry. A call from a model reply
    /// must go through [`ToolRegistry::parse_offered`] instead, so the model
    /// can only reach the tools its request offered.
    pub fn parse(&self, call: &ToolCall) -> Result<Action, ToolError> {
        let entry = self
            .entries
            .iter()
            .find(|e| e.spec.name == call.name)
            .ok_or_else(|| ToolError::UnknownTool {
                tool: call.name.clone(),
            })?;
        let id_ok = !call.id.is_empty()
            && call.id.len() <= MAX_TOOL_CALL_ID_LEN
            && call.id.bytes().all(|b| b.is_ascii_graphic());
        if !id_ok {
            return Err(ToolError::InvalidCallId {
                call_id: call.id.clone(),
            });
        }
        let malformed = |reason: String| ToolError::MalformedArguments {
            tool: call.name.clone(),
            reason,
        };
        let Some(arguments) = call.arguments.as_object() else {
            return Err(malformed(match &call.arguments {
                Value::String(_) => "are not valid JSON".into(),
                _ => "are not a JSON object".into(),
            }));
        };
        if !json_depth_at_most(&call.arguments, MAX_JSON_DEPTH) {
            return Err(malformed(format!(
                "nest deeper than {MAX_JSON_DEPTH} levels"
            )));
        }
        if json_len(&call.arguments) > MAX_TOOL_ARGUMENTS_BYTES {
            return Err(malformed(format!(
                "exceed {} MiB",
                MAX_TOOL_ARGUMENTS_BYTES / (1024 * 1024)
            )));
        }
        let violations = entry.schema.validate(&call.arguments);
        if !violations.is_empty() {
            return Err(ToolError::InvalidArguments {
                tool: call.name.clone(),
                violations,
            });
        }
        Ok(Action {
            call_id: call.id.clone(),
            tool: call.name.clone(),
            arguments: arguments.clone(),
        })
    }

    /// [`ToolRegistry::parse`] for every call of one reply, in order. One
    /// refused call does not affect the others; each needs its own result.
    /// Model replies use [`ToolRegistry::parse_all_offered`].
    pub fn parse_all(&self, calls: &[ToolCall]) -> Vec<Result<Action, ToolError>> {
        calls.iter().map(|c| self.parse(c)).collect()
    }

    /// [`ToolRegistry::parse`] limited to the tools a request offered:
    /// `offered` is the [`ChatRequest::tools`] of the request the reply
    /// answers. A call to a tool that is registered but was not offered
    /// (for example one a mode or a permission left out of this request) is
    /// [`ToolError::UnknownTool`], exactly like an unregistered one, so the
    /// model learns nothing about tools it was not shown. The registered
    /// spec stays authoritative: the arguments are checked against the
    /// registry's schema, not the offered copy.
    ///
    /// Every caller that turns a model reply into actions must use this
    /// (or [`ToolRegistry::parse_all_offered`]), never the unrestricted
    /// [`ToolRegistry::parse`].
    ///
    /// [`ChatRequest::tools`]: sky_providers::ChatRequest::tools
    pub fn parse_offered(
        &self,
        call: &ToolCall,
        offered: &[ToolDefinition],
    ) -> Result<Action, ToolError> {
        if !offered.iter().any(|d| d.name == call.name) {
            return Err(ToolError::UnknownTool {
                tool: call.name.clone(),
            });
        }
        self.parse(call)
    }

    /// [`ToolRegistry::parse_offered`] for every call of one reply, in
    /// order.
    pub fn parse_all_offered(
        &self,
        calls: &[ToolCall],
        offered: &[ToolDefinition],
    ) -> Vec<Result<Action, ToolError>> {
        calls
            .iter()
            .map(|c| self.parse_offered(c, offered))
            .collect()
    }
}
