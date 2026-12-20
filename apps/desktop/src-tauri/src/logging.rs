//! Diagnostics: `tracing` events, written as text lines to a size-capped log
//! file in the platform log directory (and to stderr), after redaction.
//!
//! - **Where:** `sky.log` in Tauri's `app_log_dir` (Linux
//!   `~/.local/share/dev.sky.desktop/logs`, macOS `~/Library/Logs/dev.sky.desktop`,
//!   Windows `%LOCALAPPDATA%\dev.sky.desktop\logs`). When the file grows past
//!   [`MAX_LOG_BYTES`] it is renamed to `sky.log.1` (replacing the previous
//!   one) and a new `sky.log` is started, so at most two files of about
//!   5 MiB each exist. Rotation first moves `sky.log` aside to
//!   `sky.log.old` and only then replaces the backup, so a failed step never
//!   loses the previous backup. If rotation fails, records keep going to the
//!   current file and rotation is tried again after [`ROTATE_RETRY`]; a
//!   failed write never switches the file off. On Unix the log directory is
//!   private (`0700`) and the files are `0600`.
//! - **Record size:** one record is cut to [`MAX_RECORD_BYTES`] (after
//!   redaction), so a single huge message cannot fill the log.
//! - **Level:** `info` by default; the `SKY_LOG` environment variable takes
//!   `EnvFilter` directives (`SKY_LOG=debug`, `SKY_LOG=sky_desktop_lib=trace`).
//!   Records of the `log` crate (Tauri and its plugins) are included.
//! - **Redaction:** every formatted record passes through
//!   [`redact::redact_text`] before it is written anywhere, so API keys,
//!   tokens, passwords, private keys and card numbers that slip into a message
//!   are replaced. That is a safety net, not permission: never log message
//!   content, prompts, file contents or URLs with query strings.
//! - **Panics:** [`install_panic_hook`] logs the panic (redacted, with the
//!   location and, if `RUST_BACKTRACE` is set, a backtrace) and then calls
//!   the stop hook registered with [`set_stop_hook`].

use std::any::Any;
use std::backtrace::{Backtrace, BacktraceStatus};
use std::cell::Cell;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::panic::Location;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::util::SubscriberInitExt as _;
use tracing_subscriber::EnvFilter;

use crate::redact;

/// Name of the current log file inside the log directory.
pub const LOG_FILE: &str = "sky.log";
/// Name of the previous log file.
pub const BACKUP_FILE: &str = "sky.log.1";
/// Where the current file is parked during rotation, before it replaces
/// [`BACKUP_FILE`].
pub const STAGING_FILE: &str = "sky.log.old";
/// Largest record written, in bytes; longer records are cut.
pub const MAX_RECORD_BYTES: usize = 64 * 1024;
/// How long to wait before trying a failed rotation again.
pub const ROTATE_RETRY: Duration = Duration::from_secs(30);
/// Size at which the log file is rotated.
pub const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;
/// Environment variable with `EnvFilter` directives.
pub const ENV_VAR: &str = "SKY_LOG";

/// Set once the global subscriber is installed; until then a panic report
/// goes straight to stderr.
static READY: AtomicBool = AtomicBool::new(false);

/// A log file that is rotated to one backup when it reaches its size cap.
#[derive(Debug)]
pub struct RotatingFile {
    path: PathBuf,
    backup: PathBuf,
    staging: PathBuf,
    file: File,
    len: u64,
    cap: u64,
    /// Set after a failed rotation: no new attempt before this time.
    retry_at: Option<Instant>,
    retry_delay: Duration,
}

impl RotatingFile {
    /// Opens (or creates) `dir/sky.log` for appending; creates `dir` if
    /// needed (private on Unix).
    pub fn open(dir: &Path, cap: u64) -> io::Result<Self> {
        create_private_dir(dir)?;
        let path = dir.join(LOG_FILE);
        let file = open_append(&path)?;
        let len = file.metadata()?.len();
        Ok(Self {
            backup: dir.join(BACKUP_FILE),
            staging: dir.join(STAGING_FILE),
            path,
            file,
            len,
            cap,
            retry_at: None,
            retry_delay: ROTATE_RETRY,
        })
    }

