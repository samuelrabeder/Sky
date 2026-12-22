//! Executing one step: preview, permission, guards, the backend call, undo
//! and verification.

use std::time::{Duration, Instant};

use crate::action::{Action, Capability, Expectation, FocusGuard, MouseButton, Step};
use crate::backend::{Ctx, InputBackend};
use crate::error::{AutomationError, Result};
use crate::geometry::{Point, Rect};
use crate::model::{ElementAction, ElementQuery, WindowInfo, WindowSelector};
use crate::policy::Facts;
use crate::preview::{Preview, WindowRef};

use super::resolve::Resolved;
use super::verify::{self, VerificationResult};
use super::{Engine, GateParams, Grants, Outcome, RunEvent, RunState, UndoEntry};

/// Largest number of elements `FindElements` returns.
const MAX_FOUND: usize = 200;

/// A target found longer ago than this is looked up again right before the action. A remembered
/// permission answers at once and stays below it; a question to the user does not.
const TARGET_MAX_AGE: Duration = Duration::from_millis(250);

/// What resolution found for the preview and the action.
#[derive(Default)]
struct Plan {
    window: Option<WindowInfo>,
    element: Option<crate::model::Element>,
    point: Option<Point>,
    point_to: Option<Point>,
    region: Option<Rect>,
    bounds_to: Option<Rect>,
}

impl Plan {
    /// Whether `now` is still what the user was shown in `self`. The same thing at another place is
    /// fine, another window title or another field is not.
    fn check_same_target(&self, now: &Plan) -> Result<()> {
        let changed = |what: &str, was: &str, is: &str| {
            Err(AutomationError::TargetChanged(format!(
                "{what} was \"{}\", now \"{}\"",
                crate::preview::excerpt(was),
                crate::preview::excerpt(is)
            )))
        };
        if let (Some(a), Some(b)) = (&self.window, &now.window) {
            if a.id != b.id || a.title != b.title || a.app_name != b.app_name {
                return changed("the window", &a.title, &b.title);
            }
        }
        if let (Some(a), Some(b)) = (&self.element, &now.element) {
            if a.role != b.role || a.name != b.name {
                return changed(
                    "the element",
                    a.name.as_deref().unwrap_or(""),
                    b.name.as_deref().unwrap_or(""),
                );
            }
        }
        Ok(())
    }
}

fn need<T: ?Sized>(o: Option<&std::sync::Arc<T>>, cap: Capability) -> Result<&std::sync::Arc<T>> {
    o.ok_or(AutomationError::NoBackend(cap))
}

