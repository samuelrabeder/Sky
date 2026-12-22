//! Public data types of the memory engine. Serialised with camelCase names so
//! they can cross the IPC boundary unchanged.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::error::{MemoryError, Result};
use crate::sensitive::SensitiveKind;

pub const MAX_CONTENT_CHARS: usize = 8_000;
pub const MAX_TITLE_CHARS: usize = 200;
pub const MAX_SCOPE_CHARS: usize = 200;
pub const MAX_SUBJECT_CHARS: usize = 120;
pub const MAX_METADATA_BYTES: usize = 8 * 1024;

/// The seven kinds of memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MemoryKind {
    /// Recent working context; expires after a short time.
    ShortTerm,
    /// Durable facts the user wants remembered.
    LongTerm,
    /// Summaries and facts tied to one conversation (`scope` = conversation id).
    Conversation,
    /// Notes about one project (`scope` = project id).
    Project,
    /// Stable user preferences, one `subject` per preference.
    Preference,
    /// How a particular application is used (`scope` = application id).
    Application,
    /// Lives in RAM only and disappears when Sky closes.
    Temporary,
}

impl MemoryKind {
    pub const ALL: [MemoryKind; 7] = [
        Self::ShortTerm,
        Self::LongTerm,
        Self::Conversation,
        Self::Project,
        Self::Preference,
        Self::Application,
        Self::Temporary,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::ShortTerm => "shortTerm",
            Self::LongTerm => "longTerm",
            Self::Conversation => "conversation",
            Self::Project => "project",
            Self::Preference => "preference",
            Self::Application => "application",
            Self::Temporary => "temporary",
        }
    }

    pub(crate) fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }

    /// Temporary memories never touch the disk.
    pub(crate) fn is_volatile(self) -> bool {
        self == Self::Temporary
    }
}

/// Who created a memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Origin {
    /// The user typed or confirmed it.
    User,
    /// The assistant decided to remember it (needs automatic capture).
    Assistant,
    /// Produced by automatic summarisation (needs automatic capture).
    Summary,
    /// Read from an import file.
    Import,
    /// Created by Sky itself, for example a default.
    System,
}

impl Origin {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Assistant => "assistant",
            Self::Summary => "summary",
            Self::Import => "import",
            Self::System => "system",
        }
    }
    pub(crate) fn parse(s: &str) -> Option<Self> {
        [
            Self::User,
            Self::Assistant,
            Self::Summary,
            Self::Import,
            Self::System,
        ]
        .into_iter()
        .find(|o| o.as_str() == s)
    }
    /// Automatic origins need `autoCapture` and never store sensitive data.
    pub fn is_automatic(self) -> bool {
        matches!(self, Self::Assistant | Self::Summary)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Active,
    /// Replaced by a newer memory after a conflict; kept visible, never recalled.
    Superseded,
}

impl Status {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Superseded => "superseded",
        }
    }
    pub(crate) fn parse(s: &str) -> Self {
        if s == "superseded" {
            Self::Superseded
        } else {
            Self::Active
        }
    }
}

/// A stored memory, exactly as the user sees it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Memory {
    pub uid: String,
    pub kind: MemoryKind,
    pub scope: String,
    pub subject: Option<String>,
    pub title: String,
    pub content: String,
    pub metadata: Value,
    pub origin: Origin,
    pub status: Status,
    pub superseded_by: Option<String>,
    pub importance: f32,
    pub pinned: bool,
    pub created_at: i64,
    pub updated_at: i64,
    pub last_accessed_at: Option<i64>,
    pub access_count: u32,
    pub expires_at: Option<i64>,
    /// True when a vector for the current embedding model exists.
    pub has_embedding: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DuplicatePolicy {
    /// Do not store; report the existing memory.
    #[default]
    Skip,
    /// Do not store a second copy; refresh the existing memory instead.
    Merge,
    /// Store it anyway.
    KeepBoth,
}

