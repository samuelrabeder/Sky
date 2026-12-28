//! Stored conversations (chapter 07, ADR 0013).
//!
//! A conversation holds a tree of messages: editing a user message or
//! regenerating a reply adds a sibling (same parent) instead of overwriting,
//! and `active_leaf_id` picks the branch the user sees. Everything here runs
//! on the store's single connection; callers in async code must run it on a
//! blocking thread.
//!
//! Images are validated by the caller with the provider rules first (type
//! signature included); the store checks what it can on its own (count,
//! type list, base64, size) and keeps the decoded bytes.

mod export;
mod search;

#[cfg(test)]
mod tests;

use std::collections::HashMap;

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use rusqlite::{params, Connection, OptionalExtension, Row, TransactionBehavior};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use crate::db::now_millis;
use crate::projects::{project_exists, MAX_FOLDER_CHARS};
use crate::settings::{MAX_MODEL_ID_LEN, MAX_PROVIDER_ID_LEN, MAX_SYSTEM_PROMPT_LEN};
use crate::Store;

pub use export::{active_branch, export_json, export_markdown, EXPORT_FORMAT, EXPORT_VERSION};

/// Longest prompt recorded with a conversation, in characters: the system
/// prompt, the instructions of its project and the line about its folder.
pub const MAX_RECORDED_PROMPT_CHARS: usize = 2 * MAX_SYSTEM_PROMPT_LEN + 2 * MAX_FOLDER_CHARS;
/// Longest title, in characters (after whitespace is collapsed).
pub const MAX_TITLE_CHARS: usize = 200;
/// Largest message content, in UTF-8 bytes. Matches `sky-providers`.
pub const MAX_CONTENT_BYTES: usize = 4 * 1024 * 1024;
/// Largest reasoning text of one message, in UTF-8 bytes.
pub const MAX_REASONING_BYTES: usize = 4 * 1024 * 1024;
/// Longest stored error text, in characters; longer text is cut.
pub const MAX_ERROR_CHARS: usize = 4000;
/// Most images on one message. Matches `sky-providers`.
pub const MAX_IMAGES_PER_MESSAGE: usize = 4;
/// Largest image, in decoded bytes. Matches `sky-providers`.
pub const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;
/// Image types the store accepts. Matches `sky-providers`.
pub const ALLOWED_IMAGE_MIME_TYPES: [&str; 4] =
    ["image/png", "image/jpeg", "image/webp", "image/gif"];
/// Largest thumbnail data URL, in bytes.
pub const MAX_THUMB_BYTES: usize = 64 * 1024;
/// Most file entries (metadata of inlined text files) on one message.
pub const MAX_FILES_PER_MESSAGE: usize = 16;
/// Longest file name in a file entry, in characters.
pub const MAX_FILE_NAME_CHARS: usize = 255;
/// Largest context summary, as serialised JSON, in bytes.
pub const MAX_SUMMARY_BYTES: usize = 64 * 1024;
/// Largest usage record, as serialised JSON, in bytes. It also holds the tool
/// steps of a reply and the messages that joined it.
pub const MAX_USAGE_BYTES: usize = 96 * 1024;
/// Longest conversation or message id, in bytes.
pub const MAX_ID_LEN: usize = 64;
/// Most conversations one `list_conversations` call returns.
pub const MAX_LIST_LIMIT: usize = 500;
/// Most hits one search returns.
pub const MAX_SEARCH_LIMIT: usize = 100;
/// Longest search query, in characters.
pub const MAX_SEARCH_QUERY_CHARS: usize = 500;
/// Most messages (all branches) in one conversation.
pub const MAX_MESSAGES_PER_CONVERSATION: usize = 10_000;
/// Longest raw title input, in UTF-8 bytes, before any clean-up work.
/// Generous: whitespace that collapses away still counts here.
const MAX_RAW_TITLE_BYTES: usize = 4 * 1024;
/// `delete_conversation` compacts the search index only up to this many
/// remaining messages, where it takes milliseconds; `delete_all` always does.
const FTS_OPTIMIZE_MAX_MESSAGES: i64 = 5_000;

/// Why a conversation operation failed. The shell maps the variants to the
/// IPC codes `invalidRequest`, `notFound`, `storeReadOnly` and `ioError`.
#[derive(Debug, thiserror::Error)]
pub enum ConversationError {
    /// The request is malformed or breaks a limit; nothing changed.
    #[error("{0}")]
    Invalid(String),
    /// The named conversation or message does not exist.
    #[error("{0}")]
    NotFound(String),
    /// The database cannot be written this session; the reason names why.
    #[error("history cannot be saved this session: {0}")]
    ReadOnly(String),
    #[error("conversation database error: {0}")]
    Database(String),
}

impl From<rusqlite::Error> for ConversationError {
    fn from(e: rusqlite::Error) -> Self {
        match &e {
            // The file (or its folder) is write-protected, or this session
            // only holds a read-only connection.
            rusqlite::Error::SqliteFailure(err, _) if err.code == rusqlite::ErrorCode::ReadOnly => {
                Self::ReadOnly(e.to_string())
            }
            _ => Self::Database(e.to_string()),
        }
    }
}

type Result<T> = std::result::Result<T, ConversationError>;

fn invalid<T>(msg: impl Into<String>) -> Result<T> {
    Err(ConversationError::Invalid(msg.into()))
}

