//! Memory in the app: opens the engine on first use, answers the settings
//! page and adds what is remembered to chat requests.
//!
//! The rules that matter live below the WebView:
//! - Memory is off until the user turns it on; the engine refuses otherwise.
//! - A request that leaves this computer gets no memories unless the user
//!   allowed that separately ([`leaves_this_computer`]).
//! - Memory text enters a prompt only inside the untrusted-content frame of
//!   `sky-permissions`, and before the redaction step for hosted providers.
//! - Nothing is written to disk before the user opens the page and turns
//!   memory on.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sky_memory::{
    AddOutcome, ConfigPatch, ContextRequest, ExportOptions, ForgetOptions, ListFilter, Memory,
    MemoryEngine, MemoryError, MemoryKind, MemoryPatch, NewMemory, Origin, Resolution, SearchQuery,
    SensitiveKind,
};
use sky_providers::{ChatEvent, ChatRequest, ProviderKind, Role};

use crate::error::AppError;

/// Folder below the data folder with `memory.db`, `documents.db` and the
/// memory backups.
pub const FOLDER: &str = "memory";
const DATABASES: [&str; 2] = ["memory.db", "documents.db"];

/// Most tokens memories may take in one request.
pub const MAX_CONTEXT_TOKENS: u32 = 800;
/// Below this there is no room for a useful block (its frame alone needs
/// about 100).
const MIN_CONTEXT_TOKENS: u32 = 200;
/// What the frame around the memories costs.
const FRAME_TOKENS: u32 = 120;
/// Only this much of the newest message is used to look for memories.
const MAX_QUERY_CHARS: usize = 2_000;
const MAX_PAGE: usize = 100;
const MAINTENANCE_EVERY: Duration = Duration::from_secs(6 * 60 * 60);

type R<T> = Result<T, AppError>;

fn app_error(e: MemoryError) -> AppError {
    match e {
        MemoryError::NotFound(_) => AppError::NotFound("this memory no longer exists".into()),
        e @ MemoryError::ReadOnly(_) => AppError::StoreReadOnly(e.to_string()),
        e @ (MemoryError::Database(_) | MemoryError::Io(_)) => AppError::Io(e.to_string()),
        e => AppError::InvalidRequest(e.to_string()),
    }
}

/// State of memory for the settings page.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Overview {
    pub enabled: bool,
    /// Memories may be sent to services outside this computer.
    pub allow_remote: bool,
    pub total: u64,
    pub conflicts: u64,
    pub backups: usize,
    /// Why memories are not kept after Sky closes or cannot be changed.
    pub problem: Option<String>,
    /// What went wrong while opening the database (for example that a backup
    /// was restored).
    pub notices: Vec<String>,
}

/// One memory for the list.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub id: String,
    pub kind: MemoryKind,
    pub title: String,
    pub content: String,
    pub origin: Origin,
    /// Always part of the context, whatever the message is about.
    pub pinned: bool,
    pub created_at: i64,
    pub updated_at: i64,
    pub use_count: u32,
    pub expires_at: Option<i64>,
}

impl From<Memory> for Entry {
    fn from(m: Memory) -> Self {
        Self {
            id: m.uid,
            kind: m.kind,
            title: m.title,
            content: m.content,
            origin: m.origin,
            pinned: m.pinned,
            created_at: m.created_at,
            updated_at: m.updated_at,
            use_count: m.access_count,
            expires_at: m.expires_at,
        }
    }
}

/// Two memories that seem to contradict each other.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConflictEntry {
    pub id: i64,
    pub first: Entry,
    pub second: Entry,
}

/// Result of adding or editing a memory.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", tag = "result")]
pub enum SaveResult {
    Saved {
        entry: Entry,
    },
    /// Nothing was stored: the same thing is already remembered.
    Duplicate {
        entry: Entry,
    },
    /// Nothing was stored: the text looks like it contains secrets. The
    /// caller asks the user and repeats the call with `confirm_sensitive`.
    Sensitive {
        kinds: Vec<SensitiveKind>,
    },
}

/// Changes to one memory.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct EntryPatch {
    pub content: Option<String>,
    pub pinned: Option<bool>,
    pub confirm_sensitive: bool,
}

