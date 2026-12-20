//! The update steps that combine snapshots and state, without Tauri.
//!
//! The desktop shell calls these around the real download and install, so
//! the order of operations (snapshot first, record second, install last) is
//! tested here with real files instead of being implied by UI code.

use std::path::Path;

use semver::Version;

use crate::snapshot::{self, DataLocations, Restored, Snapshot, SnapshotError};
use crate::state::{LaunchOutcome, UpdateState};

/// What a start found and did.
#[derive(Debug)]
pub struct Launch {
    pub state: UpdateState,
    pub outcome: LaunchOutcome,
    /// Set when a requested restore was carried out.
    pub restored: Option<Restored>,
    /// Problems to show the user.
    pub warnings: Vec<String>,
    /// `false` when the state file must not be rewritten (newer format or
    /// unwritable); the shell then keeps the state in memory only.
    pub persistent: bool,
}

/// Runs first at every start, before the database is opened.
///
/// 1. Loads the state (damaged files are replaced by defaults).
/// 2. Carries out a restore that an earlier build asked for, if this is the
///    build it was meant for.
/// 3. Works out what happened since the last start.
pub fn prepare_launch(
    state_path: &Path,
    loc: &DataLocations,
    current: &Version,
    now: i64,
) -> Launch {
    let (mut state, load_warning) = UpdateState::load(state_path);
    let mut warnings: Vec<String> = load_warning.into_iter().collect();
    let mut restored = None;

    if let Some(request) = state.restore_due(current).cloned() {
        match snapshot::find(loc, &request.snapshot).and_then(|s| snapshot::restore(loc, &s)) {
            Ok(done) => restored = Some(done),
            Err(e) => warnings.push(format!(
                "Your data could not be restored from snapshot {} ({e}); the current data was left as it is.",
                request.snapshot
            )),
        }
        // Whatever happened, do not try again on every start.
        state.clear_restore();
    }

    let outcome = state.begin_launch(current, now);
    let persistent = match state.save(state_path) {
        Ok(()) => true,
        Err(e) => {
            warnings.push(format!("Update settings could not be saved ({e})."));
            false
        }
    };
    Launch {
        state,
        outcome,
        restored,
        warnings,
        persistent,
    }
}

/// Everything that must be true before an installer may be started.
/// Returns the id of the snapshot taken (`None` on a fresh install with no
/// data). Any error means: do not install.
pub fn prepare_update(
    state_path: &Path,
    loc: &DataLocations,
    state: &mut UpdateState,
    from: &Version,
    to: &Version,
    now: i64,
) -> Result<Option<String>, String> {
    let snap = snapshot::create(loc, &from.to_string(), &to.to_string(), "before update").map_err(
        |e| format!("Your data could not be backed up, so the update was not started: {e}"),
    )?;
    let id = snap.map(|s| s.manifest.id);
    state.begin_update(from, to, id.clone(), now);
    state
        .save(state_path)
        .map_err(|e| format!("The update could not be recorded, so it was not started: {e}"))?;
    Ok(id)
}

/// The snapshot a rollback to `target` would restore: the newest one that was
/// taken while `target` was the running version.
pub fn rollback_snapshot(loc: &DataLocations, target: &Version) -> Option<Snapshot> {
    let wanted = target.to_string();
    snapshot::list(loc)
        .into_iter()
        .find(|s| s.manifest.from_version == wanted)
}