/// Who set the title.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TitleSource {
    None,
    Auto,
    User,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MessageRole {
    System,
    User,
    Assistant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MessageStatus {
    Complete,
    Streaming,
    Cancelled,
    Error,
    /// Sky ended while the reply was streaming; set when the store opens.
    Interrupted,
}

/// Maps the enums to and from their column text (the same as the wire text).
macro_rules! column_text {
    ($ty:ident { $($variant:ident => $text:literal),+ $(,)? }) => {
        impl $ty {
            fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $text),+
                }
            }

            fn parse(text: &str) -> rusqlite::Result<Self> {
                match text {
                    $($text => Ok(Self::$variant),)+
                    other => Err(rusqlite::Error::FromSqlConversionFailure(
                        0,
                        rusqlite::types::Type::Text,
                        format!("unknown {} {other:?}", stringify!($ty)).into(),
                    )),
                }
            }
        }
    };
}

column_text!(TitleSource { None => "none", Auto => "auto", User => "user" });
column_text!(MessageRole { System => "system", User => "user", Assistant => "assistant" });
column_text!(MessageStatus {
    Complete => "complete",
    Streaming => "streaming",
    Cancelled => "cancelled",
    Error => "error",
    Interrupted => "interrupted",
});

/// A conversation as the history list shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationSummary {
    pub id: String,
    pub title: String,
    pub title_source: TitleSource,
    pub provider_id: Option<String>,
    pub model: Option<String>,
    pub pinned: bool,
    pub message_count: u64,
    /// Unix milliseconds.
    pub created_at: i64,
    /// Unix milliseconds of the last message change.
    pub updated_at: i64,
    /// The project the conversation belongs to, if any.
    pub project_id: Option<String>,
}

/// Metadata of a text file whose text is already part of the content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileMeta {
    pub name: String,
    pub bytes: u64,
}

fn base64_bytes<S: Serializer>(bytes: &[u8], s: S) -> std::result::Result<S::Ok, S::Error> {
    s.serialize_str(&STANDARD.encode(bytes))
}

/// An image stored with a message. `data` is serialised as standard base64.
///
/// [`Store::conversation_outline`] leaves `data` empty (not serialised) for
/// images that have a thumbnail; [`Store::message_images`] loads it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredImage {
    pub mime_type: String,
    #[serde(serialize_with = "base64_bytes", skip_serializing_if = "Vec::is_empty")]
    pub data: Vec<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thumb: Option<String>,
    /// Size of the image in bytes, also when `data` was left out.
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredMessage {
    pub id: String,
    pub conversation_id: String,
    pub parent_id: Option<String>,
    pub role: MessageRole,
    pub content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<FileMeta>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<StoredImage>,
    pub status: MessageStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<Value>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// A conversation with its whole message tree.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Conversation {
    pub summary: ConversationSummary,
    pub system_prompt: Option<String>,
    pub context_summary: Option<Value>,
    pub active_leaf_id: Option<String>,
    /// Every message, ordered by creation.
    pub messages: Vec<StoredMessage>,
}

/// An image to store: standard base64 without a data-URL prefix.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewImage {
    pub mime_type: String,
    pub data: String,
    #[serde(default)]
    pub thumb: Option<String>,
}

/// A message to append.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewMessage {
    /// Chosen by the UI so it can refer to the turn before the call returns;
    /// generated when absent.
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub parent_id: Option<String>,
    pub role: MessageRole,
    pub content: String,
    #[serde(default)]
    pub reasoning: Option<String>,
    #[serde(default)]
    pub files: Vec<FileMeta>,
    #[serde(default)]
    pub images: Vec<NewImage>,
    pub status: MessageStatus,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub provider_id: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub usage: Option<Value>,
}

impl NewMessage {
    /// A message with only the required fields set.
    pub fn new(
        parent_id: Option<&str>,
        role: MessageRole,
        content: &str,
        status: MessageStatus,
    ) -> Self {
        Self {
            id: None,
            parent_id: parent_id.map(str::to_owned),
            role,
            content: content.to_owned(),
            reasoning: None,
            files: Vec::new(),
            images: Vec::new(),
            status,
            error: None,
            provider_id: None,
            model: None,
            usage: None,
        }
    }
}

/// `Some(None)` for an explicit `null`, `None` for an absent field.
fn present<'de, D, T>(d: D) -> std::result::Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(d).map(Some)
}

/// Changes to a message. Absent fields stay; `null` clears `reasoning`,
/// `error` and `usage`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessagePatch {
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub reasoning: Option<Option<String>>,
    #[serde(default)]
    pub status: Option<MessageStatus>,
    #[serde(default, deserialize_with = "present")]
    pub error: Option<Option<String>>,
    #[serde(default, deserialize_with = "present")]
    pub usage: Option<Option<Value>>,
}

/// Settings of a new conversation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewConversation {
    pub provider_id: Option<String>,
    pub model: Option<String>,
    pub system_prompt: Option<String>,
    pub project_id: Option<String>,
}

/// One search result: a title match (`message_id` is `None`) or a message
/// match. `snippet` is plain text with every match wrapped in U+0001 and
/// U+0002, which never occur in it otherwise.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub conversation_id: String,
    pub title: String,
    pub message_id: Option<String>,
    pub snippet: String,
    pub updated_at: i64,
}

/// The file formats of [`Store::export_conversation`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExportFormat {
    /// The branch on screen as a readable transcript.
    Markdown,
    /// Every branch, image and field, versioned (see [`EXPORT_FORMAT`]).
    Json,
}