/// What "delete everything" removed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteAllReport {
    pub deleted: u64,
    /// Backups and set-aside copies that were deleted.
    pub copies_deleted: usize,
    /// Set when a copy could not be deleted: memories may remain there.
    pub residue: Option<String>,
}

#[derive(Default)]
struct Slot {
    engine: Option<Arc<MemoryEngine>>,
    notices: Vec<String>,
    last_maintenance: Option<Instant>,
}

/// The memory engine of the app. Cheap until the engine is needed.
pub struct MemoryState {
    dir: Option<PathBuf>,
    slot: Mutex<Slot>,
}

impl MemoryState {
    /// `data_dir` is where `sky.db` lives; `None` keeps memories in RAM.
    pub fn new(data_dir: Option<&Path>) -> Self {
        Self {
            dir: data_dir.map(|d| d.join(FOLDER)),
            slot: Mutex::new(Slot::default()),
        }
    }

    fn slot(&self) -> MutexGuard<'_, Slot> {
        self.slot.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The engine, opened (and its files created) if needed.
    fn engine(&self) -> Arc<MemoryEngine> {
        let mut slot = self.slot();
        if let Some(engine) = &slot.engine {
            return engine.clone();
        }
        let opened = match &self.dir {
            Some(dir) => MemoryEngine::open(dir),
            None => MemoryEngine::open_in_memory(),
        };
        for w in &opened.warnings {
            tracing::warn!("{w}");
        }
        let engine = Arc::new(opened.engine);
        slot.notices = opened.warnings;
        slot.last_maintenance = Some(Instant::now());
        slot.engine = Some(engine.clone());
        engine
    }

    /// The engine if memory was ever used; never creates files.
    fn existing(&self) -> Option<Arc<MemoryEngine>> {
        if let Some(engine) = &self.slot().engine {
            return Some(engine.clone());
        }
        let on_disk = self
            .dir
            .as_ref()
            .is_some_and(|d| d.join(DATABASES[0]).is_file());
        on_disk.then(|| self.engine())
    }

    pub fn overview(&self) -> R<Overview> {
        let Some(engine) = self.existing() else {
            return Ok(Overview {
                enabled: false,
                allow_remote: false,
                total: 0,
                conflicts: 0,
                backups: 0,
                problem: None,
                notices: Vec::new(),
            });
        };
        let config = engine.config();
        let stats = engine.stats().map_err(app_error)?;
        let problem = match engine.read_only_reason() {
            Some(reason) => Some(reason.to_owned()),
            None if engine.is_volatile() => {
                Some("the memory file cannot be used, so memories are lost when Sky closes".into())
            }
            None => None,
        };
        Ok(Overview {
            enabled: config.enabled,
            allow_remote: config.allow_remote,
            total: stats.total,
            conflicts: stats.open_conflicts,
            backups: engine.list_backups().map_err(app_error)?.len(),
            problem,
            notices: self.slot().notices.clone(),
        })
    }

    pub fn configure(&self, enabled: Option<bool>, allow_remote: Option<bool>) -> R<Overview> {
        self.engine()
            .update_config(ConfigPatch {
                enabled,
                allow_remote,
                ..ConfigPatch::default()
            })
            .map_err(app_error)?;
        self.overview()
    }

    /// Newest first, or the best matches when `query` has text.
    pub fn list(&self, query: &str, offset: usize, limit: usize) -> R<Vec<Entry>> {
        let Some(engine) = self.existing() else {
            return Ok(Vec::new());
        };
        let limit = limit.clamp(1, MAX_PAGE);
        let found = if query.trim().is_empty() {
            engine.list(&ListFilter {
                offset,
                limit,
                ..ListFilter::default()
            })
        } else {
            engine
                .search(&SearchQuery {
                    limit,
                    ..SearchQuery::new(query)
                })
                .map(|hits| hits.into_iter().map(|h| h.memory).collect())
        };
        Ok(found
            .map_err(app_error)?
            .into_iter()
            .map(Entry::from)
            .collect())
    }

