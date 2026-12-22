//! Input is let go on a real X server when Sky is stopped or dies in the middle of an action.
//!
//! These press real mouse buttons, so they only run when `SKY_AUTOMATION_E2E=1` is set, on a
//! disposable display (see `scripts/ci/automation-desktop.sh`). Without it they return at once.
#![cfg(target_os = "linux")]

use std::process::Command;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use sky_automation::action::MouseButton;
use sky_automation::platform::native_backend;
use sky_automation::policy::StaticGate;
use sky_automation::*;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt, KeyButMask};
use x11rb::rust_connection::RustConnection;

/// Set for the copy of this test binary that is meant to die.
const CHILD: &str = "SKY_STOP_X11_CHILD";

static DISPLAY: Mutex<()> = Mutex::new(());

fn enabled() -> Option<MutexGuard<'static, ()>> {
    (std::env::var("SKY_AUTOMATION_E2E").as_deref() == Ok("1"))
        .then(|| DISPLAY.lock().unwrap_or_else(|p| p.into_inner()))
}

/// The left button as the X server sees it, asked over a connection of its own.
fn left_button_down(conn: &RustConnection) -> bool {
    let root = conn.setup().roots[0].root;
    let mask = conn.query_pointer(root).unwrap().reply().unwrap().mask;
    u16::from(mask) & u16::from(KeyButMask::BUTTON1) != 0
}

fn wait_for(limit: Duration, what: impl Fn() -> bool) -> bool {
    let end = Instant::now() + limit;
    while Instant::now() < end {
        if what() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    what()
}

/// An engine and a drag that holds the left button for about ten seconds.
fn slow_drag() -> (Engine, Vec<Step>) {
    let kill = KillSwitch::new();
    kill.arm("test");
    let cfg = EngineConfig {
        mode: Mode::Drive,
        allow_unguarded_input: true,
        pointer_move: Duration::ZERO,
        drag_steps: 600,
        ..EngineConfig::default()
    };
    let engine =
        Engine::new(native_backend(), kill, cfg).with_gate(Arc::new(StaticGate::allow_all()));
    let mut step = Step::new(Action::Drag {
        from: Target::point(100, 700),
        to: Target::point(700, 900),
        button: MouseButton::Left,
    });
    step.focus_guard = FocusGuard::Unguarded;
    (engine, vec![step])
}

#[test]
fn a_stop_from_another_thread_lets_go_of_the_button() {
    let Some(_display) = enabled() else { return };
    let (conn, _) = x11rb::connect(None).unwrap();
    let (engine, steps) = slow_drag();
    let kill = engine.kill_switch().clone();
    let run = std::thread::spawn(move || engine.run(&steps, RunOptions::default()));
    assert!(
        wait_for(Duration::from_secs(5), || left_button_down(&conn)),
        "the drag never started"
    );
    kill.trigger("test");
    assert!(
        !left_button_down(&conn),
        "still held when the stop returned"
    );
    let report = run.join().unwrap();
    assert_eq!(report.status, RunStatus::Cancelled, "{report:#?}");
    assert!(!left_button_down(&conn));
}

/// Stops at many different moments while Shift goes up and down for every letter.
#[test]
fn a_stop_while_typing_leaves_no_key_down() {
    let Some(_display) = enabled() else { return };
    let (conn, _) = x11rb::connect(None).unwrap();
    for round in 0..40u64 {
        let (engine, _) = slow_drag();
        let kill = engine.kill_switch().clone();
        let mut step = Step::new(Action::TypeText {
            text: "ABC".repeat(200),
            target: None,
        });
        step.focus_guard = FocusGuard::Unguarded;
        let run = std::thread::spawn(move || engine.run(&[step], RunOptions::default()));
        std::thread::sleep(Duration::from_micros(20_000 + round * 1_300));
        kill.trigger("test");
        let keys = conn.query_keymap().unwrap().reply().unwrap().keys;
        assert_eq!(keys, [0; 32], "round {round}: a key is down after the stop");
        let report = run.join().unwrap();
        assert_eq!(report.status, RunStatus::Cancelled, "{report:#?}");
        let keys = conn.query_keymap().unwrap().reply().unwrap().keys;
        assert_eq!(keys, [0; 32], "round {round}: a key is down after the run");
    }
}

/// Release builds abort on a panic, so nothing unwinds: only the panic hook can let go.
#[test]
fn a_crash_in_the_middle_of_a_drag_lets_go_of_the_button() {
    let Some(_display) = enabled() else { return };
    let (conn, _) = x11rb::connect(None).unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "child_that_dies_while_dragging", "--nocapture"])
        .env(CHILD, "1")
        .spawn()
        .unwrap();
    let started = wait_for(Duration::from_secs(5), || left_button_down(&conn));
    let status = child.wait().unwrap();
    let held = left_button_down(&conn);
    if held {
        // Do not leave the display in that state for the next test.
        use x11rb::protocol::xtest::ConnectionExt as _;
        let root = conn.setup().roots[0].root;
        conn.xtest_fake_input(5, 1, 0, root, 0, 0, 0)
            .unwrap()
            .check()
            .unwrap();
    }
    assert!(started, "the drag never started");
    assert!(!status.success(), "the child was meant to die");
    assert!(!held, "the button is still held after the crash");
}

#[test]
fn child_that_dies_while_dragging() {
    if std::env::var(CHILD).as_deref() != Ok("1") {
        return;
    }
    let (engine, steps) = slow_drag();
    let kill = engine.kill_switch().clone();
    // What the app installs, followed by what `panic = "abort"` does.
    std::panic::set_hook(Box::new(move |_| {
        kill.trigger("panic");
        std::process::abort();
    }));
    let run = std::thread::spawn(move || engine.run(&steps, RunOptions::default()));
    std::thread::sleep(Duration::from_millis(700));
    assert!(!run.is_finished(), "the drag ended early");
    panic!("crash while the button is held");
}
