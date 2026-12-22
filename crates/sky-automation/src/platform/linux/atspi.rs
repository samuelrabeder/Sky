//! AT-SPI 2 over D-Bus: accessibility trees, element actions and (for
//! Wayland sessions) a read-only window list built from application frames.
//!
//! Uses the synchronous `dbus` (libdbus) client on the separate
//! accessibility bus whose address `org.a11y.Bus.GetAddress` returns.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use dbus::arg::{Arg, Get};
use dbus::blocking::stdintf::org_freedesktop_dbus::Properties;
use dbus::blocking::{Connection, Proxy};
use dbus::channel::Channel;
use dbus::Path;

use crate::action::Capability;
use crate::backend::{AccessibilityBackend, Ctx, TreeLimits, WindowBackend};
use crate::error::{AutomationError, Result};
use crate::geometry::{Monitor, Rect};
use crate::model::{Element, ElementAction, ElementId, ElementState, Role, WindowId, WindowInfo};

const TIMEOUT: Duration = Duration::from_millis(1500);
const REGISTRY: &str = "org.a11y.atspi.Registry";
const ROOT_PATH: &str = "/org/a11y/atspi/accessible/root";
const I_ACCESSIBLE: &str = "org.a11y.atspi.Accessible";
const I_COMPONENT: &str = "org.a11y.atspi.Component";
const I_ACTION: &str = "org.a11y.atspi.Action";
const I_TEXT: &str = "org.a11y.atspi.Text";
const I_EDITABLE: &str = "org.a11y.atspi.EditableText";
const I_VALUE: &str = "org.a11y.atspi.Value";
/// Longest text value read from an element.
const MAX_VALUE_CHARS: i32 = 2000;

// State bits (AtspiStateType).
const ST_ACTIVE: u32 = 1;
const ST_CHECKED: u32 = 4;
const ST_EDITABLE: u32 = 7;
const ST_ENABLED: u32 = 8;
const ST_FOCUSABLE: u32 = 11;
const ST_FOCUSED: u32 = 12;
const ST_SELECTED: u32 = 23;
const ST_SENSITIVE: u32 = 24;
const ST_SHOWING: u32 = 25;
const ST_VISIBLE: u32 = 30;
const ST_CHECKABLE: u32 = 41;

// Roles (AtspiRole) used directly.
const R_DIALOG: u32 = 16;
const R_FRAME: u32 = 23;
const R_PASSWORD_TEXT: u32 = 40;
const R_WINDOW: u32 = 69;

fn derr(e: dbus::Error) -> AutomationError {
    AutomationError::Backend(format!(
        "AT-SPI: {}",
        e.message()
            .unwrap_or_else(|| e.name().unwrap_or("D-Bus error"))
    ))
}

/// Maps an AT-SPI role number to a normalised role.
pub(crate) fn map_role(r: u32) -> Role {
    match r {
        2 | 16 => Role::Dialog,
        23 | 28 | 69 => Role::Window,
        43 | 62 | 129 => Role::Button,
        7 | 8 => Role::CheckBox,
        44 | 45 => Role::RadioButton,
        11 => Role::ComboBox,
        40 | 61 | 79 | 52 | 76 => Role::TextInput,
        29 | 73 | 83 | 116 | 81 => Role::Text,
        88 => Role::Link,
        26 | 27 => Role::Image,
        31 | 98 => Role::List,
        32 => Role::ListItem,
        33 | 41 => Role::Menu,
        34 => Role::MenuBar,
        35 | 59 => Role::MenuItem,
        37 => Role::Tab,
        38 => Role::TabList,
        55 | 66 => Role::Table,
        90 => Role::Row,
        56 | 57 | 58 | 10 | 47 => Role::Cell,
        65 => Role::Tree,
        91 => Role::TreeItem,
        51 | 15 => Role::Slider,
        48 => Role::ScrollBar,
        42 | 103 => Role::ProgressBar,
        63 => Role::ToolBar,
        20 | 39 | 85 | 87 | 99 | 110 => Role::Group,
        49 | 53 | 30 | 46 | 24 | 68 => Role::Pane,
        82 | 94 | 95 | 92 | 93 | 96 => Role::Document,
        _ => Role::Unknown,
    }
}