impl Engine {
    fn resolve_plan(&self, st: &RunState, g: &mut Grants, action: &Action) -> Result<Plan> {
        let mut plan = Plan::default();
        let pointer = |plan: &mut Plan, r: Resolved, to: bool| {
            if to {
                plan.point_to = Some(r.point);
            } else {
                plan.point = Some(r.point);
                if plan.window.is_none() {
                    plan.window = r.window;
                }
                if plan.element.is_none() {
                    plan.element = r.element;
                }
            }
        };
        match action {
            Action::InspectWindow { window, .. }
            | Action::FindElements { window, .. }
            | Action::CloseApp { window }
            | Action::FocusWindow { window }
            | Action::CloseWindow { window } => {
                plan.window = Some(self.resolve_window(st, g, action, window)?);
            }
            Action::SetWindowBounds { window, bounds } => {
                plan.window = Some(self.resolve_window(st, g, action, window)?);
                plan.bounds_to = Some(*bounds);
            }
            Action::MoveWindow { window, to } => {
                let w = self.resolve_window(st, g, action, window)?;
                plan.bounds_to = Some(Rect::new(to.x, to.y, w.bounds.width, w.bounds.height));
                plan.window = Some(w);
            }
            Action::MoveWindowToMonitor { window, monitor_id } => {
                let w = self.resolve_window(st, g, action, window)?;
                let mons = self.monitors(st, g, action)?;
                let m = mons
                    .iter()
                    .find(|m| &m.id == monitor_id)
                    .ok_or_else(|| AutomationError::NotFound(format!("monitor {monitor_id}")))?;
                plan.bounds_to = Some(fit_into(w.bounds, m.work_area.unwrap_or(m.bounds)));
                plan.window = Some(w);
            }
            Action::Element { window, query, .. } => {
                let w = self.resolve_window(st, g, action, window)?;
                plan.element = Some(self.resolve_element(st, g, action, &w, query)?);
                plan.window = Some(w);
            }
            Action::TypeText {
                target: Some(t), ..
            } => {
                let w = self.resolve_window(st, g, action, &t.window)?;
                plan.element = Some(self.resolve_element(st, g, action, &w, &t.query)?);
                plan.window = Some(w);
            }
            Action::MoveMouse { to: t } | Action::Click { target: t, .. } => {
                let r = self.resolve_target(st, g, action, t)?;
                pointer(&mut plan, r, false);
            }
            Action::Scroll {
                target: Some(t), ..
            } => {
                let r = self.resolve_target(st, g, action, t)?;
                pointer(&mut plan, r, false);
            }
            Action::Drag { from, to, .. } => {
                let a = self.resolve_target(st, g, action, from)?;
                pointer(&mut plan, a, false);
                let b = self.resolve_target(st, g, action, to)?;
                pointer(&mut plan, b, true);
            }
            Action::SelectRegion { region }
            | Action::Capture { region }
            | Action::Ocr { region } => {
                let (r, w) = self.resolve_region(st, g, action, region)?;
                plan.region = Some(r);
                plan.window = w;
            }
            _ => {}
        }
        // Input without a target goes to the window in front, or under the pointer. Naming it lets
        // the question and the permission say which application receives it.
        let input = action.is_keyboard_input() || action.is_pointer_input();
        if input && plan.window.is_none() && !self.config.dry_run && self.backend.windows.is_some()
        {
            plan.window = match plan.point {
                Some(p) => self.top_window_at(st, g, action, p)?,
                None => self.focused_window(st, g, action)?,
            };
        }
        Ok(plan)
    }

    fn fill_preview(preview: &mut Preview, plan: &Plan) {
        if let Some(w) = &plan.window {
            preview.window = Some(WindowRef::from(w));
            preview.highlight = Some(w.bounds);
            preview.details.push(format!(
                "Window: \"{}\"{}",
                crate::preview::excerpt(&w.title),
                w.app_name
                    .as_deref()
                    .map(|a| format!(" ({a})"))
                    .unwrap_or_default()
            ));
        }
        if let Some(e) = &plan.element {
            if let Some(b) = e.bounds {
                preview.highlight = Some(b);
            }
            preview.details.push(format!(
                "Element: {:?} \"{}\"",
                e.role,
                crate::preview::excerpt(e.name.as_deref().unwrap_or(""))
            ));
        }
        if let Some(r) = plan.region {
            preview.highlight = Some(r);
        }
        if let Some(b) = plan.bounds_to {
            preview.details.push(format!(
                "New bounds: {}×{} at ({}, {})",
                b.width, b.height, b.x, b.y
            ));
        }
        preview.point = plan.point;
        if let Some(p) = plan.point_to {
            preview.details.push(format!("Drop at ({}, {})", p.x, p.y));
        }
    }
}

