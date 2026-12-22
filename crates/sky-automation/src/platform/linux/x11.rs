//! X11 backend: EWMH window management, XTest input, RandR monitors and
//! `GetImage` capture, through the pure-Rust `x11rb` client.
//!
//! Works with any EWMH window manager and, with reduced features, without a
//! window manager. Under XWayland it only sees X11 clients, so the Linux
//! module uses it for X11 sessions only.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use x11rb::connection::{Connection, RequestConnection as _};
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xproto::{
    self, AtomEnum, ClientMessageEvent, ConfigureWindowAux, ConnectionExt as _, EventMask,
    ImageFormat, InputFocus, MapState, StackMode, Window,
};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::CURRENT_TIME;

use crate::action::{Capability, MouseButton};
use crate::backend::{AppBackend, CaptureBackend, Ctx, InputBackend, WindowBackend};
use crate::error::{AutomationError, Result};
use crate::geometry::{Monitor, Point, Rect};
use crate::image::CapturedImage;
use crate::key::{Key, KeyChord, Modifier};
use crate::model::{WindowId, WindowInfo};

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        _NET_SUPPORTED,
        _NET_SUPPORTING_WM_CHECK,
        _NET_CLIENT_LIST_STACKING,
        _NET_ACTIVE_WINDOW,
        _NET_WM_NAME,
        _NET_WM_PID,
        _NET_WM_STATE,
        _NET_WM_STATE_HIDDEN,
        _NET_WM_WINDOW_TYPE,
        _NET_WM_WINDOW_TYPE_DOCK,
        _NET_WM_WINDOW_TYPE_DESKTOP,
        _NET_CLOSE_WINDOW,
        _NET_MOVERESIZE_WINDOW,
        _NET_WORKAREA,
        UTF8_STRING,
        WM_STATE,
        WM_PROTOCOLS,
        WM_DELETE_WINDOW,
    }
}

/// Bytes fetched per `GetImage` request.
const CAPTURE_CHUNK: usize = 4 * 1024 * 1024;
/// Pause between synthetic key events, so that clients keep up.
const KEY_DELAY: Duration = Duration::from_millis(4);
/// Pause after remapping a spare keycode before using it. Toolkits reload their keymap on the
/// change notification; 30 ms lost characters in the end-to-end test (winit/eframe), 50 ms did not.
const REMAP_DELAY: Duration = Duration::from_millis(60);

#[derive(Default)]
struct Held {
    keys: BTreeSet<u8>,
    buttons: BTreeSet<u8>,
    /// A spare keycode temporarily mapped to a character that the layout
    /// does not have.
    scratch: Option<u8>,
}

pub struct X11Desktop {
    conn: RustConnection,
    root: Window,
    atoms: Atoms,
    screen_w: u16,
    screen_h: u16,
    min_kc: u8,
    max_kc: u8,
    held: Mutex<Held>,
}

fn xerr(e: impl std::fmt::Display) -> AutomationError {
    AutomationError::Backend(format!("X11: {e}"))
}

pub(crate) fn window_id(w: Window) -> WindowId {
    WindowId(format!("x11:0x{w:x}"))
}

pub(crate) fn parse_window_id(id: &WindowId) -> Result<Window> {
    id.0.strip_prefix("x11:0x")
        .and_then(|h| u32::from_str_radix(h, 16).ok())
        .ok_or_else(|| AutomationError::Invalid(format!("not an X11 window id: {}", id.0)))
}

/// Keysym for a character (X11 rules: Latin-1 maps directly, everything
/// else is `0x01000000 + code point`).
pub(crate) fn char_keysym(c: char) -> u32 {
    match c {
        '\n' => 0xff0d,
        '\t' => 0xff09,
        c if (' '..='~').contains(&c) || ('\u{a0}'..='\u{ff}').contains(&c) => c as u32,
        c => 0x0100_0000 + c as u32,
    }
}