impl ExportFormat {
    /// The file extension, without the dot.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Markdown => "md",
            Self::Json => "json",
        }
    }
}

// ---------------------------------------------------------------------------
// Validation

/// Ids are 1 to 64 characters from `[A-Za-z0-9_-]`.
pub fn check_id(what: &str, id: &str) -> Result<()> {
    let ok = (1..=MAX_ID_LEN).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if ok {
        Ok(())
    } else {
        invalid(format!(
            "{what} must be 1-{MAX_ID_LEN} characters of A-Z, a-z, 0-9, '-' or '_'"
        ))
    }
}

pub(crate) fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// One line: control characters and runs of whitespace become one space.
fn clean_title(raw: &str) -> Result<String> {
    // Refuse oversized input before allocating anything for it.
    if raw.len() > MAX_RAW_TITLE_BYTES {
        return invalid(format!(
            "the title is longer than {MAX_TITLE_CHARS} characters"
        ));
    }
    let spaced: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let title = spaced.split_whitespace().collect::<Vec<_>>().join(" ");
    if title.is_empty() {
        return invalid("the title is empty");
    }
    if title.chars().count() > MAX_TITLE_CHARS {
        return invalid(format!(
            "the title is longer than {MAX_TITLE_CHARS} characters"
        ));
    }
    Ok(title)
}

/// Provider id and model: non-empty, no control characters, within limits.
fn check_ref(what: &str, value: &str, max: usize) -> Result<()> {
    if value.trim().is_empty() {
        return invalid(format!("{what} is empty"));
    }
    if value.chars().count() > max {
        return invalid(format!("{what} is longer than {max} characters"));
    }
    if value.chars().any(char::is_control) {
        return invalid(format!("{what} contains control characters"));
    }
    Ok(())
}

fn check_optional_ref(what: &str, value: Option<&str>, max: usize) -> Result<()> {
    value.map_or(Ok(()), |v| check_ref(what, v, max))
}

fn check_text(what: &str, text: &str, max_bytes: usize) -> Result<()> {
    if text.len() > max_bytes {
        return invalid(format!(
            "{what} is larger than {} MiB",
            max_bytes / (1024 * 1024)
        ));
    }
    Ok(())
}

fn cut_chars(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((end, _)) => text[..end].to_owned(),
        None => text.to_owned(),
    }
}

fn json_text(what: &str, value: &Value, max_bytes: usize) -> Result<String> {
    let text = serde_json::to_string(value)
        .map_err(|e| ConversationError::Invalid(format!("{what}: {e}")))?;
    if text.len() > max_bytes {
        return invalid(format!("{what} is larger than {} KiB", max_bytes / 1024));
    }
    Ok(text)
}

fn check_files(files: &[FileMeta]) -> Result<()> {
    if files.len() > MAX_FILES_PER_MESSAGE {
        return invalid(format!(
            "more than {MAX_FILES_PER_MESSAGE} files on one message"
        ));
    }
    for file in files {
        if file.name.chars().count() > MAX_FILE_NAME_CHARS {
            return invalid(format!(
                "a file name is longer than {MAX_FILE_NAME_CHARS} characters"
            ));
        }
    }
    Ok(())
}

/// A thumbnail is a base64 `data:` URL of an allowed image type.
fn check_thumb(thumb: &str) -> Result<()> {
    if thumb.len() > MAX_THUMB_BYTES {
        return invalid(format!(
            "a thumbnail is larger than {} KiB",
            MAX_THUMB_BYTES / 1024
        ));
    }
    let ok = thumb
        .strip_prefix("data:")
        .and_then(|rest| rest.split_once(";base64,"))
        .is_some_and(|(mime, data)| {
            ALLOWED_IMAGE_MIME_TYPES.contains(&mime)
                && !data.is_empty()
                && data
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
        });
    if ok {
        Ok(())
    } else {
        invalid("a thumbnail must be a base64 data URL of a PNG, JPEG, WebP or GIF image")
    }
}

/// A decoded, checked image ready to insert.
struct ImageRow {
    mime_type: String,
    data: Vec<u8>,
    thumb: Option<String>,
}

fn decode_images(role: MessageRole, images: &[NewImage]) -> Result<Vec<ImageRow>> {
    if images.is_empty() {
        return Ok(Vec::new());
    }
    if role != MessageRole::User {
        return invalid("only user messages may carry images");
    }
    if images.len() > MAX_IMAGES_PER_MESSAGE {
        return invalid(format!(
            "more than {MAX_IMAGES_PER_MESSAGE} images in one message"
        ));
    }
    images
        .iter()
        .map(|image| {
            if !ALLOWED_IMAGE_MIME_TYPES.contains(&image.mime_type.as_str()) {
                return invalid("images must be PNG, JPEG, WebP or GIF");
            }
            // Reject before decoding anything oversized.
            if image.data.len() / 4 * 3 > MAX_IMAGE_BYTES + 2 {
                return invalid(format!(
                    "an image exceeds {} MiB",
                    MAX_IMAGE_BYTES / (1024 * 1024)
                ));
            }
            let data = STANDARD
                .decode(image.data.as_bytes())
                .map_err(|_| ConversationError::Invalid("an image is not valid base64".into()))?;
            if data.is_empty() {
                return invalid("an image is empty");
            }
            if data.len() > MAX_IMAGE_BYTES {
                return invalid(format!(
                    "an image exceeds {} MiB",
                    MAX_IMAGE_BYTES / (1024 * 1024)
                ));
            }
            if let Some(thumb) = &image.thumb {
                check_thumb(thumb)?;
            }
            Ok(ImageRow {
                mime_type: image.mime_type.clone(),
                data,
                thumb: image.thumb.clone(),
            })
        })
        .collect()
}

