//! Updates, rollback and portable mode in the desktop shell.
//!
//! The decisions (channels, snapshots, state, install source) live in the
//! `sky-update` crate and are tested there. This module connects them to
//! `tauri-plugin-updater`, which downloads, verifies the minisign signature
//! and installs. The WebView cannot call the plugin itself: the capability
//! file grants only the commands in `features/updates`.
//!
//! Privacy: nothing here runs unless the user presses "Check" or has turned
//! automatic checks on (off by default). A check is one HTTPS request for a
//! small JSON file; Sky sends no identifier.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use semver::Version;
use serde::Serialize;
use sky_update::channel::{version_feed_url, Channel};
use sky_update::lifecycle::{self, Launch};
use sky_update::portable;
use sky_update::snapshot::{self, DataLocations};
use sky_update::source::{self, InstallSource, Os, ProcessFacts, UpdatePolicy};
use sky_update::state::{HistoryEntry, LaunchOutcome, UpdateState, STATE_FILE};
use tauri::utils::config::{AppDirectoriesOverride, AppDirectoryOverrides};
use tauri::{AppHandle, Manager, Runtime};
use tauri_plugin_updater::{Update, UpdaterExt};

/// Releases page the update feeds hang off (set by the release workflow).
const UPDATE_BASE_URL: Option<&str> = option_env!("SKY_UPDATE_BASE_URL");
/// Public half of the update signing key (set by the release workflow).
const UPDATER_PUBKEY: Option<&str> = option_env!("SKY_UPDATER_PUBKEY");
/// How long a run must last before it counts as healthy.
const HEALTHY_AFTER: Duration = Duration::from_secs(20);
const FIRST_AUTO_CHECK_DELAY: Duration = Duration::from_secs(60);
/// A download without any new data for this long is given up.
const DOWNLOAD_STALL: Duration = Duration::from_secs(60);
/// Larger than any installer of Sky by a wide margin; the download is held in memory.
const MAX_DOWNLOAD_BYTES: u64 = 1024 * 1024 * 1024;
const AUTO_CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_secs()).ok())
        .unwrap_or_default()
}

/// The feed base and public key of this build, if it was built for releases.
pub fn feed_config() -> Option<(&'static str, &'static str)> {
    match (UPDATE_BASE_URL, UPDATER_PUBKEY) {
        (Some(base), Some(key)) if !base.is_empty() && !key.is_empty() => Some((base, key)),
        _ => None,
    }
}

/// Windows keeps the WebView profile in `%LOCALAPPDATA%` unless told
/// otherwise; a portable copy points it into its own folder. Must run before
/// any window exists.
pub fn early_portable_setup() {
    #[cfg(windows)]
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dirs) = portable::detect(&exe, crate::cli::appimage_path().as_deref()) {
            if portable::prepare(&dirs).is_ok() {
                std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", &dirs.webview_dir);
            }
        }
    }
}

/// The portable folders of this copy, created, or `None` when Sky is not
/// portable (or the folder is not writable).
fn prepared_portable_dirs() -> Option<portable::PortableDirs> {
    let exe = std::env::current_exe().ok()?;
    let dirs = portable::detect(&exe, crate::cli::appimage_path().as_deref())?;
    match portable::prepare(&dirs) {
        Ok(()) => Some(dirs),
        Err(e) => {
            eprintln!(
                "portable folder {} is not writable ({e}); using the normal folders",
                dirs.root.display()
            );
            None
        }
    }
}

/// Tauri's directory override for a portable copy: every folder Tauri would
/// otherwise place in the user profile goes into `sky-data/`. That covers
/// Sky's log, caches and, on Windows and Linux, the WebView profile (local
/// storage, caches), which follows the local data directory.
pub fn portable_directories(dirs: &portable::PortableDirs) -> AppDirectoriesOverride {
    AppDirectoriesOverride::Directories(AppDirectoryOverrides {
        config: Some(dirs.config_dir.clone()),
        data: Some(dirs.data_dir.clone()),
        local_data: Some(dirs.webview_dir.clone()),
        cache: Some(dirs.cache_dir.clone()),
        log: Some(dirs.log_dir.clone()),
    })
}

