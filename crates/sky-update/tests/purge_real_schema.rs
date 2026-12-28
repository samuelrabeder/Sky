//! Purging chat history from an update snapshot of a database with Sky's real
//! schema (all `sky-store` migrations), so a schema change that the purge
//! does not know about fails here.

use std::fs;
use std::path::Path;

use rusqlite::Connection;
use sky_store::conversations::{MessageRole, MessageStatus, NewConversation, NewMessage};
use sky_store::Store;
use sky_update::purge::purge_snapshot_databases;
use sky_update::snapshot::{self, DataLocations};

const SECRET: &str = "Zebraquartz-7731";
const TITLE: &str = "Orchidvault";

fn contains(path: &Path, needle: &str) -> bool {
    let bytes = fs::read(path).unwrap();
    bytes.windows(needle.len()).any(|w| w == needle.as_bytes())
}

#[test]
fn deleted_history_leaves_no_trace_in_snapshots_and_rollback_still_works() {
    let tmp = tempfile::tempdir().unwrap();
    let loc = DataLocations {
        data_dir: tmp.path().join("data"),
        config_dir: tmp.path().join("config"),
    };
    fs::create_dir_all(&loc.data_dir).unwrap();
    fs::create_dir_all(&loc.config_dir).unwrap();
    let live = loc.data_dir.join(snapshot::DB_FILE);
    {
        let store = Store::open(&live).store;
        let chat = store
            .create_conversation(NewConversation {
                provider_id: None,
                model: None,
                system_prompt: None,
                project_id: None,
            })
            .unwrap();
        store.rename_conversation(&chat.id, TITLE).unwrap();
        let text = format!("my note {SECRET} for later");
        store
            .append_message(
                &chat.id,
                NewMessage::new(None, MessageRole::User, &text, MessageStatus::Complete),
            )
            .unwrap();
        assert_eq!(store.search_conversations(SECRET, 10).unwrap().len(), 1);
    }

    let snap = snapshot::create(&loc, "0.1.0", "0.2.0", "test")
        .unwrap()
        .unwrap();
    let copy = snap.dir.join(snapshot::DB_FILE);
    assert!(
        contains(&copy, SECRET),
        "fixture: the snapshot holds the chat"
    );
    let schema = Connection::open(&copy)
        .unwrap()
        .query_row("PRAGMA user_version", [], |r| r.get::<_, u32>(0))
        .unwrap();

    let report = purge_snapshot_databases(&loc.data_dir).unwrap();
    assert_eq!(report.scrubbed, 1);
    assert!(
        !contains(&copy, SECRET),
        "message text left in the snapshot"
    );
    assert!(!contains(&copy, TITLE), "title left in the snapshot");

    let conn = Connection::open(&copy).unwrap();
    let left: i64 = conn
        .query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0))
        .unwrap();
    assert_eq!(left, 0);
    let version: u32 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        version, schema,
        "the schema version must survive for rollback"
    );
    let check: String = conn
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .unwrap();
    assert_eq!(check, "ok");
    drop(conn);

    // A rollback still restores the (now chat-free) snapshot.
    let found = snapshot::find(&loc, &snap.manifest.id).unwrap();
    snapshot::restore(&loc, &found).unwrap();
    let store = Store::open(&live).store;
    assert!(store.search_conversations(SECRET, 10).unwrap().is_empty());
}
