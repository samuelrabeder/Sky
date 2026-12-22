//! End-to-end tests of the native backend against the Sky Testbed.
//!
//! These inject real keyboard and pointer input, so they only run when
//! `SKY_AUTOMATION_E2E=1` is set, and they are meant for a disposable
//! desktop (see `scripts/ci/automation-desktop.sh`), never a real session.
//! Without the variable every test returns immediately.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::Value;
use sky_automation::action::{ElementTarget, MouseButton};
use sky_automation::geometry::{Point, Rect};
use sky_automation::model::{ElementAction, ElementQuery, Role, WindowSelector};
use sky_automation::platform::native_backend;
use sky_automation::policy::StaticGate;
use sky_automation::*;

static LOCK: Mutex<()> = Mutex::new(());

fn enabled() -> bool {
    std::env::var("SKY_AUTOMATION_E2E").as_deref() == Ok("1")
}

/// Serialises tests: they share one display.
fn serial() -> MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(|p| p.into_inner())
}

fn engine_with(mode: Mode, f: impl FnOnce(&mut EngineConfig)) -> Engine {
    let mut cfg = EngineConfig {
        mode,
        pointer_move: Duration::from_millis(40),
        verify_timeout: Duration::from_secs(5),
        ..EngineConfig::default()
    };
    f(&mut cfg);
    let kill = KillSwitch::new();
    kill.arm("e2e-test");
    Engine::new(native_backend(), kill, cfg).with_gate(Arc::new(StaticGate::allow_all()))
}

fn engine(mode: Mode) -> Engine {
    engine_with(mode, |_| {})
}

fn run(e: &Engine, steps: Vec<Step>) -> RunReport {
    let r = e.run(&steps, RunOptions::default());
    if r.status != RunStatus::Completed && r.status != RunStatus::Planned {
        eprintln!("{r:#?}");
    }
    r
}

/// A running testbed instance.
struct Bed {
    title: String,
    log: PathBuf,
    pid: u32,
}

impl Bed {
    fn sel(&self) -> WindowSelector {
        WindowSelector::title(self.title.clone())
    }

    fn q(&self, role: Role, name: &str) -> ElementQuery {
        ElementQuery::by_name(role, name)
    }

    fn events(&self) -> Vec<Value> {
        std::fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }

    /// Waits until an event satisfies `pred`.
    fn wait_event(&self, what: &str, pred: impl Fn(&Value) -> bool) -> Value {
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(v) = self.events().into_iter().find(|e| pred(e)) {
                return v;
            }
            assert!(
                Instant::now() < until,
                "no {what} event in {:#?}",
                self.events()
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Drop for Bed {
    fn drop(&mut self) {
        // The test process started it; stop it even if a test failed.
        let _ = std::process::Command::new("kill")
            .arg(self.pid.to_string())
            .status();
        let _ = std::fs::remove_file(&self.log);
    }
}

fn testbed_exe() -> &'static str {
    env!("CARGO_BIN_EXE_sky-testbed")
}

fn log_path(title: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "sky-e2e-{}-{}.jsonl",
        title.replace(' ', "-"),
        std::process::id()
    ))
}

/// Launches a testbed through the engine (`OpenApp`) and waits for its
/// window and accessibility tree.
fn launch(e: &Engine, title: &str, pos: Point) -> Bed {
    let log = log_path(title);
    let _ = std::fs::remove_file(&log);
    let sel = WindowSelector::title(title);
    let mut open = Step::new(Action::OpenApp {
        program: testbed_exe().into(),
        args: vec![
            "--log".into(),
            log.display().to_string(),
            "--title".into(),
            title.into(),
            "--pos".into(),
            format!("{},{}", pos.x, pos.y),
        ],
    })
    .expect(Expectation::WindowExists {
        window: sel.clone(),
    })
    .expect(Expectation::ElementExists {
        window: sel,
        query: ElementQuery::by_name(Role::Button, "Increment"),
    });
    open.verify_timeout_ms = Some(15_000);
    let r = run(e, vec![open]);
    assert_eq!(r.status, RunStatus::Completed, "launch failed");
    let Some(Outcome::Launched { pid }) = r.steps[0].outcome else {
        panic!("no pid")
    };
    Bed {
        title: title.into(),
        log,
        pid,
    }
}

fn focus(e: &Engine, bed: &Bed) {
    let r = run(
        e,
        vec![Step::new(Action::FocusWindow { window: bed.sel() })
            .expect(Expectation::WindowFocused { window: bed.sel() })],
    );
    assert_eq!(r.status, RunStatus::Completed);
}

