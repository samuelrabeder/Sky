//! Emergency stop and per-run abort signals.
//!
//! The [`KillSwitch`] is global and sticky: once triggered, every run stops
//! and no new run starts until the user re-arms it. It is fail-closed: a run
//! refuses to start unless at least one stop source (a global shortcut, the
//! tray item, an input monitor) has registered itself with [`KillSwitch::arm`].

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

#[derive(Default)]
struct State {
    triggered: bool,
    reason: Option<String>,
    sources: BTreeSet<String>,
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

    /// Stops everything. Safe to call from any thread, any number of times;
    /// the first reason is kept.
    pub fn trigger(&self, reason: impl Into<String>) {
        let mut s = self.lock();
        if !s.triggered {
            s.triggered = true;
            s.reason = Some(reason.into());
        }
        self.inner.flag.store(true, Ordering::SeqCst);
        drop(s);
        self.inner.cv.notify_all();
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
