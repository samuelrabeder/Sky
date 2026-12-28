//! Executable tools.
//!
//! A [`Tool`] is asked in two steps. [`Tool::plan`] looks at the validated
//! arguments and says what the call would touch: the [`Plan`]. Only after
//! the permission broker approved every [`Need`] of the plan does the run
//! loop start [`Plan::run`]. A tool therefore never asks for permission
//! itself and must do nothing in `plan` that needs one.

use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::sync::Arc;

use async_trait::async_trait;
use futures_util::future::BoxFuture;
use serde::Serialize;
use serde_json::{Map, Value};
use sky_permissions::untrusted::Untrusted;
use sky_permissions::{Capability, FileChange, Scope};

use crate::tool::{Effect, ToolError, ToolRegistry, ToolSpec};

/// One permission a call needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Need {
    pub capability: Capability,
    pub scope: Scope,
}

/// What a tool gives back.
#[derive(Debug, Default)]
pub struct ToolOutput {
    /// Text the tool itself wrote (counts, line numbers). It reaches the
    /// model outside the untrusted frame, so it must never contain anything
    /// read from outside, not even a file name.
    pub note: Option<String>,
    /// What was read. Framed as untrusted data for the model; the rest of
    /// the conversation counts as tainted from then on.
    pub content: Option<Untrusted<String>>,
}

impl ToolOutput {
    pub fn note(text: impl Into<String>) -> Self {
        Self {
            note: Some(text.into()),
            content: None,
        }
    }
}

/// The kind of a failure, for the user interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum FailureKind {
    /// Nothing exists at the given place.
    NotFound,
    /// The place is protected (credentials, Sky's own data).
    Protected,
    /// The place is outside what the tool may use.
    Outside,
    /// The content cannot be used (for example a file that is no text).
    Unsupported,
    /// Anything else.
    Failed,
}

/// Why a tool could not do its work. `message` goes to the model: it is the
/// tool's own wording and must not contain outside content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolFailure {
    pub kind: FailureKind,
    pub message: String,
}

impl ToolFailure {
    pub fn new(kind: FailureKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
}

type Work = Box<dyn FnOnce() -> BoxFuture<'static, Result<ToolOutput, ToolFailure>> + Send>;

/// What one call would do.
pub struct Plan {
    /// What the call is about, shown to the user (a path, a server). May be
    /// empty. It can contain model output; it is cleaned before display.
    pub target: String,
    /// One plain sentence for the permission question, in the tool's own
    /// words. The window shows its own translated text for the built-in
    /// tools.
    pub summary: String,
    /// Asked in this order. Empty only for tools that declare no capability.
    pub needs: Vec<Need>,
    /// What the call would write. Required for `file.write`, and shown with
    /// that question.
    pub change: Option<FileChange>,
    work: Work,
}

impl Plan {
    pub fn new<F, Fut>(target: impl Into<String>, needs: Vec<Need>, work: F) -> Self
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = Result<ToolOutput, ToolFailure>> + Send + 'static,
    {
        Self {
            target: target.into(),
            summary: String::new(),
            needs,
            change: None,
            work: Box::new(move || Box::pin(work())),
        }
    }

    #[must_use]
    pub fn summary(mut self, summary: impl Into<String>) -> Self {
        self.summary = summary.into();
        self
    }

    #[must_use]
    pub fn change(mut self, change: FileChange) -> Self {
        self.change = Some(change);
        self
    }

    /// Starts the work. Crate-private: only the run loop calls it, after the
    /// broker approved every need.
    pub(crate) fn start(self) -> BoxFuture<'static, Result<ToolOutput, ToolFailure>> {
        (self.work)()
    }
}

impl fmt::Debug for Plan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Plan")
            .field("needs", &self.needs)
            .finish_non_exhaustive()
    }
}

/// A tool Sky can run.
#[async_trait]
pub trait Tool: Send + Sync {
    /// Name, description, argument schema and permission hint. Read once,
    /// when the tool is added to a [`ToolSet`].
    fn spec(&self) -> ToolSpec;

    /// Works out what a call with these arguments (already validated against
    /// the schema) would do. It may look at metadata to name the target, but
    /// must not change anything or contact anyone. Content it reads to show a
    /// change stays between the tool and the user: the result of `plan` must
    /// not tell the model anything about it.
    async fn plan(&self, arguments: Map<String, Value>) -> Result<Plan, ToolFailure>;
}

/// The tools a chat may offer: the registry plus what runs them.
#[derive(Clone, Default)]
pub struct ToolSet {
    registry: ToolRegistry,
    tools: HashMap<String, Arc<dyn Tool>>,
}

impl fmt::Debug for ToolSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.registry.fmt(f)
    }
}

impl ToolSet {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a tool. On top of the registry's rules, a tool that does more
    /// than read, or that sends data away, must declare a capability, and
    /// every declared capability must be one the permission broker knows.
    pub fn add(&mut self, tool: Arc<dyn Tool>) -> Result<(), ToolError> {
        let spec = tool.spec();
        let invalid = |reason: &str| ToolError::InvalidSpec {
            tool: spec.name.clone(),
            reason: reason.to_owned(),
        };
        let hint = &spec.permission;
        if hint.capabilities.is_empty() && (hint.effect != Effect::ReadOnly || hint.leaves_device) {
            return Err(invalid(
                "a tool that changes something or sends data must declare a capability",
            ));
        }
        if hint
            .capabilities
            .iter()
            .any(|c| c.parse::<Capability>().is_err())
        {
            return Err(invalid(
                "it declares a capability the permission system does not know",
            ));
        }
        let name = spec.name.clone();
        self.registry.register(spec)?;
        self.tools.insert(name, tool);
        Ok(())
    }

    pub fn registry(&self) -> &ToolRegistry {
        &self.registry
    }

    pub fn is_empty(&self) -> bool {
        self.registry.is_empty()
    }

    pub(crate) fn tool(&self, name: &str) -> Option<&Arc<dyn Tool>> {
        self.tools.get(name)
    }

    /// Whether a plan asks for what the tool declared: at least one need if
    /// it declared any capability, and nothing it did not declare. Writing
    /// is one file per call, with the change to show. A plan that breaks this is a bug in the tool and is not run.
    pub(crate) fn plan_matches(&self, name: &str, plan: &Plan) -> bool {
        let Some(spec) = self.registry.get(name) else {
            return false;
        };
        let declared = &spec.permission.capabilities;
        if declared.is_empty() != plan.needs.is_empty() {
            return false;
        }
        let writes = plan
            .needs
            .iter()
            .filter(|n| n.capability == Capability::FileWrite)
            .count();
        if writes != usize::from(plan.change.is_some()) {
            return false;
        }
        plan.needs
            .iter()
            .all(|n| declared.iter().any(|d| d == n.capability.id()))
    }
}