pub(crate) fn key_keysym(k: Key) -> u32 {
    match k {
        Key::Char(c) => char_keysym(c),
        Key::Enter => 0xff0d,
        Key::Tab => 0xff09,
        Key::Escape => 0xff1b,
        Key::Backspace => 0xff08,
        Key::Delete => 0xffff,
        Key::Insert => 0xff63,
        Key::Space => 0x20,
        Key::Up => 0xff52,
        Key::Down => 0xff54,
        Key::Left => 0xff51,
        Key::Right => 0xff53,
        Key::Home => 0xff50,
        Key::End => 0xff57,
        Key::PageUp => 0xff55,
        Key::PageDown => 0xff56,
        Key::F(n) => 0xffbe + u32::from(n.clamp(1, 35)) - 1,
    }
}

fn modifier_keysym(m: Modifier) -> u32 {
    match m {
        Modifier::Control => 0xffe3,
        Modifier::Shift => 0xffe1,
        Modifier::Alt => 0xffe9,
        Modifier::Meta => 0xffeb,
    }
}

fn button_code(b: MouseButton) -> u8 {
    match b {
        MouseButton::Left => 1,
        MouseButton::Middle => 2,
        MouseButton::Right => 3,
    }
}

fn clamp16(v: i32) -> i16 {
    v.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16
}

/// The keyboard map: keysym → (keycode, needs Shift).
struct Keymap {
    per: usize,
    syms: Vec<u32>,
    lookup: HashMap<u32, (u8, bool)>,
}

impl X11Desktop {
    /// Connects to `$DISPLAY`.
    pub fn connect() -> Result<Self> {
        let (conn, screen_num) = x11rb::connect(None).map_err(xerr)?;
        let screen = &conn.setup().roots[screen_num];
        let (root, screen_w, screen_h) =
            (screen.root, screen.width_in_pixels, screen.height_in_pixels);
        let (min_kc, max_kc) = (conn.setup().min_keycode, conn.setup().max_keycode);
        let atoms = Atoms::new(&conn).map_err(xerr)?.reply().map_err(xerr)?;
        // XTest is required for input; fail early with a clear message.
        conn.extension_information(x11rb::protocol::xtest::X11_EXTENSION_NAME)
            .map_err(xerr)?
            .ok_or_else(|| {
                AutomationError::unsupported("input", "the X server has no XTEST extension")
            })?;
        Ok(Self {
            conn,
            root,
            atoms,
            screen_w,
            screen_h,
            min_kc,
            max_kc,
            held: Mutex::new(Held::default()),
        })
    }

