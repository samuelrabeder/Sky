use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use rusqlite::{params, Connection};
use serde_json::json;

use super::*;
use crate::db::MIGRATIONS;

fn store() -> Store {
    Store::open_in_memory().store
}

fn conv(store: &Store) -> String {
    store
        .create_conversation(NewConversation {
            provider_id: Some("ollama".into()),
            model: Some("llama3".into()),
            system_prompt: None,
            project_id: None,
        })
        .unwrap()
        .id
}

fn msg(parent: Option<&str>, role: MessageRole, content: &str) -> NewMessage {
    NewMessage::new(parent, role, content, MessageStatus::Complete)
}

fn append(store: &Store, c: &str, parent: Option<&str>, role: MessageRole, text: &str) -> String {
    store.append_message(c, msg(parent, role, text)).unwrap().id
}

fn png(extra: usize) -> Vec<u8> {
    let mut bytes = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    bytes.extend((0..extra).map(|i| (i % 251) as u8));
    bytes
}

fn image(bytes: &[u8]) -> NewImage {
    NewImage {
        mime_type: "image/png".into(),
        data: STANDARD.encode(bytes),
        thumb: None,
    }
}

fn is_invalid<T: std::fmt::Debug>(r: Result<T>) -> bool {
    matches!(r, Err(ConversationError::Invalid(_)))
}

fn is_not_found<T: std::fmt::Debug>(r: Result<T>) -> bool {
    matches!(r, Err(ConversationError::NotFound(_)))
}

fn is_read_only<T: std::fmt::Debug>(r: Result<T>) -> bool {
    matches!(r, Err(ConversationError::ReadOnly(_)))
}

fn sleep_ms() {
    std::thread::sleep(std::time::Duration::from_millis(3));
}

// ---------------------------------------------------------------------------
// Conversations

#[test]
fn a_new_conversation_is_empty_and_untitled() {
    let s = store();
    let summary = s
        .create_conversation(NewConversation {
            provider_id: Some("ollama".into()),
            model: Some("llama3".into()),
            system_prompt: Some("Be brief.".into()),
            project_id: None,
        })
        .unwrap();
    assert_eq!(summary.title, "");
    assert_eq!(summary.title_source, TitleSource::None);
    assert_eq!(summary.message_count, 0);
    assert!(!summary.pinned);
    assert_eq!(summary.created_at, summary.updated_at);
    assert!(uuid::Uuid::parse_str(&summary.id).is_ok());
    check_id("id", &summary.id).unwrap();
    let full = s.conversation(&summary.id).unwrap();
    assert_eq!(full.system_prompt.as_deref(), Some("Be brief."));
    assert_eq!(full.active_leaf_id, None);
    assert_eq!(full.context_summary, None);
    assert!(full.messages.is_empty());
}

#[test]
fn create_validates_provider_model_and_prompt() {
    let s = store();
    let with = |p: Option<&str>, m: Option<&str>, sp: Option<String>| {
        s.create_conversation(NewConversation {
            provider_id: p.map(Into::into),
            model: m.map(Into::into),
            system_prompt: sp,
            project_id: None,
        })
    };
    assert!(with(None, None, None).is_ok());
    assert!(is_invalid(with(Some(" "), None, None)));
    assert!(is_invalid(with(Some("a\nb"), None, None)));
    assert!(is_invalid(with(None, Some(&"m".repeat(257)), None)));
    assert!(is_invalid(with(
        None,
        None,
        Some("x".repeat(MAX_RECORDED_PROMPT_CHARS + 1))
    )));
}

#[test]
fn list_puts_pinned_first_then_newest_and_pages_with_a_cursor() {
    let s = store();
    let a = conv(&s);
    sleep_ms();
    let b = conv(&s);
    sleep_ms();
    let c = conv(&s);
    sleep_ms();
    s.set_pinned(&a, true).unwrap();
    let ids = |list: Vec<ConversationSummary>| list.into_iter().map(|c| c.id).collect::<Vec<_>>();
    assert_eq!(
        ids(s.list_conversations(10, None, None).unwrap()),
        [a.clone(), c.clone(), b.clone()]
    );
    // A message moves a conversation up.
    append(&s, &b, None, MessageRole::User, "hi");
    assert_eq!(
        ids(s.list_conversations(10, None, None).unwrap()),
        [a.clone(), b.clone(), c.clone()]
    );
    // The limit counts unpinned conversations; pinned ones come on top.
    assert_eq!(
        ids(s.list_conversations(1, None, None).unwrap()),
        [a.clone(), b.clone()]
    );
    let b_updated = s.conversation(&b).unwrap().summary.updated_at;
    // The next page: unpinned and older than the last one seen.
    assert_eq!(
        ids(s.list_conversations(10, Some(b_updated), None).unwrap()),
        std::slice::from_ref(&c)
    );
    assert!(is_invalid(s.list_conversations(0, None, None)));
    assert!(is_invalid(s.list_conversations(
        MAX_LIST_LIMIT + 1,
        None,
        None
    )));
    assert!(s.list_conversations(MAX_LIST_LIMIT, None, None).is_ok());
}

#[test]
fn the_first_page_holds_every_pinned_conversation() {
    let s = store();
    let pinned: Vec<String> = (0..5).map(|_| conv(&s)).collect();
    for id in &pinned {
        s.set_pinned(id, true).unwrap();
    }
    let unpinned: Vec<String> = (0..3).map(|_| conv(&s)).collect();
    let page = s.list_conversations(2, None, None).unwrap();
    assert_eq!(page.len(), 7, "5 pinned + 2 unpinned");
    assert!(page[..5].iter().all(|c| c.pinned));
    assert!(page[5..].iter().all(|c| !c.pinned));
    let last = page.last().unwrap();
    let next = s
        .list_conversations(2, Some(last.updated_at), Some(&last.id))
        .unwrap();
    assert_eq!(next.len(), 1);
    assert!(!next[0].pinned);
    let mut seen: Vec<String> = page[5..]
        .iter()
        .chain(&next)
        .map(|c| c.id.clone())
        .collect();
    seen.sort();
    let mut expected = unpinned.clone();
    expected.sort();
    assert_eq!(seen, expected);
}