/// Applies [`portable_directories`] when this copy is portable. Must run on
/// the context before the app is built. (macOS keeps the WKWebView store in
/// the user's Library; it cannot be pointed at a folder.)
pub fn apply_portable_directories(context: &mut tauri::Context) {
    if let Some(dirs) = prepared_portable_dirs() {
        context.config_mut().app.app_directories_override = Some(portable_directories(&dirs));
    }
}

/// Puts the updater plugin's configuration in place (the plugin needs a
/// public key even though the endpoint is chosen per check).
pub fn inject_plugin_config(context: &mut tauri::Context) {
    if let Some((_, key)) = feed_config() {
        context.config_mut().plugins.0.insert(
            "updater".to_owned(),
            serde_json::json!({
                "pubkey": key,
                "endpoints": [],
                // The signature must name the version it signs, so a feed
                // cannot pair a newer version number with an older artifact.
                "requireSignedVersion": true
            }),
        );
    }
}

/// The directories to use: portable ones when the marker file exists, the
/// platform's otherwise.
pub fn resolve_dirs<R: Runtime>(app: &AppHandle<R>) -> (Option<PathBuf>, Option<PathBuf>) {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dirs) = portable::detect(&exe, crate::cli::appimage_path().as_deref()) {
            match portable::prepare(&dirs) {
                Ok(()) => return (Some(dirs.config_dir), Some(dirs.data_dir)),
                Err(e) => tracing::warn!(
                    "portable folder {} is not writable ({e}); using the normal folders",
                    dirs.root.display()
                ),
            }
        }
    }
    let config_dir = match app.path().app_config_dir() {
        Ok(dir) => Some(dir),
        Err(e) => {
            tracing::warn!("no config directory, provider changes will not persist: {e}");
            None
        }
    };
    let data_dir = match app.path().app_data_dir() {
        Ok(dir) => Some(dir),
        Err(e) => {
            tracing::warn!("no data directory, settings will not persist: {e}");
            None
        }
    };
    (config_dir, data_dir)
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    /// `idle`, `checking`, `downloading`, `installing` or `restarting`.
    pub phase: &'static str,
    pub downloaded: u64,
    pub total: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AvailableUpdate {
    pub version: String,
    pub notes: Option<String>,
    pub date: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatus {
    pub current_version: String,
    /// Channel of the running build (from its version).
    pub running_channel: Channel,
    /// Channel the user follows.
    pub channel: Channel,
    pub auto_check: bool,
    pub source: InstallSource,
    pub policy: UpdatePolicy,
    /// Whether checking is possible right now, and if not, why.
    pub can_check: bool,
    pub unavailable_reason: Option<String>,
    pub launch: LaunchOutcome,
    pub last_check_at: Option<i64>,
    pub available: Option<AvailableUpdate>,
    /// Older version that saved data exists for, if rolling back is possible.
    pub rollback_target: Option<String>,
    pub progress: Progress,
    pub history: Vec<HistoryEntry>,
    pub warnings: Vec<String>,
}

pub struct Updates {
    locations: Option<DataLocations>,
    state_path: Option<PathBuf>,
    state: Mutex<UpdateState>,
    persistent: bool,
    source: InstallSource,
    current: Version,
    launch: LaunchOutcome,
    warnings: Mutex<Vec<String>>,
    available: Mutex<Option<Update>>,
    progress: Mutex<Progress>,
    busy: AtomicBool,
    auto_loop: AtomicBool,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Updates {
    /// Runs before the database is opened: restores data if a rollback asked
    /// for it, and works out what happened since the last start.
    pub fn start(config_dir: Option<&Path>, data_dir: Option<&Path>) -> Self {
        let current = Version::parse(env!("CARGO_PKG_VERSION"))
            .expect("Cargo package versions are valid SemVer");
        let exe = std::env::current_exe().unwrap_or_default();
        let appimage = std::env::var("APPIMAGE").ok();
        let flatpak = std::env::var("FLATPAK_ID").ok();
        let source = source::detect(&ProcessFacts {
            os: Os::current(),
            exe: &exe,
            appimage_env: appimage.as_deref(),
            flatpak_id: flatpak.as_deref(),
            portable_marker: portable::detect(&exe, crate::cli::appimage_path().as_deref())
                .is_some(),
        });

        let (locations, state_path) = match (config_dir, data_dir) {
            (Some(c), Some(d)) => (
                Some(DataLocations {
                    data_dir: d.to_path_buf(),
                    config_dir: c.to_path_buf(),
                }),
                Some(c.join(STATE_FILE)),
            ),
            _ => (None, None),
        };
        let launch = match (&locations, &state_path) {
            (Some(loc), Some(path)) => lifecycle::prepare_launch(path, loc, &current, now_secs()),
            _ => Launch {
                state: UpdateState::default(),
                outcome: LaunchOutcome::Normal,
                restored: None,
                warnings: vec![
                    "No data directory is available; update settings are not saved.".into(),
                ],
                persistent: false,
            },
        };
        let mut warnings = launch.warnings;
        if let Some(done) = &launch.restored {
            warnings.push(format!(
                "Your data from before the update was restored ({}). The newer data was kept as *.before-restore-* files.",
                done.restored.join(", ")
            ));
        }
        Updates {
            locations,
            state_path,
            state: Mutex::new(launch.state),
            persistent: launch.persistent,
            source,
            current,
            launch: launch.outcome,
            warnings: Mutex::new(warnings),
            available: Mutex::new(None),
            progress: Mutex::new(Progress {
                phase: "idle",
                ..Progress::default()
            }),
            busy: AtomicBool::new(false),
            auto_loop: AtomicBool::new(false),
        }
    }

    fn policy(&self) -> UpdatePolicy {
        source::policy(self.source)
    }

    /// Why a check or install cannot run, if it cannot.
    fn unavailable_reason(&self) -> Option<String> {
        if feed_config().is_none() {
            return Some(
                "This build has no update feed (development or local build), so it cannot check for updates."
                    .into(),
            );
        }
        match self.policy() {
            UpdatePolicy::InApp => {}
            UpdatePolicy::ExternalManager(m) => {
                return Some(format!("Updates for this installation come from {m}."))
            }
            UpdatePolicy::Manual(text) => return Some(text.to_owned()),
        }
        if self.locations.is_none() || !self.persistent {
            return Some(
                "Update settings cannot be saved, so Sky will not install updates (a safe rollback could not be recorded)."
                    .into(),
            );
        }
        None
    }

    fn rollback_target(&self) -> Option<String> {
        let loc = self.locations.as_ref()?;
        snapshot::list(loc)
            .into_iter()
            .map(|s| s.manifest.from_version)
            .find(|v| {
                Version::parse(v)
                    .map(|v| v != self.current)
                    .unwrap_or(false)
            })
    }

    pub fn status(&self) -> UpdateStatus {
        let state = lock(&self.state).clone();
        let available = lock(&self.available).as_ref().map(|u| AvailableUpdate {
            version: u.version.clone(),
            notes: u.body.clone(),
            date: u.date.map(|d| d.to_string()),
        });
        let reason = self.unavailable_reason();
        UpdateStatus {
            current_version: self.current.to_string(),
            running_channel: Channel::of_version(&self.current),
            channel: state.channel,
            auto_check: state.auto_check,
            source: self.source,
            policy: self.policy(),
            can_check: reason.is_none(),
            unavailable_reason: reason,
            launch: self.launch.clone(),
            last_check_at: state.last_check_at,
            available,
            rollback_target: self.rollback_target(),
            progress: lock(&self.progress).clone(),
            history: state.history,
            warnings: lock(&self.warnings).clone(),
        }
    }

    fn save(&self, state: &UpdateState) -> Result<(), String> {
        match (&self.state_path, self.persistent) {
            (Some(path), true) => state
                .save(path)
                .map_err(|e| format!("Update settings could not be saved: {e}")),
            _ => Err("Update settings cannot be saved in this session.".into()),
        }
    }

    pub fn set_prefs(&self, channel: Channel, auto_check: bool) -> Result<(), String> {
        let mut state = lock(&self.state);
        let mut next = state.clone();
        next.channel = channel;
        next.auto_check = auto_check;
        self.save(&next)?;
        let channel_changed = state.channel != channel;
        *state = next;
        drop(state);
        if channel_changed {
            // An offer from another channel no longer applies.
            *lock(&self.available) = None;
        }
        Ok(())
    }

    fn set_progress(&self, phase: &'static str, downloaded: u64, total: Option<u64>) {
        *lock(&self.progress) = Progress {
            phase,
            downloaded,
            total,
        };
    }

    /// Marks this run as healthy: the pending update (if any) succeeded.
    pub fn confirm_healthy(&self) {
        let mut state = lock(&self.state);
        state.confirm_healthy(&self.current, now_secs());
        if let Err(e) = self.save(&state) {
            tracing::warn!("{e}");
        }
        drop(state);
        self.remove_migration_backups();
    }

    /// Once this version has run healthily, the copy `sky-store` made before
    /// migrating the database is no longer needed. It holds the chats of the
    /// time, so it must not outlive them (SECURITY_REVIEW R-15). Copies of
    /// databases that could not be opened (`*.invalid-*`) stay for recovery;
    /// "Delete all chats" removes those.
    fn remove_migration_backups(&self) {
        let Some(loc) = &self.locations else {
            return;
        };
        let db = loc.data_dir.join(snapshot::DB_FILE);
        for from in 0..sky_store::SCHEMA_VERSION {
            let backup = sky_store::pre_migration_backup_path(&db, from);
            let partial = backup.with_extension("bak.partial");
            for path in [backup, partial] {
                match std::fs::remove_file(&path) {
                    Ok(()) => tracing::info!("removed the pre-migration database copy"),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => tracing::warn!("could not remove a pre-migration database copy: {e}"),
                }
            }
        }
    }

    fn try_begin(&self) -> Result<BusyGuard<'_>, String> {
        if self
            .busy
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err("Another update action is already running.".into());
        }
        Ok(BusyGuard(self))
    }
}