/// Prepares going back to `target`: keeps the current data in a snapshot of
/// its own, and asks the first start of `target` to put the older data back.
pub fn prepare_rollback(
    state_path: &Path,
    loc: &DataLocations,
    state: &mut UpdateState,
    from: &Version,
    target: &Version,
    now: i64,
) -> Result<String, String> {
    let older = rollback_snapshot(loc, target).ok_or_else(|| {
        format!("There is no saved data from version {target}, so going back is not possible.")
    })?;
    snapshot::create(
        loc,
        &from.to_string(),
        &target.to_string(),
        "before rollback",
    )
    .map_err(|e: SnapshotError| {
        format!("Your current data could not be backed up, so nothing was changed: {e}")
    })?;
    let id = older.manifest.id;
    state.begin_rollback(from, target, id.clone(), now);
    state
        .save(state_path)
        .map_err(|e| format!("The rollback could not be recorded, so it was not started: {e}"))?;
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    struct World {
        tmp: tempfile::TempDir,
        loc: DataLocations,
    }

    impl World {
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let loc = DataLocations {
                data_dir: tmp.path().join("data"),
                config_dir: tmp.path().join("config"),
            };
            std::fs::create_dir_all(&loc.data_dir).unwrap();
            std::fs::create_dir_all(&loc.config_dir).unwrap();
            World { tmp, loc }
        }
        fn state_path(&self) -> std::path::PathBuf {
            self.loc.config_dir.join(crate::state::STATE_FILE)
        }
        fn db(&self) -> std::path::PathBuf {
            self.loc.data_dir.join(snapshot::DB_FILE)
        }
        /// What a build of a given schema version writes.
        fn write_db(&self, schema: u32, value: &str) {
            let c = Connection::open(self.db()).unwrap();
            c.execute_batch("CREATE TABLE IF NOT EXISTS settings (v TEXT); DELETE FROM settings")
                .unwrap();
            c.execute("INSERT INTO settings VALUES (?1)", [value])
                .unwrap();
            c.pragma_update(None, "user_version", schema).unwrap();
        }
        fn value(&self) -> String {
            Connection::open(self.db())
                .unwrap()
                .query_row("SELECT v FROM settings", [], |r| r.get(0))
                .unwrap()
        }
    }

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    /// First install, upgrade with a schema change, healthy confirmation.
    #[test]
    fn upgrade_snapshots_first_and_confirms_after_a_healthy_run() {
        let w = World::new();
        let sp = w.state_path();

        // Fresh install: nothing to snapshot, nothing special at launch.
        let launch = prepare_launch(&sp, &w.loc, &v("0.1.0"), 1);
        assert_eq!(launch.outcome, LaunchOutcome::Normal);
        assert!(launch.persistent && launch.warnings.is_empty());
        let mut state = launch.state;
        w.write_db(1, "settings of 0.1.0");
        state.confirm_healthy(&v("0.1.0"), 2);
        state.save(&sp).unwrap();

        // The user updates: snapshot, record, (installer would run here).
        let id = prepare_update(&sp, &w.loc, &mut state, &v("0.1.0"), &v("0.2.0"), 3)
            .unwrap()
            .expect("data existed");
        assert!(snapshot::find(&w.loc, &id).is_ok());

        // 0.2.0 starts, migrates, runs healthily.
        w.write_db(2, "settings of 0.2.0");
        let launch = prepare_launch(&sp, &w.loc, &v("0.2.0"), 4);
        assert_eq!(
            launch.outcome,
            LaunchOutcome::UpdatedFrom {
                from: "0.1.0".into()
            }
        );
        let mut state = launch.state;
        state.confirm_healthy(&v("0.2.0"), 5);
        state.save(&sp).unwrap();
        assert_eq!(
            prepare_launch(&sp, &w.loc, &v("0.2.0"), 6).outcome,
            LaunchOutcome::Normal
        );
    }

    #[test]
    fn rollback_returns_the_old_data_and_keeps_the_new() {
        let w = World::new();
        let sp = w.state_path();
        w.write_db(1, "old data");
        let mut state = UpdateState::default();
        state.confirm_healthy(&v("0.1.0"), 1);
        prepare_update(&sp, &w.loc, &mut state, &v("0.1.0"), &v("0.2.0"), 2).unwrap();
        w.write_db(2, "new data written by 0.2.0");
        state.confirm_healthy(&v("0.2.0"), 3);
        state.save(&sp).unwrap();

        // The user rolls back from inside 0.2.0.
        prepare_rollback(&sp, &w.loc, &mut state, &v("0.2.0"), &v("0.1.0"), 4).unwrap();
        assert_eq!(
            w.value(),
            "new data written by 0.2.0",
            "nothing is touched before the restart"
        );

        // 0.1.0 starts: restores before anything opens the database.
        let launch = prepare_launch(&sp, &w.loc, &v("0.1.0"), 5);
        assert!(launch.restored.is_some());
        assert_eq!(w.value(), "old data");
        assert_eq!(
            launch.outcome,
            LaunchOutcome::Downgraded {
                from: "0.2.0".into()
            }
        );
        assert!(launch.state.restore.is_none());

        // The data written by 0.2.0 is still available as a snapshot.
        let newest = snapshot::list(&w.loc).into_iter().next().unwrap();
        assert_eq!(
            newest.manifest.to_version, "0.1.0",
            "the 'before rollback' snapshot"
        );
        assert_eq!(newest.manifest.db_schema_version, Some(2));

        // The request does not repeat.
        assert!(prepare_launch(&sp, &w.loc, &v("0.1.0"), 6)
            .restored
            .is_none());
    }

    #[test]
    fn a_restore_request_is_ignored_by_the_wrong_build() {
        let w = World::new();
        let sp = w.state_path();
        w.write_db(1, "old");
        let mut state = UpdateState::default();
        prepare_update(&sp, &w.loc, &mut state, &v("0.1.0"), &v("0.2.0"), 1).unwrap();
        w.write_db(2, "new");
        prepare_rollback(&sp, &w.loc, &mut state, &v("0.2.0"), &v("0.1.0"), 2).unwrap();

        // The rollback installer failed and 0.2.0 starts again.
        let launch = prepare_launch(&sp, &w.loc, &v("0.2.0"), 3);
        assert!(launch.restored.is_none());
        assert_eq!(w.value(), "new");
        assert!(
            launch.state.restore.is_some(),
            "still waiting for the right build"
        );
    }

    #[test]
    fn rollback_needs_a_matching_snapshot() {
        let w = World::new();
        let sp = w.state_path();
        w.write_db(1, "x");
        let mut state = UpdateState::default();
        let err =
            prepare_rollback(&sp, &w.loc, &mut state, &v("0.2.0"), &v("0.0.9"), 1).unwrap_err();
        assert!(err.contains("no saved data"), "{err}");
        assert!(state.restore.is_none());
    }

    #[test]
    fn a_missing_snapshot_at_restore_time_warns_and_does_not_loop() {
        let w = World::new();
        let sp = w.state_path();
        w.write_db(1, "old");
        let mut state = UpdateState::default();
        prepare_update(&sp, &w.loc, &mut state, &v("0.1.0"), &v("0.2.0"), 1).unwrap();
        prepare_rollback(&sp, &w.loc, &mut state, &v("0.2.0"), &v("0.1.0"), 2).unwrap();
        std::fs::remove_dir_all(w.loc.data_dir.join(snapshot::BACKUP_DIR)).unwrap();
        w.write_db(1, "still here");

        let launch = prepare_launch(&sp, &w.loc, &v("0.1.0"), 3);
        assert!(launch.restored.is_none());
        assert!(launch.warnings[0].contains("could not be restored"));
        assert_eq!(w.value(), "still here");
        assert!(launch.state.restore.is_none());
    }

    #[test]
    fn a_failed_backup_prevents_the_update() {
        let w = World::new();
        let sp = w.state_path();
        std::fs::write(w.db(), b"not a database").unwrap();
        let mut state = UpdateState::default();
        let err = prepare_update(&sp, &w.loc, &mut state, &v("0.1.0"), &v("0.2.0"), 1).unwrap_err();
        assert!(err.contains("not started"), "{err}");
        assert!(state.pending.is_none());
        assert!(!sp.exists(), "nothing was recorded");
    }

    #[test]
    fn an_unwritable_state_prevents_the_update() {
        let w = World::new();
        w.write_db(1, "x");
        // The state "file" is a directory, so saving fails.
        let sp = w.loc.config_dir.join("update-state.json");
        std::fs::create_dir(&sp).unwrap();
        let mut state = UpdateState::default();
        let err = prepare_update(&sp, &w.loc, &mut state, &v("0.1.0"), &v("0.2.0"), 1).unwrap_err();
        assert!(err.contains("not started"), "{err}");
    }

    #[test]
    fn a_damaged_state_file_does_not_stop_the_app() {
        let w = World::new();
        let sp = w.state_path();
        std::fs::write(&sp, "\0\0garbage").unwrap();
        let launch = prepare_launch(&sp, &w.loc, &v("0.1.0"), 1);
        assert_eq!(launch.outcome, LaunchOutcome::Normal);
        assert!(launch.warnings[0].contains("damaged"));
        assert!(launch.persistent);
        let _ = &w.tmp;
    }
}
