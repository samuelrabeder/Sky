//! An in-memory desktop for tests (feature `mock`). It implements every
//! backend trait over a simulated set of windows and accessibility trees
//! and records every input event. It is a test double, not a platform
//! backend.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, MutexGuard};

use crate::action::{Capability, MouseButton};
use crate::backend::{
    AccessibilityBackend, AppBackend, Backend, CaptureBackend, ClipboardBackend, Ctx,
    FeatureSupport, InputBackend, OcrEngine, OcrWord, OsPermission, OsPermissionProbe,
    OsPermissionStatus, PermissionState, PlatformInfo, Support, TreeLimits, WindowBackend,
};
use crate::error::{AutomationError, Result};
use crate::geometry::{Monitor, Point, Rect};
use crate::image::CapturedImage;
use crate::key::KeyChord;
use crate::model::{Element, ElementAction, ElementId, ElementState, Role, WindowId, WindowInfo};

/// A recorded input or control event.
#[derive(Debug, Clone, PartialEq)]
pub enum MockEvent {
    PointerMove(Point),
    Button(MouseButton, bool),
    Scroll(i32, i32),
    Key(String),
    Text(String),
    Released,
    Focus(WindowId),
    SetBounds(WindowId, Rect),
    Close(WindowId),
    Launch(String, Vec<String>),
    Quit(u32),
    Perform(ElementId, ElementAction, Option<String>),
    ClipboardWrite(String),
}

#[derive(Debug, Clone)]
pub struct MockWindow {
    pub info: WindowInfo,
    pub tree: Element,
}

#[derive(Default)]
pub struct MockState {
    pub monitors: Vec<Monitor>,
    pub windows: Vec<MockWindow>,
    pub pointer: Point,
    pub held_buttons: BTreeSet<String>,
    pub clipboard: Option<String>,
    pub events: Vec<MockEvent>,
    pub next_pid: u32,
    /// After this many more pointer moves, the "user" moves the pointer to
    /// (5, 5).
    pub user_moves_pointer_after: Option<usize>,
    /// OS permissions reported as denied.
    pub denied_os_permissions: Vec<OsPermission>,
    /// When set, `button(down)` triggers this callback (used to fire the
    /// emergency stop while a button is held).
    pub on_button_down: Option<ButtonHook>,
}

/// Callback run while a mouse button is held down.
pub type ButtonHook = Arc<dyn Fn() + Send + Sync>;

/// The simulated desktop. Clones share state.
#[derive(Clone, Default)]
pub struct MockDesktop {
    state: Arc<Mutex<MockState>>,
}

/// Builds an element.
pub fn element(id: &str, role: Role, name: &str, bounds: Rect) -> Element {
    let interactive = role.is_interactive();
    Element {
        id: ElementId(id.into()),
        role,
        native_role: format!("{role:?}"),
        name: Some(name.into()),
        value: None,
        bounds: Some(bounds),
        state: ElementState {
            enabled: true,
            visible: true,
            editable: role == Role::TextInput,
            ..ElementState::default()
        },
        actions: if role == Role::TextInput {
            vec![ElementAction::Focus, ElementAction::SetValue]
        } else if role == Role::CheckBox {
            vec![ElementAction::Toggle, ElementAction::Invoke]
        } else if interactive {
            vec![ElementAction::Invoke]
        } else {
            vec![]
        },
        children: vec![],
    }
}

impl MockDesktop {
    /// One 1920×1080 monitor and no windows.
    pub fn new() -> Self {
        let d = Self::default();
        {
            let mut s = d.lock();
            s.monitors.push(Monitor {
                id: "mon-1".into(),
                name: "Primary".into(),
                bounds: Rect::new(0, 0, 1920, 1080),
                work_area: Some(Rect::new(0, 0, 1920, 1040)),
                scale_factor: 1.0,
                primary: true,
            });
            s.next_pid = 1000;
            s.pointer = Point::new(960, 540);
        }
        d
    }