    fn held(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn sync(&self) -> Result<()> {
        self.conn.sync().map_err(xerr)
    }

    fn prop32(&self, win: Window, prop: u32, ty: impl Into<u32>) -> Option<Vec<u32>> {
        let r = self
            .conn
            .get_property(false, win, prop, ty, 0, 4096)
            .ok()?
            .reply()
            .ok()?;
        r.value32().map(|v| v.collect())
    }

    fn prop_bytes(&self, win: Window, prop: u32, ty: impl Into<u32>) -> Option<Vec<u8>> {
        let r = self
            .conn
            .get_property(false, win, prop, ty, 0, 4096)
            .ok()?
            .reply()
            .ok()?;
        (r.format == 8 && !r.value.is_empty()).then_some(r.value)
    }

    fn wm_present(&self) -> bool {
        self.prop32(
            self.root,
            self.atoms._NET_SUPPORTING_WM_CHECK,
            AtomEnum::WINDOW,
        )
        .is_some_and(|v| v.first().is_some_and(|w| *w != 0))
    }

    fn wm_supports(&self, atom: u32) -> bool {
        self.prop32(self.root, self.atoms._NET_SUPPORTED, AtomEnum::ATOM)
            .is_some_and(|v| v.contains(&atom))
    }

    /// The client window inside a (possibly reparented) top-level window.
    fn find_client(&self, win: Window, depth: u8) -> Option<Window> {
        if self
            .prop32(win, self.atoms.WM_STATE, self.atoms.WM_STATE)
            .is_some()
        {
            return Some(win);
        }
        if depth == 0 {
            return None;
        }
        let tree = self.conn.query_tree(win).ok()?.reply().ok()?;
        tree.children
            .iter()
            .rev()
            .find_map(|c| self.find_client(*c, depth - 1))
    }

    /// Managed client windows, front to back.
    fn client_windows(&self) -> Result<Vec<Window>> {
        if self.wm_present() {
            if let Some(v) = self.prop32(
                self.root,
                self.atoms._NET_CLIENT_LIST_STACKING,
                AtomEnum::WINDOW,
            ) {
                return Ok(v.into_iter().rev().collect());
            }
        }
        // No stacking list (`_NET_CLIENT_LIST` is in mapping order, useless for the pointer hit
        // test): mapped top-level windows in the server's stacking order.
        let tree = self
            .conn
            .query_tree(self.root)
            .map_err(xerr)?
            .reply()
            .map_err(xerr)?;
        let mut out = Vec::new();
        for w in tree.children.into_iter().rev() {
            let Ok(Ok(attrs)) = self.conn.get_window_attributes(w).map(|c| c.reply()) else {
                continue;
            };
            if attrs.override_redirect || attrs.map_state != MapState::VIEWABLE {
                continue;
            }
            let client = self.find_client(w, 2).unwrap_or(w);
            out.push(client);
        }
        Ok(out)
    }

    fn title(&self, w: Window) -> String {
        if let Some(b) = self.prop_bytes(w, self.atoms._NET_WM_NAME, self.atoms.UTF8_STRING) {
            return String::from_utf8_lossy(&b).into_owned();
        }
        self.prop_bytes(w, AtomEnum::WM_NAME.into(), AtomEnum::ANY)
            .map(|b| b.iter().map(|&c| c as char).collect())
            .unwrap_or_default()
    }

    fn app_name(&self, w: Window) -> Option<String> {
        // WM_CLASS is "instance\0class\0"; the instance is usually the
        // executable name, the class its capitalised form.
        let b = self.prop_bytes(w, AtomEnum::WM_CLASS.into(), AtomEnum::STRING)?;
        b.split(|&c| c == 0)
            .find(|part| !part.is_empty())
            .map(|part| String::from_utf8_lossy(part).into_owned())
    }

    fn active(&self) -> Option<Window> {
        if self.wm_present() {
            if let Some(w) = self
                .prop32(self.root, self.atoms._NET_ACTIVE_WINDOW, AtomEnum::WINDOW)
                .and_then(|v| v.first().copied())
                .filter(|w| *w != 0)
            {
                return Some(w);
            }
        }
        // Climb from the focused window to its top-level ancestor.
        let mut w = self.conn.get_input_focus().ok()?.reply().ok()?.focus;
        if w == self.root || w == 0 || w == 1 {
            return None;
        }
        loop {
            let t = self.conn.query_tree(w).ok()?.reply().ok()?;
            if t.parent == self.root || t.parent == 0 {
                break;
            }
            w = t.parent;
        }
        Some(self.find_client(w, 2).unwrap_or(w))
    }

    fn info(&self, w: Window, active: Option<Window>) -> Option<WindowInfo> {
        let attrs = self.conn.get_window_attributes(w).ok()?.reply().ok()?;
        if attrs.override_redirect {
            return None;
        }
        if let Some(types) = self.prop32(w, self.atoms._NET_WM_WINDOW_TYPE, AtomEnum::ATOM) {
            if types.contains(&self.atoms._NET_WM_WINDOW_TYPE_DOCK)
                || types.contains(&self.atoms._NET_WM_WINDOW_TYPE_DESKTOP)
            {
                return None;
            }
        }
        let geo = self.conn.get_geometry(w).ok()?.reply().ok()?;
        let pos = self
            .conn
            .translate_coordinates(w, self.root, 0, 0)
            .ok()?
            .reply()
            .ok()?;
        let hidden = self
            .prop32(w, self.atoms._NET_WM_STATE, AtomEnum::ATOM)
            .is_some_and(|s| s.contains(&self.atoms._NET_WM_STATE_HIDDEN));
        let minimized = hidden || attrs.map_state != MapState::VIEWABLE;
        Some(WindowInfo {
            id: window_id(w),
            title: self.title(w),
            app_name: self.app_name(w),
            pid: self
                .prop32(w, self.atoms._NET_WM_PID, AtomEnum::CARDINAL)
                .and_then(|v| v.first().copied()),
            bounds: Rect::new(
                i32::from(pos.dst_x),
                i32::from(pos.dst_y),
                u32::from(geo.width),
                u32::from(geo.height),
            ),
            focused: active == Some(w),
            minimized,
            is_sky: false,
        })
    }

    fn send_root_message(&self, win: Window, ty: u32, data: [u32; 5]) -> Result<()> {
        let ev = ClientMessageEvent::new(32, win, ty, data);
        self.conn
            .send_event(
                false,
                self.root,
                EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                ev,
            )
            .map_err(xerr)?;
        self.sync()
    }

    fn keymap(&self) -> Result<Keymap> {
        let count = self.max_kc - self.min_kc + 1;
        let r = self
            .conn
            .get_keyboard_mapping(self.min_kc, count)
            .map_err(xerr)?
            .reply()
            .map_err(xerr)?;
        let per = usize::from(r.keysyms_per_keycode);
        let mut lookup = HashMap::new();
        for col in 0..per.min(2) {
            for (i, chunk) in r.keysyms.chunks(per).enumerate() {
                let sym = chunk[col];
                if sym != 0 {
                    lookup
                        .entry(sym)
                        .or_insert((self.min_kc + i as u8, col == 1));
                }
            }
        }
        // A key whose only symbol is a lower-case letter also produces the
        // upper-case one with Shift.
        for (i, chunk) in r.keysyms.chunks(per).enumerate() {
            let sym = chunk[0];
            if (0x61..=0x7a).contains(&sym) && (per < 2 || chunk[1] == 0) {
                lookup
                    .entry(sym - 0x20)
                    .or_insert((self.min_kc + i as u8, true));
            }
        }
        Ok(Keymap {
            per,
            syms: r.keysyms,
            lookup,
        })
    }

    fn fake(&self, event: u8, detail: u8) -> Result<()> {
        self.conn
            .xtest_fake_input(event, detail, CURRENT_TIME, self.root, 0, 0, 0)
            .map_err(xerr)?;
        Ok(())
    }

    // Presses check the stop signal and are recorded before they are sent, all under the lock
    // `release_all` takes. A stop from another thread therefore finds every key that is down.

    fn key_down(&self, ctx: &Ctx, kc: u8) -> Result<()> {
        let mut h = self.held();
        ctx.check()?;
        h.keys.insert(kc);
        self.fake(xproto::KEY_PRESS_EVENT, kc)
    }

    fn key_up(&self, kc: u8) -> Result<()> {
        let mut h = self.held();
        self.fake(xproto::KEY_RELEASE_EVENT, kc)?;
        h.keys.remove(&kc);
        Ok(())
    }

    fn button_down(&self, ctx: &Ctx, b: u8) -> Result<()> {
        let mut h = self.held();
        ctx.check()?;
        h.buttons.insert(b);
        self.fake(xproto::BUTTON_PRESS_EVENT, b)
    }

    fn button_up(&self, b: u8) -> Result<()> {
        let mut h = self.held();
        self.fake(xproto::BUTTON_RELEASE_EVENT, b)?;
        h.buttons.remove(&b);
        Ok(())
    }

    /// Taps `kc`, holding Shift if `shift`.
    fn tap(&self, ctx: &Ctx, kc: u8, shift: Option<u8>) -> Result<()> {
        if let Some(s) = shift {
            self.key_down(ctx, s)?;
        }
        self.key_down(ctx, kc)?;
        self.key_up(kc)?;
        if let Some(s) = shift {
            self.key_up(s)?;
        }
        self.sync()?;
        ctx.sleep(KEY_DELAY)
    }

    /// A keycode with no symbols, used for characters the layout lacks.
    fn spare_keycode(&self, map: &Keymap) -> Option<u8> {
        map.syms
            .chunks(map.per)
            .enumerate()
            .rev()
            .find(|(_, c)| c.iter().all(|s| *s == 0))
            .map(|(i, _)| self.min_kc + i as u8)
    }

    fn set_mapping(&self, kc: u8, per: usize, sym: u32) -> Result<()> {
        let mut syms = vec![0u32; per];
        if sym != 0 {
            syms[0] = sym;
            if per > 1 {
                syms[1] = sym;
            }
        }
        self.conn
            .change_keyboard_mapping(1, kc, per as u8, &syms)
            .map_err(xerr)?;
        self.sync()
    }

    fn restore_scratch(&self, per: usize) {
        let kc = self.held().scratch.take();
        if let Some(kc) = kc {
            // Give clients time to process the last key event first.
            std::thread::sleep(REMAP_DELAY);
            let _ = self.set_mapping(kc, per, 0);
        }
    }
}

impl WindowBackend for X11Desktop {
    fn monitors(&self, ctx: &Ctx) -> Result<Vec<Monitor>> {
        ctx.require(Capability::ObserveWindows)?;
        let workarea = self
            .prop32(self.root, self.atoms._NET_WORKAREA, AtomEnum::CARDINAL)
            .filter(|v| v.len() >= 4)
            .map(|v| Rect::new(v[0] as i32, v[1] as i32, v[2], v[3]));
        let mut out = Vec::new();
        if let Ok(Ok(r)) = self
            .conn
            .randr_get_monitors(self.root, true)
            .map(|c| c.reply())
        {
            for (i, m) in r.monitors.iter().enumerate() {
                let name = self
                    .conn
                    .get_atom_name(m.name)
                    .ok()
                    .and_then(|c| c.reply().ok())
                    .map(|n| String::from_utf8_lossy(&n.name).into_owned())
                    .unwrap_or_else(|| format!("Monitor {}", i + 1));
                let bounds = Rect::new(
                    i32::from(m.x),
                    i32::from(m.y),
                    u32::from(m.width),
                    u32::from(m.height),
                );
                out.push(Monitor {
                    id: name.clone(),
                    name,
                    bounds,
                    work_area: workarea.and_then(|w| w.intersection(&bounds)),
                    scale_factor: 1.0,
                    primary: m.primary,
                });
            }
        }
        if out.is_empty() {
            let bounds = Rect::new(0, 0, u32::from(self.screen_w), u32::from(self.screen_h));
            out.push(Monitor {
                id: "screen".into(),
                name: "Screen".into(),
                bounds,
                work_area: workarea.and_then(|w| w.intersection(&bounds)),
                scale_factor: 1.0,
                primary: true,
            });
        }
        if !out.iter().any(|m| m.primary) {
            out[0].primary = true;
        }
        Ok(out)
    }

