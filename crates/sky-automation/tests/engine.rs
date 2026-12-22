//! Engine behaviour against the in-memory desktop.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use sky_automation::action::{ElementTarget, MouseButton};
use sky_automation::backend::OsPermission;
use sky_automation::cancel::Cancellation;
use sky_automation::geometry::{Monitor, Point, Rect};
use sky_automation::mock::{element, MockDesktop, MockEvent};
use sky_automation::model::{ElementAction, ElementQuery, Role, WindowInfo, WindowSelector};
use sky_automation::policy::{Authorization, Denial, GateRequest, PermissionGate, StaticGate};
use sky_automation::*;

fn editor() -> WindowSelector {
    WindowSelector::title("Editor")
}

fn q(role: Role, name: &str) -> ElementQuery {
    ElementQuery::by_name(role, name)
}

/// Allows everything and records each request; `revoked` makes every
/// existing authorisation fail its re-check.
#[derive(Default)]
struct RecordingGate {
    log: Mutex<Vec<GateRequest>>,
    revoked: Arc<AtomicBool>,
    deny: Mutex<Vec<Capability>>,
}

struct Auth(Arc<AtomicBool>);

impl Authorization for Auth {
    fn verify(&self) -> Result<(), Denial> {
        if self.0.load(Ordering::SeqCst) {
            Err(Denial("revoked".into()))
        } else {
            Ok(())
        }
    }
}

impl PermissionGate for RecordingGate {
    fn authorize(
        &self,
        r: &GateRequest,
        _: &Cancellation,
    ) -> Result<Box<dyn Authorization>, Denial> {
        self.log.lock().unwrap().push(r.clone());
        if self.deny.lock().unwrap().contains(&r.capability) {
            return Err(Denial(format!("{} denied by test", r.permission)));
        }
        Ok(Box::new(Auth(self.revoked.clone())))
    }
}

struct Events(Mutex<Vec<RunEvent>>);

impl RunObserver for Events {
    fn on_event(&self, e: &RunEvent) {
        self.0.lock().unwrap().push(e.clone());
    }
}

fn config(mode: Mode) -> EngineConfig {
    EngineConfig {
        mode,
        pointer_move: Duration::ZERO,
        settle: Duration::from_millis(1),
        verify_poll: Duration::from_millis(5),
        own_pids: vec![1],
        ..EngineConfig::default()
    }
}

fn engine(desk: &MockDesktop, cfg: EngineConfig) -> (Engine, Arc<RecordingGate>) {
    let kill = KillSwitch::new();
    kill.arm("test");
    let gate = Arc::new(RecordingGate::default());
    let e = Engine::new(desk.backend(), kill, cfg).with_gate(gate.clone());
    (e, gate)
}

fn input_events(desk: &MockDesktop) -> Vec<MockEvent> {
    desk.events()
        .into_iter()
        .filter(|e| {
            matches!(
                e,
                MockEvent::PointerMove(_)
                    | MockEvent::Button(..)
                    | MockEvent::Key(_)
                    | MockEvent::Text(_)
                    | MockEvent::Scroll(..)
            )
        })
        .collect()
}

fn click(window: WindowSelector, query: ElementQuery) -> Action {
    Action::Click {
        target: Target::Element { window, query },
        button: MouseButton::Left,
        count: 1,
    }
}

/// An editor that has the focus but is partly covered by another window (as an always-on-top
/// window can be): `cover` is added on top of it, then the focus goes back to the editor.
fn editor_with_cover(app: &str, pid: u32) -> MockDesktop {
    let desk = MockDesktop::new();
    desk.add_editor();
    desk.add_window("Cover", app, pid, Rect::new(150, 150, 200, 200), vec![]);
    {
        let mut s = desk.lock();
        let n = s.windows.len();
        s.windows[n - 2].info.focused = true;
        s.windows[n - 1].info.focused = false;
    }
    desk
}

fn click_at(x: i32, y: i32) -> Step {
    Step::new(Action::Click {
        target: Target::point(x, y),
        button: MouseButton::Left,
        count: 1,
    })
    .guard(editor())
}

fn button_events(desk: &MockDesktop) -> usize {
    desk.events()
        .iter()
        .filter(|e| matches!(e, MockEvent::Button(..)))
        .count()
}

#[test]
fn a_click_under_a_sky_window_is_refused() {
    // R-17: Sky's own always-on-top window (a permission question) must not receive a click that
    // was aimed at another application.
    let desk = editor_with_cover("sky", 1);
    let (eng, _) = engine(&desk, config(Mode::Drive));
    let r = eng.run(&[click_at(200, 200)], RunOptions::default());
    assert_eq!(r.error, Some(AutomationError::SelfTarget), "{r:#?}");
    assert_eq!(button_events(&desk), 0, "nothing was clicked");
}

#[test]
fn a_click_under_another_window_than_the_guarded_one_is_refused() {
    let desk = editor_with_cover("popup", 77);
    let (eng, _) = engine(&desk, config(Mode::Drive));
    let r = eng.run(&[click_at(200, 200)], RunOptions::default());
    assert!(
        matches!(
            r.error,
            Some(AutomationError::FocusMismatch { ref actual, .. }) if actual.contains("covered by")
        ),
        "{r:#?}"
    );
    assert_eq!(button_events(&desk), 0);
}

#[test]
fn a_click_outside_the_covering_window_goes_through() {
    let desk = editor_with_cover("sky", 1);
    let (eng, _) = engine(&desk, config(Mode::Drive));
    let r = eng.run(&[click_at(600, 500)], RunOptions::default());
    assert_eq!(r.status, RunStatus::Completed, "{r:#?}");
    assert!(button_events(&desk) > 0);
}