    pub fn lock(&self) -> MutexGuard<'_, MockState> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn add_monitor(&self, m: Monitor) {
        self.lock().monitors.push(m);
    }

    /// Adds a window with a tree; the newest window gets focus.
    pub fn add_window(
        &self,
        title: &str,
        app: &str,
        pid: u32,
        bounds: Rect,
        children: Vec<Element>,
    ) -> WindowId {
        let mut s = self.lock();
        let id = WindowId(format!("mock:{}", s.windows.len() + 1));
        for w in &mut s.windows {
            w.info.focused = false;
        }
        let mut root = element(&format!("{}-root", id.0), Role::Window, title, bounds);
        root.children = children;
        s.windows.push(MockWindow {
            info: WindowInfo {
                id: id.clone(),
                title: title.into(),
                app_name: Some(app.into()),
                pid: Some(pid),
                bounds,
                focused: true,
                minimized: false,
                is_sky: false,
            },
            tree: root,
        });
        id
    }

    /// A text editor window with a text field, a protected field, a Save
    /// button and a check box.
    pub fn add_editor(&self) -> WindowId {
        let mut pw = element(
            "pw",
            Role::TextInput,
            "Password",
            Rect::new(120, 220, 300, 30),
        );
        pw.state.secure = true;
        pw.value = Some("hunter2".into());
        let mut cb = element(
            "wrap",
            Role::CheckBox,
            "Wrap lines",
            Rect::new(120, 260, 200, 24),
        );
        cb.state.checked = Some(false);
        self.add_window(
            "Untitled - Editor",
            "editor",
            4242,
            Rect::new(100, 100, 800, 600),
            vec![
                element(
                    "text",
                    Role::TextInput,
                    "Document",
                    Rect::new(120, 140, 760, 60),
                ),
                pw,
                cb,
                element("save", Role::Button, "Save", Rect::new(120, 300, 80, 30)),
                element("lbl", Role::Text, "Ready", Rect::new(120, 340, 200, 20)),
            ],
        )
    }

    pub fn events(&self) -> Vec<MockEvent> {
        self.lock().events.clone()
    }

    pub fn window(&self, id: &WindowId) -> Option<MockWindow> {
        self.lock()
            .windows
            .iter()
            .find(|w| &w.info.id == id)
            .cloned()
    }

    pub fn element_value(&self, id: &str) -> Option<String> {
        let s = self.lock();
        let v = s
            .windows
            .iter()
            .flat_map(|w| w.tree.iter())
            .find(|e| e.id.0 == id)
            .and_then(|e| e.value.clone());
        v
    }

    /// A backend with every part backed by this desktop.
    pub fn backend(&self) -> Backend {
        let me = Arc::new(self.clone());
        Backend {
            info: PlatformInfo {
                os: "mock".into(),
                session: "mock".into(),
                features: crate::backend::ALL_CAPABILITIES
                    .into_iter()
                    .map(|capability| FeatureSupport {
                        capability,
                        support: Support::Supported,
                        note: "simulated".into(),
                    })
                    .collect(),
            },
            windows: Some(me.clone()),
            apps: Some(me.clone()),
            accessibility: Some(me.clone()),
            input: Some(me.clone()),
            capture: Some(me.clone()),
            clipboard: Some(me.clone()),
            ocr: Some(me.clone()),
            permissions: Some(me),
        }
    }

    fn find_mut<'a>(s: &'a mut MockState, id: &WindowId) -> Result<&'a mut MockWindow> {
        s.windows
            .iter_mut()
            .find(|w| &w.info.id == id)
            .ok_or_else(|| AutomationError::NotFound(id.0.clone()))
    }
}

fn find_el_mut<'a>(e: &'a mut Element, id: &ElementId) -> Option<&'a mut Element> {
    if &e.id == id {
        return Some(e);
    }
    e.children.iter_mut().find_map(|c| find_el_mut(c, id))
}

fn shade(e: &Element) -> u8 {
    let mut h: u32 = 2166136261;
    for b in format!("{:?}{:?}{:?}", e.name, e.value, e.state.checked).bytes() {
        h = (h ^ u32::from(b)).wrapping_mul(16777619);
    }
    (h % 200) as u8 + 30
}

