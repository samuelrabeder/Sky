use sky_permissions::paths::canonicalize;

use super::*;

struct Env {
    _dir: tempfile::TempDir,
    home: PathBuf,
    folder: PathBuf,
    undo: PathBuf,
}

fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let home = canonicalize(dir.path()).unwrap();
    let folder = home.join("project");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("a.txt"), "old\n").unwrap();
    Env {
        undo: home.join("data/undo"),
        _dir: dir,
        home,
        folder,
    }
}

impl Env {
    fn open(&self) -> Workspace {
        Workspace::open(&self.undo, "1f-0", &self.folder, Some(&self.home), &[], 7).unwrap()
    }

    fn load(&self) -> R<Workspace> {
        Workspace::load(&self.undo, "1f-0", Some(&self.home), &[])
    }

    fn text(&self, name: &str) -> String {
        fs::read_to_string(self.folder.join(name)).unwrap()
    }
}

/// Writes as a tool does: resolve, look, write.
fn write(w: &Workspace, name: &str, new: &str) -> R<()> {
    let path = w.resolve(&w.root().join(name))?;
    let old = read(&path)?;
    w.write(&path, old.as_deref(), new.as_bytes())
}

fn outcomes(done: &[UndoneFile]) -> Vec<(&str, UndoOutcome)> {
    done.iter().map(|f| (f.path.as_str(), f.outcome)).collect()
}

/// Names below `folder`, to see that nothing is left behind.
fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(folder)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn a_task_is_taken_back_completely() {
    let e = env();
    let w = e.open();
    write(&w, "a.txt", "one\n").unwrap();
    write(&w, "a.txt", "two\n").unwrap();
    write(&w, "src/deep/new.rs", "fn main() {}\n").unwrap();
    write(&w, "src/other.rs", "x").unwrap();
    assert_eq!(
        (e.text("a.txt").as_str(), e.text("src/other.rs").as_str()),
        ("two\n", "x")
    );
    let changed: Vec<_> = w
        .changes()
        .into_iter()
        .map(|c| (c.path, c.created))
        .collect();
    assert_eq!(
        changed,
        [
            ("a.txt".to_owned(), false),
            ("src/deep/new.rs".to_owned(), true),
            ("src/other.rs".to_owned(), true)
        ]
    );

    assert!(w
        .undo(None)
        .iter()
        .all(|f| f.outcome == UndoOutcome::Restored));
    assert_eq!(e.text("a.txt"), "old\n");
    assert_eq!(names(&e.folder), ["a.txt"]);
    assert!(w.changes().is_empty());
    assert_eq!(names(&e.undo.join("1f-0")), [RECORD]);
}

#[test]
fn one_file_can_be_taken_back_after_a_restart() {
    let e = env();
    let w = e.open();
    write(&w, "a.txt", "new\n").unwrap();
    write(&w, "b.txt", "b").unwrap();
    drop(w);

    let w = e.load().unwrap();
    assert!(!w.is_open());
    assert_eq!(
        (w.started_at(), stored(&e.undo).unwrap()),
        (7, vec!["1f-0".to_owned()])
    );
    assert!(matches!(
        write(&w, "c.txt", "c"),
        Err(WorkspaceError::Closed)
    ));
    assert_eq!(
        outcomes(&w.undo(Some("a.txt"))),
        [("a.txt", UndoOutcome::Restored)]
    );
    assert_eq!(
        (e.text("a.txt").as_str(), e.text("b.txt").as_str()),
        ("old\n", "b")
    );
    assert_eq!(e.load().unwrap().changes().len(), 1);

    assert_eq!(forget_older(&e.undo, Duration::from_secs(60)).unwrap(), 0);
    assert!(e.load().is_ok());
    std::thread::sleep(Duration::from_millis(5));
    forget_older(&e.undo, Duration::from_millis(1)).unwrap();
    assert!(matches!(e.load(), Err(WorkspaceError::UnknownTask)));
    assert_eq!(e.text("b.txt"), "b");
}