#[test]
fn a_drag_that_ends_under_a_sky_window_is_refused() {
    let desk = editor_with_cover("sky", 1);
    let (eng, _) = engine(&desk, config(Mode::Drive));
    let r = eng.run(
        &[Step::new(Action::Drag {
            from: Target::point(600, 500),
            to: Target::point(200, 200),
            button: MouseButton::Left,
        })
        .guard(editor())],
        RunOptions::default(),
    );
    assert_eq!(r.error, Some(AutomationError::SelfTarget), "{r:#?}");
    assert_eq!(button_events(&desk), 0);
}

#[test]
fn dry_run_previews_without_acting() {
    let desk = MockDesktop::new();
    desk.add_editor();
    let mut cfg = config(Mode::Drive);
    cfg.dry_run = true;
    let (eng, gate) = engine(&desk, cfg);
    let steps = vec![
        Step::new(click(editor(), q(Role::Button, "Save"))),
        Step::new(Action::TypeText {
            text: "hello".into(),
            target: None,
        })
        .guard(editor()),
        Step::new(Action::CloseWindow { window: editor() }),
        Step::new(click(editor(), q(Role::Button, "Missing"))),
    ];
    let report = eng.run(&steps, RunOptions::default());
    assert_eq!(report.status, RunStatus::Planned);
    assert!(
        report.steps.iter().all(|s| s.status == StepStatus::Planned),
        "{report:#?}"
    );
    let p = &report.steps[0].preview;
    assert_eq!(p.point, Some(Point::new(160, 315)));
    assert_eq!(p.highlight, Some(Rect::new(120, 300, 80, 30)));
    assert_eq!(p.window.as_ref().unwrap().title, "Untitled - Editor");
    assert!(p.dry_run);
    assert!(report.steps[3]
        .preview
        .unresolved
        .as_deref()
        .unwrap()
        .contains("Missing"));
    // Nothing happened, and only read capabilities were requested.
    assert!(desk.events().is_empty());
    assert!(gate
        .log
        .lock()
        .unwrap()
        .iter()
        .all(|r| r.capability.is_read_only()));
    assert_eq!(desk.lock().windows.len(), 1);
}

#[test]
fn refuses_without_armed_stop_and_denies_by_default() {
    let desk = MockDesktop::new();
    desk.add_editor();
    let eng = Engine::new(desk.backend(), KillSwitch::new(), config(Mode::Drive));
    let r = eng.run(&[Step::new(Action::ListWindows)], RunOptions::default());
    assert_eq!(r.error, Some(AutomationError::NotArmed));

    let kill = KillSwitch::new();
    kill.arm("hotkey");
    let eng = Engine::new(desk.backend(), kill, config(Mode::Drive));
    let r = eng.run(&[Step::new(Action::ListWindows)], RunOptions::default());
    assert_eq!(r.steps[0].status, StepStatus::Denied);
    assert_eq!(r.status, RunStatus::Failed);
}

#[test]
fn read_only_gate_blocks_input() {
    let desk = MockDesktop::new();
    desk.add_editor();
    let kill = KillSwitch::new();
    kill.arm("t");
    let eng = Engine::new(desk.backend(), kill, config(Mode::Drive))
        .with_gate(Arc::new(StaticGate::read_only()));
    let r = eng.run(
        &[Step::new(click(editor(), q(Role::Button, "Save")))],
        RunOptions::default(),
    );
    assert_eq!(r.steps[0].status, StepStatus::Denied);
    assert!(input_events(&desk).is_empty());
}

#[test]
fn mode_ceiling_applies() {
    let desk = MockDesktop::new();
    desk.add_editor();
    let (eng, _) = engine(&desk, config(Mode::Guide));
    let r = eng.run(
        &[Step::new(click(editor(), q(Role::Button, "Save")))],
        RunOptions::default(),
    );
    assert!(matches!(
        r.error,
        Some(AutomationError::ModeForbids {
            required: Mode::Drive,
            ..
        })
    ));
    let (eng, _) = engine(&desk, config(Mode::Background));
    let toggle = Action::Element {
        window: editor(),
        query: q(Role::CheckBox, "Wrap lines"),
        action: ElementAction::Toggle,
        value: None,
    };
    let r = eng.run(
        &[Step::new(toggle).expect(Expectation::ElementChecked {
            window: editor(),
            query: q(Role::CheckBox, "Wrap lines"),
            checked: true,
        })],
        RunOptions::default(),
    );
    assert_eq!(r.status, RunStatus::Completed, "{r:#?}");
    assert!(r.steps[0].verification[0].ok);
    assert!(
        input_events(&desk).is_empty(),
        "background mode must not move the pointer"
    );
}

#[test]
fn without_a_window_list_there_is_no_pointer_input() {
    let desk = MockDesktop::new();
    desk.add_editor();
    let mut backend = desk.backend();
    backend.windows = None;
    let kill = KillSwitch::new();
    kill.arm("test");
    let eng = Engine::new(backend, kill, config(Mode::Drive))
        .with_gate(Arc::new(RecordingGate::default()));
    let click = Step::new(Action::Click {
        target: Target::point(10, 10),
        button: MouseButton::Left,
        count: 1,
    });
    let r = eng.run(&[click], RunOptions::default());
    assert_ne!(r.status, RunStatus::Completed);
    assert!(input_events(&desk).is_empty(), "{:?}", desk.events());
}