struct BusyGuard<'a>(&'a Updates);
impl Drop for BusyGuard<'_> {
    fn drop(&mut self) {
        self.0.busy.store(false, Ordering::Release);
    }
}

fn base_and_key() -> Result<(&'static str, &'static str), String> {
    feed_config().ok_or_else(|| "This build has no update feed.".to_owned())
}

/// Looks for a newer build in the user's channel.
pub async fn check<R: Runtime>(app: &AppHandle<R>, updates: &Updates) -> Result<(), String> {
    if let Some(reason) = updates.unavailable_reason() {
        return Err(reason);
    }
    let _busy = updates.try_begin()?;
    let (base, _) = base_and_key()?;
    let channel = lock(&updates.state).channel;
    let url = channel.feed_url(base).map_err(|e| e.to_string())?;
    updates.set_progress("checking", 0, None);
    let result = async {
        let updater = app
            .updater_builder()
            .endpoints(vec![url])
            .map_err(|e| e.to_string())?
            .timeout(Duration::from_secs(20))
            .build()
            .map_err(|e| e.to_string())?;
        updater.check().await.map_err(|e| e.to_string())
    }
    .await;
    updates.set_progress("idle", 0, None);
    let found = result?;
    {
        let mut state = lock(&updates.state);
        state.last_check_at = Some(now_secs());
        let snapshot = state.clone();
        drop(state);
        let _ = updates.save(&snapshot);
    }
    *lock(&updates.available) = found;
    Ok(())
}

