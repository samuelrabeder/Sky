//! Saving text the user chose to keep (for example a code block) through the
//! native save dialog. The dialog is driven from Rust; the webview has no
//! dialog or filesystem permission and only hands over a suggested name and
//! the text.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use tauri::{AppHandle, Manager};
use tauri_plugin_dialog::DialogExt;

use crate::error::AppError;

/// Largest text `save_text_file` accepts, in bytes.
pub const MAX_SAVE_BYTES: usize = 10 * 1024 * 1024;
/// Longest suggested file name, in characters.
pub const MAX_FILE_NAME_CHARS: usize = 100;
/// Longest suggested file name, in UTF-8 bytes. Common file systems allow
/// 255; the rest is left for the temporary name used while saving.
pub const MAX_FILE_NAME_BYTES: usize = 200;
/// Longest temporary file name, in bytes (the usual file system limit).
const MAX_TEMP_NAME_BYTES: usize = 255;
/// Used when nothing usable is left of the suggested name.
pub const DEFAULT_FILE_NAME: &str = "snippet.txt";

/// Device names Windows refuses as file names, with or without an extension.
/// The superscript digits count as digits for COM and LPT ports.
const WINDOWS_RESERVED: [&str; 30] = [
    "CON",
    "PRN",
    "AUX",
    "NUL",
    "CONIN$",
    "CONOUT$",
    "COM1",
    "COM2",
    "COM3",
    "COM4",
    "COM5",
    "COM6",
    "COM7",
    "COM8",
    "COM9",
    "COM\u{B9}",
    "COM\u{B2}",
    "COM\u{B3}",
    "LPT1",
    "LPT2",
    "LPT3",
    "LPT4",
    "LPT5",
    "LPT6",
    "LPT7",
    "LPT8",
    "LPT9",
    "LPT\u{B9}",
    "LPT\u{B2}",
    "LPT\u{B3}",
];

/// Reduces `name` to a plain file name: no directories, no control or
/// direction-override characters, no characters Windows forbids, no leading
/// dots, no trailing dots or spaces, no reserved device names, at most
/// [`MAX_FILE_NAME_CHARS`] characters and [`MAX_FILE_NAME_BYTES`] bytes (the
/// extension survives truncation).
/// Falls back to [`DEFAULT_FILE_NAME`].
pub fn sanitize_file_name(name: &str) -> String {
    // Keep only what follows the last separator of either style.
    let last = name.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = last
        .chars()
        .filter(|c| !is_unsafe_char(*c))
        .collect::<String>()
        .trim_matches(|c: char| c == '.' || c.is_whitespace())
        .to_owned();
    if cleaned.is_empty() {
        return DEFAULT_FILE_NAME.to_owned();
    }
    // One byte is kept free for the `_` a reserved name gets.
    let mut name =
        truncate_keeping_extension(&cleaned, MAX_FILE_NAME_CHARS, MAX_FILE_NAME_BYTES - 1);
    let stem = name.split('.').next().unwrap_or("");
    if WINDOWS_RESERVED
        .iter()
        .any(|r| r.eq_ignore_ascii_case(stem.trim_end()))
    {
        name.insert(0, '_');
    }
    name
}

fn is_unsafe_char(c: char) -> bool {
    c.is_control()
        || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*' | '/' | '\\')
        // Zero-width marks, bidirectional overrides/isolates and the BOM can
        // disguise an extension.
        || matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}')
}

