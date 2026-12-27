//! Downloading, checking and deleting the speech recognition model (TD26).
//!
//! The files, their checksums and licences are fixed in `sky-assets`. This module runs at most
//! one download at a time in the background, so it goes on when the settings are closed, and
//! reports every change as `voice.model` on the bus. Nothing is downloaded unless the user asks
//! for it in the settings, which show size, source and licences first.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::Serialize;
use sky_assets::{Asset, AssetError, Credit, Downloader, Phase, Progress};
use sky_automation::KillSwitch;
use tokio::sync::oneshot;

/// About ten progress updates per second.
const MIN_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ModelState {
    /// Not there, or only partly (then `completed` is not 0).
    Missing,
    Downloading,
    /// Files that are already there are being read.
    Checking,
    Installed,
}

/// Why the last download failed; the UI words it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ModelProblem {
    Network,
    Checksum,
    DiskFull,
    Io,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelStatus {
    pub state: ModelState,
    /// Bytes in place, out of `total`.
    pub completed: u64,
    pub total: u64,
    pub problem: Option<ModelProblem>,
    /// Sky looks after the folder. False when `SKY_VOICE_MODEL_DIR` names another one (or there
    /// is no data folder): Sky then neither downloads nor deletes anything.
    pub managed: bool,
    pub credits: &'static [Credit],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ModelError {
    #[error("the speech model folder is not managed by Sky")]
    NotManaged,
    #[error("the speech model is being downloaded; stop that first")]
    Busy,
    #[error("the speech model could not be deleted")]
    Delete,
}

type Listener = Arc<dyn Fn(&ModelStatus) + Send + Sync>;

struct Running {
    progress: Progress,
    /// Taken when a stop was asked for.
    stop: Option<oneshot::Sender<()>>,
}

#[derive(Default)]
struct Inner {
    running: Option<Running>,
    problem: Option<ModelProblem>,
}

#[derive(Clone)]
pub struct SpeechModel {
    asset: Asset,
    /// `None` when Sky does not manage the folder.
    dir: Option<PathBuf>,
    inner: Arc<Mutex<Inner>>,
    listener: Listener,
}

