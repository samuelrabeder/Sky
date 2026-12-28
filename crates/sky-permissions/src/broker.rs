//! The permission broker: every action that touches the user's computer, data
//! or network asks it first.
//!
//! Rules, in order:
//!
//! 1. While the emergency stop is active everything is refused.
//! 2. The most specific stored entry for the capability decides: a deny, a
//!    pinned "always ask" or an allow. Equally specific entries: refusing
//!    wins. No entry means ask.
//! 3. [`Risk::Critical`] capabilities are never remembered; each use is
//!    confirmed. Allow entries for them (for example from a edited database)
//!    are ignored.
//! 4. A request marked `tainted` (untrusted content such as a web page or the
//!    screen is in the model's context) cannot use a remembered allow for a
//!    [`Risk::High`] or [`Risk::Critical`] capability, and its prompt offers
//!    only "once" or "deny".
//! 5. A request that names a [`Request::recipient`] sends what it reads off
//!    this machine. A remembered allow never covers that: the user is asked
//!    every time, and the prompt offers only "once" or a refusal.
//! 6. Questions time out and count as refusals; only a limited number may wait.
//!    A requester that goes away withdraws its question.
//!
//! An approval is returned as an [`Authorization`], which only this module can
//! create. The executor verifies it right before acting, so a revoke or the
//! emergency stop between decision and action still takes effect.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;

use crate::audit::{now_ms, AuditEntry, AuditSink, Reason};
use crate::capability::{Capability, Risk, Scope, ScopeError};
use crate::change::FileChange;
use crate::policy::{Mode, PolicyEntry, PolicyStore};
use crate::task::{Level, TaskGrant, MAX_TASKS, MAX_TASK_ID};
use crate::text::sanitize_display;

/// Longest description shown in a question; more is cut with an ellipsis.
/// Long enough for a program's full command line or a tool's arguments.
pub const MAX_SUMMARY_CHARS: usize = 1000;
const MAX_SOURCE_CHARS: usize = 48;
const MAX_RECIPIENT_CHARS: usize = 120;

/// What the user can answer to a question.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Choice {
    /// Allow this one action.
    AllowOnce,
    /// Allow this capability and scope until Sky quits.
    AllowSession,
    /// Allow it until revoked.
    AllowAlways,
    /// Refuse this time; ask again next time.
    Deny,
    /// Refuse now and in the future.
    DenyAlways,
}

impl Choice {
    const ALL: [Choice; 5] = [
        Choice::AllowOnce,
        Choice::AllowSession,
        Choice::AllowAlways,
        Choice::Deny,
        Choice::DenyAlways,
    ];

    fn allows(self) -> bool {
        !matches!(self, Choice::Deny | Choice::DenyAlways)
    }
}

/// An action that needs permission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub capability: Capability,
    pub scope: Scope,
    /// Component making the request, for the log (`automation`, `voice`, …).
    pub source: String,
    /// Untrusted content is part of what led to this request.
    pub tainted: bool,
    /// Plain-language description for the question. Cleaned before display.
    pub summary: String,
    /// Who outside this machine receives the data the action reads (for
    /// example a hosted AI provider). `None` when it stays here.
    pub recipient: Option<String>,
    /// What a write would do to the file in `scope`. Such a request is asked
    /// every time: an earlier answer was about another change.
    pub change: Option<FileChange>,
    /// The task that makes the request, if any. Its [`TaskGrant`] may answer.
    pub task: Option<String>,
}

impl Request {
    pub fn new(capability: Capability, scope: Scope) -> Self {
        Self {
            capability,
            scope,
            source: "unknown".into(),
            tainted: false,
            summary: String::new(),
            recipient: None,
            change: None,
            task: None,
        }
    }

    #[must_use]
    pub fn source(mut self, source: &str) -> Self {
        self.source = source.to_owned();
        self
    }

    #[must_use]
    pub fn tainted(mut self, tainted: bool) -> Self {
        self.tainted = tainted;
        self
    }