    /// Appends one record. If it would push the file past the cap, the file
    /// is rotated first; a record larger than the cap still goes into a
    /// fresh file whole. A failed rotation is reported on stderr and the
    /// record goes into the current file; the error returned is only that
    /// of the write itself.
    pub fn write_record(&mut self, record: &[u8]) -> io::Result<()> {
        let size = record.len() as u64;
        let due = self.retry_at.is_none_or(|at| Instant::now() >= at);
        if due && self.len > 0 && self.len.saturating_add(size) > self.cap {
            match self.rotate() {
                Ok(()) => self.retry_at = None,
                Err(e) => {
                    self.retry_at = Some(Instant::now() + self.retry_delay);
                    let _ = writeln!(io::stderr(), "sky: log rotation failed: {e}");
                }
            }
        }
        // Counted even if the write fails part-way: rotating early is
        // harmless, never rotating is not.
        self.len = self.len.saturating_add(size);
        self.file.write_all(record)
    }

    /// Moves the current file aside, starts a new one and then replaces
    /// the backup. Every step that fails before the new file exists is
    /// undone, so the caller can keep writing to the current file.
    fn rotate(&mut self) -> io::Result<()> {
        self.file.flush()?;
        // A previous rotation that could not finish left its file here; it
        // goes to the backup first. Anything else in the way stops rotation.
        match fs::symlink_metadata(&self.staging) {
            Ok(m) if m.is_file() => self.replace_backup()?,
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("{STAGING_FILE} exists and is not a file"),
                ))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        fs::rename(&self.path, &self.staging)?;
        let fresh = match open_truncate(&self.path) {
            Ok(f) => f,
            Err(e) => {
                let _ = fs::rename(&self.staging, &self.path);
                return Err(e);
            }
        };
        self.file = fresh;
        self.len = 0;
        // If this fails the old records stay in the staging file and the
        // next rotation tries again; the previous backup is kept.
        self.replace_backup()
    }

    /// Renames the staging file over the backup. `fs::rename` replaces an
    /// existing file on every supported platform, so the old backup is only
    /// gone once the new one is in place.
    fn replace_backup(&self) -> io::Result<()> {
        fs::rename(&self.staging, &self.backup)
    }
}

/// Creates `dir` and its parents. On Unix `dir` itself is made `0700`
/// (also when it existed), because log records describe what the user did.
fn create_private_dir(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn private_options() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    options
}

/// Opens `path` for appending; a file created here is `0600` on Unix, and
/// an existing one is tightened to that.
fn open_append(path: &Path) -> io::Result<File> {
    let file = private_options().append(true).open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    Ok(file)
}

fn open_truncate(path: &Path) -> io::Result<File> {
    private_options().write(true).truncate(true).open(path)
}

/// Cuts `record` to [`MAX_RECORD_BYTES`] at a character boundary and marks
/// the cut.
pub fn bound_record(record: &str) -> std::borrow::Cow<'_, str> {
    const MARK: &str = " [record truncated]\n";
    if record.len() <= MAX_RECORD_BYTES {
        return record.into();
    }
    let mut end = MAX_RECORD_BYTES - MARK.len();
    while !record.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = String::with_capacity(end + MARK.len());
    out.push_str(&record[..end]);
    out.push_str(MARK);
    out.into()
}

/// Where redacted records end up.
#[derive(Debug)]
pub struct Sink {
    file: Mutex<Option<RotatingFile>>,
    /// Set while writes to the file fail, so the failure is reported once
    /// and not for every record.
    failing: AtomicBool,
    stderr: bool,
}

thread_local! {
    /// Set while this thread writes to the sink. A record produced during
    /// that time (a panic inside the write) goes to stderr instead of
    /// waiting for the lock this thread already holds.
    static WRITING: Cell<bool> = const { Cell::new(false) };
}

/// Clears [`WRITING`] when dropped, also when the write panics.
struct WritingGuard;

impl WritingGuard {
    /// `None` if this thread is already writing.
    fn enter() -> Option<Self> {
        if WRITING.with(Cell::get) {
            return None;
        }
        WRITING.with(|w| w.set(true));
        Some(Self)
    }
}

impl Drop for WritingGuard {
    fn drop(&mut self) {
        WRITING.with(|w| w.set(false));
    }
}

impl Sink {
    pub fn new(file: Option<RotatingFile>, stderr: bool) -> Self {
        Self {
            file: Mutex::new(file),
            failing: AtomicBool::new(false),
            stderr,
        }
    }