fn has(states: &[u32], bit: u32) -> bool {
    let word = (bit / 32) as usize;
    states.get(word).is_some_and(|w| w & (1 << (bit % 32)) != 0)
}

/// Reference to a remote accessible object.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ObjRef {
    pub bus: String,
    pub path: Path<'static>,
}

impl ObjRef {
    fn id(&self) -> String {
        format!("atspi:{}|{}", self.bus, self.path)
    }

    fn parse(s: &str) -> Result<Self> {
        let rest = s
            .strip_prefix("atspi:")
            .ok_or_else(|| AutomationError::Invalid(format!("not an AT-SPI id: {s}")))?;
        let (bus, path) = rest
            .split_once('|')
            .ok_or_else(|| AutomationError::Invalid(format!("bad AT-SPI id: {s}")))?;
        let path = Path::new(path.to_string())
            .map_err(|_| AutomationError::Invalid(format!("bad AT-SPI path: {s}")))?;
        Ok(Self {
            bus: bus.to_string(),
            path,
        })
    }
}

pub struct Atspi {
    conn: Mutex<Connection>,
    pids: Mutex<HashMap<String, Option<u32>>>,
}

/// True if the desktop's accessibility bus reports AT-SPI as enabled.
pub fn accessibility_enabled() -> Option<bool> {
    let conn = Connection::new_session().ok()?;
    let p = conn.with_proxy("org.a11y.Bus", "/org/a11y/bus", TIMEOUT);
    p.get::<bool>("org.a11y.Status", "IsEnabled").ok()
}

impl Atspi {
    /// Connects to the accessibility bus of the current session.
    pub fn connect() -> Result<Self> {
        let session = Connection::new_session().map_err(derr)?;
        let (addr,): (String,) = session
            .with_proxy("org.a11y.Bus", "/org/a11y/bus", TIMEOUT)
            .method_call("org.a11y.Bus", "GetAddress", ())
            .map_err(derr)?;
        let mut ch = Channel::open_private(&addr).map_err(derr)?;
        ch.register().map_err(derr)?;
        Ok(Self {
            conn: Mutex::new(Connection::from(ch)),
            pids: Mutex::new(HashMap::new()),
        })
    }