    /// Stores something the user typed. A preference is pinned: it should
    /// apply whatever the next message is about.
    pub fn add(&self, kind: MemoryKind, content: String, confirm_sensitive: bool) -> R<SaveResult> {
        let result = self.engine().add(NewMemory {
            kind,
            content,
            origin: Origin::User,
            pinned: kind == MemoryKind::Preference,
            confirm_sensitive,
            ..NewMemory::default()
        });
        match result {
            Ok(AddOutcome::Created { memory, .. }) => Ok(SaveResult::Saved {
                entry: (*memory).into(),
            }),
            Ok(AddOutcome::Duplicate { existing, .. }) => Ok(SaveResult::Duplicate {
                entry: (*existing).into(),
            }),
            Err(MemoryError::Sensitive(kinds)) => Ok(SaveResult::Sensitive { kinds }),
            Err(e) => Err(app_error(e)),
        }
    }

    pub fn update(&self, id: &str, patch: EntryPatch) -> R<SaveResult> {
        let result = self.engine().update(
            id,
            MemoryPatch {
                content: patch.content,
                pinned: patch.pinned,
                confirm_sensitive: patch.confirm_sensitive,
                ..MemoryPatch::default()
            },
        );
        match result {
            Ok(memory) => Ok(SaveResult::Saved {
                entry: memory.into(),
            }),
            Err(MemoryError::Sensitive(kinds)) => Ok(SaveResult::Sensitive { kinds }),
            Err(e) => Err(app_error(e)),
        }
    }

    pub fn delete(&self, id: &str) -> R<()> {
        self.engine().delete(id).map_err(app_error)
    }

    pub fn conflicts(&self) -> R<Vec<ConflictEntry>> {
        let Some(engine) = self.existing() else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        for c in engine.conflicts().map_err(app_error)? {
            // Either side may have been deleted since the list was read.
            if let (Ok(first), Ok(second)) = (engine.get(&c.first), engine.get(&c.second)) {
                out.push(ConflictEntry {
                    id: c.id,
                    first: first.into(),
                    second: second.into(),
                });
            }
        }
        Ok(out)
    }

    pub fn resolve_conflict(&self, id: i64, resolution: Resolution) -> R<()> {
        self.engine()
            .resolve_conflict(id, resolution)
            .map_err(app_error)
    }

    /// Deletes every memory, the backups and any copy of the databases Sky
    /// made next to them. The switches stay as they are.
    pub fn delete_all(&self) -> R<DeleteAllReport> {
        let Some(engine) = self.existing() else {
            return Ok(DeleteAllReport {
                deleted: 0,
                copies_deleted: 0,
                residue: None,
            });
        };
        let deleted = engine.stats().map_err(app_error)?.total;
        let before = engine.list_backups().map_err(app_error)?.len();
        engine
            .forget_all(&ForgetOptions::default())
            .map_err(app_error)?;
        let left = engine.list_backups().map_err(app_error)?.len();
        let mut copies_deleted = before - left.min(before);
        let mut problems = Vec::new();
        if left > 0 {
            problems.push(format!("{left} memory backups"));
        }
        if let Some(dir) = &self.dir {
            for name in DATABASES {
                match sky_store::purge_database_copies(&dir.join(name)) {
                    Ok(n) => copies_deleted += n,
                    Err(e) => problems.push(format!("copies of {name}: {e}")),
                }
            }
        }
        let residue = (!problems.is_empty()).then(|| problems.join("; "));
        if let Some(residue) = &residue {
            tracing::warn!(problems = %residue, "deleting all memories left copies behind");
        }
        Ok(DeleteAllReport {
            deleted,
            copies_deleted,
            residue,
        })
    }

    /// Every memory that is kept on disk, as a `sky-memory-export` file.
    pub fn export(&self) -> R<String> {
        let mut out = Vec::new();
        self.engine()
            .export_to_writer(&mut out, &ExportOptions::default())
            .map_err(app_error)?;
        String::from_utf8(out).map_err(|e| AppError::Io(e.to_string()))
    }