macro_rules! e2e {
    () => {
        if !enabled() {
            eprintln!("skipped: set SKY_AUTOMATION_E2E=1 on a disposable desktop");
            return;
        }
        let _guard = serial();
    };
}

#[test]
fn platform_reports_capabilities() {
    e2e!();
    let b = native_backend();
    assert!(!b.info.features.is_empty());
    assert!(b.windows.is_some() && b.input.is_some() && b.capture.is_some());
}

#[test]
fn open_focus_move_and_close() {
    e2e!();
    let e = engine(Mode::Drive);
    let bed = launch(&e, "Testbed Window", Point::new(60, 80));
    focus(&e, &bed);

    let target = Rect::new(200, 150, 500, 600);
    let r = run(
        &e,
        vec![Step::new(Action::SetWindowBounds {
            window: bed.sel(),
            bounds: target,
        })
        .expect(Expectation::WindowBounds {
            window: bed.sel(),
            bounds: target,
            tolerance: 2,
        })],
    );
    assert_eq!(r.status, RunStatus::Completed);
    // Undo restores the earlier bounds.
    let before = match &r.journal.entries[0].inverse.action {
        Action::SetWindowBounds { bounds, .. } => *bounds,
        other => panic!("unexpected inverse {other:?}"),
    };
    let undo = e.rollback(&r.journal, RunOptions::default());
    assert_eq!(undo.status, RunStatus::Completed, "{undo:#?}");
    let r = run(
        &e,
        vec![
            Step::new(Action::ListWindows).expect(Expectation::WindowBounds {
                window: bed.sel(),
                bounds: before,
                tolerance: 2,
            }),
        ],
    );
    assert_eq!(r.status, RunStatus::Completed);

    let r = run(
        &e,
        vec![Step::new(Action::CloseWindow { window: bed.sel() })
            .expect(Expectation::WindowGone { window: bed.sel() })],
    );
    assert_eq!(r.status, RunStatus::Completed);
}

#[test]
fn quit_app_by_window() {
    e2e!();
    let e = engine(Mode::Drive);
    let bed = launch(&e, "Testbed Quit", Point::new(60, 80));
    let r = run(
        &e,
        vec![Step::new(Action::CloseApp { window: bed.sel() })
            .expect(Expectation::WindowGone { window: bed.sel() })],
    );
    assert_eq!(r.status, RunStatus::Completed);
}

#[test]
fn multi_monitor_move() {
    e2e!();
    let e = engine(Mode::Drive);
    let r = run(&e, vec![Step::new(Action::ListMonitors)]);
    let Some(Outcome::Monitors(mons)) = &r.steps[0].outcome else {
        panic!()
    };
    if mons.len() < 2 {
        eprintln!("only one monitor; multi-monitor part skipped");
        return;
    }
    let right = mons.iter().max_by_key(|m| m.bounds.x).unwrap().clone();
    let bed = launch(&e, "Testbed Monitors", Point::new(40, 60));
    let r = run(
        &e,
        vec![Step::new(Action::MoveWindowToMonitor {
            window: bed.sel(),
            monitor_id: right.id.clone(),
        })],
    );
    assert_eq!(r.status, RunStatus::Completed);
    let r = run(&e, vec![Step::new(Action::ListWindows)]);
    let Some(Outcome::Windows(ws)) = &r.steps[0].outcome else {
        panic!()
    };
    let w = ws.iter().find(|w| w.title == bed.title).unwrap();
    assert!(
        right.bounds.contains(w.bounds.center()),
        "{:?} not on {:?}",
        w.bounds,
        right.bounds
    );
}