/// A [`NewMessage`] after validation, with its id decided.
struct MessageRow {
    id: String,
    parent_id: Option<String>,
    role: MessageRole,
    content: String,
    reasoning: Option<String>,
    files: Option<String>,
    images: Vec<ImageRow>,
    status: MessageStatus,
    error: Option<String>,
    provider_id: Option<String>,
    model: Option<String>,
    usage: Option<String>,
}

fn validate_new_message(message: NewMessage) -> Result<MessageRow> {
    let id = match message.id {
        Some(id) => {
            check_id("message id", &id)?;
            id
        }
        None => new_id(),
    };
    if let Some(parent) = &message.parent_id {
        check_id("parent id", parent)?;
    }
    check_text("message content", &message.content, MAX_CONTENT_BYTES)?;
    if let Some(r) = &message.reasoning {
        check_text("reasoning", r, MAX_REASONING_BYTES)?;
    }
    check_files(&message.files)?;
    check_optional_ref(
        "providerId",
        message.provider_id.as_deref(),
        MAX_PROVIDER_ID_LEN,
    )?;
    check_optional_ref("model", message.model.as_deref(), MAX_MODEL_ID_LEN)?;
    let usage = match &message.usage {
        None | Some(Value::Null) => None,
        Some(v) => Some(json_text("usage", v, MAX_USAGE_BYTES)?),
    };
    let images = decode_images(message.role, &message.images)?;
    let files = if message.files.is_empty() {
        None
    } else {
        Some(
            serde_json::to_string(&message.files)
                .map_err(|e| ConversationError::Invalid(format!("files: {e}")))?,
        )
    };
    Ok(MessageRow {
        id,
        parent_id: message.parent_id,
        role: message.role,
        content: message.content,
        reasoning: message.reasoning,
        files,
        images,
        status: message.status,
        error: message.error.map(|e| cut_chars(&e, MAX_ERROR_CHARS)),
        provider_id: message.provider_id,
        model: message.model,
        usage,
    })
}

// ---------------------------------------------------------------------------
// Reading rows

const SUMMARY_COLUMNS: &str = "c.id, c.title, c.title_source, c.provider_id, c.model, c.pinned, \
     c.created_at, c.updated_at, \
     (SELECT COUNT(*) FROM messages m WHERE m.conversation_id = c.id), c.project_id";

fn summary_from_row(row: &Row<'_>) -> rusqlite::Result<ConversationSummary> {
    Ok(ConversationSummary {
        id: row.get(0)?,
        title: row.get(1)?,
        title_source: TitleSource::parse(&row.get::<_, String>(2)?)?,
        provider_id: row.get(3)?,
        model: row.get(4)?,
        pinned: row.get(5)?,
        created_at: row.get(6)?,
        updated_at: row.get(7)?,
        message_count: u64::try_from(row.get::<_, i64>(8)?).unwrap_or_default(),
        project_id: row.get(9)?,
    })
}

const MESSAGE_COLUMNS: &str = "id, conversation_id, parent_id, role, content, reasoning, files, \
     status, error, provider_id, model, usage, created_at, updated_at";

/// Reads a message row (without images). Unparsable JSON in `files` or
/// `usage` is dropped rather than failing the whole conversation. A
/// read-only session reports `streaming` as `interrupted`, because the
/// startup recovery could not run.
fn message_from_row(row: &Row<'_>, read_only: bool) -> rusqlite::Result<StoredMessage> {
    let files: Option<String> = row.get(6)?;
    let usage: Option<String> = row.get(11)?;
    let mut status = MessageStatus::parse(&row.get::<_, String>(7)?)?;
    if read_only && status == MessageStatus::Streaming {
        status = MessageStatus::Interrupted;
    }
    Ok(StoredMessage {
        id: row.get(0)?,
        conversation_id: row.get(1)?,
        parent_id: row.get(2)?,
        role: MessageRole::parse(&row.get::<_, String>(3)?)?,
        content: row.get(4)?,
        reasoning: row.get(5)?,
        files: files
            .and_then(|f| serde_json::from_str(&f).ok())
            .unwrap_or_default(),
        images: Vec::new(),
        status,
        error: row.get(8)?,
        provider_id: row.get(9)?,
        model: row.get(10)?,
        usage: usage.and_then(|u| serde_json::from_str(&u).ok()),
        created_at: row.get(12)?,
        updated_at: row.get(13)?,
    })
}

/// Columns read by [`image_from_row`]. With `with_data` false, the bytes of
/// images that have a thumbnail are not read (the thumbnail stands in for
/// them until [`Store::message_images`] is asked).
fn image_columns(with_data: bool) -> &'static str {
    if with_data {
        "i.message_id, i.mime_type, i.data, i.thumb, length(i.data)"
    } else {
        "i.message_id, i.mime_type, CASE WHEN i.thumb IS NULL THEN i.data ELSE X'' END, i.thumb, length(i.data)"
    }
}

fn image_from_row(row: &Row<'_>) -> rusqlite::Result<(String, StoredImage)> {
    Ok((
        row.get(0)?,
        StoredImage {
            mime_type: row.get(1)?,
            data: row.get(2)?,
            thumb: row.get(3)?,
            // `length()` of a BLOB is never negative.
            bytes: u64::try_from(row.get::<_, i64>(4)?).unwrap_or(0),
        },
    ))
}

