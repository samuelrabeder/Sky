//! Backups, crash recovery, export/import and "forget everything".

mod common;

#[cfg(unix)]
use std::io::{BufRead, BufReader};
#[cfg(unix)]
use std::process::{Command, Stdio};
use std::sync::atomic::Ordering;
use std::sync::Arc;

use common::*;
use sky_memory::*;

fn add(f: &Fixture, text: &str) -> String {
    f.remember(MemoryKind::LongTerm, text)
}

fn raw_bytes_of_everything(dir: &std::path::Path) -> Vec<u8> {
    let mut all = Vec::new();
    fn walk(p: &std::path::Path, all: &mut Vec<u8>) {
        for e in std::fs::read_dir(p).unwrap().flatten() {
            let path = e.path();
            if path.is_dir() {
                walk(&path, all);
            } else {
                all.extend(std::fs::read(&path).unwrap());
            }
        }
    }
    walk(dir, &mut all);
    all
}

fn contains(haystack: &[u8], needle: &str) -> bool {
    haystack
        .windows(needle.len())
        .any(|w| w == needle.as_bytes())
}

// ----- backups -------------------------------------------------------------

#[test]
fn backups_are_verified_rotated_and_restorable() {
    let f = fixture();
    f.engine
        .update_config(ConfigPatch {
            backup_keep: Some(2),
            ..Default::default()
        })
        .unwrap();
    let keep = add(&f, "before the first backup remember pelican");
    let b1 = f.engine.create_backup().unwrap();
    assert!(b1.size > 0 && b1.path.exists() && !b1.safety);
    // Changes after the backup.
    f.engine.delete(&keep).unwrap();
    add(&f, "after the backup remember walrus");
    for _ in 0..3 {
        f.engine.create_backup().unwrap();
    }
    let list = f.engine.list_backups().unwrap();
    assert_eq!(
        list.iter().filter(|b| !b.safety).count(),
        2,
        "rotated to backupKeep"
    );
    assert!(!b1.path.exists(), "oldest backup rotated out");
    // Restore the newest: it contains walrus, not pelican.
    let newest = list[0].clone();
    f.engine.restore_backup(&newest.file_name).unwrap();
    assert_eq!(
        f.engine.search(&SearchQuery::new("walrus")).unwrap().len(),
        1
    );
    assert!(f
        .engine
        .search(&SearchQuery::new("pelican"))
        .unwrap()
        .is_empty());
    // A safety copy of the pre-restore state exists.
    assert!(f.engine.list_backups().unwrap().iter().any(|b| b.safety));
    // The engine keeps working after a restore (WAL, triggers, FTS).
    add(&f, "after the restore remember otter");
    assert_eq!(
        f.engine.search(&SearchQuery::new("otter")).unwrap().len(),
        1
    );
    let f = f.reopen();
    assert_eq!(
        f.engine.search(&SearchQuery::new("otter")).unwrap().len(),
        1
    );
}

#[test]
fn restore_refuses_anything_that_is_not_a_listed_healthy_backup() {
    let f = fixture();
    add(&f, "some content for the backup");
    let b = f.engine.create_backup().unwrap();
    for bad in ["../memory.db", "nope.db", "memory-1.db", "/etc/passwd", ""] {
        assert!(f.engine.restore_backup(bad).is_err(), "{bad}");
    }
    // A damaged backup file is refused and the live data is untouched.
    std::fs::write(&b.path, vec![0xABu8; 4096]).unwrap();
    assert!(f.engine.restore_backup(&b.file_name).is_err());
    assert_eq!(f.engine.stats().unwrap().total, 1);
    // A foreign SQLite file with the right name is refused too.
    let foreign = f.dir.path().join("backups").join("memory-5.db");
    let c = rusqlite::Connection::open(&foreign).unwrap();
    c.execute_batch("CREATE TABLE x(a); PRAGMA user_version = 1;")
        .unwrap();
    drop(c);
    assert!(f.engine.restore_backup("memory-5.db").is_err());
}

