//! Task folders (ADR 0023): the user opens a folder for a task, the model may
//! write there after a question, and the changes can be taken back. The files
//! are handled in [`sky_agent::workspace`].

use std::collections::HashMap;
use std::error::Error;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use sky_agent::workspace::{self, ChangedFile, UndoneFile, Workspace, WorkspaceError};
use sky_agent::{builtin, ToolSet};
use sky_permissions::paths::PathError;
use sky_permissions::{Broker, BrokerError, Level, TaskGrant};
use sky_providers::ProviderError;
use tauri::{AppHandle, Manager};

use super::{chat, Feature};
use crate::error::AppError;
use crate::files;
use crate::state::AppState;

include!("manifest.rs");

pub const FEATURE: Feature = Feature {
    manifest: MANIFEST,
    handler,
    setup: Some(setup),
};

/// Below Sky's data folder.
const UNDO_FOLDER: &str = "undo";
/// Old content is deleted this long after the last change of a task.
const KEEP: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// A folder opened for a task, or an earlier one whose changes can still be
/// taken back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderTask {
    pub id: String,
    pub folder: String,
    /// The model can be given it (`ChatOptions::folder`). Never after a
    /// restart or an emergency stop.
    pub open: bool,
    /// Milliseconds since the epoch.
    pub started_at: u64,
    pub changes: Vec<ChangedFile>,
    /// What the task may do without a question. `null` when it has no grant
    /// any more, for example after permissions were revoked: then everything
    /// is asked.
    pub level: Option<Level>,
    /// Who outside this computer gets what the task reads.
    pub recipient: Option<String>,
}

impl FolderTask {
    fn new(w: &Workspace, broker: &Broker) -> Self {
        let grant = broker.task(w.id()).filter(|_| w.is_open());
        let (level, recipient) = grant.map_or((None, None), |g| (Some(g.level), g.recipient));
        Self {
            level,
            recipient,
            id: w.id().to_owned(),
            folder: w.root().display().to_string(),
            open: w.is_open(),
            started_at: w.started_at(),
            changes: w.changes(),
        }
    }
}

pub struct FolderState {
    /// Holds what each open task may do.
    broker: Arc<Broker>,
    /// `None` without a data folder: there would be no undo, so nothing can
    /// be opened.
    undo_root: Option<PathBuf>,
    home: Option<PathBuf>,
    protected: Vec<PathBuf>,
    /// Every task used in this session. One value per task, so that two
    /// records of it can never disagree.
    tasks: Mutex<HashMap<String, Arc<Workspace>>>,
    count: AtomicU32,
}

impl FolderState {
    fn new(
        broker: Arc<Broker>,
        data_dir: Option<&Path>,
        home: Option<PathBuf>,
        protected: Vec<PathBuf>,
    ) -> Self {
        Self {
            broker,
            undo_root: data_dir.map(|d| d.join(UNDO_FOLDER)),
            home,
            protected,
            tasks: Mutex::default(),
            count: AtomicU32::new(0),
        }
    }

    fn tasks(&self) -> MutexGuard<'_, HashMap<String, Arc<Workspace>>> {
        self.tasks.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn undo_root(&self) -> Result<&Path, AppError> {
        self.undo_root.as_deref().ok_or_else(|| {
            AppError::Io("Sky has no data folder, so changes could not be taken back".into())
        })
    }