    fn write(&self, record: &[u8]) {
        let Some(_guard) = WritingGuard::enter() else {
            let _ = io::stderr().write_all(record);
            return;
        };
        if self.stderr {
            let _ = io::stderr().write_all(record);
        }
        let mut file = self.file.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(f) = file.as_mut() {
            // The file stays in use after an error: a full disk or a
            // transient failure must not end file logging for the session.
            match f.write_record(record) {
                Ok(()) => self.failing.store(false, Ordering::Relaxed),
                Err(e) => {
                    if !self.failing.swap(true, Ordering::Relaxed) {
                        let _ = writeln!(io::stderr(), "sky: writing the log file failed: {e}");
                    }
                }
            }
        }
    }
}

/// `MakeWriter` for the fmt layer: hands out a [`RedactingWriter`] per
/// record.
#[derive(Debug, Clone)]
pub struct SinkWriter(pub Arc<Sink>);

impl<'a> MakeWriter<'a> for SinkWriter {
    type Writer = RedactingWriter<'a>;

    fn make_writer(&'a self) -> Self::Writer {
        RedactingWriter {
            sink: &self.0,
            buf: Vec::new(),
        }
    }
}

/// Collects one formatted record and, when dropped, redacts it as a whole
/// and passes it to the sink. Redacting the complete record (not each
/// `write` call) means a secret split across writes is still found.
pub struct RedactingWriter<'a> {
    sink: &'a Sink,
    buf: Vec<u8>,
}

impl Write for RedactingWriter<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.buf.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for RedactingWriter<'_> {
    fn drop(&mut self) {
        if self.buf.is_empty() {
            return;
        }
        let text = String::from_utf8_lossy(&self.buf);
        let redacted = redact::redact_text(&text);
        self.sink.write(bound_record(&redacted).as_bytes());
    }
}

/// Directives used when `SKY_LOG` is unset: Sky at `info`, and the network,
/// keyring and D-Bus crates at `warn`, because their debug records carry
/// connection and keyring entry metadata.
const DEFAULT_DIRECTIVES: &str =
    "info,hyper=warn,hyper_util=warn,reqwest=warn,h2=warn,keyring=warn,secret_service=warn,zbus=warn";

/// The filter: `SKY_LOG` directives, [`DEFAULT_DIRECTIVES`] when unset.
/// Invalid directives are skipped.
fn env_filter() -> EnvFilter {
    match std::env::var(ENV_VAR) {
        Ok(value) if !value.trim().is_empty() => EnvFilter::builder()
            .with_default_directive(LevelFilter::INFO.into())
            .parse_lossy(value),
        _ => EnvFilter::builder()
            .with_default_directive(LevelFilter::INFO.into())
            .parse_lossy(DEFAULT_DIRECTIVES),
    }
}

/// Installs the global subscriber. `log_dir` is the platform log directory;
/// without one (or if the file cannot be opened) records go to stderr only,
/// and the returned error says why. Calling it a second time does nothing.
pub fn init(log_dir: Option<&Path>) -> Result<(), String> {
    let (file, problem) = match log_dir.map(|dir| RotatingFile::open(dir, MAX_LOG_BYTES)) {
        Some(Ok(file)) => (Some(file), None),
        Some(Err(e)) => (None, Some(format!("the log file could not be opened: {e}"))),
        None => (None, Some("there is no log directory".to_owned())),
    };
    let sink = Arc::new(Sink::new(file, true));
    let layer = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_writer(SinkWriter(sink));
    let installed = tracing_subscriber::registry()
        .with(env_filter())
        .with(layer)
        .try_init();
    match installed {
        Ok(()) => {
            READY.store(true, Ordering::Release);
            problem.map_or(Ok(()), Err)
        }
        Err(_) => Ok(()),
    }
}

/// What the panic hook calls after logging. Must not panic and must return
/// quickly; it may run on any thread, including one that holds locks.
pub type StopHook = Box<dyn Fn() + Send + Sync>;

static STOP_HOOK: OnceLock<StopHook> = OnceLock::new();

/// Registers the function a panic triggers after it was logged.
///
/// This is the seam for the global emergency stop: once `sky-permissions`
/// provides its `StopSignal`, the shell registers a hook that triggers it
/// (which also releases held input). Until then no hook is registered and a
/// panic is only logged. Only one hook can be registered; a second call
/// returns the rejected hook.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "seam for the sky-permissions stop signal")
)]
pub fn set_stop_hook(hook: StopHook) -> Result<(), StopHook> {
    STOP_HOOK.set(hook)
}