#[test]
fn click_with_verification_and_gate_scope() {
    let desk = MockDesktop::new();
    desk.add_editor();
    let (eng, gate) = engine(&desk, config(Mode::Drive));
    let step = Step::new(click(editor(), q(Role::CheckBox, "Wrap lines"))).expect(
        Expectation::ElementChecked {
            window: editor(),
            query: q(Role::CheckBox, "Wrap lines"),
            checked: true,
        },
    );
    let r = eng.run(
        &[step],
        RunOptions {
            tainted: true,
            ..Default::default()
        },
    );
    assert_eq!(r.status, RunStatus::Completed, "{r:#?}");
    let ev = input_events(&desk);
    assert_eq!(
        ev,
        vec![
            MockEvent::PointerMove(Point::new(220, 272)),
            MockEvent::Button(MouseButton::Left, true),
            MockEvent::Button(MouseButton::Left, false),
        ]
    );
    let log = gate.log.lock().unwrap();
    let input = log
        .iter()
        .find(|r| r.capability == Capability::Input)
        .unwrap();
    assert_eq!(input.permission, "input.mouse");
    assert_eq!(input.app.as_deref(), Some("editor"));
    assert!(input.tainted);
    assert_eq!(input.source, "automation");
    assert!(input.summary.starts_with("Click checkbox \"Wrap lines\""));
    assert!(input.preview.as_ref().unwrap().point.is_some());
}

#[test]
fn focus_mismatch_aborts_before_input() {
    let desk = MockDesktop::new();
    desk.add_editor();
    desk.add_window("Other", "other", 77, Rect::new(1000, 100, 300, 300), vec![]);
    let (eng, _) = engine(&desk, config(Mode::Drive));
    let r = eng.run(
        &[Step::new(Action::TypeText {
            text: "secret plan".into(),
            target: None,
        })
        .guard(editor())],
        RunOptions::default(),
    );
    assert!(
        matches!(r.error, Some(AutomationError::FocusMismatch { .. })),
        "{r:#?}"
    );
    assert!(input_events(&desk).is_empty());
}

#[test]
fn input_requires_a_focus_guard() {
    let desk = MockDesktop::new();
    desk.add_editor();
    let (eng, _) = engine(&desk, config(Mode::Drive));
    let enter = Action::PressKey {
        chord: "enter".parse().unwrap(),
    };
    let r = eng.run(&[Step::new(enter.clone())], RunOptions::default());
    assert!(matches!(r.error, Some(AutomationError::Invalid(ref m)) if m.contains("focus guard")));
    let r = eng.run(
        &[Step::new(enter.clone()).unguarded()],
        RunOptions::default(),
    );
    assert!(matches!(r.error, Some(AutomationError::Invalid(_))));

    let mut cfg = config(Mode::Drive);
    cfg.allow_unguarded_input = true;
    let (eng, gate) = engine(&desk, cfg);
    let r = eng.run(&[Step::new(enter).unguarded()], RunOptions::default());
    assert_eq!(r.status, RunStatus::Completed);
    let log = gate.log.lock().unwrap();
    let req = log
        .iter()
        .find(|r| r.capability == Capability::Input)
        .unwrap();
    assert!(req.facts.unguarded_input);
    assert_eq!(req.facts.key_chord.as_deref(), Some("Enter"));
    assert_eq!(req.permission, "input.keyboard");
}

#[test]
fn protected_fields_are_never_read_or_written() {
    let desk = MockDesktop::new();
    desk.add_editor();
    let (eng, _) = engine(&desk, config(Mode::Drive));
    let r = eng.run(
        &[Step::new(Action::TypeText {
            text: "x".into(),
            target: Some(ElementTarget {
                window: editor(),
                query: q(Role::TextInput, "Password"),
            }),
        })],
        RunOptions::default(),
    );
    assert_eq!(r.error, Some(AutomationError::SecureField));
    let r = eng.run(
        &[Step::new(Action::Element {
            window: editor(),
            query: q(Role::TextInput, "Password"),
            action: ElementAction::SetValue,
            value: Some("x".into()),
        })],
        RunOptions::default(),
    );
    assert_eq!(r.error, Some(AutomationError::SecureField));
    let r = eng.run(
        &[Step::new(Action::InspectWindow {
            window: editor(),
            max_depth: None,
        })],
        RunOptions::default(),
    );
    let Some(Outcome::Tree(tree)) = &r.steps[0].outcome else {
        panic!("{r:#?}")
    };
    let pw = tree
        .iter()
        .find(|e| e.name.as_deref() == Some("Password"))
        .unwrap();
    assert!(pw.state.secure && pw.value.is_none());
    assert_eq!(desk.element_value("pw").as_deref(), Some("hunter2"));
    assert!(!serde_json::to_string(&r.steps[0].outcome)
        .unwrap()
        .contains("hunter2"));
}

#[test]
fn typing_into_a_field_is_verified_and_typing_into_focused_secure_field_refused() {
    let desk = MockDesktop::new();
    desk.add_editor();
    let (eng, _) = engine(&desk, config(Mode::Drive));
    let step = Step::new(Action::TypeText {
        text: "Hallo Welt".into(),
        target: Some(ElementTarget {
            window: editor(),
            query: q(Role::TextInput, "Document"),
        }),
    })
    .expect(Expectation::ElementValue {
        window: editor(),
        query: q(Role::TextInput, "Document"),
        value: "Hallo Welt".into(),
    })
    .expect(Expectation::TextVisible {
        region: RegionSpec::Window { window: editor() },
        text: "hallo welt".into(),
    });
    let r = eng.run(&[step], RunOptions::default());
    assert_eq!(r.status, RunStatus::Completed, "{r:#?}");
    assert_eq!(desk.element_value("text").as_deref(), Some("Hallo Welt"));

    // Click into the password field, then try to type without a target.
    let r = eng.run(
        &[
            Step::new(click(editor(), q(Role::TextInput, "Password"))),
            Step::new(Action::TypeText {
                text: "x".into(),
                target: None,
            })
            .guard(editor()),
        ],
        RunOptions::default(),
    );
    assert_eq!(
        r.steps[1].error,
        Some(AutomationError::SecureField),
        "{r:#?}"
    );
    assert_eq!(desk.element_value("pw").as_deref(), Some("hunter2"));
}