impl SpeechModel {
    /// `dir` is the folder to manage, `None` when there is none.
    pub fn new(asset: Asset, dir: Option<PathBuf>, listener: Listener) -> Self {
        Self {
            asset,
            dir,
            inner: Arc::default(),
            listener,
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn status(&self) -> ModelStatus {
        let (running, problem) = {
            let g = self.lock();
            (g.running.as_ref().map(|r| r.progress), g.problem)
        };
        let dir = self.dir.as_deref();
        let (state, completed) = match (running, dir) {
            (Some(p), _) => (
                match p.phase {
                    Phase::Downloading => ModelState::Downloading,
                    Phase::Checking => ModelState::Checking,
                },
                p.completed,
            ),
            (None, Some(dir)) if self.asset.is_installed(dir) => {
                (ModelState::Installed, self.asset.size())
            }
            (None, dir) => (
                ModelState::Missing,
                dir.map_or(0, |d| self.asset.bytes_present(d)),
            ),
        };
        ModelStatus {
            state,
            completed,
            total: self.asset.size(),
            problem,
            managed: dir.is_some(),
            credits: self.asset.credits,
        }
    }

    fn notify(&self) {
        (self.listener)(&self.status());
    }

    /// Starts the download in the background; with everything in place it checks the files and
    /// replaces damaged ones. Must be called on the async runtime.
    pub fn install(&self) -> Result<(), ModelError> {
        let dir = self.dir.clone().ok_or(ModelError::NotManaged)?;
        let (stop, stopped) = oneshot::channel();
        {
            let mut g = self.lock();
            if g.running.is_some() {
                return Err(ModelError::Busy);
            }
            g.problem = None;
            g.running = Some(Running {
                progress: Progress {
                    phase: Phase::Checking,
                    completed: 0,
                    total: self.asset.size(),
                },
                stop: Some(stop),
            });
        }
        self.notify();
        let this = self.clone();
        tokio::spawn(async move {
            let problem = tokio::select! {
                result = this.run(&dir) => result.err().map(|e| {
                    tracing::warn!("the speech model was not installed: {e}");
                    problem(&e)
                }),
                // Also when the sender is gone, which does not happen while this runs.
                _ = stopped => None,
            };
            // Only now may the next download start: nothing writes to the files any more.
            {
                let mut g = this.lock();
                g.running = None;
                g.problem = problem;
            }
            this.notify();
        });
        Ok(())
    }

    async fn run(&self, dir: &Path) -> Result<(), AssetError> {
        let mut last: Option<(Phase, Instant)> = None;
        Downloader::new()?
            .install(&self.asset, dir, |progress| {
                if let Some(r) = &mut self.lock().running {
                    r.progress = progress;
                }
                let now = Instant::now();
                let due = last.is_none_or(|(phase, at)| {
                    phase != progress.phase || now.duration_since(at) >= MIN_INTERVAL
                });
                if due {
                    last = Some((progress.phase, now));
                    self.notify();
                }
            })
            .await
    }

    /// Stops the download; what has arrived is kept for the next one. False when none runs.
    pub fn cancel(&self) -> bool {
        let stop = self.lock().running.as_mut().and_then(|r| r.stop.take());
        stop.is_some_and(|s| s.send(()).is_ok())
    }

    /// The emergency stop ends a running download, like every other one.
    pub fn end_with(&self, stop: &KillSwitch) {
        let this = self.clone();
        stop.on_stop(move || {
            this.cancel();
        })
        .keep();
    }

    /// Deletes the model, unfinished downloads included. Blocks on the file system.
    pub fn remove(&self) -> Result<(), ModelError> {
        let dir = self.dir.as_deref().ok_or(ModelError::NotManaged)?;
        {
            // Held while deleting, so that no download starts in between.
            let mut g = self.lock();
            if g.running.is_some() {
                return Err(ModelError::Busy);
            }
            g.problem = None;
            self.asset.remove(dir).map_err(|e| {
                tracing::warn!("the speech model was not deleted: {e}");
                ModelError::Delete
            })?;
        }
        self.notify();
        Ok(())
    }
}

fn problem(e: &AssetError) -> ModelProblem {
    match e {
        AssetError::Network(_) | AssetError::Status(_) | AssetError::Address => {
            ModelProblem::Network
        }
        AssetError::Checksum(_) => ModelProblem::Checksum,
        AssetError::DiskFull => ModelProblem::DiskFull,
        AssetError::Io(_) => ModelProblem::Io,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sky_assets::AssetFile;
    use wiremock::matchers::any;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    /// SHA-256 of "hello".
    const HELLO: &str = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";

    fn asset(url: String) -> Asset {
        let file = AssetFile {
            path: "m/model.onnx",
            url: Box::leak(url.into_boxed_str()),
            sha256: HELLO,
            size: 5,
        };
        Asset {
            id: "test",
            files: Box::leak(Box::new([file])),
            credits: &[],
        }
    }

    type Seen = Arc<Mutex<Vec<ModelStatus>>>;

    fn model(url: String, dir: Option<&Path>) -> (SpeechModel, Seen) {
        let seen = Seen::default();
        let sink = seen.clone();
        let listener: Listener = Arc::new(move |s| sink.lock().unwrap().push(s.clone()));
        let dir = dir.map(Path::to_owned);
        (SpeechModel::new(asset(url), dir, listener), seen)
    }

    async fn server(response: ResponseTemplate) -> MockServer {
        let server = MockServer::start().await;
        Mock::given(any())
            .respond_with(response)
            .mount(&server)
            .await;
        server
    }

    async fn finished(model: &SpeechModel) -> ModelStatus {
        for _ in 0..500 {
            if model.lock().running.is_none() {
                return model.status();
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the download did not end");
    }

    #[tokio::test]
    async fn it_downloads_reports_and_deletes() {
        let server = server(ResponseTemplate::new(200).set_body_string("hello")).await;
        let dir = tempfile::tempdir().unwrap();
        let (model, seen) = model(server.uri(), Some(dir.path()));
        assert_eq!(model.status().state, ModelState::Missing);

        model.install().unwrap();
        assert_eq!(model.install(), Err(ModelError::Busy));
        assert_eq!(model.remove(), Err(ModelError::Busy));
        let done = finished(&model).await;
        assert_eq!((done.state, done.completed), (ModelState::Installed, 5));
        assert_eq!(done.problem, None);
        {
            let seen = seen.lock().unwrap();
            assert_eq!(seen.first().unwrap().state, ModelState::Checking);
            assert!(seen.iter().any(|s| s.state == ModelState::Downloading));
        }

        model.remove().unwrap();
        assert_eq!(model.status().state, ModelState::Missing);
        assert_eq!(seen.lock().unwrap().last().unwrap(), &model.status());
        assert!(!dir.path().join("m").exists());
    }

    #[tokio::test]
    async fn a_stopped_download_is_no_problem_and_can_start_again() {
        let slow = ResponseTemplate::new(200).set_delay(Duration::from_secs(60));
        let server = server(slow).await;
        let dir = tempfile::tempdir().unwrap();
        let (model, _) = model(server.uri(), Some(dir.path()));
        assert!(!model.cancel(), "nothing runs");
        for _ in 0..2 {
            model.install().unwrap();
            assert!(model.cancel());
            let s = finished(&model).await;
            assert_eq!((s.state, s.problem), (ModelState::Missing, None));
        }
    }

    #[tokio::test]
    async fn the_emergency_stop_ends_the_download() {
        let slow = ResponseTemplate::new(200).set_delay(Duration::from_secs(60));
        let server = server(slow).await;
        let dir = tempfile::tempdir().unwrap();
        let (model, _) = model(server.uri(), Some(dir.path()));
        let stop = KillSwitch::new();
        model.end_with(&stop);
        model.install().unwrap();
        stop.trigger("test");
        let s = finished(&model).await;
        assert_eq!((s.state, s.problem), (ModelState::Missing, None));
    }

    #[tokio::test]
    async fn failures_are_told_apart_and_forgotten_on_the_next_try() {
        for (response, expected) in [
            (ResponseTemplate::new(404), ModelProblem::Network),
            (
                ResponseTemplate::new(200).set_body_string("jello"),
                ModelProblem::Checksum,
            ),
        ] {
            let server = server(response).await;
            let dir = tempfile::tempdir().unwrap();
            let (model, _) = model(server.uri(), Some(dir.path()));
            model.install().unwrap();
            let s = finished(&model).await;
            assert_eq!((s.state, s.problem), (ModelState::Missing, Some(expected)));
            model.install().unwrap();
            assert_eq!(model.status().problem, None);
            finished(&model).await;
        }
    }

    #[tokio::test]
    async fn a_folder_of_the_user_is_never_touched() {
        let (model, seen) = model("http://127.0.0.1:9/".into(), None);
        assert!(!model.status().managed);
        assert_eq!(model.install(), Err(ModelError::NotManaged));
        assert_eq!(model.remove(), Err(ModelError::NotManaged));
        assert!(seen.lock().unwrap().is_empty());
    }

    /// The recognizer and the download must mean the same files.
    #[test]
    fn the_download_brings_what_the_recognizer_looks_for() {
        let dir = tempfile::tempdir().unwrap();
        for f in sky_assets::SPEECH_MODEL.files {
            let path = dir.path().join(f.path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"x").unwrap();
        }
        assert!(sky_voice::local::missing_files(dir.path()).is_empty());
    }
}
