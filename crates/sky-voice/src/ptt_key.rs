//! A push-to-talk key as the operating system reports it.
//!
//! Global shortcuts deliver "pressed" and "released". Two things make them unfit to drive a
//! recording directly:
//!
//! * **Key repeat.** While a key is held, X11 sends repeated press events, and without detectable
//!   auto-repeat each one is preceded by a release. Taken literally, a held key would stop and
//!   restart the recording about thirty times a second. [`PttKey`] delays the effect of a release
//!   by a short grace period; a press inside that period cancels it, so a repeat is invisible.
//! * **Slow work.** Starting a recording may load models, which takes seconds. The callbacks run
//!   on one worker thread, in order, so the shortcut handler never blocks and a release can never
//!   overtake the press it belongs to.

use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Release grace period that hides key repeat. Longer than the repeat interval of any normal
/// keyboard setting (the X11 default is 25 ms), short enough not to be felt.
pub const DEFAULT_RELEASE_GRACE: Duration = Duration::from_millis(60);

enum Command {
    Down,
    Up,
}

#[derive(Default)]
struct KeyState {
    /// The key counts as held (a press was seen and no release took effect yet).
    held: bool,
    /// A release is waiting out its grace period.
    release_pending: bool,
    /// Bumped by every press and release; a grace timer only acts if it is still current.
    generation: u64,
}

/// Turns raw press and release events into one `down` and one `up` per physical key stroke.
pub struct PttKey {
    state: Arc<Mutex<KeyState>>,
    commands: Sender<Command>,
    grace: Duration,
}

fn lock(m: &Mutex<KeyState>) -> std::sync::MutexGuard<'_, KeyState> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl PttKey {
    /// `on_down` runs when a stroke starts, `on_up` when it ends. Both run on one worker thread, in
    /// order; the worker ends when the `PttKey` is dropped.
    pub fn new(
        on_down: impl Fn() + Send + 'static,
        on_up: impl Fn() + Send + 'static,
        grace: Duration,
    ) -> Self {
        let (commands, inbox) = channel::<Command>();
        std::thread::spawn(move || {
            for command in inbox {
                match command {
                    Command::Down => on_down(),
                    Command::Up => on_up(),
                }
            }
        });
        Self {
            state: Arc::new(Mutex::new(KeyState::default())),
            commands,
            grace,
        }
    }

    /// The key went down (or repeated while held).
    pub fn press(&self) {
        let mut g = lock(&self.state);
        g.generation += 1;
        g.release_pending = false;
        if !g.held {
            g.held = true;
            // The worker only ends after `self` is gone, so sending cannot fail here.
            let _ = self.commands.send(Command::Down);
        }
    }

    /// The key went up. The stroke ends after the grace period unless a press cancels it.
    pub fn release(&self) {
        let generation = {
            let mut g = lock(&self.state);
            if !g.held {
                return;
            }
            g.generation += 1;
            g.release_pending = true;
            g.generation
        };
        let state = self.state.clone();
        let commands = self.commands.clone();
        let grace = self.grace;
        std::thread::spawn(move || {
            std::thread::sleep(grace);
            let mut g = lock(&state);
            if g.generation == generation && g.release_pending {
                g.held = false;
                g.release_pending = false;
                let _ = commands.send(Command::Up);
            }
        });
    }

    /// Whether a stroke is in progress (a release inside its grace period still counts).
    pub fn is_held(&self) -> bool {
        lock(&self.state).held
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const GRACE: Duration = Duration::from_millis(40);
    const SETTLE: Duration = Duration::from_millis(150);

    fn key() -> (PttKey, Arc<Mutex<Vec<&'static str>>>) {
        let log = Arc::new(Mutex::new(Vec::new()));
        let (d, u) = (log.clone(), log.clone());
        let key = PttKey::new(
            move || d.lock().unwrap().push("down"),
            move || u.lock().unwrap().push("up"),
            GRACE,
        );
        (key, log)
    }

    fn seen(log: &Arc<Mutex<Vec<&'static str>>>) -> Vec<&'static str> {
        log.lock().unwrap().clone()
    }

    #[test]
    fn one_stroke_is_one_down_and_one_up() {
        let (key, log) = key();
        key.press();
        key.release();
        std::thread::sleep(SETTLE);
        assert_eq!(seen(&log), ["down", "up"]);
        assert!(!key.is_held());
    }

    #[test]
    fn repeated_presses_while_held_do_not_restart_anything() {
        let (key, log) = key();
        for _ in 0..10 {
            key.press();
        }
        std::thread::sleep(SETTLE);
        assert_eq!(seen(&log), ["down"]);
        assert!(key.is_held());
    }

    #[test]
    fn x11_style_repeat_release_press_pairs_are_hidden() {
        let (key, log) = key();
        key.press();
        for _ in 0..8 {
            // A repeat arrives as release followed at once by a press.
            key.release();
            std::thread::sleep(Duration::from_millis(5));
            key.press();
            std::thread::sleep(Duration::from_millis(10));
        }
        std::thread::sleep(SETTLE);
        assert_eq!(seen(&log), ["down"], "no stop in the middle of a hold");
        key.release();
        std::thread::sleep(SETTLE);
        assert_eq!(seen(&log), ["down", "up"]);
    }

    #[test]
    fn a_release_without_a_press_is_ignored() {
        let (key, log) = key();
        key.release();
        std::thread::sleep(SETTLE);
        assert!(seen(&log).is_empty());
    }

    #[test]
    fn two_strokes_give_two_pairs_in_order() {
        let (key, log) = key();
        for _ in 0..2 {
            key.press();
            key.release();
            std::thread::sleep(SETTLE);
        }
        assert_eq!(seen(&log), ["down", "up", "down", "up"]);
    }

    #[test]
    fn slow_work_does_not_block_the_caller_and_keeps_the_order() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let calls = Arc::new(AtomicUsize::new(0));
        let (d, u, c) = (log.clone(), log.clone(), calls.clone());
        let key = PttKey::new(
            move || {
                // Loading models.
                std::thread::sleep(Duration::from_millis(200));
                c.fetch_add(1, Ordering::SeqCst);
                d.lock().unwrap().push("down");
            },
            move || u.lock().unwrap().push("up"),
            GRACE,
        );
        let started = std::time::Instant::now();
        key.press();
        key.release();
        assert!(
            started.elapsed() < Duration::from_millis(100),
            "the shortcut handler must not wait for the models"
        );
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(
            seen(&log),
            ["down", "up"],
            "the release comes after the press finished"
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }
}