    fn open(&self, folder: &Path, recipient: Option<String>) -> Result<FolderTask, AppError> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        let id = format!("{now:x}-{:x}", self.count.fetch_add(1, Ordering::Relaxed));
        let workspace = Workspace::open(
            self.undo_root()?,
            &id,
            folder,
            self.home.as_deref(),
            &self.protected,
            now,
        )?;
        // Kept first: a stop from here on finds and closes it.
        self.tasks().insert(id.clone(), Arc::new(workspace));
        let task = self.grant(&id, Level::default(), recipient);
        if task.is_err() {
            self.close(&id);
        }
        task
    }

    /// Sets what an open task may do, and for whom it reads. Called for a
    /// click of the user only.
    fn grant(
        &self,
        id: &str,
        level: Level,
        recipient: Option<String>,
    ) -> Result<FolderTask, AppError> {
        let not_open = || AppError::InvalidRequest("the task folder is not open any more".into());
        let task = self.tasks().get(id).cloned().ok_or_else(not_open)?;
        let grant = TaskGrant {
            folder: task.root().to_path_buf(),
            level,
            recipient,
        };
        self.broker
            .begin_task(id, grant)
            .map_err(|e: BrokerError| AppError::InvalidRequest(e.to_string()))?;
        // Closed in between: the grant must not outlive it.
        if !task.is_open() {
            self.broker.end_task(id);
            return Err(not_open());
        }
        Ok(FolderTask::new(&task, &self.broker))
    }

    fn get(&self, id: &str) -> Result<Arc<Workspace>, AppError> {
        let mut tasks = self.tasks();
        if let Some(task) = tasks.get(id) {
            return Ok(task.clone());
        }
        let task = Arc::new(Workspace::load(
            self.undo_root()?,
            id,
            self.home.as_deref(),
            &self.protected,
        )?);
        tasks.insert(id.to_owned(), task.clone());
        Ok(task)
    }

    /// The open tasks and the ones with changes to take back, newest first.
    /// Tasks whose folder is gone are left out.
    fn list(&self) -> Result<Vec<FolderTask>, AppError> {
        let Some(root) = &self.undo_root else {
            return Ok(Vec::new());
        };
        let mut ids = workspace::stored(root).map_err(WorkspaceError::from)?;
        ids.extend(self.tasks().keys().cloned());
        ids.sort_unstable();
        ids.dedup();
        let mut tasks: Vec<FolderTask> = ids
            .iter()
            .filter_map(|id| match self.get(id) {
                Ok(task) => Some(FolderTask::new(&task, &self.broker)),
                Err(e) => {
                    tracing::debug!("an earlier task folder cannot be used: {e}");
                    None
                }
            })
            .filter(|t| t.open || !t.changes.is_empty())
            .collect();
        tasks.sort_by_key(|t| std::cmp::Reverse(t.started_at));
        Ok(tasks)
    }

    fn close(&self, id: &str) {
        if let Some(task) = self.tasks().get(id).cloned() {
            task.close();
        }
        self.broker.end_task(id);
    }

    fn close_all(&self) {
        let tasks: Vec<_> = self.tasks().values().cloned().collect();
        for task in tasks {
            task.close();
            self.broker.end_task(task.id());
        }
    }

    fn undo(&self, id: &str, path: Option<&str>) -> Result<Vec<UndoneFile>, AppError> {
        let done = self.get(id)?.undo(path);
        if path.is_some() && done.is_empty() {
            return Err(AppError::NotFound(
                "Sky has no change of this file to take back".into(),
            ));
        }
        Ok(done)
    }

    fn forget(&self, id: &str) -> Result<(), AppError> {
        // Held until the end, so that the task is not loaded again meanwhile.
        let mut tasks = self.tasks();
        if let Some(task) = tasks.remove(id) {
            task.close();
        }
        self.broker.end_task(id);
        Ok(workspace::forget(self.undo_root()?, id)?)
    }

    /// The tools for a chat in the open folder `id`.
    pub fn tools(&self, id: &str) -> Result<ToolSet, ProviderError> {
        let task = self
            .tasks()
            .get(id)
            .filter(|t| t.is_open())
            .cloned()
            .ok_or_else(|| {
                ProviderError::InvalidRequest("the task folder is not open any more".into())
            })?;
        builtin::tools_in_folder(self.home.as_deref(), &self.protected, &task)
            .map_err(|e| ProviderError::Config(format!("the tools are not available: {e}")))
    }
}

impl From<WorkspaceError> for AppError {
    fn from(e: WorkspaceError) -> Self {
        match e {
            WorkspaceError::Path(PathError::TooWide) => Self::InvalidRequest(
                "This folder is too wide for a task. Pick a folder inside your home folder or on \
                 another drive, not the home folder itself."
                    .into(),
            ),
            WorkspaceError::Path(PathError::Sensitive(what)) => Self::InvalidRequest(format!(
                "Sky does not work in this folder because it holds {what}."
            )),
            WorkspaceError::UnknownTask => {
                Self::NotFound("There is nothing left to take back for this task.".into())
            }
            e => Self::Io(e.to_string()),
        }
    }
}

