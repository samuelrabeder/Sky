//! Stored conversations (chapter 07, ADR 0013): history list, message tree
//! with branches, full-text search and export.
//!
//! The data lives in `sky-store` ([`sky_store::conversations`]); every call
//! runs on a blocking thread because SQLite is synchronous. The commands
//! are thin: the `ops` functions below hold the argument handling and
//! error mapping, so tests can exercise them without a window. Temporary
//! chats never reach these commands.

use serde_json::Value;
use sky_providers::{ChatMessage, ChatRequest, ImageAttachment, Role};
use sky_store::conversations::{
    Conversation, ConversationError, ConversationSummary, ExportFormat, MessagePatch,
    NewConversation, NewImage, NewMessage, SearchHit, StoredImage, StoredMessage,
};
use tauri::AppHandle;

use std::path::Path;

use super::{blocking, Feature};
use crate::error::AppError;
use crate::state::DATABASE_FILE;
use crate::files;

include!("manifest.rs");

pub const FEATURE: Feature = Feature {
    manifest: MANIFEST,
    handler,
    setup: None,
};

/// Conversations `list_conversations` returns when no limit is given.
pub const DEFAULT_LIST_LIMIT: u32 = 200;
/// Hits `search_conversations` returns when no limit is given.
pub const DEFAULT_SEARCH_LIMIT: u32 = 50;
/// File name used for an export of an untitled conversation.
const UNTITLED_FILE_STEM: &str = "chat";

/// Store errors as IPC errors: `invalidRequest`, `notFound`,
/// `storeReadOnly`, and `ioError` for a failing database.
pub(super) fn store_error(e: ConversationError) -> AppError {
    match e {
        ConversationError::Invalid(m) => AppError::InvalidRequest(m),
        ConversationError::NotFound(m) => AppError::NotFound(m),
        // "history cannot be saved this session: <reason>"
        e @ ConversationError::ReadOnly(_) => AppError::StoreReadOnly(e.to_string()),
        e @ ConversationError::Database(_) => AppError::Io(e.to_string()),
    }
}

/// What `delete_all_conversations` removed.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteAllReport {
    /// Conversations deleted from `sky.db`.
    pub deleted: u64,
    /// Database copies deleted (pre-migration backups, files moved aside,
    /// copies set aside by a rollback).
    pub copies_deleted: usize,
    /// Update snapshots from which the conversations were removed.
    pub snapshots_cleaned: usize,
    /// Set when a copy could not be cleaned: history may remain there.
    pub residue: Option<String>,
}

/// Command logic, callable with a plain [`Store`](sky_store::Store).
mod ops {
    use super::*;
    use sky_store::Store;

    type R<T> = Result<T, AppError>;

    fn limit(value: Option<u32>, default: u32) -> usize {
        usize::try_from(value.unwrap_or(default)).unwrap_or(usize::MAX)
    }

    /// Checks images with the same rules a chat request gets (type, size,
    /// full base64 decode, leading bytes against the declared type), so a
    /// stored message can always be sent again. The store then decodes
    /// them once more into the bytes it keeps.
    pub fn check_images(message: &mut NewMessage) -> R<()> {
        if message.images.is_empty() {
            return Ok(());
        }
        // Moved out and back, so the (large) base64 text is not copied.
        let images = std::mem::take(&mut message.images);
        let thumbs: Vec<Option<String>> = images.iter().map(|i| i.thumb.clone()).collect();
        let mut probe = ChatMessage::new(Role::User, String::new());
        probe.images = images
            .into_iter()
            .map(|i| ImageAttachment {
                mime_type: i.mime_type,
                data: i.data,
            })
            .collect();
        let request = ChatRequest {
            // Any non-empty name: only the images matter here.
            model: "stored-message".into(),
            messages: vec![probe],
            ..ChatRequest::default()
        };
        let result = request.validate();
        let probe = request.messages.into_iter().next().unwrap_or_else(|| {
            ChatMessage::new(Role::User, String::new())
        });
        message.images = probe
            .images
            .into_iter()
            .zip(thumbs)
            .map(|(i, thumb)| NewImage {
                mime_type: i.mime_type,
                data: i.data,
                thumb,
            })
            .collect();
        result.map_err(AppError::from)
    }

