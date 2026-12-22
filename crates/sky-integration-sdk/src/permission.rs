//! Permission model shared by the host and integrations.
//!
//! An extension *requests* permissions in its manifest. Only the user
//! *grants* them, through the host (never through model output, tool results
//! or the extension itself). A grant always carries a concrete scope:
//!
//! | Kind | Scope of a grant | Example |
//! |---|---|---|
//! | `fs.read` | canonical folder path | `/home/ana/Projects` |
//! | `fs.write` | canonical folder path | `/home/ana/Projects/notes` |
//! | `network` | exact host name, no port or scheme | `api.github.com` |
//! | `process` | exact command line program | `/usr/local/bin/my-mcp-server` |
//! | `credential` | credential slot declared in the manifest | `token` |

use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sky_permissions::paths::canonicalize;

/// Read or read/write access to a granted folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FsAccess {
    Read,
    Write,
}

/// A class of capability. See the module documentation for scopes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum PermissionKind {
    #[serde(rename = "fs.read")]
    FsRead,
    #[serde(rename = "fs.write")]
    FsWrite,
    #[serde(rename = "network")]
    Network,
    #[serde(rename = "process")]
    Process,
    #[serde(rename = "credential")]
    Credential,
}

impl PermissionKind {
    pub const ALL: [PermissionKind; 5] = [
        PermissionKind::FsRead,
        PermissionKind::FsWrite,
        PermissionKind::Network,
        PermissionKind::Process,
        PermissionKind::Credential,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            PermissionKind::FsRead => "fs.read",
            PermissionKind::FsWrite => "fs.write",
            PermissionKind::Network => "network",
            PermissionKind::Process => "process",
            PermissionKind::Credential => "credential",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }

    /// Folder kinds are requested without a scope; the user picks the
    /// folders when granting. All other kinds name their scope in the
    /// manifest and can only be granted for exactly that scope.
    pub fn scope_chosen_by_user(self) -> bool {
        matches!(self, PermissionKind::FsRead | PermissionKind::FsWrite)
    }

    /// Normalises and validates the scope of a grant. Folder scopes are
    /// canonicalised, so symbolic links and `..` cannot widen a grant later.
    /// Folders that hold credentials are refused by the host, which applies
    /// the shared path policy of `sky-permissions` on top of this check.
    pub fn normalize_scope(self, scope: &str) -> Result<String, String> {
        match self {
            PermissionKind::FsRead | PermissionKind::FsWrite => normalize_folder(scope),
            PermissionKind::Network => normalize_host(scope),
            PermissionKind::Process => normalize_command(scope),
            PermissionKind::Credential => {
                validate_slot_name(scope)?;
                Ok(scope.to_owned())
            }
        }
    }
}

impl fmt::Display for PermissionKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A permission an extension asks for in its manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PermissionRequest {
    pub kind: PermissionKind,
    /// Required for `network`, `process` and `credential`; must be absent
    /// for `fs.read` and `fs.write`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    /// Shown to the user when they decide; one sentence.
    pub reason: String,
    /// The integration cannot be enabled until this permission is granted.
    #[serde(default)]
    pub required: bool,
}

pub(crate) fn validate_slot_name(slot: &str) -> Result<(), String> {
    let mut chars = slot.chars();
    let ok = slot.len() <= 32
        && chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if ok {
        Ok(())
    } else {
        Err(format!(
            "credential slot `{slot}` must be 1-32 characters of a-z, 0-9 and _, starting with a letter"
        ))
    }
}

fn normalize_host(host: &str) -> Result<String, String> {
    let h = host.trim().to_ascii_lowercase();
    let valid = !h.is_empty()
        && h.len() <= 253
        && !h.starts_with('.')
        && !h.ends_with('.')
        && !h.contains("..")
        && h.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    if valid {
        Ok(h)
    } else {
        Err(format!(
            "`{host}` is not a plain host name (no scheme, port, path or wildcard)"
        ))
    }
}

fn normalize_command(command: &str) -> Result<String, String> {
    if command.is_empty() || command.len() > 512 {
        return Err("command must be 1-512 characters".into());
    }
    if command.chars().any(|c| c.is_control()) {
        return Err("command must not contain control characters".into());
    }
    if command.trim() != command {
        return Err("command must not start or end with whitespace".into());
    }
    Ok(command.to_owned())
}

/// The current user's home directory, from `HOME` or `USERPROFILE`.
pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