#[test]
fn a_file_changed_after_the_question_is_not_written() {
    let e = env();
    let w = e.open();
    let path = w.resolve(&e.folder.join("a.txt")).unwrap();
    fs::write(&path, "mine\n").unwrap();
    assert!(matches!(
        w.write(&path, Some(b"old\n"), b"new\n"),
        Err(WorkspaceError::Changed)
    ));
    // A new file that exists by now.
    let new = w.resolve(&e.folder.join("n.txt")).unwrap();
    fs::write(&new, "mine\n").unwrap();
    assert!(matches!(
        w.write(&new, None, b"new\n"),
        Err(WorkspaceError::Changed)
    ));
    // A file that is gone.
    fs::remove_file(&path).unwrap();
    assert!(matches!(
        w.write(&path, Some(b"mine\n"), b"new\n"),
        Err(WorkspaceError::Changed)
    ));
    assert_eq!(e.text("n.txt"), "mine\n");
    assert_eq!(names(&e.folder), ["n.txt"]);
    assert!(w.changes().is_empty());
}

#[test]
fn work_of_others_is_never_taken_back() {
    let e = env();
    let w = e.open();
    write(&w, "a.txt", "sky\n").unwrap();
    write(&w, "n.txt", "sky\n").unwrap();
    fs::write(e.folder.join("a.txt"), "user\n").unwrap();
    fs::write(e.folder.join("n.txt"), "user\n").unwrap();
    assert_eq!(
        outcomes(&w.undo(None)),
        [
            ("n.txt", UndoOutcome::Changed),
            ("a.txt", UndoOutcome::Changed)
        ]
    );
    assert_eq!(
        (e.text("a.txt").as_str(), e.text("n.txt").as_str()),
        ("user\n", "user\n")
    );

    // Sky changes the user's version: undo returns to that one.
    write(&w, "a.txt", "sky again\n").unwrap();
    assert_eq!(
        outcomes(&w.undo(Some("a.txt"))),
        [("a.txt", UndoOutcome::Restored)]
    );
    assert_eq!(e.text("a.txt"), "user\n");
}

#[test]
fn without_a_copy_of_the_old_content_nothing_is_written() {
    let e = env();
    // A file where the copies should go.
    fs::create_dir_all(e.undo.parent().unwrap()).unwrap();
    fs::write(&e.undo, "").unwrap();
    let w = e.open();
    assert!(matches!(
        write(&w, "a.txt", "new"),
        Err(WorkspaceError::Backup(_))
    ));
    assert!(matches!(
        write(&w, "x/n.txt", "new"),
        Err(WorkspaceError::Backup(_))
    ));
    assert_eq!(e.text("a.txt"), "old\n");
    assert_eq!(names(&e.folder), ["a.txt"]);
    assert!(w.changes().is_empty());
}

#[test]
fn a_crash_between_record_and_write_can_be_taken_back() {
    let e = env();
    let w = e.open();
    write(&w, "a.txt", "one\n").unwrap();
    // The record of a second write is saved, the file is not written yet.
    let mut record = w.record().clone();
    w.note(
        &mut record,
        Path::new("a.txt"),
        Some(b"one\n"),
        b"two\n",
        Vec::new(),
    )
    .unwrap();
    w.save(&record).unwrap();
    for on_disk in ["one\n", "two\n"] {
        fs::write(e.folder.join("a.txt"), on_disk).unwrap();
        w.save(&record).unwrap();
        fs::write(w.copy(0), "old\n").unwrap();
        let after = e.load().unwrap();
        assert_eq!(
            outcomes(&after.undo(None)),
            [("a.txt", UndoOutcome::Restored)]
        );
        assert_eq!(e.text("a.txt"), "old\n");
    }
}

#[test]
fn a_closed_task_writes_nothing_even_after_the_question() {
    let e = env();
    let w = e.open();
    let path = w.resolve(&e.folder.join("a.txt")).unwrap();
    w.close();
    assert!(matches!(
        w.write(&path, Some(b"old\n"), b"new"),
        Err(WorkspaceError::Closed)
    ));
    assert_eq!(e.text("a.txt"), "old\n");
}

