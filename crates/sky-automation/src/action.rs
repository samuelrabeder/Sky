//! The action vocabulary: what a plan may ask the engine to do.
//!
//! Actions are plain data. A model's proposal is deserialised into these
//! types and validated; anything that does not parse is dropped, never
//! interpreted. Nothing here executes anything.

use serde::{Deserialize, Serialize};

use crate::geometry::{Point, Rect};
use crate::key::KeyChord;
use crate::model::{ElementAction, ElementQuery, WindowSelector};

/// Upper bound for text typed or put on the clipboard in one action.
pub const MAX_TEXT_LEN: usize = 10_000;
/// Upper bound for the program path and each argument of `OpenApp`.
pub const MAX_ARG_LEN: usize = 4_096;
/// Upper bound for the number of `OpenApp` arguments.
pub const MAX_ARGS: usize = 64;
/// Upper bound for scroll distance in one action, in lines.
pub const MAX_SCROLL: i32 = 200;
/// Upper bound for a single `Wait`.
pub const MAX_WAIT_MS: u64 = 60_000;

/// A permission category. The permission gate decides per capability and
/// target; backends can only be called with a grant for the matching
/// capability.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Capability {
    /// List monitors and windows (titles, applications, positions).
    ObserveWindows,
    /// Read accessibility trees (element names, roles, values).
    ObserveUi,
    /// Capture screen pixels (screenshots, OCR, change detection).
    ScreenCapture,
    ClipboardRead,
    ClipboardWrite,
    /// Act on elements through accessibility APIs (press, set value).
    ElementControl,
    /// Synthetic keyboard and pointer input.
    Input,
    /// Focus, move, resize and close windows.
    WindowControl,
    /// Start and quit applications.
    AppControl,
}

impl Capability {
    /// Capabilities that only read state.
    pub fn is_read_only(self) -> bool {
        matches!(
            self,
            Self::ObserveWindows | Self::ObserveUi | Self::ScreenCapture | Self::ClipboardRead
        )
    }
}

/// How far a run may go. Ordered: `Guide < Background < Drive`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    /// Observe and explain only; no state changes.
    Guide,
    /// Act on elements through accessibility APIs and the clipboard, without
    /// moving the real pointer or typing.
    Background,
    /// Real keyboard and pointer input, window and application control.
    /// Explicit opt-in.
    Drive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MouseButton {
    #[default]
    Left,
    Right,
    Middle,
}

/// Where pointer actions happen. Element and window-relative targets are
/// resolved to a point immediately before the action.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Target {
    /// Absolute virtual-desktop coordinates.
    Point { x: i32, y: i32 },
    /// The centre of an element.
    Element {
        window: WindowSelector,
        query: ElementQuery,
    },
    /// An offset from the top-left corner of a window.
    WindowRelative {
        window: WindowSelector,
        x: i32,
        y: i32,
    },
}

impl Target {
    pub fn point(x: i32, y: i32) -> Self {
        Self::Point { x, y }
    }

    pub fn window(&self) -> Option<&WindowSelector> {
        match self {
            Target::Point { .. } => None,
            Target::Element { window, .. } | Target::WindowRelative { window, .. } => Some(window),
        }
    }
}

/// A screen region for capture, OCR or region selection.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum RegionSpec {
    /// All monitors.
    Screen,
    Monitor {
        id: String,
    },
    Window {
        window: WindowSelector,
    },
    Element {
        window: WindowSelector,
        query: ElementQuery,
    },
    Rect {
        rect: Rect,
    },
}

/// One thing to do or observe.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "type")]
pub enum Action {
    // ---- observation ----
    ListMonitors,
    ListWindows,
    /// Read a window's accessibility tree.
    InspectWindow {
        window: WindowSelector,
        #[serde(default)]
        max_depth: Option<u32>,
    },
    FindElements {
        window: WindowSelector,
        query: ElementQuery,
    },
    /// Resolve and validate a region (clamped to the screens).
    SelectRegion {
        region: RegionSpec,
    },
    Capture {
        region: RegionSpec,
    },
    Ocr {
        region: RegionSpec,
    },
    ReadClipboard,

