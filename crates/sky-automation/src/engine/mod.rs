//! The engine: runs plans step by step through permission checks, previews,
//! focus guards, limits, verification and undo.
//!
//! Lifecycle of one step:
//!
//! 1. Stop signal, step limit, run time and repeat checks.
//! 2. Structural validation and the mode ceiling.
//! 3. Operating-system permission preflight.
//! 4. Target resolution (read-only, gated) and the preview event.
//! 5. Dry run: stop here and record the step as planned.
//! 6. Permission gate for the action's capability.
//! 7. Focus guard and pointer watchdog, re-checked immediately before acting.
//! 8. Authorisation re-verified, then the backend call.
//! 9. Undo record, settle delay, verification of the expected effects.
//!
//! Runs are synchronous; call [`Engine::run`] from a blocking thread. Only
//! one run is active at a time.

mod exec;
mod resolve;
mod verify;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::action::{Action, Capability, Mode, Step};
use crate::backend::{Backend, Ctx, InputBackend, OcrWord, PermissionState, TreeLimits};
use crate::cancel::{Cancellation, KillSwitch, StopAction};
use crate::error::{AutomationError, LimitKind, Result};
use crate::geometry::{Monitor, Point, Rect};
use crate::image::CapturedImage;
use crate::model::{Element, WindowInfo};
use crate::policy::{permission_id, Authorization, DenyAll, Facts, GateRequest, PermissionGate};
use crate::preview::Preview;

pub use verify::VerificationResult;

/// Run limits.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Limits {
    pub max_steps: usize,
    pub run_timeout: Duration,
    /// Time for one step after it was authorised (resolution, action and
    /// verification each get this budget).
    pub step_timeout: Duration,
    /// The same mutating action may run at most this many times in a row.
    pub max_repeats: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_steps: 50,
            run_timeout: Duration::from_secs(300),
            step_timeout: Duration::from_secs(30),
            max_repeats: 3,
        }
    }
}

/// Engine settings. Defaults are the safe choice.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineConfig {
    pub mode: Mode,
    pub dry_run: bool,
    pub limits: Limits,
    /// Refuse to run unless a stop source armed the kill switch.
    pub require_armed_stop: bool,
    /// Allow keyboard and pointer input without a focus guard.
    pub allow_unguarded_input: bool,
    /// Process ids whose windows are Sky's own and never targeted.
    pub own_pids: Vec<u32>,
    pub verify_timeout: Duration,
    pub verify_poll: Duration,
    /// Pause after an action before verification starts.
    pub settle: Duration,
    /// Duration of visible pointer movement; zero jumps.
    pub pointer_move: Duration,
    /// Pixels the pointer may drift before user activity is assumed.
    pub pointer_tolerance: u32,
    pub drag_steps: u32,
    pub tree_limits: TreeLimits,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            mode: Mode::Guide,
            dry_run: false,
            limits: Limits::default(),
            require_armed_stop: true,
            allow_unguarded_input: false,
            own_pids: vec![std::process::id()],
            verify_timeout: Duration::from_secs(2),
            verify_poll: Duration::from_millis(100),
            settle: Duration::from_millis(50),
            pointer_move: Duration::from_millis(120),
            pointer_tolerance: 3,
            drag_steps: 12,
            tree_limits: TreeLimits::default(),
        }
    }
}

/// Excludes windows from listing, targeting and capture (password
/// managers, private browsing, user rules). Implemented in the app over the
/// screen privacy rules of `sky-permissions`.
pub trait WindowFilter: Send + Sync {
    /// A reason if the window must not be read, targeted or captured.
    fn exclusion(&self, window: &WindowInfo) -> Option<String>;
}

