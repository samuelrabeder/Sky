//! Resolving file paths for automated file access.
//!
//! A path handed to Sky by a model is hostile until proven otherwise. Before
//! any file is read or written on its behalf, the path is resolved with
//! symlinks followed, must land inside one of the roots the user allowed, and
//! must not point at a credential store, Sky's own data or a system secret.

use std::borrow::Cow;
use std::ffi::OsStr;
use std::io;
use std::path::{Component, Path, PathBuf};

/// Longest path accepted (bytes of its string form).
pub const MAX_PATH_LEN: usize = 4096;

/// Why a path was refused.
#[derive(Debug, thiserror::Error)]
pub enum PathError {
    #[error("the path is empty, too long or contains a NUL byte")]
    Malformed,
    #[error("the path must be absolute")]
    NotAbsolute,
    #[error("the path is outside the folders Sky may use")]
    OutsideRoots,
    #[error("the path points at protected data ({0})")]
    Sensitive(&'static str),
    #[error("the folder is too wide or not a folder")]
    TooWide,
    #[error("the file name is not allowed")]
    BadFileName,
    #[error("the path could not be resolved: {0}")]
    Io(#[from] io::Error),
}

/// Paths below the user's home directory that hold credentials or other
/// secrets. Matched by whole components, case-insensitively.
const SENSITIVE_HOME_DIRS: &[(&str, &str)] = &[
    (".ssh", "SSH keys"),
    (".gnupg", "GnuPG keys"),
    (".aws", "cloud credentials"),
    (".azure", "cloud credentials"),
    (".config/gcloud", "cloud credentials"),
    (".kube", "cluster credentials"),
    (".docker", "registry credentials"),
    (".netrc", "network credentials"),
    (".pgpass", "database credentials"),
    (".git-credentials", "Git credentials"),
    (".npmrc", "package registry tokens"),
    (".pypirc", "package registry tokens"),
    (".cargo/credentials", "package registry tokens"),
    (".cargo/credentials.toml", "package registry tokens"),
    (".password-store", "password store"),
    (".local/share/keyrings", "the system keyring"),
    (".local/share/kwalletd", "the system keyring"),
    (".mozilla", "browser profile"),
    // The same programs installed as Snap or Flatpak.
    ("snap/firefox", "browser profile"),
    ("snap/chromium", "browser profile"),
    ("snap/brave", "browser profile"),
    ("snap/thunderbird", "mail profile"),
    (".var/app", "data of sandboxed apps"),
    (".config/google-chrome", "browser profile"),
    (".config/chromium", "browser profile"),
    (".config/BraveSoftware", "browser profile"),
    (".config/microsoft-edge", "browser profile"),
    (".config/vivaldi", "browser profile"),
    (".config/opera", "browser profile"),
    (".config/gh", "GitHub credentials"),
    (".config/rclone", "cloud credentials"),
    (".bash_history", "commands typed in a shell"),
    (".zsh_history", "commands typed in a shell"),
    (".local/share/fish", "commands typed in a shell"),
    (".thunderbird", "mail profile"),
    ("Library/Keychains", "the system keychain"),
    ("Library/Cookies", "browser cookies"),
    (
        "Library/Application Support/Google/Chrome",
        "browser profile",
    ),
    ("Library/Application Support/Firefox", "browser profile"),
    ("Library/Safari", "browser profile"),
    ("Library/Mail", "mail data"),
    ("Library/Messages", "messages"),
    (
        "AppData/Roaming/Microsoft/Credentials",
        "the system credential store",
    ),
    (
        "AppData/Local/Microsoft/Credentials",
        "the system credential store",
    ),
    (
        "AppData/Roaming/Microsoft/Protect",
        "the system credential store",
    ),
    ("AppData/Local/Google/Chrome/User Data", "browser profile"),
    ("AppData/Local/Microsoft/Edge/User Data", "browser profile"),
    ("AppData/Roaming/Mozilla", "browser profile"),
];

/// System-wide paths that hold secrets.
const SENSITIVE_SYSTEM_PATHS: &[(&str, &str)] = &[
    ("/etc/shadow", "system passwords"),
    ("/etc/gshadow", "system passwords"),
    ("/etc/sudoers", "administrator rules"),
    ("/etc/sudoers.d", "administrator rules"),
    ("/etc/ssh", "SSH host keys"),
    ("/root", "the administrator's home"),
    ("/private/etc/master.passwd", "system passwords"),
    ("/Library/Keychains", "the system keychain"),
    ("/proc", "process memory"),
    ("/sys", "kernel interfaces"),
    ("/dev", "devices"),
];

/// File names that usually hold secrets wherever they are.
const SENSITIVE_FILE_NAMES: &[(&str, &str)] = &[
    (".env", "environment secrets"),
    ("id_rsa", "an SSH key"),
    ("id_ecdsa", "an SSH key"),
    ("id_ed25519", "an SSH key"),
    ("id_dsa", "an SSH key"),
    ("credentials.json", "credentials"),
    ("service-account.json", "credentials"),
    ("keychain-2.db", "the system keychain"),
    ("login.keychain-db", "the system keychain"),
    ("key4.db", "browser passwords"),
    ("logins.json", "browser passwords"),
    ("Login Data", "browser passwords"),
    ("Cookies", "browser cookies"),
];

/// Files and folders below the home directory whose content is run without a
/// further question: at login, when a shell starts, or by the service manager.
/// Writing there would turn a file permission into running programs. Reading
/// stays allowed.
const AUTORUN_HOME_PATHS: &[&str] = &[
    ".bashrc",
    ".bash_profile",
    ".bash_login",
    ".bash_logout",
    ".bash_aliases",
    ".profile",
    ".zshrc",
    ".zshenv",
    ".zprofile",
    ".zlogin",
    ".zlogout",
    ".config/fish",
    ".xprofile",
    ".xinitrc",
    ".xsession",
    ".xsessionrc",
    ".pam_environment",
    ".gitconfig",
    ".config/git",
    ".config/autostart",
    ".config/autostart-scripts",
    ".config/systemd",
    ".config/environment.d",
    ".config/plasma-workspace",
    ".local/bin",
    ".local/share/applications",
    ".local/share/systemd",
    ".local/share/dbus-1",
    "bin",
    "Library/LaunchAgents",
    "AppData/Roaming/Microsoft/Windows/Start Menu",
    "Documents/PowerShell",
    "Documents/WindowsPowerShell",
];

/// Folders whose content a developer tool runs wherever they are: Git hooks
/// and settings, editor tasks.
const AUTORUN_FOLDERS: &[&str] = &[".git", ".vscode", ".idea"];

const AUTORUN_REASON: &str = "files that start programs";

/// Files without a leading dot that a program picks up by itself in a
/// project: on entering the folder, or on a build server after the next push.
const RUNS_LATER: &[&str] = &[
    "azure-pipelines.yml",
    "bitbucket-pipelines.yml",
    "Jenkinsfile",
    "mise.toml",
    "lefthook.yml",
    "lefthook.yaml",
];

/// Names with a leading dot that only hold plain settings.
const HARMLESS_DOT_FILES: &[&str] = &[".gitignore", ".editorconfig"];

/// Whether writing the file `below` a task `folder` could start a program
/// later without the user running it. Asked at every level (ADR 0023).
///
/// Names with a leading dot count as a whole: build servers, hooks, shells,
/// editors and other assistants keep their settings there, and any list of
/// them would miss the next one.
pub(crate) fn runs_later(folder: &Path, below: &Path) -> bool {
    let is =
        |name: &std::ffi::OsStr, list: &[&str]| list.iter().any(|f| name.eq_ignore_ascii_case(f));
    let last = below.file_name();
    let named = below.components().any(|c| {
        let name = c.as_os_str();
        let hidden = name.as_encoded_bytes().starts_with(b".");
        // The exceptions are files: a folder of that name is not one.
        hidden && !(Some(name) == last && is(name, HARMLESS_DOT_FILES)) || is(name, RUNS_LATER)
    });
    named || is_executable(&folder.join(below))
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    // Not `js`: it is mostly source text, and asking for each would teach
    // people to click the question away.
    const PROGRAMS: &[&str] = &[
        "exe", "com", "bat", "cmd", "ps1", "vbs", "wsf", "msi", "lnk",
    ];
    path.extension()
        .is_some_and(|e| PROGRAMS.iter().any(|p| e.eq_ignore_ascii_case(p)))
}

/// File name suffixes that usually hold private keys.
const SENSITIVE_SUFFIXES: &[(&str, &str)] = &[
    (".pem", "a key or certificate"),
    (".key", "a private key"),
    (".p12", "a key store"),
    (".pfx", "a key store"),
    (".kdbx", "a password database"),
    (".keychain", "the system keychain"),
    (".ovpn", "a VPN profile"),
];

/// Where automated file access may happen.
#[derive(Debug, Clone)]
pub struct PathPolicy {
    /// Allowed roots, canonicalised when the policy is built.
    roots: Vec<PathBuf>,
    /// The user's home directory, for the home-relative deny list.
    home: Option<PathBuf>,
    /// Extra protected directories (Sky's config and data directories).
    protected: Vec<PathBuf>,
}

impl PathPolicy {
    /// Roots that do not exist are skipped; a policy without roots refuses
    /// everything.
    pub fn new(roots: &[PathBuf], home: Option<&Path>, protected: &[PathBuf]) -> Self {
        let canonical = |p: &PathBuf| canonicalize(p).ok();
        Self {
            roots: roots.iter().filter_map(canonical).collect(),
            home: home.map(|h| canonicalize(h).unwrap_or_else(|_| h.to_path_buf())),
            protected: protected
                .iter()
                .map(|p| canonical(p).unwrap_or_else(|| p.clone()))
                .collect(),
        }
    }

    pub fn roots(&self) -> &[PathBuf] {
        &self.roots
    }

    /// Resolves an existing file or directory for reading.
    pub fn resolve_existing(&self, path: &Path) -> Result<PathBuf, PathError> {
        check_shape(path)?;
        let resolved = canonicalize(path)?;
        self.check_resolved(&resolved)?;
        Ok(resolved)
    }

    /// Resolves a path for creating or overwriting a file: the parent must
    /// exist and resolve inside a root; the file name must be a plain name.
    /// If the file already exists it is resolved like
    /// [`PathPolicy::resolve_existing`], so a symlink cannot redirect the
    /// write. Places whose files are run automatically are refused.
    pub fn resolve_for_write(&self, path: &Path) -> Result<PathBuf, PathError> {
        let resolved = self.resolve_target(path)?;
        if self.autorun(&resolved) {
            return Err(PathError::Sensitive(AUTORUN_REASON));
        }
        Ok(resolved)
    }

    /// Like [`PathPolicy::resolve_for_write`], but folders above the file may
    /// be missing too. Every missing part must be a plain name, so nothing
    /// but folders can appear on the way. The caller creates them.
    pub fn resolve_for_create(&self, path: &Path) -> Result<PathBuf, PathError> {
        check_shape(path)?;
        let mut missing = Vec::new();
        let mut existing = path;
        // A dangling link counts as existing and then fails to resolve.
        while matches!(std::fs::symlink_metadata(existing),
            Err(e) if e.kind() == io::ErrorKind::NotFound)
        {
            let name = existing.file_name().ok_or(PathError::BadFileName)?;
            check_file_name(name)?;
            missing.push(name);
            existing = existing.parent().ok_or(PathError::BadFileName)?;
        }
        if missing.len() < 2 {
            return self.resolve_for_write(path);
        }
        let folder = canonicalize(existing)?;
        if !folder.is_dir() {
            return Err(PathError::BadFileName);
        }
        let resolved = missing.iter().rev().fold(folder, |p, name| p.join(name));
        check_shape(&resolved)?;
        self.check_resolved(&resolved)?;
        if self.autorun(&resolved) {
            return Err(PathError::Sensitive(AUTORUN_REASON));
        }
        Ok(resolved)
    }

    /// Resolves a folder the user picked for a task (ADR 0023). A drive
    /// root, the home folder and everything above it, folders around Sky's
    /// own data and protected places are too much to hand over. The roots
    /// of the policy do not matter.
    pub fn resolve_task_folder(&self, folder: &Path) -> Result<PathBuf, PathError> {
        check_shape(folder)?;
        let resolved = canonicalize(folder)?;
        let contains = |p: &PathBuf| p.starts_with(&resolved);
        if !resolved.is_dir()
            || resolved.parent().is_none()
            || self.home.as_ref().is_some_and(contains)
            || self.protected.iter().any(contains)
        {
            return Err(PathError::TooWide);
        }
        if let Some(reason) = self.sensitive(&resolved) {
            return Err(PathError::Sensitive(reason));
        }
        if self.autorun(&resolved) {
            return Err(PathError::Sensitive(AUTORUN_REASON));
        }
        Ok(resolved)
    }

    fn resolve_target(&self, path: &Path) -> Result<PathBuf, PathError> {
        check_shape(path)?;
        // The name is checked first: on Windows `CON` or `notes.txt.` would
        // otherwise resolve to a device or to another existing file.
        let name = path.file_name().ok_or(PathError::BadFileName)?;
        check_file_name(name)?;
        match std::fs::symlink_metadata(path) {
            Ok(_) => return self.resolve_existing(path),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        let parent = path.parent().ok_or(PathError::BadFileName)?;
        let resolved = canonicalize(parent)?.join(name);
        self.check_resolved(&resolved)?;
        Ok(resolved)
    }

    fn check_resolved(&self, resolved: &Path) -> Result<(), PathError> {
        if let Some(reason) = self.sensitive(resolved) {
            return Err(PathError::Sensitive(reason));
        }
        if !self.roots.iter().any(|root| resolved.starts_with(root)) {
            return Err(PathError::OutsideRoots);
        }
        Ok(())
    }

    /// Whether programs run what is stored at `resolved`.
    fn autorun(&self, resolved: &Path) -> bool {
        let below_home = self
            .home
            .as_ref()
            .and_then(|home| resolved.strip_prefix(home).ok())
            .is_some_and(|rel| {
                AUTORUN_HOME_PATHS
                    .iter()
                    .any(|p| starts_with_ignore_case(rel, Path::new(p)))
            });
        below_home
            || resolved.components().any(|c| {
                AUTORUN_FOLDERS
                    .iter()
                    .any(|f| c.as_os_str().eq_ignore_ascii_case(f))
            })
    }

    /// Why `resolved` is protected, if it is. Exposed so other modules (for
    /// example a file picker) can use the same rules.
    pub fn sensitive(&self, resolved: &Path) -> Option<&'static str> {
        // Long paths and paths with unusual names keep the verbatim prefix in
        // `canonicalize`; without this they would match no protected folder.
        let resolved = &*without_verbatim(resolved);
        if self
            .protected
            .iter()
            .any(|p| resolved.starts_with(&*without_verbatim(p)))
        {
            return Some("Sky's own data");
        }
        if let Some(home) = &self.home {
            if let Ok(rel) = resolved.strip_prefix(&*without_verbatim(home)) {
                for (dir, reason) in SENSITIVE_HOME_DIRS {
                    if starts_with_ignore_case(rel, Path::new(dir)) {
                        return Some(reason);
                    }
                }
            }
        }
        for (dir, reason) in SENSITIVE_SYSTEM_PATHS {
            if resolved.starts_with(dir) {
                return Some(reason);
            }
        }
        if let Some(name) = resolved.file_name().and_then(OsStr::to_str) {
            let lower = name.to_ascii_lowercase();
            for (file, reason) in SENSITIVE_FILE_NAMES {
                if lower == file.to_ascii_lowercase()
                    || (*file == ".env" && lower.starts_with(".env."))
                {
                    return Some(reason);
                }
            }
            for (suffix, reason) in SENSITIVE_SUFFIXES {
                if lower.ends_with(suffix) {
                    return Some(reason);
                }
            }
        }
        None
    }
}

/// [`std::fs::canonicalize`], except that on Windows a plain `\\?\C:\…`
/// result comes back as `C:\…`, so a resolved path can be handed in again
/// (inputs with the verbatim prefix are refused). Paths that need the prefix
/// keep it and are then refused if passed back in, which fails closed.
pub fn canonicalize(path: &Path) -> io::Result<PathBuf> {
    let resolved = std::fs::canonicalize(path)?;
    #[cfg(windows)]
    if let Some(plain) = strip_verbatim(&resolved) {
        return Ok(plain);
    }
    Ok(resolved)
}

/// `path` without a Windows verbatim prefix, for comparing only: unlike the
/// result of [`canonicalize`] it may not name the same file any more.
fn without_verbatim(path: &Path) -> Cow<'_, Path> {
    #[cfg(windows)]
    if let Some(text) = path.to_str().and_then(verbatim_as_plain) {
        return Cow::Owned(PathBuf::from(text));
    }
    Cow::Borrowed(path)
}

/// `\\?\C:\a` as `C:\a` and `\\?\UNC\server\share` as `\\server\share`.
#[cfg(any(windows, test))]
fn verbatim_as_plain(text: &str) -> Option<String> {
    let rest = text.strip_prefix(r"\\?\")?;
    Some(match rest.strip_prefix(r"UNC\") {
        Some(share) => format!(r"\\{share}"),
        None => rest.to_owned(),
    })
}

#[cfg(any(windows, test))]
fn strip_verbatim(path: &Path) -> Option<PathBuf> {
    let rest = path.to_str()?.strip_prefix(r"\\?\")?;
    let b = rest.as_bytes();
    let drive = b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\';
    if !drive || rest.len() >= 260 {
        return None;
    }
    // Components that Win32 would rewrite need the verbatim form.
    let plain = rest[3..]
        .split('\\')
        .filter(|c| !c.is_empty())
        .all(|c| check_file_name(OsStr::new(c)).is_ok());
    plain.then(|| PathBuf::from(rest))
}

fn check_shape(path: &Path) -> Result<(), PathError> {
    let text = path.as_os_str().to_string_lossy();
    if text.is_empty() || text.len() > MAX_PATH_LEN || text.contains('\0') {
        return Err(PathError::Malformed);
    }
    if !path.is_absolute() {
        return Err(PathError::NotAbsolute);
    }
    // Windows device and verbatim paths (`\\.\`, `\\?\`) bypass normal path
    // handling; refuse them on every platform.
    if text.starts_with(r"\\.\") || text.starts_with(r"\\?\") || text.starts_with("//./") {
        return Err(PathError::Malformed);
    }
    Ok(())
}

fn check_file_name(name: &OsStr) -> Result<(), PathError> {
    let name = name.to_str().ok_or(PathError::BadFileName)?;
    let trimmed = name.trim_end_matches(['.', ' ']);
    // Trailing dots and spaces are dropped by Windows (`a.txt.` is `a.txt`);
    // refused everywhere so behaviour does not depend on the platform.
    if trimmed.len() != name.len() || name.contains(['/', '\\', ':']) {
        return Err(PathError::BadFileName);
    }
    // Reserved device names on Windows, refused everywhere so behaviour does
    // not depend on the platform.
    let stem = trimmed.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit());
    if reserved {
        return Err(PathError::BadFileName);
    }
    Ok(())
}

fn starts_with_ignore_case(path: &Path, prefix: &Path) -> bool {
    let mut path = path.components();
    for want in prefix.components() {
        match (path.next(), want) {
            (Some(Component::Normal(a)), Component::Normal(b)) => {
                if !a
                    .to_string_lossy()
                    .eq_ignore_ascii_case(&b.to_string_lossy())
                {
                    return false;
                }
            }
            _ => return false,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Env {
        _dir: tempfile::TempDir,
        home: PathBuf,
        work: PathBuf,
        data: PathBuf,
        policy: PathPolicy,
    }

    fn env() -> Env {
        let dir = tempfile::tempdir().unwrap();
        let home = canonicalize(dir.path()).unwrap();
        let work = home.join("work");
        let data = home.join(".local/share/sky");
        std::fs::create_dir_all(&work).unwrap();
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        std::fs::write(home.join(".ssh/id_ed25519"), "k").unwrap();
        std::fs::write(work.join("notes.txt"), "n").unwrap();
        let policy = PathPolicy::new(
            std::slice::from_ref(&home),
            Some(&home),
            std::slice::from_ref(&data),
        );
        Env {
            _dir: dir,
            home,
            work,
            data,
            policy,
        }
    }

    #[test]
    fn files_inside_a_root_resolve() {
        let e = env();
        let p = e
            .policy
            .resolve_existing(&e.work.join("notes.txt"))
            .unwrap();
        assert_eq!(p, e.work.join("notes.txt"));
        let new = e.policy.resolve_for_write(&e.work.join("new.md")).unwrap();
        assert_eq!(new, e.work.join("new.md"));
    }

    #[test]
    fn dot_dot_cannot_escape_a_root() {
        let e = env();
        let narrow = PathPolicy::new(std::slice::from_ref(&e.work), Some(&e.home), &[]);
        let escape = e.work.join("../.ssh/id_ed25519");
        assert!(narrow.resolve_existing(&escape).is_err());
        let outside = e.work.join("../outside.txt");
        assert!(matches!(
            narrow.resolve_for_write(&outside),
            Err(PathError::OutsideRoots)
        ));
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_are_followed_before_checking() {
        let e = env();
        let narrow = PathPolicy::new(std::slice::from_ref(&e.work), Some(&e.home), &[]);
        let link = e.work.join("innocent.txt");
        std::os::unix::fs::symlink(e.home.join(".ssh/id_ed25519"), &link).unwrap();
        assert!(matches!(
            narrow.resolve_existing(&link),
            Err(PathError::Sensitive(_))
        ));
        // Writing through an existing symlink is checked the same way.
        assert!(narrow.resolve_for_write(&link).is_err());
        // A symlinked directory pointing outside the root.
        let dir_link = e.work.join("up");
        std::os::unix::fs::symlink(&e.home, &dir_link).unwrap();
        assert!(matches!(
            narrow.resolve_for_write(&dir_link.join("x.txt")),
            Err(PathError::OutsideRoots)
        ));
    }

    #[test]
    fn missing_folders_must_be_plain_names_inside_a_root() {
        let e = env();
        let narrow = PathPolicy::new(std::slice::from_ref(&e.work), Some(&e.home), &[]);
        let create = |p: &str| narrow.resolve_for_create(&e.work.join(p));
        assert_eq!(create("a/b/c.txt").unwrap(), e.work.join("a/b/c.txt"));
        assert_eq!(create("new.txt").unwrap(), e.work.join("new.txt"));
        assert_eq!(create("notes.txt").unwrap(), e.work.join("notes.txt"));
        for bad in [
            "a/../../b/c.txt",
            "a/../c.txt",
            "a/con/c.txt",
            "a/b./c.txt",
            "../x/y/z.txt",
            ".git/hooks/x",
            "a/.git/hooks/x",
            "a/b/.env",
            "notes.txt/a/b",
        ] {
            assert!(create(bad).is_err(), "{bad}");
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&e.home, e.work.join("up")).unwrap();
            std::os::unix::fs::symlink(e.home.join("none"), e.work.join("dangling")).unwrap();
            for bad in ["up/a/b.txt", "dangling/a/b.txt", "dangling"] {
                assert!(create(bad).is_err(), "{bad}");
            }
        }
    }

    #[test]
    fn a_task_folder_is_never_wide_or_protected() {
        let e = env();
        assert_eq!(e.policy.resolve_task_folder(&e.work).unwrap(), e.work);
        std::fs::create_dir_all(e.home.join(".config/autostart")).unwrap();
        for wide in [
            PathBuf::from("/"),
            e.home.clone(),
            e.home.parent().unwrap().to_path_buf(),
            e.home.join(".local/share"),
            e.work.join("notes.txt"),
        ] {
            assert!(
                matches!(e.policy.resolve_task_folder(&wide), Err(PathError::TooWide)),
                "{wide:?}"
            );
        }
        for protected in [
            e.home.join(".ssh"),
            e.data.clone(),
            e.home.join(".config/autostart"),
        ] {
            assert!(
                e.policy.resolve_task_folder(&protected).is_err(),
                "{protected:?}"
            );
        }
        #[cfg(unix)]
        {
            let link = e.work.join("up");
            std::os::unix::fs::symlink(&e.home, &link).unwrap();
            assert!(e.policy.resolve_task_folder(&link).is_err());
        }
    }

    #[test]
    fn credential_stores_and_sky_data_are_refused_even_inside_a_root() {
        let e = env();
        assert!(matches!(
            e.policy.resolve_existing(&e.home.join(".ssh/id_ed25519")),
            Err(PathError::Sensitive("SSH keys"))
        ));
        assert!(matches!(
            e.policy.resolve_for_write(&e.data.join("sky.db")),
            Err(PathError::Sensitive("Sky's own data"))
        ));
        for name in [".env", ".env.local", "server.PEM", "vault.kdbx", "id_rsa"] {
            assert!(
                matches!(
                    e.policy.resolve_for_write(&e.work.join(name)),
                    Err(PathError::Sensitive(_))
                ),
                "{name}"
            );
        }
    }

    #[test]
    fn places_that_start_programs_can_be_read_but_not_written() {
        let e = env();
        for dir in [".config/autostart", "work/repo/.git/hooks", ".local/bin"] {
            std::fs::create_dir_all(e.home.join(dir)).unwrap();
        }
        std::fs::write(e.home.join(".bashrc"), "alias ll=ls").unwrap();
        for name in [
            ".bashrc",
            ".zshenv",
            ".config/autostart/x.desktop",
            ".local/bin/ls",
            "work/repo/.git/hooks/pre-commit",
            "work/repo/.git/config",
        ] {
            assert!(
                matches!(
                    e.policy.resolve_for_write(&e.home.join(name)),
                    Err(PathError::Sensitive(AUTORUN_REASON))
                ),
                "{name}"
            );
        }
        assert!(e.policy.resolve_existing(&e.home.join(".bashrc")).is_ok());
        // Look-alikes are ordinary files.
        for name in ["work/.gitignore", "work/.bashrc", "work/bin.txt"] {
            assert!(
                e.policy.resolve_for_write(&e.home.join(name)).is_ok(),
                "{name}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_a_start_file_is_not_a_way_around() {
        let e = env();
        std::fs::write(e.home.join(".bashrc"), "").unwrap();
        let link = e.work.join("harmless.txt");
        std::os::unix::fs::symlink(e.home.join(".bashrc"), &link).unwrap();
        assert!(e.policy.resolve_for_write(&link).is_err());
    }

    #[test]
    fn sensitive_home_dirs_match_case_insensitively() {
        let e = env();
        let p = e.home.join(".SSH").join("config");
        assert!(e.policy.sensitive(&p).is_some());
        assert!(e
            .policy
            .sensitive(&e.home.join("Library/keychains/x"))
            .is_some());
        assert!(e.policy.sensitive(&e.home.join(".sshfoo/x")).is_none());
    }

    #[test]
    fn system_secrets_are_refused() {
        let policy = PathPolicy::new(&[PathBuf::from("/")], None, &[]);
        assert!(policy.sensitive(Path::new("/etc/shadow")).is_some());
        assert!(policy.sensitive(Path::new("/proc/1/mem")).is_some());
        assert!(policy.sensitive(Path::new("/etc/hostname")).is_none());
    }

    #[test]
    fn malformed_paths_are_refused() {
        let e = env();
        assert!(matches!(
            e.policy.resolve_existing(Path::new("relative.txt")),
            Err(PathError::NotAbsolute)
        ));
        assert!(matches!(
            e.policy.resolve_existing(Path::new("")),
            Err(PathError::Malformed)
        ));
        let long = PathBuf::from(format!("/{}", "a".repeat(MAX_PATH_LEN)));
        assert!(matches!(
            e.policy.resolve_existing(&long),
            Err(PathError::Malformed)
        ));
        // On Windows `work.join("a:b")` is a drive-relative path, refused as
        // not absolute; elsewhere it is a bad file name.
        assert!(e.policy.resolve_for_write(&e.work.join("a:b")).is_err());
        std::fs::write(e.work.join("x.txt"), "x").unwrap();
        for name in ["CON", "nul.txt", "COM1", "lpt9.log", "...", "x.txt."] {
            assert!(
                matches!(
                    e.policy.resolve_for_write(&e.work.join(name)),
                    Err(PathError::BadFileName)
                ),
                "{name}"
            );
        }
    }

    #[test]
    fn verbatim_prefix_is_removed_only_from_plain_drive_paths() {
        let strip =
            |p: &str| strip_verbatim(Path::new(p)).map(|p| p.to_string_lossy().into_owned());
        assert_eq!(
            strip(r"\\?\C:\Users\a\x.txt").as_deref(),
            Some(r"C:\Users\a\x.txt")
        );
        assert_eq!(strip(r"C:\Users\a"), None);
        assert_eq!(strip(r"\\?\UNC\server\share"), None);
        assert_eq!(strip(r"\\?\C:\a\CON"), None);
        assert_eq!(strip(r"\\?\C:\a\x."), None);
        let long = format!(r"\\?\C:\{}", "a".repeat(300));
        assert_eq!(strip(&long), None);
    }

    #[test]
    fn a_policy_without_roots_refuses_everything() {
        let e = env();
        let none = PathPolicy::new(&[e.home.join("does-not-exist")], Some(&e.home), &[]);
        assert!(none.roots().is_empty());
        assert!(matches!(
            none.resolve_existing(&e.work.join("notes.txt")),
            Err(PathError::OutsideRoots)
        ));
    }

    #[test]
    fn verbatim_prefixes_are_ignored_when_comparing() {
        for (given, plain) in [
            (r"\\?\C:\Users\me\sky", r"C:\Users\me\sky"),
            (r"\\?\UNC\server\share\a", r"\\server\share\a"),
        ] {
            assert_eq!(verbatim_as_plain(given).as_deref(), Some(plain));
        }
        assert_eq!(verbatim_as_plain(r"C:\Users"), None);
    }

    /// Long paths and names Win32 would rewrite keep `\\?\` when resolved,
    /// and are still recognised as Sky's own data.
    #[cfg(windows)]
    #[test]
    fn protected_folders_cover_paths_that_keep_the_verbatim_prefix() {
        let dir = tempfile::tempdir().unwrap();
        let data = canonicalize(dir.path()).unwrap();
        let verbatim = |name: &str| PathBuf::from(format!(r"\\?\{}\{name}", data.display()));
        let policy = PathPolicy::new(&[], None, std::slice::from_ref(&data));
        for name in ["odd.".to_owned(), "a".repeat(240)] {
            assert_eq!(policy.sensitive(&verbatim(&name)), Some("Sky's own data"));
        }
        // Protected folders and the home folder may carry the prefix too.
        let policy = PathPolicy::new(&[], Some(&verbatim("home.")), &[verbatim("missing.")]);
        assert!(policy.sensitive(&verbatim(r"missing.\a")).is_some());
        assert!(policy.sensitive(&verbatim(r"home.\.ssh\config")).is_some());
        assert_eq!(policy.sensitive(&verbatim("other")), None);
    }
}