#[test]
fn paging_with_ties_on_updated_at_skips_and_repeats_nothing() {
    let s = store();
    let ids: Vec<String> = (0..7).map(|_| conv(&s)).collect();
    // Everything changed in the same millisecond.
    s.with_conn(|conn| {
        conn.execute("UPDATE conversations SET updated_at = 1000", [])
            .unwrap()
    });
    let mut seen = Vec::new();
    let mut page = s.list_conversations(3, None, None).unwrap();
    while !page.is_empty() {
        seen.extend(page.iter().map(|c| c.id.clone()));
        let last = page.last().unwrap().clone();
        page = s
            .list_conversations(3, Some(last.updated_at), Some(&last.id))
            .unwrap();
    }
    assert_eq!(seen.len(), 7);
    // Deterministic: id descending within the same millisecond.
    let mut expected = ids.clone();
    expected.sort();
    expected.reverse();
    assert_eq!(seen, expected);
    // The same call gives the same page.
    assert_eq!(
        s.list_conversations(3, None, None).unwrap(),
        s.list_conversations(3, None, None).unwrap()
    );
    // `beforeId` needs `before` and must be an id.
    assert!(is_invalid(s.list_conversations(3, None, Some("x"))));
    assert!(is_invalid(s.list_conversations(
        3,
        Some(1),
        Some("not an id")
    )));
}

#[test]
fn titles_rename_auto_title_and_limits() {
    let s = store();
    let c = conv(&s);
    let t = s.set_auto_title(&c, "  Trip\n planning\t ").unwrap();
    assert_eq!(t.title, "Trip planning");
    assert_eq!(t.title_source, TitleSource::Auto);
    let t = s.set_auto_title(&c, "Better").unwrap();
    assert_eq!(
        (t.title.as_str(), t.title_source),
        ("Better", TitleSource::Auto)
    );
    let t = s.rename_conversation(&c, "Mine").unwrap();
    assert_eq!(
        (t.title.as_str(), t.title_source),
        ("Mine", TitleSource::User)
    );
    // An automatic title never replaces the user's.
    let t = s.set_auto_title(&c, "Generated").unwrap();
    assert_eq!(
        (t.title.as_str(), t.title_source),
        ("Mine", TitleSource::User)
    );

    let max = "é".repeat(MAX_TITLE_CHARS);
    assert_eq!(s.rename_conversation(&c, &max).unwrap().title, max);
    assert!(is_invalid(
        s.rename_conversation(&c, &"é".repeat(MAX_TITLE_CHARS + 1))
    ));
    assert!(is_invalid(s.rename_conversation(&c, " \n ")));
    assert!(is_not_found(s.rename_conversation("missing", "x")));
    assert!(is_not_found(s.set_auto_title("missing", "x")));
    assert!(is_invalid(s.rename_conversation("../x", "x")));
}

#[test]
fn oversized_titles_are_refused_before_clean_up() {
    let s = store();
    let c = conv(&s);
    assert!(is_invalid(
        s.rename_conversation(&c, &" ".repeat(MAX_RAW_TITLE_BYTES + 1))
    ));
    assert!(is_invalid(s.set_auto_title(&c, &"x".repeat(1_000_000))));
    // Whitespace that collapses away still fits under the raw limit.
    let padded = format!("{}Title{}", " ".repeat(1000), " ".repeat(1000));
    assert_eq!(s.rename_conversation(&c, &padded).unwrap().title, "Title");
}

#[test]
fn pin_model_and_context_summary() {
    let s = store();
    let c = conv(&s);
    assert!(s.set_pinned(&c, true).unwrap().pinned);
    assert!(!s.set_pinned(&c, false).unwrap().pinned);
    let m = s.update_conversation_model(&c, "openai", "gpt-x").unwrap();
    assert_eq!(m.provider_id.as_deref(), Some("openai"));
    assert_eq!(m.model.as_deref(), Some("gpt-x"));
    assert!(is_invalid(s.update_conversation_model(&c, "", "m")));
    assert!(is_not_found(s.update_conversation_model("nope", "p", "m")));

    let summary = json!({ "upTo": "m1", "text": "earlier: ü", "tokens": 12 });
    s.set_context_summary(&c, Some(&summary)).unwrap();
    assert_eq!(s.conversation(&c).unwrap().context_summary, Some(summary));
    s.set_context_summary(&c, Some(&Value::Null)).unwrap();
    assert_eq!(s.conversation(&c).unwrap().context_summary, None);
    let big = json!("x".repeat(MAX_SUMMARY_BYTES));
    assert!(is_invalid(s.set_context_summary(&c, Some(&big))));
    assert!(is_not_found(s.set_context_summary("nope", None)));
    assert!(is_not_found(s.set_pinned("nope", true)));
}

#[test]
fn unknown_ids_are_not_found_and_malformed_ids_are_invalid() {
    let s = store();
    assert!(is_not_found(s.conversation("missing")));
    assert!(is_not_found(s.delete_conversation("missing")));
    assert!(is_not_found(
        s.append_message("missing", msg(None, MessageRole::User, "x"))
    ));
    assert!(is_not_found(
        s.update_message("missing", MessagePatch::default())
    ));
    for bad in ["", "a b", "a/b", "ä", &"x".repeat(65), "x'--"] {
        assert!(is_invalid(s.conversation(bad)), "{bad:?}");
    }
    assert!(check_id("x", &"x".repeat(64)).is_ok());
    assert!(check_id("x", "Az09_-").is_ok());
}

// ---------------------------------------------------------------------------
// Messages and branches

#[test]
fn appending_sets_the_active_leaf_and_bumps_updated_at() {
    let s = store();
    let c = conv(&s);
    let before = s.conversation(&c).unwrap().summary.updated_at;
    sleep_ms();
    let mut first = msg(None, MessageRole::User, "Hello");
    first.id = Some("turn-1".into());
    let stored = s.append_message(&c, first).unwrap();
    assert_eq!(stored.id, "turn-1");
    assert_eq!(stored.conversation_id, c);
    assert_eq!(stored.status, MessageStatus::Complete);
    let reply = append(&s, &c, Some("turn-1"), MessageRole::Assistant, "Hi!");
    let full = s.conversation(&c).unwrap();
    assert_eq!(full.active_leaf_id.as_deref(), Some(reply.as_str()));
    assert_eq!(full.summary.message_count, 2);
    assert!(full.summary.updated_at > before);
    assert_eq!(full.messages[0].id, "turn-1");
    assert_eq!(full.messages[1].parent_id.as_deref(), Some("turn-1"));
}