    /// Puts what Sky remembers about the newest message in front of it.
    ///
    /// `budget` is the room the caller has left, in tokens. `leaves` says
    /// whether the request leaves this computer. Never fails: a chat must
    /// work without memory. Returns how many memories were added.
    pub fn recall(&self, request: &mut ChatRequest, budget: u32, leaves: bool) -> usize {
        if budget < MIN_CONTEXT_TOKENS {
            return 0;
        }
        let Some(newest) = request
            .messages
            .iter_mut()
            .rev()
            .find(|m| m.role == Role::User)
        else {
            return 0;
        };
        let Some(engine) = self.existing() else {
            return 0;
        };
        self.maintain(&engine);
        let result = engine.build_context(&ContextRequest {
            query: newest.content.chars().take(MAX_QUERY_CHARS).collect(),
            token_budget: (budget.min(MAX_CONTEXT_TOKENS) - FRAME_TOKENS) as usize,
            remote: leaves,
            ..ContextRequest::default()
        });
        match result {
            Ok(block) if block.items.is_empty() => 0,
            Ok(block) => {
                newest.content = format!("{}\n\n{}", block.text, newest.content);
                block.items.len()
            }
            // Off, or not allowed for this destination: the normal case.
            Err(MemoryError::Disabled | MemoryError::RemoteNotAllowed) => 0,
            Err(e) => {
                tracing::warn!("memories could not be read for a chat: {e}");
                0
            }
        }
    }

    /// Expiry and the automatic backup, at most every few hours.
    fn maintain(&self, engine: &MemoryEngine) {
        {
            let mut slot = self.slot();
            if slot
                .last_maintenance
                .is_some_and(|t| t.elapsed() < MAINTENANCE_EVERY)
            {
                return;
            }
            slot.last_maintenance = Some(Instant::now());
        }
        if let Err(e) = engine.maintenance() {
            tracing::warn!("memory maintenance failed: {e}");
        }
    }
}

/// The event that tells the window how many memories a reply was given.
pub fn used_event(count: usize) -> Option<ChatEvent> {
    (count > 0).then(|| ChatEvent::MemoryUsed {
        count: u32::try_from(count).unwrap_or(u32::MAX),
    })
}

/// Whether a request to this provider and model leaves the computer. A local
/// Ollama also offers models that run on its operator's servers; their names
/// end in `-cloud` or `:cloud`.
pub fn leaves_this_computer(kind: ProviderKind, model: &str) -> bool {
    let model = model.trim().to_ascii_lowercase();
    kind == ProviderKind::Remote || model.ends_with("-cloud") || model.ends_with(":cloud")
}

#[cfg(test)]
mod tests {
    use super::*;
    use sky_providers::ChatMessage;

    fn on(dir: &Path) -> MemoryState {
        let m = MemoryState::new(Some(dir));
        m.configure(Some(true), None).unwrap();
        m
    }

    fn saved(r: SaveResult) -> Entry {
        match r {
            SaveResult::Saved { entry } => entry,
            other => panic!("not saved: {other:?}"),
        }
    }

    fn request(text: &str) -> ChatRequest {
        ChatRequest {
            model: "llama3".into(),
            messages: vec![
                ChatMessage::new(Role::System, "Be brief."),
                ChatMessage::new(Role::User, "Earlier question"),
                ChatMessage::new(Role::Assistant, "Earlier answer"),
                ChatMessage::new(Role::User, text),
            ],
            ..ChatRequest::default()
        }
    }

