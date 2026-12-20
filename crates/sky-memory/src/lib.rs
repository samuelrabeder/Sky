//! Sky's local, user-controlled memory.
//!
//! - **Seven kinds of memory** ([`MemoryKind`]): short-term, long-term,
//!   conversation, project, preference, application context and temporary
//!   (RAM only).
//! - **Everything is visible and editable**: list, search, edit, delete and
//!   export through [`MemoryEngine`]; an audit trail records what happened
//!   (never the text).
//! - **Off by default.** Memory, automatic capture, vector search and
//!   document indexing are separate switches ([`MemoryConfig`]).
//! - **No credentials**: see [`sensitive`].
//! - **Local only**: SQLite files in the app data folder; no network. A
//!   [`Embedder`] may call a local model server, supplied by the caller.
//!
//! Storage and recovery use the opener of `sky-store`; see [`backup`] and
//! [`docs`] for crash recovery and the document index.

mod backup;
mod conflicts;
mod docs;
mod embed;
mod engine;
mod error;
mod exchange;
mod model;
mod retention;
mod schema;
mod search;
pub mod sensitive;
mod summarize;
mod text;
mod vectors;

pub use backup::{BackupInfo, MaintenanceReport};
pub use docs::{
    extract_helper_main, DocumentContext, DocumentFile, DocumentFolder, DocumentHit, DocumentQuery,
    DocumentSource, DocumentStats, Extractor, Format, IndexOptions, IndexReport,
};
pub use embed::{Embedder, HashingEmbedder};
pub use engine::{Footprint, MemoryEngine, MemoryEvent, Opened};
pub use error::{MemoryError, Result};
pub use exchange::{
    ExportOptions, ForgetOptions, ImportMode, ImportReport, EXPORT_FORMAT, EXPORT_VERSION,
};
pub use model::*;
pub use retention::PurgeReport;
pub use search::{
    ContextBlock, ContextItem, ContextRequest, ScoreBreakdown, SearchHit, SearchMode, SearchQuery,
};
pub use sensitive::SensitiveKind;
pub use summarize::{compress_context, CompressedContext, ExtractiveSummarizer, Summarizer, Turn};
pub use vectors::{EmbeddingStatus, ReindexReport};
