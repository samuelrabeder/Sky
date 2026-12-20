//! What Sky may be asked to do, how risky it is, and what a grant covers.

use std::fmt;
use std::path::{Component, Path, PathBuf};
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// Longest scope string accepted anywhere (paths, hosts, app ids).
pub const MAX_SCOPE_LEN: usize = 1024;

/// How much harm a capability can do if it is abused.
///
/// The ordering is meaningful: `Low < Medium < High < Critical`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Risk {
    /// Cheap and easy to undo (writing the clipboard, adding a memory).
    Low,
    /// Reads user data or starts programs.
    Medium,
    /// Observes the user or changes things the user may not notice at once.
    High,
    /// Destructive, or able to do anything. Never remembered: every use is
    /// confirmed individually.
    Critical,
}

/// An operation that needs the user's permission.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Capability {
    #[serde(rename = "screen.capture")]
    ScreenCapture,
    #[serde(rename = "screen.accessibility")]
    ScreenAccessibility,
    #[serde(rename = "audio.record")]
    AudioRecord,
    #[serde(rename = "input.keyboard")]
    InputKeyboard,
    #[serde(rename = "input.mouse")]
    InputMouse,
    #[serde(rename = "app.launch")]
    AppLaunch,
    #[serde(rename = "app.control")]
    AppControl,
    #[serde(rename = "file.read")]
    FileRead,
    #[serde(rename = "file.write")]
    FileWrite,
    #[serde(rename = "file.delete")]
    FileDelete,
    #[serde(rename = "shell.execute")]
    ShellExecute,
    #[serde(rename = "clipboard.read")]
    ClipboardRead,
    #[serde(rename = "clipboard.write")]
    ClipboardWrite,
    #[serde(rename = "network.remote")]
    NetworkRemote,
    #[serde(rename = "memory.read")]
    MemoryRead,
    #[serde(rename = "memory.write")]
    MemoryWrite,
    #[serde(rename = "system.settings")]
    SystemSettings,
}

impl Capability {
    /// Every capability, in a stable order (used by the UI and by tests).
    pub const ALL: [Capability; 17] = [
        Capability::ScreenCapture,
        Capability::ScreenAccessibility,
        Capability::AudioRecord,
        Capability::InputKeyboard,
        Capability::InputMouse,
        Capability::AppLaunch,
        Capability::AppControl,
        Capability::FileRead,
        Capability::FileWrite,
        Capability::FileDelete,
        Capability::ShellExecute,
        Capability::ClipboardRead,
        Capability::ClipboardWrite,
        Capability::NetworkRemote,
        Capability::MemoryRead,
        Capability::MemoryWrite,
        Capability::SystemSettings,
    ];

    /// The stable identifier stored in the database and shown in logs.
    pub const fn id(self) -> &'static str {
        match self {
            Capability::ScreenCapture => "screen.capture",
            Capability::ScreenAccessibility => "screen.accessibility",
            Capability::AudioRecord => "audio.record",
            Capability::InputKeyboard => "input.keyboard",
            Capability::InputMouse => "input.mouse",
            Capability::AppLaunch => "app.launch",
            Capability::AppControl => "app.control",
            Capability::FileRead => "file.read",
            Capability::FileWrite => "file.write",
            Capability::FileDelete => "file.delete",
            Capability::ShellExecute => "shell.execute",
            Capability::ClipboardRead => "clipboard.read",
            Capability::ClipboardWrite => "clipboard.write",
            Capability::NetworkRemote => "network.remote",
            Capability::MemoryRead => "memory.read",
            Capability::MemoryWrite => "memory.write",
            Capability::SystemSettings => "system.settings",
        }
    }

    /// Fixed by the code, never by data: a tampered database cannot make a
    /// dangerous capability harmless.
    pub const fn risk(self) -> Risk {
        match self {
            Capability::ClipboardWrite | Capability::MemoryRead | Capability::MemoryWrite => {
                Risk::Low
            }
            Capability::ScreenAccessibility
            | Capability::AppLaunch
            | Capability::FileRead
            | Capability::ClipboardRead => Risk::Medium,
            Capability::ScreenCapture
            | Capability::AudioRecord
            | Capability::InputKeyboard
            | Capability::InputMouse
            | Capability::AppControl
            | Capability::FileWrite
            | Capability::NetworkRemote => Risk::High,
            Capability::FileDelete | Capability::ShellExecute | Capability::SystemSettings => {
                Risk::Critical
            }
        }
    }
}

