//! Maintenance commands that run without opening a window.
//!
//! ```text
//! sky-desktop --list-snapshots
//! sky-desktop --restore-data [<snapshot-id>|latest] --yes
//! sky-desktop --purge-credentials --yes
//! sky-desktop --purge-user-data --yes
//! ```
//!
//! They exist for the cases where the window cannot help: a new version that
//! does not start (restore the data it replaced), and uninstalling cleanly
//! (installers cannot reach the OS credential store or the login item).
//! Anything that destroys or replaces data needs `--yes`.
//!
//! On Windows the app has no console, so the commands report through their
//! exit code (0 = done) only; the NSIS uninstaller uses that.

use std::io::Write;
use std::path::{Path, PathBuf};

use sky_update::snapshot::{self, DataLocations};

use crate::secrets::{account_for, SecretStore, SERVICE};

/// Folder-name leaves that may be deleted by `--purge-user-data`: the Tauri
/// identifier folders and the portable data folder. Nothing else.
const DELETABLE_LEAVES: [&str; 2] = [SERVICE, sky_update::portable::DATA_FOLDER];
/// Name of the login item (see `tauri_plugin_autostart` in `lib.rs`).
pub const AUTOSTART_NAME: &str = "Sky";

#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    ListSnapshots,
    RestoreData { id: Option<String> },
    PurgeCredentials,
    PurgeUserData,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Request {
    pub action: Action,
    pub yes: bool,
}

/// Returns `Ok(None)` when the arguments are an ordinary start of the app.
pub fn parse(args: &[String]) -> Result<Option<Request>, String> {
    let mut action = None;
    let mut yes = false;
    let mut it = args.iter().skip(1).peekable();
    while let Some(arg) = it.next() {
        let next_action = match arg.as_str() {
            "--yes" => {
                yes = true;
                continue;
            }
            "--list-snapshots" => Action::ListSnapshots,
            "--purge-credentials" => Action::PurgeCredentials,
            "--purge-user-data" => Action::PurgeUserData,
            "--restore-data" => {
                let id = it
                    .next_if(|a| !a.starts_with("--"))
                    .filter(|a| a.as_str() != "latest")
                    .cloned();
                Action::RestoreData { id }
            }
            _ => continue, // not ours (for example --autostarted)
        };
        if action.replace(next_action).is_some() {
            return Err("only one maintenance command can be given at a time".into());
        }
    }
    Ok(action.map(|action| Request { action, yes }))
}

/// Everything a command touches, so tests can point it at a temp folder.
pub struct Env<'a> {
    pub locations: DataLocations,
    /// Directories removed by `--purge-user-data`, besides the snapshots.
    pub extra_dirs: Vec<PathBuf>,
    pub secrets: &'a dyn SecretStore,
    pub remove_autostart: &'a dyn Fn() -> Result<(), String>,
}

/// Runs a request and returns the process exit code.
pub fn execute(req: &Request, env: &Env<'_>, out: &mut dyn Write) -> i32 {
    let result = match &req.action {
        Action::ListSnapshots => list_snapshots(env, out),
        Action::RestoreData { id } => restore_data(env, id.as_deref(), req.yes, out),
        Action::PurgeCredentials => require_yes(req.yes).and_then(|()| purge_credentials(env, out)),
        Action::PurgeUserData => require_yes(req.yes).and_then(|()| purge_user_data(env, out)),
    };
    match result {
        Ok(()) => 0,
        Err(e) => {
            let _ = writeln!(out, "sky: {e}");
            1
        }
    }
}

fn require_yes(yes: bool) -> Result<(), String> {
    if yes {
        Ok(())
    } else {
        Err("this changes or deletes data; run it again with --yes to confirm".into())
    }
}