#[test]
fn folders_and_ids_that_are_not_allowed_are_refused() {
    let e = env();
    let open = |id: &str, folder: &Path| {
        Workspace::open(&e.undo, id, folder, Some(&e.home), &[], 0).is_ok()
    };
    assert!(open("ab-1", &e.folder));
    assert!(!open("ab-1", &e.home));
    assert!(!open("../x", &e.folder));
    assert!(!open("", &e.folder));
    assert!(forget(&e.undo, "..").is_err());
    let w = e.open();
    for bad in ["../x.txt", ".git/config", ".env", "a/../../x"] {
        assert!(write(&w, bad, "x").is_err(), "{bad}");
    }
    fs::create_dir(e.folder.join("d")).unwrap();
    assert!(matches!(write(&w, "d", "x"), Err(WorkspaceError::NotAFile)));
    let big = File::create(e.folder.join("big")).unwrap();
    big.set_len(MAX_FILE_BYTES + 1).unwrap();
    assert!(matches!(
        write(&w, "big", "x"),
        Err(WorkspaceError::TooLarge)
    ));
}

#[cfg(unix)]
mod unix {
    use std::os::unix::fs::{symlink, PermissionsExt};

    use super::*;

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn a_folder_swapped_for_a_link_is_noticed_when_writing() {
        let e = env();
        let w = e.open();
        fs::create_dir(e.folder.join("src")).unwrap();
        fs::create_dir(e.home.join("outside")).unwrap();
        let path = w.resolve(&e.folder.join("src/n.txt")).unwrap();
        fs::remove_dir(e.folder.join("src")).unwrap();
        symlink(e.home.join("outside"), e.folder.join("src")).unwrap();
        assert!(w.write(&path, None, b"x").is_err());
        assert!(names(&e.home.join("outside")).is_empty());
    }

    #[test]
    fn undo_does_not_follow_a_link_out_of_the_folder() {
        let e = env();
        let w = e.open();
        write(&w, "src/n.txt", "sky").unwrap();
        fs::rename(e.folder.join("src"), e.home.join("moved")).unwrap();
        symlink(e.home.join("moved"), e.folder.join("src")).unwrap();
        assert_eq!(
            outcomes(&w.undo(None)),
            [("src/n.txt", UndoOutcome::Changed)]
        );
        assert_eq!(names(&e.home.join("moved")), ["n.txt"]);
    }

    #[test]
    fn a_link_inside_the_folder_changes_its_target_and_stays() {
        let e = env();
        let w = e.open();
        symlink("a.txt", e.folder.join("link")).unwrap();
        write(&w, "link", "new\n").unwrap();
        assert_eq!(e.text("a.txt"), "new\n");
        assert!(fs::symlink_metadata(e.folder.join("link"))
            .unwrap()
            .is_symlink());
        assert_eq!(w.changes()[0].path, "a.txt");
    }

    #[test]
    fn permissions_are_kept_and_copies_are_private() {
        let e = env();
        let w = e.open();
        let script = e.folder.join("a.txt");
        fs::set_permissions(&script, fs::Permissions::from_mode(0o750)).unwrap();
        write(&w, "a.txt", "new\n").unwrap();
        assert_eq!(mode(&script), 0o750);
        w.undo(None);
        assert_eq!(mode(&script), 0o750);

        write(&w, "a.txt", "new\n").unwrap();
        write(&w, "n.txt", "n").unwrap();
        // As any program would make it: readable by the mask, never runnable.
        fs::write(e.folder.join("plain"), "").unwrap();
        assert_eq!(mode(&e.folder.join("n.txt")), mode(&e.folder.join("plain")));
        let dir = e.undo.join("1f-0");
        assert_eq!(mode(&dir), 0o700);
        for name in names(&dir) {
            assert_eq!(mode(&dir.join(&name)), 0o600, "{name}");
        }
    }

    #[test]
    fn a_write_protected_file_is_not_replaced() {
        // The administrator may write anywhere, so this shows nothing there.
        if ignores_permissions() {
            return;
        }
        let e = env();
        let w = e.open();
        fs::set_permissions(e.folder.join("a.txt"), fs::Permissions::from_mode(0o444)).unwrap();
        assert!(write(&w, "a.txt", "new").is_err());
        assert_eq!(e.text("a.txt"), "old\n");
    }

    fn ignores_permissions() -> bool {
        // Only root may open its own write-protected file for writing.
        let file = tempfile::NamedTempFile::new().unwrap();
        fs::set_permissions(file.path(), fs::Permissions::from_mode(0o444)).unwrap();
        writable(file.path()).is_ok()
    }
}