    #[must_use]
    pub fn summary(mut self, summary: &str) -> Self {
        self.summary = summary.to_owned();
        self
    }

    #[must_use]
    pub fn recipient(mut self, recipient: Option<&str>) -> Self {
        self.recipient = recipient.map(str::to_owned);
        self
    }

    #[must_use]
    pub fn change(mut self, change: FileChange) -> Self {
        self.change = Some(change);
        self
    }

    #[must_use]
    pub fn task(mut self, task: Option<&str>) -> Self {
        self.task = task.map(str::to_owned);
        self
    }

    fn validate(&self) -> Result<(), ScopeError> {
        if self.scope == Scope::Any {
            return Err(ScopeError::WildcardRequest);
        }
        self.scope.validate()
    }
}

/// A question waiting for the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingPrompt {
    pub id: u64,
    pub capability: Capability,
    pub scope: String,
    pub risk: Risk,
    pub source: String,
    pub tainted: bool,
    pub summary: String,
    /// Who outside this machine receives the data, if anyone.
    pub recipient: Option<String>,
    /// What would be written, for a question about one file.
    pub change: Option<FileChange>,
    /// The answers the broker accepts for this question.
    pub choices: Vec<Choice>,
    /// A stored "always ask" entry applies; remembering is not offered.
    pub pinned: bool,
    pub requested_at_ms: u64,
    pub timeout_secs: u64,
}

/// A refusal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("{reason}")]
pub struct Denial {
    pub reason: Reason,
}

impl From<Reason> for Denial {
    fn from(reason: Reason) -> Self {
        Self { reason }
    }
}

/// Proof that an action was approved. Cannot be created, cloned or
/// serialised outside this crate; call [`Authorization::verify`] right
/// before acting.
#[derive(Debug)]
pub struct Authorization {
    capability: Capability,
    scope: Scope,
    reason: Reason,
    epoch: u64,
    expires: Instant,
}

impl Authorization {
    pub fn capability(&self) -> Capability {
        self.capability
    }

    pub fn scope(&self) -> &Scope {
        &self.scope
    }

    /// How the request was approved.
    pub fn reason(&self) -> Reason {
        self.reason
    }

    /// Fails if the emergency stop was triggered, a permission was revoked,
    /// or the approval is too old since it was issued.
    pub fn verify(&self, broker: &Broker) -> Result<(), Denial> {
        if broker.inner.stopped.load(Ordering::SeqCst) {
            return Err(Reason::EmergencyStop.into());
        }
        if broker.inner.epoch.load(Ordering::SeqCst) != self.epoch {
            return Err(Reason::Cancelled.into());
        }
        if Instant::now() > self.expires {
            return Err(Reason::Timeout.into());
        }
        Ok(())
    }
}

/// Result of [`Broker::evaluate`], which has no side effects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Evaluation {
    Allow(Reason),
    Deny(Reason),
    /// The user would be asked.
    Ask,
}

/// Why a policy change or an answer was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BrokerError {
    #[error("invalid scope: {0}")]
    Scope(#[from] ScopeError),
    #[error("{0} actions are confirmed every time and cannot be remembered")]
    NotRememberable(Capability),
    #[error("no such question (it may have timed out)")]
    NoSuchPrompt,
    #[error("that answer is not offered for this question")]
    ChoiceNotOffered,
    #[error("a task needs a short, non-empty id")]
    InvalidTask,
    #[error("the emergency stop is active")]
    Stopped,
    #[error("at most {MAX_TASKS} tasks can run at once")]
    TooManyTasks,
    #[error("could not save the permission: {0}")]
    Store(String),
}