pub(super) fn execute(
    engine: &Engine,
    st: &mut RunState,
    step: &Step,
    preview: &mut Preview,
    g: &mut Grants,
    verification: &mut Vec<VerificationResult>,
) -> Result<Option<Outcome>> {
    let action = &step.action;
    let dry = engine.config.dry_run;

    // 4. Resolution and preview.
    let resolved = engine.with_wait(st, step.wait_for_target_ms, || {
        engine.resolve_plan(st, g, action)
    });
    let mut plan = match resolved {
        Ok(p) => p,
        Err(
            e @ (AutomationError::NotFound(_)
            | AutomationError::Ambiguous { .. }
            | AutomationError::Denied(_)
            | AutomationError::NoBackend(_)
            | AutomationError::Unsupported { .. }),
        ) if dry => {
            preview.unresolved = Some(e.to_string());
            engine.emit(RunEvent::StepPreview {
                run_id: st.run_id,
                preview: preview.clone(),
            });
            return Ok(None);
        }
        Err(e) => return Err(e),
    };
    let resolved_at = Instant::now();
    Engine::fill_preview(preview, &plan);

    // Facts for the gate.
    let mut facts = Facts {
        destructive: matches!(action, Action::CloseWindow { .. } | Action::CloseApp { .. }),
        ..Facts::default()
    };
    match action {
        Action::PressKey { chord } => facts.key_chord = Some(chord.to_string()),
        Action::TypeText { text, .. } | Action::WriteClipboard { text } => {
            facts.text_len = Some(text.chars().count())
        }
        _ => {}
    }

    let input_action = action.is_keyboard_input() || action.is_pointer_input();
    let guard = step.effective_guard().cloned();
    if input_action && guard.is_none() {
        if !engine.config.allow_unguarded_input {
            return Err(AutomationError::Invalid(match step.focus_guard {
                FocusGuard::Unguarded => "unguarded input is disabled".into(),
                _ => "keyboard and pointer input need a focus guard: name the window that must be in front".into(),
            }));
        }
        facts.unguarded_input = true;
        preview.details.push("No focus check for this step".into());
    }

    check_element(action, &plan)?;
    if matches!(action, Action::TypeText { target: None, .. }) && !dry {
        match focused_element_secure(engine, st, g, action) {
            Some(true) => return Err(AutomationError::SecureField),
            Some(false) => {}
            None => facts.secure_state_unknown = true,
        }
    }

    engine.emit(RunEvent::StepPreview {
        run_id: st.run_id,
        preview: preview.clone(),
    });

    // 5. Dry run ends here.
    if dry {
        return Ok(None);
    }
    let Some(cap) = action.capability() else {
        if let Action::Wait { ms } = action {
            let wanted = Duration::from_millis(*ms);
            let remaining = st
                .deadline
                .saturating_duration_since(std::time::Instant::now());
            super::interruptible_sleep(st, wanted.min(remaining))?;
            if wanted > remaining {
                return Err(AutomationError::Limit {
                    kind: crate::error::LimitKind::RunTime,
                    detail: "run time limit reached".into(),
                });
            }
        }
        return Ok(Some(Outcome::None));
    };

    // 6. Permission for the action itself.
    let app = match action {
        Action::OpenApp { program, .. } => Some(program_name(program)),
        _ => plan.window.as_ref().and_then(|w| w.app_name.clone()),
    };
    let params = GateParams {
        capability: cap,
        action,
        app,
        summary: preview.summary.clone(),
        preview: Some(preview),
        facts,
    };
    // Mint the grant now (asks the gate) so that the guard checks below run
    // as close to the action as possible.
    engine.ctx(st, g, params, engine.step_deadline())?;
    // The time budget starts after the answer, not while the question is open.
    let deadline = engine.step_deadline();

    // 7. Baselines for change detection.
    let mut baselines = Vec::new();
    for e in &step.expect {
        baselines.push(match e {
            Expectation::RegionChanged { region } => {
                Some(verify::capture_region(engine, st, g, action, region)?)
            }
            _ => None,
        });
    }

    // The question may have been open for a while. Look the target up again, so that the action
    // goes to what was approved and to where it is now (review item R-48).
    if resolved_at.elapsed() > TARGET_MAX_AGE {
        let now = engine.resolve_plan(st, g, action)?;
        plan.check_same_target(&now)?;
        check_element(action, &now)?;
        if matches!(action, Action::TypeText { target: None, .. })
            && focused_element_secure(engine, st, g, action) == Some(true)
        {
            return Err(AutomationError::SecureField);
        }
        plan = now;
    }

    // Focus guard and pointer watchdog, immediately before acting.
    if input_action {
        if let Some(sel) = &guard {
            check_focus(engine, st, g, action, sel)?;
        } else if engine.backend.windows.is_some() {
            if let Some(f) = engine.focused_window(st, g, action)? {
                if f.is_sky && action.is_keyboard_input() {
                    return Err(AutomationError::SelfTarget);
                }
            }
        }
    }

    // Pointer hit test (review item R-17): the click goes to whatever window is on top at the
    // point. If that is one of Sky's own windows (an always-on-top permission question, say) the
    // action would approve itself; if the step names a window, something else covers it.
    // Without a window list that cannot be checked, so there is no pointer input (R-31).
    if action.is_pointer_input() {
        need(engine.backend.windows.as_ref(), Capability::ObserveWindows)?;
        for p in [plan.point, plan.point_to].into_iter().flatten() {
            check_pointer_target(engine, st, g, action, p, guard.as_ref())?;
        }
    }

    // 8. The action. `ctx` re-verifies the authorisation.
    let ctx = engine.ctx(st, g, GateParams::read(cap, action, ""), deadline)?;
    let outcome = act(engine, st, g, step, &plan, &ctx)?;

    // 9. Verification.
    if !step.expect.is_empty() {
        super::interruptible_sleep(st, engine.config.settle)?;
        let timeout = step
            .verify_timeout_ms
            .map(Duration::from_millis)
            .unwrap_or(engine.config.verify_timeout);
        let results = verify::verify(engine, st, g, action, &step.expect, &baselines, timeout)?;
        let failed: Vec<String> = results
            .iter()
            .filter(|r| !r.ok)
            .map(|r| r.detail.clone())
            .collect();
        *verification = results;
        if !failed.is_empty() {
            return Err(AutomationError::VerificationFailed(failed.join("; ")));
        }
    }
    Ok(Some(outcome))
}

