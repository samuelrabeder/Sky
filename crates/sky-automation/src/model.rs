//! What the engine sees on the desktop: windows, UI elements and selectors
//! that find them again at execution time.

use serde::{Deserialize, Serialize};

use crate::geometry::Rect;

/// Opaque, backend-defined window identifier (for example `x11:0x3a00007`,
/// `hwnd:0x1f04a2`, `cg:4711`). Valid only while the window exists.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct WindowId(pub String);

/// Opaque, backend-defined element identifier. Valid only for the window it
/// was read from and only until the UI changes; the engine re-resolves
/// elements through an [`ElementQuery`] before every action.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ElementId(pub String);

/// A top-level window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowInfo {
    pub id: WindowId,
    pub title: String,
    /// Executable or application name, as reported by the platform.
    pub app_name: Option<String>,
    pub pid: Option<u32>,
    /// Outer bounds where the platform reports them, otherwise the client
    /// area (X11 reports the client area).
    pub bounds: Rect,
    pub focused: bool,
    pub minimized: bool,
    /// Sky's own windows are marked so that plans never target them.
    pub is_sky: bool,
}

/// Normalised accessibility role.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Role {
    Window,
    Dialog,
    Button,
    CheckBox,
    RadioButton,
    ComboBox,
    TextInput,
    Text,
    Link,
    Image,
    List,
    ListItem,
    Menu,
    MenuBar,
    MenuItem,
    Tab,
    TabList,
    Table,
    Row,
    Cell,
    Tree,
    TreeItem,
    Slider,
    ScrollBar,
    ProgressBar,
    ToolBar,
    Group,
    Pane,
    Document,
    Unknown,
}

impl Role {
    /// Roles a user typically interacts with.
    pub fn is_interactive(self) -> bool {
        matches!(
            self,
            Role::Button
                | Role::CheckBox
                | Role::RadioButton
                | Role::ComboBox
                | Role::TextInput
                | Role::Link
                | Role::ListItem
                | Role::MenuItem
                | Role::Tab
                | Role::TreeItem
                | Role::Slider
                | Role::Cell
        )
    }
}

/// An action an element supports through the accessibility API.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ElementAction {
    /// Press, click or activate (UIA Invoke, AXPress, AT-SPI "click").
    Invoke,
    Focus,
    /// Replace the value (requires a value).
    SetValue,
    Toggle,
    Expand,
    Collapse,
    Select,
    ScrollIntoView,
}

/// Element states. `secure` marks password and other protected fields:
/// their value is never read and the engine refuses to type into them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ElementState {
    pub enabled: bool,
    pub focused: bool,
    pub visible: bool,
    pub editable: bool,
    pub selected: bool,
    pub checked: Option<bool>,
    pub secure: bool,
}

/// A node of a window's accessibility tree.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Element {
    pub id: ElementId,
    pub role: Role,
    /// The role as the platform names it (for diagnostics).
    pub native_role: String,
    pub name: Option<String>,
    /// Always `None` for secure elements.
    pub value: Option<String>,
    pub bounds: Option<Rect>,
    pub state: ElementState,
    pub actions: Vec<ElementAction>,
    pub children: Vec<Element>,
}

impl Element {
    /// Depth-first iteration over this element and all descendants.
    pub fn iter(&self) -> impl Iterator<Item = &Element> {
        let mut stack = vec![self];
        std::iter::from_fn(move || {
            let next = stack.pop()?;
            stack.extend(next.children.iter().rev());
            Some(next)
        })
    }

    pub fn find_all<'a>(&'a self, q: &'a ElementQuery) -> impl Iterator<Item = &'a Element> {
        self.iter().filter(move |e| q.matches(e))
    }

    /// Visible, enabled, interactive elements with known bounds: the
    /// controls a user could operate right now.
    pub fn visible_controls(&self) -> Vec<&Element> {
        self.iter()
            .filter(|e| {
                e.role.is_interactive()
                    && e.state.visible
                    && e.state.enabled
                    && e.bounds.is_some_and(|b| !b.is_empty())
            })
            .collect()
    }

    pub fn count(&self) -> usize {
        self.iter().count()
    }
}

/// Finds elements by properties, so that a plan stays valid when element
/// identifiers change.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ElementQuery {
    /// Exact identifier from an earlier read. Combined with the other fields
    /// when set.
    pub id: Option<ElementId>,
    pub role: Option<Role>,
    /// Case-sensitive exact name.
    pub name: Option<String>,
    /// Case-insensitive substring of the name.
    pub name_contains: Option<String>,
    pub visible_only: bool,
    pub enabled_only: bool,
    /// Pick the n-th match (0-based) in depth-first order when several
    /// match. Without it, more than one match is an error.
    pub index: Option<usize>,
}

impl ElementQuery {
    pub fn by_name(role: Role, name: impl Into<String>) -> Self {
        Self {
            role: Some(role),
            name: Some(name.into()),
            ..Self::default()
        }
    }

    pub fn matches(&self, e: &Element) -> bool {
        if self.id.as_ref().is_some_and(|id| *id != e.id) {
            return false;
        }
        if self.role.is_some_and(|r| r != e.role) {
            return false;
        }
        let name = e.name.as_deref().unwrap_or("");
        if self.name.as_deref().is_some_and(|n| n != name) {
            return false;
        }
        if let Some(sub) = &self.name_contains {
            if !name.to_lowercase().contains(&sub.to_lowercase()) {
                return false;
            }
        }
        if self.visible_only && !e.state.visible {
            return false;
        }
        if self.enabled_only && !e.state.enabled {
            return false;
        }
        true
    }