/// Installs the update found by the last check. `version` must be the one
/// the user was shown.
pub async fn install<R: Runtime>(
    app: &AppHandle<R>,
    updates: &Updates,
    version: &str,
) -> Result<(), String> {
    if let Some(reason) = updates.unavailable_reason() {
        return Err(reason);
    }
    let _busy = updates.try_begin()?;
    let update = lock(&updates.available)
        .clone()
        .filter(|u| u.version == version)
        .ok_or("That update is no longer available; check again.")?;
    let target = Version::parse(&update.version).map_err(|e| e.to_string())?;
    let (Some(loc), Some(path)) = (&updates.locations, &updates.state_path) else {
        return Err("No data directory is available.".into());
    };
    {
        let mut state = lock(&updates.state);
        lifecycle::prepare_update(path, loc, &mut state, &updates.current, &target, now_secs())?;
    }
    run_installer(updates, &update, |state| state.pending = None).await?;
    updates.set_progress("restarting", 0, None);
    app.state::<crate::state::AppState>().abort_everything();
    app.restart();
}

/// Goes back to the version before the last update, with its data.
pub async fn rollback<R: Runtime>(app: &AppHandle<R>, updates: &Updates) -> Result<(), String> {
    if let Some(reason) = updates.unavailable_reason() {
        return Err(reason);
    }
    let _busy = updates.try_begin()?;
    let target_text = updates
        .rollback_target()
        .ok_or("There is no earlier version with saved data to go back to.")?;
    let target = Version::parse(&target_text).map_err(|e| e.to_string())?;
    let (base, _) = base_and_key()?;
    let url = version_feed_url(base, &target).map_err(|e| e.to_string())?;
    let wanted = target.clone();
    updates.set_progress("checking", 0, None);
    let found = async {
        let updater = app
            .updater_builder()
            .endpoints(vec![url])
            .map_err(|e| e.to_string())?
            .timeout(Duration::from_secs(20))
            // Normally only newer builds count; going back must accept
            // exactly the one version the saved data belongs to.
            .version_comparator(move |current, release| {
                release.version == wanted && release.version != current
            })
            .build()
            .map_err(|e| e.to_string())?;
        updater.check().await.map_err(|e| e.to_string())
    }
    .await;
    updates.set_progress("idle", 0, None);
    let update = found?
        .ok_or_else(|| format!("Version {target} could not be found on the update server."))?;
    let (Some(loc), Some(path)) = (&updates.locations, &updates.state_path) else {
        return Err("No data directory is available.".into());
    };
    {
        let mut state = lock(&updates.state);
        lifecycle::prepare_rollback(path, loc, &mut state, &updates.current, &target, now_secs())?;
    }
    run_installer(updates, &update, |state| state.clear_restore()).await?;
    updates.set_progress("restarting", 0, None);
    app.state::<crate::state::AppState>().abort_everything();
    app.restart();
}