impl fmt::Display for Capability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

/// An unknown capability identifier.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown capability {0:?}")]
pub struct UnknownCapability(pub String);

impl FromStr for Capability {
    type Err = UnknownCapability;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Capability::ALL
            .into_iter()
            .find(|c| c.id() == s)
            .ok_or_else(|| UnknownCapability(s.to_owned()))
    }
}

/// What a grant or a request applies to.
///
/// Serialised as a string: `*`, `app:<id>`, `host:<name>`, `path:<absolute path>`
/// or `other:<text>`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Scope {
    /// Everything. Never valid in a request, only in a policy.
    Any,
    /// An application, by a stable identifier (executable name or bundle id).
    App(String),
    /// A network host name or address, exactly (no wildcard subdomains).
    Host(String),
    /// A directory or file; covers everything below it.
    Path(PathBuf),
    /// A scope the capability defines itself (for example a key combination).
    Other(String),
}

/// Why a scope string was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ScopeError {
    #[error("scope is empty or longer than {MAX_SCOPE_LEN} bytes")]
    Length,
    #[error("scope contains control characters")]
    ControlCharacters,
    #[error("scope has an unknown prefix")]
    UnknownKind,
    #[error("path scopes must be absolute and must not contain `..`")]
    UnsafePath,
    #[error("a request cannot use the wildcard scope")]
    WildcardRequest,
}

impl Scope {
    /// Checks a scope that comes from outside (a request or a stored row).
    pub fn validate(&self) -> Result<(), ScopeError> {
        let text = self.to_string();
        if text.is_empty() || text.len() > MAX_SCOPE_LEN {
            return Err(ScopeError::Length);
        }
        if text.chars().any(char::is_control) {
            return Err(ScopeError::ControlCharacters);
        }
        match self {
            Scope::Any => Ok(()),
            Scope::App(s) | Scope::Host(s) | Scope::Other(s) if s.trim().is_empty() => {
                Err(ScopeError::Length)
            }
            Scope::Path(p) => {
                let clean = p.is_absolute()
                    && p.components()
                        .all(|c| !matches!(c, Component::ParentDir | Component::CurDir));
                if clean {
                    Ok(())
                } else {
                    Err(ScopeError::UnsafePath)
                }
            }
            _ => Ok(()),
        }
    }

    /// Whether a grant with this scope allows an operation on `requested`.
    ///
    /// `requested` must have passed [`Scope::validate`]. Paths are compared
    /// by whole components, so `/home/a/doc` does not cover `/home/a/docs`.
    pub fn covers(&self, requested: &Scope) -> bool {
        match (self, requested) {
            (Scope::Any, _) => true,
            (Scope::App(a), Scope::App(b)) | (Scope::Host(a), Scope::Host(b)) => {
                a.eq_ignore_ascii_case(b)
            }
            (Scope::Other(a), Scope::Other(b)) => a == b,
            (Scope::Path(grant), Scope::Path(asked)) => path_covers(grant, asked),
            _ => false,
        }
    }

    /// How narrow the scope is; the broker prefers the narrowest match.
    pub(crate) fn specificity(&self) -> usize {
        match self {
            Scope::Any => 0,
            Scope::Path(p) => 10 + p.components().count(),
            Scope::App(_) | Scope::Host(_) | Scope::Other(_) => 1000,
        }
    }
}

fn path_covers(grant: &Path, asked: &Path) -> bool {
    // `Path::starts_with` compares whole components. Case differences are not
    // folded: on case-insensitive file systems the caller canonicalises first.
    asked.starts_with(grant)
}

impl fmt::Display for Scope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Scope::Any => f.write_str("*"),
            Scope::App(s) => write!(f, "app:{s}"),
            Scope::Host(s) => write!(f, "host:{s}"),
            Scope::Path(p) => write!(f, "path:{}", p.display()),
            Scope::Other(s) => write!(f, "other:{s}"),
        }
    }
}

impl FromStr for Scope {
    type Err = ScopeError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let scope = if s == "*" {
            Scope::Any
        } else if let Some(rest) = s.strip_prefix("app:") {
            Scope::App(rest.to_owned())
        } else if let Some(rest) = s.strip_prefix("host:") {
            Scope::Host(rest.to_owned())
        } else if let Some(rest) = s.strip_prefix("path:") {
            Scope::Path(PathBuf::from(rest))
        } else if let Some(rest) = s.strip_prefix("other:") {
            Scope::Other(rest.to_owned())
        } else {
            return Err(ScopeError::UnknownKind);
        };
        scope.validate()?;
        Ok(scope)
    }
}