    fn windows(&self, ctx: &Ctx) -> Result<Vec<WindowInfo>> {
        ctx.require(Capability::ObserveWindows)?;
        let active = self.active();
        let mut out = Vec::new();
        for w in self.client_windows()? {
            ctx.check()?;
            if let Some(i) = self.info(w, active) {
                if i.bounds.width > 1 && i.bounds.height > 1 {
                    out.push(i);
                }
            }
        }
        Ok(out)
    }

    fn focused_window(&self, ctx: &Ctx) -> Result<Option<WindowInfo>> {
        ctx.require(Capability::ObserveWindows)?;
        let Some(a) = self.active() else {
            return Ok(None);
        };
        Ok(self.info(a, Some(a)))
    }

    fn focus(&self, ctx: &Ctx, id: &WindowId) -> Result<()> {
        ctx.require(Capability::WindowControl)?;
        let w = parse_window_id(id)?;
        if self.wm_present() {
            // Source 2: a request on behalf of the user (pager-style), which
            // window managers honour without focus-stealing prevention.
            self.send_root_message(w, self.atoms._NET_ACTIVE_WINDOW, [2, CURRENT_TIME, 0, 0, 0])?;
        } else {
            self.conn
                .configure_window(w, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE))
                .map_err(xerr)?;
            self.conn
                .set_input_focus(InputFocus::PARENT, w, CURRENT_TIME)
                .map_err(xerr)?;
            self.sync()?;
        }
        Ok(())
    }