/// Refuses protected fields and actions the element does not offer.
fn check_element(action: &Action, plan: &Plan) -> Result<()> {
    let Some(e) = &plan.element else {
        return Ok(());
    };
    let writes = matches!(
        action,
        Action::TypeText { .. }
            | Action::Element {
                action: ElementAction::SetValue,
                ..
            }
    );
    if writes && e.state.secure {
        return Err(AutomationError::SecureField);
    }
    if let Action::Element { action: ea, .. } = action {
        if !e.actions.contains(ea) {
            return Err(AutomationError::unsupported(
                format!("{ea:?}"),
                "the element does not offer this action",
            ));
        }
    }
    Ok(())
}

/// `Some(true)` if the focused element is protected, `None` if unknown.
fn focused_element_secure(
    engine: &Engine,
    st: &RunState,
    g: &mut Grants,
    action: &Action,
) -> Option<bool> {
    let ab = engine.backend.accessibility.as_ref()?;
    let ctx = engine
        .ctx(
            st,
            g,
            GateParams::read(Capability::ObserveUi, action, "Check the focused field"),
            engine.step_deadline(),
        )
        .ok()?;
    match ab.focused_element(&ctx) {
        Ok(Some(e)) => Some(e.state.secure),
        _ => None,
    }
}

fn check_focus(
    engine: &Engine,
    st: &RunState,
    g: &mut Grants,
    action: &Action,
    sel: &WindowSelector,
) -> Result<()> {
    let focused = engine.focused_window(st, g, action)?;
    match focused {
        None => Err(AutomationError::FocusMismatch {
            expected: sel.describe(),
            actual: "no focused window".into(),
        }),
        Some(f) if f.is_sky => Err(AutomationError::FocusMismatch {
            expected: sel.describe(),
            actual: "Sky".into(),
        }),
        Some(f) if !sel.matches(&f) => Err(AutomationError::FocusMismatch {
            expected: sel.describe(),
            actual: format!("\"{}\"", crate::preview::excerpt(&f.title)),
        }),
        Some(_) => Ok(()),
    }
}

/// Refuses a pointer action whose point lies under a Sky window, or under a window other than the
/// one the step is guarded to.
fn check_pointer_target(
    engine: &Engine,
    st: &RunState,
    g: &mut Grants,
    action: &Action,
    p: Point,
    guard: Option<&WindowSelector>,
) -> Result<()> {
    match engine.top_window_at(st, g, action, p)? {
        Some(top) if top.is_sky => Err(AutomationError::SelfTarget),
        Some(top) => match guard {
            Some(sel) if !sel.matches(&top) => Err(AutomationError::FocusMismatch {
                expected: sel.describe(),
                actual: format!("covered by \"{}\"", crate::preview::excerpt(&top.title)),
            }),
            _ => Ok(()),
        },
        None => Ok(()),
    }
}