/// What a finished step produced.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind", content = "data")]
pub enum Outcome {
    None,
    Monitors(Vec<Monitor>),
    Windows(Vec<WindowInfo>),
    Tree(Element),
    Elements(Vec<Element>),
    Region(Rect),
    Image(CapturedImage),
    Ocr {
        image: CapturedImage,
        words: Vec<OcrWord>,
    },
    /// Clipboard text. Untrusted data.
    Clipboard(Option<String>),
    Launched {
        pid: u32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StepStatus {
    /// Dry run: resolved and previewed, not executed.
    Planned,
    Done,
    Failed,
    Denied,
    /// Not reached because an earlier step stopped the run.
    Skipped,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StepReport {
    pub index: usize,
    pub preview: Preview,
    pub status: StepStatus,
    pub outcome: Option<Outcome>,
    pub error: Option<AutomationError>,
    pub verification: Vec<VerificationResult>,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RunStatus {
    Completed,
    /// Dry run finished.
    Planned,
    Failed,
    Cancelled,
}

/// The inverse of a completed step.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoEntry {
    pub step: usize,
    pub description: String,
    pub inverse: Step,
}

/// Inverses of completed reversible steps, in execution order.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Journal {
    pub entries: Vec<UndoEntry>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunReport {
    pub run_id: u64,
    pub status: RunStatus,
    pub steps: Vec<StepReport>,
    /// The error that ended the run, if any.
    pub error: Option<AutomationError>,
    pub journal: Journal,
    pub duration_ms: u64,
}

/// Events for the UI and the audit log, in order.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase", tag = "event")]
pub enum RunEvent {
    RunStarted {
        run_id: u64,
        steps: usize,
        mode: Mode,
        dry_run: bool,
        rollback: bool,
    },
    /// Shown before the step's permission request and execution.
    StepPreview { run_id: u64, preview: Preview },
    StepFinished {
        run_id: u64,
        step: usize,
        status: StepStatus,
        error: Option<AutomationError>,
    },
    /// Held keys and buttons were released.
    InputReleased { run_id: u64 },
    RunFinished {
        run_id: u64,
        status: RunStatus,
        error: Option<AutomationError>,
    },
}

pub trait RunObserver: Send + Sync {
    fn on_event(&self, event: &RunEvent);
}

/// Per-run options.
#[derive(Debug, Clone, Default)]
pub struct RunOptions {
    /// Aborts only this run (the kill switch aborts all).
    pub abort: KillSwitch,
    /// Untrusted content influenced the plan; passed to the gate.
    pub tainted: bool,
}

pub struct Engine {
    backend: Backend,
    gate: Arc<dyn PermissionGate>,
    kill: KillSwitch,
    config: EngineConfig,
    observers: Vec<Arc<dyn RunObserver>>,
    filter: Option<Arc<dyn WindowFilter>>,
    running: AtomicBool,
    next_run: AtomicU64,
}

/// State of the active run.
pub(crate) struct RunState {
    run_id: u64,
    cancel: Cancellation,
    deadline: Instant,
    tainted: bool,
    rollback: bool,
    last_action: Option<String>,
    repeats: usize,
    /// Where the engine last put the pointer.
    last_pointer: Option<Point>,
    input_used: bool,
    journal: Journal,
    current_step: usize,
}

/// Grants for one step, keyed by capability.
pub(crate) struct Grants {
    step: usize,
    map: BTreeMap<Capability, Box<dyn Authorization>>,
}

struct RunningGuard<'a>(&'a AtomicBool);

impl Drop for RunningGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// Lets go of held keys and buttons when the run does not get to do it
/// itself: on a stop from another thread while the run is blocked, in the
/// panic hook of a build that aborts (the operating system keeps synthetic
/// keys pressed after the process is gone), and while unwinding.
struct HeldInput {
    input: Arc<dyn InputBackend>,
    _on_stop: StopAction,
}

impl HeldInput {
    fn new(kill: &KillSwitch, input: Arc<dyn InputBackend>) -> Self {
        let on_stop = input.clone();
        Self {
            input,
            _on_stop: kill.on_stop(move || on_stop.release_all()),
        }
    }
}

impl Drop for HeldInput {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.input.release_all();
        }
    }
}

impl Engine {
    /// An engine that denies everything until a gate is set.
    pub fn new(backend: Backend, kill: KillSwitch, config: EngineConfig) -> Self {
        Self {
            backend,
            gate: Arc::new(DenyAll),
            kill,
            config,
            observers: Vec::new(),
            filter: None,
            running: AtomicBool::new(false),
            next_run: AtomicU64::new(1),
        }
    }

    pub fn with_gate(mut self, gate: Arc<dyn PermissionGate>) -> Self {
        self.gate = gate;
        self
    }

    pub fn with_observer(mut self, o: Arc<dyn RunObserver>) -> Self {
        self.observers.push(o);
        self
    }

    pub fn with_filter(mut self, f: Arc<dyn WindowFilter>) -> Self {
        self.filter = Some(f);
        self
    }

    pub fn config(&self) -> &EngineConfig {
        &self.config
    }

    pub fn backend(&self) -> &Backend {
        &self.backend
    }