/// Cuts the stem so the whole name has at most `max_chars` characters and
/// `max_bytes` UTF-8 bytes (always on a character boundary) while the
/// extension (up to 16 characters) is kept.
fn truncate_keeping_extension(name: &str, max_chars: usize, max_bytes: usize) -> String {
    if name.chars().count() <= max_chars && name.len() <= max_bytes {
        return name.to_owned();
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 && name[i..].chars().count() <= 16 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    let keep_chars = max_chars - ext.chars().count();
    let keep_bytes = max_bytes - ext.len();
    let mut out = String::with_capacity(max_bytes);
    for c in stem.chars().take(keep_chars) {
        if out.len() + c.len_utf8() > keep_bytes {
            break;
        }
        out.push(c);
    }
    out.push_str(ext);
    out
}

/// Cuts `s` to at most `max` bytes on a character boundary.
fn cut_to_bytes(s: &str, max: usize) -> &str {
    let mut end = s.len().min(max);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// A temporary file name next to `file_name` that no other save (in this or
/// another process) uses at the same time: process id, a per-process counter
/// and the clock's nanoseconds. At most [`MAX_TEMP_NAME_BYTES`] bytes.
fn temp_name(file_name: &str) -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    let suffix = format!(
        ".sky-{}-{}-{nanos}.tmp",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    );
    let room = MAX_TEMP_NAME_BYTES - 1 - suffix.len();
    format!(".{}{suffix}", cut_to_bytes(file_name, room))
}

/// The file a save to `path` really writes: the target of a symbolic link
/// (so the link stays a link), otherwise `path` itself.
fn resolve_target(path: &Path) -> std::io::Result<PathBuf> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => fs::canonicalize(path),
        _ => Ok(path.to_path_buf()),
    }
}

fn io_error(what: &str, e: &std::io::Error) -> AppError {
    AppError::Io(format!("{what}: {e}"))
}

/// Writes `content` to a temporary file next to `path`, flushes it and moves
/// it over `path`, so a crash never leaves a half-written target. If `path`
/// is a symbolic link, the file it points to is replaced and the link is
/// kept. An existing file's permissions carry over to the new one. The
/// caller has already obtained the user's consent to replace an existing
/// file (the native dialog asks).
pub fn write_text_file(path: &Path, content: &str) -> Result<(), AppError> {
    let path = resolve_target(path).map_err(|e| io_error("could not resolve the link", &e))?;
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let file_name = path
        .file_name()
        .ok_or_else(|| AppError::Io("the chosen path has no file name".into()))?
        .to_string_lossy();
    let tmp = dir.join(temp_name(&file_name));
    let existing = fs::metadata(&path).ok().filter(fs::Metadata::is_file);
    let result = (|| {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        file.write_all(content.as_bytes())?;
        file.sync_all()?;
        drop(file);
        if let Some(meta) = &existing {
            fs::set_permissions(&tmp, meta.permissions())?;
        }
        fs::rename(&tmp, &path)
    })();
    if let Err(e) = result {
        let _ = fs::remove_file(&tmp);
        return Err(io_error("could not save the file", &e));
    }
    Ok(())
}

/// Checks the arguments of `save_text_file`.
pub fn validate_content(content: &str) -> Result<(), AppError> {
    if content.len() > MAX_SAVE_BYTES {
        return Err(AppError::InvalidRequest(format!(
            "the text is larger than {} MiB",
            MAX_SAVE_BYTES / (1024 * 1024)
        )));
    }
    Ok(())
}

/// Allows one save dialog at a time.
pub struct DialogSlot(AtomicBool);

/// Holds the [`DialogSlot`] until dropped.
pub struct DialogTicket<'a>(&'a DialogSlot);

impl DialogSlot {
    pub const fn new() -> Self {
        Self(AtomicBool::new(false))
    }

    /// The ticket, or `None` while another one is alive.
    pub fn try_take(&self) -> Option<DialogTicket<'_>> {
        self.0
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| DialogTicket(self))
    }
}

impl Drop for DialogTicket<'_> {
    fn drop(&mut self) {
        self.0 .0.store(false, Ordering::Release);
    }
}

static SAVE_DIALOG: DialogSlot = DialogSlot::new();

fn dialog_busy() -> AppError {
    AppError::InvalidRequest("a file dialog is already open".into())
}