    pub fn list(
        store: &Store,
        max: Option<u32>,
        before: Option<i64>,
        before_id: Option<&str>,
    ) -> R<Vec<ConversationSummary>> {
        store
            .list_conversations(limit(max, DEFAULT_LIST_LIMIT), before, before_id)
            .map_err(store_error)
    }

    pub fn create(
        store: &Store,
        provider_id: Option<String>,
        model: Option<String>,
        system_prompt: Option<String>,
        project_id: Option<String>,
    ) -> R<ConversationSummary> {
        store
            .create_conversation(NewConversation {
                provider_id,
                model,
                system_prompt,
                project_id,
            })
            .map_err(store_error)
    }

    pub fn get(store: &Store, id: &str) -> R<Conversation> {
        store.conversation_outline(id).map_err(store_error)
    }

    pub fn images(store: &Store, message_id: &str) -> R<Vec<StoredImage>> {
        store.message_images(message_id).map_err(store_error)
    }

    pub fn append(store: &Store, conversation_id: &str, mut message: NewMessage) -> R<StoredMessage> {
        check_images(&mut message)?;
        store
            .append_message(conversation_id, message)
            .map_err(store_error)
    }

    pub fn update(store: &Store, id: &str, patch: MessagePatch) -> R<StoredMessage> {
        store.update_message(id, patch).map_err(store_error)
    }

    pub fn set_active_leaf(store: &Store, conversation_id: &str, leaf_id: &str) -> R<()> {
        store
            .set_active_leaf(conversation_id, leaf_id)
            .map_err(store_error)
    }

    pub fn rename(store: &Store, id: &str, title: &str) -> R<ConversationSummary> {
        store.rename_conversation(id, title).map_err(store_error)
    }

    pub fn set_auto_title(store: &Store, id: &str, title: &str) -> R<ConversationSummary> {
        store.set_auto_title(id, title).map_err(store_error)
    }

    pub fn set_pinned(store: &Store, id: &str, pinned: bool) -> R<ConversationSummary> {
        store.set_pinned(id, pinned).map_err(store_error)
    }

    pub fn set_context_summary(store: &Store, id: &str, summary: Option<Value>) -> R<()> {
        store
            .set_context_summary(id, summary.as_ref())
            .map_err(store_error)
    }

    pub fn update_model(
        store: &Store,
        id: &str,
        provider_id: &str,
        model: &str,
    ) -> R<ConversationSummary> {
        store
            .update_conversation_model(id, provider_id, model)
            .map_err(store_error)
    }

    pub fn delete(store: &Store, id: &str) -> R<()> {
        store.delete_conversation(id).map_err(store_error)
    }

    /// Deletes every conversation, then the copies of the database that Sky
    /// keeps in `data_dir` (pre-migration backups, files moved aside, update
    /// snapshots; R-15). The conversations are gone once the first step
    /// succeeds, so a copy that cannot be cleaned is reported in
    /// `residue` instead of failing the command.
    pub fn delete_all(store: &Store, data_dir: Option<&Path>) -> R<DeleteAllReport> {
        let deleted = store.delete_all_conversations().map_err(store_error)?;
        let mut report = DeleteAllReport {
            deleted,
            copies_deleted: 0,
            snapshots_cleaned: 0,
            residue: None,
        };
        let Some(dir) = data_dir else {
            return Ok(report);
        };
        let mut problems = Vec::new();
        match sky_store::purge_database_copies(&dir.join(DATABASE_FILE)) {
            Ok(n) => report.copies_deleted += n,
            Err(e) => problems.push(format!("database backups: {e}")),
        }
        match sky_update::purge::purge_snapshot_databases(dir) {
            Ok(p) => {
                report.copies_deleted += p.deleted;
                report.snapshots_cleaned = p.scrubbed;
            }
            Err(e) => problems.push(format!("update snapshots: {e}")),
        }
        if !problems.is_empty() {
            let text = problems.join("; ");
            tracing::warn!(problems = %text, "deleting all history left copies behind");
            report.residue = Some(text);
        }
        Ok(report)
    }