    /// True if the query constrains anything at all; an empty query would
    /// match every element and is refused for actions.
    pub fn is_constrained(&self) -> bool {
        self.id.is_some()
            || self.role.is_some()
            || self.name.is_some()
            || self.name_contains.is_some()
    }

    /// Short human-readable description for previews.
    pub fn describe(&self) -> String {
        let mut parts = Vec::new();
        if let Some(r) = self.role {
            parts.push(format!("{r:?}").to_lowercase());
        }
        if let Some(n) = &self.name {
            parts.push(format!("\"{n}\""));
        } else if let Some(n) = &self.name_contains {
            parts.push(format!("containing \"{n}\""));
        }
        if let Some(id) = &self.id {
            parts.push(format!("#{}", id.0));
        }
        if let Some(i) = self.index {
            parts.push(format!("(match {})", i + 1));
        }
        if parts.is_empty() {
            "any element".to_string()
        } else {
            parts.join(" ")
        }
    }
}

/// Finds a top-level window. All set fields must match.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WindowSelector {
    pub id: Option<WindowId>,
    /// Case-insensitive substring of the title.
    pub title_contains: Option<String>,
    /// Case-insensitive exact application name.
    pub app_name: Option<String>,
    pub pid: Option<u32>,
    /// Only the currently focused window.
    pub focused: bool,
}

impl WindowSelector {
    pub fn id(id: WindowId) -> Self {
        Self {
            id: Some(id),
            ..Self::default()
        }
    }

    pub fn title(s: impl Into<String>) -> Self {
        Self {
            title_contains: Some(s.into()),
            ..Self::default()
        }
    }

    pub fn focused() -> Self {
        Self {
            focused: true,
            ..Self::default()
        }
    }

    pub fn matches(&self, w: &WindowInfo) -> bool {
        if self.id.as_ref().is_some_and(|id| *id != w.id) {
            return false;
        }
        if let Some(t) = &self.title_contains {
            if !w.title.to_lowercase().contains(&t.to_lowercase()) {
                return false;
            }
        }
        if let Some(a) = &self.app_name {
            if !w
                .app_name
                .as_deref()
                .is_some_and(|n| n.eq_ignore_ascii_case(a))
            {
                return false;
            }
        }
        if self.pid.is_some_and(|p| Some(p) != w.pid) {
            return false;
        }
        if self.focused && !w.focused {
            return false;
        }
        true
    }

    pub fn is_constrained(&self) -> bool {
        self.id.is_some()
            || self.title_contains.is_some()
            || self.app_name.is_some()
            || self.pid.is_some()
            || self.focused
    }

    pub fn describe(&self) -> String {
        let mut parts = Vec::new();
        if self.focused {
            parts.push("the focused window".to_string());
        }
        if let Some(t) = &self.title_contains {
            parts.push(format!("window \"{t}\""));
        }
        if let Some(a) = &self.app_name {
            parts.push(format!("app {a}"));
        }
        if let Some(p) = self.pid {
            parts.push(format!("pid {p}"));
        }
        if let Some(id) = &self.id {
            parts.push(id.0.clone());
        }
        if parts.is_empty() {
            "any window".to_string()
        } else {
            parts.join(", ")
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn el(id: &str, role: Role, name: &str, children: Vec<Element>) -> Element {
        Element {
            id: ElementId(id.into()),
            role,
            native_role: format!("{role:?}"),
            name: Some(name.into()),
            value: None,
            bounds: Some(Rect::new(0, 0, 10, 10)),
            state: ElementState {
                enabled: true,
                visible: true,
                ..ElementState::default()
            },
            actions: vec![ElementAction::Invoke],
            children,
        }
    }

    #[test]
    fn tree_iteration_is_depth_first() {
        let tree = el(
            "w",
            Role::Window,
            "Win",
            vec![
                el(
                    "a",
                    Role::Group,
                    "A",
                    vec![el("a1", Role::Button, "OK", vec![])],
                ),
                el("b", Role::Button, "Cancel", vec![]),
            ],
        );
        let ids: Vec<_> = tree.iter().map(|e| e.id.0.as_str()).collect();
        assert_eq!(ids, ["w", "a", "a1", "b"]);
        assert_eq!(tree.visible_controls().len(), 2);
    }

    #[test]
    fn element_query_matching() {
        let b = el("1", Role::Button, "Save As…", vec![]);
        assert!(ElementQuery::by_name(Role::Button, "Save As…").matches(&b));
        assert!(!ElementQuery::by_name(Role::CheckBox, "Save As…").matches(&b));
        let q = ElementQuery {
            name_contains: Some("save".into()),
            ..Default::default()
        };
        assert!(q.matches(&b));
        assert!(!ElementQuery::default().is_constrained());
        let mut hidden = b.clone();
        hidden.state.visible = false;
        let vis = ElementQuery {
            visible_only: true,
            ..q
        };
        assert!(!vis.matches(&hidden));
    }

    #[test]
    fn window_selector_matching() {
        let w = WindowInfo {
            id: WindowId("x11:1".into()),
            title: "Untitled - Editor".into(),
            app_name: Some("editor".into()),
            pid: Some(42),
            bounds: Rect::new(0, 0, 100, 100),
            focused: false,
            minimized: false,
            is_sky: false,
        };
        assert!(WindowSelector::title("untitled").matches(&w));
        assert!(!WindowSelector::focused().matches(&w));
        let s = WindowSelector {
            app_name: Some("EDITOR".into()),
            pid: Some(42),
            ..Default::default()
        };
        assert!(s.matches(&w));
        assert!(!WindowSelector {
            pid: Some(1),
            ..Default::default()
        }
        .matches(&w));
    }
}
