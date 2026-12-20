//! Turning a stored conversation into a file the user keeps.
//!
//! - Markdown: the branch on screen only (root to the active leaf), meant to
//!   be read. Reasoning and image bytes are left out; attachments are named.
//! - JSON: everything (all branches, reasoning, usage, images as base64),
//!   tagged with [`EXPORT_FORMAT`] and [`EXPORT_VERSION`] so a later import
//!   can recognise it.

use std::collections::HashMap;
use std::fmt::Write as _;

use serde_json::json;

use super::{Conversation, ConversationError, MessageRole, MessageStatus, StoredMessage};

/// The `format` field of a JSON export.
pub const EXPORT_FORMAT: &str = "sky.conversation";
/// The `version` field of a JSON export. Bump it when the shape changes.
pub const EXPORT_VERSION: u32 = 1;

/// Shown when a conversation has no title yet.
const UNTITLED: &str = "Untitled chat";

/// The messages of the active branch, root first. Without an active leaf
/// the branch ends at the newest message.
pub fn active_branch(conversation: &Conversation) -> Vec<&StoredMessage> {
    let by_id: HashMap<&str, &StoredMessage> = conversation
        .messages
        .iter()
        .map(|m| (m.id.as_str(), m))
        .collect();
    let leaf = conversation
        .active_leaf_id
        .as_deref()
        .and_then(|id| by_id.get(id).copied())
        .or_else(|| conversation.messages.last());
    let mut path = Vec::new();
    let mut next = leaf;
    // The schema makes cycles impossible; the bound keeps a damaged file
    // from looping forever.
    while let Some(message) = next {
        if path.len() >= conversation.messages.len() {
            break;
        }
        path.push(message);
        next = message
            .parent_id
            .as_deref()
            .and_then(|id| by_id.get(id).copied());
    }
    path.reverse();
    path
}

/// `2026-12-20 09:30 UTC` for unix milliseconds (proleptic Gregorian).
pub(super) fn utc_minutes(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let days = secs.div_euclid(86_400);
    let of_day = secs.rem_euclid(86_400);
    // Civil date from days since 1970-01-01, using 400-year eras that
    // start on 1 March so leap days fall at the end of a year.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let mp = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02} UTC",
        of_day / 3600,
        of_day % 3600 / 60
    )
}

fn heading(message: &StoredMessage) -> String {
    match message.role {
        MessageRole::User => "You".to_owned(),
        MessageRole::System => "System".to_owned(),
        MessageRole::Assistant => match &message.model {
            Some(model) => format!("Sky · {model}"),
            None => "Sky".to_owned(),
        },
    }
}

fn status_note(message: &StoredMessage) -> Option<String> {
    match message.status {
        MessageStatus::Complete => None,
        MessageStatus::Streaming => Some("*The reply was still being written.*".into()),
        MessageStatus::Cancelled => Some("*The reply was stopped.*".into()),
        MessageStatus::Interrupted => Some("*The reply was interrupted.*".into()),
        MessageStatus::Error => Some(match &message.error {
            Some(e) => format!("*The reply failed: {}*", one_line(e)),
            None => "*The reply failed.*".into(),
        }),
    }
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A readable Markdown transcript of the active branch.
pub fn export_markdown(conversation: &Conversation, exported_at: i64) -> String {
    let summary = &conversation.summary;
    let title = if summary.title.is_empty() {
        UNTITLED
    } else {
        &summary.title
    };
    let mut out = String::new();
    let _ = writeln!(out, "# {}\n", one_line(title));
    let _ = write!(out, "Exported from Sky on {}", utc_minutes(exported_at));
    if let Some(model) = &summary.model {
        let _ = write!(out, " · Model: {}", one_line(model));
    }
    out.push_str("\n\n");
    if let Some(prompt) = conversation
        .system_prompt
        .as_deref()
        .filter(|p| !p.trim().is_empty())
    {
        out.push_str("**System prompt**\n\n");
        for line in prompt.lines() {
            let _ = writeln!(out, "> {line}");
        }
        out.push('\n');
    }
    for message in active_branch(conversation) {
        let _ = writeln!(out, "---\n\n### {}\n", heading(message));
        if !message.content.is_empty() {
            out.push_str(message.content.trim_end());
            out.push_str("\n\n");
        }
        if !message.files.is_empty() {
            let names: Vec<String> = message
                .files
                .iter()
                .map(|f| format!("{} ({} bytes)", one_line(&f.name), f.bytes))
                .collect();
            let _ = writeln!(out, "*Attached files: {}*\n", names.join(", "));
        }
        match message.images.len() {
            0 => {}
            1 => out.push_str("*1 image attached (not included in this export).*\n\n"),
            n => {
                let _ = writeln!(
                    out,
                    "*{n} images attached (not included in this export).*\n"
                );
            }
        }
        if let Some(note) = status_note(message) {
            out.push_str(&note);
            out.push_str("\n\n");
        }
    }
    let trimmed = out.trim_end().len();
    out.truncate(trimmed);
    out.push('\n');
    out
}

/// The whole conversation as versioned, pretty-printed JSON.
pub fn export_json(
    conversation: &Conversation,
    exported_at: i64,
) -> Result<String, ConversationError> {
    let summary = &conversation.summary;
    let document = json!({
        "format": EXPORT_FORMAT,
        "version": EXPORT_VERSION,
        "exportedAt": exported_at,
        "conversation": {
            "id": summary.id,
            "title": summary.title,
            "titleSource": summary.title_source,
            "providerId": summary.provider_id,
            "model": summary.model,
            "pinned": summary.pinned,
            "createdAt": summary.created_at,
            "updatedAt": summary.updated_at,
            "systemPrompt": conversation.system_prompt,
            "contextSummary": conversation.context_summary,
            "activeLeafId": conversation.active_leaf_id,
        },
        "messages": conversation.messages,
    });
    serde_json::to_string_pretty(&document)
        .map_err(|e| ConversationError::Database(format!("the export could not be built: {e}")))
}

#[cfg(test)]
mod tests {
    use super::utc_minutes;

    #[test]
    fn utc_dates_are_correct_around_leap_days_and_the_epoch() {
        assert_eq!(utc_minutes(0), "1970-01-01 00:00 UTC");
        assert_eq!(utc_minutes(951_782_400_000), "2000-02-29 00:00 UTC");
        assert_eq!(utc_minutes(1_766_225_400_000), "2025-12-20 10:10 UTC");
        assert_eq!(utc_minutes(1_798_761_599_000), "2026-12-31 23:59 UTC");
        assert_eq!(utc_minutes(-60_000), "1969-12-31 23:59 UTC");
    }
}
