//! Sandbox for the commands of a folder task (ADR 0023). Prototype: the app
//! does not use it yet.
//!
//! A command may write in the task folder and in a private temp folder, read
//! the system folders and what the caller lists, and nothing else. It cannot
//! open sockets, so it has no network and reaches neither the keychain nor
//! any other service of the session.
//!
//! The rules are set up by a helper process: Sky starts its own binary again
//! with [`HELPER_ARG`], the helper restricts itself and then becomes the
//! command. If any required part fails, the command does not start.
//!
//! Linux only. [`support`] says why when it does not work.

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Command;

use serde::{Deserialize, Serialize};

#[cfg(target_os = "linux")]
mod linux;

/// First argument that turns the binary into the helper.
pub const HELPER_ARG: &str = "--sky-sandbox-exec";
/// Exit code of the helper when the command could not be started.
pub const HELPER_FAILED: i32 = 125;

/// Environment variables a command keeps. No keys, no session addresses.
const KEPT_ENV: [&str; 4] = ["PATH", "LANG", "LC_ALL", "TZ"];

/// What a command may touch.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Policy {
    /// The task folder: read, write, run. Also the working directory.
    pub folder: PathBuf,
    /// An empty folder for this command. It becomes `HOME` and `TMPDIR`.
    pub temp: PathBuf,
    /// More folders to read and run from, for example a toolchain. Never a
    /// folder that holds credentials: a part of a folder cannot be left out.
    #[serde(default)]
    pub readable: Vec<PathBuf>,
}

#[derive(Debug, thiserror::Error)]
pub enum SandboxError {
    #[error("no sandbox on this computer: {0}")]
    Unsupported(String),
    #[error("{0} is not an absolute path to a folder")]
    NotAFolder(PathBuf),
    #[error("the sandbox could not be set up: {0}")]
    Setup(String),
    #[error("the command could not be started: {0}")]
    Start(std::io::Error),
}

/// Whether commands can be confined here.
pub fn support() -> Result<(), SandboxError> {
    #[cfg(target_os = "linux")]
    return linux::support();
    #[cfg(not(target_os = "linux"))]
    Err(SandboxError::Unsupported(
        "only Linux has one so far".into(),
    ))
}

/// Builds the confined command. `helper` is a binary that calls
/// [`run_helper`] when it sees [`HELPER_ARG`].
pub fn command(
    helper: impl Into<PathBuf>,
    policy: &Policy,
    program: impl Into<OsString>,
    args: impl IntoIterator<Item = OsString>,
) -> Result<Command, SandboxError> {
    support()?;
    for dir in [&policy.folder, &policy.temp]
        .into_iter()
        .chain(&policy.readable)
    {
        if !dir.is_absolute() || !dir.is_dir() {
            return Err(SandboxError::NotAFolder(dir.clone()));
        }
    }
    let json = serde_json::to_string(policy).map_err(|e| SandboxError::Setup(e.to_string()))?;
    let mut cmd = Command::new(helper.into());
    cmd.arg(HELPER_ARG).arg(json).arg(program.into()).args(args);
    cmd.env_clear();
    for name in KEPT_ENV {
        if let Some(value) = std::env::var_os(name) {
            cmd.env(name, value);
        }
    }
    cmd.env("HOME", &policy.temp)
        .env("TMPDIR", &policy.temp)
        .env("TERM", "dumb")
        .current_dir(&policy.folder)
        .stdin(std::process::Stdio::null());
    Ok(cmd)
}

/// The helper: `args` are the arguments after [`HELPER_ARG`]. Returns only
/// when the command could not be started; the caller then exits with
/// [`HELPER_FAILED`].
pub fn run_helper(args: impl IntoIterator<Item = OsString>) -> SandboxError {
    let mut args = args.into_iter();
    let policy = args
        .next()
        .and_then(|a| a.into_string().ok())
        .and_then(|a| serde_json::from_str::<Policy>(&a).ok());
    let (Some(policy), Some(program)) = (policy, args.next()) else {
        return SandboxError::Setup("the helper was called with wrong arguments".into());
    };
    #[cfg(target_os = "linux")]
    return linux::exec(&policy, &program, args);
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (policy, program);
        SandboxError::Unsupported("only Linux has one so far".into())
    }
}