/// Shows the native save dialog with `suggested_name` (sanitised) and writes
/// `content` where the user points. `Ok(None)` means the user cancelled.
/// Only one dialog is open at a time: a call while one is showing fails
/// with an `invalidRequest` error ("a file dialog is already open") instead
/// of stacking a second dialog.
pub async fn save_text_file(
    app: &AppHandle,
    suggested_name: &str,
    content: String,
) -> Result<Option<String>, AppError> {
    validate_content(&content)?;
    save_with_dialog(app, suggested_name, content).await
}

/// The dialog and write part of [`save_text_file`]. Shares the
/// one-dialog-at-a-time guard with every other save.
async fn save_with_dialog(
    app: &AppHandle,
    suggested_name: &str,
    content: String,
) -> Result<Option<String>, AppError> {
    let ticket = take_save_dialog()?;
    save_with_ticket(app, ticket, suggested_name, content).await
}

/// Reserves the save dialog, or fails with "a file dialog is already
/// open". Take it before building expensive content, so a second request
/// fails fast instead of doing the work first.
pub fn take_save_dialog() -> Result<DialogTicket<'static>, AppError> {
    SAVE_DIALOG.try_take().ok_or_else(dialog_busy)
}

/// Shows the save dialog under an already taken `ticket` and writes
/// `content`, without the size cap of [`save_text_file`]: for text Sky
/// produced itself (a conversation export). `Ok(None)` means cancelled.
pub async fn save_with_ticket(
    app: &AppHandle,
    ticket: DialogTicket<'static>,
    suggested_name: &str,
    content: String,
) -> Result<Option<String>, AppError> {
    let name = sanitize_file_name(suggested_name);
    let handle = app.clone();
    // The blocking dialog API must not run on the main thread or stall an
    // async worker, so it gets its own blocking thread. The ticket lives
    // there, so the slot frees only when the dialog is closed and the file
    // written, even if the caller stops waiting.
    tauri::async_runtime::spawn_blocking(move || {
        let _ticket = ticket;
        let mut dialog = handle.dialog().file().set_file_name(name);
        if let Some(window) = handle.get_webview_window("main") {
            dialog = dialog.set_parent(&window);
        }
        let Some(chosen) = dialog.blocking_save_file() else {
            return Ok(None);
        };
        let path = chosen
            .into_path()
            .map_err(|e| AppError::Io(format!("the chosen location is not a file path: {e}")))?;
        write_text_file(&path, &content)?;
        Ok(Some(path.to_string_lossy().into_owned()))
    })
    .await
    .map_err(|e| AppError::Io(format!("the save task failed: {e}")))?
}