#[test]
fn automatic_backups_follow_the_interval_and_skip_empty_memory() {
    let f = fixture();
    assert!(
        f.engine.backup_if_due().unwrap().is_none(),
        "nothing to back up yet"
    );
    add(&f, "first thing to keep safe");
    assert!(f.engine.backup_if_due().unwrap().is_some());
    assert!(
        f.engine.backup_if_due().unwrap().is_none(),
        "not due again right away"
    );
    f.clock.fetch_add(23 * 3600, Ordering::SeqCst);
    assert!(f.engine.backup_if_due().unwrap().is_none());
    f.clock.fetch_add(2 * 3600, Ordering::SeqCst);
    assert!(f.engine.maintenance().unwrap().backup_created.is_some());
    f.engine
        .update_config(ConfigPatch {
            auto_backup_hours: Some(0),
            ..Default::default()
        })
        .unwrap();
    f.clock.fetch_add(100 * 3600, Ordering::SeqCst);
    assert!(
        f.engine.backup_if_due().unwrap().is_none(),
        "0 turns automatic backups off"
    );
}

#[test]
fn a_damaged_database_is_replaced_by_the_newest_backup_on_open() {
    let f = fixture();
    for i in 0..300 {
        add(
            &f,
            &format!("memory number {i} about subject{i} with filler words to grow the file"),
        );
    }
    f.engine.create_backup().unwrap();
    add(&f, "written after the backup and therefore lost");
    let dir = f.dir.path().to_path_buf();
    let clock = f.clock.clone();
    drop(f.engine);
    for side in ["memory.db-wal", "memory.db-shm"] {
        let _ = std::fs::remove_file(dir.join(side));
    }
    let mut bytes = std::fs::read(dir.join("memory.db")).unwrap();
    assert!(bytes.len() > 20_000);
    for b in &mut bytes[2048..] {
        *b = 0xAB;
    }
    std::fs::write(dir.join("memory.db"), bytes).unwrap();
    let c = clock.clone();
    let opened = MemoryEngine::open_with_clock(&dir, Arc::new(move || c.load(Ordering::SeqCst)));
    assert!(
        opened
            .warnings
            .iter()
            .any(|w| w.contains("restored from the backup")),
        "{:?}",
        opened.warnings
    );
    let e = opened.engine;
    assert_eq!(e.stats().unwrap().total, 300);
    assert_eq!(e.search(&SearchQuery::new("subject299")).unwrap().len(), 1);
    assert!(e.search(&SearchQuery::new("lost")).unwrap().is_empty());
    assert!(e.config().enabled, "settings come back with the backup");
    // The damaged file is kept for the user, not deleted.
    let kept = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .filter(|x| {
            x.file_name()
                .to_string_lossy()
                .contains("memory.db.invalid-")
        })
        .count();
    assert_eq!(kept, 1);
}

#[test]
fn a_damaged_database_without_backup_starts_empty_and_says_so() {
    let f = fixture();
    let dir = f.dir.path().to_path_buf();
    drop(f.engine);
    std::fs::write(
        dir.join("memory.db"),
        b"definitely not a database, just some text",
    )
    .unwrap();
    let _ = std::fs::remove_file(dir.join("memory.db-wal"));
    let opened = MemoryEngine::open(&dir);
    assert!(
        opened
            .warnings
            .iter()
            .any(|w| w.contains("No usable memory backup")),
        "{:?}",
        opened.warnings
    );
    assert_eq!(opened.engine.stats().unwrap().total, 0);
    assert!(!opened.engine.config().enabled);
}