#[test]
fn append_rejects_bad_parents_and_duplicate_ids() {
    let s = store();
    let c1 = conv(&s);
    let c2 = conv(&s);
    let m1 = append(&s, &c1, None, MessageRole::User, "x");
    // Parent in another conversation.
    assert!(is_invalid(
        s.append_message(&c2, msg(Some(&m1), MessageRole::User, "y"))
    ));
    assert!(is_not_found(s.append_message(
        &c2,
        msg(Some("ghost"), MessageRole::User, "y")
    )));
    let mut dup = msg(None, MessageRole::User, "z");
    dup.id = Some(m1.clone());
    assert!(is_invalid(s.append_message(&c2, dup)));
    let mut bad = msg(None, MessageRole::User, "z");
    bad.id = Some("no spaces".into());
    assert!(is_invalid(s.append_message(&c2, bad)));
    assert_eq!(s.conversation(&c2).unwrap().summary.message_count, 0);
}

#[test]
fn edits_and_regenerations_are_siblings_and_the_active_leaf_picks_the_branch() {
    let s = store();
    let c = conv(&s);
    let u1 = append(&s, &c, None, MessageRole::User, "Question");
    let a1 = append(&s, &c, Some(&u1), MessageRole::Assistant, "Answer one");
    // Regenerate: a sibling of a1.
    let a2 = append(&s, &c, Some(&u1), MessageRole::Assistant, "Answer two");
    // Edit of the first user message: a new root sibling with its own reply.
    let u2 = append(&s, &c, None, MessageRole::User, "Edited question");
    let a3 = append(&s, &c, Some(&u2), MessageRole::Assistant, "Answer three");

    let full = s.conversation(&c).unwrap();
    assert_eq!(full.messages.len(), 5);
    assert_eq!(full.active_leaf_id.as_deref(), Some(a3.as_str()));
    let path = |full: &Conversation| {
        active_branch(full)
            .iter()
            .map(|m| m.id.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(path(&full), [u2.clone(), a3.clone()]);
    let siblings: Vec<_> = full
        .messages
        .iter()
        .filter(|m| m.parent_id.as_deref() == Some(u1.as_str()))
        .map(|m| m.id.clone())
        .collect();
    assert_eq!(siblings, [a1.clone(), a2.clone()]);

    s.set_active_leaf(&c, &a1).unwrap();
    assert_eq!(path(&s.conversation(&c).unwrap()), [u1.clone(), a1.clone()]);
    s.set_active_leaf(&c, &a2).unwrap();
    assert_eq!(path(&s.conversation(&c).unwrap()), [u1.clone(), a2.clone()]);

    let other = conv(&s);
    let foreign = append(&s, &other, None, MessageRole::User, "elsewhere");
    assert!(is_not_found(s.set_active_leaf(&c, &foreign)));
    assert!(is_not_found(s.set_active_leaf(&c, "ghost")));
    assert!(is_not_found(s.set_active_leaf("ghost", &a1)));
    assert_eq!(path(&s.conversation(&c).unwrap()), [u1.clone(), a2.clone()]);
}

#[test]
fn streaming_messages_are_patched_and_finished() {
    let s = store();
    let c = conv(&s);
    let u = append(&s, &c, None, MessageRole::User, "Tell me");
    let mut reply = NewMessage::new(
        Some(&u),
        MessageRole::Assistant,
        "",
        MessageStatus::Streaming,
    );
    reply.provider_id = Some("ollama".into());
    reply.model = Some("llama3".into());
    let r = s.append_message(&c, reply).unwrap();
    assert_eq!(r.status, MessageStatus::Streaming);

    let partial: MessagePatch = serde_json::from_value(json!({ "content": "Once" })).unwrap();
    let m = s.update_message(&r.id, partial).unwrap();
    assert_eq!(m.content, "Once");
    assert_eq!(m.status, MessageStatus::Streaming);

    let done: MessagePatch = serde_json::from_value(json!({
        "content": "Once upon a time",
        "reasoning": "thinking…",
        "status": "complete",
        "usage": { "promptTokens": 3, "completionTokens": 4 }
    }))
    .unwrap();
    let m = s.update_message(&r.id, done).unwrap();
    assert_eq!(m.content, "Once upon a time");
    assert_eq!(m.reasoning.as_deref(), Some("thinking…"));
    assert_eq!(m.status, MessageStatus::Complete);
    assert_eq!(
        m.usage,
        Some(json!({ "promptTokens": 3, "completionTokens": 4 }))
    );
    assert_eq!(m.model.as_deref(), Some("llama3"));
    assert!(m.updated_at >= m.created_at);

    // Absent fields stay; null clears.
    let clear: MessagePatch =
        serde_json::from_value(json!({ "reasoning": null, "usage": null })).unwrap();
    let m = s.update_message(&r.id, clear).unwrap();
    assert_eq!(m.reasoning, None);
    assert_eq!(m.usage, None);
    assert_eq!(m.content, "Once upon a time");

    let failed: MessagePatch =
        serde_json::from_value(json!({ "status": "error", "error": "e".repeat(5000) })).unwrap();
    let m = s.update_message(&r.id, failed).unwrap();
    assert_eq!(m.status, MessageStatus::Error);
    assert_eq!(m.error.unwrap().chars().count(), MAX_ERROR_CHARS);

    let too_big = MessagePatch {
        content: Some("x".repeat(MAX_CONTENT_BYTES + 1)),
        ..MessagePatch::default()
    };
    assert!(is_invalid(s.update_message(&r.id, too_big)));
    let bad: std::result::Result<MessagePatch, _> =
        serde_json::from_value(json!({ "status": "done" }));
    assert!(bad.is_err());
}

#[test]
fn content_files_and_usage_limits() {
    let s = store();
    let c = conv(&s);
    let exact = msg(None, MessageRole::User, &"x".repeat(MAX_CONTENT_BYTES));
    assert!(s.append_message(&c, exact).is_ok());
    let over = msg(None, MessageRole::User, &"x".repeat(MAX_CONTENT_BYTES + 1));
    assert!(is_invalid(s.append_message(&c, over)));

    let mut files = msg(None, MessageRole::User, "with files");
    files.files = vec![FileMeta {
        name: "notes.md".into(),
        bytes: 42,
    }];
    let stored = s.append_message(&c, files).unwrap();
    assert_eq!(stored.files[0].name, "notes.md");
    let mut many = msg(None, MessageRole::User, "x");
    many.files = (0..=MAX_FILES_PER_MESSAGE)
        .map(|i| FileMeta {
            name: format!("{i}.txt"),
            bytes: 1,
        })
        .collect();
    assert!(is_invalid(s.append_message(&c, many)));

    let mut usage = msg(None, MessageRole::Assistant, "x");
    usage.usage = Some(json!("u".repeat(MAX_USAGE_BYTES)));
    assert!(is_invalid(s.append_message(&c, usage)));
}

// ---------------------------------------------------------------------------
// Images

#[test]
fn images_are_stored_as_bytes_and_returned_as_base64() {
    let s = store();
    let c = conv(&s);
    let bytes = png(1000);
    let mut m = msg(None, MessageRole::User, "look");
    let mut first = image(&bytes);
    first.thumb = Some(format!(
        "data:image/png;base64,{}",
        STANDARD.encode(png(10))
    ));
    m.images = vec![first, image(&png(5))];
    let stored = s.append_message(&c, m).unwrap();
    assert_eq!(stored.images.len(), 2);
    assert_eq!(stored.images[0].data, bytes);
    assert!(stored.images[0].thumb.is_some());

    let (kind, len): (String, i64) = s.with_conn(|conn| {
        conn.query_row(
            "SELECT typeof(data), length(data) FROM message_images WHERE idx = 0",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap()
    });
    assert_eq!(kind, "blob");
    assert_eq!(len, i64::try_from(bytes.len()).unwrap());

    let full = s.conversation(&c).unwrap();
    let wire = serde_json::to_value(&full.messages[0]).unwrap();
    assert_eq!(wire["images"][0]["mimeType"], "image/png");
    assert_eq!(wire["images"][0]["data"], STANDARD.encode(&bytes));
    assert!(wire["images"][1].get("thumb").is_none());
}

#[test]
fn the_outline_leaves_out_image_bytes_that_a_thumbnail_stands_in_for() {
    let s = store();
    let c = conv(&s);
    let big = png(5000);
    let small = png(7);
    let mut m = msg(None, MessageRole::User, "look");
    let mut thumbed = image(&big);
    thumbed.thumb = Some(format!(
        "data:image/png;base64,{}",
        STANDARD.encode(png(10))
    ));
    m.images = vec![thumbed, image(&small)];
    let id = s.append_message(&c, m).unwrap().id;
    append(&s, &c, Some(&id), MessageRole::Assistant, "nice");

    let outline = s.conversation_outline(&c).unwrap();
    let images = &outline.messages[0].images;
    assert!(images[0].data.is_empty());
    assert_eq!(images[0].bytes, big.len() as u64);
    assert!(images[0].thumb.is_some());
    // Without a thumbnail there is nothing else to show: the bytes come along.
    assert_eq!(images[1].data, small);
    assert_eq!(images[1].bytes, small.len() as u64);
    let wire = serde_json::to_value(&outline.messages[0]).unwrap();
    assert!(wire["images"][0].get("data").is_none());
    assert_eq!(wire["images"][0]["bytes"], big.len());
    assert_eq!(wire["images"][1]["data"], STANDARD.encode(&small));

    // Everything else matches the full conversation.
    let mut full = s.conversation(&c).unwrap();
    assert_eq!(full.messages[0].images[0].data, big);
    full.messages[0].images[0].data.clear();
    assert_eq!(full, outline);

    let loaded = s.message_images(&id).unwrap();
    assert_eq!(loaded.len(), 2);
    assert_eq!(loaded[0].data, big);
    assert_eq!(loaded[1].data, small);
    assert_eq!(loaded[0].bytes, big.len() as u64);
}

#[test]
fn message_images_checks_the_message() {
    let s = store();
    let c = conv(&s);
    let plain = append(&s, &c, None, MessageRole::User, "no pictures");
    assert!(s.message_images(&plain).unwrap().is_empty());
    assert!(is_not_found(s.message_images("missing")));
    assert!(is_invalid(s.message_images("")));
    assert!(is_invalid(s.message_images(&"x".repeat(65))));
}

#[test]
fn image_rules_are_enforced() {
    let s = store();
    let c = conv(&s);
    let with = |role: MessageRole, images: Vec<NewImage>| {
        let mut m = msg(None, role, "x");
        m.images = images;
        s.append_message(&c, m)
    };
    assert!(with(
        MessageRole::User,
        vec![image(&png(1)); MAX_IMAGES_PER_MESSAGE]
    )
    .is_ok());
    assert!(is_invalid(with(
        MessageRole::User,
        vec![image(&png(1)); MAX_IMAGES_PER_MESSAGE + 1]
    )));
    assert!(is_invalid(with(
        MessageRole::Assistant,
        vec![image(&png(1))]
    )));
    let mut svg = image(&png(1));
    svg.mime_type = "image/svg+xml".into();
    assert!(is_invalid(with(MessageRole::User, vec![svg])));
    let mut not_base64 = image(&png(1));
    not_base64.data = "***".into();
    assert!(is_invalid(with(MessageRole::User, vec![not_base64])));
    let mut empty = image(&png(1));
    empty.data = String::new();
    assert!(is_invalid(with(MessageRole::User, vec![empty])));
    let huge = vec![0u8; MAX_IMAGE_BYTES + 1];
    assert!(is_invalid(with(MessageRole::User, vec![image(&huge)])));
    for thumb in [
        "javascript:alert(1)".to_owned(),
        "data:text/html;base64,PGI+".to_owned(),
        "data:image/png;base64,".to_owned(),
        "data:image/png;base64,<svg>".to_owned(),
        format!("data:image/png;base64,{}", "A".repeat(MAX_THUMB_BYTES)),
    ] {
        let mut i = image(&png(1));
        i.thumb = Some(thumb.clone());
        assert!(is_invalid(with(MessageRole::User, vec![i])), "{thumb:.40}");
    }
    // Nothing of the rejected messages was stored.
    assert_eq!(s.conversation(&c).unwrap().summary.message_count, 1);
}

// ---------------------------------------------------------------------------
// Deleting

#[test]
fn deleting_a_conversation_cascades_to_messages_images_and_the_index() {
    let s = store();
    let keep = conv(&s);
    append(&s, &keep, None, MessageRole::User, "kept banana");
    let c = conv(&s);
    s.rename_conversation(&c, "Banana bread").unwrap();
    let u = append(&s, &c, None, MessageRole::User, "banana recipe");
    let mut with_image = msg(Some(&u), MessageRole::User, "photo");
    with_image.images = vec![image(&png(4))];
    s.append_message(&c, with_image).unwrap();
    assert_eq!(s.search_conversations("banana", 10).unwrap().len(), 3);

    s.delete_conversation(&c).unwrap();
    let count = |table: &str| -> i64 {
        s.with_conn(|conn| {
            conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
                .unwrap()
        })
    };
    assert_eq!(count("messages"), 1);
    assert_eq!(count("message_images"), 0);
    assert_eq!(count("conversation_titles_fts"), 1);
    let hits = s.search_conversations("banana", 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].conversation_id, keep);
    // The external-content index is consistent with its table.
    s.with_conn(|conn| {
        conn.execute(
            "INSERT INTO messages_fts (messages_fts, rank) VALUES ('integrity-check', 1)",
            [],
        )
        .unwrap();
    });
    assert!(is_not_found(s.conversation(&c)));
}

#[test]
fn a_message_with_replies_cannot_be_deleted_on_its_own() {
    // `parent_id` does not cascade (a long chain would exceed SQLite's
    // trigger depth); messages leave together with their conversation.
    let s = store();
    let c = conv(&s);
    let u = append(&s, &c, None, MessageRole::User, "root");
    let a = append(&s, &c, Some(&u), MessageRole::Assistant, "child");
    let mut deeper = msg(Some(&a), MessageRole::User, "grandchild");
    deeper.images = vec![image(&png(2))];
    let leaf = s.append_message(&c, deeper).unwrap().id;
    assert!(s.with_conn(|conn| conn
        .execute("DELETE FROM messages WHERE id = ?1", [&a])
        .is_err()));
    // A leaf can go; its images go with it.
    s.with_conn(|conn| {
        conn.execute("DELETE FROM messages WHERE id = ?1", [&leaf])
            .unwrap()
    });
    let full = s.conversation(&c).unwrap();
    assert_eq!(full.messages.len(), 2);
    // The removed leaf is no longer reported as active.
    assert_eq!(full.active_leaf_id, None);
    let images: i64 = s.with_conn(|conn| {
        conn.query_row("SELECT COUNT(*) FROM message_images", [], |r| r.get(0))
            .unwrap()
    });
    assert_eq!(images, 0);
}

/// A conversation whose messages form one chain of `n` replies.
fn chain(s: &Store, n: usize) -> String {
    let c = conv(s);
    let mut parent: Option<String> = None;
    for i in 0..n {
        let role = if i % 2 == 0 {
            MessageRole::User
        } else {
            MessageRole::Assistant
        };
        parent = Some(append(s, &c, parent.as_deref(), role, &format!("step {i}")));
    }
    c
}

#[test]
fn long_reply_chains_can_be_deleted() {
    let s = store();
    let keep = chain(&s, 3);
    let c = chain(&s, 1500);
    assert_eq!(s.conversation(&c).unwrap().messages.len(), 1500);
    s.delete_conversation(&c).unwrap();
    assert!(is_not_found(s.conversation(&c)));
    assert_eq!(s.conversation(&keep).unwrap().messages.len(), 3);

    chain(&s, 1500);
    assert_eq!(s.delete_all_conversations().unwrap(), 2);
    let messages: i64 = s.with_conn(|conn| {
        conn.query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0))
            .unwrap()
    });
    assert_eq!(messages, 0);
    assert!(s.search_conversations("step", 10).unwrap().is_empty());
}