    // ---- applications and windows ----
    /// Start a program. No shell is involved; `program` is an executable
    /// path or name, or on macOS an application bundle name.
    OpenApp {
        program: String,
        #[serde(default)]
        args: Vec<String>,
    },
    /// Ask the application owning the matched window to quit gracefully.
    CloseApp {
        window: WindowSelector,
    },
    FocusWindow {
        window: WindowSelector,
    },
    /// Ask a window to close (like its close button). Never force-kills.
    CloseWindow {
        window: WindowSelector,
    },
    SetWindowBounds {
        window: WindowSelector,
        bounds: Rect,
    },
    MoveWindow {
        window: WindowSelector,
        to: Point,
    },
    /// Move a window onto another monitor, keeping its size where it fits.
    MoveWindowToMonitor {
        window: WindowSelector,
        monitor_id: String,
    },

    // ---- elements ----
    Element {
        window: WindowSelector,
        query: ElementQuery,
        action: ElementAction,
        #[serde(default)]
        value: Option<String>,
    },

    // ---- input ----
    /// Type text into the focused element, or into `target` after focusing
    /// it.
    TypeText {
        text: String,
        #[serde(default)]
        target: Option<ElementTarget>,
    },
    PressKey {
        chord: KeyChord,
    },
    MoveMouse {
        to: Target,
    },
    Click {
        target: Target,
        #[serde(default)]
        button: MouseButton,
        #[serde(default = "one")]
        count: u8,
    },
    /// Scroll by lines; positive `dy` scrolls down, positive `dx` right.
    Scroll {
        #[serde(default)]
        target: Option<Target>,
        #[serde(default)]
        dx: i32,
        #[serde(default)]
        dy: i32,
    },
    Drag {
        from: Target,
        to: Target,
        #[serde(default)]
        button: MouseButton,
    },

    // ---- clipboard ----
    WriteClipboard {
        text: String,
    },

    // ---- control flow ----
    Wait {
        ms: u64,
    },
}

fn one() -> u8 {
    1
}

/// An element to type into.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ElementTarget {
    pub window: WindowSelector,
    pub query: ElementQuery,
}