fn setup(app: &AppHandle) -> Result<(), Box<dyn Error>> {
    let state = app.state::<AppState>();
    let folders = FolderState::new(
        state.permissions.clone(),
        state.data_dir.as_deref(),
        dirs::home_dir(),
        state.own_data.clone(),
    );
    if let Some(root) = folders.undo_root.clone() {
        tauri::async_runtime::spawn_blocking(move || match workspace::forget_older(&root, KEEP) {
            Ok(0) => {}
            Ok(left) => tracing::warn!(left, "old task data could not be deleted"),
            Err(e) => tracing::warn!("old task data could not be looked at: {e}"),
        });
    }
    app.manage(folders);
    let handle = app.clone();
    state
        .stop
        .on_stop(move || handle.state::<FolderState>().close_all())
        .keep();
    Ok(())
}

async fn work<T: Send + 'static>(
    app: AppHandle,
    f: impl FnOnce(&FolderState) -> Result<T, AppError> + Send + 'static,
) -> Result<T, AppError> {
    tauri::async_runtime::spawn_blocking(move || f(&app.state::<FolderState>()))
        .await
        .map_err(|e| AppError::Io(format!("background task failed: {e}")))?
}

/// Lets the user pick a folder in the system dialog and opens it for a task.
/// `null` when they cancelled. The window cannot name the folder itself.
/// It starts at [`Level::Ask`]. The window has told the user before that what
/// is read goes to this provider.
#[tauri::command]
pub async fn folder_open(
    app: AppHandle,
    provider_id: String,
    model: String,
) -> Result<Option<FolderTask>, AppError> {
    let recipient = receiver(&app, &provider_id, &model)?;
    let Some(folder) = files::pick_folder(&app).await? else {
        return Ok(None);
    };
    work(app, move |f| f.open(Path::new(&folder), recipient).map(Some)).await
}

fn receiver(app: &AppHandle, provider_id: &str, model: &str) -> Result<Option<String>, AppError> {
    let provider = app
        .state::<AppState>()
        .providers
        .get(provider_id)
        .map_err(|e| AppError::InvalidRequest(e.to_string()))?;
    Ok(chat::recipient(&provider.info(), model))
}

/// Sets what an open task may do without a question, and agrees that what it
/// reads goes to this provider. Only for a click of the user.
#[tauri::command]
pub async fn folder_grant(
    app: AppHandle,
    id: String,
    level: Level,
    provider_id: String,
    model: String,
) -> Result<FolderTask, AppError> {
    let recipient = receiver(&app, &provider_id, &model)?;
    work(app, move |f| f.grant(&id, level, recipient)).await
}

/// Open tasks and earlier ones whose changes can be taken back.
#[tauri::command]
pub async fn folder_tasks(app: AppHandle) -> Result<Vec<FolderTask>, AppError> {
    work(app, FolderState::list).await
}

/// Ends writing in the folder. Its changes can still be taken back.
#[tauri::command]
pub async fn folder_close(app: AppHandle, id: String) -> Result<(), AppError> {
    work(app, move |f| {
        f.close(&id);
        Ok(())
    })
    .await
}

/// Takes back one file (`path` as in [`ChangedFile`]) or the whole task.
#[tauri::command]
pub async fn folder_undo(
    app: AppHandle,
    id: String,
    path: Option<String>,
) -> Result<Vec<UndoneFile>, AppError> {
    work(app, move |f| f.undo(&id, path.as_deref())).await
}

