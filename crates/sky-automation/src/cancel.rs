//! Emergency stop and per-run abort signals.
//!
//! The [`KillSwitch`] is global and sticky: once triggered, every run stops
//! and no new run starts until the user re-arms it. It is fail-closed: a run
//! refuses to start unless at least one stop source (a global shortcut, the
//! tray item, an input monitor) has registered itself with [`KillSwitch::arm`].
//!
//! Work that must happen on a stop whatever the run is doing (letting go of
//! held keys, telling the permission broker) is registered with
//! [`KillSwitch::on_stop`].

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Longest time [`KillSwitch::trigger`] waits for its stop actions.
const STOP_ACTION_LIMIT: Duration = Duration::from_millis(500);

type Action = Arc<dyn Fn() + Send + Sync>;

thread_local! {
    /// Set on the threads that run stop actions.
    static IN_STOP_ACTION: Cell<bool> = const { Cell::new(false) };
}

#[derive(Default)]
struct State {
    triggered: bool,
    reason: Option<String>,
    sources: BTreeSet<String>,
    actions: BTreeMap<u64, Action>,
    next_action: u64,
}

struct Inner {
    // Mirrors `state.triggered` for lock-free checks in hot loops.
    flag: AtomicBool,
    state: Mutex<State>,
    cv: Condvar,
}

/// A cloneable stop signal. Clones share state.
#[derive(Clone)]
pub struct KillSwitch {
    inner: Arc<Inner>,
}

impl Default for KillSwitch {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for KillSwitch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KillSwitch")
            .field("triggered", &self.is_triggered())
            .finish()
    }
}

impl KillSwitch {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Inner {
                flag: AtomicBool::new(false),
                state: Mutex::new(State::default()),
                cv: Condvar::new(),
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // A panic while holding the lock cannot leave the state inconsistent
        // (every update is a single assignment), so poisoning is ignored.
        self.inner.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Stops everything. Safe to call from any thread, any number of times,
    /// also from a panic hook; the first reason is kept.
    ///
    /// Every call runs the [`on_stop`](Self::on_stop) actions and waits for
    /// them, but never longer than half a second.
    pub fn trigger(&self, reason: impl Into<String>) {
        let mut s = self.lock();
        if !s.triggered {
            s.triggered = true;
            s.reason = Some(reason.into());
        }
        self.inner.flag.store(true, Ordering::SeqCst);
        let actions: Vec<Action> = s.actions.values().cloned().collect();
        drop(s);
        self.inner.cv.notify_all();
        run_stop_actions(actions);
    }

    /// Runs `action` whenever the switch is triggered, until the returned
    /// guard is dropped. Actions must be safe to repeat.
    ///
    /// Each one runs on a thread of its own. The caller of `trigger` may hold
    /// a lock the action needs (a panic hook runs on the thread that
    /// panicked), and that must end in a missed action, not in a hang.
    #[must_use = "the action is removed when the guard is dropped"]
    pub fn on_stop(&self, action: impl Fn() + Send + Sync + 'static) -> StopAction {
        let mut s = self.lock();
        let id = s.next_action;
        s.next_action += 1;
        s.actions.insert(id, Arc::new(action));
        StopAction {
            switch: self.clone(),
            id,
        }
    }

    pub fn is_triggered(&self) -> bool {
        self.inner.flag.load(Ordering::SeqCst)
    }

    pub fn reason(&self) -> Option<String> {
        self.lock().reason.clone()
    }

    /// Clears a triggered stop. Only the user may do this (for example by
    /// starting a new task in the UI); automation code never calls it.
    pub fn reset(&self) {
        let mut s = self.lock();
        s.triggered = false;
        s.reason = None;
        self.inner.flag.store(false, Ordering::SeqCst);
    }

    /// Registers a working stop source such as `"hotkey"` or `"tray"`.
    pub fn arm(&self, source: impl Into<String>) {
        self.lock().sources.insert(source.into());
    }

    /// Removes a stop source, for example when the global shortcut could not
    /// be re-registered.
    pub fn disarm(&self, source: &str) {
        self.lock().sources.remove(source);
    }

    pub fn is_armed(&self) -> bool {
        !self.lock().sources.is_empty()
    }

    pub fn sources(&self) -> Vec<String> {
        self.lock().sources.iter().cloned().collect()
    }

    /// Blocks for up to `timeout`; returns `true` as soon as the switch is
    /// triggered.
    pub fn wait_timeout(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut s = self.lock();
        while !s.triggered {
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            s = match self.inner.cv.wait_timeout(s, deadline - now) {
                Ok((g, _)) => g,
                Err(p) => p.into_inner().0,
            };
        }
        true
    }
}

/// Keeps an [`on_stop`](KillSwitch::on_stop) action registered.
#[derive(Debug)]
pub struct StopAction {
    switch: KillSwitch,
    id: u64,
}

impl StopAction {
    /// Keeps the action for as long as the switch exists.
    pub fn keep(self) {
        std::mem::forget(self);
    }
}

impl Drop for StopAction {
    fn drop(&mut self) {
        let action = self.switch.lock().actions.remove(&self.id);
        // What the closure owns is dropped here, after the lock is gone.
        drop(action);
    }
}

fn run_stop_actions(actions: Vec<Action>) {
    // An action that panics reaches this function again through the panic
    // hook. Stopping there ends the recursion.
    if actions.is_empty() || IN_STOP_ACTION.get() {
        return;
    }
    let (done, finished) = channel();
    let mut running = 0;
    for action in actions {
        let done = done.clone();
        let spawned = std::thread::Builder::new()
            .name("sky-stop".into())
            .spawn(move || {
                IN_STOP_ACTION.set(true);
                action();
                let _ = done.send(());
            });
        running += usize::from(spawned.is_ok());
    }
    drop(done);
    let deadline = Instant::now() + STOP_ACTION_LIMIT;
    for _ in 0..running {
        let left = deadline.saturating_duration_since(Instant::now());
        if finished.recv_timeout(left).is_err() {
            return;
        }
    }
}

/// What a running step checks: the global kill switch plus the run's own
/// abort signal.
#[derive(Clone, Debug)]
pub struct Cancellation {
    global: KillSwitch,
    run: KillSwitch,
}

/// How often interruptible sleeps re-check the run-level signal.
const POLL: Duration = Duration::from_millis(10);

impl Cancellation {
    pub fn new(global: KillSwitch, run: KillSwitch) -> Self {
        Self { global, run }
    }

