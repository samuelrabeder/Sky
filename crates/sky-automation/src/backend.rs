//! Backend traits implemented per platform.
//!
//! Every method takes a [`Ctx`], and only the engine can create one, after
//! the permission gate granted the matching [`Capability`]. Calling a backend
//! without a gate decision is therefore a compile error, not a convention:
//!
//! ```compile_fail
//! use sky_automation::backend::Ctx;
//! let ctx = Ctx { capability: sky_automation::Capability::Input }; // private fields
//! ```
//!
//! The one exception is [`InputBackend::release_all`], which only lets go of
//! keys and buttons and must work even after the emergency stop.

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::action::{Capability, MouseButton};
use crate::cancel::Cancellation;
use crate::error::{AutomationError, Result};
use crate::geometry::{Monitor, Point, Rect};
use crate::image::CapturedImage;
use crate::key::KeyChord;
use crate::model::{Element, ElementAction, ElementId, WindowId, WindowInfo};

/// Proof that the permission gate allowed one capability for one step, plus
/// the step's cancellation and deadline.
pub struct Ctx {
    capability: Capability,
    cancel: Cancellation,
    deadline: Instant,
}

impl Ctx {
    pub(crate) fn new(capability: Capability, cancel: Cancellation, deadline: Instant) -> Self {
        Self {
            capability,
            cancel,
            deadline,
        }
    }

    pub fn capability(&self) -> Capability {
        self.capability
    }

    /// Fails unless this context grants `cap`. Backends call it first, as a
    /// second line of defence behind the engine.
    pub fn require(&self, cap: Capability) -> Result<()> {
        if self.capability == cap {
            Ok(())
        } else {
            Err(AutomationError::Denied(format!(
                "backend called with a {:?} grant for a {cap:?} operation",
                self.capability
            )))
        }
    }

    /// Fails if the run was cancelled or the step deadline passed. Long
    /// operations (typing, dragging, tree walks) call it in their loops.
    pub fn check(&self) -> Result<()> {
        self.cancel.check()?;
        if Instant::now() >= self.deadline {
            return Err(AutomationError::Limit {
                kind: crate::error::LimitKind::StepTime,
                detail: "step time limit reached".into(),
            });
        }
        Ok(())
    }

    /// Interruptible sleep that also respects the deadline.
    pub fn sleep(&self, d: Duration) -> Result<()> {
        let remaining = self.deadline.saturating_duration_since(Instant::now());
        self.cancel.sleep(d.min(remaining))?;
        self.check()
    }

    pub fn deadline(&self) -> Instant {
        self.deadline
    }

    pub fn cancellation(&self) -> &Cancellation {
        &self.cancel
    }
}

/// Bounds for accessibility tree reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TreeLimits {
    pub max_depth: u32,
    pub max_nodes: usize,
}

impl Default for TreeLimits {
    fn default() -> Self {
        Self {
            max_depth: 30,
            max_nodes: 5_000,
        }
    }
}

/// Monitors and top-level windows.
pub trait WindowBackend: Send + Sync {
    fn monitors(&self, ctx: &Ctx) -> Result<Vec<Monitor>>;
    /// Visible top-level windows, front to back where the platform knows
    /// the stacking order.
    fn windows(&self, ctx: &Ctx) -> Result<Vec<WindowInfo>>;
    fn focused_window(&self, ctx: &Ctx) -> Result<Option<WindowInfo>> {
        Ok(self.windows(ctx)?.into_iter().find(|w| w.focused))
    }
    fn focus(&self, ctx: &Ctx, id: &WindowId) -> Result<()>;
    fn set_bounds(&self, ctx: &Ctx, id: &WindowId, bounds: Rect) -> Result<()>;
    /// Polite close request; never force-kills.
    fn close(&self, ctx: &Ctx, id: &WindowId) -> Result<()>;
}

/// Starting and quitting applications.
pub trait AppBackend: Send + Sync {
    /// Starts `program` without a shell and returns its process id.
    fn launch(&self, ctx: &Ctx, program: &str, args: &[String]) -> Result<u32>;
    /// Asks the application to quit gracefully (it may show a save dialog).
    fn quit(&self, ctx: &Ctx, pid: u32) -> Result<()>;
}

/// Accessibility trees and element actions.
pub trait AccessibilityBackend: Send + Sync {
    fn tree(&self, ctx: &Ctx, window: &WindowInfo, limits: TreeLimits) -> Result<Element>;
    fn perform(
        &self,
        ctx: &Ctx,
        window: &WindowInfo,
        element: &ElementId,
        action: ElementAction,
        value: Option<&str>,
    ) -> Result<()>;
    /// The element with keyboard focus, if the platform can tell.
    fn focused_element(&self, _ctx: &Ctx) -> Result<Option<Element>> {
        Ok(None)
    }
}