#[test]
fn accessibility_actions_in_background_mode() {
    e2e!();
    let e = engine(Mode::Background);
    let launcher = engine(Mode::Drive);
    let bed = launch(&launcher, "Testbed Background", Point::new(60, 80));
    let r = run(
        &e,
        vec![
            Step::new(Action::Element {
                window: bed.sel(),
                query: bed.q(Role::Button, "Increment"),
                action: ElementAction::Invoke,
                value: None,
            })
            .expect(Expectation::ElementExists {
                window: bed.sel(),
                query: bed.q(Role::Text, "Count: 1"),
            }),
            Step::new(Action::Element {
                window: bed.sel(),
                query: bed.q(Role::CheckBox, "Enabled"),
                action: ElementAction::Toggle,
                value: None,
            })
            .expect(Expectation::ElementChecked {
                window: bed.sel(),
                query: bed.q(Role::CheckBox, "Enabled"),
                checked: true,
            }),
        ],
    );
    assert_eq!(r.status, RunStatus::Completed);
    bed.wait_event("click", |v| v["event"] == "click" && v["count"] == 1);
    bed.wait_event("toggle", |v| v["event"] == "toggle" && v["checked"] == true);
    // No pointer or key input reached the window.
    assert!(!bed
        .events()
        .iter()
        .any(|v| v["event"] == "button" || v["event"] == "key"));

    // Protected fields: never read, never written.
    let r = run(
        &e,
        vec![Step::new(Action::Element {
            window: bed.sel(),
            query: bed.q(Role::TextInput, "Secret"),
            action: ElementAction::SetValue,
            value: Some("x".into()),
        })],
    );
    assert_eq!(r.error, Some(AutomationError::SecureField));
    let r = run(
        &e,
        vec![Step::new(Action::InspectWindow {
            window: bed.sel(),
            max_depth: None,
        })],
    );
    let Some(Outcome::Tree(t)) = &r.steps[0].outcome else {
        panic!()
    };
    let secret = t
        .iter()
        .find(|x| x.name.as_deref() == Some("Secret") && x.role == Role::TextInput)
        .unwrap();
    assert!(secret.state.secure && secret.value.is_none());
    let controls = t.visible_controls();
    assert!(controls
        .iter()
        .any(|c| c.name.as_deref() == Some("Increment")));
}

#[test]
fn keyboard_and_pointer_input() {
    e2e!();
    let e = engine(Mode::Drive);
    let bed = launch(&e, "Testbed Input", Point::new(60, 80));
    focus(&e, &bed);
    let name = ElementTarget {
        window: bed.sel(),
        query: bed.q(Role::TextInput, "Name"),
    };
    let text = "Hallo Welt äöü € 42";
    let r = run(
        &e,
        vec![
            Step::new(Action::Click {
                target: Target::Element {
                    window: bed.sel(),
                    query: bed.q(Role::Button, "Increment"),
                },
                button: MouseButton::Left,
                count: 1,
            })
            .expect(Expectation::ElementExists {
                window: bed.sel(),
                query: bed.q(Role::Text, "Count: 1"),
            }),
            Step::new(Action::TypeText {
                text: text.into(),
                target: Some(name.clone()),
            })
            .expect(Expectation::ElementValue {
                window: bed.sel(),
                query: bed.q(Role::TextInput, "Name"),
                value: text.into(),
            }),
            // Leave the text field, then press a function key.
            Step::new(Action::PressKey {
                chord: "escape".parse().unwrap(),
            })
            .guard(bed.sel()),
            Step::new(Action::PressKey {
                chord: "F5".parse().unwrap(),
            })
            .guard(bed.sel()),
            Step::new(Action::Scroll {
                target: Some(Target::Element {
                    window: bed.sel(),
                    query: bed.q(Role::Text, "Row 2"),
                }),
                dx: 0,
                dy: 5,
            }),
            Step::new(Action::Drag {
                from: Target::Element {
                    window: bed.sel(),
                    query: bed.q(Role::Text, "Drag me"),
                },
                to: Target::Element {
                    window: bed.sel(),
                    query: ElementQuery {
                        name_contains: Some("Drop here".into()),
                        ..Default::default()
                    },
                },
                button: MouseButton::Left,
            }),
        ],
    );
    if r.status != RunStatus::Completed {
        // What the application actually received helps to tell input problems from read-back ones.
        eprintln!(
            "testbed log:\n{}",
            std::fs::read_to_string(&bed.log).unwrap_or_default()
        );
    }
    assert_eq!(r.status, RunStatus::Completed);
    bed.wait_event("click", |v| v["event"] == "click");
    bed.wait_event("text", |v| v["event"] == "text" && v["value"] == text);
    bed.wait_event("F5", |v| v["event"] == "key" && v["key"] == "F5");
    bed.wait_event("scroll", |v| {
        v["event"] == "scroll" && v["offset"].as_i64().unwrap_or(0) > 0
    });
    bed.wait_event("drop", |v| v["event"] == "drop");
}