fn is_system_dir(path: &Path) -> bool {
    #[cfg(unix)]
    {
        const DENIED: &[&str] = &["/etc", "/proc", "/sys", "/dev", "/boot", "/private/etc"];
        if DENIED.iter().any(|d| path.starts_with(d)) {
            return true;
        }
    }
    #[cfg(windows)]
    {
        let s = path.to_string_lossy().to_ascii_lowercase();
        let s = s.trim_start_matches(r"\\?\");
        if s.len() >= 3 && (s[2..].starts_with(r"\windows") || s[2..].starts_with(r"\programdata"))
        {
            return true;
        }
    }
    false
}

fn normalize_folder(raw: &str) -> Result<String, String> {
    if raw.is_empty() || raw.contains('\0') {
        return Err("folder path is empty or invalid".into());
    }
    let path = Path::new(raw);
    if !path.is_absolute() {
        return Err(format!("`{raw}` is not an absolute path"));
    }
    // The same resolver as `PathPolicy`, so a grant compares equal to the
    // protected folders and to later file paths on Windows as well.
    let canonical = canonicalize(path).map_err(|e| format!("cannot open folder `{raw}`: {e}"))?;
    if !canonical.is_dir() {
        return Err(format!("`{raw}` is not a folder"));
    }
    if canonical.parent().is_none() {
        return Err("the root of a drive cannot be shared; choose a narrower folder".into());
    }
    if let Some(home) = home_dir().and_then(|h| canonicalize(&h).ok()) {
        if home.starts_with(&canonical) {
            return Err(
                "the home folder (or a folder that contains it) cannot be shared; choose a narrower folder"
                    .into(),
            );
        }
    }
    if is_system_dir(&canonical) {
        return Err("system folders cannot be shared".into());
    }
    canonical
        .into_os_string()
        .into_string()
        .map_err(|_| "folder path is not valid Unicode".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_round_trip() {
        for k in PermissionKind::ALL {
            assert_eq!(PermissionKind::parse(k.as_str()), Some(k));
            let json = serde_json::to_string(&k).unwrap();
            assert_eq!(json, format!("\"{}\"", k.as_str()));
        }
        assert_eq!(PermissionKind::parse("fs.delete"), None);
    }

    #[test]
    fn hosts() {
        assert_eq!(
            PermissionKind::Network
                .normalize_scope("API.GitHub.com")
                .unwrap(),
            "api.github.com"
        );
        for bad in [
            "",
            "https://x.com",
            "x.com:443",
            "*.x.com",
            "x..com",
            "a/b",
            ".x",
        ] {
            assert!(
                PermissionKind::Network.normalize_scope(bad).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn commands_and_slots() {
        assert!(PermissionKind::Process.normalize_scope("npx").is_ok());
        assert!(PermissionKind::Process.normalize_scope("a\nb").is_err());
        assert!(PermissionKind::Process.normalize_scope(" npx").is_err());
        assert!(PermissionKind::Credential.normalize_scope("token").is_ok());
        assert!(PermissionKind::Credential.normalize_scope("Token").is_err());
        assert!(PermissionKind::Credential.normalize_scope("").is_err());
    }

    #[test]
    fn folders_are_canonicalised_and_checked() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("a");
        std::fs::create_dir(&sub).unwrap();
        let dotted = format!("{}/a/../a", dir.path().display());
        let n = PermissionKind::FsRead.normalize_scope(&dotted).unwrap();
        assert_eq!(Path::new(&n), canonicalize(&sub).unwrap());

        assert!(PermissionKind::FsRead
            .normalize_scope("relative/path")
            .is_err());
        assert!(PermissionKind::FsRead
            .normalize_scope(&format!("{}/missing", dir.path().display()))
            .is_err());
        let file = dir.path().join("f.txt");
        std::fs::write(&file, "x").unwrap();
        assert!(PermissionKind::FsRead
            .normalize_scope(file.to_str().unwrap())
            .is_err());
    }

    #[cfg(unix)]
    #[test]
    fn broad_folders_are_refused() {
        assert!(PermissionKind::FsRead.normalize_scope("/").is_err());
        assert!(PermissionKind::FsRead.normalize_scope("/etc").is_err());
        if let Some(home) = home_dir() {
            if home.is_dir() && home.parent().is_some() {
                let h = home.to_str().unwrap();
                assert!(PermissionKind::FsRead.normalize_scope(h).is_err());
                let parent = home.parent().unwrap().to_str().unwrap().to_owned();
                assert!(PermissionKind::FsRead.normalize_scope(&parent).is_err());
            }
        }
    }
}
