//! The permission interface the engine asks before every capability use.
//!
//! The engine does not decide policy. It describes each use of a capability
//! in a [`GateRequest`] and asks a [`PermissionGate`]. In the app the gate is
//! an adapter over the permission broker (`sky-permissions`): the request
//! carries the broker's capability id ([`GateRequest::permission`]), the
//! application scope, the taint flag and a summary, and the returned
//! [`Authorization`] is verified again immediately before the action runs.
//!
//! [`DenyAll`] is the default. [`StaticGate`] is a fixed allow list for tests
//! and development tools; it is not a policy store.

use std::collections::BTreeSet;

use serde::Serialize;

use crate::action::{Action, Capability, Mode};
use crate::cancel::Cancellation;
use crate::key::{Key, Modifier};
use crate::preview::Preview;

/// Facts the engine knows about a request. They describe; they do not
/// decide.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Facts {
    /// The step is planned only (dry run); nothing will execute.
    pub dry_run: bool,
    pub mode: Option<Mode>,
    /// Keyboard or pointer input without a focus check.
    pub unguarded_input: bool,
    /// Typing into an element whose protection state is unknown.
    pub secure_state_unknown: bool,
    /// The action closes windows or quits applications.
    pub destructive: bool,
    /// The step reverses an earlier one (rollback).
    pub rollback: bool,
    /// The read is for verifying an earlier action.
    pub verification: bool,
    /// The key chord, for key presses.
    pub key_chord: Option<String>,
    /// Number of characters typed or written.
    pub text_len: Option<usize>,
}

/// One request for permission.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GateRequest {
    pub run_id: u64,
    pub step: usize,
    pub capability: Capability,
    /// Capability id in the permission broker's vocabulary
    /// (`input.keyboard`, `input.mouse`, `app.launch`, `app.control`,
    /// `screen.capture`, `screen.accessibility`, `clipboard.read`,
    /// `clipboard.write`).
    pub permission: &'static str,
    /// Application the request is scoped to (executable or bundle name), when
    /// known. `None` means the target is the desktop as a whole.
    pub app: Option<String>,
    /// Always `"automation"`.
    pub source: &'static str,
    /// Untrusted content (screen text, web pages, files) influenced the plan.
    pub tainted: bool,
    /// Plain-language description for the prompt.
    pub summary: String,
    pub preview: Option<Preview>,
    pub facts: Facts,
}

/// A refusal, with a reason that can be shown to the user.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct Denial(pub String);

/// An approval. Verified again immediately before acting; it fails after
/// the emergency stop, a revocation or expiry.
pub trait Authorization: Send {
    fn verify(&self) -> Result<(), Denial>;
}

/// Decides whether a capability may be used. May block (for example while
/// the user answers a prompt) and should return promptly once `cancel`
/// fires.
pub trait PermissionGate: Send + Sync {
    fn authorize(
        &self,
        request: &GateRequest,
        cancel: &Cancellation,
    ) -> Result<Box<dyn Authorization>, Denial>;
}

/// The broker capability id for an action's primary capability. `app` is the application that
/// receives it, when known.
pub fn permission_id(action: &Action, cap: Capability, app: Option<&str>) -> &'static str {
    match cap {
        Capability::Input | Capability::ElementControl
            if app.is_some_and(is_command_line) || opens_a_launcher(action) =>
        {
            "shell.execute"
        }
        Capability::ObserveWindows | Capability::ObserveUi => "screen.accessibility",
        Capability::ScreenCapture => "screen.capture",
        Capability::ClipboardRead => "clipboard.read",
        Capability::ClipboardWrite => "clipboard.write",
        Capability::ElementControl | Capability::WindowControl => "app.control",
        Capability::AppControl => match action {
            Action::OpenApp { program, args } => launch_permission(program, args),
            _ => "app.control",
        },
        Capability::Input => {
            if action.is_keyboard_input() {
                "input.keyboard"
            } else {
                "input.mouse"
            }
        }
    }
}