/// Calls the registered stop hook. Returns whether one was registered.
pub fn trigger_stop_hook() -> bool {
    STOP_HOOK.get().map(|hook| hook()).is_some()
}

/// Replaces the default panic output (which would print the unredacted
/// message to stderr) with a redacted log record, then triggers the stop
/// hook. Every panic counts, also one that is caught later (for example in
/// a background task): after a panic the app state is not trusted.
pub fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        report_panic(info.payload(), info.location());
        trigger_stop_hook();
    }));
}

/// The text of a panic payload (`panic!` with a literal or a formatted
/// message), or a stand-in for other payload types.
pub fn panic_message(payload: &(dyn Any + Send)) -> &str {
    if let Some(s) = payload.downcast_ref::<&'static str>() {
        s
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s
    } else {
        "non-text panic payload"
    }
}

fn report_panic(payload: &(dyn Any + Send), location: Option<&Location<'_>>) {
    let message = panic_message(payload);
    let location = location.map_or_else(
        || "unknown location".to_owned(),
        |l| format!("{}:{}:{}", l.file(), l.line(), l.column()),
    );
    let thread = std::thread::current();
    let thread = thread.name().unwrap_or("unnamed");
    let backtrace = Backtrace::capture();
    let backtrace = if backtrace.status() == BacktraceStatus::Captured {
        format!("\n{backtrace}")
    } else {
        String::new()
    };
    if READY.load(Ordering::Acquire) {
        tracing::error!(target: "sky::panic", "thread '{thread}' panicked at {location}: {message}{backtrace}");
    } else {
        let text = format!("sky: thread '{thread}' panicked at {location}: {message}{backtrace}\n");
        let _ = io::stderr().write_all(redact::redact_text(&text).as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use super::*;

    const KEY: &str = concat!("sk", "-proj-abcdefghijklmnopqrstuvwxyz0123456789");

    fn read(path: &Path) -> String {
        fs::read_to_string(path).unwrap_or_default()
    }

    #[test]
    fn appends_and_counts_an_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(LOG_FILE), "old\n").unwrap();
        let mut file = RotatingFile::open(dir.path(), 100).unwrap();
        assert_eq!(file.len, 4);
        file.write_record(b"new\n").unwrap();
        assert_eq!(read(&dir.path().join(LOG_FILE)), "old\nnew\n");
        assert!(!dir.path().join(BACKUP_FILE).exists());
    }

    #[test]
    fn rotates_to_one_backup_at_the_cap() {
        let root = tempfile::tempdir().unwrap();
        // The directory is created on open.
        let dir = root.path().join("logs");
        let (log, backup) = (dir.join(LOG_FILE), dir.join(BACKUP_FILE));
        let mut file = RotatingFile::open(&dir, 10).unwrap();

        file.write_record(b"aaaa\n").unwrap();
        file.write_record(b"bbbb\n").unwrap();
        assert_eq!(read(&log), "aaaa\nbbbb\n");
        file.write_record(b"cccc\n").unwrap();
        assert_eq!(read(&backup), "aaaa\nbbbb\n");
        assert_eq!(read(&log), "cccc\n");
        file.write_record(b"dddd\n").unwrap();
        file.write_record(b"eeee\n").unwrap();
        // The older backup is replaced, never accumulated.
        assert_eq!(read(&backup), "cccc\ndddd\n");
        assert_eq!(read(&log), "eeee\n");
        let files = fs::read_dir(&dir).unwrap().count();
        assert_eq!(files, 2);
    }

    #[test]
    fn oversized_record_goes_into_a_fresh_file_whole() {
        let dir = tempfile::tempdir().unwrap();
        let mut file = RotatingFile::open(dir.path(), 8).unwrap();
        file.write_record(b"0123456789abcdef\n").unwrap();
        assert_eq!(read(&dir.path().join(LOG_FILE)), "0123456789abcdef\n");
        file.write_record(b"x\n").unwrap();
        assert_eq!(read(&dir.path().join(BACKUP_FILE)), "0123456789abcdef\n");
        assert_eq!(read(&dir.path().join(LOG_FILE)), "x\n");
    }

    #[test]
    fn failed_rotation_keeps_writing_and_keeps_the_backup() {
        let dir = tempfile::tempdir().unwrap();
        let (log, backup, staging) = (
            dir.path().join(LOG_FILE),
            dir.path().join(BACKUP_FILE),
            dir.path().join(STAGING_FILE),
        );
        fs::write(&backup, "previous\n").unwrap();
        // A non-empty directory where the current file would be parked
        // makes the first rotation step fail (also when running as root).
        fs::create_dir(&staging).unwrap();
        fs::write(staging.join("blocker"), "x").unwrap();

        let mut file = RotatingFile::open(dir.path(), 10).unwrap();
        file.retry_delay = Duration::ZERO;
        let sink = Sink::new(Some(file), false);
        sink.write(b"aaaa\n");
        sink.write(b"bbbb\n");
        sink.write(b"cccc\n");
        sink.write(b"dddd\n");
        assert_eq!(read(&log), "aaaa\nbbbb\ncccc\ndddd\n");
        assert_eq!(read(&backup), "previous\n");
        assert!(sink.file.lock().unwrap().is_some());

        // Once the obstacle is gone the next record rotates normally.
        fs::remove_dir_all(&staging).unwrap();
        sink.write(b"eeee\n");
        assert_eq!(read(&backup), "aaaa\nbbbb\ncccc\ndddd\n");
        assert_eq!(read(&log), "eeee\n");
        assert!(!staging.exists());
    }

    #[test]
    fn rotation_that_cannot_replace_the_backup_loses_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (log, backup, staging) = (
            dir.path().join(LOG_FILE),
            dir.path().join(BACKUP_FILE),
            dir.path().join(STAGING_FILE),
        );
        // The backup slot is a non-empty directory: it cannot be replaced.
        fs::create_dir(&backup).unwrap();
        fs::write(backup.join("keep"), "kept").unwrap();
        let mut file = RotatingFile::open(dir.path(), 10).unwrap();
        file.retry_delay = Duration::ZERO;
        file.write_record(b"aaaa\n").unwrap();
        file.write_record(b"bbbb\n").unwrap();
        file.write_record(b"cccc\n").unwrap();
        // The new file was started; the old records wait in the staging
        // file, and the backup slot was not touched.
        assert_eq!(read(&log), "cccc\n");
        assert_eq!(read(&staging), "aaaa\nbbbb\n");
        assert_eq!(read(&backup.join("keep")), "kept");
        // While the staging file cannot be moved, rotation is refused and
        // records keep going to the current file.
        file.write_record(b"dddd\n").unwrap();
        file.write_record(b"eeee\n").unwrap();
        assert_eq!(read(&log), "cccc\ndddd\neeee\n");
        assert_eq!(read(&staging), "aaaa\nbbbb\n");
    }

    #[test]
    fn huge_records_are_cut_at_a_character_boundary() {
        let short = "short\n";
        assert_eq!(bound_record(short), short);
        let long = "ä".repeat(MAX_RECORD_BYTES);
        let cut = bound_record(&long);
        assert!(cut.len() <= MAX_RECORD_BYTES, "{}", cut.len());
        assert!(cut.ends_with(" [record truncated]\n"));
        assert!(cut.starts_with("ää"));

        let dir = tempfile::tempdir().unwrap();
        tracing::subscriber::with_default(subscriber(dir.path()), || {
            tracing::info!("{}", "x".repeat(4 * MAX_RECORD_BYTES));
        });
        let log = read(&dir.path().join(LOG_FILE));
        assert!(log.len() <= MAX_RECORD_BYTES, "{}", log.len());
        assert!(log.ends_with(" [record truncated]\n"));
    }

    #[test]
    fn the_writing_flag_is_cleared_even_after_a_panic() {
        let result = std::panic::catch_unwind(|| {
            let _guard = WritingGuard::enter().unwrap();
            assert!(WritingGuard::enter().is_none());
            panic!("inside a write");
        });
        assert!(result.is_err());
        assert!(!WRITING.with(Cell::get));
        assert!(WritingGuard::enter().is_some());
    }

    #[cfg(unix)]
    #[test]
    fn log_directory_and_files_are_private() {
        use std::os::unix::fs::PermissionsExt as _;
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("logs");
        let mut file = RotatingFile::open(&dir, 10).unwrap();
        file.write_record(b"aaaaaaaa\n").unwrap();
        file.write_record(b"bbbbbbbb\n").unwrap();
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&dir.join(LOG_FILE)), 0o600);
        assert_eq!(mode(&dir.join(BACKUP_FILE)), 0o600);

        // An existing, more open file is tightened.
        let other = root.path().join("other");
        fs::create_dir(&other).unwrap();
        fs::write(other.join(LOG_FILE), "x\n").unwrap();
        fs::set_permissions(other.join(LOG_FILE), fs::Permissions::from_mode(0o644)).unwrap();
        RotatingFile::open(&other, 10).unwrap();
        assert_eq!(mode(&other.join(LOG_FILE)), 0o600);
        assert_eq!(mode(&other), 0o700);
    }

    /// A subscriber like the real one, writing only to a file in `dir`.
    fn subscriber(dir: &Path) -> impl tracing::Subscriber + Send + Sync {
        let sink = Arc::new(Sink::new(
            Some(RotatingFile::open(dir, MAX_LOG_BYTES).unwrap()),
            false,
        ));
        tracing_subscriber::registry().with(LevelFilter::INFO).with(
            tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .with_writer(SinkWriter(sink)),
        )
    }

    #[test]
    fn records_are_redacted_before_they_are_written() {
        let dir = tempfile::tempdir().unwrap();
        tracing::subscriber::with_default(subscriber(dir.path()), || {
            tracing::info!("provider rejected key {KEY}");
            tracing::warn!(
                header = "Authorization: Bearer abcDEF0123456789abcdef012345",
                "request failed"
            );
            tracing::info!("connecting to https://bob:hunter2pass@example.com/api");
            tracing::info!("plain line with 3 numbers 2026-12-19 and ok");
            tracing::debug!("filtered out {KEY}");
        });
        let log = read(&dir.path().join(LOG_FILE));
        assert!(!log.contains(KEY), "{log}");
        assert!(!log.contains("abcDEF0123456789abcdef012345"), "{log}");
        assert!(!log.contains("hunter2pass"), "{log}");
        assert!(
            log.contains("provider rejected key [redacted: apiKey]"),
            "{log}"
        );
        assert!(log.contains("[redacted: bearerToken]"), "{log}");
        assert!(
            log.contains("https://bob:[redacted: urlPassword]@example.com/api"),
            "{log}"
        );
        assert!(
            log.contains("plain line with 3 numbers 2026-12-19 and ok"),
            "{log}"
        );
        assert!(!log.contains("filtered out"), "{log}");
        assert_eq!(log.lines().count(), 4, "{log}");
        assert!(
            log.lines()
                .all(|l| l.contains(" INFO ") || l.contains(" WARN ")),
            "{log}"
        );
    }

    #[test]
    fn panic_payloads_become_text() {
        let literal: Box<dyn Any + Send> = Box::new("boom");
        let formatted: Box<dyn Any + Send> = Box::new(format!("bad value {}", 3));
        let other: Box<dyn Any + Send> = Box::new(42_u8);
        assert_eq!(panic_message(literal.as_ref()), "boom");
        assert_eq!(panic_message(formatted.as_ref()), "bad value 3");
        assert_eq!(panic_message(other.as_ref()), "non-text panic payload");
    }

    #[test]
    fn panic_reports_are_logged_redacted() {
        let dir = tempfile::tempdir().unwrap();
        let payload: Box<dyn Any + Send> = Box::new(format!("could not parse {KEY}"));
        // `READY` is only set by `init`, which tests do not call; mark the
        // subscriber as installed for this thread's report.
        READY.store(true, Ordering::Release);
        tracing::subscriber::with_default(subscriber(dir.path()), || {
            report_panic(payload.as_ref(), Some(Location::caller()));
        });
        let log = read(&dir.path().join(LOG_FILE));
        assert!(log.contains(" ERROR sky::panic: thread '"), "{log}");
        assert!(
            log.contains("panicked at ") && log.contains("logging.rs:"),
            "{log}"
        );
        assert!(log.contains("could not parse [redacted: apiKey]"), "{log}");
        assert!(!log.contains(KEY), "{log}");
    }

    #[test]
    fn stop_hook_is_set_once_and_triggered() {
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        assert!(!trigger_stop_hook());
        assert!(set_stop_hook(Box::new(|| {
            CALLS.fetch_add(1, Ordering::SeqCst);
        }))
        .is_ok());
        assert!(set_stop_hook(Box::new(|| {})).is_err());
        assert!(trigger_stop_hook());
        assert!(trigger_stop_hook());
        assert_eq!(CALLS.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn filter_defaults_to_info() {
        // `SKY_LOG` is not set in the test environment.
        if std::env::var_os(ENV_VAR).is_none() {
            assert_eq!(env_filter().max_level_hint(), Some(LevelFilter::INFO));
        }
    }
}