fn list_snapshots(env: &Env<'_>, out: &mut dyn Write) -> Result<(), String> {
    let all = snapshot::list(&env.locations);
    if all.is_empty() {
        let _ = writeln!(
            out,
            "No snapshots in {}.",
            env.locations.data_dir.join(snapshot::BACKUP_DIR).display()
        );
    }
    for s in all {
        let m = s.manifest;
        let _ = writeln!(
            out,
            "{}  {} -> {}  schema {}  [{}]",
            m.id,
            m.from_version,
            m.to_version,
            m.db_schema_version.map_or("-".into(), |v| v.to_string()),
            m.files.join(", ")
        );
    }
    Ok(())
}

fn restore_data(
    env: &Env<'_>,
    id: Option<&str>,
    yes: bool,
    out: &mut dyn Write,
) -> Result<(), String> {
    let snap = match id {
        Some(id) => snapshot::find(&env.locations, id).map_err(|e| e.to_string())?,
        None => snapshot::list(&env.locations)
            .into_iter()
            .next()
            .ok_or("there is no snapshot to restore")?,
    };
    let m = &snap.manifest;
    let _ = writeln!(
        out,
        "Snapshot {} ({} -> {}, schema {}).",
        m.id,
        m.from_version,
        m.to_version,
        m.db_schema_version.map_or("-".into(), |v| v.to_string())
    );
    require_yes(yes)?;
    let done = snapshot::restore(&env.locations, &snap).map_err(|e| e.to_string())?;
    let _ = writeln!(out, "Restored: {}.", done.restored.join(", "));
    for k in done.kept {
        let _ = writeln!(out, "Kept the replaced file as {}", k.display());
    }
    Ok(())
}

/// Ids of the providers in `providers.json`; tolerant of a missing or
/// damaged file (then only the built-in id is returned).
fn provider_ids(config_dir: &Path) -> Vec<String> {
    let mut ids = vec!["ollama".to_owned()];
    let Ok(text) = std::fs::read_to_string(config_dir.join("providers.json")) else {
        return ids;
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return ids;
    };
    if let Some(list) = value.get("providers").and_then(|p| p.as_array()) {
        ids.extend(
            list.iter()
                .filter_map(|p| p.get("id").and_then(|i| i.as_str()))
                .map(str::to_owned),
        );
    }
    ids.sort();
    ids.dedup();
    ids
}

fn purge_credentials(env: &Env<'_>, out: &mut dyn Write) -> Result<(), String> {
    let mut failures = Vec::new();
    for id in provider_ids(&env.locations.config_dir) {
        match env.secrets.delete(&account_for(&id)) {
            Ok(()) => {
                let _ = writeln!(
                    out,
                    "Removed stored key for provider {id} (if there was one)."
                );
            }
            Err(e) => failures.push(format!("{id}: {e}")),
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "some credentials could not be removed: {}",
            failures.join("; ")
        ))
    }
}

fn leaf_is_deletable(dir: &Path) -> bool {
    dir.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| DELETABLE_LEAVES.contains(&n))
        && dir.components().count() > 2
}