    pub fn search(store: &Store, query: &str, max: Option<u32>) -> R<Vec<SearchHit>> {
        store
            .search_conversations(query, limit(max, DEFAULT_SEARCH_LIMIT))
            .map_err(store_error)
    }

    /// The suggested file name and the file text of an export.
    pub fn export(store: &Store, id: &str, format: ExportFormat) -> R<(String, String)> {
        let (title, text) = store.export_conversation(id, format).map_err(store_error)?;
        let stem = if title.trim().is_empty() {
            UNTITLED_FILE_STEM
        } else {
            title.as_str()
        };
        // The save dialog reduces this to a safe file name.
        Ok((format!("{stem}.{}", format.extension()), text))
    }
}

/// Conversations, pinned first, then most recently changed. `limit` is 1
/// to 500 (default 200) unpinned conversations; the first page also holds
/// every pinned one. `before` / `beforeId` (optional, needs `before`) are
/// the `updatedAt` and `id` of the last conversation of the previous page.
#[tauri::command]
pub async fn list_conversations(
    app: AppHandle,
    limit: Option<u32>,
    before: Option<i64>,
    before_id: Option<String>,
) -> Result<Vec<ConversationSummary>, AppError> {
    blocking(&app, move |state| {
        ops::list(&state.store, limit, before, before_id.as_deref())
    })
    .await
}

#[tauri::command]
pub async fn create_conversation(
    app: AppHandle,
    provider_id: Option<String>,
    model: Option<String>,
    system_prompt: Option<String>,
    project_id: Option<String>,
) -> Result<ConversationSummary, AppError> {
    blocking(&app, move |state| {
        ops::create(&state.store, provider_id, model, system_prompt, project_id)
    })
    .await
}

/// The conversation with its whole message tree. Images with a thumbnail
/// come without their bytes (ADR 0013); `get_message_images` loads them.
#[tauri::command]
pub async fn get_conversation(app: AppHandle, id: String) -> Result<Conversation, AppError> {
    blocking(&app, move |state| ops::get(&state.store, &id)).await
}

/// The images of one message with their bytes, for re-sending or editing it.
#[tauri::command]
pub async fn get_message_images(
    app: AppHandle,
    message_id: String,
) -> Result<Vec<StoredImage>, AppError> {
    blocking(&app, move |state| ops::images(&state.store, &message_id)).await
}

/// Adds a message and makes it the active leaf.
#[tauri::command]
pub async fn append_message(
    app: AppHandle,
    conversation_id: String,
    message: NewMessage,
) -> Result<StoredMessage, AppError> {
    blocking(&app, move |state| {
        ops::append(&state.store, &conversation_id, message)
    })
    .await
}

/// Changes a message; used while a reply streams and to finish it.
#[tauri::command]
pub async fn update_message(
    app: AppHandle,
    id: String,
    patch: MessagePatch,
) -> Result<StoredMessage, AppError> {
    blocking(&app, move |state| ops::update(&state.store, &id, patch)).await
}

#[tauri::command]
pub async fn set_active_leaf(
    app: AppHandle,
    conversation_id: String,
    leaf_id: String,
) -> Result<(), AppError> {
    blocking(&app, move |state| {
        ops::set_active_leaf(&state.store, &conversation_id, &leaf_id)
    })
    .await
}

#[tauri::command]
pub async fn rename_conversation(
    app: AppHandle,
    id: String,
    title: String,
) -> Result<ConversationSummary, AppError> {
    blocking(&app, move |state| ops::rename(&state.store, &id, &title)).await
}

