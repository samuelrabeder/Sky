//! Model management: details, download and removal.
//!
//! Download progress streams through the `pull_model` call's own channel.
//! In addition, the start and end of every download go out on the app event
//! bus as [`PULL_STARTED`] and [`PULL_FINISHED`], so other parts of the UI
//! (model lists, other windows) can follow without owning the call.

use std::sync::Arc;
use std::time::Instant;

use futures_util::future::Abortable;
use futures_util::StreamExt;
use serde::Serialize;
use sky_providers::{validate_model_name, ModelDetails, Provider, ProviderError, PullEvent};
use tauri::ipc::Channel;
use tauri::{AppHandle, State};

use super::{ChatOutcome, Feature};
use crate::events::{EmitSkyEvent, Namespace, Topic};
use crate::pull_progress::ProgressCoalescer;
use crate::state::{validate_request_id, AppState};

include!("manifest.rs");

pub const FEATURE: Feature = Feature {
    manifest: MANIFEST,
    handler,
    setup: None,
};

/// A download started. Payload: [`PullNotice`] with `outcome: null`.
pub const PULL_STARTED: Topic = Topic::new(Namespace::Pull, "started");
/// A download ended. Payload: [`PullNotice`] with its outcome.
pub const PULL_FINISHED: Topic = Topic::new(Namespace::Pull, "finished");

/// How a download ended, as reported on the bus.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum PullResult {
    Completed,
    Cancelled,
    Failed,
}

/// Payload of [`PULL_STARTED`] and [`PULL_FINISHED`]. Names only: no URLs,
/// no error text (that goes to the caller of `pull_model`).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PullNotice {
    pub request_id: String,
    pub provider_id: String,
    pub model: String,
    pub outcome: Option<PullResult>,
}

impl PullNotice {
    fn finished(mut self, result: &Result<ChatOutcome, ProviderError>) -> Self {
        self.outcome = Some(match result {
            Ok(ChatOutcome::Completed) => PullResult::Completed,
            Ok(ChatOutcome::Cancelled) => PullResult::Cancelled,
            Err(_) => PullResult::Failed,
        });
        self
    }
}

/// Sends a bus event; a failure only costs the notification.
fn notify(app: &AppHandle, topic: Topic, notice: &PullNotice) {
    if let Err(e) = app.emit_sky_event(topic, notice.clone()) {
        tracing::warn!(%topic, "could not emit event: {e}");
    }
}

/// Resolves the model manager of a provider, or fails with `unsupported`.
fn manager_of(state: &AppState, provider_id: &str) -> Result<Arc<dyn Provider>, ProviderError> {
    let provider = state.providers.get(provider_id)?;
    if provider.model_manager().is_none() {
        return Err(ProviderError::Unsupported(format!(
            "{} cannot install or remove models",
            provider.info().name
        )));
    }
    Ok(provider)
}

fn unsupported() -> ProviderError {
    ProviderError::Unsupported("this provider cannot install or remove models".into())
}

#[tauri::command]
pub async fn model_details(
    state: State<'_, AppState>,
    provider_id: String,
    model_id: String,
) -> Result<ModelDetails, ProviderError> {
    let provider = manager_of(&state, &provider_id)?;
    let manager = provider.model_manager().ok_or_else(unsupported)?;
    manager.details(&model_id).await
}

/// Downloads a model, streaming progress to `on_event`. Resolves when the
/// download finished, failed, or was cancelled through [`cancel_pull`] (or
/// because the window that listens to `on_event` is gone).
#[tauri::command]
pub async fn pull_model(
    app: AppHandle,
    state: State<'_, AppState>,
    request_id: String,
    provider_id: String,
    model: String,
    on_event: Channel<PullEvent>,
) -> Result<ChatOutcome, ProviderError> {
    validate_request_id(&request_id)?;
    validate_model_name(&model)?;
    let provider = manager_of(&state, &provider_id)?;
    // The guard unregisters the download on every exit path below.
    let (_guard, registration) = state.begin_pull(&request_id, &provider_id, &model)?;
    let notice = PullNotice {
        request_id,
        provider_id,
        model: model.clone(),
        outcome: None,
    };
    notify(&app, PULL_STARTED, &notice);

    let run = async move {
        let manager = provider.model_manager().ok_or_else(unsupported)?;
        let mut stream = manager.pull(&model).await?;
        let mut coalescer = ProgressCoalescer::default();
        while let Some(event) = stream.next().await {
            match event {
                Ok(event) => {
                    for out in coalescer.offer(event, Instant::now()) {
                        if on_event.send(out).is_err() {
                            return Ok(ChatOutcome::Cancelled);
                        }
                    }
                }
                Err(e) => {
                    // Show how far the download got before it failed.
                    if let Some(last) = coalescer.finish() {
                        let _ = on_event.send(last);
                    }
                    return Err(e);
                }
            }
        }
        if let Some(last) = coalescer.finish() {
            if on_event.send(last).is_err() {
                return Ok(ChatOutcome::Cancelled);
            }
        }
        Ok::<_, ProviderError>(ChatOutcome::Completed)
    };
    let result = match Abortable::new(run, registration).await {
        Ok(outcome) => outcome,
        Err(_aborted) => Ok(ChatOutcome::Cancelled),
    };
    notify(&app, PULL_FINISHED, &notice.finished(&result));
    result
}

/// Stops a running download. Returns `false` if it had already finished.
#[tauri::command]
pub fn cancel_pull(state: State<'_, AppState>, request_id: String) -> bool {
    state.cancel_pull(&request_id)
}

#[tauri::command]
pub async fn delete_model(
    state: State<'_, AppState>,
    provider_id: String,
    model_id: String,
) -> Result<(), ProviderError> {
    let provider = manager_of(&state, &provider_id)?;
    if state.is_pulling(&provider_id, &model_id) {
        return Err(ProviderError::InvalidRequest(format!(
            "{model_id} is being downloaded; cancel the download first"
        )));
    }
    let manager = provider.model_manager().ok_or_else(unsupported)?;
    manager.delete(&model_id).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notice() -> PullNotice {
        PullNotice {
            request_id: "r1".into(),
            provider_id: "ollama".into(),
            model: "llama3.2:3b".into(),
            outcome: None,
        }
    }

    #[test]
    fn topics() {
        assert_eq!(PULL_STARTED.to_string(), "pull.started");
        assert_eq!(PULL_FINISHED.to_string(), "pull.finished");
    }

    #[test]
    fn notice_wire_format() {
        assert_eq!(
            serde_json::to_value(notice()).unwrap(),
            serde_json::json!({
                "requestId": "r1",
                "providerId": "ollama",
                "model": "llama3.2:3b",
                "outcome": null,
            })
        );
    }

    #[test]
    fn finished_maps_every_result() {
        let cases = [
            (Ok(ChatOutcome::Completed), "completed"),
            (Ok(ChatOutcome::Cancelled), "cancelled"),
            (Err(ProviderError::ModelNotFound("x".into())), "failed"),
        ];
        for (result, expected) in cases {
            let value = serde_json::to_value(notice().finished(&result)).unwrap();
            assert_eq!(value["outcome"], expected);
        }
    }
}