fn program_name(program: &str) -> String {
    std::path::Path::new(program)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(program)
        .to_string()
}

/// Keeps the size where it fits and centres the window in `area`.
pub(crate) fn fit_into(win: Rect, area: Rect) -> Rect {
    let w = win.width.min(area.width);
    let h = win.height.min(area.height);
    let x = i64::from(area.x) + i64::from((area.width - w) / 2);
    let y = i64::from(area.y) + i64::from((area.height - h) / 2);
    Rect::new(x as i32, y as i32, w, h)
}

fn act(
    engine: &Engine,
    st: &mut RunState,
    g: &mut Grants,
    step: &Step,
    plan: &Plan,
    ctx: &Ctx,
) -> Result<Outcome> {
    let action = &step.action;
    let b = &engine.backend;
    let window = || {
        plan.window
            .clone()
            .ok_or_else(|| AutomationError::NotFound("window".into()))
    };
    match action {
        Action::ListMonitors => Ok(Outcome::Monitors(
            need(b.windows.as_ref(), Capability::ObserveWindows)?.monitors(ctx)?,
        )),
        Action::ListWindows => {
            let (visible, _) = engine.windows_all(st, g, action)?;
            Ok(Outcome::Windows(visible))
        }
        Action::InspectWindow { max_depth, .. } => {
            let w = window()?;
            Ok(Outcome::Tree(engine.tree(st, g, action, &w, *max_depth)?))
        }
        Action::FindElements { query, .. } => {
            let w = window()?;
            let tree = engine.tree(st, g, action, &w, None)?;
            let found = tree
                .find_all(query)
                .take(MAX_FOUND)
                .map(|e| {
                    let mut e = e.clone();
                    e.children.clear();
                    e
                })
                .collect();
            Ok(Outcome::Elements(found))
        }
        Action::SelectRegion { .. } => {
            Ok(Outcome::Region(plan.region.ok_or_else(|| {
                AutomationError::NotFound("region".into())
            })?))
        }
        Action::Capture { .. } | Action::Ocr { .. } => {
            let rect = plan
                .region
                .ok_or_else(|| AutomationError::NotFound("region".into()))?;
            let mut img =
                need(b.capture.as_ref(), Capability::ScreenCapture)?.capture(ctx, rect)?;
            verify::mask_excluded(engine, st, g, action, &mut img)?;
            if let Action::Ocr { .. } = action {
                let ocr = b.ocr.as_ref().ok_or_else(|| {
                    AutomationError::unsupported("OCR", "no OCR engine is installed")
                })?;
                let mut words = ocr.recognize(ctx, &img)?;
                for w in &mut words {
                    w.bounds.x = w.bounds.x.saturating_add(img.origin.x);
                    w.bounds.y = w.bounds.y.saturating_add(img.origin.y);
                }
                Ok(Outcome::Ocr { image: img, words })
            } else {
                Ok(Outcome::Image(img))
            }
        }
        Action::ReadClipboard => Ok(Outcome::Clipboard(
            need(b.clipboard.as_ref(), Capability::ClipboardRead)?.read_text(ctx)?,
        )),
        Action::OpenApp { program, args } => {
            let pid = need(b.apps.as_ref(), Capability::AppControl)?.launch(ctx, program, args)?;
            record(
                st,
                format!("Quit {} (started by this run)", program_name(program)),
                {
                    Step::new(Action::CloseApp {
                        window: WindowSelector {
                            pid: Some(pid),
                            ..WindowSelector::default()
                        },
                    })
                },
            );
            Ok(Outcome::Launched { pid })
        }
        Action::CloseApp { .. } => {
            let w = window()?;
            let pid = w.pid.ok_or_else(|| {
                AutomationError::unsupported("CloseApp", "the window's process is unknown")
            })?;
            if engine.config.own_pids.contains(&pid) {
                return Err(AutomationError::SelfTarget);
            }
            need(b.apps.as_ref(), Capability::AppControl)?.quit(ctx, pid)?;
            Ok(Outcome::None)
        }
        Action::FocusWindow { .. } => {
            let w = window()?;
            let previous = engine.focused_window(st, g, action).ok().flatten();
            need(b.windows.as_ref(), Capability::WindowControl)?.focus(ctx, &w.id)?;
            if let Some(p) = previous.filter(|p| p.id != w.id && !p.is_sky) {
                record(
                    st,
                    format!(
                        "Bring \"{}\" back to the front",
                        crate::preview::excerpt(&p.title)
                    ),
                    Step::new(Action::FocusWindow {
                        window: WindowSelector::id(p.id),
                    }),
                );
            }
            Ok(Outcome::None)
        }
        Action::CloseWindow { .. } => {
            let w = window()?;
            need(b.windows.as_ref(), Capability::WindowControl)?.close(ctx, &w.id)?;
            Ok(Outcome::None)
        }
        Action::SetWindowBounds { .. }
        | Action::MoveWindow { .. }
        | Action::MoveWindowToMonitor { .. } => {
            let w = window()?;
            let to = plan
                .bounds_to
                .ok_or_else(|| AutomationError::Invalid("no target bounds".into()))?;
            need(b.windows.as_ref(), Capability::WindowControl)?.set_bounds(ctx, &w.id, to)?;
            record(
                st,
                format!(
                    "Restore the position of \"{}\"",
                    crate::preview::excerpt(&w.title)
                ),
                Step::new(Action::SetWindowBounds {
                    window: WindowSelector::id(w.id.clone()),
                    bounds: w.bounds,
                }),
            );
            Ok(Outcome::None)
        }
        Action::Element {
            query,
            action: ea,
            value,
            ..
        } => {
            let w = window()?;
            let e = plan
                .element
                .as_ref()
                .ok_or_else(|| AutomationError::NotFound(query.describe()))?;
            let ab = need(b.accessibility.as_ref(), Capability::ElementControl)?;
            ab.perform(ctx, &w, &e.id, *ea, value.as_deref())?;
            let undo_query = ElementQuery {
                id: None,
                ..query.clone()
            };
            match ea {
                ElementAction::SetValue => {
                    if let Some(old) = e.value.clone().filter(|_| !e.state.secure) {
                        record(
                            st,
                            format!("Restore the previous value of {}", query.describe()),
                            Step::new(Action::Element {
                                window: WindowSelector::id(w.id.clone()),
                                query: undo_query,
                                action: ElementAction::SetValue,
                                value: Some(old),
                            }),
                        );
                    }
                }
                ElementAction::Toggle => record(
                    st,
                    format!("Toggle {} back", query.describe()),
                    Step::new(Action::Element {
                        window: WindowSelector::id(w.id.clone()),
                        query: undo_query,
                        action: ElementAction::Toggle,
                        value: None,
                    }),
                ),
                _ => {}
            }
            Ok(Outcome::None)
        }
        Action::TypeText { text, target } => {
            let input = need(b.input.as_ref(), Capability::Input)?;
            st.input_used = true;
            if target.is_some() {
                focus_element(engine, st, g, step, plan, ctx, input.as_ref())?;
            }
            input.type_text(ctx, text)?;
            Ok(Outcome::None)
        }
        Action::PressKey { chord } => {
            let input = need(b.input.as_ref(), Capability::Input)?;
            st.input_used = true;
            watchdog(engine, st, ctx, input.as_ref())?;
            input.key(ctx, chord)?;
            Ok(Outcome::None)
        }
        Action::MoveMouse { .. } => {
            let input = need(b.input.as_ref(), Capability::Input)?;
            st.input_used = true;
            move_pointer(engine, st, ctx, input.as_ref(), point(plan)?)?;
            Ok(Outcome::None)
        }
        Action::Click { button, count, .. } => {
            let input = need(b.input.as_ref(), Capability::Input)?;
            st.input_used = true;
            move_pointer(engine, st, ctx, input.as_ref(), point(plan)?)?;
            recheck_under_pointer(engine, st, g, step, point(plan)?)?;
            click(ctx, input.as_ref(), *button, *count)?;
            Ok(Outcome::None)
        }
        Action::Scroll { target, dx, dy } => {
            let input = need(b.input.as_ref(), Capability::Input)?;
            st.input_used = true;
            if target.is_some() {
                move_pointer(engine, st, ctx, input.as_ref(), point(plan)?)?;
            } else {
                watchdog(engine, st, ctx, input.as_ref())?;
            }
            input.scroll(ctx, *dx, *dy)?;
            Ok(Outcome::None)
        }
        Action::Drag { button, .. } => {
            let input = need(b.input.as_ref(), Capability::Input)?;
            st.input_used = true;
            let to = plan
                .point_to
                .ok_or_else(|| AutomationError::NotFound("drop position".into()))?;
            move_pointer(engine, st, ctx, input.as_ref(), point(plan)?)?;
            recheck_under_pointer(engine, st, g, step, point(plan)?)?;
            input.button(ctx, *button, true)?;
            ctx.sleep(Duration::from_millis(60))?;
            let from = point(plan)?;
            let n = engine.config.drag_steps.max(1);
            let mut expected = from;
            for i in 1..=n {
                let cur = input.pointer_position(ctx)?;
                if cur.distance(expected) > engine.config.pointer_tolerance {
                    return Err(AutomationError::UserInterference);
                }
                let p = lerp(from, to, i, n);
                input.move_pointer(ctx, p)?;
                expected = p;
                ctx.sleep(Duration::from_millis(15))?;
            }
            st.last_pointer = Some(to);
            ctx.sleep(Duration::from_millis(60))?;
            input.button(ctx, *button, false)?;
            Ok(Outcome::None)
        }
        Action::WriteClipboard { text } => {
            let cb = need(b.clipboard.as_ref(), Capability::ClipboardWrite)?;
            // The previous text is kept for undo only if reading is allowed.
            let previous = engine
                .ctx(
                    st,
                    g,
                    GateParams::read(
                        Capability::ClipboardRead,
                        action,
                        "Remember the clipboard so this step can be undone",
                    ),
                    engine.step_deadline(),
                )
                .ok()
                .and_then(|rctx| cb.read_text(&rctx).ok().flatten());
            cb.write_text(ctx, text)?;
            if let Some(prev) = previous {
                record(
                    st,
                    "Restore the previous clipboard text".into(),
                    Step::new(Action::WriteClipboard { text: prev }),
                );
            }
            Ok(Outcome::None)
        }
        Action::Wait { .. } => Ok(Outcome::None),
    }
}