    fn set_bounds(&self, ctx: &Ctx, id: &WindowId, b: Rect) -> Result<()> {
        ctx.require(Capability::WindowControl)?;
        let w = parse_window_id(id)?;
        let (width, height) = (b.width.min(32767), b.height.min(32767));
        if self.wm_present() && self.wm_supports(self.atoms._NET_MOVERESIZE_WINDOW) {
            // Static gravity: x and y are the client area's position.
            let flags = 10 | (0xf << 8) | (2 << 12);
            self.send_root_message(
                w,
                self.atoms._NET_MOVERESIZE_WINDOW,
                [flags, b.x as u32, b.y as u32, width, height],
            )?;
        } else {
            self.conn
                .configure_window(
                    w,
                    &ConfigureWindowAux::new()
                        .x(b.x)
                        .y(b.y)
                        .width(width)
                        .height(height),
                )
                .map_err(xerr)?;
            self.sync()?;
        }
        Ok(())
    }

    fn close(&self, ctx: &Ctx, id: &WindowId) -> Result<()> {
        ctx.require(Capability::WindowControl)?;
        self.close_window(parse_window_id(id)?)
    }
}

impl X11Desktop {
    /// Polite close request (EWMH or WM_DELETE_WINDOW); never kills.
    fn close_window(&self, w: Window) -> Result<()> {
        if self.wm_present() && self.wm_supports(self.atoms._NET_CLOSE_WINDOW) {
            return self.send_root_message(
                w,
                self.atoms._NET_CLOSE_WINDOW,
                [CURRENT_TIME, 2, 0, 0, 0],
            );
        }
        let protocols = self
            .prop32(w, self.atoms.WM_PROTOCOLS, AtomEnum::ATOM)
            .unwrap_or_default();
        if !protocols.contains(&self.atoms.WM_DELETE_WINDOW) {
            return Err(AutomationError::unsupported(
                "close window",
                "the window does not accept close requests and Sky never force-closes",
            ));
        }
        let ev = ClientMessageEvent::new(
            32,
            w,
            self.atoms.WM_PROTOCOLS,
            [self.atoms.WM_DELETE_WINDOW, CURRENT_TIME, 0, 0, 0],
        );
        self.conn
            .send_event(false, w, EventMask::NO_EVENT, ev)
            .map_err(xerr)?;
        self.sync()
    }
}