/// Synthetic keyboard and pointer input.
pub trait InputBackend: Send + Sync {
    fn pointer_position(&self, ctx: &Ctx) -> Result<Point>;
    fn move_pointer(&self, ctx: &Ctx, to: Point) -> Result<()>;
    /// See [`release_all`](Self::release_all) for the rule on pressing.
    fn button(&self, ctx: &Ctx, button: MouseButton, down: bool) -> Result<()>;
    /// Scroll by lines; positive `dy` is down, positive `dx` right.
    fn scroll(&self, ctx: &Ctx, dx: i32, dy: i32) -> Result<()>;
    /// Press and release a chord.
    fn key(&self, ctx: &Ctx, chord: &KeyChord) -> Result<()>;
    /// Type text, honouring `ctx.check()` between characters.
    fn type_text(&self, ctx: &Ctx, text: &str) -> Result<()>;
    /// Release every key and button this backend is holding. Needs no grant.
    ///
    /// Also called from another thread than the run, right after the stop
    /// signal. Nothing may stay pressed after it, so a press must check
    /// `ctx.check()` and be recorded as held under the same lock that
    /// `release_all` takes: it is then either refused or released.
    fn release_all(&self);
}

pub trait CaptureBackend: Send + Sync {
    /// Captures a rectangle of the virtual desktop. `rect` is already
    /// clamped to the screens and size-limited by the engine.
    fn capture(&self, ctx: &Ctx, rect: Rect) -> Result<CapturedImage>;
}

pub trait ClipboardBackend: Send + Sync {
    /// Plain text on the clipboard, or `None` if it holds no text.
    fn read_text(&self, ctx: &Ctx) -> Result<Option<String>>;
    fn write_text(&self, ctx: &Ctx, text: &str) -> Result<()>;
}

/// A recognised word or line, in image coordinates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrWord {
    pub text: String,
    pub bounds: Rect,
    /// 0.0 to 1.0.
    pub confidence: f32,
}

pub trait OcrEngine: Send + Sync {
    fn name(&self) -> &str;
    fn recognize(&self, ctx: &Ctx, image: &CapturedImage) -> Result<Vec<OcrWord>>;
}

/// Operating-system permissions Sky may need.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OsPermission {
    /// macOS Accessibility (input, element control, window control).
    Accessibility,
    /// macOS Screen Recording (pixels and other apps' window titles).
    ScreenRecording,
    /// Linux: the accessibility bus must be enabled for AT-SPI.
    AccessibilityBus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PermissionState {
    Granted,
    Denied,
    /// The platform cannot tell without trying.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OsPermissionStatus {
    pub permission: OsPermission,
    pub state: PermissionState,
    /// How the user grants it (for the permissions screen).
    pub how_to_grant: String,
}

/// Reports OS permission state. Sky never changes permissions itself;
/// `request` only opens the system prompt or settings page and is only
/// called from an explicit user action in the UI.
pub trait OsPermissionProbe: Send + Sync {
    /// The permissions a capability needs on this platform.
    fn required_for(&self, cap: Capability) -> Vec<OsPermission>;
    fn status(&self, permission: OsPermission) -> OsPermissionStatus;
    fn request(&self, permission: OsPermission) -> Result<()>;
}

/// How well this platform supports a capability.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Support {
    Supported,
    Partial,
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeatureSupport {
    pub capability: Capability,
    pub support: Support,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlatformInfo {
    /// `linux`, `windows` or `macos`.
    pub os: String,
    /// `x11`, `wayland`, `win32`, `quartz`, `mock`, ...
    pub session: String,
    pub features: Vec<FeatureSupport>,
}

/// A set of backends. Missing parts make the matching actions fail with
/// [`AutomationError::NoBackend`] or `Unsupported`.
#[derive(Clone)]
pub struct Backend {
    pub info: PlatformInfo,
    pub windows: Option<Arc<dyn WindowBackend>>,
    pub apps: Option<Arc<dyn AppBackend>>,
    pub accessibility: Option<Arc<dyn AccessibilityBackend>>,
    pub input: Option<Arc<dyn InputBackend>>,
    pub capture: Option<Arc<dyn CaptureBackend>>,
    pub clipboard: Option<Arc<dyn ClipboardBackend>>,
    pub ocr: Option<Arc<dyn OcrEngine>>,
    pub permissions: Option<Arc<dyn OsPermissionProbe>>,
}

impl Backend {
    /// A backend with no parts (everything unsupported).
    pub fn empty(os: &str, session: &str) -> Self {
        Self {
            info: PlatformInfo {
                os: os.into(),
                session: session.into(),
                features: Vec::new(),
            },
            windows: None,
            apps: None,
            accessibility: None,
            input: None,
            capture: None,
            clipboard: None,
            ocr: None,
            permissions: None,
        }
    }

    /// OS permission state for every permission any capability needs.
    pub fn os_permissions(&self) -> Vec<OsPermissionStatus> {
        let Some(p) = &self.permissions else {
            return Vec::new();
        };
        let mut seen = Vec::new();
        for cap in ALL_CAPABILITIES {
            for perm in p.required_for(cap) {
                if !seen.contains(&perm) {
                    seen.push(perm);
                }
            }
        }
        seen.into_iter().map(|perm| p.status(perm)).collect()
    }
}

pub(crate) const ALL_CAPABILITIES: [Capability; 9] = [
    Capability::ObserveWindows,
    Capability::ObserveUi,
    Capability::ScreenCapture,
    Capability::ClipboardRead,
    Capability::ClipboardWrite,
    Capability::ElementControl,
    Capability::Input,
    Capability::WindowControl,
    Capability::AppControl,
];