#[test]
fn long_reply_chains_can_be_deleted_from_a_file() {
    // Same on disk, where delete-all also vacuums.
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open(&dir.path().join("sky.db")).store;
    let c = chain(&s, 1500);
    s.delete_conversation(&c).unwrap();
    chain(&s, 1500);
    assert_eq!(s.delete_all_conversations().unwrap(), 1);
    let secure: i64 = s.with_conn(|conn| {
        conn.query_row("PRAGMA secure_delete", [], |r| r.get(0))
            .unwrap()
    });
    assert_eq!(secure, 1);
}

#[test]
fn a_conversation_holds_at_most_the_message_cap() {
    let s = store();
    let c = conv(&s);
    // Fill up directly; appending 10,000 messages one by one is slow.
    s.with_conn(|conn| {
        conn.execute(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?2)
             INSERT INTO messages (id, conversation_id, role, content, status, created_at, updated_at)
             SELECT 'm' || i, ?1, 'user', 'x', 'complete', i, i FROM n",
            params![c, i64::try_from(MAX_MESSAGES_PER_CONVERSATION - 1).unwrap()],
        )
        .unwrap()
    });
    append(&s, &c, None, MessageRole::User, "the last one");
    assert!(is_invalid(s.append_message(
        &c,
        msg(None, MessageRole::User, "one too many")
    )));
    // Other conversations are not affected.
    let other = conv(&s);
    append(&s, &other, None, MessageRole::User, "fine");
}

