//! Linux: X11 (EWMH, XTest, RandR, GetImage), AT-SPI for accessibility on
//! X11 and Wayland, and the system clipboard.
//!
//! Wayland sessions get AT-SPI trees and element actions, a read-only
//! window list from AT-SPI, launching and the clipboard. Synthetic input,
//! screen capture and window control need XDG portals (RemoteDesktop,
//! ScreenCast) and are not implemented yet; they report `Unsupported`.

pub mod atspi;
pub mod x11;

use std::sync::Arc;

use crate::action::Capability;
use crate::backend::{
    Backend, FeatureSupport, OsPermission, OsPermissionProbe, OsPermissionStatus, PermissionState,
    Support,
};
use crate::error::{AutomationError, Result};
use crate::ocr::TesseractCli;

use super::common::{SpawnOnlyApps, SystemClipboard};

pub(crate) use super::common::spawn_detached;

/// The display server of the current session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Session {
    X11,
    Wayland,
    None,
}

/// Wayland wins when both `WAYLAND_DISPLAY` and `DISPLAY` are set: X11
/// calls would only reach XWayland clients.
pub fn detect_session_from(session_type: Option<&str>, wayland: bool, x11: bool) -> Session {
    match session_type {
        Some("wayland") => Session::Wayland,
        Some("x11") if x11 => Session::X11,
        _ if wayland => Session::Wayland,
        _ if x11 => Session::X11,
        _ => Session::None,
    }
}

pub fn detect_session() -> Session {
    let st = std::env::var("XDG_SESSION_TYPE").ok();
    let set = |k: &str| std::env::var_os(k).is_some_and(|v| !v.is_empty());
    detect_session_from(st.as_deref(), set("WAYLAND_DISPLAY"), set("DISPLAY"))
}

struct LinuxPermissions;

impl OsPermissionProbe for LinuxPermissions {
    fn required_for(&self, cap: Capability) -> Vec<OsPermission> {
        match cap {
            Capability::ObserveUi | Capability::ElementControl => {
                vec![OsPermission::AccessibilityBus]
            }
            _ => vec![],
        }
    }

    fn status(&self, permission: OsPermission) -> OsPermissionStatus {
        let state = match permission {
            // Many desktops leave the flag off while applications still
            // register, so "off" is reported as unknown, not denied.
            OsPermission::AccessibilityBus => match atspi::accessibility_enabled() {
                Some(true) => PermissionState::Granted,
                _ => PermissionState::Unknown,
            },
            _ => PermissionState::Unknown,
        };
        OsPermissionStatus {
            permission,
            state,
            how_to_grant: "Turn on assistive technologies in your desktop's accessibility settings \
                           (GNOME: gsettings set org.gnome.desktop.interface toolkit-accessibility true), \
                           then restart the applications."
                .into(),
        }
    }

    fn request(&self, _permission: OsPermission) -> Result<()> {
        Err(AutomationError::unsupported(
            "permission request",
            "Linux has no prompt for this; change the setting in the desktop settings",
        ))
    }
}

fn feature(capability: Capability, support: Support, note: &str) -> FeatureSupport {
    FeatureSupport {
        capability,
        support,
        note: note.into(),
    }
}

/// Builds the Linux backend for the current session.
pub fn backend() -> Backend {
    let session = detect_session();
    let name = match session {
        Session::X11 => "x11",
        Session::Wayland => "wayland",
        Session::None => "none",
    };
    let mut b = Backend::empty("linux", name);
    let mut features = Vec::new();

    let a11y = atspi::Atspi::connect().ok().map(Arc::new);
    match &a11y {
        Some(a) => {
            b.accessibility = Some(a.clone());
            features.push(feature(
                Capability::ObserveUi,
                Support::Supported,
                "AT-SPI 2",
            ));
            features.push(feature(
                Capability::ElementControl,
                Support::Supported,
                "AT-SPI 2 actions, text and value interfaces",
            ));
        }
        None => {
            features.push(feature(
                Capability::ObserveUi,
                Support::Unsupported,
                "the accessibility bus is not reachable",
            ));
            features.push(feature(
                Capability::ElementControl,
                Support::Unsupported,
                "the accessibility bus is not reachable",
            ));
        }
    }

    match session {
        Session::X11 => match x11::X11Desktop::connect() {
            Ok(x) => {
                let x = Arc::new(x);
                b.windows = Some(x.clone());
                b.input = Some(x.clone());
                b.capture = Some(x.clone());
                b.apps = Some(x);
                features.push(feature(
                    Capability::ObserveWindows,
                    Support::Supported,
                    "EWMH, RandR",
                ));
                features.push(feature(
                    Capability::WindowControl,
                    Support::Supported,
                    "EWMH; without a window manager, core X11 requests",
                ));
                features.push(feature(Capability::Input, Support::Supported, "XTEST"));
                features.push(feature(
                    Capability::ScreenCapture,
                    Support::Supported,
                    "GetImage on the root window",
                ));
                features.push(feature(
                    Capability::AppControl,
                    Support::Supported,
                    "spawn without a shell; quit closes the app's windows",
                ));
            }
            Err(e) => {
                let note = format!("X11 connection failed: {e}");
                for c in [
                    Capability::ObserveWindows,
                    Capability::WindowControl,
                    Capability::Input,
                    Capability::ScreenCapture,
                ] {
                    features.push(feature(c, Support::Unsupported, &note));
                }
            }
        },
        Session::Wayland | Session::None => {
            let reason = if session == Session::Wayland {
                "Wayland: needs the RemoteDesktop/ScreenCast portals (not implemented yet)"
            } else {
                "no graphical session"
            };
            if let Some(a) = &a11y {
                b.windows = Some(Arc::new(atspi::AtspiWindows(a.clone())));
                features.push(feature(
                    Capability::ObserveWindows,
                    Support::Partial,
                    "AT-SPI application frames; positions may be window-relative",
                ));
            } else {
                features.push(feature(
                    Capability::ObserveWindows,
                    Support::Unsupported,
                    reason,
                ));
            }
            b.apps = Some(Arc::new(SpawnOnlyApps {
                reason: "other applications' windows cannot be closed on Wayland",
            }));
            features.push(feature(
                Capability::AppControl,
                Support::Partial,
                "launch only",
            ));
            for c in [
                Capability::WindowControl,
                Capability::Input,
                Capability::ScreenCapture,
            ] {
                features.push(feature(c, Support::Unsupported, reason));
            }
        }
    }

    b.clipboard = Some(Arc::new(SystemClipboard::new()));
    features.push(feature(
        Capability::ClipboardRead,
        Support::Supported,
        "text",
    ));
    features.push(feature(
        Capability::ClipboardWrite,
        Support::Supported,
        "text",
    ));
    b.ocr = TesseractCli::detect("eng").map(|t| Arc::new(t) as _);
    b.permissions = Some(Arc::new(LinuxPermissions));
    b.info.features = features;
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_detection() {
        assert_eq!(
            detect_session_from(Some("wayland"), true, true),
            Session::Wayland
        );
        assert_eq!(detect_session_from(Some("x11"), false, true), Session::X11);
        assert_eq!(detect_session_from(None, true, true), Session::Wayland);
        assert_eq!(detect_session_from(None, false, true), Session::X11);
        assert_eq!(
            detect_session_from(Some("tty"), false, false),
            Session::None
        );
    }
}