/// Input for [`MemoryEngine::add`](crate::MemoryEngine::add).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NewMemory {
    pub kind: MemoryKind,
    pub content: String,
    pub title: String,
    pub scope: String,
    pub subject: Option<String>,
    pub metadata: Value,
    pub origin: Origin,
    pub importance: Option<f32>,
    pub pinned: bool,
    /// Lifetime in seconds from now. Overrides the retention default.
    pub ttl_secs: Option<i64>,
    /// The user confirmed that sensitive content may be stored. Honoured only
    /// for [`Origin::User`].
    pub confirm_sensitive: bool,
    pub on_duplicate: DuplicatePolicy,
}

impl Default for NewMemory {
    fn default() -> Self {
        Self {
            kind: MemoryKind::LongTerm,
            content: String::new(),
            title: String::new(),
            scope: String::new(),
            subject: None,
            metadata: Value::Object(Map::new()),
            origin: Origin::User,
            importance: None,
            pinned: false,
            ttl_secs: None,
            confirm_sensitive: false,
            on_duplicate: DuplicatePolicy::Skip,
        }
    }
}

impl NewMemory {
    pub fn new(kind: MemoryKind, content: impl Into<String>) -> Self {
        Self {
            kind,
            content: content.into(),
            ..Self::default()
        }
    }
}

/// Changes to an existing memory; absent fields stay as they are.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MemoryPatch {
    pub title: Option<String>,
    pub content: Option<String>,
    /// `Some(None)` clears the subject.
    #[serde(with = "double_option")]
    pub subject: Option<Option<String>>,
    pub metadata: Option<Value>,
    pub importance: Option<f32>,
    pub pinned: Option<bool>,
    /// `Some(None)` removes the expiry.
    #[serde(with = "double_option")]
    pub expires_at: Option<Option<i64>>,
    /// The user confirmed that sensitive content may be stored.
    pub confirm_sensitive: bool,
}

mod double_option {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer, T: Serialize>(
        v: &Option<Option<T>>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        match v {
            None => s.serialize_none(),
            Some(inner) => inner.serialize(s),
        }
    }
    pub fn deserialize<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
        d: D,
    ) -> Result<Option<Option<T>>, D::Error> {
        Ok(Some(Option::deserialize(d)?))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "result")]
pub enum AddOutcome {
    Created {
        memory: Box<Memory>,
        /// Conflicts with existing memories found while storing.
        conflicts: Vec<Conflict>,
        /// Set when sensitive values were replaced before storing.
        redacted: Vec<SensitiveKind>,
    },
    Duplicate {
        existing: Box<Memory>,
        similarity: f32,
        /// True when the existing memory was refreshed ([`DuplicatePolicy::Merge`]).
        merged: bool,
    },
}