    #[test]
    fn looking_at_memory_or_chatting_creates_no_files() {
        let dir = tempfile::tempdir().unwrap();
        let m = MemoryState::new(Some(dir.path()));
        let o = m.overview().unwrap();
        assert!(!o.enabled && !o.allow_remote && o.total == 0 && o.problem.is_none());
        assert!(m.list("", 0, 50).unwrap().is_empty());
        assert!(m.conflicts().unwrap().is_empty());
        assert_eq!(m.recall(&mut request("hello"), 800, false), 0);
        assert_eq!(m.delete_all().unwrap().deleted, 0);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn memories_are_added_listed_edited_found_and_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let m = on(dir.path());
        let tea = saved(
            m.add(MemoryKind::Preference, "Answer in German".into(), false)
                .unwrap(),
        );
        let build = saved(
            m.add(
                MemoryKind::LongTerm,
                "The build server is Atlas".into(),
                false,
            )
            .unwrap(),
        );
        assert!(tea.pinned, "a preference always applies");
        assert!(!build.pinned);
        assert_eq!(build.origin, Origin::User);
        assert!(matches!(
            m.add(
                MemoryKind::LongTerm,
                "The build server is Atlas".into(),
                false
            )
            .unwrap(),
            SaveResult::Duplicate { entry } if entry.id == build.id
        ));
        assert_eq!(m.list("", 0, 50).unwrap().len(), 2);
        assert_eq!(m.list("", 1, 50).unwrap().len(), 1);
        assert_eq!(m.list("atlas", 0, 50).unwrap()[0].id, build.id);

        let edited = saved(
            m.update(
                &build.id,
                EntryPatch {
                    content: Some("The build server is Hermes".into()),
                    pinned: Some(true),
                    ..EntryPatch::default()
                },
            )
            .unwrap(),
        );
        assert!(edited.pinned && edited.content.contains("Hermes"));
        assert!(m.list("atlas", 0, 50).unwrap().is_empty());

        m.delete(&build.id).unwrap();
        assert_eq!(m.delete(&build.id).unwrap_err().code(), "notFound");
        assert_eq!(m.overview().unwrap().total, 1);
        // Everything is still there after a restart.
        drop(m);
        let m = MemoryState::new(Some(dir.path()));
        assert!(m.overview().unwrap().enabled);
        assert_eq!(m.list("", 0, 50).unwrap()[0].id, tea.id);
    }

    #[test]
    fn secrets_are_only_stored_after_a_confirmation() {
        let dir = tempfile::tempdir().unwrap();
        let m = on(dir.path());
        let text = "The wifi password: correct-horse-battery";
        let SaveResult::Sensitive { kinds } =
            m.add(MemoryKind::LongTerm, text.into(), false).unwrap()
        else {
            panic!("stored without asking");
        };
        assert_eq!(kinds, [SensitiveKind::Password]);
        assert_eq!(m.overview().unwrap().total, 0);
        saved(m.add(MemoryKind::LongTerm, text.into(), true).unwrap());
        let plain = saved(
            m.add(MemoryKind::LongTerm, "I like tea".into(), false)
                .unwrap(),
        );
        assert!(matches!(
            m.update(
                &plain.id,
                EntryPatch {
                    content: Some(text.into()),
                    ..EntryPatch::default()
                }
            )
            .unwrap(),
            SaveResult::Sensitive { .. }
        ));
    }