impl WindowBackend for MockDesktop {
    fn monitors(&self, ctx: &Ctx) -> Result<Vec<Monitor>> {
        ctx.require(Capability::ObserveWindows)?;
        Ok(self.lock().monitors.clone())
    }

    fn windows(&self, ctx: &Ctx) -> Result<Vec<WindowInfo>> {
        ctx.require(Capability::ObserveWindows)?;
        Ok(self
            .lock()
            .windows
            .iter()
            .rev()
            .map(|w| w.info.clone())
            .collect())
    }

    fn focus(&self, ctx: &Ctx, id: &WindowId) -> Result<()> {
        ctx.require(Capability::WindowControl)?;
        let mut s = self.lock();
        Self::find_mut(&mut s, id)?;
        for w in &mut s.windows {
            w.info.focused = &w.info.id == id;
        }
        s.events.push(MockEvent::Focus(id.clone()));
        Ok(())
    }

    fn set_bounds(&self, ctx: &Ctx, id: &WindowId, bounds: Rect) -> Result<()> {
        ctx.require(Capability::WindowControl)?;
        let mut s = self.lock();
        let w = Self::find_mut(&mut s, id)?;
        let (dx, dy) = (bounds.x - w.info.bounds.x, bounds.y - w.info.bounds.y);
        w.info.bounds = bounds;
        for e in std::iter::once(&mut w.tree) {
            shift(e, dx, dy);
        }
        s.events.push(MockEvent::SetBounds(id.clone(), bounds));
        Ok(())
    }

    fn close(&self, ctx: &Ctx, id: &WindowId) -> Result<()> {
        ctx.require(Capability::WindowControl)?;
        let mut s = self.lock();
        Self::find_mut(&mut s, id)?;
        s.windows.retain(|w| &w.info.id != id);
        s.events.push(MockEvent::Close(id.clone()));
        Ok(())
    }
}

fn shift(e: &mut Element, dx: i32, dy: i32) {
    if let Some(b) = &mut e.bounds {
        b.x += dx;
        b.y += dy;
    }
    for c in &mut e.children {
        shift(c, dx, dy);
    }
}

impl AppBackend for MockDesktop {
    fn launch(&self, ctx: &Ctx, program: &str, args: &[String]) -> Result<u32> {
        ctx.require(Capability::AppControl)?;
        let pid = {
            let mut s = self.lock();
            s.next_pid += 1;
            s.events
                .push(MockEvent::Launch(program.into(), args.to_vec()));
            s.next_pid
        };
        self.add_window(program, program, pid, Rect::new(200, 200, 400, 300), vec![]);
        Ok(pid)
    }

    fn quit(&self, ctx: &Ctx, pid: u32) -> Result<()> {
        ctx.require(Capability::AppControl)?;
        let mut s = self.lock();
        s.windows.retain(|w| w.info.pid != Some(pid));
        s.events.push(MockEvent::Quit(pid));
        Ok(())
    }
}

impl AccessibilityBackend for MockDesktop {
    fn tree(&self, ctx: &Ctx, window: &WindowInfo, _limits: TreeLimits) -> Result<Element> {
        ctx.require(Capability::ObserveUi)?;
        let s = self.lock();
        s.windows
            .iter()
            .find(|w| w.info.id == window.id)
            .map(|w| w.tree.clone())
            .ok_or_else(|| AutomationError::NotFound(window.title.clone()))
    }