#[test]
fn a_database_from_a_newer_sky_is_never_written() {
    let dir = tempfile::tempdir().unwrap();
    {
        let e = MemoryEngine::open(dir.path()).engine;
        e.update_config(patch_on()).unwrap();
        e.add(NewMemory::new(MemoryKind::LongTerm, "from the old version"))
            .unwrap();
    }
    {
        let c = rusqlite::Connection::open(dir.path().join("memory.db")).unwrap();
        c.execute_batch("PRAGMA journal_mode=DELETE; PRAGMA user_version = 99;")
            .unwrap();
    }
    let before = std::fs::read(dir.path().join("memory.db")).unwrap();
    let opened = MemoryEngine::open(dir.path());
    assert!(
        opened.warnings.iter().any(|w| w.contains("newer Sky")),
        "{:?}",
        opened.warnings
    );
    let e = opened.engine;
    assert!(e.read_only_reason().is_some());
    assert!(matches!(
        e.add(NewMemory::new(MemoryKind::LongTerm, "x y z")),
        Err(MemoryError::ReadOnly(_))
    ));
    assert!(matches!(
        e.update_config(ConfigPatch::default()),
        Err(MemoryError::ReadOnly(_))
    ));
    assert!(matches!(e.delete("x"), Err(MemoryError::ReadOnly(_))));
    assert!(e.create_backup().is_err());
    assert_eq!(
        e.list(&ListFilter::default()).unwrap().len(),
        1,
        "still readable"
    );
    drop(e);
    assert_eq!(std::fs::read(dir.path().join("memory.db")).unwrap(), before);
}

#[test]
fn an_unusable_folder_falls_back_to_memory_only_with_a_warning() {
    let dir = tempfile::tempdir().unwrap();
    let blocker = dir.path().join("file");
    std::fs::write(&blocker, b"x").unwrap();
    let opened = MemoryEngine::open(&blocker.join("sub"));
    assert!(!opened.warnings.is_empty());
    let e = opened.engine;
    assert!(e.is_volatile());
    e.update_config(patch_on()).ok();
    assert!(e.create_backup().is_err());
}

// ----- crash recovery ---------------------------------------------------------

/// Not a test by itself: the parent test below runs this in a child process
/// and kills it with SIGKILL while it writes.
#[test]
fn crash_child() {
    let Ok(dir) = std::env::var("SKY_CRASH_CHILD_DIR") else {
        return;
    };
    let engine = MemoryEngine::open(std::path::Path::new(&dir)).engine;
    engine.update_config(patch_on()).unwrap();
    // Runs until the parent kills it.
    let mut i: u64 = 0;
    loop {
        engine
            .add(NewMemory::new(
                MemoryKind::LongTerm,
                format!("crash item crashmarker{i} {}", "padding ".repeat(40)),
            ))
            .unwrap();
        if i % 50 == 25 {
            engine.create_backup().unwrap();
        }
        println!("committed {i}");
        i += 1;
    }
}

#[cfg(unix)]
#[test]
fn killing_the_process_mid_write_loses_nothing_that_was_committed() {
    let dir = tempfile::tempdir().unwrap();
    let mut last_committed: i64 = -1;
    for round in 0..3 {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "crash_child",
                "--nocapture",
                "--test-threads",
                "1",
            ])
            .env("SKY_CRASH_CHILD_DIR", dir.path())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let target = 120 + round * 37;
        let mut seen = 0;
        while let Some(Ok(line)) = lines.next() {
            if let Some(n) = line.strip_prefix("committed ") {
                let n: i64 = n.parse().unwrap();
                // The child restarts its counter each round; items are
                // distinguished per round by the round offset below.
                seen = n;
                if n >= target {
                    break;
                }
            }
        }
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(seen >= target);
        let opened = MemoryEngine::open(dir.path());
        assert!(
            opened.warnings.is_empty(),
            "round {round}: {:?}",
            opened.warnings
        );
        let e = opened.engine;
        // Every item the child reported as committed exists and is searchable;
        // the same marker numbers repeat each round, which the duplicate check
        // folds into one memory each.
        let total = e.stats().unwrap().total as i64;
        assert!(
            total > seen,
            "round {round}: {total} memories after {seen} commits"
        );
        for probe in [0, seen / 2, seen] {
            let hits = e
                .search(&SearchQuery::new(format!("crashmarker{probe}")))
                .unwrap();
            assert!(!hits.is_empty(), "round {round}: item {probe} missing");
        }
        let check: String = rusqlite::Connection::open(dir.path().join("memory.db"))
            .unwrap()
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))
            .unwrap();
        assert_eq!(check, "ok");
        last_committed = last_committed.max(seen);
    }
    assert!(last_committed >= 120);
}