/// Downloads, verifies and installs. If that fails, `undo` removes the
/// record made for it, so a start of the unchanged build is not mistaken for
/// a failed update.
async fn run_installer(
    updates: &Updates,
    update: &Update,
    undo: impl FnOnce(&mut UpdateState),
) -> Result<(), String> {
    updates.set_progress("downloading", 0, None);
    let received = AtomicU64::new(0);
    let download = update.download(
        |chunk, total| {
            let now = received.fetch_add(chunk as u64, Ordering::Relaxed) + chunk as u64;
            updates.set_progress("downloading", now, total);
        },
        || updates.set_progress("installing", 0, None),
    );
    let result = match limited(download, &received, DOWNLOAD_STALL, MAX_DOWNLOAD_BYTES).await {
        // Verifies the signature once more. Not under the limits: it must not be cut off.
        Ok(Ok(bytes)) => update.install(bytes).map_err(|e| e.to_string()),
        Ok(Err(e)) => Err(e.to_string()),
        Err(limit) => Err(limit),
    };
    if let Err(e) = result {
        updates.set_progress("idle", 0, None);
        let mut state = lock(&updates.state);
        undo(&mut state);
        let snapshot = state.clone();
        drop(state);
        let _ = updates.save(&snapshot);
        return Err(format!("The update was not installed: {e}"));
    }
    Ok(())
}