impl Action {
    /// Short machine name (the serde tag).
    pub fn name(&self) -> &'static str {
        match self {
            Action::ListMonitors => "listMonitors",
            Action::ListWindows => "listWindows",
            Action::InspectWindow { .. } => "inspectWindow",
            Action::FindElements { .. } => "findElements",
            Action::SelectRegion { .. } => "selectRegion",
            Action::Capture { .. } => "capture",
            Action::Ocr { .. } => "ocr",
            Action::ReadClipboard => "readClipboard",
            Action::OpenApp { .. } => "openApp",
            Action::CloseApp { .. } => "closeApp",
            Action::FocusWindow { .. } => "focusWindow",
            Action::CloseWindow { .. } => "closeWindow",
            Action::SetWindowBounds { .. } => "setWindowBounds",
            Action::MoveWindow { .. } => "moveWindow",
            Action::MoveWindowToMonitor { .. } => "moveWindowToMonitor",
            Action::Element { .. } => "element",
            Action::TypeText { .. } => "typeText",
            Action::PressKey { .. } => "pressKey",
            Action::MoveMouse { .. } => "moveMouse",
            Action::Click { .. } => "click",
            Action::Scroll { .. } => "scroll",
            Action::Drag { .. } => "drag",
            Action::WriteClipboard { .. } => "writeClipboard",
            Action::Wait { .. } => "wait",
        }
    }

    /// The capability the action itself needs. `None` for `Wait`.
    pub fn capability(&self) -> Option<Capability> {
        use Capability::*;
        Some(match self {
            Action::ListMonitors | Action::ListWindows | Action::SelectRegion { .. } => {
                ObserveWindows
            }
            Action::InspectWindow { .. } | Action::FindElements { .. } => ObserveUi,
            Action::Capture { .. } | Action::Ocr { .. } => ScreenCapture,
            Action::ReadClipboard => ClipboardRead,
            Action::OpenApp { .. } | Action::CloseApp { .. } => AppControl,
            Action::FocusWindow { .. }
            | Action::CloseWindow { .. }
            | Action::SetWindowBounds { .. }
            | Action::MoveWindow { .. }
            | Action::MoveWindowToMonitor { .. } => WindowControl,
            Action::Element { .. } => ElementControl,
            Action::TypeText { .. }
            | Action::PressKey { .. }
            | Action::MoveMouse { .. }
            | Action::Click { .. }
            | Action::Scroll { .. }
            | Action::Drag { .. } => Input,
            Action::WriteClipboard { .. } => ClipboardWrite,
            Action::Wait { .. } => return None,
        })
    }

    /// True for actions that change state on the machine.
    pub fn is_mutating(&self) -> bool {
        self.capability().is_some_and(|c| !c.is_read_only())
    }

    /// The lowest mode that allows the action.
    pub fn required_mode(&self) -> Mode {
        match self.capability() {
            None => Mode::Guide,
            Some(c) if c.is_read_only() => Mode::Guide,
            Some(Capability::ElementControl | Capability::ClipboardWrite) => Mode::Background,
            Some(_) => Mode::Drive,
        }
    }

    /// True for keyboard input that goes to whatever has focus.
    pub fn is_keyboard_input(&self) -> bool {
        matches!(self, Action::TypeText { .. } | Action::PressKey { .. })
    }

    /// True for synthetic pointer input.
    pub fn is_pointer_input(&self) -> bool {
        matches!(
            self,
            Action::MoveMouse { .. }
                | Action::Click { .. }
                | Action::Scroll { .. }
                | Action::Drag { .. }
        )
    }

    /// The window the action addresses, if any.
    pub fn target_window(&self) -> Option<&WindowSelector> {
        match self {
            Action::InspectWindow { window, .. }
            | Action::FindElements { window, .. }
            | Action::CloseApp { window }
            | Action::FocusWindow { window }
            | Action::CloseWindow { window }
            | Action::SetWindowBounds { window, .. }
            | Action::MoveWindow { window, .. }
            | Action::MoveWindowToMonitor { window, .. }
            | Action::Element { window, .. } => Some(window),
            Action::TypeText { target, .. } => target.as_ref().map(|t| &t.window),
            Action::Click { target, .. } | Action::MoveMouse { to: target } => target.window(),
            Action::Scroll { target, .. } => target.as_ref().and_then(Target::window),
            Action::Drag { from, .. } => from.window(),
            Action::Capture { region }
            | Action::Ocr { region }
            | Action::SelectRegion { region } => match region {
                RegionSpec::Window { window } | RegionSpec::Element { window, .. } => Some(window),
                _ => None,
            },
            _ => None,
        }
    }

    /// Structural checks that need no backend. Returns a reason on failure.
    pub fn validate(&self) -> Result<(), String> {
        fn text_ok(t: &str) -> Result<(), String> {
            if t.chars().count() > MAX_TEXT_LEN {
                return Err(format!("text longer than {MAX_TEXT_LEN} characters"));
            }
            Ok(())
        }
        fn window_ok(w: &WindowSelector) -> Result<(), String> {
            if !w.is_constrained() {
                return Err("window selector matches every window".into());
            }
            Ok(())
        }
        fn query_ok(q: &ElementQuery) -> Result<(), String> {
            if !q.is_constrained() {
                return Err("element query matches every element".into());
            }
            Ok(())
        }
        fn target_ok(t: &Target) -> Result<(), String> {
            match t {
                Target::Point { .. } => Ok(()),
                Target::Element { window, query } => {
                    window_ok(window)?;
                    query_ok(query)
                }
                Target::WindowRelative { window, x, y } => {
                    window_ok(window)?;
                    if *x < 0 || *y < 0 {
                        return Err("window-relative offsets must not be negative".into());
                    }
                    Ok(())
                }
            }
        }
        fn region_ok(r: &RegionSpec) -> Result<(), String> {
            match r {
                RegionSpec::Screen => Ok(()),
                RegionSpec::Monitor { id } if id.is_empty() => Err("empty monitor id".into()),
                RegionSpec::Monitor { .. } => Ok(()),
                RegionSpec::Window { window } => window_ok(window),
                RegionSpec::Element { window, query } => {
                    window_ok(window)?;
                    query_ok(query)
                }
                RegionSpec::Rect { rect } if rect.is_empty() => Err("empty rectangle".into()),
                RegionSpec::Rect { .. } => Ok(()),
            }
        }

        match self {
            Action::ListMonitors | Action::ListWindows | Action::ReadClipboard => Ok(()),
            Action::InspectWindow { window, .. } => window_ok(window),
            Action::FindElements { window, query } => {
                window_ok(window)?;
                query_ok(query)
            }
            Action::SelectRegion { region }
            | Action::Capture { region }
            | Action::Ocr { region } => region_ok(region),
            Action::OpenApp { program, args } => {
                if program.trim().is_empty() {
                    return Err("empty program".into());
                }
                if program.len() > MAX_ARG_LEN || args.iter().any(|a| a.len() > MAX_ARG_LEN) {
                    return Err("program or argument too long".into());
                }
                if args.len() > MAX_ARGS {
                    return Err(format!("more than {MAX_ARGS} arguments"));
                }
                if program.contains('\0') || args.iter().any(|a| a.contains('\0')) {
                    return Err("NUL byte in program or argument".into());
                }
                Ok(())
            }
            Action::CloseApp { window }
            | Action::FocusWindow { window }
            | Action::CloseWindow { window }
            | Action::MoveWindow { window, .. } => window_ok(window),
            Action::MoveWindowToMonitor { window, monitor_id } => {
                if monitor_id.is_empty() {
                    return Err("empty monitor id".into());
                }
                window_ok(window)
            }
            Action::SetWindowBounds { window, bounds } => {
                if bounds.width < 20 || bounds.height < 20 {
                    return Err("window bounds smaller than 20×20".into());
                }
                window_ok(window)
            }
            Action::Element {
                window,
                query,
                action,
                value,
            } => {
                window_ok(window)?;
                query_ok(query)?;
                match (action, value) {
                    (ElementAction::SetValue, None) => Err("setValue needs a value".into()),
                    (ElementAction::SetValue, Some(v)) => text_ok(v),
                    (_, Some(_)) => Err("only setValue takes a value".into()),
                    _ => Ok(()),
                }
            }
            Action::TypeText { text, target } => {
                if text.is_empty() {
                    return Err("empty text".into());
                }
                text_ok(text)?;
                if text
                    .chars()
                    .any(|c| c.is_control() && c != '\n' && c != '\t')
                {
                    return Err("text contains control characters".into());
                }
                if let Some(t) = target {
                    window_ok(&t.window)?;
                    query_ok(&t.query)?;
                }
                Ok(())
            }
            Action::PressKey { .. } => Ok(()),
            Action::MoveMouse { to } => target_ok(to),
            Action::Click { target, count, .. } => {
                if !(1..=3).contains(count) {
                    return Err("click count must be 1 to 3".into());
                }
                target_ok(target)
            }
            Action::Scroll { target, dx, dy } => {
                if *dx == 0 && *dy == 0 {
                    return Err("scroll distance is zero".into());
                }
                if dx.abs() > MAX_SCROLL || dy.abs() > MAX_SCROLL {
                    return Err(format!("scroll distance above {MAX_SCROLL} lines"));
                }
                target.as_ref().map_or(Ok(()), target_ok)
            }
            Action::Drag { from, to, .. } => {
                target_ok(from)?;
                target_ok(to)
            }
            Action::WriteClipboard { text } => text_ok(text),
            Action::Wait { ms } => {
                if *ms > MAX_WAIT_MS {
                    return Err(format!("wait longer than {MAX_WAIT_MS} ms"));
                }
                Ok(())
            }
        }
    }
}