/// Deletes the old content kept for a task. The files stay as they are.
#[tauri::command]
pub async fn folder_forget(app: AppHandle, id: String) -> Result<(), AppError> {
    work(app, move |f| f.forget(&id)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use sky_permissions::{
        Capability, Config, Evaluation, MemoryAudit, MemoryPolicyStore, Request, Scope,
    };

    fn broker() -> Arc<Broker> {
        Arc::new(
            Broker::new(
                Arc::new(MemoryPolicyStore::new()),
                Arc::new(MemoryAudit::default()),
                Config::default(),
            )
            .0,
        )
    }

    fn state(dir: &Path) -> FolderState {
        let home = sky_permissions::paths::canonicalize(dir).unwrap();
        std::fs::create_dir_all(home.join("project")).unwrap();
        let data = home.join("data");
        FolderState::new(broker(), Some(&data), Some(home.clone()), vec![data.clone()])
    }

    #[test]
    fn a_task_lives_until_it_is_closed_and_leaves_nothing_without_changes() {
        let dir = tempfile::tempdir().unwrap();
        let s = state(dir.path());
        let folder = dir.path().join("project");
        let task = s.open(&folder, None).unwrap();
        assert!(task.open);
        assert_eq!(s.list().unwrap(), std::slice::from_ref(&task));
        assert!(s.tools(&task.id).is_ok());
        s.close_all();
        assert!(s.tools(&task.id).is_err());
        assert!(s.list().unwrap().is_empty());
        assert!(!dir.path().join("data/undo").exists());
        assert!(s.tools("0-0").is_err());
    }

    #[test]
    fn changes_can_be_taken_back_and_forgotten_after_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let undo = dir.path().join("data/undo/1-0");
        let folder = dir.path().join("project");
        let first = state(dir.path());
        std::fs::create_dir_all(&undo).unwrap();
        std::fs::write(folder.join("n.txt"), "hi").unwrap();
        // SHA-256 of "hi".
        let hash = "8f434346648f6b96df89dda901c5176b10a6d83961dd3c1ac88b59b2dc327aa4";
        std::fs::write(
            undo.join("task.json"),
            serde_json::json!({
                "version": 1, "folder": folder, "started_at": 5, "next": 0,
                "files": [{"path": "n.txt", "before": null, "written": [hash], "folders": []}]
            })
            .to_string(),
        )
        .unwrap();
        let tasks = first.list().unwrap();
        assert_eq!((tasks.len(), tasks[0].open), (1, false));
        assert_eq!(
            serde_json::to_value(&tasks[0].changes).unwrap(),
            serde_json::json!([{"path": "n.txt", "created": true}])
        );
        assert!(first.undo("1-0", Some("other")).is_err());
        assert_eq!(first.undo("1-0", None).unwrap().len(), 1);
        assert!(!folder.join("n.txt").exists());
        first.forget("1-0").unwrap();
        assert!(!undo.exists());
        assert_eq!(first.undo("1-0", None).unwrap_err().code(), "notFound");
    }

    #[test]
    fn wide_folders_are_refused_with_a_reason() {
        let dir = tempfile::tempdir().unwrap();
        let s = state(dir.path());
        let e = s.open(dir.path(), None).unwrap_err();
        assert_eq!(e.code(), "invalidRequest");
        assert!(e.to_string().contains("too wide"));
        assert!(FolderState::new(broker(), None, None, Vec::new())
            .open(&dir.path().join("project"), None)
            .is_err());
    }

    #[test]
    fn a_grant_follows_the_task() {
        let dir = tempfile::tempdir().unwrap();
        let s = state(dir.path());
        let folder = dir.path().join("project");
        let cloud = Some("OpenAI (api.openai.com)".to_owned());
        let task = s.open(&folder, None).unwrap();
        assert_eq!((task.level, &task.recipient), (Some(Level::Ask), &None));
        let task = s.grant(&task.id, Level::AcceptEdits, cloud.clone()).unwrap();
        assert_eq!((task.level, &task.recipient), (Some(Level::AcceptEdits), &cloud));

        let inside = Path::new(&task.folder).join("a.txt");
        let read = Request::new(Capability::FileRead, Scope::Path(inside))
            .recipient(cloud.as_deref())
            .task(Some(&task.id));
        assert!(matches!(s.broker.evaluate(&read), Evaluation::Allow(_)));

        // Revoking leaves the folder open, but everything is asked again.
        s.broker.revoke_all_allows().unwrap();
        assert_eq!(s.list().unwrap()[0].level, None);
        assert_eq!(s.broker.evaluate(&read), Evaluation::Ask);
        s.grant(&task.id, Level::Plan, None).unwrap();
        s.close(&task.id);
        assert_eq!(s.broker.task(&task.id), None);
        assert!(s.grant(&task.id, Level::Ask, None).is_err());
        assert_eq!(s.broker.task(&task.id), None);

        s.broker.emergency_stop();
        assert!(s.open(&folder, None).is_err());
        assert!(s.list().unwrap().is_empty());
    }
}