    fn with<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let c = self.conn.lock().unwrap_or_else(|p| p.into_inner());
        f(&c)
    }

    fn proxy<'a>(c: &'a Connection, o: &'a ObjRef) -> Proxy<'a, &'a Connection> {
        c.with_proxy(o.bus.as_str(), o.path.clone(), TIMEOUT)
    }

    fn call<R: dbus::arg::ReadAll, A: dbus::arg::AppendAll>(
        c: &Connection,
        o: &ObjRef,
        iface: &str,
        method: &str,
        args: A,
    ) -> Result<R> {
        Self::proxy(c, o)
            .method_call(iface, method, args)
            .map_err(derr)
    }

    fn prop<T: for<'b> Get<'b> + Arg + 'static>(
        c: &Connection,
        o: &ObjRef,
        iface: &str,
        name: &str,
    ) -> Result<T> {
        Self::proxy(c, o).get(iface, name).map_err(derr)
    }

    fn children(c: &Connection, o: &ObjRef) -> Result<Vec<ObjRef>> {
        let (v,): (Vec<(String, Path<'static>)>,) =
            Self::call(c, o, I_ACCESSIBLE, "GetChildren", ())?;
        Ok(v.into_iter()
            .filter(|(_, p)| &**p != "/org/a11y/atspi/null")
            .map(|(bus, path)| ObjRef { bus, path })
            .collect())
    }

    fn role(c: &Connection, o: &ObjRef) -> Result<u32> {
        let (r,): (u32,) = Self::call(c, o, I_ACCESSIBLE, "GetRole", ())?;
        Ok(r)
    }

    fn states(c: &Connection, o: &ObjRef) -> Result<Vec<u32>> {
        let (s,): (Vec<u32>,) = Self::call(c, o, I_ACCESSIBLE, "GetState", ())?;
        Ok(s)
    }

    fn interfaces(c: &Connection, o: &ObjRef) -> Result<Vec<String>> {
        let (i,): (Vec<String>,) = Self::call(c, o, I_ACCESSIBLE, "GetInterfaces", ())?;
        Ok(i)
    }

    fn name(c: &Connection, o: &ObjRef) -> String {
        Self::prop::<String>(c, o, I_ACCESSIBLE, "Name").unwrap_or_default()
    }

    fn extents(c: &Connection, o: &ObjRef) -> Option<Rect> {
        // Coordinate type 0: screen coordinates.
        let ((x, y, w, h),): ((i32, i32, i32, i32),) =
            Self::call(c, o, I_COMPONENT, "GetExtents", (0u32,)).ok()?;
        (w > 0 && h > 0 && x > -100_000 && y > -100_000)
            .then(|| Rect::new(x, y, w as u32, h as u32))
    }

    fn action_names(c: &Connection, o: &ObjRef) -> Vec<String> {
        let r: Result<(Vec<(String, String, String)>,)> =
            Self::call(c, o, I_ACTION, "GetActions", ());
        r.map(|(v,)| v.into_iter().map(|(n, _, _)| n.to_lowercase()).collect())
            .unwrap_or_default()
    }

    fn pid_of(&self, c: &Connection, bus: &str) -> Option<u32> {
        let mut cache = self.pids.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(p) = cache.get(bus) {
            return *p;
        }
        let p = c
            .with_proxy("org.freedesktop.DBus", "/org/freedesktop/DBus", TIMEOUT)
            .method_call("org.freedesktop.DBus", "GetConnectionUnixProcessID", (bus,))
            .ok()
            .map(|(pid,): (u32,)| pid);
        cache.insert(bus.to_string(), p);
        p
    }

    /// Top-level frames of all applications: (app name, pid, frame).
    fn frames(&self, c: &Connection) -> Result<Vec<(String, Option<u32>, ObjRef)>> {
        let root = ObjRef {
            bus: REGISTRY.into(),
            path: Path::new(ROOT_PATH).expect("valid path"),
        };
        let mut out = Vec::new();
        for app in Self::children(c, &root)? {
            let app_name = Self::name(c, &app);
            let pid = self.pid_of(c, &app.bus);
            let Ok(kids) = Self::children(c, &app) else {
                continue;
            };
            for f in kids {
                if matches!(Self::role(c, &f), Ok(R_FRAME | R_WINDOW | R_DIALOG)) {
                    out.push((app_name.clone(), pid, f));
                }
            }
        }
        Ok(out)
    }

    /// The frame that belongs to a window from the window backend.
    fn frame_for(&self, c: &Connection, w: &WindowInfo) -> Result<ObjRef> {
        if w.id.0.starts_with("atspi:") {
            return ObjRef::parse(&w.id.0);
        }
        let frames: Vec<ObjRef> = self
            .frames(c)?
            .into_iter()
            .filter(|(_, pid, _)| w.pid.is_none() || *pid == w.pid)
            .map(|(_, _, f)| f)
            .collect();
        let by_title: Vec<&ObjRef> = frames
            .iter()
            .filter(|f| Self::name(c, f) == w.title)
            .collect();
        if by_title.len() == 1 {
            return Ok(by_title[0].clone());
        }
        let showing: Vec<&ObjRef> = frames
            .iter()
            .filter(|f| Self::states(c, f).is_ok_and(|s| has(&s, ST_SHOWING)))
            .collect();
        match (by_title.first(), showing.as_slice()) {
            (_, [only]) => Ok((*only).clone()),
            (Some(f), _) => Ok((*f).clone()),
            _ => Err(AutomationError::NotFound(format!(
                "accessibility information for \"{}\" (is the application accessible?)",
                w.title
            ))),
        }
    }

    fn element(
        c: &Connection,
        o: &ObjRef,
        ctx: &Ctx,
        depth: u32,
        limits: TreeLimits,
        count: &mut usize,
    ) -> Result<Element> {
        ctx.check()?;
        *count += 1;
        let role_n = Self::role(c, o)?;
        let states = Self::states(c, o).unwrap_or_default();
        let ifaces = Self::interfaces(c, o).unwrap_or_default();
        let has_if = |i: &str| ifaces.iter().any(|x| x == i);
        let secure = role_n == R_PASSWORD_TEXT;
        let role = map_role(role_n);
        let mut actions = Vec::new();
        let names = if has_if(I_ACTION) {
            Self::action_names(c, o)
        } else {
            Vec::new()
        };
        for n in &names {
            let a = match n.as_str() {
                "click" | "press" | "activate" | "jump" | "open" => Some(ElementAction::Invoke),
                "toggle" => Some(ElementAction::Toggle),
                "expand or contract" | "expand" => Some(ElementAction::Expand),
                "collapse" => Some(ElementAction::Collapse),
                "select" => Some(ElementAction::Select),
                _ => None,
            };
            if let Some(a) = a {
                if !actions.contains(&a) {
                    actions.push(a);
                }
            }
        }
        if names.iter().any(|n| n == "click")
            && has(&states, ST_CHECKABLE)
            && !actions.contains(&ElementAction::Toggle)
        {
            actions.push(ElementAction::Toggle);
        }
        if names.iter().any(|n| n == "expand or contract")
            && !actions.contains(&ElementAction::Collapse)
        {
            actions.push(ElementAction::Collapse);
        }
        if has_if(I_COMPONENT) {
            if has(&states, ST_FOCUSABLE) {
                actions.push(ElementAction::Focus);
            }
            actions.push(ElementAction::ScrollIntoView);
        }
        let editable = has(&states, ST_EDITABLE);
        if (has_if(I_EDITABLE) && editable) || has_if(I_VALUE) {
            actions.push(ElementAction::SetValue);
        }
        let value = if secure {
            None
        } else if has_if(I_TEXT)
            && matches!(role, Role::TextInput | Role::Document | Role::ComboBox)
        {
            // Some toolkits (AccessKit) reject an end offset past the text instead of clamping
            // it, so ask for exactly the character count, bounded by `MAX_VALUE_CHARS`.
            let count = Self::prop::<i32>(c, o, I_TEXT, "CharacterCount").unwrap_or(0);
            let end = count.clamp(0, MAX_VALUE_CHARS);
            Self::call::<(String,), _>(c, o, I_TEXT, "GetText", (0i32, end))
                .ok()
                .map(|(t,)| t)
        } else if has_if(I_VALUE) {
            Self::prop::<f64>(c, o, I_VALUE, "CurrentValue")
                .ok()
                .map(|v| v.to_string())
        } else {
            None
        };
        let checkable =
            has(&states, ST_CHECKABLE) || matches!(role, Role::CheckBox | Role::RadioButton);
        let mut el = Element {
            id: ElementId(o.id()),
            role,
            native_role: format!("atspi:{role_n}"),
            name: Some(Self::name(c, o)).filter(|n| !n.is_empty()),
            value,
            bounds: if has_if(I_COMPONENT) {
                Self::extents(c, o)
            } else {
                None
            },
            state: ElementState {
                enabled: has(&states, ST_ENABLED) || has(&states, ST_SENSITIVE),
                focused: has(&states, ST_FOCUSED),
                visible: has(&states, ST_SHOWING) && has(&states, ST_VISIBLE),
                editable,
                selected: has(&states, ST_SELECTED),
                checked: checkable.then(|| has(&states, ST_CHECKED)),
                secure,
            },
            actions,
            children: Vec::new(),
        };
        if depth < limits.max_depth {
            for child in Self::children(c, o).unwrap_or_default() {
                if *count >= limits.max_nodes {
                    break;
                }
                if let Ok(e) = Self::element(c, &child, ctx, depth + 1, limits, count) {
                    el.children.push(e);
                }
            }
        }
        Ok(el)
    }

    fn do_named_action(c: &Connection, o: &ObjRef, wanted: &[&str]) -> Result<()> {
        let names = Self::action_names(c, o);
        let idx = wanted
            .iter()
            .find_map(|w| names.iter().position(|n| n == w))
            .ok_or_else(|| {
                AutomationError::unsupported(wanted[0], "the element has no such action")
            })?;
        let (ok,): (bool,) = Self::call(c, o, I_ACTION, "DoAction", (idx as i32,))?;
        if ok {
            Ok(())
        } else {
            Err(AutomationError::Backend(
                "the application refused the action".into(),
            ))
        }
    }
}

impl AccessibilityBackend for Atspi {
    fn tree(&self, ctx: &Ctx, window: &WindowInfo, limits: TreeLimits) -> Result<Element> {
        ctx.require(Capability::ObserveUi)?;
        self.with(|c| {
            let frame = self.frame_for(c, window)?;
            let mut count = 0;
            Self::element(c, &frame, ctx, 0, limits, &mut count)
        })
    }

    fn perform(
        &self,
        ctx: &Ctx,
        _window: &WindowInfo,
        element: &ElementId,
        action: ElementAction,
        value: Option<&str>,
    ) -> Result<()> {
        // `Focus` is also used by the engine to place the caret before
        // typing; that runs under an element-control grant too.
        ctx.require(Capability::ElementControl)?;
        let o = ObjRef::parse(&element.0)?;
        self.with(|c| match action {
            ElementAction::Invoke => {
                Self::do_named_action(c, &o, &["click", "press", "activate", "jump", "open"])
            }
            ElementAction::Toggle => Self::do_named_action(c, &o, &["toggle", "click", "press"]),
            ElementAction::Expand | ElementAction::Collapse => {
                Self::do_named_action(c, &o, &["expand or contract", "expand", "collapse"])
            }
            ElementAction::Select => Self::do_named_action(c, &o, &["select", "click"]),
            ElementAction::Focus => {
                let (ok,): (bool,) = Self::call(c, &o, I_COMPONENT, "GrabFocus", ())?;
                ok.then_some(())
                    .ok_or_else(|| AutomationError::Backend("focus was refused".into()))
            }
            ElementAction::ScrollIntoView => {
                // ATSPI_SCROLL_ANYWHERE = 6.
                let (_ok,): (bool,) = Self::call(c, &o, I_COMPONENT, "ScrollTo", (6u32,))?;
                Ok(())
            }
            ElementAction::SetValue => {
                let v = value
                    .ok_or_else(|| AutomationError::Invalid("setValue needs a value".into()))?;
                if Self::role(c, &o)? == R_PASSWORD_TEXT {
                    return Err(AutomationError::SecureField);
                }
                let ifaces = Self::interfaces(c, &o)?;
                if ifaces.iter().any(|i| i == I_EDITABLE) {
                    let (ok,): (bool,) = Self::call(c, &o, I_EDITABLE, "SetTextContents", (v,))?;
                    return ok.then_some(()).ok_or_else(|| {
                        AutomationError::Backend("the application refused the text".into())
                    });
                }
                if ifaces.iter().any(|i| i == I_VALUE) {
                    let n: f64 = v
                        .trim()
                        .parse()
                        .map_err(|_| AutomationError::Invalid(format!("{v:?} is not a number")))?;
                    return Self::proxy(c, &o)
                        .set(I_VALUE, "CurrentValue", n)
                        .map_err(derr);
                }
                Err(AutomationError::unsupported(
                    "setValue",
                    "the element is not editable",
                ))
            }
        })
    }

    fn focused_element(&self, ctx: &Ctx) -> Result<Option<Element>> {
        ctx.require(Capability::ObserveUi)?;
        self.with(|c| {
            let active = self
                .frames(c)?
                .into_iter()
                .map(|(_, _, f)| f)
                .find(|f| Self::states(c, f).is_ok_and(|s| has(&s, ST_ACTIVE)));
            let Some(frame) = active else {
                return Ok(None);
            };
            // Breadth-first search for the focused descendant.
            let mut queue = vec![frame];
            let mut seen = 0usize;
            while let Some(o) = queue.pop() {
                ctx.check()?;
                seen += 1;
                if seen > 3000 {
                    break;
                }
                if Self::states(c, &o).is_ok_and(|s| has(&s, ST_FOCUSED)) {
                    let mut n = 0;
                    let e = Self::element(
                        c,
                        &o,
                        ctx,
                        0,
                        TreeLimits {
                            max_depth: 0,
                            max_nodes: 1,
                        },
                        &mut n,
                    )?;
                    return Ok(Some(e));
                }
                queue.extend(Self::children(c, &o).unwrap_or_default());
            }
            Ok(None)
        })
    }
}

/// Window list for sessions without X11 access (Wayland): application
/// frames from AT-SPI. Positions come from the toolkit and may be relative
/// to the window on Wayland; focusing, moving and closing are unsupported.
pub struct AtspiWindows(pub std::sync::Arc<Atspi>);

impl WindowBackend for AtspiWindows {
    fn monitors(&self, ctx: &Ctx) -> Result<Vec<Monitor>> {
        ctx.require(Capability::ObserveWindows)?;
        Err(AutomationError::unsupported(
            "monitor layout",
            "Wayland does not expose the monitor layout to applications",
        ))
    }

    fn windows(&self, ctx: &Ctx) -> Result<Vec<WindowInfo>> {
        ctx.require(Capability::ObserveWindows)?;
        self.0.with(|c| {
            let mut out = Vec::new();
            for (app, pid, f) in self.0.frames(c)? {
                ctx.check()?;
                let states = Atspi::states(c, &f).unwrap_or_default();
                if !has(&states, ST_SHOWING) {
                    continue;
                }
                out.push(WindowInfo {
                    id: WindowId(f.id()),
                    title: Atspi::name(c, &f),
                    app_name: Some(app).filter(|a| !a.is_empty()),
                    pid,
                    bounds: Atspi::extents(c, &f).unwrap_or(Rect::new(0, 0, 0, 0)),
                    focused: has(&states, ST_ACTIVE),
                    minimized: false,
                    is_sky: false,
                });
            }
            Ok(out)
        })
    }

    fn focus(&self, ctx: &Ctx, _id: &WindowId) -> Result<()> {
        ctx.require(Capability::WindowControl)?;
        Err(wayland_window_control())
    }

    fn set_bounds(&self, ctx: &Ctx, _id: &WindowId, _b: Rect) -> Result<()> {
        ctx.require(Capability::WindowControl)?;
        Err(wayland_window_control())
    }

    fn close(&self, ctx: &Ctx, _id: &WindowId) -> Result<()> {
        ctx.require(Capability::WindowControl)?;
        Err(wayland_window_control())
    }
}

fn wayland_window_control() -> AutomationError {
    AutomationError::unsupported(
        "window control",
        "Wayland compositors do not let applications focus, move or close other windows",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roles_map() {
        assert_eq!(map_role(43), Role::Button);
        assert_eq!(map_role(40), Role::TextInput);
        assert_eq!(map_role(7), Role::CheckBox);
        assert_eq!(map_role(23), Role::Window);
        assert_eq!(map_role(9999), Role::Unknown);
    }

    #[test]
    fn state_bits() {
        let s = [
            (1 << ST_FOCUSED) | (1 << ST_ENABLED),
            1 << (ST_CHECKABLE - 32),
        ];
        assert!(has(&s, ST_FOCUSED));
        assert!(has(&s, ST_CHECKABLE));
        assert!(!has(&s, ST_CHECKED));
        assert!(!has(&[], ST_FOCUSED));
    }

    #[test]
    fn ids_round_trip() {
        let o = ObjRef {
            bus: ":1.42".into(),
            path: Path::new("/org/a11y/atspi/accessible/7").unwrap(),
        };
        assert_eq!(ObjRef::parse(&o.id()).unwrap(), o);
        assert!(ObjRef::parse("x11:0x1").is_err());
    }
}