/// The visible pointer movement takes time in which a window can open under the pointer.
fn recheck_under_pointer(
    engine: &Engine,
    st: &RunState,
    g: &mut Grants,
    step: &Step,
    p: Point,
) -> Result<()> {
    if engine.backend.windows.is_none() {
        return Ok(());
    }
    check_pointer_target(engine, st, g, &step.action, p, step.effective_guard())
}

fn point(plan: &Plan) -> Result<Point> {
    plan.point
        .ok_or_else(|| AutomationError::NotFound("pointer target".into()))
}

/// Adds an undo entry for the current step (not during a rollback).
fn record(st: &mut RunState, description: String, inverse: Step) {
    if st.rollback {
        return;
    }
    st.journal.entries.push(UndoEntry {
        step: st.current_step,
        description,
        inverse,
    });
}

fn lerp(a: Point, b: Point, i: u32, n: u32) -> Point {
    let t = f64::from(i) / f64::from(n);
    let x = f64::from(a.x) + (f64::from(b.x) - f64::from(a.x)) * t;
    let y = f64::from(a.y) + (f64::from(b.y) - f64::from(a.y)) * t;
    Point::new(x.round() as i32, y.round() as i32)
}

/// Fails if the pointer is not where the engine left it (the user moved it).
fn watchdog(engine: &Engine, st: &RunState, ctx: &Ctx, input: &dyn InputBackend) -> Result<()> {
    if let Some(last) = st.last_pointer {
        let now = input.pointer_position(ctx)?;
        if now.distance(last) > engine.config.pointer_tolerance {
            return Err(AutomationError::UserInterference);
        }
    }
    Ok(())
}