    pub fn kill_switch(&self) -> &KillSwitch {
        &self.kill
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    /// Runs a plan.
    pub fn run(&self, steps: &[Step], opts: RunOptions) -> RunReport {
        self.run_inner(steps, opts, false)
    }

    /// Undoes the reversible steps of an earlier run, newest first. Every
    /// inverse step goes through the same checks as a normal step.
    pub fn rollback(&self, journal: &Journal, opts: RunOptions) -> RunReport {
        let steps: Vec<Step> = journal
            .entries
            .iter()
            .rev()
            .map(|e| e.inverse.clone())
            .collect();
        self.run_inner(&steps, opts, true)
    }

    fn emit(&self, e: RunEvent) {
        for o in &self.observers {
            o.on_event(&e);
        }
    }

    fn run_inner(&self, steps: &[Step], opts: RunOptions, rollback: bool) -> RunReport {
        let started = Instant::now();
        let run_id = self.next_run.fetch_add(1, Ordering::SeqCst);
        let dry = self.config.dry_run;
        let early = |error: AutomationError| RunReport {
            run_id,
            status: if matches!(error, AutomationError::Cancelled(_)) {
                RunStatus::Cancelled
            } else {
                RunStatus::Failed
            },
            steps: Vec::new(),
            error: Some(error),
            journal: Journal::default(),
            duration_ms: 0,
        };

        if self
            .running
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return early(AutomationError::Busy);
        }
        let _guard = RunningGuard(&self.running);

        if !dry && self.config.require_armed_stop && !self.kill.is_armed() {
            return early(AutomationError::NotArmed);
        }
        // Before the check, so that a stop is either seen here or releases.
        let _held = match &self.backend.input {
            Some(input) if !dry => Some(HeldInput::new(&self.kill, input.clone())),
            _ => None,
        };
        if self.kill.is_triggered() {
            return early(AutomationError::Cancelled(
                self.kill
                    .reason()
                    .unwrap_or_else(|| "emergency stop".into()),
            ));
        }
        if steps.len() > self.config.limits.max_steps {
            return early(AutomationError::Limit {
                kind: LimitKind::Steps,
                detail: format!(
                    "plan has {} steps, the limit is {}",
                    steps.len(),
                    self.config.limits.max_steps
                ),
            });
        }

        self.emit(RunEvent::RunStarted {
            run_id,
            steps: steps.len(),
            mode: self.config.mode,
            dry_run: dry,
            rollback,
        });

        let mut st = RunState {
            run_id,
            cancel: Cancellation::new(self.kill.clone(), opts.abort),
            deadline: started + self.config.limits.run_timeout,
            tainted: opts.tainted,
            rollback,
            last_action: None,
            repeats: 0,
            last_pointer: None,
            input_used: false,
            journal: Journal::default(),
            current_step: 0,
        };

        let mut reports = Vec::with_capacity(steps.len());
        let mut run_error: Option<AutomationError> = None;
        for (index, step) in steps.iter().enumerate() {
            if run_error.is_some() {
                reports.push(StepReport {
                    index,
                    preview: Preview::new(index, &step.action, dry),
                    status: StepStatus::Skipped,
                    outcome: None,
                    error: None,
                    verification: Vec::new(),
                    duration_ms: 0,
                });
                continue;
            }
            st.current_step = index;
            let report = self.run_step(&mut st, index, step);
            self.emit(RunEvent::StepFinished {
                run_id,
                step: index,
                status: report.status,
                error: report.error.clone(),
            });
            if let Some(e) = &report.error {
                // A dry run keeps planning after ordinary errors so that the
                // user sees every problem at once.
                if !dry || e.is_fatal() {
                    run_error = Some(e.clone());
                }
            }
            reports.push(report);
        }

        if st.input_used {
            if let Some(input) = &self.backend.input {
                input.release_all();
                self.emit(RunEvent::InputReleased { run_id });
            }
        }

        let status = match &run_error {
            Some(AutomationError::Cancelled(_)) => RunStatus::Cancelled,
            Some(_) => RunStatus::Failed,
            None if dry => RunStatus::Planned,
            None => RunStatus::Completed,
        };
        self.emit(RunEvent::RunFinished {
            run_id,
            status,
            error: run_error.clone(),
        });
        RunReport {
            run_id,
            status,
            steps: reports,
            error: run_error,
            journal: st.journal,
            duration_ms: started.elapsed().as_millis() as u64,
        }
    }

    fn run_step(&self, st: &mut RunState, index: usize, step: &Step) -> StepReport {
        let started = Instant::now();
        let mut preview = Preview::new(index, &step.action, self.config.dry_run);
        if let Some(n) = &step.note {
            preview
                .details
                .push(format!("Reason: {}", crate::preview::excerpt(n)));
        }
        let mut grants = Grants {
            step: index,
            map: BTreeMap::new(),
        };
        let mut verification = Vec::new();
        let result = self.step_inner(st, step, &mut preview, &mut grants, &mut verification);
        let (status, outcome, error) = match result {
            Ok(Some(outcome)) => (StepStatus::Done, Some(outcome), None),
            Ok(None) => (StepStatus::Planned, None, None),
            Err(e @ AutomationError::Denied(_)) => (StepStatus::Denied, None, Some(e)),
            Err(e) => (StepStatus::Failed, None, Some(e)),
        };
        if error.is_some() && step.action.is_mutating() {
            if let Some(input) = &self.backend.input {
                if st.input_used {
                    input.release_all();
                    self.emit(RunEvent::InputReleased { run_id: st.run_id });
                }
            }
        }
        StepReport {
            index,
            preview,
            status,
            outcome,
            error,
            verification,
            duration_ms: started.elapsed().as_millis() as u64,
        }
    }