    fn perform(
        &self,
        ctx: &Ctx,
        window: &WindowInfo,
        element: &ElementId,
        action: ElementAction,
        value: Option<&str>,
    ) -> Result<()> {
        if ctx.capability() != Capability::ElementControl {
            ctx.require(Capability::ElementControl)?;
        }
        let mut s = self.lock();
        let w = Self::find_mut(&mut s, &window.id)?;
        let e = find_el_mut(&mut w.tree, element)
            .ok_or_else(|| AutomationError::NotFound(element.0.clone()))?;
        match action {
            ElementAction::SetValue => e.value = value.map(str::to_string),
            ElementAction::Toggle => e.state.checked = Some(!e.state.checked.unwrap_or(false)),
            ElementAction::Focus => {
                let target = e.id.clone();
                clear_focus(&mut w.tree);
                if let Some(t) = find_el_mut(&mut w.tree, &target) {
                    t.state.focused = true;
                }
            }
            _ => {}
        }
        s.events.push(MockEvent::Perform(
            element.clone(),
            action,
            value.map(str::to_string),
        ));
        Ok(())
    }

    fn focused_element(&self, ctx: &Ctx) -> Result<Option<Element>> {
        ctx.require(Capability::ObserveUi)?;
        let s = self.lock();
        Ok(s.windows
            .iter()
            .find(|w| w.info.focused)
            .and_then(|w| w.tree.iter().find(|e| e.state.focused).cloned()))
    }
}

fn clear_focus(e: &mut Element) {
    e.state.focused = false;
    for c in &mut e.children {
        clear_focus(c);
    }
}

impl InputBackend for MockDesktop {
    fn pointer_position(&self, ctx: &Ctx) -> Result<Point> {
        ctx.require(Capability::Input)?;
        Ok(self.lock().pointer)
    }

    fn move_pointer(&self, ctx: &Ctx, to: Point) -> Result<()> {
        ctx.require(Capability::Input)?;
        let mut s = self.lock();
        s.pointer = to;
        s.events.push(MockEvent::PointerMove(to));
        if let Some(n) = s.user_moves_pointer_after.as_mut() {
            if *n == 0 {
                s.pointer = Point::new(5, 5);
                s.user_moves_pointer_after = None;
            } else {
                *n -= 1;
            }
        }
        Ok(())
    }

    fn button(&self, ctx: &Ctx, button: MouseButton, down: bool) -> Result<()> {
        ctx.require(Capability::Input)?;
        let cb = {
            let mut s = self.lock();
            let name = format!("{button:?}");
            if down {
                ctx.check()?;
                s.held_buttons.insert(name);
            } else {
                s.held_buttons.remove(&name);
                // A click on an element focuses it (text fields) or presses
                // it (check boxes).
                let p = s.pointer;
                if let Some(w) = s
                    .windows
                    .iter_mut()
                    .rev()
                    .find(|w| w.info.bounds.contains(p))
                {
                    let hit = w
                        .tree
                        .iter()
                        .filter(|e| {
                            e.role != Role::Window && e.bounds.is_some_and(|b| b.contains(p))
                        })
                        .map(|e| e.id.clone())
                        .last();
                    if let Some(id) = hit {
                        clear_focus(&mut w.tree);
                        if let Some(e) = find_el_mut(&mut w.tree, &id) {
                            e.state.focused = true;
                            if e.role == Role::CheckBox {
                                e.state.checked = Some(!e.state.checked.unwrap_or(false));
                            }
                        }
                    }
                }
            }
            s.events.push(MockEvent::Button(button, down));
            if down {
                s.on_button_down.clone()
            } else {
                None
            }
        };
        if let Some(cb) = cb {
            cb();
        }
        Ok(())
    }

    fn scroll(&self, ctx: &Ctx, dx: i32, dy: i32) -> Result<()> {
        ctx.require(Capability::Input)?;
        self.lock().events.push(MockEvent::Scroll(dx, dy));
        Ok(())
    }

    fn key(&self, ctx: &Ctx, chord: &KeyChord) -> Result<()> {
        ctx.require(Capability::Input)?;
        self.lock().events.push(MockEvent::Key(chord.to_string()));
        Ok(())
    }

    fn type_text(&self, ctx: &Ctx, text: &str) -> Result<()> {
        ctx.require(Capability::Input)?;
        for c in text.chars() {
            ctx.check()?;
            let mut s = self.lock();
            if let Some(w) = s.windows.iter_mut().find(|w| w.info.focused) {
                if let Some(e) = find_focused_mut(&mut w.tree) {
                    if e.state.editable {
                        e.value.get_or_insert_with(String::new).push(c);
                    }
                }
            }
        }
        self.lock().events.push(MockEvent::Text(text.into()));
        Ok(())
    }

