//! The extension manifest.
//!
//! Every integration, built in or installed by the user, is described by a
//! [`Manifest`]. Installed extensions ship it as `sky-extension.json`. See
//! `docs/integrations/MANIFEST.md` for the field reference.

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::permission::{validate_slot_name, PermissionKind, PermissionRequest};
use crate::version::{check_sdk_requirement, MANIFEST_SCHEMA_VERSION};

/// Largest manifest file accepted from disk.
pub const MAX_MANIFEST_BYTES: u64 = 64 * 1024;

/// Smallest and largest per-call timeout an extension may declare.
pub const MIN_TIMEOUT_MS: u64 = 100;
pub const MAX_TIMEOUT_MS: u64 = 300_000;

/// Where a manifest came from. Built-in manifests are compiled into Sky;
/// user manifests were installed explicitly by the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ManifestOrigin {
    Builtin,
    User,
}

/// How the host runs the extension.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum Entry {
    /// Compiled into Sky. Not accepted from user manifests.
    Builtin,
    /// A local Model Context Protocol server started as a child process and
    /// spoken to over stdin/stdout.
    #[serde(rename_all = "camelCase")]
    McpStdio {
        command: String,
        #[serde(default)]
        args: Vec<String>,
        /// Extra environment variables (non-secret).
        #[serde(default)]
        env: BTreeMap<String, String>,
        /// Environment variable name -> credential slot. The value is read
        /// from the OS credential store when the process starts.
        #[serde(default)]
        credential_env: BTreeMap<String, String>,
        /// Absolute working directory; defaults to an empty private folder that
        /// is removed when the server stops.
        #[serde(default)]
        cwd: Option<String>,
    },
}

/// A named secret the extension needs, for example an API token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CredentialSlot {
    pub slot: String,
    pub label: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub required: bool,
}

/// Extension manifest. Unknown fields are rejected: a manifest written for a
/// newer format fails loudly instead of being half understood.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Manifest {
    pub schema_version: u32,
    /// Lower-case dotted identifier, for example `org.example.notes`.
    pub id: String,
    pub name: String,
    /// Semantic version of the extension itself.
    pub version: String,
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub homepage: Option<String>,
    /// Plugin API requirement, for example `"^1.0"`.
    pub sdk: String,
    pub entry: Entry,
    #[serde(default)]
    pub permissions: Vec<PermissionRequest>,
    #[serde(default)]
    pub credentials: Vec<CredentialSlot>,
    /// Default per-call timeout in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

/// All problems found in a manifest, so authors can fix them in one pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestError {
    pub problems: Vec<String>,
}

impl fmt::Display for ManifestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "invalid extension manifest: {}",
            self.problems.join("; ")
        )
    }
}

impl std::error::Error for ManifestError {}

impl ManifestError {
    fn single(problem: impl Into<String>) -> Self {
        Self {
            problems: vec![problem.into()],
        }
    }
}

fn valid_id(id: &str) -> bool {
    let segments: Vec<&str> = id.split('.').collect();
    (3..=64).contains(&id.len())
        && segments.len() >= 2
        && segments.iter().all(|s| {
            let mut c = s.chars();
            c.next().is_some_and(|f| f.is_ascii_lowercase())
                && c.all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
        })
}

