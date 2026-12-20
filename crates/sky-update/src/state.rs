//! The persistent update state and what to conclude from it at launch.
//!
//! Stored as `update-state.json` in the config directory. It remembers the
//! user's channel and whether automatic checks are allowed, and bridges the
//! restart that an update causes: before installing, the shell records the
//! old and new versions and the snapshot it took; the next launch compares
//! what is running now with that record.

use std::io;
use std::path::Path;

use semver::Version;
use serde::{Deserialize, Serialize};

use crate::channel::Channel;

pub const STATE_FILE: &str = "update-state.json";
const FORMAT: u32 = 1;
/// Launches of a new version that never reached "healthy" before Sky reports
/// a probable crash loop.
pub const MAX_UNCONFIRMED_LAUNCHES: u32 = 3;
const MAX_HISTORY: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pending {
    pub from: String,
    pub to: String,
    /// Id of the snapshot taken before installing (absent on a fresh install).
    pub snapshot: Option<String>,
    pub started_at: i64,
    /// Launches of `to` that did not (yet) reach the healthy state.
    pub launches: u32,
}

/// A request, made by the old build, for the *next* start of an older build
/// to put a snapshot back before it opens its data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreRequest {
    pub snapshot: String,
    /// Only the build with exactly this version may act on the request.
    pub for_version: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HistoryKind {
    Updated,
    RolledBack,
    NotApplied,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub at: i64,
    pub kind: HistoryKind,
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UpdateState {
    pub format: u32,
    pub channel: Channel,
    /// Automatic checks are opt-in: a check contacts the update host.
    pub auto_check: bool,
    /// Newest version that ran healthily.
    pub last_good_version: Option<String>,
    pub pending: Option<Pending>,
    pub restore: Option<RestoreRequest>,
    pub last_check_at: Option<i64>,
    pub history: Vec<HistoryEntry>,
}

impl Default for UpdateState {
    fn default() -> Self {
        Self {
            format: FORMAT,
            channel: Channel::Stable,
            auto_check: false,
            last_good_version: None,
            pending: None,
            restore: None,
            last_check_at: None,
            history: Vec::new(),
        }
    }
}

/// What the launch check found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum LaunchOutcome {
    Normal,
    /// First start after an update: a good moment to say what changed.
    UpdatedFrom {
        from: String,
    },
    /// An update was started but this is still the old version.
    UpdateNotApplied {
        target: String,
    },
    /// A version older than the last healthy one is running. Data written by
    /// the newer version may be read-only for this one.
    Downgraded {
        from: String,
    },
    /// The new version was started several times and never became healthy.
    CrashLoop {
        from: String,
        to: String,
        launches: u32,
    },
}