/// Leaves a title the user chose unchanged.
#[tauri::command]
pub async fn set_auto_title(
    app: AppHandle,
    id: String,
    title: String,
) -> Result<ConversationSummary, AppError> {
    blocking(&app, move |state| {
        ops::set_auto_title(&state.store, &id, &title)
    })
    .await
}

#[tauri::command]
pub async fn set_pinned(
    app: AppHandle,
    id: String,
    pinned: bool,
) -> Result<ConversationSummary, AppError> {
    blocking(&app, move |state| ops::set_pinned(&state.store, &id, pinned)).await
}

/// Stores the UI's context summary; `null` removes it.
#[tauri::command]
pub async fn set_context_summary(
    app: AppHandle,
    id: String,
    summary: Option<Value>,
) -> Result<(), AppError> {
    blocking(&app, move |state| {
        ops::set_context_summary(&state.store, &id, summary)
    })
    .await
}

#[tauri::command]
pub async fn update_conversation_model(
    app: AppHandle,
    id: String,
    provider_id: String,
    model: String,
) -> Result<ConversationSummary, AppError> {
    blocking(&app, move |state| {
        ops::update_model(&state.store, &id, &provider_id, &model)
    })
    .await
}

#[tauri::command]
pub async fn delete_conversation(app: AppHandle, id: String) -> Result<(), AppError> {
    blocking(&app, move |state| ops::delete(&state.store, &id)).await
}

/// Deletes every stored conversation and cleans Sky's own copies of the
/// database (see [`ops::delete_all`]).
#[tauri::command]
pub async fn delete_all_conversations(app: AppHandle) -> Result<DeleteAllReport, AppError> {
    blocking(&app, |state| {
        ops::delete_all(&state.store, state.data_dir.as_deref())
    })
    .await
}

/// Plain-text search (never FTS syntax). `limit` is 1 to 100 (default 50).
#[tauri::command]
pub async fn search_conversations(
    app: AppHandle,
    query: String,
    limit: Option<u32>,
) -> Result<Vec<SearchHit>, AppError> {
    blocking(&app, move |state| ops::search(&state.store, &query, limit)).await
}

/// Saves the conversation through the native save dialog: `markdown` is the
/// branch on screen, `json` everything. Returns the saved path, or `None`
/// if the user cancelled. Only one save dialog is open at a time (shared
/// with `save_text_file`).
#[tauri::command]
pub async fn export_conversation(
    app: AppHandle,
    id: String,
    format: ExportFormat,
) -> Result<Option<String>, AppError> {
    // Reserve the dialog first: a second export while one is open fails
    // at once instead of building the (possibly large) file text again.
    let ticket = files::take_save_dialog()?;
    let (name, text) = blocking(&app, move |state| ops::export(&state.store, &id, format)).await?;
    files::save_with_ticket(&app, ticket, &name, text).await
}

#[cfg(test)]
mod tests {
    use base64::engine::general_purpose::STANDARD;
    use base64::Engine as _;
    use serde_json::json;
    use sky_store::conversations::{MessageRole, MessageStatus};
    use sky_store::Store;

    use super::*;

    fn store() -> Store {
        Store::open_in_memory().store
    }

    fn png() -> String {
        STANDARD.encode([0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3])
    }

    fn user(content: &str) -> NewMessage {
        NewMessage::new(None, MessageRole::User, content, MessageStatus::Complete)
    }