#[test]
fn delete_all_returns_the_count() {
    let s = store();
    assert_eq!(s.delete_all_conversations().unwrap(), 0);
    for _ in 0..3 {
        let c = conv(&s);
        s.rename_conversation(&c, "Same words").unwrap();
        append(&s, &c, None, MessageRole::User, "same words");
    }
    assert_eq!(s.delete_all_conversations().unwrap(), 3);
    assert!(s.list_conversations(10, None, None).unwrap().is_empty());
    assert!(s.search_conversations("same", 10).unwrap().is_empty());
}

// ---------------------------------------------------------------------------
// Search

const START: char = '\u{1}';
const END: char = '\u{2}';

#[test]
fn search_finds_titles_and_messages_with_marked_snippets() {
    let s = store();
    let c = conv(&s);
    s.rename_conversation(&c, "Rust lifetimes").unwrap();
    let m = append(
        &s,
        &c,
        None,
        MessageRole::User,
        "How do lifetimes work in Rust closures?",
    );
    let other = conv(&s);
    append(&s, &other, None, MessageRole::User, "Nothing related here");

    let hits = s.search_conversations("lifetimes", 10).unwrap();
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].message_id, None);
    assert_eq!(hits[0].snippet, format!("Rust {START}lifetimes{END}"));
    assert_eq!(hits[1].message_id.as_deref(), Some(m.as_str()));
    assert_eq!(hits[1].title, "Rust lifetimes");
    assert!(hits[1].snippet.contains(&format!("{START}lifetimes{END}")));
    // Prefix and case-insensitive matching.
    assert_eq!(s.search_conversations("LIFE", 10).unwrap().len(), 2);
    // Every word must match.
    assert_eq!(
        s.search_conversations("lifetimes closures", 10)
            .unwrap()
            .len(),
        1
    );
    assert!(s
        .search_conversations("lifetimes python", 10)
        .unwrap()
        .is_empty());
}