fn purge_user_data(env: &Env<'_>, out: &mut dyn Write) -> Result<(), String> {
    let mut problems = Vec::new();
    if let Err(e) = purge_credentials(env, out) {
        problems.push(e);
    }
    if let Err(e) = (env.remove_autostart)() {
        problems.push(format!("login item: {e}"));
    } else {
        let _ = writeln!(out, "Removed the login item (if there was one).");
    }
    let mut dirs = vec![
        env.locations.data_dir.clone(),
        env.locations.config_dir.clone(),
    ];
    dirs.extend(env.extra_dirs.iter().cloned());
    dirs.sort();
    dirs.dedup();
    for dir in dirs {
        if !leaf_is_deletable(&dir) {
            problems.push(format!(
                "refusing to delete {}: not a Sky folder",
                dir.display()
            ));
            continue;
        }
        match std::fs::remove_dir_all(&dir) {
            Ok(()) => {
                let _ = writeln!(out, "Deleted {}", dir.display());
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => problems.push(format!("{}: {e}", dir.display())),
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("; "))
    }
}

/// The login item belongs to the OS; remove it the way `auto-launch` made it.
pub fn remove_autostart() -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let Some(dir) = dirs::config_dir() else {
            return Ok(());
        };
        remove_if_exists(
            &dir.join("autostart")
                .join(format!("{AUTOSTART_NAME}.desktop")),
        )
    }
    #[cfg(target_os = "macos")]
    {
        let Some(home) = dirs::home_dir() else {
            return Ok(());
        };
        remove_if_exists(
            &home
                .join("Library/LaunchAgents")
                .join(format!("{AUTOSTART_NAME}.plist")),
        )
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: no console flash while uninstalling.
        let status = std::process::Command::new("reg")
            .args([
                "delete",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                AUTOSTART_NAME,
                "/f",
            ])
            .creation_flags(0x0800_0000)
            .output()
            .map_err(|e| e.to_string())?;
        // Exit code 1 means the value does not exist, which is fine.
        let _ = status;
        Ok(())
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        Ok(())
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn remove_if_exists(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// The `.AppImage` file this process runs from, if it is one.
pub fn appimage_path() -> Option<PathBuf> {
    std::env::var_os("APPIMAGE").map(PathBuf::from)
}

/// The real directories of this installation. Portable copies keep their data
/// beside the executable; everything else follows the platform conventions
/// that Tauri uses for the bundle identifier.
pub fn real_environment(secrets: &dyn SecretStore) -> Option<(DataLocations, Vec<PathBuf>)> {
    let exe = std::env::current_exe().ok()?;
    let _ = secrets;
    if let Some(p) = sky_update::portable::detect(&exe, appimage_path().as_deref()) {
        return Some((
            DataLocations {
                data_dir: p.data_dir,
                config_dir: p.config_dir,
            },
            vec![p.root],
        ));
    }
    let identifier = SERVICE;
    let data = dirs::data_dir()?.join(identifier);
    let config = dirs::config_dir()?.join(identifier);
    let mut extra = Vec::new();
    if let Some(local) = dirs::data_local_dir() {
        extra.push(local.join(identifier));
    }
    if let Some(cache) = dirs::cache_dir() {
        extra.push(cache.join(identifier));
    }
    Some((
        DataLocations {
            data_dir: data,
            config_dir: config,
        },
        extra,
    ))
}

/// Entry point called first thing in `run()`: handles a maintenance command
/// and returns its exit code, or `None` for a normal start.
pub fn run_if_requested() -> Option<i32> {
    let args: Vec<String> = std::env::args().collect();
    let request = match parse(&args) {
        Ok(None) => return None,
        Ok(Some(r)) => r,
        Err(e) => {
            eprintln!("sky: {e}");
            return Some(2);
        }
    };
    let secrets = crate::secrets::KeyringStore;
    let Some((locations, extra_dirs)) = real_environment(&secrets) else {
        eprintln!("sky: could not determine the data folders of this installation");
        return Some(1);
    };
    let env = Env {
        locations,
        extra_dirs,
        secrets: &secrets,
        remove_autostart: &remove_autostart,
    };
    Some(execute(&request, &env, &mut std::io::stdout()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    #[derive(Default)]
    struct MemSecrets(Mutex<HashMap<String, String>>);
    impl SecretStore for MemSecrets {
        fn get(&self, a: &str) -> Result<Option<String>, String> {
            Ok(self.0.lock().unwrap().get(a).cloned())
        }
        fn set(&self, a: &str, s: &str) -> Result<(), String> {
            self.0.lock().unwrap().insert(a.into(), s.into());
            Ok(())
        }
        fn delete(&self, a: &str) -> Result<(), String> {
            self.0.lock().unwrap().remove(a);
            Ok(())
        }
    }

    fn args(a: &[&str]) -> Vec<String> {
        std::iter::once("sky-desktop")
            .chain(a.iter().copied())
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn ordinary_starts_are_not_maintenance() {
        assert_eq!(parse(&args(&[])).unwrap(), None);
        assert_eq!(parse(&args(&["--autostarted"])).unwrap(), None);
        assert_eq!(parse(&args(&["--yes"])).unwrap(), None);
    }

    #[test]
    fn commands_and_confirmation_are_parsed() {
        assert_eq!(
            parse(&args(&["--restore-data", "--yes"])).unwrap(),
            Some(Request {
                action: Action::RestoreData { id: None },
                yes: true
            })
        );
        assert_eq!(
            parse(&args(&["--restore-data", "latest"]))
                .unwrap()
                .unwrap()
                .action,
            Action::RestoreData { id: None }
        );
        assert_eq!(
            parse(&args(&["--restore-data", "000-a-to-b", "--yes"]))
                .unwrap()
                .unwrap()
                .action,
            Action::RestoreData {
                id: Some("000-a-to-b".into())
            }
        );
        assert_eq!(
            parse(&args(&["--purge-user-data"])).unwrap(),
            Some(Request {
                action: Action::PurgeUserData,
                yes: false
            })
        );
        assert!(parse(&args(&["--purge-user-data", "--list-snapshots"])).is_err());
    }

    struct Fixture {
        tmp: tempfile::TempDir,
        secrets: MemSecrets,
    }

    impl Fixture {
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            for d in [
                "a/dev.sky.desktop",
                "b/dev.sky.desktop",
                "c/dev.sky.desktop",
                "keep",
            ] {
                std::fs::create_dir_all(tmp.path().join(d)).unwrap();
            }
            std::fs::write(tmp.path().join("keep/important.txt"), "x").unwrap();
            std::fs::write(
                tmp.path().join("b/dev.sky.desktop/providers.json"),
                r#"{"version":1,"providers":[{"id":"openai-1"},{"id":"custom-2"},{"nope":1}]}"#,
            )
            .unwrap();
            let secrets = MemSecrets::default();
            for id in ["ollama", "openai-1", "custom-2", "unrelated"] {
                secrets.set(&account_for(id), "secret").unwrap();
            }
            Fixture { tmp, secrets }
        }

        fn env<'a>(&'a self, autostart: &'a dyn Fn() -> Result<(), String>) -> Env<'a> {
            Env {
                locations: DataLocations {
                    data_dir: self.tmp.path().join("a/dev.sky.desktop"),
                    config_dir: self.tmp.path().join("b/dev.sky.desktop"),
                },
                extra_dirs: vec![self.tmp.path().join("c/dev.sky.desktop")],
                secrets: &self.secrets,
                remove_autostart: autostart,
            }
        }
    }

    #[test]
    fn destructive_commands_do_nothing_without_yes() {
        let f = Fixture::new();
        let ok = || Ok(());
        let env = f.env(&ok);
        let mut out = Vec::new();
        for action in [Action::PurgeUserData, Action::PurgeCredentials] {
            assert_eq!(execute(&Request { action, yes: false }, &env, &mut out), 1);
        }
        assert!(f.tmp.path().join("a/dev.sky.desktop").exists());
        assert!(f.secrets.get(&account_for("openai-1")).unwrap().is_some());
        assert!(String::from_utf8(out).unwrap().contains("--yes"));
    }

    #[test]
    fn purge_user_data_removes_keys_login_item_and_only_sky_folders() {
        let f = Fixture::new();
        let called = Mutex::new(false);
        let autostart = || {
            *called.lock().unwrap() = true;
            Ok(())
        };
        let env = f.env(&autostart);
        let mut out = Vec::new();
        let code = execute(
            &Request {
                action: Action::PurgeUserData,
                yes: true,
            },
            &env,
            &mut out,
        );
        assert_eq!(code, 0, "{}", String::from_utf8_lossy(&out));
        assert!(*called.lock().unwrap());
        for d in ["a", "b", "c"] {
            assert!(
                !f.tmp.path().join(d).join("dev.sky.desktop").exists(),
                "{d}"
            );
        }
        assert!(f.tmp.path().join("keep/important.txt").exists());
        for id in ["ollama", "openai-1", "custom-2"] {
            assert_eq!(f.secrets.get(&account_for(id)).unwrap(), None, "{id}");
        }
        assert!(
            f.secrets.get(&account_for("unrelated")).unwrap().is_some(),
            "only providers listed in providers.json are removed"
        );
    }

    #[test]
    fn it_refuses_to_delete_folders_that_are_not_sky_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let victim = tmp.path().join("Documents");
        std::fs::create_dir_all(&victim).unwrap();
        let secrets = MemSecrets::default();
        let ok = || Ok(());
        let env = Env {
            locations: DataLocations {
                data_dir: victim.clone(),
                config_dir: PathBuf::from("/"),
            },
            extra_dirs: vec![],
            secrets: &secrets,
            remove_autostart: &ok,
        };
        let mut out = Vec::new();
        let code = execute(
            &Request {
                action: Action::PurgeUserData,
                yes: true,
            },
            &env,
            &mut out,
        );
        assert_eq!(code, 1);
        assert!(victim.exists());
        assert!(String::from_utf8(out).unwrap().contains("refusing"));
    }

    #[test]
    fn a_failing_login_item_does_not_stop_the_rest() {
        let f = Fixture::new();
        let fail = || Err("boom".to_owned());
        let env = f.env(&fail);
        let mut out = Vec::new();
        let code = execute(
            &Request {
                action: Action::PurgeUserData,
                yes: true,
            },
            &env,
            &mut out,
        );
        assert_eq!(code, 1);
        assert!(!f.tmp.path().join("a/dev.sky.desktop").exists());
        assert!(String::from_utf8(out).unwrap().contains("login item: boom"));
    }

    #[test]
    fn restore_and_list_work_on_real_snapshots() {
        let f = Fixture::new();
        let ok = || Ok(());
        let env = f.env(&ok);
        let db = env.locations.data_dir.join("sky.db");
        let write = |value: &str| {
            let c = rusqlite::Connection::open(&db).unwrap();
            c.execute_batch("CREATE TABLE IF NOT EXISTS s (v); DELETE FROM s")
                .unwrap();
            c.execute("INSERT INTO s VALUES (?1)", [value]).unwrap();
        };
        write("old");
        snapshot::create(&env.locations, "0.1.0", "0.2.0", "test")
            .unwrap()
            .unwrap();
        write("new");

        let mut out = Vec::new();
        assert_eq!(
            execute(
                &Request {
                    action: Action::ListSnapshots,
                    yes: false
                },
                &env,
                &mut out
            ),
            0
        );
        assert!(String::from_utf8_lossy(&out).contains("0.1.0 -> 0.2.0"));

        let mut out = Vec::new();
        let no = Request {
            action: Action::RestoreData { id: None },
            yes: false,
        };
        assert_eq!(execute(&no, &env, &mut out), 1);
        let value = |p: &Path| -> String {
            rusqlite::Connection::open(p)
                .unwrap()
                .query_row("SELECT v FROM s", [], |r| r.get(0))
                .unwrap()
        };
        assert_eq!(value(&db), "new", "nothing changes without --yes");

        let yes = Request {
            action: Action::RestoreData { id: None },
            yes: true,
        };
        assert_eq!(
            execute(&yes, &env, &mut out),
            0,
            "{}",
            String::from_utf8_lossy(&out)
        );
        assert_eq!(value(&db), "old");
    }

    #[test]
    fn restore_without_snapshots_fails_clearly() {
        let f = Fixture::new();
        let ok = || Ok(());
        let env = f.env(&ok);
        let mut out = Vec::new();
        let req = Request {
            action: Action::RestoreData { id: None },
            yes: true,
        };
        assert_eq!(execute(&req, &env, &mut out), 1);
        assert!(String::from_utf8(out).unwrap().contains("no snapshot"));
    }
}