/// Programs that run other code or give a shell. Starting one is code execution, whatever its
/// arguments are. Compared by lower-cased file name without `.exe`/`.com`; entries ending in `*`
/// match every name that starts with the rest (`python3.12`, `pythonw`).
const INTERPRETERS: &[&str] = &[
    // Shells and wrappers that run another command.
    "sh",
    "bash",
    "dash",
    "zsh",
    "fish",
    "ksh",
    "csh",
    "tcsh",
    "ash",
    "busybox",
    "env",
    "xargs",
    "sudo",
    "su",
    "doas",
    "pkexec",
    "nohup",
    "setsid",
    "exec",
    "script",
    "watch",
    "timeout",
    "cmd",
    "powershell",
    "pwsh",
    "wsl",
    "osascript",
    "automator",
    "shortcuts",
    // Scripting runtimes.
    "python*",
    "pypy*",
    "perl*",
    "ruby*",
    "php*",
    "node*",
    "deno",
    "bun",
    "lua*",
    "tclsh*",
    "wish*",
    "java",
    "javaw",
    "jshell",
    "wscript",
    "cscript",
    "mshta",
    "rundll32",
    "regsvr32",
    // Terminals: a terminal is a shell the next keystrokes talk to.
    "xterm",
    "uxterm",
    "rxvt",
    "urxvt",
    "gnome-terminal",
    "konsole",
    "xfce4-terminal",
    "alacritty",
    "kitty",
    "wezterm",
    "terminator",
    "tilix",
    "terminal",
    "iterm",
    "iterm2",
    "wt",
    "conhost",
];

/// Applications whose window takes commands. What is typed there runs as a program, so input into
/// them is code execution (review item R-49). Names that contain "term" are matched as well.
const COMMAND_LINES: &[&str] = &[
    "konsole",
    "yakuake",
    "guake",
    "alacritty",
    "kitty",
    "ghostty",
    "tilix",
    "ptyxis",
    "org.gnome.ptyxis",
    "foot",
    "rxvt",
    "urxvt",
    "st",
    "st-256color",
    "warp",
    "hyper",
    "tabby",
    "wt",
    "conhost",
    "openconsole",
    "cmd",
    "powershell",
    "powershell_ise",
    "pwsh",
    "wsl",
    "mintty",
];

fn is_command_line(app: &str) -> bool {
    let lower = app.trim().to_lowercase();
    let name = lower.strip_suffix(".exe").unwrap_or(&lower);
    name.contains("term") || COMMAND_LINES.contains(&name)
}

/// Shortcuts that open a field in which the next text starts a program: the Windows key menu and
/// Run dialog, Spotlight, Alt+F2.
fn opens_a_launcher(action: &Action) -> bool {
    let Action::PressKey { chord } = action else {
        return false;
    };
    match chord.key {
        Key::Space => chord.has(Modifier::Meta),
        // On macOS these are Quit, Save and Cut.
        Key::Char('r' | 's' | 'x' | 'q') => {
            chord.has(Modifier::Meta) && cfg!(not(target_os = "macos"))
        }
        Key::F(2) => chord.has(Modifier::Alt),
        Key::Escape => chord.modifiers == [Modifier::Control],
        _ => false,
    }
}

/// File extensions of scripts and installers: starting one runs its content.
const SCRIPT_EXTENSIONS: &[&str] = &[
    "sh", "bash", "zsh", "bat", "cmd", "ps1", "psm1", "vbs", "vbe", "js", "jse", "wsf", "wsh",
    "py", "pyw", "pl", "rb", "php", "jar", "msi", "scr", "lnk", "desktop", "command",
];

fn is_interpreter(file_name: &str) -> bool {
    let lower = file_name.to_lowercase();
    let name = lower
        .strip_suffix(".exe")
        .or_else(|| lower.strip_suffix(".com"))
        .unwrap_or(&lower);
    INTERPRETERS.iter().any(|i| match i.strip_suffix('*') {
        Some(prefix) => name.starts_with(prefix),
        None => name == *i,
    }) || name
        .rsplit_once('.')
        .is_some_and(|(_, ext)| SCRIPT_EXTENSIONS.contains(&ext))
}