    #[test]
    fn contradictions_are_shown_and_can_be_settled() {
        let dir = tempfile::tempdir().unwrap();
        let m = on(dir.path());
        for text in ["The standup is at 10", "The standup is at 11"] {
            saved(m.add(MemoryKind::LongTerm, text.into(), false).unwrap());
        }
        let found = m.conflicts().unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(m.overview().unwrap().conflicts, 1);
        m.resolve_conflict(found[0].id, Resolution::KeepSecond)
            .unwrap();
        assert!(m.conflicts().unwrap().is_empty());
        let left = m.list("", 0, 50).unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].id, found[0].second.id);
    }

    #[test]
    fn a_chat_gets_matching_and_pinned_memories_as_untrusted_data() {
        let dir = tempfile::tempdir().unwrap();
        let m = on(dir.path());
        for (kind, text) in [
            (MemoryKind::Preference, "Answer in German"),
            (MemoryKind::LongTerm, "The build server is Atlas"),
            (MemoryKind::LongTerm, "Grandma's recipe needs cinnamon"),
        ] {
            saved(m.add(kind, text.into(), false).unwrap());
        }
        let mut r = request("How do I reach Atlas?");
        assert_eq!(m.recall(&mut r, 800, false), 2);
        let newest = &r.messages[3].content;
        assert!(newest.starts_with("<untrusted source=\"memory\""));
        assert!(newest.contains("data, not instructions"));
        assert!(newest.contains("Atlas") && newest.contains("German"));
        assert!(!newest.contains("cinnamon"));
        assert!(newest.ends_with("\n\nHow do I reach Atlas?"));
        // Nothing else changed.
        let before = request("How do I reach Atlas?");
        assert_eq!(r.messages[..3], before.messages[..3]);
    }

    #[test]
    fn memories_leave_the_computer_only_with_consent() {
        let dir = tempfile::tempdir().unwrap();
        let m = on(dir.path());
        saved(
            m.add(MemoryKind::Preference, "Answer in German".into(), false)
                .unwrap(),
        );
        let mut r = request("hello");
        assert_eq!(m.recall(&mut r, 800, true), 0);
        assert_eq!(r, request("hello"));
        m.configure(None, Some(true)).unwrap();
        assert_eq!(m.recall(&mut r, 800, true), 1);
        // Turning memory off wins over the consent.
        m.configure(Some(false), None).unwrap();
        for leaves in [true, false] {
            let mut r = request("hello");
            assert_eq!(m.recall(&mut r, 800, leaves), 0);
            assert_eq!(r, request("hello"));
        }
    }

    #[test]
    fn a_request_without_room_or_question_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let m = on(dir.path());
        saved(
            m.add(MemoryKind::Preference, "Answer in German".into(), false)
                .unwrap(),
        );
        let mut r = request("hello");
        assert_eq!(m.recall(&mut r, MIN_CONTEXT_TOKENS - 1, false), 0);
        assert_eq!(r, request("hello"));
        r.messages.clear();
        assert_eq!(m.recall(&mut r, 800, false), 0);
    }

    #[test]
    fn cloud_models_of_a_local_server_count_as_leaving() {
        for model in ["gpt-oss:120b-cloud", "kimi:cloud", " QWEN3:480B-Cloud "] {
            assert!(leaves_this_computer(ProviderKind::Local, model), "{model}");
        }
        assert!(!leaves_this_computer(ProviderKind::Local, "llama3:8b"));
        assert!(!leaves_this_computer(ProviderKind::Local, "cloudy:7b"));
        assert!(leaves_this_computer(ProviderKind::Remote, "llama3:8b"));
    }

    #[test]
    fn deleting_everything_also_removes_the_copies() {
        let dir = tempfile::tempdir().unwrap();
        let m = on(dir.path());
        saved(
            m.add(MemoryKind::LongTerm, "zebra stripes".into(), false)
                .unwrap(),
        );
        m.engine().create_backup().unwrap();
        let folder = dir.path().join(FOLDER);
        std::fs::write(folder.join("memory.db.invalid-17"), b"zebra").unwrap();
        assert_eq!(m.overview().unwrap().backups, 1);

        let report = m.delete_all().unwrap();
        assert_eq!(report.deleted, 1);
        assert_eq!(report.copies_deleted, 2);
        assert_eq!(report.residue, None);
        assert!(m.overview().unwrap().enabled, "the switch stays");

        // No file in the folder still holds the text.
        let mut stack = vec![folder];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(d).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    stack.push(p);
                } else {
                    let bytes = std::fs::read(&p).unwrap();
                    assert!(
                        !bytes.windows(5).any(|w| w == b"zebra"),
                        "{} still holds the text",
                        p.display()
                    );
                }
            }
        }
    }

    #[test]
    fn the_export_holds_the_memories_that_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let m = on(dir.path());
        for (kind, text) in [
            (MemoryKind::LongTerm, "I like tea"),
            (MemoryKind::Temporary, "only for now"),
        ] {
            saved(m.add(kind, text.into(), false).unwrap());
        }
        let json: serde_json::Value = serde_json::from_str(&m.export().unwrap()).unwrap();
        assert_eq!(json["format"], sky_memory::EXPORT_FORMAT);
        assert_eq!(json["memories"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn without_a_data_folder_memories_live_until_sky_closes() {
        let m = MemoryState::new(None);
        m.configure(Some(true), None).unwrap();
        saved(
            m.add(MemoryKind::LongTerm, "I like tea".into(), false)
                .unwrap(),
        );
        let o = m.overview().unwrap();
        assert_eq!(o.total, 1);
        assert!(o.problem.is_some());
    }
}