/// Tunables. The defaults are the product's.
#[derive(Debug, Clone)]
pub struct Config {
    /// How long a question waits before it counts as refused.
    pub prompt_timeout: Duration,
    /// The same for a question with a [`FileChange`], which takes reading.
    pub change_timeout: Duration,
    /// Questions that may wait at once; more are refused.
    pub max_pending: usize,
    /// How long an [`Authorization`] stays valid.
    pub authorization_ttl: Duration,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            prompt_timeout: Duration::from_secs(60),
            change_timeout: Duration::from_secs(600),
            max_pending: 8,
            authorization_ttl: Duration::from_secs(30),
        }
    }
}

/// A stored or session entry as shown in settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PolicyView {
    pub capability: Capability,
    pub scope: String,
    pub mode: Mode,
    pub risk: Risk,
    pub created_at: u64,
}

type Notifier = Arc<dyn Fn(&PendingPrompt) + Send + Sync>;
type WithdrawnNotifier = Arc<dyn Fn(u64) + Send + Sync>;

struct Pending {
    prompt: PendingPrompt,
    tx: oneshot::Sender<Choice>,
}

#[derive(Default)]
struct State {
    persistent: Vec<PolicyEntry>,
    session: Vec<PolicyEntry>,
    pending: HashMap<u64, Pending>,
    tasks: HashMap<String, TaskGrant>,
}

struct Inner {
    store: Arc<dyn PolicyStore>,
    audit: Arc<dyn AuditSink>,
    config: Config,
    state: Mutex<State>,
    notifier: Mutex<Option<Notifier>>,
    withdrawn: Mutex<Option<WithdrawnNotifier>>,
    next_id: AtomicU64,
    stopped: AtomicBool,
    /// Bumped by every revoke and by the emergency stop; approvals issued
    /// earlier no longer verify.
    epoch: AtomicU64,
}

/// Cheap to clone; clones share state.
#[derive(Clone)]
pub struct Broker {
    inner: Arc<Inner>,
}

impl Broker {
    /// Creates a broker and loads the stored entries. Entries that make no
    /// sense (unknown capability, remembered allow for a critical capability)
    /// are skipped and reported in the returned warnings.
    pub fn new(
        store: Arc<dyn PolicyStore>,
        audit: Arc<dyn AuditSink>,
        config: Config,
    ) -> (Self, Vec<String>) {
        let mut warnings = Vec::new();
        let mut persistent = Vec::new();
        match store.load() {
            Ok((entries, skipped)) => {
                warnings.extend(skipped);
                for entry in entries {
                    if !entry.mode.persistent() {
                        warnings.push(format!(
                            "Ignored a stored session permission for {}.",
                            entry.capability
                        ));
                    } else if entry.mode.allows() && entry.capability.risk() == Risk::Critical {
                        warnings.push(format!(
                            "Ignored a stored permission for {}: such actions are always confirmed.",
                            entry.capability
                        ));
                    } else if entry.scope.validate().is_err() {
                        warnings.push(format!(
                            "Ignored a stored permission for {} with an invalid scope.",
                            entry.capability
                        ));
                    } else {
                        persistent.push(entry);
                    }
                }
            }
            Err(e) => warnings.push(format!(
                "Stored permissions could not be read ({e}); Sky will ask every time this session."
            )),
        }
        let inner = Inner {
            store,
            audit,
            config,
            state: Mutex::new(State {
                persistent,
                ..State::default()
            }),
            notifier: Mutex::new(None),
            withdrawn: Mutex::new(None),
            next_id: AtomicU64::new(1),
            stopped: AtomicBool::new(false),
            epoch: AtomicU64::new(0),
        };
        (
            Self {
                inner: Arc::new(inner),
            },
            warnings,
        )
    }