/// A plain program or application name: no directory, no drive, no option look-alike.
fn is_bare_name(program: &str) -> bool {
    let p = program.trim();
    !p.is_empty()
        && !p.contains(['/', '\\', ':'])
        && !p.starts_with(['-', '.', '~'])
        && !p.chars().any(char::is_control)
}

/// The broker capability for starting `program`. Only a bare application name without arguments
/// is "open an app" (`app.launch`, Medium, may be remembered). Anything else, a path, arguments
/// or an interpreter, can run arbitrary code (`sh -c ...`, a downloaded script) and needs
/// `shell.execute` (Critical, never remembered). Review item R-16.
pub fn launch_permission(program: &str, args: &[String]) -> &'static str {
    if args.is_empty() && is_bare_name(program) && !is_interpreter(program.trim()) {
        "app.launch"
    } else {
        "shell.execute"
    }
}

/// An approval that never expires (used by the gates in this module).
struct Always;

impl Authorization for Always {
    fn verify(&self) -> Result<(), Denial> {
        Ok(())
    }
}

/// Refuses everything. The engine's default gate.
#[derive(Debug, Default, Clone, Copy)]
pub struct DenyAll;

impl PermissionGate for DenyAll {
    fn authorize(
        &self,
        r: &GateRequest,
        _: &Cancellation,
    ) -> Result<Box<dyn Authorization>, Denial> {
        Err(Denial(format!(
            "no permission policy configured for {}",
            r.permission
        )))
    }
}

/// Allows a fixed set of capabilities. For tests and development tools
/// only; the app uses the permission broker.
#[derive(Debug, Default, Clone)]
pub struct StaticGate {
    allowed: BTreeSet<Capability>,
}

impl StaticGate {
    pub fn allowing(caps: impl IntoIterator<Item = Capability>) -> Self {
        Self {
            allowed: caps.into_iter().collect(),
        }
    }

    pub fn allow_all() -> Self {
        Self::allowing(crate::backend::ALL_CAPABILITIES)
    }

    pub fn read_only() -> Self {
        Self::allowing(
            crate::backend::ALL_CAPABILITIES
                .into_iter()
                .filter(|c| c.is_read_only()),
        )
    }
}