#[test]
fn step_and_repeat_limits() {
    let desk = MockDesktop::new();
    desk.add_editor();
    let mut cfg = config(Mode::Drive);
    cfg.limits.max_steps = 2;
    let (eng, _) = engine(&desk, cfg);
    let steps = vec![Step::new(Action::ListWindows); 3];
    let r = eng.run(&steps, RunOptions::default());
    assert!(matches!(
        r.error,
        Some(AutomationError::Limit {
            kind: LimitKind::Steps,
            ..
        })
    ));
    assert!(desk.events().is_empty());

    let (eng, _) = engine(&desk, config(Mode::Drive));
    let scroll = Step::new(Action::Scroll {
        target: None,
        dx: 0,
        dy: 3,
    })
    .guard(editor());
    let r = eng.run(&vec![scroll; 5], RunOptions::default());
    assert!(matches!(
        r.error,
        Some(AutomationError::Limit {
            kind: LimitKind::RepeatedAction,
            ..
        })
    ));
    assert_eq!(r.steps[3].status, StepStatus::Failed);
    assert_eq!(r.steps[4].status, StepStatus::Skipped);
    assert_eq!(
        desk.events()
            .iter()
            .filter(|e| matches!(e, MockEvent::Scroll(..)))
            .count(),
        3
    );
}

#[test]
fn run_time_limit_cuts_waits() {
    let desk = MockDesktop::new();
    let mut cfg = config(Mode::Guide);
    cfg.limits.run_timeout = Duration::from_millis(100);
    let (eng, _) = engine(&desk, cfg);
    let t = Instant::now();
    let r = eng.run(
        &[Step::new(Action::Wait { ms: 5_000 })],
        RunOptions::default(),
    );
    assert!(t.elapsed() < Duration::from_secs(2));
    assert!(matches!(
        r.error,
        Some(AutomationError::Limit {
            kind: LimitKind::RunTime,
            ..
        })
    ));
}

fn drag() -> Step {
    Step::new(Action::Drag {
        from: Target::Element {
            window: editor(),
            query: q(Role::Text, "Ready"),
        },
        to: Target::Element {
            window: editor(),
            query: q(Role::Button, "Save"),
        },
        button: MouseButton::Left,
    })
}

#[test]
fn a_stop_releases_buttons_while_the_run_is_blocked() {
    let desk = MockDesktop::new();
    desk.add_editor();
    let (eng, _) = engine(&desk, config(Mode::Drive));
    let kill = eng.kill_switch().clone();
    let (pressed_tx, pressed) = std::sync::mpsc::channel();
    let (resume, resume_rx) = std::sync::mpsc::channel::<()>();
    let resume_rx = Mutex::new(resume_rx);
    // A backend call that hangs with the button down.
    desk.lock().on_button_down = Some(Arc::new(move || {
        pressed_tx.send(()).unwrap();
        let _ = resume_rx.lock().unwrap().recv();
    }));
    let run = thread::spawn(move || eng.run(&[drag()], RunOptions::default()));
    pressed.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(!desk.lock().held_buttons.is_empty());
    kill.trigger("hotkey");
    assert!(
        desk.lock().held_buttons.is_empty(),
        "released before the run could react"
    );
    resume.send(()).unwrap();
    assert_eq!(run.join().unwrap().status, RunStatus::Cancelled);
}

#[test]
fn a_panic_in_a_run_releases_buttons_and_frees_the_engine() {
    let desk = MockDesktop::new();
    desk.add_editor();
    let (eng, _) = engine(&desk, config(Mode::Drive));
    desk.lock().on_button_down = Some(Arc::new(|| panic!("backend bug")));
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        eng.run(&[drag()], RunOptions::default())
    }));
    assert!(r.is_err());
    assert!(desk.lock().held_buttons.is_empty());
    assert!(!eng.is_running());
}

#[test]
fn a_finished_run_leaves_no_stop_action_behind() {
    let desk = MockDesktop::new();
    desk.add_editor();
    let (eng, _) = engine(&desk, config(Mode::Drive));
    let r = eng.run(&[drag()], RunOptions::default());
    assert_eq!(r.status, RunStatus::Completed, "{r:#?}");
    let released = |d: &MockDesktop| {
        let ev = d.events();
        ev.iter().filter(|e| **e == MockEvent::Released).count()
    };
    let before = released(&desk);
    eng.kill_switch().trigger("later");
    assert_eq!(released(&desk), before);
}

#[test]
fn emergency_stop_during_drag_releases_buttons() {
    let desk = MockDesktop::new();
    desk.add_editor();
    let (eng, _) = engine(&desk, config(Mode::Drive));
    let kill = eng.kill_switch().clone();
    desk.lock().on_button_down = Some(Arc::new(move || kill.trigger("hotkey")));
    let steps = vec![
        Step::new(Action::Drag {
            from: Target::Element {
                window: editor(),
                query: q(Role::Text, "Ready"),
            },
            to: Target::Element {
                window: editor(),
                query: q(Role::Button, "Save"),
            },
            button: MouseButton::Left,
        }),
        Step::new(Action::ListWindows),
    ];
    let r = eng.run(&steps, RunOptions::default());
    assert_eq!(r.status, RunStatus::Cancelled, "{r:#?}");
    assert_eq!(r.steps[1].status, StepStatus::Skipped);
    assert!(desk.lock().held_buttons.is_empty());
    let ev = desk.events();
    let down = ev
        .iter()
        .position(|e| *e == MockEvent::Button(MouseButton::Left, true))
        .unwrap();
    assert!(ev[down..].contains(&MockEvent::Released));
    // The drag did not continue after the stop.
    assert!(!ev[down..]
        .iter()
        .any(|e| matches!(e, MockEvent::PointerMove(_))));
    // The stop is sticky.
    let r = eng.run(&[Step::new(Action::ListWindows)], RunOptions::default());
    assert_eq!(r.status, RunStatus::Cancelled);
}