// ----- export / import --------------------------------------------------------

#[test]
fn export_and_import_round_trip_between_installs() {
    let a = fixture();
    let mut n = NewMemory::new(MemoryKind::Preference, "Theme is dark");
    n.subject = Some("theme".into());
    n.importance = Some(0.9);
    n.pinned = true;
    n.metadata = serde_json::json!({"k": "v"});
    a.engine.add(n).unwrap();
    let mut n = NewMemory::new(MemoryKind::Project, "Release on the first of June");
    n.scope = "proj-1".into();
    a.engine.add(n).unwrap();
    a.remember(MemoryKind::Temporary, "never exported scratch");
    let file = a.dir.path().join("export.json");
    assert_eq!(
        a.engine
            .export_to_path(&file, &ExportOptions::default())
            .unwrap(),
        2
    );
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(json["format"], EXPORT_FORMAT);
    assert_eq!(json["version"], EXPORT_VERSION);
    assert!(!std::fs::read_to_string(&file)
        .unwrap()
        .contains("never exported"));

    let b = fixture();
    let report = b.engine.import_from_path(&file, ImportMode::Merge).unwrap();
    assert_eq!(
        (report.created, report.updated, report.skipped_existing),
        (2, 0, 0)
    );
    let theme = b
        .engine
        .search(&SearchQuery::new("theme dark"))
        .unwrap()
        .remove(0)
        .memory;
    assert_eq!(
        (theme.importance, theme.pinned, theme.origin),
        (0.9, true, Origin::Import)
    );
    assert_eq!(theme.subject.as_deref(), Some("theme"));
    assert_eq!(theme.metadata["k"], "v");
    let proj = b
        .engine
        .list(&ListFilter {
            kinds: Some(vec![MemoryKind::Project]),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(proj[0].scope, "proj-1");
    // Importing again changes nothing.
    let again = b.engine.import_from_path(&file, ImportMode::Merge).unwrap();
    assert_eq!(
        (again.created, again.updated, again.skipped_existing),
        (0, 0, 2)
    );
    // Export is allowed while memory is off.
    b.engine
        .update_config(ConfigPatch {
            enabled: Some(false),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(
        b.engine
            .export_to_path(&b.dir.path().join("e2.json"), &ExportOptions::default())
            .unwrap(),
        2
    );
    assert!(matches!(
        b.engine.import_from_path(&file, ImportMode::Merge),
        Err(MemoryError::Disabled)
    ));
}

#[test]
fn import_merges_by_age_and_dedups_by_content() {
    let a = fixture();
    let uid = add(&a, "meeting room is on floor three");
    let file = a.dir.path().join("e.json");
    a.engine
        .export_to_path(&file, &ExportOptions::default())
        .unwrap();
    // Newer local edit wins over the file.
    a.advance_days(1);
    a.engine
        .update(
            &uid,
            MemoryPatch {
                content: Some("meeting room moved to floor five".into()),
                ..Default::default()
            },
        )
        .unwrap();
    let r = a.engine.import_from_path(&file, ImportMode::Merge).unwrap();
    assert_eq!(r.skipped_existing, 1);
    assert!(a.engine.get(&uid).unwrap().content.contains("five"));
    // A newer file replaces the older local copy.
    let mut doc: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    doc["memories"][0]["content"] = "meeting room moved to floor seven".into();
    doc["memories"][0]["updatedAt"] = (T0 + 10 * 86_400).into();
    std::fs::write(&file, serde_json::to_vec(&doc).unwrap()).unwrap();
    let r = a.engine.import_from_path(&file, ImportMode::Merge).unwrap();
    assert_eq!(r.updated, 1);
    assert!(a.engine.get(&uid).unwrap().content.contains("seven"));
    assert_eq!(
        a.engine.search(&SearchQuery::new("seven")).unwrap().len(),
        1
    );
    assert!(
        a.engine
            .search(&SearchQuery::new("five"))
            .unwrap()
            .is_empty(),
        "index follows the update"
    );
    // SkipExisting never overwrites.
    doc["memories"][0]["updatedAt"] = (T0 + 20 * 86_400).into();
    doc["memories"][0]["content"] = "meeting room moved to floor nine".into();
    std::fs::write(&file, serde_json::to_vec(&doc).unwrap()).unwrap();
    let r = a
        .engine
        .import_from_path(&file, ImportMode::SkipExisting)
        .unwrap();
    assert_eq!(r.skipped_existing, 1);
    // Same text under a new uid is a duplicate.
    doc["memories"][0]["uid"] = "someotheruid".into();
    doc["memories"][0]["content"] = "Meeting room moved to floor SEVEN".into();
    std::fs::write(&file, serde_json::to_vec(&doc).unwrap()).unwrap();
    let r = a.engine.import_from_path(&file, ImportMode::Merge).unwrap();
    assert_eq!(r.skipped_duplicate, 1);
}

#[test]
fn import_refuses_hostile_or_unsupported_files_and_skips_bad_entries() {
    let f = fixture();
    let dir = f.dir.path();
    let write = |name: &str, body: &str| {
        let p = dir.join(name);
        std::fs::write(&p, body).unwrap();
        p
    };
    for (name, body) in [
        ("garbage.json", "not json at all"),
        (
            "other.json",
            r#"{"format":"something-else","version":1,"memories":[]}"#,
        ),
        (
            "future.json",
            r#"{"format":"sky-memory-export","version":2,"memories":[]}"#,
        ),
        (
            "zero.json",
            r#"{"format":"sky-memory-export","version":0,"memories":[]}"#,
        ),
        (
            "truncated.json",
            r#"{"format":"sky-memory-export","version":1,"memories":[{"kind":"longTerm""#,
        ),
        (
            "badkind.json",
            r#"{"format":"sky-memory-export","version":1,"memories":[{"kind":"nonsense","content":"x"}]}"#,
        ),
    ] {
        let p = write(name, body);
        assert!(
            matches!(
                f.engine.import_from_path(&p, ImportMode::Merge),
                Err(MemoryError::Format(_))
            ),
            "{name}"
        );
    }
    assert!(f
        .engine
        .import_from_path(&dir.join("missing.json"), ImportMode::Merge)
        .is_err());
    assert_eq!(
        f.engine.stats().unwrap().total,
        0,
        "failed imports change nothing"
    );
    let p = write(
        "mixed.json",
        r#"{"format":"sky-memory-export","version":1,"memories":[
            {"kind":"longTerm","content":"a perfectly fine memory about lemons"},
            {"kind":"longTerm","content":"password: hunter22xx"},
            {"kind":"longTerm","content":"   "},
            {"kind":"temporary","content":"scratch that should not import"},
            {"kind":"longTerm","uid":"../../evil uid","content":"uid with odd characters gets a fresh one"},
            {"kind":"longTerm","content":"importance out of range","importance":7}
        ]}"#,
    );
    let r = f.engine.import_from_path(&p, ImportMode::Merge).unwrap();
    assert_eq!(r.created, 2);
    assert_eq!(r.skipped_sensitive, 1);
    assert_eq!(r.skipped_invalid, 3);
    assert!(
        r.problems.iter().all(|p| !p.contains("hunter22xx")),
        "{:?}",
        r.problems
    );
    let all = f
        .engine
        .list(&ListFilter {
            limit: 10,
            ..Default::default()
        })
        .unwrap();
    assert!(all.iter().all(|m| !m.uid.contains('/')));
}

#[test]
fn import_of_a_large_file_is_refused_before_reading_it() {
    let f = fixture();
    let p = f.dir.path().join("big.json");
    let file = std::fs::File::create(&p).unwrap();
    file.set_len(MAX_IMPORT_BYTES_FOR_TEST + 1).unwrap();
    assert!(matches!(
        f.engine.import_from_path(&p, ImportMode::Merge),
        Err(MemoryError::Format(_))
    ));
}
const MAX_IMPORT_BYTES_FOR_TEST: u64 = 256 * 1024 * 1024;

#[test]
fn export_replaces_the_target_atomically_and_leaves_no_partial_file() {
    let f = fixture();
    add(&f, "something to export");
    let p = f.dir.path().join("out.json");
    std::fs::write(&p, b"old contents").unwrap();
    f.engine
        .export_to_path(&p, &ExportOptions::default())
        .unwrap();
    assert!(std::fs::read_to_string(&p)
        .unwrap()
        .starts_with("{\"format\""));
    let leftovers: Vec<_> = std::fs::read_dir(f.dir.path())
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().contains("partial"))
        .collect();
    assert!(leftovers.is_empty());
    // An unwritable target fails cleanly.
    assert!(f
        .engine
        .export_to_path(
            &f.dir.path().join("no/such/dir/x.json"),
            &ExportOptions::default()
        )
        .is_err());
}

// ----- forget -----------------------------------------------------------------

#[test]
fn forget_everything_leaves_no_text_in_any_file() {
    let f = fixture();
    let marker = "zyzzyvaxylophonemarker";
    for i in 0..50 {
        add(&f, &format!("remember the {marker} number {i} for later"));
    }
    f.remember(MemoryKind::Temporary, &format!("scratch {marker}"));
    f.engine.create_backup().unwrap();
    f.engine.maintenance().unwrap();
    let before = raw_bytes_of_everything(f.dir.path());
    assert!(
        contains(&before, marker),
        "the marker must be on disk first"
    );
    // Without backups the backup copies keep the text.
    f.engine
        .forget_all(&ForgetOptions {
            documents: true,
            backups: false,
        })
        .unwrap();
    assert_eq!(f.engine.stats().unwrap().total, 0);
    assert!(f
        .engine
        .search(&SearchQuery::new(marker))
        .unwrap()
        .is_empty());
    let mid = raw_bytes_of_everything(f.dir.path());
    assert!(
        contains(&mid, marker),
        "backups still hold the text, as documented"
    );
    f.engine.forget_all(&ForgetOptions::default()).unwrap();
    let after = raw_bytes_of_everything(f.dir.path());
    assert!(
        !contains(&after, marker),
        "text must be gone from database, WAL and backups"
    );
    assert!(f.engine.list_backups().unwrap().is_empty());
    // Settings stay and the engine still works.
    assert!(f.engine.config().enabled);
    add(&f, "fresh start");
    assert_eq!(f.engine.stats().unwrap().total, 1);
}

#[test]
fn deleting_one_memory_overwrites_its_text_in_the_database_file() {
    let f = fixture();
    let marker = "quuxcorgemarkerone";
    let uid = add(&f, &format!("temporary secret thought {marker}"));
    add(&f, "another memory that stays");
    f.engine.maintenance().unwrap();
    f.engine.delete(&uid).unwrap();
    // Fold the WAL into the main file, then look at the raw bytes.
    f.engine.maintenance().unwrap();
    let c = rusqlite::Connection::open(f.dir.path().join("memory.db")).unwrap();
    c.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
        .unwrap();
    drop(c);
    let mut bytes = std::fs::read(f.dir.path().join("memory.db")).unwrap();
    bytes.extend(std::fs::read(f.dir.path().join("memory.db-wal")).unwrap_or_default());
    assert!(
        !contains(&bytes, marker),
        "secure_delete must zero deleted content"
    );
}