    fn release_all(&self) {
        let mut s = self.lock();
        s.held_buttons.clear();
        s.events.push(MockEvent::Released);
    }
}

fn find_focused_mut(e: &mut Element) -> Option<&mut Element> {
    if e.state.focused {
        return Some(e);
    }
    e.children.iter_mut().find_map(find_focused_mut)
}

impl CaptureBackend for MockDesktop {
    fn capture(&self, ctx: &Ctx, rect: Rect) -> Result<CapturedImage> {
        ctx.require(Capability::ScreenCapture)?;
        let s = self.lock();
        let (w, h) = (rect.width as usize, rect.height as usize);
        let mut rgba = vec![40u8; w * h * 4];
        let mut paint = |r: Rect, v: u8| {
            if let Some(i) = r.intersection(&rect) {
                for y in 0..i.height as usize {
                    for x in 0..i.width as usize {
                        let px = (i.x - rect.x) as usize + x;
                        let py = (i.y - rect.y) as usize + y;
                        let o = (py * w + px) * 4;
                        rgba[o..o + 4].copy_from_slice(&[v, v, v, 255]);
                    }
                }
            }
        };
        for win in &s.windows {
            for e in win.tree.iter() {
                if let Some(b) = e.bounds {
                    paint(b, shade(e));
                }
            }
        }
        CapturedImage::new(rect, rect.width, rect.height, rgba)
    }
}

impl ClipboardBackend for MockDesktop {
    fn read_text(&self, ctx: &Ctx) -> Result<Option<String>> {
        ctx.require(Capability::ClipboardRead)?;
        Ok(self.lock().clipboard.clone())
    }

    fn write_text(&self, ctx: &Ctx, text: &str) -> Result<()> {
        ctx.require(Capability::ClipboardWrite)?;
        let mut s = self.lock();
        s.clipboard = Some(text.into());
        s.events.push(MockEvent::ClipboardWrite(text.into()));
        Ok(())
    }
}

impl OcrEngine for MockDesktop {
    fn name(&self) -> &str {
        "mock"
    }

    /// "Reads" the names and values of elements inside the image.
    fn recognize(&self, ctx: &Ctx, image: &CapturedImage) -> Result<Vec<OcrWord>> {
        ctx.require(Capability::ScreenCapture)?;
        let s = self.lock();
        let mut out = Vec::new();
        for win in &s.windows {
            for e in win
                .tree
                .iter()
                .filter(|e| e.role != Role::Window && !e.state.secure)
            {
                let Some(b) = e.bounds.and_then(|b| b.intersection(&image.origin)) else {
                    continue;
                };
                for text in [e.name.clone(), e.value.clone()].into_iter().flatten() {
                    out.push(OcrWord {
                        text,
                        bounds: Rect::new(
                            b.x - image.origin.x,
                            b.y - image.origin.y,
                            b.width,
                            b.height,
                        ),
                        confidence: 0.9,
                    });
                }
            }
        }
        Ok(out)
    }
}

impl OsPermissionProbe for MockDesktop {
    fn required_for(&self, cap: Capability) -> Vec<OsPermission> {
        match cap {
            Capability::ScreenCapture => vec![OsPermission::ScreenRecording],
            Capability::Input | Capability::ElementControl => vec![OsPermission::Accessibility],
            _ => vec![],
        }
    }

    fn status(&self, permission: OsPermission) -> OsPermissionStatus {
        let denied = self.lock().denied_os_permissions.contains(&permission);
        OsPermissionStatus {
            permission,
            state: if denied {
                PermissionState::Denied
            } else {
                PermissionState::Granted
            },
            how_to_grant: format!("grant {permission:?} in the mock settings"),
        }
    }

    fn request(&self, _permission: OsPermission) -> Result<()> {
        Ok(())
    }
}