/// Which window must be in front when a keyboard or pointer action runs.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum FocusGuard {
    /// Use the action's own target window, if it has one.
    #[default]
    Auto,
    /// This window must be focused.
    Window { window: WindowSelector },
    /// Explicitly unchecked. The gate is told (`Facts::unguarded_input`),
    /// and the engine refuses it unless `EngineConfig::allow_unguarded_input`.
    Unguarded,
}

/// An observable effect expected after an action.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Expectation {
    WindowExists {
        window: WindowSelector,
    },
    WindowGone {
        window: WindowSelector,
    },
    WindowFocused {
        window: WindowSelector,
    },
    WindowBounds {
        window: WindowSelector,
        bounds: Rect,
        #[serde(default = "default_tolerance")]
        tolerance: u32,
    },
    ElementExists {
        window: WindowSelector,
        query: ElementQuery,
    },
    ElementGone {
        window: WindowSelector,
        query: ElementQuery,
    },
    ElementValue {
        window: WindowSelector,
        query: ElementQuery,
        value: String,
    },
    ElementChecked {
        window: WindowSelector,
        query: ElementQuery,
        checked: bool,
    },
    ClipboardText {
        text: String,
    },
    /// Pixels in the region differ from a capture taken before the action.
    RegionChanged {
        region: RegionSpec,
    },
    /// OCR finds the text (case-insensitive) in the region.
    TextVisible {
        region: RegionSpec,
        text: String,
    },
}