    pub fn is_cancelled(&self) -> bool {
        self.global.is_triggered() || self.run.is_triggered()
    }

    pub fn reason(&self) -> String {
        self.global
            .reason()
            .or_else(|| self.run.reason())
            .unwrap_or_else(|| "stopped".to_string())
    }

    /// Returns `Err(Cancelled)` if either signal fired.
    pub fn check(&self) -> crate::Result<()> {
        if self.is_cancelled() {
            Err(crate::AutomationError::Cancelled(self.reason()))
        } else {
            Ok(())
        }
    }

    /// Sleeps for `d` unless cancelled first. Returns `Err(Cancelled)` when
    /// interrupted.
    pub fn sleep(&self, d: Duration) -> crate::Result<()> {
        let deadline = Instant::now() + d;
        loop {
            self.check()?;
            let now = Instant::now();
            if now >= deadline {
                return Ok(());
            }
            // Wake immediately on the global switch, poll the run signal.
            self.global.wait_timeout((deadline - now).min(POLL));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    #[test]
    fn trigger_wakes_waiters_and_is_sticky() {
        let k = KillSwitch::new();
        let k2 = k.clone();
        let t = thread::spawn(move || k2.wait_timeout(Duration::from_secs(10)));
        thread::sleep(Duration::from_millis(20));
        k.trigger("hotkey");
        k.trigger("second");
        assert!(t.join().unwrap());
        assert!(k.is_triggered());
        assert_eq!(k.reason().as_deref(), Some("hotkey"));
        k.reset();
        assert!(!k.is_triggered());
        assert!(!k.wait_timeout(Duration::from_millis(5)));
    }

    #[test]
    fn arming_is_fail_closed() {
        let k = KillSwitch::new();
        assert!(!k.is_armed());
        k.arm("hotkey");
        k.arm("tray");
        k.disarm("hotkey");
        assert!(k.is_armed());
        k.disarm("tray");
        assert!(!k.is_armed());
    }

    #[test]
    fn stop_actions_run_on_every_trigger_until_dropped() {
        let k = KillSwitch::new();
        let n = Arc::new(Mutex::new(0));
        let n2 = n.clone();
        let guard = k.on_stop(move || *n2.lock().unwrap() += 1);
        k.trigger("a");
        assert_eq!(*n.lock().unwrap(), 1, "finished before trigger returns");
        k.trigger("b");
        assert_eq!(*n.lock().unwrap(), 2);
        drop(guard);
        k.trigger("c");
        assert_eq!(*n.lock().unwrap(), 2);

        let n2 = n.clone();
        k.on_stop(move || *n2.lock().unwrap() += 1).keep();
        k.trigger("d");
        assert_eq!(*n.lock().unwrap(), 3);
    }

    #[test]
    fn a_stop_action_that_needs_a_lock_of_the_caller_cannot_hang_it() {
        let k = KillSwitch::new();
        let shared = Arc::new(Mutex::new(()));
        let s2 = shared.clone();
        let ran = Arc::new(AtomicBool::new(false));
        let r2 = ran.clone();
        let _blocked = k.on_stop(move || drop(s2.lock()));
        let _free = k.on_stop(move || r2.store(true, Ordering::SeqCst));
        let held = shared.lock().unwrap();
        let started = Instant::now();
        k.trigger("panic");
        assert!(started.elapsed() < Duration::from_secs(3));
        assert!(ran.load(Ordering::SeqCst), "the other action still ran");
        drop(held);
    }

    #[test]
    fn a_stop_action_may_trigger_the_switch_again() {
        let k = KillSwitch::new();
        let n = Arc::new(Mutex::new(0));
        let (k2, n2) = (k.clone(), n.clone());
        let _guard = k.on_stop(move || {
            *n2.lock().unwrap() += 1;
            k2.trigger("again");
        });
        k.trigger("first");
        assert_eq!(*n.lock().unwrap(), 1);
        assert_eq!(k.reason().as_deref(), Some("first"));
    }

    #[test]
    fn cancellation_sleep_is_interruptible() {
        let global = KillSwitch::new();
        let run = KillSwitch::new();
        let c = Cancellation::new(global.clone(), run.clone());
        let started = Instant::now();
        let r2 = run.clone();
        let t = thread::spawn(move || {
            thread::sleep(Duration::from_millis(30));
            r2.trigger("abort");
        });
        let res = c.sleep(Duration::from_secs(5));
        t.join().unwrap();
        assert!(matches!(res, Err(crate::AutomationError::Cancelled(r)) if r == "abort"));
        assert!(started.elapsed() < Duration::from_secs(1));
    }
}