impl UpdateState {
    /// Reads the state. A missing file is normal; an unreadable or unparsable
    /// one is moved aside and replaced by defaults, with a warning.
    pub fn load(path: &Path) -> (Self, Option<String>) {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return (Self::default(), None),
            Err(e) => {
                return (
                    Self::default(),
                    Some(format!(
                        "Update settings could not be read ({e}); defaults are used."
                    )),
                )
            }
        };
        match serde_json::from_str::<Self>(&text) {
            Ok(state) if state.format <= FORMAT => (state, None),
            Ok(state) => (
                // Written by a newer Sky: keep what is understood, never
                // rewrite it destructively (the format check is in `save`).
                state,
                Some("Update settings were written by a newer Sky and are read-only.".into()),
            ),
            Err(e) => {
                let aside = path.with_extension("json.invalid");
                let moved = std::fs::rename(path, &aside).is_ok();
                (
                    Self::default(),
                    Some(format!(
                        "Update settings were damaged ({e}); {} and defaults are used.",
                        if moved {
                            format!("the file was moved to {}", aside.display())
                        } else {
                            "the file was left in place".into()
                        }
                    )),
                )
            }
        }
    }

    /// Writes the state atomically (temporary file, then rename).
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if self.format > FORMAT {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the update state belongs to a newer Sky",
            ));
        }
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        let text = serde_json::to_string_pretty(self).map_err(io::Error::other)?;
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, path)
    }

    fn push_history(&mut self, entry: HistoryEntry) {
        self.history.push(entry);
        let excess = self.history.len().saturating_sub(MAX_HISTORY);
        self.history.drain(..excess);
    }

    /// Call once per start, before anything depends on the outcome.
    pub fn begin_launch(&mut self, current: &Version, now: i64) -> LaunchOutcome {
        let running = current.to_string();
        if let Some(p) = self.pending.as_mut() {
            if p.to == running {
                p.launches += 1;
                return if p.launches > MAX_UNCONFIRMED_LAUNCHES {
                    LaunchOutcome::CrashLoop {
                        from: p.from.clone(),
                        to: p.to.clone(),
                        launches: p.launches,
                    }
                } else {
                    LaunchOutcome::UpdatedFrom {
                        from: p.from.clone(),
                    }
                };
            }
            // Still (or again) another version: the update did not happen, or
            // a rollback completed. Either way the record is spent.
            let p = self.pending.take().expect("checked above");
            self.push_history(HistoryEntry {
                at: now,
                kind: HistoryKind::NotApplied,
                from: p.from,
                to: p.to.clone(),
            });
            return LaunchOutcome::UpdateNotApplied { target: p.to };
        }
        match self
            .last_good_version
            .as_deref()
            .and_then(|v| Version::parse(v).ok())
        {
            Some(good) if &good > current => LaunchOutcome::Downgraded {
                from: good.to_string(),
            },
            _ => LaunchOutcome::Normal,
        }
    }

    /// Call when this run has proven itself (it kept running for a while).
    pub fn confirm_healthy(&mut self, current: &Version, now: i64) {
        let running = current.to_string();
        if self.pending.as_ref().is_some_and(|p| p.to == running) {
            let p = self.pending.take().expect("checked above");
            self.push_history(HistoryEntry {
                at: now,
                kind: HistoryKind::Updated,
                from: p.from,
                to: p.to,
            });
        }
        self.last_good_version = Some(running);
    }

    /// Records that an update is about to be installed.
    pub fn begin_update(
        &mut self,
        from: &Version,
        to: &Version,
        snapshot: Option<String>,
        now: i64,
    ) {
        self.pending = Some(Pending {
            from: from.to_string(),
            to: to.to_string(),
            snapshot,
            started_at: now,
            launches: 0,
        });
    }

    /// Records that an older version is about to be installed and that its
    /// first start must put `snapshot` back.
    pub fn begin_rollback(&mut self, from: &Version, to: &Version, snapshot: String, now: i64) {
        self.pending = None;
        self.restore = Some(RestoreRequest {
            snapshot,
            for_version: to.to_string(),
        });
        self.push_history(HistoryEntry {
            at: now,
            kind: HistoryKind::RolledBack,
            from: from.to_string(),
            to: to.to_string(),
        });
    }

    /// The restore this build must perform before opening its data, if any.
    pub fn restore_due(&self, current: &Version) -> Option<&RestoreRequest> {
        self.restore
            .as_ref()
            .filter(|r| r.for_version == current.to_string())
    }

    /// Drops the restore request (call after attempting it, successful or not,
    /// so a failure cannot repeat on every start).
    pub fn clear_restore(&mut self) {
        self.restore = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    #[test]
    fn defaults_are_conservative() {
        let s = UpdateState::default();
        assert_eq!(s.channel, Channel::Stable);
        assert!(!s.auto_check, "automatic checks must be opt-in");
        assert!(s.pending.is_none() && s.restore.is_none());
    }

    #[test]
    fn a_healthy_update_clears_the_pending_record() {
        let mut s = UpdateState::default();
        s.confirm_healthy(&v("0.1.0"), 1);
        s.begin_update(&v("0.1.0"), &v("0.2.0"), Some("snap".into()), 2);

        // Next start is the new version.
        assert_eq!(
            s.begin_launch(&v("0.2.0"), 3),
            LaunchOutcome::UpdatedFrom {
                from: "0.1.0".into()
            }
        );
        assert_eq!(s.pending.as_ref().unwrap().launches, 1);
        s.confirm_healthy(&v("0.2.0"), 4);
        assert!(s.pending.is_none());
        assert_eq!(s.last_good_version.as_deref(), Some("0.2.0"));
        assert_eq!(s.history.last().unwrap().kind, HistoryKind::Updated);
        assert_eq!(s.begin_launch(&v("0.2.0"), 5), LaunchOutcome::Normal);
    }

    #[test]
    fn a_new_version_that_never_gets_healthy_is_flagged_after_three_tries() {
        let mut s = UpdateState::default();
        s.begin_update(&v("0.1.0"), &v("0.2.0"), None, 1);
        for _ in 0..MAX_UNCONFIRMED_LAUNCHES {
            assert!(matches!(
                s.begin_launch(&v("0.2.0"), 2),
                LaunchOutcome::UpdatedFrom { .. }
            ));
        }
        assert_eq!(
            s.begin_launch(&v("0.2.0"), 3),
            LaunchOutcome::CrashLoop {
                from: "0.1.0".into(),
                to: "0.2.0".into(),
                launches: 4
            }
        );
    }

    #[test]
    fn an_update_that_did_not_install_is_reported_once() {
        let mut s = UpdateState::default();
        s.begin_update(&v("0.1.0"), &v("0.2.0"), None, 1);
        assert_eq!(
            s.begin_launch(&v("0.1.0"), 2),
            LaunchOutcome::UpdateNotApplied {
                target: "0.2.0".into()
            }
        );
        assert!(s.pending.is_none());
        assert_eq!(s.begin_launch(&v("0.1.0"), 3), LaunchOutcome::Normal);
        assert_eq!(s.history.last().unwrap().kind, HistoryKind::NotApplied);
    }

    #[test]
    fn running_an_older_version_than_the_last_healthy_one_is_a_downgrade() {
        let mut s = UpdateState::default();
        s.confirm_healthy(&v("0.3.0"), 1);
        assert_eq!(
            s.begin_launch(&v("0.2.0"), 2),
            LaunchOutcome::Downgraded {
                from: "0.3.0".into()
            }
        );
        // Pre-release ordering counts: stable 0.3.0 is newer than 0.3.0-beta.2.
        assert_eq!(
            s.begin_launch(&v("0.3.0-beta.2"), 3),
            LaunchOutcome::Downgraded {
                from: "0.3.0".into()
            }
        );
        assert_eq!(s.begin_launch(&v("0.3.0"), 4), LaunchOutcome::Normal);
        assert_eq!(s.begin_launch(&v("0.4.0"), 5), LaunchOutcome::Normal);
    }

    #[test]
    fn a_rollback_restore_is_due_only_for_the_target_version_and_only_once() {
        let mut s = UpdateState::default();
        s.confirm_healthy(&v("0.2.0"), 1);
        s.begin_rollback(&v("0.2.0"), &v("0.1.0"), "snap-1".into(), 2);
        assert!(s.pending.is_none());
        assert_eq!(s.history.last().unwrap().kind, HistoryKind::RolledBack);

        assert!(
            s.restore_due(&v("0.2.0")).is_none(),
            "wrong build must not act"
        );
        assert!(s.restore_due(&v("0.1.5")).is_none());
        assert_eq!(s.restore_due(&v("0.1.0")).unwrap().snapshot, "snap-1");
        s.clear_restore();
        assert!(s.restore_due(&v("0.1.0")).is_none());
    }

    #[test]
    fn history_is_bounded() {
        let mut s = UpdateState::default();
        for i in 0..50 {
            s.begin_update(&v("0.1.0"), &v("0.2.0"), None, i);
            s.begin_launch(&v("0.1.0"), i);
        }
        assert_eq!(s.history.len(), MAX_HISTORY);
    }

    #[test]
    fn save_and_load_round_trip_and_survive_a_missing_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join(STATE_FILE);
        let (fresh, warning) = UpdateState::load(&path);
        assert_eq!(fresh, UpdateState::default());
        assert!(warning.is_none());

        let mut s = UpdateState {
            channel: Channel::Beta,
            auto_check: true,
            ..UpdateState::default()
        };
        s.begin_update(&v("0.1.0"), &v("0.2.0-beta.1"), Some("x".into()), 9);
        s.save(&path).unwrap();
        let (loaded, warning) = UpdateState::load(&path);
        assert!(warning.is_none());
        assert_eq!(loaded, s);
        assert!(!path.with_extension("json.tmp").exists());
    }

    #[test]
    fn a_damaged_file_is_moved_aside_and_defaults_apply() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(STATE_FILE);
        std::fs::write(&path, "{ not json").unwrap();
        let (s, warning) = UpdateState::load(&path);
        assert_eq!(s, UpdateState::default());
        assert!(warning.unwrap().contains("damaged"));
        assert!(!path.exists());
        assert_eq!(
            std::fs::read_to_string(dir.path().join("update-state.json.invalid")).unwrap(),
            "{ not json"
        );
    }

    #[test]
    fn unknown_fields_and_missing_fields_are_tolerated() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(STATE_FILE);
        std::fs::write(&path, r#"{"channel":"nightly","somethingNew":42}"#).unwrap();
        let (s, warning) = UpdateState::load(&path);
        assert!(warning.is_none());
        assert_eq!(s.channel, Channel::Nightly);
        assert!(!s.auto_check);
    }

    #[test]
    fn a_state_from_a_newer_sky_is_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(STATE_FILE);
        std::fs::write(&path, r#"{"format":99,"channel":"beta"}"#).unwrap();
        let (s, warning) = UpdateState::load(&path);
        assert!(warning.is_some());
        assert_eq!(s.channel, Channel::Beta);
        assert!(s.save(&path).is_err());
        assert!(std::fs::read_to_string(&path).unwrap().contains("99"));
    }
}