#[test]
fn search_ignores_diacritics_and_handles_unicode() {
    let s = store();
    let c = conv(&s);
    append(
        &s,
        &c,
        None,
        MessageRole::User,
        "Treffen im Café mit Frau Müller 🙂 naïve",
    );
    for q in ["cafe", "Café", "muller", "MÜLLER", "naive", "caf"] {
        let hits = s.search_conversations(q, 10).unwrap();
        assert_eq!(hits.len(), 1, "{q}");
    }
    let hits = s.search_conversations("muller", 10).unwrap();
    // The snippet keeps the original spelling.
    assert!(
        hits[0].snippet.contains(&format!("{START}Müller{END}")),
        "{}",
        hits[0].snippet
    );
    // Symbols are not words for the tokenizer; such a query finds nothing.
    assert!(s.search_conversations("🙂", 10).unwrap().is_empty());
}

#[test]
fn search_text_is_never_fts_syntax() {
    let s = store();
    let c = conv(&s);
    append(&s, &c, None, MessageRole::User, "alpha beta gamma");
    append(
        &s,
        &c,
        None,
        MessageRole::User,
        "say \"hello\" (NEAR) world",
    );
    for q in [
        "\"",
        "\"\"",
        "alpha\"",
        "\"alpha",
        "alpha OR zzz",
        "alpha NOT beta",
        "alpha AND",
        "NEAR(alpha beta)",
        "content:alpha",
        "^alpha",
        "alpha*",
        "-alpha",
        "+alpha",
        "(alpha",
        "alpha)",
        "{content}: alpha",
        "alpha'); DROP TABLE messages; --",
        "*",
        "\u{0}",
        "a\u{1}b\u{2}c",
    ] {
        let r = s.search_conversations(q, 10);
        assert!(r.is_ok(), "{q:?}: {r:?}");
    }
    // Operators are plain words: "OR" does not widen the search.
    assert!(s
        .search_conversations("alpha OR zzz", 10)
        .unwrap()
        .is_empty());
    // Quotes and parentheses are searched as text around words.
    assert_eq!(s.search_conversations("\"hello\"", 10).unwrap().len(), 1);
    assert_eq!(s.search_conversations("(NEAR)", 10).unwrap().len(), 1);
    assert_eq!(
        s.search_conversations("content:alpha", 10).unwrap().len(),
        0
    );
    assert_eq!(s.search_conversations("alpha", 10).unwrap().len(), 1);
    // The table is still there.
    assert_eq!(s.conversation(&c).unwrap().messages.len(), 2);
}

#[test]
fn snippet_delimiters_in_content_are_blanked() {
    let s = store();
    let c = conv(&s);
    let text = format!("before {START}fake{END} needle after");
    let m = append(&s, &c, None, MessageRole::User, &text);
    let hits = s.search_conversations("needle", 10).unwrap();
    assert_eq!(hits.len(), 1);
    let snippet = &hits[0].snippet;
    assert_eq!(snippet.matches(START).count(), 1, "{snippet:?}");
    assert_eq!(snippet.matches(END).count(), 1, "{snippet:?}");
    assert!(snippet.contains(&format!("{START}needle{END}")));
    // The stored content itself is unchanged.
    assert_eq!(s.conversation(&c).unwrap().messages[0].content, text);
    // Updating the content keeps the index in step.
    s.update_message(
        &m,
        MessagePatch {
            content: Some(format!("other {START}words{END}")),
            ..MessagePatch::default()
        },
    )
    .unwrap();
    assert!(s.search_conversations("needle", 10).unwrap().is_empty());
    assert_eq!(s.search_conversations("words", 10).unwrap().len(), 1);
}

#[test]
fn long_messages_get_a_short_snippet() {
    let s = store();
    let c = conv(&s);
    let text = format!("{} target {}", "lorem ".repeat(500), "ipsum ".repeat(500));
    append(&s, &c, None, MessageRole::User, &text);
    let hits = s.search_conversations("target", 10).unwrap();
    assert!(hits[0].snippet.chars().count() < 200, "{}", hits[0].snippet);
    assert!(hits[0].snippet.starts_with('…'));
    assert!(hits[0].snippet.ends_with('…'));
}