fn default_tolerance() -> u32 {
    8
}

impl Expectation {
    /// The capability needed to check the expectation.
    pub fn capability(&self) -> Capability {
        match self {
            Expectation::WindowExists { .. }
            | Expectation::WindowGone { .. }
            | Expectation::WindowFocused { .. }
            | Expectation::WindowBounds { .. } => Capability::ObserveWindows,
            Expectation::ElementExists { .. }
            | Expectation::ElementGone { .. }
            | Expectation::ElementValue { .. }
            | Expectation::ElementChecked { .. } => Capability::ObserveUi,
            Expectation::ClipboardText { .. } => Capability::ClipboardRead,
            Expectation::RegionChanged { .. } | Expectation::TextVisible { .. } => {
                Capability::ScreenCapture
            }
        }
    }
}

/// One plan step.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    pub action: Action,
    #[serde(default)]
    pub expect: Vec<Expectation>,
    #[serde(default)]
    pub focus_guard: FocusGuard,
    /// How long to wait for the target to appear before failing (only the
    /// lookup is retried, never the action).
    #[serde(default)]
    pub wait_for_target_ms: Option<u64>,
    /// How long verification may poll; defaults to the engine setting.
    #[serde(default)]
    pub verify_timeout_ms: Option<u64>,
    /// Why the planner chose this step (shown in the preview).
    #[serde(default)]
    pub note: Option<String>,
}

impl Step {
    pub fn new(action: Action) -> Self {
        Self {
            action,
            expect: Vec::new(),
            focus_guard: FocusGuard::Auto,
            wait_for_target_ms: None,
            verify_timeout_ms: None,
            note: None,
        }
    }

    pub fn expect(mut self, e: Expectation) -> Self {
        self.expect.push(e);
        self
    }

    pub fn guard(mut self, window: WindowSelector) -> Self {
        self.focus_guard = FocusGuard::Window { window };
        self
    }

    pub fn unguarded(mut self) -> Self {
        self.focus_guard = FocusGuard::Unguarded;
        self
    }

    pub fn wait_for_target(mut self, ms: u64) -> Self {
        self.wait_for_target_ms = Some(ms);
        self
    }

    pub fn note(mut self, n: impl Into<String>) -> Self {
        self.note = Some(n.into());
        self
    }

    /// The window that must be focused, after applying `Auto`.
    pub fn effective_guard(&self) -> Option<&WindowSelector> {
        match &self.focus_guard {
            FocusGuard::Window { window } => Some(window),
            FocusGuard::Unguarded => None,
            FocusGuard::Auto => {
                if self.action.is_keyboard_input() || self.action.is_pointer_input() {
                    self.action.target_window()
                } else {
                    None
                }
            }
        }
    }
}