/// Moves the pointer visibly, stopping if the user moves it.
fn move_pointer(
    engine: &Engine,
    st: &mut RunState,
    ctx: &Ctx,
    input: &dyn InputBackend,
    to: Point,
) -> Result<()> {
    watchdog(engine, st, ctx, input)?;
    let from = input.pointer_position(ctx)?;
    let total = engine.config.pointer_move;
    let n = (total.as_millis() / 10).clamp(1, 100) as u32;
    let pause = total / n;
    let mut expected = from;
    for i in 1..=n {
        ctx.check()?;
        if i > 1 {
            let cur = input.pointer_position(ctx)?;
            if cur.distance(expected) > engine.config.pointer_tolerance {
                return Err(AutomationError::UserInterference);
            }
        }
        let p = lerp(from, to, i, n);
        input.move_pointer(ctx, p)?;
        expected = p;
        if n > 1 {
            ctx.sleep(pause)?;
        }
    }
    st.last_pointer = Some(to);
    Ok(())
}

fn click(ctx: &Ctx, input: &dyn InputBackend, button: MouseButton, count: u8) -> Result<()> {
    for i in 0..count {
        if i > 0 {
            ctx.sleep(Duration::from_millis(40))?;
        }
        input.button(ctx, button, true)?;
        ctx.sleep(Duration::from_millis(20))?;
        input.button(ctx, button, false)?;
    }
    Ok(())
}

