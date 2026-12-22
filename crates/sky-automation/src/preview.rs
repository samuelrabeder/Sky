//! Human-readable previews of steps, shown before anything happens.

use serde::{Deserialize, Serialize};

use crate::action::{Action, Capability, RegionSpec, Target};
use crate::geometry::{Point, Rect};
use crate::model::{ElementAction, WindowInfo};

/// Longest text excerpt shown in a preview.
const EXCERPT: usize = 60;

/// The window a step will act on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowRef {
    pub id: String,
    pub title: String,
    pub app_name: Option<String>,
}

impl From<&WindowInfo> for WindowRef {
    fn from(w: &WindowInfo) -> Self {
        Self {
            id: w.id.0.clone(),
            title: w.title.clone(),
            app_name: w.app_name.clone(),
        }
    }
}

/// What a step is going to do, resolved against the current desktop where
/// possible.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub step: usize,
    pub action: String,
    /// One sentence, e.g. `Click button "Save" in "Untitled - Editor"`.
    pub summary: String,
    pub details: Vec<String>,
    pub capability: Option<Capability>,
    pub window: Option<WindowRef>,
    /// Screen area to highlight (target element or window).
    pub highlight: Option<Rect>,
    /// Exact pointer position for pointer actions.
    pub point: Option<Point>,
    /// The engine can undo this step.
    pub reversible: bool,
    pub dry_run: bool,
    /// Why the target could not be resolved for the preview, if it could
    /// not.
    pub unresolved: Option<String>,
}

impl Preview {
    pub fn new(step: usize, action: &Action, dry_run: bool) -> Self {
        Self {
            step,
            action: action.name().to_string(),
            summary: summarize(action),
            details: Vec::new(),
            capability: action.capability(),
            window: None,
            highlight: None,
            point: None,
            reversible: is_reversible(action),
            dry_run,
            unresolved: None,
        }
    }
}

/// Actions the engine records an inverse for.
pub fn is_reversible(action: &Action) -> bool {
    matches!(
        action,
        Action::FocusWindow { .. }
            | Action::SetWindowBounds { .. }
            | Action::MoveWindow { .. }
            | Action::MoveWindowToMonitor { .. }
            | Action::WriteClipboard { .. }
            | Action::OpenApp { .. }
            | Action::Element {
                action: ElementAction::SetValue | ElementAction::Toggle,
                ..
            }
    )
}

/// Shortens untrusted or long text for display and makes control
/// characters visible.
pub fn excerpt(text: &str) -> String {
    let mut out: String = text
        .chars()
        .take(EXCERPT)
        .map(|c| match c {
            '\n' => '⏎',
            '\t' => '⇥',
            c if c.is_control() => '�',
            c => c,
        })
        .collect();
    if text.chars().count() > EXCERPT {
        out.push('…');
    }
    out
}

fn target(t: &Target) -> String {
    match t {
        Target::Point { x, y } => format!("({x}, {y})"),
        Target::Element { window, query } => {
            format!("{} in {}", query.describe(), window.describe())
        }
        Target::WindowRelative { window, x, y } => {
            format!("offset ({x}, {y}) in {}", window.describe())
        }
    }
}

fn region(r: &RegionSpec) -> String {
    match r {
        RegionSpec::Screen => "all screens".into(),
        RegionSpec::Monitor { id } => format!("monitor {id}"),
        RegionSpec::Window { window } => window.describe(),
        RegionSpec::Element { window, query } => {
            format!("{} in {}", query.describe(), window.describe())
        }
        RegionSpec::Rect { rect } => {
            format!("{}×{} at ({}, {})", rect.width, rect.height, rect.x, rect.y)
        }
    }
}

