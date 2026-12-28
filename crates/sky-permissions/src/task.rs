//! What a task in a folder may do without a question (ADR 0023).
//!
//! A grant lives in memory only. It ends with the task, a restart, the
//! emergency stop and every revoke. Only a click of the user may create one
//! or raise its level; nothing a model or a tool result says may.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::audit::Reason;
use crate::broker::{Evaluation, Request};
use crate::capability::{Capability, Scope};
use crate::paths;

/// Tasks that may have a grant at once.
pub const MAX_TASKS: usize = 32;
pub(crate) const MAX_TASK_ID: usize = 128;

/// How much a task does without asking. There is no level without questions.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Level {
    /// Reads in the folder; changes nothing.
    Plan,
    /// Reads in the folder; asks before every change.
    #[default]
    Ask,
    /// Reads in the folder and writes there; asks for everything else.
    AcceptEdits,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskGrant {
    /// The folder, checked and resolved by [`crate::paths::PathPolicy::resolve_task_folder`].
    pub folder: PathBuf,
    pub level: Level,
    /// Who outside this machine gets what the task reads, as named to the
    /// user when they agreed. Requests for anyone else ask.
    pub recipient: Option<String>,
}

impl TaskGrant {
    /// The refusal that no question can lift. Applies outside the folder too:
    /// a task that only plans changes nothing anywhere.
    pub(crate) fn refusal(&self, request: &Request) -> Option<Reason> {
        // Every capability is named, so that a new one has to be decided.
        let changes = match request.capability {
            Capability::FileWrite
            | Capability::FileDelete
            | Capability::ShellExecute
            | Capability::InputKeyboard
            | Capability::InputMouse
            | Capability::AppLaunch
            | Capability::ClipboardWrite
            | Capability::MemoryWrite
            | Capability::SystemSettings => true,
            // A connected tool may only read; it is asked about each time.
            Capability::AppControl
            | Capability::FileRead
            | Capability::ScreenCapture
            | Capability::ScreenAccessibility
            | Capability::AudioRecord
            | Capability::ClipboardRead
            | Capability::NetworkRemote
            | Capability::MemoryRead => false,
        };
        (self.level == Level::Plan && changes).then_some(Reason::TaskPlan)
    }

    /// Answers a request inside the folder. `None` leaves it to the other
    /// rules. Unlike a stored permission this may answer a tainted request:
    /// every file the task reads taints it.
    pub(crate) fn answer(&self, request: &Request) -> Option<Evaluation> {
        // A connected tool may write; an earlier "always" was not said about
        // a task that only plans.
        if self.level == Level::Plan && request.capability == Capability::AppControl {
            return Some(Evaluation::Ask);
        }
        let Scope::Path(path) = &request.scope else {
            return None;
        };
        // A write reads nothing for the model and names no recipient.
        let agreed = request.recipient.is_none() && request.capability == Capability::FileWrite
            || request.recipient == self.recipient;
        if !path.starts_with(&self.folder) || !agreed {
            return None;
        }
        match request.capability {
            Capability::FileRead => Some(Evaluation::Allow(Reason::TaskGrant)),
            Capability::FileWrite if self.may_write(path, request) => {
                Some(Evaluation::Allow(Reason::TaskGrant))
            }
            _ => None,
        }
    }

    fn may_write(&self, path: &Path, request: &Request) -> bool {
        self.level == Level::AcceptEdits
            // Without a change there is nothing to show and undo later.
            && request.change.is_some()
            && path
                .strip_prefix(&self.folder)
                .is_ok_and(|below| !paths::runs_later(&self.folder, below))
    }
}