    fn code<T: std::fmt::Debug>(r: Result<T, AppError>) -> &'static str {
        r.unwrap_err().code()
    }

    #[test]
    fn commands_cover_a_whole_conversation() {
        let s = store();
        let c = ops::create(&s, Some("ollama".into()), Some("m".into()), None, None).unwrap();
        let m: NewMessage = serde_json::from_value(json!({
            "id": "u1",
            "parentId": null,
            "role": "user",
            "content": "Hello there",
            "status": "complete",
            "images": [{ "mimeType": "image/png", "data": png(), "thumb": "data:image/png;base64,AAAA" }]
        }))
        .unwrap();
        let stored = ops::append(&s, &c.id, m).unwrap();
        let wire = serde_json::to_value(&stored).unwrap();
        assert_eq!(wire["images"][0]["data"], png());
        assert_eq!(wire["images"][0]["thumb"], "data:image/png;base64,AAAA");

        let reply = NewMessage::new(Some("u1"), MessageRole::Assistant, "", MessageStatus::Streaming);
        let reply = ops::append(&s, &c.id, reply).unwrap();
        let patch: MessagePatch =
            serde_json::from_value(json!({ "content": "Hi", "status": "complete" })).unwrap();
        assert_eq!(ops::update(&s, &reply.id, patch).unwrap().content, "Hi");
        ops::set_active_leaf(&s, &c.id, "u1").unwrap();
        assert_eq!(ops::set_auto_title(&s, &c.id, "Greeting").unwrap().title, "Greeting");
        assert_eq!(ops::rename(&s, &c.id, "Mine").unwrap().title, "Mine");
        assert!(ops::set_pinned(&s, &c.id, true).unwrap().pinned);
        ops::set_context_summary(&s, &c.id, Some(json!({ "text": "s" }))).unwrap();
        ops::update_model(&s, &c.id, "ollama", "other").unwrap();

        let full = ops::get(&s, &c.id).unwrap();
        assert_eq!(full.active_leaf_id.as_deref(), Some("u1"));
        assert_eq!(full.context_summary, Some(json!({ "text": "s" })));
        assert_eq!(full.summary.model.as_deref(), Some("other"));
        assert_eq!(ops::list(&s, None, None, None).unwrap().len(), 1);
        let hits = ops::search(&s, "hello", None).unwrap();
        assert_eq!(hits[0].message_id.as_deref(), Some("u1"));

        let (name, md) = ops::export(&s, &c.id, ExportFormat::Markdown).unwrap();
        assert_eq!(name, "Mine.md");
        assert!(md.contains("Hello there"));
        let (name, text) = ops::export(&s, &c.id, ExportFormat::Json).unwrap();
        assert_eq!(name, "Mine.json");
        assert!(text.contains("\"sky.conversation\""));

        ops::delete(&s, &c.id).unwrap();
        assert_eq!(code(ops::get(&s, &c.id)), "notFound");
        ops::create(&s, None, None, None, None).unwrap();
        assert_eq!(ops::delete_all(&s, None).unwrap().deleted, 1);
    }

    #[test]
    fn delete_all_also_removes_database_copies() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DATABASE_FILE);
        let s = Store::open(&path).store;
        ops::create(&s, None, None, None, None).unwrap();
        std::fs::write(dir.path().join("sky.db.pre-v2.bak"), b"old chats").unwrap();
        std::fs::write(dir.path().join("sky.db.invalid-1"), b"old chats").unwrap();
        std::fs::write(dir.path().join("unrelated.txt"), b"keep").unwrap();
        let report = ops::delete_all(&s, Some(dir.path())).unwrap();
        assert_eq!(
            report,
            DeleteAllReport {
                deleted: 1,
                copies_deleted: 2,
                snapshots_cleaned: 0,
                residue: None,
            }
        );
        assert!(!dir.path().join("sky.db.pre-v2.bak").exists());
        assert!(!dir.path().join("sky.db.invalid-1").exists());
        assert!(dir.path().join("unrelated.txt").exists());
        assert!(path.exists());
    }

    #[test]
    fn errors_map_to_ipc_codes() {
        let s = store();
        assert_eq!(code(ops::get(&s, "missing")), "notFound");
        assert_eq!(code(ops::get(&s, "not an id")), "invalidRequest");
        assert_eq!(code(ops::list(&s, Some(501), None, None)), "invalidRequest");
        assert_eq!(code(ops::list(&s, None, None, Some("x"))), "invalidRequest");
        assert_eq!(code(ops::search(&s, "x", Some(101))), "invalidRequest");
        assert_eq!(code(ops::search(&s, &"x".repeat(501), None)), "invalidRequest");
        let c = ops::create(&s, None, None, None, None).unwrap();
        assert_eq!(code(ops::rename(&s, &c.id, &"t".repeat(201))), "invalidRequest");
        assert_eq!(
            store_error(ConversationError::ReadOnly("newer file".into())).code(),
            "storeReadOnly"
        );
        assert_eq!(
            store_error(ConversationError::Database("disk I/O error".into())).code(),
            "ioError"
        );
    }

    #[test]
    fn images_get_the_provider_checks_before_the_store() {
        let s = store();
        let c = ops::create(&s, None, None, None, None).unwrap();
        // Declared PNG, but the bytes are a GIF: only the provider rules
        // (leading bytes) catch this.
        let mut m = user("x");
        m.images = vec![NewImage {
            mime_type: "image/png".into(),
            data: STANDARD.encode(b"GIF89a....."),
            thumb: None,
        }];
        let err = ops::append(&s, &c.id, m).unwrap_err();
        assert_eq!(err.code(), "invalidRequest");
        assert!(err.to_string().contains("declared type"), "{err}");
        // Unpadded base64 is refused too.
        let mut m = user("x");
        m.images = vec![NewImage {
            mime_type: "image/png".into(),
            data: png().trim_end_matches('=').to_owned(),
            thumb: None,
        }];
        assert_eq!(code(ops::append(&s, &c.id, m)), "invalidRequest");
        assert_eq!(ops::get(&s, &c.id).unwrap().messages.len(), 0);

        // A valid image keeps its data and thumbnail through the check.
        let mut m = user("x");
        m.images = vec![NewImage {
            mime_type: "image/png".into(),
            data: png(),
            thumb: Some("data:image/png;base64,AAAA".into()),
        }];
        ops::check_images(&mut m).unwrap();
        assert_eq!(m.images[0].data, png());
        assert_eq!(m.images[0].thumb.as_deref(), Some("data:image/png;base64,AAAA"));
    }

    #[test]
    fn a_read_only_store_reports_store_read_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sky.db");
        let id = ops::create(&Store::open(&path).store, None, None, None, None)
            .unwrap()
            .id;
        rusqlite::Connection::open(&path)
            .unwrap()
            .pragma_update(None, "user_version", 99)
            .unwrap();
        let s = Store::open(&path).store;
        assert_eq!(code(ops::create(&s, None, None, None, None)), "storeReadOnly");
        assert_eq!(code(ops::append(&s, &id, user("x"))), "storeReadOnly");
        assert_eq!(code(ops::delete_all(&s, None)), "storeReadOnly");
        let err = ops::create(&s, None, None, None, None).unwrap_err();
        assert!(
            err.to_string().starts_with("history cannot be saved this session: "),
            "{err}"
        );
        assert!(ops::get(&s, &id).is_ok());
    }

    #[test]
    fn the_in_memory_fallback_refuses_history_writes() {
        let dir = tempfile::tempdir().unwrap();
        // A directory where the file should be: Sky falls back to memory.
        let path = dir.path().join("sky.db");
        std::fs::create_dir(&path).unwrap();
        let opened = Store::open(&path);
        assert!(opened.warnings.iter().any(|w| w.contains("chat history")));
        let s = opened.store;
        let err = ops::create(&s, None, None, None, None).unwrap_err();
        assert_eq!(err.code(), "storeReadOnly");
        assert!(
            err.to_string().starts_with("history cannot be saved this session: "),
            "{err}"
        );
        assert!(ops::list(&s, None, None, None).unwrap().is_empty());
    }

    #[test]
    fn untitled_exports_get_a_default_file_name() {
        let s = store();
        let c = ops::create(&s, None, None, None, None).unwrap();
        assert_eq!(ops::export(&s, &c.id, ExportFormat::Json).unwrap().0, "chat.json");
        assert_eq!(
            serde_json::from_value::<ExportFormat>(json!("json")).unwrap(),
            ExportFormat::Json
        );
        assert!(serde_json::from_value::<ExportFormat>(json!("pdf")).is_err());
    }
}