impl Serialize for Scope {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Scope {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capability_ids_round_trip_and_are_unique() {
        let mut seen = std::collections::HashSet::new();
        for c in Capability::ALL {
            assert!(seen.insert(c.id()), "duplicate id {}", c.id());
            assert_eq!(c.id().parse::<Capability>().unwrap(), c);
            let json = serde_json::to_string(&c).unwrap();
            assert_eq!(json, format!("\"{}\"", c.id()));
        }
        assert!("shell.run".parse::<Capability>().is_err());
    }

    #[test]
    fn risk_levels_are_ordered_and_destructive_capabilities_are_critical() {
        assert!(
            Risk::Low < Risk::Medium && Risk::Medium < Risk::High && Risk::High < Risk::Critical
        );
        for c in [
            Capability::ShellExecute,
            Capability::FileDelete,
            Capability::SystemSettings,
        ] {
            assert_eq!(c.risk(), Risk::Critical, "{c}");
        }
        assert!(Capability::ScreenCapture.risk() >= Risk::High);
        assert!(Capability::AudioRecord.risk() >= Risk::High);
        assert!(Capability::InputKeyboard.risk() >= Risk::High);
    }

    #[test]
    fn scopes_parse_display_and_serialise() {
        let path = format!("path:{}", crate::abs("/home/u/docs").display());
        for text in [
            "*",
            "app:firefox",
            "host:api.example.com",
            path.as_str(),
            "other:ctrl+c",
        ] {
            let scope: Scope = text.parse().unwrap();
            assert_eq!(scope.to_string(), text);
            assert_eq!(
                serde_json::to_string(&scope).unwrap(),
                format!("\"{text}\"")
            );
            assert_eq!(
                serde_json::from_str::<Scope>(&format!("\"{text}\"")).unwrap(),
                scope
            );
        }
    }

    #[test]
    fn bad_scopes_are_rejected() {
        assert_eq!("".parse::<Scope>(), Err(ScopeError::UnknownKind));
        assert_eq!("app:".parse::<Scope>(), Err(ScopeError::Length));
        assert_eq!(
            "path:relative/x".parse::<Scope>(),
            Err(ScopeError::UnsafePath)
        );
        assert_eq!("path:/a/../b".parse::<Scope>(), Err(ScopeError::UnsafePath));
        assert_eq!(
            "app:a\nb".parse::<Scope>(),
            Err(ScopeError::ControlCharacters)
        );
        assert_eq!(
            "app:a\u{0}".parse::<Scope>(),
            Err(ScopeError::ControlCharacters)
        );
        let long = format!("app:{}", "x".repeat(MAX_SCOPE_LEN));
        assert_eq!(long.parse::<Scope>(), Err(ScopeError::Length));
        assert!(serde_json::from_str::<Scope>("\"nope\"").is_err());
    }

    #[test]
    fn path_scopes_cover_by_component_not_by_prefix_text() {
        let grant = Scope::Path(crate::abs("/home/a/doc"));
        assert!(grant.covers(&Scope::Path(crate::abs("/home/a/doc"))));
        assert!(grant.covers(&Scope::Path(crate::abs("/home/a/doc/x/y.txt"))));
        assert!(!grant.covers(&Scope::Path(crate::abs("/home/a/docs"))));
        assert!(!grant.covers(&Scope::Path(crate::abs("/home/a"))));
        assert!(!grant.covers(&Scope::App("doc".into())));
    }

    #[test]
    fn app_and_host_scopes_match_exactly_ignoring_case() {
        assert!(Scope::App("Firefox".into()).covers(&Scope::App("firefox".into())));
        assert!(!Scope::App("fire".into()).covers(&Scope::App("firefox".into())));
        assert!(!Scope::Host("example.com".into()).covers(&Scope::Host("api.example.com".into())));
        assert!(Scope::Any.covers(&Scope::Host("x".into())));
    }

    #[test]
    fn narrower_scopes_are_more_specific() {
        let any = Scope::Any.specificity();
        let shallow = Scope::Path(crate::abs("/home")).specificity();
        let deep = Scope::Path(crate::abs("/home/a/b")).specificity();
        assert!(any < shallow && shallow < deep);
        assert!(deep < Scope::App("x".into()).specificity());
    }
}