#[test]
fn abort_signal_stops_a_waiting_run() {
    let desk = MockDesktop::new();
    let (eng, _) = engine(&desk, config(Mode::Guide));
    let abort = KillSwitch::new();
    let a2 = abort.clone();
    let t = thread::spawn(move || {
        thread::sleep(Duration::from_millis(50));
        a2.trigger("user pressed stop");
    });
    let started = Instant::now();
    let r = eng.run(
        &[
            Step::new(Action::Wait { ms: 10_000 }),
            Step::new(Action::ListMonitors),
        ],
        RunOptions {
            abort,
            tainted: false,
        },
    );
    t.join().unwrap();
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(
        r.error,
        Some(AutomationError::Cancelled("user pressed stop".into()))
    );
    // The global switch was not touched.
    assert!(!eng.kill_switch().is_triggered());
}

#[test]
fn user_pointer_movement_stops_automation() {
    let desk = MockDesktop::new();
    desk.add_editor();
    let mut cfg = config(Mode::Drive);
    cfg.pointer_move = Duration::from_millis(50);
    let (eng, _) = engine(&desk, cfg);
    desk.lock().user_moves_pointer_after = Some(1);
    let r = eng.run(
        &[Step::new(click(editor(), q(Role::Button, "Save")))],
        RunOptions::default(),
    );
    assert_eq!(r.error, Some(AutomationError::UserInterference), "{r:#?}");
    assert!(!desk
        .events()
        .iter()
        .any(|e| matches!(e, MockEvent::Button(..))));
}

#[test]
fn rollback_restores_window_clipboard_and_focus() {
    let desk = MockDesktop::new();
    let ed = desk.add_editor();
    let other = desk.add_window("Other", "other", 77, Rect::new(1000, 100, 300, 300), vec![]);
    desk.lock().clipboard = Some("before".into());
    let (eng, _) = engine(&desk, config(Mode::Drive));
    let steps = vec![
        Step::new(Action::FocusWindow { window: editor() }),
        Step::new(Action::MoveWindow {
            window: editor(),
            to: Point::new(300, 50),
        })
        .expect(Expectation::WindowBounds {
            window: editor(),
            bounds: Rect::new(300, 50, 800, 600),
            tolerance: 0,
        }),
        Step::new(Action::WriteClipboard {
            text: "after".into(),
        })
        .expect(Expectation::ClipboardText {
            text: "after".into(),
        }),
    ];
    let r = eng.run(&steps, RunOptions::default());
    assert_eq!(r.status, RunStatus::Completed, "{r:#?}");
    assert_eq!(r.journal.entries.len(), 3);
    assert_eq!(
        desk.window(&ed).unwrap().info.bounds,
        Rect::new(300, 50, 800, 600)
    );

    let undo = eng.rollback(&r.journal, RunOptions::default());
    assert_eq!(undo.status, RunStatus::Completed, "{undo:#?}");
    assert!(undo.journal.entries.is_empty());
    assert_eq!(
        desk.window(&ed).unwrap().info.bounds,
        Rect::new(100, 100, 800, 600)
    );
    assert_eq!(desk.lock().clipboard.as_deref(), Some("before"));
    assert!(desk.window(&other).unwrap().info.focused);
}

#[test]
fn opening_an_app_by_bare_name_asks_for_app_launch() {
    let desk = MockDesktop::new();
    let (eng, gate) = engine(&desk, config(Mode::Drive));
    let r = eng.run(
        &[Step::new(Action::OpenApp {
            program: "calc".into(),
            args: vec![],
        })],
        RunOptions::default(),
    );
    assert_eq!(r.status, RunStatus::Completed, "{r:#?}");
    let req = gate
        .log
        .lock()
        .unwrap()
        .iter()
        .find(|r| r.capability == Capability::AppControl)
        .cloned()
        .unwrap();
    assert_eq!(req.permission, "app.launch");
}

#[test]
fn an_interpreter_with_arguments_asks_for_shell_execute() {
    let desk = MockDesktop::new();
    let (eng, gate) = engine(&desk, config(Mode::Drive));
    let r = eng.run(
        &[Step::new(Action::OpenApp {
            program: "sh".into(),
            args: vec!["-c".into(), "touch /tmp/x".into()],
        })],
        RunOptions::default(),
    );
    // The test gate allows everything; what matters is the capability that was asked for.
    assert_eq!(r.status, RunStatus::Completed, "{r:#?}");
    let req = gate
        .log
        .lock()
        .unwrap()
        .iter()
        .find(|r| r.capability == Capability::AppControl)
        .cloned()
        .unwrap();
    assert_eq!(req.permission, "shell.execute");
}

#[test]
fn launched_apps_can_be_rolled_back() {
    let desk = MockDesktop::new();
    let (eng, gate) = engine(&desk, config(Mode::Drive));
    let r = eng.run(
        &[Step::new(Action::OpenApp {
            program: "/usr/bin/calc".into(),
            args: vec!["--x".into()],
        })
        .expect(Expectation::WindowExists {
            window: WindowSelector::title("calc"),
        })],
        RunOptions::default(),
    );
    assert_eq!(r.status, RunStatus::Completed, "{r:#?}");
    let req = gate
        .log
        .lock()
        .unwrap()
        .iter()
        .find(|r| r.capability == Capability::AppControl)
        .cloned()
        .unwrap();
    assert_eq!(
        req.permission, "shell.execute",
        "a path with arguments can run anything"
    );
    assert_eq!(req.app.as_deref(), Some("calc"));
    let undo = eng.rollback(&r.journal, RunOptions::default());
    assert_eq!(undo.status, RunStatus::Completed, "{undo:#?}");
    assert!(desk.lock().windows.is_empty());
    let undo_req = gate
        .log
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find(|r| r.capability == Capability::AppControl)
        .cloned()
        .unwrap();
    assert!(undo_req.facts.rollback && undo_req.facts.destructive);
}