impl InputBackend for X11Desktop {
    fn pointer_position(&self, ctx: &Ctx) -> Result<Point> {
        ctx.require(Capability::Input)?;
        let r = self
            .conn
            .query_pointer(self.root)
            .map_err(xerr)?
            .reply()
            .map_err(xerr)?;
        Ok(Point::new(i32::from(r.root_x), i32::from(r.root_y)))
    }

    fn move_pointer(&self, ctx: &Ctx, to: Point) -> Result<()> {
        ctx.require(Capability::Input)?;
        self.conn
            .xtest_fake_input(
                xproto::MOTION_NOTIFY_EVENT,
                0,
                CURRENT_TIME,
                self.root,
                clamp16(to.x),
                clamp16(to.y),
                0,
            )
            .map_err(xerr)?;
        self.sync()
    }

    fn button(&self, ctx: &Ctx, button: MouseButton, down: bool) -> Result<()> {
        ctx.require(Capability::Input)?;
        let code = button_code(button);
        if down {
            self.button_down(ctx, code)?;
        } else {
            self.button_up(code)?;
        }
        self.sync()
    }

    fn scroll(&self, ctx: &Ctx, dx: i32, dy: i32) -> Result<()> {
        ctx.require(Capability::Input)?;
        let mut clicks = Vec::new();
        if dy != 0 {
            clicks.push((if dy > 0 { 5u8 } else { 4 }, dy.unsigned_abs()));
        }
        if dx != 0 {
            clicks.push((if dx > 0 { 7u8 } else { 6 }, dx.unsigned_abs()));
        }
        for (b, n) in clicks {
            for _ in 0..n {
                self.button_down(ctx, b)?;
                self.button_up(b)?;
                self.sync()?;
                ctx.sleep(Duration::from_millis(8))?;
            }
        }
        Ok(())
    }