pub(crate) fn summary(conn: &Connection, id: &str) -> Result<ConversationSummary> {
    conn.query_row(
        &format!("SELECT {SUMMARY_COLUMNS} FROM conversations c WHERE c.id = ?1"),
        [id],
        summary_from_row,
    )
    .optional()?
    .ok_or_else(|| conversation_not_found(id))
}

fn conversation_not_found(_id: &str) -> ConversationError {
    ConversationError::NotFound("the conversation does not exist".into())
}

fn message_not_found() -> ConversationError {
    ConversationError::NotFound("the message does not exist".into())
}

fn conversation_exists(conn: &Connection, id: &str) -> Result<()> {
    let found = conn
        .query_row(
            "SELECT 1 FROM conversations WHERE id = ?1",
            [id],
            |_| Ok(()),
        )
        .optional()?;
    found.ok_or_else(|| conversation_not_found(id))
}

/// The conversation a message belongs to, if the message exists.
fn message_owner(conn: &Connection, message_id: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT conversation_id FROM messages WHERE id = ?1",
            [message_id],
            |r| r.get(0),
        )
        .optional()?)
}

fn load_message(conn: &Connection, id: &str, read_only: bool) -> Result<StoredMessage> {
    let mut message = conn
        .query_row(
            &format!("SELECT {MESSAGE_COLUMNS} FROM messages WHERE id = ?1"),
            [id],
            |r| message_from_row(r, read_only),
        )
        .optional()?
        .ok_or_else(message_not_found)?;
    let mut stmt = conn.prepare(&format!(
        "SELECT {} FROM message_images i WHERE i.message_id = ?1 ORDER BY i.idx",
        image_columns(true)
    ))?;
    message.images = stmt
        .query_map([id], image_from_row)?
        .map(|r| r.map(|(_, image)| image))
        .collect::<rusqlite::Result<_>>()?;
    Ok(message)
}

/// Merges the search index segments, dropping entries of deleted rows.
fn optimize_search_index(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "INSERT INTO messages_fts (messages_fts) VALUES ('optimize');
         INSERT INTO conversation_titles_fts (conversation_titles_fts) VALUES ('optimize');",
    )
}

fn touch(conn: &Connection, conversation_id: &str, now: i64) -> Result<()> {
    conn.execute(
        "UPDATE conversations SET updated_at = ?2 WHERE id = ?1",
        params![conversation_id, now],
    )?;
    Ok(())
}

// ---------------------------------------------------------------------------
// The store API

impl Store {
    pub(crate) fn conversations_writable(&self) -> Result<()> {
        match self.history_unavailable_reason() {
            Some(reason) => Err(ConversationError::ReadOnly(reason.to_owned())),
            None => Ok(()),
        }
    }

    /// Marks every message still `streaming` as `interrupted`: Sky ended
    /// while it was being written. Runs once when the store opens; returns
    /// how many messages changed.
    pub(crate) fn recover_interrupted(&self) -> Result<usize> {
        self.conversations_writable()?;
        let now = now_millis();
        Ok(self.conn().execute(
            "UPDATE messages SET status = 'interrupted', updated_at = ?1
             WHERE status = 'streaming'",
            [now],
        )?)
    }