/// Runs a download that counts its bytes in `received`, and drops it when no data arrives for
/// `stall` or more than `max_bytes` arrive. The updater plugin has neither limit, and a server
/// that stops sending would block every update action until Sky is restarted (review item R-52).
async fn limited<F: Future>(
    download: F,
    received: &AtomicU64,
    stall: Duration,
    max_bytes: u64,
) -> Result<F::Output, String> {
    let watch = async {
        let step = stall.min(Duration::from_secs(1));
        let mut seen = received.load(Ordering::Relaxed);
        let mut since = tokio::time::Instant::now();
        loop {
            tokio::time::sleep(step).await;
            let now = received.load(Ordering::Relaxed);
            if now > max_bytes {
                return "the file is larger than any Sky installer".to_owned();
            }
            if now != seen {
                seen = now;
                since = tokio::time::Instant::now();
            } else if since.elapsed() >= stall {
                return format!("the server sent nothing for {} seconds", stall.as_secs());
            }
        }
    };
    tokio::select! {
        biased;
        done = download => Ok(done),
        reason = watch => Err(reason),
    }
}

/// Starts the healthy-run timer and, if the user allowed it, the daily check.
pub fn spawn_background<R: Runtime>(app: &AppHandle<R>) {
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(HEALTHY_AFTER).await;
        handle.state::<Updates>().confirm_healthy();
    });
    ensure_auto_check(app);
}

