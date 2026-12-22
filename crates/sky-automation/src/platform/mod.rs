//! Native backends. [`native_backend`] picks the one for the running
//! platform and session type.
//!
//! Status: Linux (X11 and AT-SPI) is implemented. Windows (UI Automation,
//! Win32) and macOS (Accessibility, Quartz, ScreenCaptureKit) backends are
//! not implemented yet; on those systems the backend is empty and every
//! action fails with `NoBackend`.

pub mod common;
#[cfg(target_os = "linux")]
pub mod linux;

use crate::backend::Backend;

/// The backend for this machine. Parts that the platform or session cannot
/// provide are left out and explained in `Backend::info.features`.
pub fn native_backend() -> Backend {
    #[cfg(target_os = "linux")]
    {
        linux::backend()
    }
    #[cfg(not(target_os = "linux"))]
    {
        Backend::empty(std::env::consts::OS, "not implemented")
    }
}