    /// Sets the function called when a question needs showing. It runs on
    /// the requesting task and must return quickly.
    pub fn set_notifier(&self, notifier: impl Fn(&PendingPrompt) + Send + Sync + 'static) {
        *self
            .inner
            .notifier
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(notifier));
    }

    /// Sets the function called with the id of a question that no longer waits
    /// although nobody answered it: it timed out, its requester went away, or
    /// it was cancelled. Not called for the emergency stop, which withdraws
    /// everything at once. It must return quickly.
    pub fn set_withdrawn_notifier(&self, notifier: impl Fn(u64) + Send + Sync + 'static) {
        *self
            .inner
            .withdrawn
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(notifier));
    }

    /// Removes a question nobody answered and reports it. Returns `false` if
    /// it was not waiting any more.
    fn withdraw(&self, id: u64) -> bool {
        if self.state().pending.remove(&id).is_none() {
            return false;
        }
        let notifier = self
            .inner
            .withdrawn
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(notify) = notifier {
            notify(id);
        }
        true
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.inner.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    // ---- deciding ------------------------------------------------------

    /// What would happen to `request`, without asking or recording anything.
    pub fn evaluate(&self, request: &Request) -> Evaluation {
        if request.validate().is_err() {
            return Evaluation::Deny(Reason::InvalidRequest);
        }
        if self.inner.stopped.load(Ordering::SeqCst) {
            return Evaluation::Deny(Reason::EmergencyStop);
        }
        let state = self.state();
        decide(&state, request).0
    }

    /// Decides `request`, asking the user when needed. Dropping the future
    /// withdraws the question and is recorded as a refusal.
    pub async fn authorize(&self, request: Request) -> Result<Authorization, Denial> {
        let mut unfinished = Unfinished {
            broker: self,
            request: &request,
            finished: false,
        };
        let result = self.authorize_inner(&request).await;
        unfinished.finished = true;
        let reason = match &result {
            Ok(auth) => auth.reason,
            Err(denial) => denial.reason,
        };
        self.record(&request, reason);
        result
    }

    async fn authorize_inner(&self, request: &Request) -> Result<Authorization, Denial> {
        if request.validate().is_err() {
            return Err(Reason::InvalidRequest.into());
        }
        if self.inner.stopped.load(Ordering::SeqCst) {
            return Err(Reason::EmergencyStop.into());
        }
        let wait = if request.change.is_some() {
            self.inner.config.change_timeout
        } else {
            self.inner.config.prompt_timeout
        };
        let (rx, prompt) = {
            let mut state = self.state();
            let (evaluation, pinned) = decide(&state, request);
            match evaluation {
                Evaluation::Allow(reason) => return Ok(self.issue(request, reason)),
                Evaluation::Deny(reason) => return Err(reason.into()),
                Evaluation::Ask => {}
            }
            if state.pending.len() >= self.inner.config.max_pending {
                return Err(Reason::TooManyPrompts.into());
            }
            let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
            let (tx, rx) = oneshot::channel();
            let prompt = PendingPrompt {
                id,
                capability: request.capability,
                scope: sanitize_display(&request.scope.to_string(), 300),
                risk: request.capability.risk(),
                source: sanitize_display(&request.source, MAX_SOURCE_CHARS),
                tainted: request.tainted,
                summary: sanitize_display(&request.summary, MAX_SUMMARY_CHARS),
                recipient: request
                    .recipient
                    .as_deref()
                    .map(|r| sanitize_display(r, MAX_RECIPIENT_CHARS)),
                change: request.change.clone(),
                choices: offered_choices(request, pinned),
                pinned,
                requested_at_ms: now_ms(),
                timeout_secs: wait.as_secs(),
            };
            state.pending.insert(
                id,
                Pending {
                    prompt: prompt.clone(),
                    tx,
                },
            );
            (rx, prompt)
        };
        // Whatever happens from here on, the question does not outlive this
        // future.
        let question = OpenQuestion {
            broker: self,
            id: prompt.id,
        };

        let notifier = self
            .inner
            .notifier
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        match notifier {
            Some(notify) => notify(&prompt),
            None => return Err(Reason::NoPrompter.into()),
        }

        let answer = tokio::time::timeout(wait, rx).await;
        drop(question);
        let choice = match answer {
            Ok(Ok(choice)) => choice,
            Ok(Err(_)) if self.inner.stopped.load(Ordering::SeqCst) => {
                return Err(Reason::EmergencyStop.into())
            }
            Ok(Err(_)) => return Err(Reason::Cancelled.into()),
            Err(_) => return Err(Reason::Timeout.into()),
        };
        // The stop may have been pressed while the answer was in flight.
        if self.inner.stopped.load(Ordering::SeqCst) {
            return Err(Reason::EmergencyStop.into());
        }
        // Held until the approval exists: a task that was set to plan while
        // the question was open must not act on a late yes, and one that is
        // set to plan from now on ends the approval.
        let state = self.state();
        let refusal = request
            .task
            .as_ref()
            .and_then(|id| state.tasks.get(id))
            .and_then(|t| t.refusal(request));
        if let (Some(reason), true) = (refusal, choice.allows()) {
            return Err(reason.into());
        }
        match choice {
            Choice::AllowOnce => Ok(self.issue(request, Reason::UserOnce)),
            Choice::AllowSession => Ok(self.issue(request, Reason::UserSession)),
            Choice::AllowAlways => Ok(self.issue(request, Reason::UserAlways)),
            Choice::Deny => Err(Reason::UserDenied.into()),
            Choice::DenyAlways => Err(Reason::UserDeniedAlways.into()),
        }
    }

    fn issue(&self, request: &Request, reason: Reason) -> Authorization {
        Authorization {
            capability: request.capability,
            scope: request.scope.clone(),
            reason,
            epoch: self.inner.epoch.load(Ordering::SeqCst),
            expires: Instant::now() + self.inner.config.authorization_ttl,
        }
    }

    fn record(&self, request: &Request, reason: Reason) {
        self.inner.audit.record(&AuditEntry {
            at_ms: now_ms(),
            capability: request.capability,
            scope: sanitize_display(&request.scope.to_string(), 300),
            source: sanitize_display(&request.source, MAX_SOURCE_CHARS),
            tainted: request.tainted,
            allowed: reason.allowed(),
            reason,
        });
    }

    // ---- answering -----------------------------------------------------

    /// The questions currently waiting, oldest first.
    pub fn pending(&self) -> Vec<PendingPrompt> {
        let mut prompts: Vec<_> = self
            .state()
            .pending
            .values()
            .map(|p| p.prompt.clone())
            .collect();
        prompts.sort_by_key(|p| p.id);
        prompts
    }

    /// Answers a question. Remembering choices are stored here, so the
    /// requester only sees the final decision. If a permanent choice cannot
    /// be saved, it is kept for this session and the error is returned after
    /// the request has been answered.
    pub fn resolve(&self, id: u64, choice: Choice) -> Result<(), BrokerError> {
        let (prompt, tx) = {
            let mut state = self.state();
            let pending = state.pending.get(&id).ok_or(BrokerError::NoSuchPrompt)?;
            if !pending.prompt.choices.contains(&choice) {
                return Err(BrokerError::ChoiceNotOffered);
            }
            let Pending { prompt, tx } = state.pending.remove(&id).expect("checked above");
            (prompt, tx)
        };
        let remembered = match choice {
            Choice::AllowSession => Some(Mode::AllowSession),
            Choice::AllowAlways => Some(Mode::AllowAlways),
            Choice::DenyAlways => Some(Mode::DenyAlways),
            Choice::AllowOnce | Choice::Deny => None,
        };
        let outcome = match (remembered, prompt.scope.parse::<Scope>()) {
            (Some(mode), Ok(scope)) => self.apply(prompt.capability, scope, mode),
            _ => Ok(()),
        };
        // The requester is told even if saving failed.
        let _ = tx.send(choice);
        outcome
    }

    /// Withdraws a question as if it had timed out. Used when the window
    /// that showed it closes without an answer.
    pub fn cancel_prompt(&self, id: u64) -> bool {
        self.withdraw(id)
    }

    // ---- managing ------------------------------------------------------

    /// Sets the permission for a capability and scope (from settings).
    pub fn set_policy(
        &self,
        capability: Capability,
        scope: Scope,
        mode: Mode,
    ) -> Result<(), BrokerError> {
        scope.validate()?;
        self.apply(capability, scope, mode)
    }

    fn apply(&self, capability: Capability, scope: Scope, mode: Mode) -> Result<(), BrokerError> {
        if mode.allows() && capability.risk() == Risk::Critical {
            return Err(BrokerError::NotRememberable(capability));
        }
        let entry = PolicyEntry {
            capability,
            scope,
            mode,
            created_at: now_ms() / 1000,
        };
        // Write to disk first and without the lock: it may block.
        let mut save_error = None;
        if mode.persistent() {
            if let Err(e) = self.inner.store.save(&entry) {
                save_error = Some(e.to_string());
            }
        } else if let Err(e) = self.inner.store.remove(capability, &entry.scope) {
            // A session grant replaces a stored entry for the same key.
            save_error = Some(e.to_string());
        }
        {
            let mut state = self.state();
            let same = |e: &PolicyEntry| e.capability == capability && e.scope == entry.scope;
            state.persistent.retain(|e| !same(e));
            state.session.retain(|e| !same(e));
            // A permanent choice that could not be saved still applies for
            // this session, so the user is not asked again right away.
            // Refusals are always kept in the persistent list while the
            // process runs: failing closed beats forgetting a deny.
            if mode.persistent() && save_error.is_none() || mode == Mode::DenyAlways {
                state.persistent.push(entry);
            } else {
                let mut session = entry;
                session.mode = if mode.allows() {
                    Mode::AllowSession
                } else {
                    mode
                };
                state.session.push(session);
            }
        }
        if !mode.allows() {
            // Restricting a permission invalidates approvals already issued.
            self.inner.epoch.fetch_add(1, Ordering::SeqCst);
        }
        save_error.map_or(Ok(()), |e| Err(BrokerError::Store(e)))
    }

    /// All entries, narrowest scopes last within a capability.
    pub fn policies(&self) -> Vec<PolicyView> {
        let state = self.state();
        let mut views: Vec<_> = state
            .persistent
            .iter()
            .chain(state.session.iter())
            .map(|e| PolicyView {
                capability: e.capability,
                scope: e.scope.to_string(),
                mode: e.mode,
                risk: e.capability.risk(),
                created_at: e.created_at,
            })
            .collect();
        views.sort_by(|a, b| (a.capability, &a.scope).cmp(&(b.capability, &b.scope)));
        views
    }

    /// Removes the entry for one capability and scope (back to "ask").
    pub fn revoke(&self, capability: Capability, scope: &Scope) -> Result<bool, BrokerError> {
        let stored = self
            .inner
            .store
            .remove(capability, scope)
            .map_err(|e| BrokerError::Store(e.to_string()))?;
        let mut state = self.state();
        let before = state.persistent.len() + state.session.len();
        let keep = |e: &PolicyEntry| !(e.capability == capability && &e.scope == scope);
        state.persistent.retain(keep);
        state.session.retain(keep);
        state.tasks.clear();
        let removed = before != state.persistent.len() + state.session.len();
        drop(state);
        self.inner.epoch.fetch_add(1, Ordering::SeqCst);
        Ok(removed || stored)
    }

    /// Removes every entry of a capability. Returns how many.
    pub fn revoke_capability(&self, capability: Capability) -> Result<usize, BrokerError> {
        self.inner
            .store
            .remove_capability(capability)
            .map_err(|e| BrokerError::Store(e.to_string()))?;
        let mut state = self.state();
        let before = state.persistent.len() + state.session.len();
        state.persistent.retain(|e| e.capability != capability);
        state.session.retain(|e| e.capability != capability);
        state.tasks.clear();
        let removed = before - state.persistent.len() - state.session.len();
        drop(state);
        self.inner.epoch.fetch_add(1, Ordering::SeqCst);
        Ok(removed)
    }

    /// Removes every allow (session and permanent). Refusals and pinned
    /// "always ask" entries stay: revoking must never make Sky less careful.
    pub fn revoke_all_allows(&self) -> Result<usize, BrokerError> {
        let allows: Vec<_> = {
            let state = self.state();
            state
                .persistent
                .iter()
                .filter(|e| e.mode.allows())
                .map(|e| (e.capability, e.scope.clone()))
                .collect()
        };
        for (capability, scope) in &allows {
            self.inner
                .store
                .remove(*capability, scope)
                .map_err(|e| BrokerError::Store(e.to_string()))?;
        }
        let mut state = self.state();
        let before = state.persistent.len() + state.session.len();
        state.persistent.retain(|e| !e.mode.allows());
        state.session.retain(|e| !e.mode.allows());
        let removed = before - state.persistent.len() - state.session.len();
        state.tasks.clear();
        drop(state);
        self.inner.epoch.fetch_add(1, Ordering::SeqCst);
        Ok(removed)
    }

    /// Removes every entry of every kind.
    pub fn reset(&self) -> Result<usize, BrokerError> {
        self.inner
            .store
            .clear()
            .map_err(|e| BrokerError::Store(e.to_string()))?;
        let mut state = self.state();
        let removed = state.persistent.len() + state.session.len();
        state.persistent.clear();
        state.session.clear();
        state.tasks.clear();
        drop(state);
        self.inner.epoch.fetch_add(1, Ordering::SeqCst);
        Ok(removed)
    }

    /// The most recent decisions, newest first.
    pub fn audit(&self, limit: usize) -> Vec<AuditEntry> {
        self.inner.audit.recent(limit)
    }

    /// Deletes the decision log.
    pub fn clear_audit(&self) {
        self.inner.audit.clear();
    }

    // ---- tasks -----------------------------------------------------------

    /// Starts a task. Only a click of the user may lead here, and `grant`'s
    /// folder must come from
    /// [`crate::paths::PathPolicy::resolve_task_folder`]. A grant the task
    /// already has is replaced.
    pub fn begin_task(&self, id: &str, grant: TaskGrant) -> Result<(), BrokerError> {
        if id.trim().is_empty() || id.len() > MAX_TASK_ID {
            return Err(BrokerError::InvalidTask);
        }
        let mut state = self.state();
        // Checked under the lock the stop takes, so none slips in behind it.
        if self.is_stopped() {
            return Err(BrokerError::Stopped);
        }
        if state.tasks.len() >= MAX_TASKS && !state.tasks.contains_key(id) {
            return Err(BrokerError::TooManyTasks);
        }
        if state.tasks.insert(id.to_owned(), grant).is_some() {
            self.inner.epoch.fetch_add(1, Ordering::SeqCst);
        }
        Ok(())
    }

    /// Changes the level of a running task. `false`: there is none.
    pub fn set_task_level(&self, id: &str, level: Level) -> bool {
        self.change_task(id, |grant| grant.level = level)
    }

    /// Changes who receives what the task reads, after the user agreed.
    /// `false`: there is no such task.
    pub fn set_task_recipient(&self, id: &str, recipient: Option<String>) -> bool {
        self.change_task(id, |grant| grant.recipient = recipient)
    }

    fn change_task(&self, id: &str, change: impl FnOnce(&mut TaskGrant)) -> bool {
        let mut state = self.state();
        let Some(grant) = state.tasks.get_mut(id) else {
            return false;
        };
        change(grant);
        // An approval given at the old level must not start anything now.
        self.inner.epoch.fetch_add(1, Ordering::SeqCst);
        true
    }

    pub fn task(&self, id: &str) -> Option<TaskGrant> {
        self.state().tasks.get(id).cloned()
    }

    /// Ends a task. `false`: there was none.
    pub fn end_task(&self, id: &str) -> bool {
        let ended = self.state().tasks.remove(id).is_some();
        if ended {
            self.inner.epoch.fetch_add(1, Ordering::SeqCst);
        }
        ended
    }

    // ---- emergency stop --------------------------------------------------

    /// Refuses everything until [`Broker::resume`]: waiting questions are
    /// withdrawn, session allows are dropped and issued approvals stop
    /// verifying. Permanent entries are kept.
    pub fn emergency_stop(&self) {
        self.inner.stopped.store(true, Ordering::SeqCst);
        self.inner.epoch.fetch_add(1, Ordering::SeqCst);
        let mut state = self.state();
        state.session.retain(|e| !e.mode.allows());
        // Dropping the senders wakes the waiting requests with a refusal.
        state.pending.clear();
        state.tasks.clear();
    }

    /// Ends the emergency stop. Only the user may call this.
    pub fn resume(&self) {
        self.inner.stopped.store(false, Ordering::SeqCst);
    }

    pub fn is_stopped(&self) -> bool {
        self.inner.stopped.load(Ordering::SeqCst)
    }
}