/// Puts keyboard focus on the target element: through accessibility when
/// possible, otherwise by clicking its centre.
fn focus_element(
    engine: &Engine,
    st: &mut RunState,
    g: &mut Grants,
    step: &Step,
    plan: &Plan,
    ctx: &Ctx,
    input: &dyn InputBackend,
) -> Result<()> {
    let action = &step.action;
    let w = plan
        .window
        .as_ref()
        .ok_or_else(|| AutomationError::NotFound("window".into()))?;
    let e = plan
        .element
        .as_ref()
        .ok_or_else(|| AutomationError::NotFound("element".into()))?;
    let via_a11y = engine.backend.accessibility.as_ref().filter(|_| {
        e.actions.contains(&ElementAction::Focus) && engine.config.mode >= crate::Mode::Background
    });
    if let Some(ab) = via_a11y {
        let ectx = engine.ctx(
            st,
            g,
            GateParams::read(Capability::ElementControl, action, "Focus the text field"),
            engine.step_deadline(),
        )?;
        ab.perform(&ectx, w, &e.id, ElementAction::Focus, None)?;
    } else {
        let b = e
            .bounds
            .ok_or_else(|| AutomationError::NotFound("screen position of the field".into()))?;
        move_pointer(engine, st, ctx, input, b.center())?;
        click(ctx, input, MouseButton::Left, 1)?;
    }
    ctx.sleep(Duration::from_millis(30))?;
    // Focus may have moved to another window in the meantime.
    check_focus(engine, st, g, action, &WindowSelector::id(w.id.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_into_centres_and_shrinks() {
        let area = Rect::new(1920, 0, 1280, 1024);
        assert_eq!(
            fit_into(Rect::new(0, 0, 400, 300), area),
            Rect::new(2360, 362, 400, 300)
        );
        assert_eq!(
            fit_into(Rect::new(0, 0, 4000, 300), area),
            Rect::new(1920, 362, 1280, 300)
        );
    }

    #[test]
    fn lerp_hits_endpoints() {
        let a = Point::new(0, 0);
        let b = Point::new(100, -50);
        assert_eq!(lerp(a, b, 4, 4), b);
        assert_eq!(lerp(a, b, 2, 4), Point::new(50, -25));
    }

    #[test]
    fn program_names() {
        assert_eq!(program_name("/usr/bin/gedit"), "gedit");
        assert_eq!(program_name("notepad.exe"), "notepad.exe");
    }
}