#[test]
fn window_relative_clicks_land_on_the_right_pixel() {
    e2e!();
    let e = engine(Mode::Drive);
    let bed = launch(&e, "Testbed Canvas", Point::new(60, 80));
    focus(&e, &bed);
    let r = run(
        &e,
        vec![Step::new(Action::InspectWindow {
            window: bed.sel(),
            max_depth: None,
        })],
    );
    let Some(Outcome::Tree(t)) = &r.steps[0].outcome else {
        panic!()
    };
    let win = t.bounds.unwrap();
    // The canvas is the last element; click 30,20 inside it.
    let canvas = t
        .iter()
        .filter(|x| x.bounds.is_some_and(|b| b.width == 200 && b.height == 60))
        .last()
        .and_then(|x| x.bounds)
        .expect("canvas in tree");
    let r = run(
        &e,
        vec![Step::new(Action::Click {
            target: Target::WindowRelative {
                window: bed.sel(),
                x: canvas.x - win.x + 30,
                y: canvas.y - win.y + 20,
            },
            button: MouseButton::Left,
            count: 1,
        })],
    );
    assert_eq!(r.status, RunStatus::Completed);
    let v = bed.wait_event("canvas", |v| v["event"] == "canvas");
    assert!((v["x"].as_i64().unwrap() - 30).abs() <= 1, "{v}");
    assert!((v["y"].as_i64().unwrap() - 20).abs() <= 1, "{v}");
}

#[test]
fn focus_guard_blocks_typing_into_the_wrong_window() {
    e2e!();
    let e = engine(Mode::Drive);
    let a = launch(&e, "Testbed A", Point::new(40, 60));
    let b = launch(&e, "Testbed B", Point::new(820, 60));
    focus(&e, &b);
    let r = run(
        &e,
        vec![Step::new(Action::TypeText {
            text: "should not arrive".into(),
            target: None,
        })
        .guard(a.sel())],
    );
    assert!(matches!(
        r.error,
        Some(AutomationError::FocusMismatch { .. })
    ));
    std::thread::sleep(Duration::from_millis(300));
    assert!(!a
        .events()
        .iter()
        .chain(b.events().iter())
        .any(|v| v["event"] == "text"));
}

#[test]
fn emergency_stop_mid_drag_releases_the_button() {
    e2e!();
    let e = engine_with(Mode::Drive, |c| c.drag_steps = 400);
    let bed = launch(&e, "Testbed Stop", Point::new(60, 80));
    focus(&e, &bed);
    let kill = e.kill_switch().clone();
    let t = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(700));
        kill.trigger("emergency stop (test)");
    });
    let started = Instant::now();
    let r = e.run(
        &[Step::new(Action::Drag {
            from: Target::Element {
                window: bed.sel(),
                query: bed.q(Role::Text, "Drag me"),
            },
            to: Target::WindowRelative {
                window: bed.sel(),
                x: 400,
                y: 500,
            },
            button: MouseButton::Left,
        })],
        RunOptions::default(),
    );
    t.join().unwrap();
    assert_eq!(r.status, RunStatus::Cancelled, "{r:#?}");
    assert!(started.elapsed() < Duration::from_secs(4));
    // The testbed saw the button go down and then up again.
    bed.wait_event("press", |v| v["event"] == "button" && v["pressed"] == true);
    bed.wait_event("release", |v| {
        v["event"] == "button" && v["pressed"] == false
    });
    assert!(!bed.events().iter().any(|v| v["event"] == "drop"));
}

#[test]
fn user_pointer_movement_stops_the_run() {
    e2e!();
    let e = engine_with(Mode::Drive, |c| {
        c.pointer_move = Duration::from_millis(1500)
    });
    let bed = launch(&e, "Testbed User", Point::new(60, 80));
    focus(&e, &bed);
    // A second engine plays the user moving the mouse.
    let user = engine_with(Mode::Drive, |c| {
        c.allow_unguarded_input = true;
        c.pointer_move = Duration::ZERO;
    });
    let t = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(500));
        user.run(
            &[Step::new(Action::MoveMouse {
                to: Target::point(5, 5),
            })
            .unguarded()],
            RunOptions::default(),
        )
    });
    let r = e.run(
        &[Step::new(Action::Click {
            target: Target::WindowRelative {
                window: bed.sel(),
                x: 400,
                y: 500,
            },
            button: MouseButton::Left,
            count: 1,
        })],
        RunOptions::default(),
    );
    assert_eq!(t.join().unwrap().status, RunStatus::Completed);
    assert_eq!(r.error, Some(AutomationError::UserInterference), "{r:#?}");
    assert!(!bed.events().iter().any(|v| v["event"] == "button"));
}