/// Withdraws a question when the future that asked it ends without an answer.
struct OpenQuestion<'a> {
    broker: &'a Broker,
    id: u64,
}

impl Drop for OpenQuestion<'_> {
    fn drop(&mut self) {
        self.broker.withdraw(self.id);
    }
}

/// Records a request whose future was dropped before it was decided, so the
/// log has an entry for every request.
struct Unfinished<'a> {
    broker: &'a Broker,
    request: &'a Request,
    finished: bool,
}

impl Drop for Unfinished<'_> {
    fn drop(&mut self) {
        if !self.finished {
            let reason = if self.broker.is_stopped() {
                Reason::EmergencyStop
            } else {
                Reason::Cancelled
            };
            self.broker.record(self.request, reason);
        }
    }
}

/// Applies the rules to the stored entries. Returns the evaluation and
/// whether a pinned "always ask" entry was responsible.
fn decide(state: &State, request: &Request) -> (Evaluation, bool) {
    let best = state
        .persistent
        .iter()
        .chain(state.session.iter())
        .filter(|e| e.capability == request.capability && e.scope.covers(&request.scope))
        .max_by_key(|e| (e.scope.specificity(), e.mode.strictness()));
    let risk = request.capability.risk();
    let mode = best.map(|e| e.mode);
    let task = request.task.as_ref().and_then(|id| state.tasks.get(id));
    if mode != Some(Mode::DenyAlways) {
        if let Some(reason) = task.and_then(|t| t.refusal(request)) {
            return (Evaluation::Deny(reason), false);
        }
    }
    if !matches!(mode, Some(Mode::DenyAlways | Mode::AskAlways)) {
        if let Some(evaluation) = task.and_then(|t| t.answer(request)) {
            return (evaluation, false);
        }
    }
    match mode {
        Some(Mode::DenyAlways) => (Evaluation::Deny(Reason::PolicyDeny), false),
        Some(Mode::AskAlways) => (Evaluation::Ask, true),
        Some(mode @ (Mode::AllowSession | Mode::AllowAlways)) => {
            let remembered_ok = risk < Risk::Critical
                && request.recipient.is_none()
                && request.change.is_none()
                && !(request.tainted && risk >= Risk::High);
            if remembered_ok {
                let reason = if mode == Mode::AllowAlways {
                    Reason::GrantAlways
                } else {
                    Reason::GrantSession
                };
                (Evaluation::Allow(reason), false)
            } else {
                (Evaluation::Ask, false)
            }
        }
        None => (Evaluation::Ask, false),
    }
}

fn offered_choices(request: &Request, pinned: bool) -> Vec<Choice> {
    let risk = request.capability.risk();
    let may_remember = risk < Risk::Critical
        && !pinned
        && request.recipient.is_none()
        && request.change.is_none()
        && !(request.tainted && risk >= Risk::Medium);
    Choice::ALL
        .into_iter()
        .filter(|c| may_remember || !matches!(c, Choice::AllowSession | Choice::AllowAlways))
        .collect()
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod task_tests;