impl From<Action> for Step {
    fn from(a: Action) -> Self {
        Step::new(a)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deserialises_model_style_json() {
        let json = r#"[
            {"action": {"type": "click", "target": {"kind": "element",
                "window": {"titleContains": "Editor"},
                "query": {"role": "button", "name": "Save"}}}},
            {"action": {"type": "typeText", "text": "hello"}, "focusGuard":
                {"kind": "window", "window": {"titleContains": "Editor"}}},
            {"action": {"type": "pressKey", "chord": {"modifiers": ["control"],
                "key": {"kind": "char", "value": "s"}}}}
        ]"#;
        let steps: Vec<Step> = serde_json::from_str(json).unwrap();
        assert_eq!(steps.len(), 3);
        assert!(matches!(steps[0].action, Action::Click { count: 1, .. }));
        assert_eq!(
            steps[0]
                .effective_guard()
                .unwrap()
                .title_contains
                .as_deref(),
            Some("Editor")
        );
        assert!(steps[2].effective_guard().is_none());
    }

    #[test]
    fn unknown_action_types_are_rejected() {
        let json = r#"{"action": {"type": "runShell", "command": "rm -rf /"}}"#;
        assert!(serde_json::from_str::<Step>(json).is_err());
    }

    #[test]
    fn modes_and_capabilities() {
        assert_eq!(Action::ListWindows.required_mode(), Mode::Guide);
        assert_eq!(Action::Wait { ms: 1 }.required_mode(), Mode::Guide);
        let el = Action::Element {
            window: WindowSelector::title("x"),
            query: ElementQuery::by_name(crate::model::Role::Button, "OK"),
            action: ElementAction::Invoke,
            value: None,
        };
        assert_eq!(el.required_mode(), Mode::Background);
        assert_eq!(
            Action::PressKey {
                chord: "enter".parse().unwrap()
            }
            .required_mode(),
            Mode::Drive
        );
        assert!(Mode::Guide < Mode::Background && Mode::Background < Mode::Drive);
        assert!(!Action::Capture {
            region: RegionSpec::Screen
        }
        .is_mutating());
        assert!(Action::WriteClipboard { text: "x".into() }.is_mutating());
    }

    #[test]
    fn validation_rejects_unsafe_or_vague_actions() {
        let any = WindowSelector::default();
        assert!(Action::FocusWindow {
            window: any.clone()
        }
        .validate()
        .is_err());
        assert!(Action::TypeText {
            text: "a\u{1b}[2J".into(),
            target: None
        }
        .validate()
        .is_err());
        assert!(Action::TypeText {
            text: "x".repeat(MAX_TEXT_LEN + 1),
            target: None
        }
        .validate()
        .is_err());
        assert!(Action::TypeText {
            text: "line\nnext\tcol".into(),
            target: None
        }
        .validate()
        .is_ok());
        assert!(Action::OpenApp {
            program: " ".into(),
            args: vec![]
        }
        .validate()
        .is_err());
        assert!(Action::OpenApp {
            program: "a\0b".into(),
            args: vec![]
        }
        .validate()
        .is_err());
        assert!(Action::Scroll {
            target: None,
            dx: 0,
            dy: 0
        }
        .validate()
        .is_err());
        assert!(Action::Scroll {
            target: None,
            dx: 0,
            dy: MAX_SCROLL + 1
        }
        .validate()
        .is_err());
        assert!(Action::Click {
            target: Target::point(1, 1),
            button: MouseButton::Left,
            count: 4
        }
        .validate()
        .is_err());
        assert!(Action::Wait {
            ms: MAX_WAIT_MS + 1
        }
        .validate()
        .is_err());
        let w = WindowSelector::title("x");
        assert!(Action::Element {
            window: w.clone(),
            query: ElementQuery::default(),
            action: ElementAction::Invoke,
            value: None
        }
        .validate()
        .is_err());
        assert!(Action::Element {
            window: w.clone(),
            query: ElementQuery::by_name(crate::model::Role::TextInput, "Name"),
            action: ElementAction::SetValue,
            value: None
        }
        .validate()
        .is_err());
        assert!(Action::SetWindowBounds {
            window: w,
            bounds: Rect::new(0, 0, 5, 5)
        }
        .validate()
        .is_err());
    }
}