/// One-line description that needs no backend.
pub fn summarize(action: &Action) -> String {
    match action {
        Action::ListMonitors => "List monitors".into(),
        Action::ListWindows => "List open windows".into(),
        Action::InspectWindow { window, .. } => {
            format!("Read the controls of {}", window.describe())
        }
        Action::FindElements { window, query } => {
            format!("Find {} in {}", query.describe(), window.describe())
        }
        Action::SelectRegion { region: r } => format!("Select {}", region(r)),
        Action::Capture { region: r } => format!("Take a screenshot of {}", region(r)),
        Action::Ocr { region: r } => format!("Read text on {}", region(r)),
        Action::ReadClipboard => "Read the clipboard".into(),
        Action::OpenApp { program, args } => {
            if args.is_empty() {
                format!("Open {}", excerpt(program))
            } else {
                format!("Open {} with {} argument(s)", excerpt(program), args.len())
            }
        }
        Action::CloseApp { window } => format!("Quit the application of {}", window.describe()),
        Action::FocusWindow { window } => format!("Bring {} to the front", window.describe()),
        Action::CloseWindow { window } => format!("Close {}", window.describe()),
        Action::SetWindowBounds { window, bounds } => format!(
            "Move {} to ({}, {}) and resize to {}×{}",
            window.describe(),
            bounds.x,
            bounds.y,
            bounds.width,
            bounds.height
        ),
        Action::MoveWindow { window, to } => {
            format!("Move {} to ({}, {})", window.describe(), to.x, to.y)
        }
        Action::MoveWindowToMonitor { window, monitor_id } => {
            format!("Move {} to monitor {monitor_id}", window.describe())
        }
        Action::Element {
            window,
            query,
            action,
            value,
        } => {
            let verb = match action {
                ElementAction::Invoke => "Press",
                ElementAction::Focus => "Focus",
                ElementAction::SetValue => "Set the value of",
                ElementAction::Toggle => "Toggle",
                ElementAction::Expand => "Expand",
                ElementAction::Collapse => "Collapse",
                ElementAction::Select => "Select",
                ElementAction::ScrollIntoView => "Scroll to",
            };
            let mut s = format!("{verb} {} in {}", query.describe(), window.describe());
            if let Some(v) = value {
                s.push_str(&format!(" to \"{}\"", excerpt(v)));
            }
            s
        }
        Action::TypeText { text, target: t } => {
            let into = t
                .as_ref()
                .map(|t| format!(" into {} in {}", t.query.describe(), t.window.describe()))
                .unwrap_or_default();
            format!("Type \"{}\"{into}", excerpt(text))
        }
        Action::PressKey { chord } => format!("Press {chord}"),
        Action::MoveMouse { to } => format!("Move the pointer to {}", target(to)),
        Action::Click {
            target: t,
            button,
            count,
        } => {
            let kind = match count {
                2 => "Double-click",
                3 => "Triple-click",
                _ => "Click",
            };
            let b = match button {
                crate::action::MouseButton::Left => "",
                crate::action::MouseButton::Right => " (right button)",
                crate::action::MouseButton::Middle => " (middle button)",
            };
            format!("{kind} {}{b}", target(t))
        }
        Action::Scroll { target: t, dx, dy } => {
            let mut dirs = Vec::new();
            if *dy != 0 {
                dirs.push(format!(
                    "{} {} line(s)",
                    if *dy > 0 { "down" } else { "up" },
                    dy.abs()
                ));
            }
            if *dx != 0 {
                dirs.push(format!(
                    "{} {} line(s)",
                    if *dx > 0 { "right" } else { "left" },
                    dx.abs()
                ));
            }
            let at = t
                .as_ref()
                .map(|t| format!(" at {}", target(t)))
                .unwrap_or_default();
            format!("Scroll {}{at}", dirs.join(" and "))
        }
        Action::Drag { from, to, .. } => format!("Drag from {} to {}", target(from), target(to)),
        Action::WriteClipboard { text } => {
            format!("Put \"{}\" on the clipboard", excerpt(text))
        }
        Action::Wait { ms } => format!("Wait {ms} ms"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ElementQuery, Role, WindowSelector};

    #[test]
    fn summaries_are_readable_and_bounded() {
        let a = Action::Click {
            target: Target::Element {
                window: WindowSelector::title("Editor"),
                query: ElementQuery::by_name(Role::Button, "Save"),
            },
            button: crate::action::MouseButton::Left,
            count: 2,
        };
        assert_eq!(
            summarize(&a),
            "Double-click button \"Save\" in window \"Editor\""
        );
        let long = Action::TypeText {
            text: "x\n".repeat(100),
            target: None,
        };
        let s = summarize(&long);
        assert!(s.contains('⏎') && s.ends_with("…\""));
        assert!(s.chars().count() < 80);
        assert_eq!(excerpt("a\u{1b}b"), "a�b");
    }

    #[test]
    fn reversibility() {
        assert!(is_reversible(&Action::WriteClipboard { text: "x".into() }));
        assert!(!is_reversible(&Action::PressKey {
            chord: "enter".parse().unwrap()
        }));
        assert!(!is_reversible(&Action::CloseWindow {
            window: WindowSelector::title("x")
        }));
    }
}