    /// Conversations, pinned first, then by last change (newest first,
    /// ties broken by id, descending).
    ///
    /// The first page (`before` is `None`) holds every conversation that is
    /// pinned or belongs to a project, plus up to `limit` others. Later pages
    /// hold only others, after the cursor: `before` is the `updatedAt` and
    /// `before_id` the `id` of the last conversation of the previous page.
    /// Without `before_id` the cursor is `updatedAt` alone and conversations
    /// changed in the same millisecond as the cursor are skipped (kept for
    /// callers of the original contract). `limit` is 1 to [`MAX_LIST_LIMIT`].
    pub fn list_conversations(
        &self,
        limit: usize,
        before: Option<i64>,
        before_id: Option<&str>,
    ) -> Result<Vec<ConversationSummary>> {
        if !(1..=MAX_LIST_LIMIT).contains(&limit) {
            return invalid(format!("limit must be 1-{MAX_LIST_LIMIT}"));
        }
        if let Some(id) = before_id {
            check_id("beforeId", id)?;
            if before.is_none() {
                return invalid("beforeId needs before");
            }
        }
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let order = "ORDER BY c.updated_at DESC, c.id DESC";
        let conn = self.conn();
        let mut out = Vec::new();
        match (before, before_id) {
            (None, _) => {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SUMMARY_COLUMNS} FROM conversations c 
                     WHERE c.pinned = 1 OR c.project_id IS NOT NULL
                     ORDER BY c.pinned DESC, c.updated_at DESC, c.id DESC"
                ))?;
                out.extend(
                    stmt.query_map([], summary_from_row)?
                        .collect::<rusqlite::Result<Vec<_>>>()?,
                );
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SUMMARY_COLUMNS} FROM conversations c WHERE c.pinned = 0
                     AND c.project_id IS NULL {order}
                     LIMIT ?1"
                ))?;
                out.extend(
                    stmt.query_map([limit], summary_from_row)?
                        .collect::<rusqlite::Result<Vec<_>>>()?,
                );
            }
            (Some(at), None) => {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SUMMARY_COLUMNS} FROM conversations c
                     WHERE c.pinned = 0 AND c.project_id IS NULL AND c.updated_at < ?2
                     {order} LIMIT ?1"
                ))?;
                out.extend(
                    stmt.query_map(params![limit, at], summary_from_row)?
                        .collect::<rusqlite::Result<Vec<_>>>()?,
                );
            }
            (Some(at), Some(id)) => {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SUMMARY_COLUMNS} FROM conversations c
                     WHERE c.pinned = 0 AND c.project_id IS NULL
                       AND (c.updated_at < ?2 OR (c.updated_at = ?2 AND c.id < ?3))
                     {order} LIMIT ?1"
                ))?;
                out.extend(
                    stmt.query_map(params![limit, at, id], summary_from_row)?
                        .collect::<rusqlite::Result<Vec<_>>>()?,
                );
            }
        }
        Ok(out)
    }

    /// Creates an empty conversation without a title.
    pub fn create_conversation(&self, new: NewConversation) -> Result<ConversationSummary> {
        check_optional_ref(
            "providerId",
            new.provider_id.as_deref(),
            MAX_PROVIDER_ID_LEN,
        )?;
        check_optional_ref("model", new.model.as_deref(), MAX_MODEL_ID_LEN)?;
        if let Some(prompt) = &new.system_prompt {
            if prompt.chars().count() > MAX_RECORDED_PROMPT_CHARS {
                return invalid(format!(
                    "systemPrompt must be at most {MAX_RECORDED_PROMPT_CHARS} characters"
                ));
            }
        }
        self.conversations_writable()?;
        let id = new_id();
        let now = now_millis();
        let conn = self.conn();
        if let Some(project) = &new.project_id {
            project_exists(&conn, project)?;
        }
        conn.execute(
            "INSERT INTO conversations
                 (id, title, title_source, provider_id, model, system_prompt, created_at, updated_at,
                  project_id)
             VALUES (?1, '', 'none', ?2, ?3, ?4, ?5, ?5, ?6)",
            params![
                id,
                new.provider_id,
                new.model,
                new.system_prompt,
                now,
                new.project_id
            ],
        )?;
        summary(&conn, &id)
    }

    /// The conversation with every message (all branches) and image.
    pub fn conversation(&self, id: &str) -> Result<Conversation> {
        self.load_conversation(id, true)
    }

    /// The conversation like [`Store::conversation`], but images that have a
    /// thumbnail come without their bytes (`data` empty, `bytes` set): opening
    /// a chat with many large images stays fast. [`Store::message_images`]
    /// loads them when they are needed.
    pub fn conversation_outline(&self, id: &str) -> Result<Conversation> {
        self.load_conversation(id, false)
    }

    /// The images of one message, with their bytes, in order. Empty for a
    /// message without images.
    pub fn message_images(&self, message_id: &str) -> Result<Vec<StoredImage>> {
        check_id("message id", message_id)?;
        let conn = self.conn();
        let exists: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM messages WHERE id = ?1)",
            [message_id],
            |r| r.get(0),
        )?;
        if !exists {
            return Err(message_not_found());
        }
        let mut stmt = conn.prepare(&format!(
            "SELECT {} FROM message_images i WHERE i.message_id = ?1 ORDER BY i.idx",
            image_columns(true)
        ))?;
        let images = stmt
            .query_map([message_id], image_from_row)?
            .map(|r| r.map(|(_, image)| image))
            .collect::<rusqlite::Result<_>>()?;
        Ok(images)
    }

    fn load_conversation(&self, id: &str, with_image_data: bool) -> Result<Conversation> {
        check_id("conversation id", id)?;
        let read_only = self.read_only_reason().is_some();
        let conn = self.conn();
        let summary = summary(&conn, id)?;
        let (system_prompt, context_summary, active_leaf_id): (
            Option<String>,
            Option<String>,
            Option<String>,
        ) = conn.query_row(
            "SELECT system_prompt, summary, active_leaf_id FROM conversations WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {MESSAGE_COLUMNS} FROM messages WHERE conversation_id = ?1
             ORDER BY created_at, seq"
        ))?;
        let mut messages = stmt
            .query_map([id], |r| message_from_row(r, read_only))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {}
             FROM message_images i JOIN messages m ON m.id = i.message_id
             WHERE m.conversation_id = ?1 ORDER BY i.message_id, i.idx",
            image_columns(with_image_data)
        ))?;
        let mut images: HashMap<String, Vec<StoredImage>> = HashMap::new();
        for row in stmt.query_map([id], image_from_row)? {
            let (message_id, image) = row?;
            images.entry(message_id).or_default().push(image);
        }
        for message in &mut messages {
            if let Some(list) = images.remove(&message.id) {
                message.images = list;
            }
        }
        // A leaf that no longer belongs to the conversation is not reported.
        let active_leaf_id = active_leaf_id.filter(|leaf| messages.iter().any(|m| &m.id == leaf));
        Ok(Conversation {
            summary,
            system_prompt,
            context_summary: context_summary.and_then(|s| serde_json::from_str(&s).ok()),
            active_leaf_id,
            messages,
        })
    }

    /// Adds a message, makes it the active leaf and bumps `updatedAt`. The
    /// parent, if any, must be a message of the same conversation.
    pub fn append_message(
        &self,
        conversation_id: &str,
        message: NewMessage,
    ) -> Result<StoredMessage> {
        check_id("conversation id", conversation_id)?;
        let row = validate_new_message(message)?;
        self.conversations_writable()?;
        let mut conn = self.conn();
        // IMMEDIATE: take the write lock before reading, so the checks below
        // cannot go stale under another writer.
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        conversation_exists(&tx, conversation_id)?;
        let count: i64 = tx.query_row(
            "SELECT COUNT(*) FROM messages WHERE conversation_id = ?1",
            [conversation_id],
            |r| r.get(0),
        )?;
        if usize::try_from(count).unwrap_or(usize::MAX) >= MAX_MESSAGES_PER_CONVERSATION {
            return invalid(format!(
                "a conversation holds at most {MAX_MESSAGES_PER_CONVERSATION} messages; start a new chat"
            ));
        }
        if let Some(parent) = &row.parent_id {
            match message_owner(&tx, parent)? {
                None => {
                    return Err(ConversationError::NotFound(
                        "the parent message does not exist".into(),
                    ))
                }
                Some(owner) if owner != conversation_id => {
                    return invalid("the parent message belongs to another conversation")
                }
                Some(_) => {}
            }
        }
        if message_owner(&tx, &row.id)?.is_some() {
            return invalid("a message with this id already exists");
        }
        let now = now_millis();
        tx.execute(
            "INSERT INTO messages (id, conversation_id, parent_id, role, content, reasoning, files,
                 status, error, provider_id, model, usage, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?13)",
            params![
                row.id,
                conversation_id,
                row.parent_id,
                row.role.as_str(),
                row.content,
                row.reasoning,
                row.files,
                row.status.as_str(),
                row.error,
                row.provider_id,
                row.model,
                row.usage,
                now
            ],
        )?;
        for (idx, image) in row.images.iter().enumerate() {
            tx.execute(
                "INSERT INTO message_images (message_id, idx, mime_type, data, thumb)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    row.id,
                    i64::try_from(idx).unwrap_or(i64::MAX),
                    image.mime_type,
                    image.data,
                    image.thumb
                ],
            )?;
        }
        tx.execute(
            "UPDATE conversations SET active_leaf_id = ?2, updated_at = ?3 WHERE id = ?1",
            params![conversation_id, row.id, now],
        )?;
        let stored = load_message(&tx, &row.id, false)?;
        tx.commit()?;
        Ok(stored)
    }

    /// Applies `patch` to a message and bumps the conversation's
    /// `updatedAt`. Used while a reply streams and to finish it.
    pub fn update_message(&self, id: &str, patch: MessagePatch) -> Result<StoredMessage> {
        check_id("message id", id)?;
        if let Some(content) = &patch.content {
            check_text("message content", content, MAX_CONTENT_BYTES)?;
        }
        if let Some(Some(r)) = &patch.reasoning {
            check_text("reasoning", r, MAX_REASONING_BYTES)?;
        }
        let usage = match &patch.usage {
            Some(Some(v)) if !v.is_null() => Some(Some(json_text("usage", v, MAX_USAGE_BYTES)?)),
            Some(_) => Some(None),
            None => None,
        };
        self.conversations_writable()?;
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let conversation_id = message_owner(&tx, id)?.ok_or_else(message_not_found)?;
        let now = now_millis();
        if let Some(content) = &patch.content {
            tx.execute(
                "UPDATE messages SET content = ?2 WHERE id = ?1",
                params![id, content],
            )?;
        }
        if let Some(reasoning) = &patch.reasoning {
            tx.execute(
                "UPDATE messages SET reasoning = ?2 WHERE id = ?1",
                params![id, reasoning],
            )?;
        }
        if let Some(status) = patch.status {
            tx.execute(
                "UPDATE messages SET status = ?2 WHERE id = ?1",
                params![id, status.as_str()],
            )?;
        }
        if let Some(error) = &patch.error {
            let error = error.as_deref().map(|e| cut_chars(e, MAX_ERROR_CHARS));
            tx.execute(
                "UPDATE messages SET error = ?2 WHERE id = ?1",
                params![id, error],
            )?;
        }
        if let Some(usage) = &usage {
            tx.execute(
                "UPDATE messages SET usage = ?2 WHERE id = ?1",
                params![id, usage],
            )?;
        }
        tx.execute(
            "UPDATE messages SET updated_at = ?2 WHERE id = ?1",
            params![id, now],
        )?;
        touch(&tx, &conversation_id, now)?;
        let stored = load_message(&tx, id, false)?;
        tx.commit()?;
        Ok(stored)
    }

    /// Chooses the branch on screen. `leaf_id` must be a message of the
    /// conversation; the UI passes the deepest latest descendant of the
    /// sibling the user picked. `updatedAt` does not change.
    pub fn set_active_leaf(&self, conversation_id: &str, leaf_id: &str) -> Result<()> {
        check_id("conversation id", conversation_id)?;
        check_id("leaf id", leaf_id)?;
        self.conversations_writable()?;
        let conn = self.conn();
        conversation_exists(&conn, conversation_id)?;
        if message_owner(&conn, leaf_id)?.as_deref() != Some(conversation_id) {
            return Err(message_not_found());
        }
        conn.execute(
            "UPDATE conversations SET active_leaf_id = ?2 WHERE id = ?1",
            params![conversation_id, leaf_id],
        )?;
        Ok(())
    }

    /// Sets a title the user chose. Automatic titles never replace it.
    pub fn rename_conversation(&self, id: &str, title: &str) -> Result<ConversationSummary> {
        check_id("conversation id", id)?;
        let title = clean_title(title)?;
        self.conversations_writable()?;
        let conn = self.conn();
        let changed = conn.execute(
            "UPDATE conversations SET title = ?2, title_source = ?3 WHERE id = ?1",
            params![id, title, TitleSource::User.as_str()],
        )?;
        if changed == 0 {
            return Err(conversation_not_found(id));
        }
        summary(&conn, id)
    }

    /// Sets a generated title unless the user already named the
    /// conversation; then nothing changes and the current summary returns.
    pub fn set_auto_title(&self, id: &str, title: &str) -> Result<ConversationSummary> {
        check_id("conversation id", id)?;
        let title = clean_title(title)?;
        self.conversations_writable()?;
        let conn = self.conn();
        conversation_exists(&conn, id)?;
        conn.execute(
            "UPDATE conversations SET title = ?2, title_source = ?3
             WHERE id = ?1 AND title_source <> ?4",
            params![
                id,
                title,
                TitleSource::Auto.as_str(),
                TitleSource::User.as_str()
            ],
        )?;
        summary(&conn, id)
    }

    pub fn set_pinned(&self, id: &str, pinned: bool) -> Result<ConversationSummary> {
        check_id("conversation id", id)?;
        self.conversations_writable()?;
        let conn = self.conn();
        let changed = conn.execute(
            "UPDATE conversations SET pinned = ?2 WHERE id = ?1",
            params![id, pinned],
        )?;
        if changed == 0 {
            return Err(conversation_not_found(id));
        }
        summary(&conn, id)
    }

    /// Stores the UI's context summary (compression state); `None` or JSON
    /// `null` removes it.
    pub fn set_context_summary(&self, id: &str, value: Option<&Value>) -> Result<()> {
        check_id("conversation id", id)?;
        let text = match value {
            None | Some(Value::Null) => None,
            Some(v) => Some(json_text("the context summary", v, MAX_SUMMARY_BYTES)?),
        };
        self.conversations_writable()?;
        let changed = self.conn().execute(
            "UPDATE conversations SET summary = ?2 WHERE id = ?1",
            params![id, text],
        )?;
        if changed == 0 {
            return Err(conversation_not_found(id));
        }
        Ok(())
    }

    /// Records the provider and model the conversation continues with.
    pub fn update_conversation_model(
        &self,
        id: &str,
        provider_id: &str,
        model: &str,
    ) -> Result<ConversationSummary> {
        check_id("conversation id", id)?;
        check_ref("providerId", provider_id, MAX_PROVIDER_ID_LEN)?;
        check_ref("model", model, MAX_MODEL_ID_LEN)?;
        self.conversations_writable()?;
        let conn = self.conn();
        let changed = conn.execute(
            "UPDATE conversations SET provider_id = ?2, model = ?3 WHERE id = ?1",
            params![id, provider_id, model],
        )?;
        if changed == 0 {
            return Err(conversation_not_found(id));
        }
        summary(&conn, id)
    }

    /// Deletes a conversation with its messages, images and index entries.
    /// With `secure_delete` the freed pages are zeroed. The search index
    /// keeps the deleted words in its segments until they are merged; that
    /// compaction (`optimize`) rewrites the whole index, so it runs here
    /// only while the history is small (at most
    /// `FTS_OPTIMIZE_MAX_MESSAGES` messages left), and always on
    /// [`Store::delete_all_conversations`].
    pub fn delete_conversation(&self, id: &str) -> Result<()> {
        check_id("conversation id", id)?;
        self.conversations_writable()?;
        let conn = self.conn();
        let changed = conn.execute("DELETE FROM conversations WHERE id = ?1", [id])?;
        if changed == 0 {
            return Err(conversation_not_found(id));
        }
        // Best effort: the delete itself is committed.
        let remaining: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM (SELECT 1 FROM messages LIMIT ?1)",
                [FTS_OPTIMIZE_MAX_MESSAGES + 1],
                |r| r.get(0),
            )
            .unwrap_or(i64::MAX);
        if remaining <= FTS_OPTIMIZE_MAX_MESSAGES {
            let _ = optimize_search_index(&conn);
        }
        Ok(())
    }

    /// Deletes every conversation; returns how many there were. Afterwards
    /// the search indexes are compacted and the file is vacuumed, so the
    /// deleted text leaves the index and the file shrinks. Those two steps
    /// are best effort: the deletion is already committed.
    pub fn delete_all_conversations(&self) -> Result<u64> {
        self.conversations_writable()?;
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        // Emptying the title index first keeps the per-row delete trigger
        // from scanning it once per conversation.
        tx.execute("DELETE FROM conversation_titles_fts", [])?;
        let n = tx.execute("DELETE FROM conversations", [])?;
        tx.commit()?;
        // VACUUM cannot run inside a transaction.
        let _ = optimize_search_index(&conn);
        let _ = conn.execute_batch("VACUUM");
        Ok(u64::try_from(n).unwrap_or(u64::MAX))
    }

    /// Full-text search over titles and message text. The query is plain
    /// text (never FTS syntax); title hits come first, then message hits by
    /// relevance. An empty query finds nothing.
    pub fn search_conversations(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>> {
        search::search(&self.conn(), query, limit)
    }

    /// The conversation as the text of an export file, with its title (for
    /// a file name). Works in a read-only session too.
    pub fn export_conversation(&self, id: &str, format: ExportFormat) -> Result<(String, String)> {
        let conversation = self.conversation(id)?;
        let now = now_millis();
        let text = match format {
            ExportFormat::Markdown => export_markdown(&conversation, now),
            ExportFormat::Json => export_json(&conversation, now)?,
        };
        Ok((conversation.summary.title, text))
    }
}