#[test]
fn nul_in_a_search_query_is_a_space() {
    let s = store();
    let c = conv(&s);
    append(&s, &c, None, MessageRole::User, "hello brave world");
    let hits = s.search_conversations("hello\0world", 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert!(s.search_conversations("\0", 10).unwrap().is_empty());
}

#[test]
fn streaming_text_is_indexed_once_it_is_final() {
    let s = store();
    let c = conv(&s);
    let r = s
        .append_message(
            &c,
            NewMessage::new(None, MessageRole::Assistant, "", MessageStatus::Streaming),
        )
        .unwrap()
        .id;
    let partial: MessagePatch = serde_json::from_value(json!({ "content": "pelican" })).unwrap();
    s.update_message(&r, partial).unwrap();
    // Partial text is not searchable yet.
    assert!(s.search_conversations("pelican", 10).unwrap().is_empty());
    let done: MessagePatch = serde_json::from_value(json!({
        "content": "pelican flamingo",
        "status": "complete"
    }))
    .unwrap();
    s.update_message(&r, done).unwrap();
    assert_eq!(s.search_conversations("flamingo", 10).unwrap().len(), 1);
    // A status-only change on a final row does not touch the index; a
    // content change does.
    let fail: MessagePatch = serde_json::from_value(json!({ "status": "error" })).unwrap();
    s.update_message(&r, fail).unwrap();
    assert_eq!(s.search_conversations("pelican", 10).unwrap().len(), 1);
    let edit: MessagePatch = serde_json::from_value(json!({ "content": "heron" })).unwrap();
    s.update_message(&r, edit).unwrap();
    assert!(s.search_conversations("pelican", 10).unwrap().is_empty());
    assert_eq!(s.search_conversations("heron", 10).unwrap().len(), 1);

    // Interrupted (status set by the startup recovery) is indexed too, and
    // deleting a still-streaming message leaves the index consistent.
    let other = s
        .append_message(
            &c,
            NewMessage::new(
                None,
                MessageRole::Assistant,
                "ostrich",
                MessageStatus::Streaming,
            ),
        )
        .unwrap()
        .id;
    assert!(s.search_conversations("ostrich", 10).unwrap().is_empty());
    s.recover_interrupted().unwrap();
    assert_eq!(s.search_conversations("ostrich", 10).unwrap().len(), 1);
    let _ = other;
    s.append_message(
        &c,
        NewMessage::new(
            None,
            MessageRole::Assistant,
            "emu",
            MessageStatus::Streaming,
        ),
    )
    .unwrap();
    s.with_conn(|conn| {
        conn.execute(
            "INSERT INTO messages_fts (messages_fts, rank) VALUES ('integrity-check', 1)",
            [],
        )
        .unwrap();
    });
    s.delete_conversation(&c).unwrap();
    s.with_conn(|conn| {
        conn.execute(
            "INSERT INTO messages_fts (messages_fts, rank) VALUES ('integrity-check', 1)",
            [],
        )
        .unwrap();
    });
}

#[test]
fn search_limits() {
    let s = store();
    let c = conv(&s);
    for i in 0..30 {
        append(&s, &c, None, MessageRole::User, &format!("common word {i}"));
    }
    assert_eq!(s.search_conversations("common", 5).unwrap().len(), 5);
    assert_eq!(
        s.search_conversations("common", MAX_SEARCH_LIMIT)
            .unwrap()
            .len(),
        30
    );
    assert!(is_invalid(s.search_conversations("common", 0)));
    assert!(is_invalid(
        s.search_conversations("common", MAX_SEARCH_LIMIT + 1)
    ));
    let longest = "ä".repeat(MAX_SEARCH_QUERY_CHARS);
    assert!(s.search_conversations(&longest, 10).is_ok());
    assert!(is_invalid(
        s.search_conversations(&format!("{longest}x"), 10)
    ));
    assert!(s.search_conversations("", 10).unwrap().is_empty());
    assert!(s.search_conversations("  -- ", 10).unwrap().is_empty());
}

// ---------------------------------------------------------------------------
// Crash recovery, read-only sessions and migrations

#[test]
fn streaming_messages_become_interrupted_when_the_store_opens() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sky.db");
    let (c, streaming, cancelled) = {
        let s = Store::open(&path).store;
        let c = conv(&s);
        let u = append(&s, &c, None, MessageRole::User, "q");
        let streaming = s
            .append_message(
                &c,
                NewMessage::new(
                    Some(&u),
                    MessageRole::Assistant,
                    "par",
                    MessageStatus::Streaming,
                ),
            )
            .unwrap()
            .id;
        let cancelled = s
            .append_message(
                &c,
                NewMessage::new(
                    Some(&u),
                    MessageRole::Assistant,
                    "x",
                    MessageStatus::Cancelled,
                ),
            )
            .unwrap()
            .id;
        (c, streaming, cancelled)
    };
    let opened = Store::open(&path);
    assert!(opened.warnings.is_empty(), "{:?}", opened.warnings);
    let full = opened.store.conversation(&c).unwrap();
    let status = |id: &str| full.messages.iter().find(|m| m.id == id).unwrap().status;
    assert_eq!(status(&streaming), MessageStatus::Interrupted);
    assert_eq!(status(&cancelled), MessageStatus::Cancelled);
    let partial = full.messages.iter().find(|m| m.id == streaming).unwrap();
    assert_eq!(partial.content, "par");
}

#[test]
fn a_read_only_store_refuses_writes_but_still_reads() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sky.db");
    let (c, streaming) = {
        let s = Store::open(&path).store;
        let c = conv(&s);
        s.rename_conversation(&c, "Kept").unwrap();
        let id = s
            .append_message(
                &c,
                NewMessage::new(
                    None,
                    MessageRole::Assistant,
                    "half",
                    MessageStatus::Streaming,
                ),
            )
            .unwrap()
            .id;
        (c, id)
    };
    // A newer Sky wrote the file: this build opens it read-only.
    Connection::open(&path)
        .unwrap()
        .pragma_update(None, "user_version", 99)
        .unwrap();
    let s = Store::open(&path).store;
    assert!(s.read_only_reason().is_some());

    // Reads work; a reply that was streaming shows as interrupted.
    let full = s.conversation(&c).unwrap();
    assert_eq!(full.summary.title, "Kept");
    assert_eq!(full.messages[0].status, MessageStatus::Interrupted);
    assert_eq!(s.list_conversations(10, None, None).unwrap().len(), 1);
    assert_eq!(s.search_conversations("kept", 10).unwrap().len(), 1);
    assert!(s.export_conversation(&c, ExportFormat::Json).is_ok());

    assert!(is_read_only(
        s.create_conversation(NewConversation::default())
    ));
    assert!(is_read_only(
        s.append_message(&c, msg(None, MessageRole::User, "x"))
    ));
    assert!(is_read_only(
        s.update_message(&streaming, MessagePatch::default())
    ));
    assert!(is_read_only(s.set_active_leaf(&c, &streaming)));
    assert!(is_read_only(s.rename_conversation(&c, "x")));
    assert!(is_read_only(s.set_auto_title(&c, "x")));
    assert!(is_read_only(s.set_pinned(&c, true)));
    assert!(is_read_only(s.set_context_summary(&c, None)));
    assert!(is_read_only(s.update_conversation_model(&c, "p", "m")));
    assert!(is_read_only(s.delete_conversation(&c)));
    assert!(is_read_only(s.delete_all_conversations()));
    drop(s);

    // The file was not touched: the message is still `streaming` on disk.
    let raw = Connection::open(&path).unwrap();
    let status: String = raw
        .query_row("SELECT status FROM messages", [], |r| r.get(0))
        .unwrap();
    assert_eq!(status, "streaming");
}

#[test]
fn sqlite_read_only_errors_map_to_read_only() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sky.db");
    drop(Store::open(&path));
    let ro =
        Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let err = ro
        .execute(
            "INSERT INTO conversations (id, title_source, created_at, updated_at)
             VALUES ('x', 'none', 1, 1)",
            [],
        )
        .unwrap_err();
    assert!(matches!(
        ConversationError::from(err),
        ConversationError::ReadOnly(_)
    ));
    let other = ro.execute("SELECT nonsense", []).unwrap_err();
    assert!(matches!(
        ConversationError::from(other),
        ConversationError::Database(_)
    ));
}

