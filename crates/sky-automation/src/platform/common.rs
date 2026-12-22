//! Pieces shared by the native backends.

use std::process::{Command, Stdio};
use std::sync::Mutex;

use crate::action::Capability;
use crate::backend::{AppBackend, ClipboardBackend, Ctx};
use crate::error::{AutomationError, Result};

/// The system clipboard (text only) through `arboard`. One instance is
/// kept alive because on X11 the data is served by the owning process.
pub struct SystemClipboard {
    inner: Mutex<Option<arboard::Clipboard>>,
}

impl SystemClipboard {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(None),
        }
    }

    fn with<T>(&self, f: impl FnOnce(&mut arboard::Clipboard) -> Result<T>) -> Result<T> {
        let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if g.is_none() {
            *g =
                Some(arboard::Clipboard::new().map_err(|e| {
                    AutomationError::Backend(format!("clipboard unavailable: {e}"))
                })?);
        }
        f(g.as_mut().expect("initialised above"))
    }
}

impl Default for SystemClipboard {
    fn default() -> Self {
        Self::new()
    }
}

impl ClipboardBackend for SystemClipboard {
    fn read_text(&self, ctx: &Ctx) -> Result<Option<String>> {
        ctx.require(Capability::ClipboardRead)?;
        self.with(|c| match c.get_text() {
            Ok(t) => Ok(Some(t)),
            Err(arboard::Error::ContentNotAvailable) => Ok(None),
            Err(e) => Err(AutomationError::Backend(format!("clipboard: {e}"))),
        })
    }

    fn write_text(&self, ctx: &Ctx, text: &str) -> Result<()> {
        ctx.require(Capability::ClipboardWrite)?;
        self.with(|c| {
            c.set_text(text)
                .map_err(|e| AutomationError::Backend(format!("clipboard: {e}")))
        })
    }
}

/// Starts a program without a shell, detached from Sky's terminal and
/// process group, and reaps it in the background. Returns its pid.
pub fn spawn_detached(program: &str, args: &[String]) -> Result<u32> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| AutomationError::Backend(format!("cannot start {program}: {e}")))?;
    let pid = child.id();
    std::thread::Builder::new()
        .name("sky-reap".into())
        .spawn(move || {
            let _ = child.wait();
        })
        .map_err(AutomationError::backend)?;
    Ok(pid)
}

/// Launching only; for sessions where other windows cannot be closed.
pub struct SpawnOnlyApps {
    pub reason: &'static str,
}

impl AppBackend for SpawnOnlyApps {
    fn launch(&self, ctx: &Ctx, program: &str, args: &[String]) -> Result<u32> {
        ctx.require(Capability::AppControl)?;
        spawn_detached(program, args)
    }

    fn quit(&self, ctx: &Ctx, _pid: u32) -> Result<()> {
        ctx.require(Capability::AppControl)?;
        Err(AutomationError::unsupported(
            "quit application",
            self.reason,
        ))
    }
}