fn valid_env_name(name: &str) -> bool {
    let mut c = name.chars();
    name.len() <= 128
        && c.next()
            .is_some_and(|f| f.is_ascii_alphabetic() || f == '_')
        && c.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

fn check_text(problems: &mut Vec<String>, field: &str, value: &str, min: usize, max: usize) {
    let len = value.chars().count();
    if len < min || len > max {
        problems.push(format!("`{field}` must be {min}-{max} characters"));
    }
    if value.chars().any(|c| c.is_control() && c != '\n') {
        problems.push(format!("`{field}` must not contain control characters"));
    }
}

impl Manifest {
    /// Parses and validates a user manifest from JSON text.
    pub fn from_json(json: &str) -> Result<Self, ManifestError> {
        if json.len() as u64 > MAX_MANIFEST_BYTES {
            return Err(ManifestError::single("manifest is larger than 64 KiB"));
        }
        let manifest: Manifest =
            serde_json::from_str(json).map_err(|e| ManifestError::single(e.to_string()))?;
        manifest.validate(ManifestOrigin::User)?;
        Ok(manifest)
    }

    /// Reads and validates a user manifest file (`sky-extension.json`).
    /// Reading a file never installs or starts anything.
    pub fn from_file(path: &Path) -> Result<Self, ManifestError> {
        let meta = std::fs::metadata(path)
            .map_err(|e| ManifestError::single(format!("cannot read manifest: {e}")))?;
        if meta.len() > MAX_MANIFEST_BYTES {
            return Err(ManifestError::single("manifest is larger than 64 KiB"));
        }
        let text = std::fs::read_to_string(path)
            .map_err(|e| ManifestError::single(format!("cannot read manifest: {e}")))?;
        Self::from_json(&text)
    }

    /// Validates every field. Built-in manifests are checked with the same
    /// rules (they may additionally use the reserved `sky.` id prefix and the
    /// `builtin` entry).
    pub fn validate(&self, origin: ManifestOrigin) -> Result<(), ManifestError> {
        let mut p = Vec::new();

        if self.schema_version != MANIFEST_SCHEMA_VERSION {
            p.push(format!(
                "`schemaVersion` {} is not supported (expected {MANIFEST_SCHEMA_VERSION})",
                self.schema_version
            ));
        }
        if !valid_id(&self.id) {
            p.push("`id` must be 3-64 characters, lower-case dotted segments such as `org.example.notes`".into());
        }
        let reserved = self.id == "sky" || self.id.starts_with("sky.");
        if reserved && origin != ManifestOrigin::Builtin {
            p.push("ids starting with `sky.` are reserved for built-in integrations".into());
        }
        check_text(&mut p, "name", &self.name, 1, 64);
        check_text(&mut p, "description", &self.description, 1, 500);
        if semver::Version::parse(&self.version).is_err() {
            p.push("`version` must be a semantic version such as 1.2.0".into());
        }
        if let Err(e) = check_sdk_requirement(&self.sdk) {
            p.push(e);
        }
        for (field, value) in [
            ("author", &self.author),
            ("license", &self.license),
            ("homepage", &self.homepage),
        ] {
            if let Some(v) = value {
                check_text(&mut p, field, v, 1, 200);
            }
        }
        if let Some(t) = self.timeout_ms {
            if !(MIN_TIMEOUT_MS..=MAX_TIMEOUT_MS).contains(&t) {
                p.push(format!(
                    "`timeoutMs` must be {MIN_TIMEOUT_MS}-{MAX_TIMEOUT_MS}"
                ));
            }
        }

        let mut slots = HashSet::new();
        if self.credentials.len() > 8 {
            p.push("at most 8 credential slots".into());
        }
        for c in &self.credentials {
            if let Err(e) = validate_slot_name(&c.slot) {
                p.push(e);
            }
            if !slots.insert(c.slot.as_str()) {
                p.push(format!("credential slot `{}` is declared twice", c.slot));
            }
            check_text(&mut p, "credentials.label", &c.label, 1, 64);
            check_text(&mut p, "credentials.description", &c.description, 0, 300);
        }

        if self.permissions.len() > 32 {
            p.push("at most 32 permission requests".into());
        }
        let mut seen = HashSet::new();
        for r in &self.permissions {
            check_text(&mut p, "permissions.reason", &r.reason, 1, 200);
            match (&r.scope, r.kind.scope_chosen_by_user()) {
                (Some(_), true) => p.push(format!(
                    "`{}` must not have a scope; the user chooses folders when granting",
                    r.kind
                )),
                (None, false) => p.push(format!("`{}` needs a `scope`", r.kind)),
                (Some(scope), false) => match r.kind.normalize_scope(scope) {
                    Ok(n) if &n != scope => p.push(format!(
                        "scope `{scope}` of `{}` must be written as `{n}`",
                        r.kind
                    )),
                    Ok(_) => {}
                    Err(e) => p.push(e),
                },
                (None, true) => {}
            }
            if r.kind == PermissionKind::Credential {
                if let Some(s) = &r.scope {
                    if !slots.contains(s.as_str()) {
                        p.push(format!("credential permission names undeclared slot `{s}`"));
                    }
                }
            }
            if !seen.insert((r.kind, r.scope.clone())) {
                p.push(format!("permission `{}` is requested twice", r.kind));
            }
        }

        for c in &self.credentials {
            let requested = self.permissions.iter().any(|r| {
                r.kind == PermissionKind::Credential && r.scope.as_deref() == Some(c.slot.as_str())
            });
            if !requested {
                p.push(format!(
                    "credential slot `{}` needs a matching `credential` permission request",
                    c.slot
                ));
            }
        }

        match &self.entry {
            Entry::Builtin => {
                if origin != ManifestOrigin::Builtin {
                    p.push(
                        "`builtin` entries are only allowed for integrations compiled into Sky"
                            .into(),
                    );
                }
            }
            Entry::McpStdio {
                command,
                args,
                env,
                credential_env,
                cwd,
            } => {
                if let Err(e) = PermissionKind::Process.normalize_scope(command) {
                    p.push(format!("`entry.command`: {e}"));
                }
                let declared = self.permissions.iter().any(|r| {
                    r.kind == PermissionKind::Process
                        && r.required
                        && r.scope.as_deref() == Some(command.as_str())
                });
                if !declared {
                    p.push("an `mcpStdio` entry must request a required `process` permission whose scope equals `entry.command`".into());
                }
                if args.len() > 64 || args.iter().any(|a| a.len() > 1024 || a.contains('\0')) {
                    p.push("`entry.args`: at most 64 arguments of up to 1024 characters".into());
                }
                for (k, v) in env {
                    if !valid_env_name(k) || v.contains('\0') || v.len() > 4096 {
                        p.push(format!("`entry.env`: invalid variable `{k}`"));
                    }
                }
                for (k, slot) in credential_env {
                    if !valid_env_name(k) {
                        p.push(format!("`entry.credentialEnv`: invalid variable `{k}`"));
                    }
                    if env.contains_key(k) {
                        p.push(format!("`{k}` is set in both `env` and `credentialEnv`"));
                    }
                    if !slots.contains(slot.as_str()) {
                        p.push(format!(
                            "`entry.credentialEnv` names undeclared slot `{slot}`"
                        ));
                    }
                }
                if let Some(cwd) = cwd {
                    if !Path::new(cwd).is_absolute() {
                        p.push("`entry.cwd` must be an absolute path".into());
                    }
                }
            }
        }

        if p.is_empty() {
            Ok(())
        } else {
            Err(ManifestError { problems: p })
        }
    }

    /// Requests of one kind.
    pub fn requests(&self, kind: PermissionKind) -> impl Iterator<Item = &PermissionRequest> {
        self.permissions.iter().filter(move |r| r.kind == kind)
    }

    /// True if a grant of `kind` with `scope` is covered by a request.
    pub fn covers(&self, kind: PermissionKind, scope: &str) -> bool {
        self.requests(kind)
            .any(|r| kind.scope_chosen_by_user() || r.scope.as_deref() == Some(scope))
    }

    pub fn declares_slot(&self, slot: &str) -> bool {
        self.credentials.iter().any(|c| c.slot == slot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mcp_json() -> String {
        r#"{
          "schemaVersion": 1,
          "id": "org.example.notes",
          "name": "Notes",
          "version": "0.3.1",
          "description": "Search my notes",
          "sdk": "^1.0",
          "entry": {
            "type": "mcpStdio",
            "command": "/opt/notes/server",
            "args": ["--stdio"],
            "credentialEnv": {"NOTES_TOKEN": "token"}
          },
          "permissions": [
            {"kind": "process", "scope": "/opt/notes/server", "reason": "Start the notes server", "required": true},
            {"kind": "credential", "scope": "token", "reason": "Authenticate"}
          ],
          "credentials": [{"slot": "token", "label": "API token"}]
        }"#
        .to_string()
    }

    #[test]
    fn valid_user_manifest() {
        let m = Manifest::from_json(&mcp_json()).unwrap();
        assert_eq!(m.id, "org.example.notes");
        assert!(m.covers(PermissionKind::Process, "/opt/notes/server"));
        assert!(!m.covers(PermissionKind::Process, "/bin/sh"));
        assert!(!m.covers(PermissionKind::FsRead, "/tmp"));
    }

    #[test]
    fn rejects_unknown_fields_and_builtin_entry() {
        let extra = mcp_json().replacen("\"sdk\"", "\"surprise\": 1, \"sdk\"", 1);
        assert!(Manifest::from_json(&extra).is_err());
        let builtin = mcp_json().replace(r#""type": "mcpStdio","#, r#""type": "builtin", "x": 1,"#);
        assert!(Manifest::from_json(&builtin).is_err());
    }

    #[test]
    fn collects_all_problems() {
        let bad = mcp_json()
            .replace("org.example.notes", "sky.fake")
            .replace("0.3.1", "three")
            .replace("^1.0", "^9")
            .replace(
                r#""scope": "/opt/notes/server""#,
                r#""scope": "/bin/other""#,
            );
        let err = Manifest::from_json(&bad).unwrap_err();
        let text = err.to_string();
        assert!(text.contains("reserved"), "{text}");
        assert!(text.contains("semantic version"), "{text}");
        assert!(text.contains("plugin API"), "{text}");
        assert!(text.contains("process"), "{text}");
        assert!(err.problems.len() >= 4);
    }

    #[test]
    fn credential_env_must_name_declared_slot() {
        let bad = mcp_json().replace(r#""NOTES_TOKEN": "token""#, r#""NOTES_TOKEN": "other""#);
        assert!(Manifest::from_json(&bad).is_err());
    }

    #[test]
    fn every_slot_needs_a_permission_request() {
        let bad = mcp_json().replace(
            r#",
            {"kind": "credential", "scope": "token", "reason": "Authenticate"}"#,
            "",
        );
        let err = Manifest::from_json(&bad).unwrap_err();
        assert!(
            err.to_string().contains("matching `credential` permission"),
            "{err}"
        );
    }

    #[test]
    fn folder_requests_have_no_scope() {
        let bad = mcp_json().replace(
            r#"{"kind": "credential""#,
            r#"{"kind": "fs.read", "scope": "/tmp", "reason": "x"}, {"kind": "credential""#,
        );
        let err = Manifest::from_json(&bad).unwrap_err();
        assert!(err.to_string().contains("must not have a scope"));
    }

    #[test]
    fn size_limit_and_file_loading() {
        let huge = format!("{{\"x\":\"{}\"}}", "a".repeat(70_000));
        assert!(Manifest::from_json(&huge).is_err());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sky-extension.json");
        std::fs::write(&path, mcp_json()).unwrap();
        assert!(Manifest::from_file(&path).is_ok());
        assert!(Manifest::from_file(&dir.path().join("missing.json")).is_err());
    }
}