    fn key(&self, ctx: &Ctx, chord: &KeyChord) -> Result<()> {
        ctx.require(Capability::Input)?;
        let map = self.keymap()?;
        let mut mods = Vec::new();
        for m in &chord.modifiers {
            let (kc, _) = map
                .lookup
                .get(&modifier_keysym(*m))
                .copied()
                .ok_or_else(|| {
                    AutomationError::unsupported(format!("{m} key"), "not on the keyboard map")
                })?;
            mods.push(kc);
        }
        let sym = key_keysym(chord.key);
        let (kc, needs_shift) = map.lookup.get(&sym).copied().ok_or_else(|| {
            AutomationError::unsupported(format!("key {}", chord.key), "not on the keyboard map")
        })?;
        if needs_shift && !chord.has(Modifier::Shift) {
            if let Some((s, _)) = map.lookup.get(&modifier_keysym(Modifier::Shift)) {
                mods.push(*s);
            }
        }
        for m in &mods {
            self.key_down(ctx, *m)?;
        }
        self.key_down(ctx, kc)?;
        self.key_up(kc)?;
        for m in mods.iter().rev() {
            self.key_up(*m)?;
        }
        self.sync()?;
        ctx.sleep(KEY_DELAY)
    }

    fn type_text(&self, ctx: &Ctx, text: &str) -> Result<()> {
        ctx.require(Capability::Input)?;
        let map = self.keymap()?;
        let shift = map
            .lookup
            .get(&modifier_keysym(Modifier::Shift))
            .map(|s| s.0);
        let result = (|| {
            for c in text.chars() {
                ctx.check()?;
                let sym = char_keysym(c);
                if let Some(&(kc, needs_shift)) = map.lookup.get(&sym) {
                    self.tap(ctx, kc, if needs_shift { shift } else { None })?;
                    continue;
                }
                // Not on the layout: map it to a spare keycode for a moment.
                let kc = match self.held().scratch {
                    Some(kc) => kc,
                    None => self.spare_keycode(&map).ok_or_else(|| {
                        AutomationError::unsupported(
                            format!("typing {c:?}"),
                            "the keyboard map has no spare keycode",
                        )
                    })?,
                };
                {
                    let mut h = self.held();
                    ctx.check()?;
                    h.scratch = Some(kc);
                }
                self.set_mapping(kc, map.per, sym)?;
                ctx.sleep(REMAP_DELAY)?;
                self.tap(ctx, kc, None)?;
                ctx.sleep(REMAP_DELAY)?;
            }
            Ok(())
        })();
        self.restore_scratch(map.per);
        result
    }