impl PermissionGate for StaticGate {
    fn authorize(
        &self,
        r: &GateRequest,
        _: &Cancellation,
    ) -> Result<Box<dyn Authorization>, Denial> {
        if self.allowed.contains(&r.capability) {
            Ok(Box::new(Always))
        } else {
            Err(Denial(format!("{:?} is not allowed", r.capability)))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::WindowSelector;

    #[test]
    fn permission_ids_match_the_broker_vocabulary() {
        let key = Action::PressKey {
            chord: "enter".parse().unwrap(),
        };
        assert_eq!(
            permission_id(&key, Capability::Input, None),
            "input.keyboard"
        );
        let click = Action::Click {
            target: crate::action::Target::point(0, 0),
            button: Default::default(),
            count: 1,
        };
        assert_eq!(
            permission_id(&click, Capability::Input, None),
            "input.mouse"
        );
        let open = Action::OpenApp {
            program: "x".into(),
            args: vec![],
        };
        assert_eq!(
            permission_id(&open, Capability::AppControl, None),
            "app.launch"
        );
        let script = Action::OpenApp {
            program: "sh".into(),
            args: vec!["-c".into(), "id".into()],
        };
        assert_eq!(
            permission_id(&script, Capability::AppControl, None),
            "shell.execute"
        );
        let close = Action::CloseApp {
            window: WindowSelector::title("x"),
        };
        assert_eq!(
            permission_id(&close, Capability::AppControl, None),
            "app.control"
        );
        assert_eq!(
            permission_id(&Action::ListWindows, Capability::ObserveWindows, None),
            "screen.accessibility"
        );
    }

    #[test]
    fn input_into_a_command_line_is_code_execution() {
        let text = Action::TypeText {
            text: "id\n".into(),
            target: None,
        };
        for app in [
            "xterm",
            "gnome-terminal-server",
            "org.gnome.Terminal",
            "WindowsTerminal.exe",
            "Terminal",
            "iTerm2",
            "Konsole",
            "cmd.exe",
            "st",
        ] {
            assert_eq!(
                permission_id(&text, Capability::Input, Some(app)),
                "shell.execute",
                "{app}"
            );
        }
        for app in ["gedit", "firefox", "studio", "Notes"] {
            assert_eq!(
                permission_id(&text, Capability::Input, Some(app)),
                "input.keyboard",
                "{app}"
            );
        }
    }

    #[test]
    fn opening_a_program_launcher_is_code_execution() {
        let id = |chord: &str| {
            let a = Action::PressKey {
                chord: chord.parse().unwrap(),
            };
            permission_id(&a, Capability::Input, Some("gedit"))
        };
        assert_eq!(id("alt+f2"), "shell.execute");
        assert_eq!(id("meta+space"), "shell.execute");
        assert_eq!(id("ctrl+escape"), "shell.execute");
        #[cfg(not(target_os = "macos"))]
        assert_eq!(id("meta+r"), "shell.execute");
        for normal in ["escape", "enter", "f2", "ctrl+s", "ctrl+r", "alt+f4"] {
            assert_eq!(id(normal), "input.keyboard", "{normal}");
        }
    }

    fn launch(program: &str, args: &[&str]) -> &'static str {
        let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
        launch_permission(program, &args)
    }

    #[test]
    fn a_bare_application_name_without_arguments_is_an_app_launch() {
        for name in [
            "calc",
            "Calculator",
            "firefox",
            "Google Chrome",
            "libreoffice",
            "gedit",
        ] {
            assert_eq!(launch(name, &[]), "app.launch", "{name}");
        }
    }

    #[test]
    fn arguments_or_a_path_make_it_code_execution() {
        assert_eq!(launch("firefox", &["https://example.org"]), "shell.execute");
        assert_eq!(launch("/usr/bin/calc", &[]), "shell.execute");
        assert_eq!(launch("./run", &[]), "shell.execute");
        assert_eq!(launch("~/Downloads/x", &[]), "shell.execute");
        assert_eq!(launch("..\\x", &[]), "shell.execute");
        assert_eq!(launch("C:calc", &[]), "shell.execute");
        assert_eq!(
            launch("C:\\Windows\\System32\\calc.exe", &[]),
            "shell.execute"
        );
        assert_eq!(launch("-calc", &[]), "shell.execute");
        assert_eq!(launch("", &[]), "shell.execute");
        assert_eq!(launch("calc\u{0}", &[]), "shell.execute");
    }

    #[test]
    fn interpreters_and_terminals_are_never_an_app_launch() {
        for name in [
            "sh",
            "bash",
            "zsh",
            "fish",
            "env",
            "sudo",
            "python",
            "python3",
            "python3.12",
            "Python.EXE",
            "pythonw.exe",
            "perl",
            "ruby",
            "node",
            "nodejs",
            "php",
            "osascript",
            "powershell",
            "PowerShell.exe",
            "pwsh",
            "cmd",
            "cmd.exe",
            "wscript",
            "mshta",
            "rundll32",
            "xterm",
            "gnome-terminal",
            "Terminal",
            "iTerm",
            "wt",
            "java",
        ] {
            assert_eq!(launch(name, &[]), "shell.execute", "{name}");
        }
    }

    #[test]
    fn scripts_are_code_even_as_a_bare_name() {
        for name in [
            "install.sh",
            "setup.BAT",
            "run.ps1",
            "x.py",
            "tool.jar",
            "a.msi",
            "launcher.desktop",
        ] {
            assert_eq!(launch(name, &[]), "shell.execute", "{name}");
        }
    }

    #[test]
    fn names_that_only_resemble_an_interpreter_are_apps() {
        // Exact names are exact: no prefix rule applies to them. (Prefix rules such as `node*`
        // may also catch an unrelated `nodebox`; that errs towards asking for `shell.execute`.)
        assert_eq!(launch("shotwell", &[]), "app.launch");
        assert_eq!(launch("environment", &[]), "app.launch");
        assert_eq!(launch("suite", &[]), "app.launch");
        assert_eq!(launch("waterfox", &[]), "app.launch");
    }
}