impl AddOutcome {
    /// The memory that now represents the input.
    pub fn memory(&self) -> &Memory {
        match self {
            Self::Created { memory, .. } => memory,
            Self::Duplicate { existing, .. } => existing,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ConflictReason {
    /// Same kind, scope and subject with different content.
    SameSubject,
    /// Very similar wording but a negation or a number differs.
    PossibleContradiction,
}

impl ConflictReason {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::SameSubject => "sameSubject",
            Self::PossibleContradiction => "possibleContradiction",
        }
    }
    pub(crate) fn parse(s: &str) -> Self {
        if s == "sameSubject" {
            Self::SameSubject
        } else {
            Self::PossibleContradiction
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Conflict {
    pub id: i64,
    pub first: String,
    pub second: String,
    pub reason: ConflictReason,
    pub detected_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Resolution {
    /// Both stay active; the conflict is dismissed.
    KeepBoth,
    /// The first memory stays; the second is marked superseded.
    KeepFirst,
    /// The second memory stays; the first is marked superseded.
    KeepSecond,
}

/// How the engine treats memories of one kind, user-adjustable.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MemoryConfig {
    /// Master switch. Off means nothing is stored or recalled.
    pub enabled: bool,
    /// Allow memories in requests that leave this computer. Off: only models
    /// running here see them.
    pub allow_remote: bool,
    /// Allow the assistant to create memories on its own.
    pub auto_capture: bool,
    /// Compute and use vectors (needs an embedder).
    pub vector_search: bool,
    /// Allow indexing of shared folders.
    pub documents_enabled: bool,
    /// Days after which unpinned memories of a kind are deleted. `None` keeps
    /// them until the user deletes them.
    pub retention_days: BTreeMap<MemoryKind, Option<u32>>,
    /// Days after which a memory's recency weight halves. `0` disables decay.
    pub half_life_days: BTreeMap<MemoryKind, f32>,
    /// Oldest unpinned short-term memories beyond this number are deleted.
    pub max_short_term: u32,
    /// Number of automatic backups kept.
    pub backup_keep: u32,
    /// Hours between automatic backups; `0` turns them off.
    pub auto_backup_hours: u32,
}

impl Default for MemoryConfig {
    fn default() -> Self {
        use MemoryKind::*;
        Self {
            enabled: false,
            allow_remote: false,
            auto_capture: false,
            vector_search: false,
            documents_enabled: false,
            retention_days: BTreeMap::from([
                (ShortTerm, Some(2)),
                (Temporary, None),
                (Conversation, Some(180)),
                (Application, Some(365)),
                (Project, None),
                (LongTerm, None),
                (Preference, None),
            ]),
            half_life_days: BTreeMap::from([
                (ShortTerm, 1.0),
                (Temporary, 1.0),
                (Conversation, 30.0),
                (Application, 90.0),
                (Project, 180.0),
                (LongTerm, 365.0),
                (Preference, 0.0),
            ]),
            max_short_term: 500,
            backup_keep: 5,
            auto_backup_hours: 24,
        }
    }
}

impl MemoryConfig {
    pub fn retention_for(&self, kind: MemoryKind) -> Option<u32> {
        self.retention_days.get(&kind).copied().flatten()
    }
    pub fn half_life_for(&self, kind: MemoryKind) -> f32 {
        self.half_life_days.get(&kind).copied().unwrap_or(0.0)
    }
}

/// Partial update of [`MemoryConfig`].
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ConfigPatch {
    pub enabled: Option<bool>,
    pub allow_remote: Option<bool>,
    pub auto_capture: Option<bool>,
    pub vector_search: Option<bool>,
    pub documents_enabled: Option<bool>,
    pub retention_days: Option<BTreeMap<MemoryKind, Option<u32>>>,
    pub half_life_days: Option<BTreeMap<MemoryKind, f32>>,
    pub max_short_term: Option<u32>,
    pub backup_keep: Option<u32>,
    pub auto_backup_hours: Option<u32>,
}

/// Which memories [`MemoryEngine::list`](crate::MemoryEngine::list) returns.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ListFilter {
    pub kinds: Option<Vec<MemoryKind>>,
    pub scope: Option<String>,
    pub origin: Option<Origin>,
    pub include_superseded: bool,
    pub pinned_only: bool,
    pub offset: usize,
    /// At most 500; `0` means the default of 100.
    pub limit: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stats {
    pub total: u64,
    pub by_kind: BTreeMap<MemoryKind, u64>,
    pub with_embedding: u64,
    pub open_conflicts: u64,
    pub database_bytes: u64,
}

pub(crate) fn validate_text(label: &str, value: &str, max: usize) -> Result<()> {
    if value.chars().count() > max {
        return Err(MemoryError::Invalid(format!(
            "{label} is longer than {max} characters"
        )));
    }
    if value.contains('\0') {
        return Err(MemoryError::Invalid(format!("{label} contains a NUL byte")));
    }
    Ok(())
}

pub(crate) fn validate_metadata(v: &Value) -> Result<()> {
    if !v.is_object() {
        return Err(MemoryError::Invalid("metadata must be an object".into()));
    }
    let size = serde_json::to_vec(v).map(|b| b.len()).unwrap_or(usize::MAX);
    if size > MAX_METADATA_BYTES {
        return Err(MemoryError::Invalid(format!(
            "metadata is larger than {MAX_METADATA_BYTES} bytes"
        )));
    }
    Ok(())
}

pub(crate) fn normalize_subject(s: &str) -> Option<String> {
    let n = crate::text::normalize(s);
    if n.is_empty() {
        None
    } else {
        Some(n)
    }
}