#[test]
fn capture_ocr_and_change_detection() {
    e2e!();
    let e = engine(Mode::Drive);
    if e.backend().ocr.is_none() {
        eprintln!("tesseract not installed; OCR part skipped");
    }
    let bed = launch(&e, "Testbed Capture", Point::new(60, 80));
    focus(&e, &bed);
    let r = run(
        &e,
        vec![Step::new(Action::Capture {
            region: RegionSpec::Window { window: bed.sel() },
        })],
    );
    let Some(Outcome::Image(img)) = &r.steps[0].outcome else {
        panic!()
    };
    assert!(img.width >= 400 && img.height >= 400);
    let distinct: std::collections::BTreeSet<_> = img
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| (p[0], p[1], p[2]))
        .collect();
    assert!(distinct.len() > 10, "capture looks blank");
    assert!(!img.to_png().unwrap().is_empty());

    let count = RegionSpec::Element {
        window: bed.sel(),
        query: ElementQuery {
            name_contains: Some("Count:".into()),
            ..Default::default()
        },
    };
    let mut click = Step::new(Action::Click {
        target: Target::Element {
            window: bed.sel(),
            query: bed.q(Role::Button, "Increment"),
        },
        button: MouseButton::Left,
        count: 1,
    })
    .expect(Expectation::RegionChanged { region: count });
    if e.backend().ocr.is_some() {
        click = click.expect(Expectation::TextVisible {
            region: RegionSpec::Window { window: bed.sel() },
            text: "Count: 1".into(),
        });
    }
    let r = run(&e, vec![click]);
    assert_eq!(r.status, RunStatus::Completed);

    if e.backend().ocr.is_some() {
        let r = run(
            &e,
            vec![Step::new(Action::Ocr {
                region: RegionSpec::Window { window: bed.sel() },
            })],
        );
        let Some(Outcome::Ocr { words, .. }) = &r.steps[0].outcome else {
            panic!()
        };
        let w = words
            .iter()
            // Tesseract reads the button label as "“increment" (border as a quote, capital I as
            // lower case); the point here is that the word's position maps back to the screen.
            .find(|w| w.text.to_lowercase().contains("increment"))
            .expect("Increment recognised");
        let win = img.origin;
        assert!(
            win.contains(w.bounds.center()),
            "word outside the window: {:?}",
            w.bounds
        );
    }
}

#[test]
fn clipboard_round_trip_and_undo() {
    e2e!();
    let e = engine(Mode::Drive);
    let r = run(
        &e,
        vec![
            Step::new(Action::WriteClipboard {
                text: "before".into(),
            }),
            Step::new(Action::WriteClipboard {
                text: "Sky ✓ clipboard".into(),
            })
            .expect(Expectation::ClipboardText {
                text: "Sky ✓ clipboard".into(),
            }),
            Step::new(Action::ReadClipboard),
        ],
    );
    assert_eq!(r.status, RunStatus::Completed);
    assert_eq!(
        r.steps[2].outcome,
        Some(Outcome::Clipboard(Some("Sky ✓ clipboard".into())))
    );
    let last = Journal {
        entries: r
            .journal
            .entries
            .into_iter()
            .filter(|x| x.step == 1)
            .collect(),
    };
    let undo = e.rollback(&last, RunOptions::default());
    assert_eq!(undo.status, RunStatus::Completed);
    let r = run(&e, vec![Step::new(Action::ReadClipboard)]);
    assert_eq!(
        r.steps[0].outcome,
        Some(Outcome::Clipboard(Some("before".into())))
    );
}

#[test]
fn dry_run_touches_nothing() {
    e2e!();
    let launcher = engine(Mode::Drive);
    let bed = launch(&launcher, "Testbed Dry", Point::new(60, 80));
    let e = engine_with(Mode::Drive, |c| c.dry_run = true);
    let r = run(
        &e,
        vec![
            Step::new(Action::Click {
                target: Target::Element {
                    window: bed.sel(),
                    query: bed.q(Role::Button, "Increment"),
                },
                button: MouseButton::Left,
                count: 1,
            }),
            Step::new(Action::CloseWindow { window: bed.sel() }),
        ],
    );
    assert_eq!(r.status, RunStatus::Planned);
    assert!(r.steps[0].preview.point.is_some());
    std::thread::sleep(Duration::from_millis(300));
    assert!(!bed
        .events()
        .iter()
        .any(|v| v["event"] == "click" || v["event"] == "button"));
    let r = run(
        &launcher,
        vec![Step::new(Action::ListWindows).expect(Expectation::WindowExists { window: bed.sel() })],
    );
    assert_eq!(r.status, RunStatus::Completed);
}