#[test]
fn missing_os_permission_is_reported_not_bypassed() {
    let desk = MockDesktop::new();
    desk.add_editor();
    desk.lock()
        .denied_os_permissions
        .push(OsPermission::Accessibility);
    let (eng, gate) = engine(&desk, config(Mode::Drive));
    let r = eng.run(
        &[Step::new(click(editor(), q(Role::Button, "Save")))],
        RunOptions::default(),
    );
    assert!(matches!(
        r.error,
        Some(AutomationError::MissingOsPermission(_))
    ));
    assert!(gate.log.lock().unwrap().is_empty());
    assert!(desk.events().is_empty());
}

#[test]
fn sky_windows_and_excluded_windows_are_protected() {
    struct NoVault;
    impl WindowFilter for NoVault {
        fn exclusion(&self, w: &WindowInfo) -> Option<String> {
            (w.app_name.as_deref() == Some("vault")).then(|| "password manager".into())
        }
    }
    let desk = MockDesktop::new();
    desk.add_window("Sky", "sky", 1, Rect::new(0, 0, 100, 100), vec![]);
    desk.add_window("Vault", "vault", 9, Rect::new(500, 500, 100, 100), vec![]);
    desk.add_editor();
    let (eng, _) = engine(&desk, config(Mode::Drive));
    let eng = eng.with_filter(Arc::new(NoVault));
    let r = eng.run(&[Step::new(Action::ListWindows)], RunOptions::default());
    let Some(Outcome::Windows(ws)) = &r.steps[0].outcome else {
        panic!()
    };
    assert_eq!(ws.len(), 1);
    assert_eq!(ws[0].title, "Untitled - Editor");

    let r = eng.run(
        &[Step::new(Action::CloseWindow {
            window: WindowSelector::title("Sky"),
        })],
        RunOptions::default(),
    );
    assert_eq!(r.error, Some(AutomationError::SelfTarget));
    let r = eng.run(
        &[Step::new(Action::FocusWindow {
            window: WindowSelector::title("Vault"),
        })],
        RunOptions::default(),
    );
    assert!(
        matches!(r.error, Some(AutomationError::Denied(ref m)) if m.contains("password manager"))
    );

    let r = eng.run(
        &[Step::new(Action::Capture {
            region: RegionSpec::Screen,
        })],
        RunOptions::default(),
    );
    let Some(Outcome::Image(img)) = &r.steps[0].outcome else {
        panic!("{r:#?}")
    };
    // Vault and Sky are blacked out, the editor is not.
    assert_eq!(img.pixel(550, 550), Some([0, 0, 0, 255]));
    assert_eq!(img.pixel(50, 50), Some([0, 0, 0, 255]));
    assert_ne!(img.pixel(160, 315), Some([0, 0, 0, 255]));
}

#[test]
fn revoked_authorisation_blocks_the_action() {
    let desk = MockDesktop::new();
    desk.add_editor();
    let (eng, gate) = engine(&desk, config(Mode::Drive));
    gate.revoked.store(true, Ordering::SeqCst);
    let r = eng.run(
        &[Step::new(click(editor(), q(Role::Button, "Save")))],
        RunOptions::default(),
    );
    assert_eq!(r.steps[0].status, StepStatus::Denied);
    assert!(input_events(&desk).is_empty());
}

#[test]
fn denied_verification_read_fails_the_step() {
    let desk = MockDesktop::new();
    desk.add_editor();
    let (eng, gate) = engine(&desk, config(Mode::Drive));
    gate.deny.lock().unwrap().push(Capability::ClipboardRead);
    let r = eng.run(
        &[Step::new(Action::WriteClipboard { text: "x".into() })
            .expect(Expectation::ClipboardText { text: "x".into() })],
        RunOptions::default(),
    );
    assert_eq!(r.steps[0].status, StepStatus::Denied, "{r:#?}");
    // The write itself happened (it was allowed); no undo was recorded
    // because the old clipboard could not be read.
    assert_eq!(desk.lock().clipboard.as_deref(), Some("x"));
    assert!(r.journal.entries.is_empty());
}

#[test]
fn only_one_run_at_a_time() {
    let desk = MockDesktop::new();
    let (eng, _) = engine(&desk, config(Mode::Guide));
    let eng = Arc::new(eng);
    let e2 = eng.clone();
    let t = thread::spawn(move || {
        e2.run(
            &[Step::new(Action::Wait { ms: 300 })],
            RunOptions::default(),
        )
    });
    thread::sleep(Duration::from_millis(50));
    let r = eng.run(&[Step::new(Action::ListMonitors)], RunOptions::default());
    assert_eq!(r.error, Some(AutomationError::Busy));
    assert_eq!(t.join().unwrap().status, RunStatus::Completed);
}

#[test]
fn multi_monitor_moves_and_offscreen_points() {
    let desk = MockDesktop::new();
    desk.add_monitor(Monitor {
        id: "mon-2".into(),
        name: "Left".into(),
        bounds: Rect::new(-1280, 0, 1280, 1024),
        work_area: None,
        scale_factor: 1.25,
        primary: false,
    });
    let ed = desk.add_editor();
    let (eng, _) = engine(&desk, config(Mode::Drive));
    let r = eng.run(
        &[
            Step::new(Action::ListMonitors),
            Step::new(Action::MoveWindowToMonitor {
                window: editor(),
                monitor_id: "mon-2".into(),
            }),
            Step::new(Action::SelectRegion {
                region: RegionSpec::Rect {
                    rect: Rect::new(-2000, -10, 1000, 100),
                },
            }),
        ],
        RunOptions::default(),
    );
    assert_eq!(r.status, RunStatus::Completed, "{r:#?}");
    let Some(Outcome::Monitors(m)) = &r.steps[0].outcome else {
        panic!()
    };
    assert_eq!(m.len(), 2);
    assert_eq!(
        desk.window(&ed).unwrap().info.bounds,
        Rect::new(-1040, 212, 800, 600)
    );
    assert_eq!(
        r.steps[2].outcome,
        Some(Outcome::Region(Rect::new(-1280, 0, 280, 90)))
    );

    let r = eng.run(
        &[Step::new(Action::Click {
            target: Target::point(-100, 2000),
            button: MouseButton::Left,
            count: 1,
        })
        .guard(editor())],
        RunOptions::default(),
    );
    assert!(
        matches!(r.error, Some(AutomationError::Invalid(ref m)) if m.contains("not on any monitor"))
    );
}