    /// `Ok(None)` means planned (dry run).
    fn step_inner(
        &self,
        st: &mut RunState,
        step: &Step,
        preview: &mut Preview,
        grants: &mut Grants,
        verification: &mut Vec<VerificationResult>,
    ) -> Result<Option<Outcome>> {
        let action = &step.action;
        let dry = self.config.dry_run;

        // 1. Stop signal, run time, repeats.
        st.cancel.check()?;
        if Instant::now() >= st.deadline {
            return Err(AutomationError::Limit {
                kind: LimitKind::RunTime,
                detail: "run time limit reached".into(),
            });
        }
        if action.is_mutating() && !dry {
            let key = serde_json::to_string(action).unwrap_or_default();
            if st.last_action.as_deref() == Some(key.as_str()) {
                st.repeats += 1;
            } else {
                st.repeats = 1;
                st.last_action = Some(key);
            }
            if st.repeats > self.config.limits.max_repeats {
                return Err(AutomationError::Limit {
                    kind: LimitKind::RepeatedAction,
                    detail: format!(
                        "the same action ran {} times in a row",
                        self.config.limits.max_repeats
                    ),
                });
            }
        }

        // 2. Validation and mode ceiling.
        action.validate().map_err(AutomationError::Invalid)?;
        let required = action.required_mode();
        if required > self.config.mode {
            return Err(AutomationError::ModeForbids {
                action: action.name().into(),
                required,
                current: self.config.mode,
            });
        }

        // 3. Operating-system permission preflight.
        if let Some(cap) = action.capability() {
            self.os_preflight(cap)?;
        }

        // 4.–9.
        exec::execute(self, st, step, preview, grants, verification)
    }

    fn os_preflight(&self, cap: Capability) -> Result<()> {
        let Some(probe) = &self.backend.permissions else {
            return Ok(());
        };
        for perm in probe.required_for(cap) {
            let status = probe.status(perm);
            if status.state == PermissionState::Denied {
                return Err(AutomationError::MissingOsPermission(status.how_to_grant));
            }
        }
        Ok(())
    }

    /// Asks the gate for `cap` once per step and returns a context for the
    /// backend call, verifying the authorisation right before use.
    pub(crate) fn ctx(
        &self,
        st: &RunState,
        grants: &mut Grants,
        req: GateParams<'_>,
        deadline: Instant,
    ) -> Result<Ctx> {
        let cap = req.capability;
        if !grants.map.contains_key(&cap) {
            self.os_preflight(cap)?;
            let request = GateRequest {
                run_id: st.run_id,
                step: grants.step,
                capability: cap,
                permission: permission_id(req.action, cap, req.app.as_deref()),
                app: req.app,
                source: "automation",
                tainted: st.tainted,
                summary: req.summary,
                preview: req.preview.cloned(),
                facts: Facts {
                    dry_run: self.config.dry_run,
                    mode: Some(self.config.mode),
                    rollback: st.rollback,
                    ..req.facts
                },
            };
            let auth = self
                .gate
                .authorize(&request, &st.cancel)
                .map_err(|d| AutomationError::Denied(d.0))?;
            grants.map.insert(cap, auth);
        }
        st.cancel.check()?;
        let auth = &grants.map[&cap];
        auth.verify().map_err(|d| AutomationError::Denied(d.0))?;
        Ok(Ctx::new(cap, st.cancel.clone(), deadline.min(st.deadline)))
    }

    pub(crate) fn step_deadline(&self) -> Instant {
        Instant::now() + self.config.limits.step_timeout
    }
}

/// Parameters for a gate request.
pub(crate) struct GateParams<'a> {
    pub capability: Capability,
    pub action: &'a Action,
    pub app: Option<String>,
    pub summary: String,
    pub preview: Option<&'a Preview>,
    pub facts: Facts,
}

impl<'a> GateParams<'a> {
    pub fn read(capability: Capability, action: &'a Action, summary: impl Into<String>) -> Self {
        Self {
            capability,
            action,
            app: None,
            summary: summary.into(),
            preview: None,
            facts: Facts::default(),
        }
    }
}

/// Sleeps in small slices so that the run's stop signal is honoured.
pub(crate) fn interruptible_sleep(st: &RunState, d: Duration) -> Result<()> {
    st.cancel.sleep(d)
}