    fn release_all(&self) {
        {
            let mut h = self.held();
            for b in std::mem::take(&mut h.buttons) {
                let _ = self.fake(xproto::BUTTON_RELEASE_EVENT, b);
            }
            for k in std::mem::take(&mut h.keys).into_iter().rev() {
                let _ = self.fake(xproto::KEY_RELEASE_EVENT, k);
            }
        }
        let _ = self.sync();
        if self.held().scratch.is_some() {
            if let Ok(map) = self.keymap() {
                self.restore_scratch(map.per);
            }
        }
    }
}

impl CaptureBackend for X11Desktop {
    fn capture(&self, ctx: &Ctx, rect: Rect) -> Result<CapturedImage> {
        ctx.require(Capability::ScreenCapture)?;
        let screen = Rect::new(0, 0, u32::from(self.screen_w), u32::from(self.screen_h));
        let r = rect
            .intersection(&screen)
            .ok_or_else(|| AutomationError::Invalid("region outside the X screen".into()))?;
        let setup = self.conn.setup();
        let w = r.width as usize;
        let rows_per = (CAPTURE_CHUNK / (w * 4)).max(1);
        let mut rgba = Vec::with_capacity(w * r.height as usize * 4);
        let mut y = 0usize;
        while y < r.height as usize {
            ctx.check()?;
            let rows = rows_per.min(r.height as usize - y);
            let img = self
                .conn
                .get_image(
                    ImageFormat::Z_PIXMAP,
                    self.root,
                    clamp16(r.x),
                    clamp16(r.y + y as i32),
                    w as u16,
                    rows as u16,
                    !0,
                )
                .map_err(xerr)?
                .reply()
                .map_err(xerr)?;
            let bpp = setup
                .pixmap_formats
                .iter()
                .find(|f| f.depth == img.depth)
                .map(|f| f.bits_per_pixel)
                .unwrap_or(0);
            if bpp != 32 || img.data.len() < w * rows * 4 {
                return Err(AutomationError::unsupported(
                    "screen capture",
                    format!("unsupported pixel format (depth {}, {bpp} bpp)", img.depth),
                ));
            }
            let lsb = setup.image_byte_order == xproto::ImageOrder::LSB_FIRST;
            for px in img.data[..w * rows * 4].as_chunks::<4>().0 {
                let (r_, g, b) = if lsb {
                    (px[2], px[1], px[0])
                } else {
                    (px[1], px[2], px[3])
                };
                rgba.extend_from_slice(&[r_, g, b, 255]);
            }
            y += rows;
        }
        CapturedImage::new(r, r.width, r.height, rgba)
    }
}

impl AppBackend for X11Desktop {
    fn launch(&self, ctx: &Ctx, program: &str, args: &[String]) -> Result<u32> {
        ctx.require(Capability::AppControl)?;
        super::spawn_detached(program, args)
    }

    fn quit(&self, ctx: &Ctx, pid: u32) -> Result<()> {
        ctx.require(Capability::AppControl)?;
        let active = self.active();
        let wins: Vec<WindowInfo> = self
            .client_windows()?
            .into_iter()
            .filter_map(|w| self.info(w, active))
            .filter(|i| i.pid == Some(pid))
            .collect();
        if wins.is_empty() {
            return Err(AutomationError::NotFound(format!(
                "windows of process {pid}"
            )));
        }
        for w in wins {
            self.close_window(parse_window_id(&w.id)?)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keysyms() {
        assert_eq!(char_keysym('a'), 0x61);
        assert_eq!(char_keysym('ä'), 0xe4);
        assert_eq!(char_keysym('€'), 0x0100_20ac);
        assert_eq!(char_keysym('\n'), 0xff0d);
        assert_eq!(key_keysym(Key::F(1)), 0xffbe);
        assert_eq!(key_keysym(Key::F(12)), 0xffc9);
    }

    #[test]
    fn window_ids_round_trip() {
        let id = window_id(0x3a0_0007);
        assert_eq!(id.0, "x11:0x3a00007");
        assert_eq!(parse_window_id(&id).unwrap(), 0x3a0_0007);
        assert!(parse_window_id(&WindowId("hwnd:0x1".into())).is_err());
    }
}