#[test]
fn events_arrive_in_order_and_previews_precede_execution() {
    let desk = MockDesktop::new();
    desk.add_editor();
    let (eng, _) = engine(&desk, config(Mode::Drive));
    let events = Arc::new(Events(Mutex::new(Vec::new())));
    let eng = eng.with_observer(events.clone());
    let r = eng.run(
        &[
            Step::new(click(editor(), q(Role::Button, "Save"))),
            Step::new(Action::PressKey {
                chord: "ctrl+s".parse().unwrap(),
            })
            .guard(editor()),
        ],
        RunOptions::default(),
    );
    assert_eq!(r.status, RunStatus::Completed);
    let names: Vec<String> = events
        .0
        .lock()
        .unwrap()
        .iter()
        .map(|e| {
            serde_json::to_value(e).unwrap()["event"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect();
    assert_eq!(
        names,
        [
            "runStarted",
            "stepPreview",
            "stepFinished",
            "stepPreview",
            "stepFinished",
            "inputReleased",
            "runFinished"
        ]
    );
}

#[test]
fn unsupported_element_actions_and_ambiguity() {
    let desk = MockDesktop::new();
    desk.add_editor();
    desk.add_window(
        "Untitled - Editor 2",
        "editor",
        4243,
        Rect::new(10, 10, 100, 100),
        vec![element(
            "b",
            Role::Button,
            "Save",
            Rect::new(20, 20, 10, 10),
        )],
    );
    {
        // Neither editor window is focused.
        let mut s = desk.lock();
        for w in &mut s.windows {
            w.info.focused = false;
        }
    }
    let (eng, _) = engine(&desk, config(Mode::Drive));
    let r = eng.run(
        &[Step::new(Action::FocusWindow { window: editor() })],
        RunOptions::default(),
    );
    assert!(matches!(
        r.error,
        Some(AutomationError::Ambiguous { count: 2, .. })
    ));
    let r = eng.run(
        &[Step::new(Action::Element {
            window: WindowSelector::title("Editor 2"),
            query: q(Role::Button, "Save"),
            action: ElementAction::Expand,
            value: None,
        })],
        RunOptions::default(),
    );
    assert!(matches!(r.error, Some(AutomationError::Unsupported { .. })));
}

#[test]
fn waiting_for_a_target_retries_lookup_only() {
    let desk = MockDesktop::new();
    let (eng, _) = engine(&desk, config(Mode::Drive));
    let d2 = desk.clone();
    let t = thread::spawn(move || {
        thread::sleep(Duration::from_millis(150));
        d2.add_editor();
    });
    let r = eng.run(
        &[Step::new(Action::FocusWindow { window: editor() }).wait_for_target(3_000)],
        RunOptions::default(),
    );
    t.join().unwrap();
    assert_eq!(r.status, RunStatus::Completed, "{r:#?}");
    assert_eq!(
        desk.events()
            .iter()
            .filter(|e| matches!(e, MockEvent::Focus(_)))
            .count(),
        1
    );
}

#[test]
fn region_change_detection() {
    let desk = MockDesktop::new();
    desk.add_editor();
    let (eng, _) = engine(&desk, config(Mode::Drive));
    let region = RegionSpec::Element {
        window: editor(),
        query: q(Role::CheckBox, "Wrap lines"),
    };
    let r = eng.run(
        &[
            Step::new(click(editor(), q(Role::CheckBox, "Wrap lines"))).expect(
                Expectation::RegionChanged {
                    region: region.clone(),
                },
            ),
        ],
        RunOptions::default(),
    );
    assert_eq!(r.status, RunStatus::Completed, "{r:#?}");
    // Moving the pointer changes nothing on screen: verification fails.
    let r = eng.run(
        &[Step::new(Action::MoveMouse {
            to: Target::point(900, 900),
        })
        .guard(editor())
        .expect(Expectation::RegionChanged { region })],
        RunOptions::default(),
    );
    assert!(
        matches!(r.error, Some(AutomationError::VerificationFailed(_))),
        "{r:#?}"
    );
}

#[test]
fn plan_json_from_a_model_runs() {
    let desk = MockDesktop::new();
    desk.add_editor();
    let (eng, _) = engine(&desk, config(Mode::Drive));
    let plan = r#"[
      {"action": {"type": "focusWindow", "window": {"titleContains": "editor"}},
       "expect": [{"kind": "windowFocused", "window": {"titleContains": "editor"}}]},
      {"action": {"type": "typeText", "text": "Notiz",
                  "target": {"window": {"titleContains": "editor"},
                             "query": {"role": "textInput", "name": "Document"}}}},
      {"action": {"type": "pressKey", "chord": {"modifiers": ["control"], "key": {"kind": "char", "value": "s"}}},
       "focusGuard": {"kind": "window", "window": {"appName": "editor"}}}
    ]"#;
    let steps: Vec<Step> = serde_json::from_str(plan).unwrap();
    let r = eng.run(&steps, RunOptions::default());
    assert_eq!(r.status, RunStatus::Completed, "{r:#?}");
    assert_eq!(desk.element_value("text").as_deref(), Some("Notiz"));
    assert!(desk.events().contains(&MockEvent::Key("Ctrl+S".into())));
}

/// Answers like a user: after a while, in which the desktop changes.
struct SlowGate {
    desk: MockDesktop,
    wait: Duration,
    change: fn(&mut sky_automation::mock::MockState),
}

impl PermissionGate for SlowGate {
    fn authorize(
        &self,
        r: &GateRequest,
        _: &Cancellation,
    ) -> Result<Box<dyn Authorization>, Denial> {
        if matches!(r.capability, Capability::Input | Capability::ElementControl) {
            thread::sleep(self.wait);
            (self.change)(&mut self.desk.lock());
        }
        Ok(Box::new(Auth(Arc::default())))
    }
}

fn run_with_slow_answer(
    step: Step,
    change: fn(&mut sky_automation::mock::MockState),
) -> (MockDesktop, RunReport) {
    let desk = MockDesktop::new();
    desk.add_editor();
    let kill = KillSwitch::new();
    kill.arm("test");
    let eng =
        Engine::new(desk.backend(), kill, config(Mode::Drive)).with_gate(Arc::new(SlowGate {
            desk: desk.clone(),
            wait: Duration::from_millis(300),
            change,
        }));
    let r = eng.run(&[step], RunOptions::default());
    (desk, r)
}

fn save_button(s: &mut sky_automation::mock::MockState) -> &mut sky_automation::model::Element {
    let w = &mut s.windows[0];
    w.tree
        .children
        .iter_mut()
        .find(|e| e.id.0 == "save")
        .unwrap()
}

#[test]
fn a_target_that_moved_while_the_question_was_open_is_clicked_where_it_is_now() {
    // R-48
    let (desk, r) =
        run_with_slow_answer(Step::new(click(editor(), q(Role::Button, "Save"))), |s| {
            save_button(s).bounds = Some(Rect::new(500, 500, 80, 30));
        });
    assert!(r.error.is_none(), "{r:#?}");
    assert_eq!(desk.lock().pointer, Point::new(540, 515));
    assert_eq!(button_events(&desk), 2);
}

#[test]
fn a_target_that_became_another_one_while_the_question_was_open_is_refused() {
    let by_role = ElementQuery {
        name: None,
        name_contains: Some("a".into()),
        ..q(Role::Button, "Save")
    };
    let (desk, r) = run_with_slow_answer(Step::new(click(editor(), by_role)), |s| {
        save_button(s).name = Some("Pay now".into());
    });
    assert!(
        matches!(r.error, Some(AutomationError::TargetChanged(_))),
        "{r:#?}"
    );
    assert_eq!(button_events(&desk), 0);
}

#[test]
fn another_document_in_the_approved_window_is_refused() {
    let (desk, r) =
        run_with_slow_answer(Step::new(click(editor(), q(Role::Button, "Save"))), |s| {
            s.windows[0].info.title = "Contract - Editor".into();
        });
    assert!(
        matches!(r.error, Some(AutomationError::TargetChanged(_))),
        "{r:#?}"
    );
    assert_eq!(button_events(&desk), 0);
}

#[test]
fn the_time_the_user_takes_to_answer_does_not_use_up_the_step() {
    let desk = MockDesktop::new();
    desk.add_editor();
    let kill = KillSwitch::new();
    kill.arm("test");
    let mut cfg = config(Mode::Drive);
    cfg.limits.step_timeout = Duration::from_millis(400);
    let eng = Engine::new(desk.backend(), kill, cfg).with_gate(Arc::new(SlowGate {
        desk: desk.clone(),
        wait: Duration::from_millis(600),
        change: |_| {},
    }));
    let step = Step::new(click(editor(), q(Role::Button, "Save")));
    let r = eng.run(&[step], RunOptions::default());
    assert!(r.error.is_none(), "{r:#?}");
    assert_eq!(button_events(&desk), 2);
}

#[test]
fn a_window_that_opens_during_the_pointer_movement_gets_no_click() {
    let desk = MockDesktop::new();
    desk.add_editor();
    let mut cfg = config(Mode::Drive);
    cfg.pointer_move = Duration::from_millis(500);
    let (eng, _) = engine(&desk, cfg);
    let other = desk.clone();
    let opener = thread::spawn(move || {
        while !other
            .events()
            .iter()
            .any(|e| matches!(e, MockEvent::PointerMove(_)))
        {
            thread::sleep(Duration::from_millis(1));
        }
        other.add_window("Allow?", "sky", 1, Rect::new(150, 150, 200, 200), vec![]);
    });
    let r = eng.run(&[click_at(200, 200)], RunOptions::default());
    opener.join().unwrap();
    assert_eq!(r.error, Some(AutomationError::SelfTarget), "{r:#?}");
    assert_eq!(button_events(&desk), 0);
}

#[test]
fn typing_into_a_terminal_asks_for_code_execution() {
    // R-49: a remembered permission to type must not become a shell.
    let desk = MockDesktop::new();
    desk.add_window("user@host", "xterm", 77, Rect::new(0, 0, 600, 400), vec![]);
    let terminal = WindowSelector::title("user@host");
    let (eng, gate) = engine(&desk, config(Mode::Drive));
    let r = eng.run(
        &[
            Step::new(Action::TypeText {
                text: "id".into(),
                target: None,
            })
            .guard(terminal.clone()),
            Step::new(Action::PressKey {
                chord: "enter".parse().unwrap(),
            })
            .guard(terminal),
        ],
        RunOptions::default(),
    );
    assert!(r.error.is_none(), "{r:#?}");
    let log = gate.log.lock().unwrap();
    let input: Vec<_> = log
        .iter()
        .filter(|r| r.capability == Capability::Input)
        .map(|r| (r.permission, r.app.as_deref()))
        .collect();
    assert_eq!(input, [("shell.execute", Some("xterm")); 2]);
}