/// Lets the user pick a folder in the native dialog. Shares the
/// one-dialog-at-a-time guard with the save dialog. `Ok(None)` means the
/// user cancelled. Nothing in the folder is read.
pub async fn pick_folder(app: &AppHandle) -> Result<Option<String>, AppError> {
    let ticket = take_save_dialog()?;
    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _ticket = ticket;
        let mut dialog = handle.dialog().file();
        if let Some(window) = handle.get_webview_window("main") {
            dialog = dialog.set_parent(&window);
        }
        let Some(chosen) = dialog.blocking_pick_folder() else {
            return Ok(None);
        };
        let path = chosen
            .into_path()
            .map_err(|e| AppError::Io(format!("the chosen location is not a folder path: {e}")))?;
        // A lossy path would name another folder than the one chosen.
        match path.into_os_string().into_string() {
            Ok(path) => Ok(Some(path)),
            Err(_) => Err(AppError::InvalidRequest(
                "the folder name is not valid Unicode text".into(),
            )),
        }
    })
    .await
    .map_err(|e| AppError::Io(format!("the folder dialog failed: {e}")))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_names_pass_through() {
        for n in [
            "main.rs",
            "snippet.txt",
            "my script v2.py",
            "ünï.md",
            "a.b.c",
        ] {
            assert_eq!(sanitize_file_name(n), n);
        }
    }

    #[test]
    fn directories_are_dropped() {
        assert_eq!(sanitize_file_name("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_file_name("/abs/path/x.rs"), "x.rs");
        assert_eq!(sanitize_file_name("C:\\Users\\me\\x.rs"), "x.rs");
        assert_eq!(sanitize_file_name("a/b\\c.txt"), "c.txt");
        assert_eq!(sanitize_file_name(".."), DEFAULT_FILE_NAME);
        assert_eq!(sanitize_file_name("dir/"), DEFAULT_FILE_NAME);
    }

    #[test]
    fn control_forbidden_and_direction_characters_are_removed() {
        assert_eq!(sanitize_file_name("a\0b\nc\td.rs"), "abcd.rs");
        assert_eq!(sanitize_file_name("a<b>:c\"d|e?f*.txt"), "abcdef.txt");
        assert_eq!(sanitize_file_name("evil\u{202E}txt.exe"), "eviltxt.exe");
        assert_eq!(sanitize_file_name("\u{FEFF}\u{200B}x.rs"), "x.rs");
        assert_eq!(sanitize_file_name("a\u{7f}\u{85}b"), "ab");
    }

    #[test]
    fn leading_dots_and_trailing_dots_and_spaces_are_trimmed() {
        assert_eq!(sanitize_file_name(".hidden"), "hidden");
        assert_eq!(sanitize_file_name("...x.rs"), "x.rs");
        assert_eq!(sanitize_file_name("x.rs. . "), "x.rs");
        assert_eq!(sanitize_file_name("  x.rs  "), "x.rs");
    }

    #[test]
    fn empty_or_unusable_names_fall_back() {
        for n in ["", "   ", "...", "///", "\0\0", "<>:|", "\u{202E}"] {
            assert_eq!(sanitize_file_name(n), DEFAULT_FILE_NAME, "{n:?}");
        }
    }

    #[test]
    fn windows_reserved_names_get_a_prefix() {
        assert_eq!(sanitize_file_name("con"), "_con");
        assert_eq!(sanitize_file_name("NUL.txt"), "_NUL.txt");
        assert_eq!(sanitize_file_name("com1.rs"), "_com1.rs");
        assert_eq!(sanitize_file_name("console.rs"), "console.rs");
        assert_eq!(sanitize_file_name("lpt10.rs"), "lpt10.rs");
    }

    #[test]
    fn long_names_are_cut_to_100_characters_and_keep_the_extension() {
        let long = format!("{}.rs", "a".repeat(300));
        let out = sanitize_file_name(&long);
        assert_eq!(out.chars().count(), MAX_FILE_NAME_CHARS);
        assert!(out.ends_with(".rs"));
        let exact = format!("{}.rs", "b".repeat(97));
        assert_eq!(sanitize_file_name(&exact), exact);
        // Multi-byte characters count as one character, but the byte cap
        // (199 bytes, one left for a reserved-name prefix) still applies.
        let uni = "é".repeat(150);
        assert_eq!(sanitize_file_name(&uni).chars().count(), 99);
        // No usable extension: plain cut.
        let no_ext = "x".repeat(150);
        assert_eq!(sanitize_file_name(&no_ext).len(), MAX_FILE_NAME_CHARS);
    }

    #[test]
    fn long_multibyte_names_are_cut_by_bytes_on_a_char_boundary() {
        for unit in ["é", "日", "😀", "a\u{301}"] {
            let long = format!("{}.txt", unit.repeat(150));
            let out = sanitize_file_name(&long);
            assert!(out.len() < MAX_FILE_NAME_BYTES, "{unit}: {}", out.len());
            assert!(out.chars().count() <= MAX_FILE_NAME_CHARS);
            assert!(out.ends_with(".txt"), "{out}");
        }
        // A reserved name with the prefix still fits.
        assert!(sanitize_file_name(&format!("CON.{}", "😀".repeat(80))).len() <= 200);
    }

    #[test]
    fn console_and_superscript_device_names_get_a_prefix() {
        for n in [
            "CONIN$",
            "conout$.txt",
            "COM\u{B9}",
            "com\u{B2}.rs",
            "COM\u{B3}",
            "LPT\u{B9}.txt",
            "lpt\u{B2}",
            "LPT\u{B3}",
        ] {
            assert_eq!(sanitize_file_name(n), format!("_{n}"), "{n}");
        }
        assert_eq!(sanitize_file_name("CONIN$x"), "CONIN$x");
        assert_eq!(sanitize_file_name("COM\u{B4}"), "COM\u{B4}");
    }

    #[test]
    fn temporary_names_are_unique_and_short_enough() {
        let a = temp_name("out.rs");
        let b = temp_name("out.rs");
        assert_ne!(a, b);
        assert!(a.starts_with(".out.rs.sky-"), "{a}");
        assert!(a.ends_with(".tmp"));
        assert!(a.contains(&std::process::id().to_string()));
        let long = "😀".repeat(63) + "abc"; // 255 bytes, the longest legal name
        let t = temp_name(&long);
        assert!(t.len() <= MAX_TEMP_NAME_BYTES, "{}", t.len());
        assert!(t.ends_with(".tmp"));
    }

    #[cfg(unix)]
    #[test]
    fn symbolic_links_are_kept_and_their_target_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let real_dir = dir.path().join("real");
        fs::create_dir(&real_dir).unwrap();
        let target = real_dir.join("target.txt");
        fs::write(&target, "old").unwrap();
        let link = dir.path().join("link.txt");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        write_text_file(&link, "new").unwrap();
        assert!(fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(fs::read_to_string(&target).unwrap(), "new");
        // The temporary file was made next to the target and is gone.
        assert_eq!(fs::read_dir(&real_dir).unwrap().count(), 1);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
        // A dangling link is an error, not a silent replacement.
        let dangling = dir.path().join("dangling.txt");
        std::os::unix::fs::symlink(dir.path().join("missing"), &dangling).unwrap();
        assert_eq!(
            write_text_file(&dangling, "x").unwrap_err().code(),
            "ioError"
        );
    }

    #[cfg(unix)]
    #[test]
    fn existing_permissions_carry_over() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("script.sh");
        fs::write(&path, "old").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o750)).unwrap();
        write_text_file(&path, "#!/bin/sh\n").unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o750);
        assert_eq!(fs::read_to_string(&path).unwrap(), "#!/bin/sh\n");
    }

    #[test]
    fn only_one_dialog_ticket_exists_at_a_time() {
        let slot = DialogSlot::new();
        let first = slot.try_take().expect("free slot");
        assert!(slot.try_take().is_none());
        drop(first);
        let again = slot.try_take();
        assert!(again.is_some());
        assert_eq!(dialog_busy().code(), "invalidRequest");
    }

    #[test]
    fn content_is_capped_at_10_mib() {
        assert!(validate_content("").is_ok());
        assert!(validate_content(&"x".repeat(MAX_SAVE_BYTES)).is_ok());
        let err = validate_content(&"x".repeat(MAX_SAVE_BYTES + 1)).unwrap_err();
        assert_eq!(err.code(), "invalidRequest");
    }

    #[test]
    fn writes_and_replaces_without_leaving_temporary_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.rs");
        write_text_file(&path, "fn a() {}\n").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "fn a() {}\n");
        write_text_file(&path, "fn b() {}\n").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "fn b() {}\n");
        let names: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["out.rs".to_owned()]);
    }

    #[test]
    fn unwritable_locations_report_an_io_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("missing-dir").join("out.rs");
        let err = write_text_file(&path, "x").unwrap_err();
        assert_eq!(err.code(), "ioError");
        assert!(err.to_string().contains("could not save"), "{err}");
        assert_eq!(
            write_text_file(Path::new("/"), "x").unwrap_err().code(),
            "ioError"
        );
    }
}