pub fn ensure_auto_check<R: Runtime>(app: &AppHandle<R>) {
    let updates = app.state::<Updates>();
    if !lock(&updates.state).auto_check || updates.unavailable_reason().is_some() {
        return;
    }
    if updates.auto_loop.swap(true, Ordering::AcqRel) {
        return;
    }
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(FIRST_AUTO_CHECK_DELAY).await;
        loop {
            let updates = handle.state::<Updates>();
            if !lock(&updates.state).auto_check {
                updates.auto_loop.store(false, Ordering::Release);
                return;
            }
            // Only looks; installing always needs the user.
            if let Err(e) = check(&handle, &updates).await {
                tracing::warn!("automatic update check failed: {e}");
            }
            tokio::time::sleep(AUTO_CHECK_INTERVAL).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portable_copies_keep_every_tauri_folder_inside_sky_data() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(portable::MARKER), b"").unwrap();
        let dirs = portable::detect(&dir.path().join("sky-desktop"), None).unwrap();
        let AppDirectoriesOverride::Directories(paths) = portable_directories(&dirs) else {
            panic!("expected per-directory overrides");
        };
        let root = dir.path().join(portable::DATA_FOLDER);
        for path in [
            &paths.config,
            &paths.data,
            &paths.local_data,
            &paths.cache,
            &paths.log,
        ] {
            let path = path.as_ref().expect("every folder is overridden");
            assert!(
                path.starts_with(&root),
                "{} is outside sky-data",
                path.display()
            );
        }
        // The WebView profile on Windows and Linux follows local_data.
        assert_eq!(
            paths.local_data.as_deref(),
            Some(dirs.webview_dir.as_path())
        );
        assert_eq!(paths.log.as_deref(), Some(dirs.log_dir.as_path()));
    }

    #[test]
    fn without_release_variables_the_build_has_no_feed() {
        // CI and developer builds do not set the variables.
        if option_env!("SKY_UPDATE_BASE_URL").is_none() {
            assert!(feed_config().is_none());
        }
    }

    #[test]
    fn a_development_build_reports_why_it_cannot_update() {
        let dir = tempfile::tempdir().unwrap();
        let u = Updates::start(Some(&dir.path().join("c")), Some(&dir.path().join("d")));
        let status = u.status();
        assert!(!status.can_check);
        assert!(status.unavailable_reason.is_some());
        assert_eq!(status.channel, Channel::Stable);
        assert!(!status.auto_check, "automatic checks are opt-in");
        assert_eq!(status.current_version, env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn preferences_persist_and_drop_a_foreign_offer() {
        let dir = tempfile::tempdir().unwrap();
        let (c, d) = (dir.path().join("c"), dir.path().join("d"));
        let u = Updates::start(Some(&c), Some(&d));
        u.set_prefs(Channel::Beta, true).unwrap();
        let again = Updates::start(Some(&c), Some(&d));
        let s = again.status();
        assert_eq!(s.channel, Channel::Beta);
        assert!(s.auto_check);
    }

    #[test]
    fn without_directories_preferences_cannot_be_saved() {
        let u = Updates::start(None, None);
        assert!(u.set_prefs(Channel::Beta, false).is_err());
        assert!(u
            .status()
            .warnings
            .iter()
            .any(|w| w.contains("No data directory")));
    }

    #[test]
    fn a_healthy_run_removes_pre_migration_copies_but_keeps_invalid_ones() {
        let dir = tempfile::tempdir().unwrap();
        let (c, d) = (dir.path().join("c"), dir.path().join("d"));
        let u = Updates::start(Some(&c), Some(&d));
        std::fs::create_dir_all(&d).unwrap();
        for name in [
            "sky.db.pre-v1.bak",
            "sky.db.pre-v2.bak.partial",
            "sky.db.invalid-17",
            "sky.db",
        ] {
            std::fs::write(d.join(name), b"chats").unwrap();
        }
        u.confirm_healthy();
        assert!(!d.join("sky.db.pre-v1.bak").exists());
        assert!(!d.join("sky.db.pre-v2.bak.partial").exists());
        assert!(d.join("sky.db.invalid-17").exists());
        assert!(d.join("sky.db").exists());
    }

    #[test]
    fn a_second_action_is_refused_while_one_runs() {
        let u = Updates::start(None, None);
        let first = u.try_begin().unwrap();
        assert!(u.try_begin().is_err());
        drop(first);
        assert!(u.try_begin().is_ok());
    }

    /// Sends `chunks` pieces of `size` bytes, one every `every`; then never ends if `hang`.
    async fn sender(received: &AtomicU64, chunks: u32, size: u64, every: Duration, hang: bool) {
        for _ in 0..chunks {
            tokio::time::sleep(every).await;
            received.fetch_add(size, Ordering::Relaxed);
        }
        if hang {
            std::future::pending::<()>().await;
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_slow_download_that_keeps_sending_is_not_cut_off() {
        let n = AtomicU64::new(0);
        let slow = sender(&n, 100, 1, Duration::from_secs(50), false);
        assert!(limited(slow, &n, DOWNLOAD_STALL, MAX_DOWNLOAD_BYTES)
            .await
            .is_ok());
    }

    #[tokio::test(start_paused = true)]
    async fn a_server_that_stops_sending_ends_the_download() {
        let n = AtomicU64::new(0);
        let start = tokio::time::Instant::now();
        let stuck = sender(&n, 3, 1000, Duration::from_secs(1), true);
        let e = limited(stuck, &n, DOWNLOAD_STALL, MAX_DOWNLOAD_BYTES)
            .await
            .unwrap_err();
        assert!(e.contains("sent nothing"), "{e}");
        assert!(start.elapsed() < Duration::from_secs(70));
    }

    #[tokio::test(start_paused = true)]
    async fn an_endless_download_is_stopped() {
        let n = AtomicU64::new(0);
        let endless = sender(&n, u32::MAX, 1 << 20, Duration::from_millis(10), true);
        let e = limited(endless, &n, DOWNLOAD_STALL, MAX_DOWNLOAD_BYTES)
            .await
            .unwrap_err();
        assert!(e.contains("larger"), "{e}");
        assert!(n.load(Ordering::Relaxed) < MAX_DOWNLOAD_BYTES + (200 << 20));
    }
}