#[test]
fn version_one_and_two_files_get_working_conversations() {
    for at in [1, 2] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sky.db");
        {
            let mut conn = Connection::open(&path).unwrap();
            let tx = conn.transaction().unwrap();
            for script in &MIGRATIONS[..at] {
                tx.execute_batch(script).unwrap();
            }
            tx.pragma_update(None, "user_version", i64::try_from(at).unwrap())
                .unwrap();
            tx.execute(
                "INSERT INTO settings (key, value, updated_at) VALUES ('theme', '\"dark\"', 1)",
                [],
            )
            .unwrap();
            tx.commit().unwrap();
        }
        let opened = Store::open(&path);
        assert!(opened.warnings.is_empty(), "v{at}: {:?}", opened.warnings);
        let s = opened.store;
        assert_eq!(s.settings().unwrap().theme, crate::Theme::Dark);
        let c = conv(&s);
        let u = append(&s, &c, None, MessageRole::User, "migrated hello");
        assert_eq!(s.conversation(&c).unwrap().active_leaf_id, Some(u));
        assert_eq!(s.search_conversations("migrated", 5).unwrap().len(), 1);
    }
}

// ---------------------------------------------------------------------------
// Wire format and export

#[test]
fn wire_format_is_camel_case_and_omits_empty_fields() {
    let s = store();
    let c = conv(&s);
    let m = s
        .append_message(
            &c,
            serde_json::from_value(json!({
                "id": "m-1",
                "parentId": null,
                "role": "user",
                "content": "hi",
                "status": "complete",
                "files": [{ "name": "a.txt", "bytes": 3 }]
            }))
            .unwrap(),
        )
        .unwrap();
    let wire = serde_json::to_value(&m).unwrap();
    assert_eq!(wire["conversationId"], json!(c));
    assert_eq!(wire["parentId"], Value::Null);
    assert_eq!(wire["files"], json!([{ "name": "a.txt", "bytes": 3 }]));
    for absent in [
        "reasoning",
        "images",
        "error",
        "providerId",
        "model",
        "usage",
    ] {
        assert!(wire.get(absent).is_none(), "{absent}");
    }
    let summary = serde_json::to_value(s.conversation(&c).unwrap().summary).unwrap();
    for key in [
        "id",
        "title",
        "titleSource",
        "providerId",
        "model",
        "pinned",
        "messageCount",
        "createdAt",
        "updatedAt",
    ] {
        assert!(summary.get(key).is_some(), "{key}");
    }
    let full = serde_json::to_value(s.conversation(&c).unwrap()).unwrap();
    assert_eq!(full["contextSummary"], Value::Null);
    assert_eq!(full["systemPrompt"], Value::Null);
    assert_eq!(full["activeLeafId"], "m-1");
    assert_eq!(
        serde_json::from_value::<ExportFormat>(json!("markdown")).unwrap(),
        ExportFormat::Markdown
    );
    assert!(serde_json::from_value::<NewMessage>(json!({
        "parentId": null, "role": "tool", "content": "", "status": "complete"
    }))
    .is_err());
}

fn branched(s: &Store) -> (String, Vec<u8>) {
    let c = s
        .create_conversation(NewConversation {
            provider_id: Some("ollama".into()),
            model: Some("llama3".into()),
            system_prompt: Some("Be kind.".into()),
            project_id: None,
        })
        .unwrap()
        .id;
    s.rename_conversation(&c, "Export test").unwrap();
    let bytes = png(64);
    let mut u = msg(None, MessageRole::User, "Describe this picture");
    u.images = vec![image(&bytes)];
    u.files = vec![FileMeta {
        name: "notes.txt".into(),
        bytes: 12,
    }];
    let u = s.append_message(&c, u).unwrap().id;
    let mut old = msg(Some(&u), MessageRole::Assistant, "OLD BRANCH ANSWER");
    old.model = Some("llama3".into());
    let old = s.append_message(&c, old).unwrap().id;
    let mut new = NewMessage::new(
        Some(&u),
        MessageRole::Assistant,
        "A blue sky.",
        MessageStatus::Interrupted,
    );
    new.model = Some("llama3".into());
    new.reasoning = Some("SECRET REASONING".into());
    let new = s.append_message(&c, new).unwrap().id;
    s.set_active_leaf(&c, &new).unwrap();
    assert_ne!(old, new);
    (c, bytes)
}

#[test]
fn markdown_export_is_the_active_branch() {
    let s = store();
    let (c, _) = branched(&s);
    let (title, md) = s.export_conversation(&c, ExportFormat::Markdown).unwrap();
    assert_eq!(title, "Export test");
    assert!(
        md.starts_with("# Export test\n\nExported from Sky on "),
        "{md}"
    );
    assert!(md.contains("Model: llama3"));
    assert!(md.contains("> Be kind."));
    assert!(md.contains("### You\n\nDescribe this picture"));
    assert!(md.contains("*Attached files: notes.txt (12 bytes)*"));
    assert!(md.contains("*1 image attached (not included in this export).*"));
    assert!(md.contains("### Sky · llama3\n\nA blue sky."));
    assert!(md.contains("*The reply was interrupted.*"));
    assert!(!md.contains("OLD BRANCH ANSWER"));
    assert!(!md.contains("SECRET REASONING"));
    assert!(md.ends_with('\n') && !md.ends_with("\n\n"));

    // An untitled, empty conversation still exports.
    let empty = conv(&s);
    let (_, md) = s
        .export_conversation(&empty, ExportFormat::Markdown)
        .unwrap();
    assert!(md.starts_with("# Untitled chat\n"));
    assert!(is_not_found(
        s.export_conversation("missing", ExportFormat::Markdown)
    ));
}

#[test]
fn json_export_is_versioned_and_complete() {
    let s = store();
    let (c, bytes) = branched(&s);
    let (_, text) = s.export_conversation(&c, ExportFormat::Json).unwrap();
    let doc: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(doc["format"], EXPORT_FORMAT);
    assert_eq!(doc["version"], EXPORT_VERSION);
    assert!(doc["exportedAt"].as_i64().unwrap() > 0);
    let meta = &doc["conversation"];
    assert_eq!(meta["id"], json!(c));
    assert_eq!(meta["title"], "Export test");
    assert_eq!(meta["titleSource"], "user");
    assert_eq!(meta["systemPrompt"], "Be kind.");
    let messages = doc["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 3);
    assert_eq!(meta["activeLeafId"], messages[2]["id"]);
    assert_eq!(messages[1]["content"], "OLD BRANCH ANSWER");
    assert_eq!(messages[2]["reasoning"], "SECRET REASONING");
    assert_eq!(messages[2]["status"], "interrupted");
    assert_eq!(messages[0]["images"][0]["data"], STANDARD.encode(&bytes));
    assert_eq!(messages[0]["images"][0]["mimeType"], "image/png");
}
