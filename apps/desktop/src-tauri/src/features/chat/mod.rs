//! Streaming chat completions, with or without tools (ADR 0014).

use std::future::Future;
use std::sync::Arc;

use async_trait::async_trait;
use futures_util::future::Abortable;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sky_agent::{Host, Limits, RunEvent, RunOutcome, Session, Steer, ToolStep};
use sky_providers::{
    ChatEvent, ChatRequest, ChatStream, Provider, ProviderError, ProviderInfo, ProviderKind,
};
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, State};

use super::folders::FolderState;
use super::usage::{metered, Meter, StoreMeter};
use super::{ChatOutcome, Feature};
use crate::mcp::McpState;
use crate::memory::{self, MemoryState};
use crate::redact;
use crate::resources::{self, ResourcesState};
use crate::state::{validate_request_id, AppState};

include!("manifest.rs");

pub const FEATURE: Feature = Feature {
    manifest: MANIFEST,
    handler,
    setup: None,
};

/// What the window receives while a chat runs.
#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
pub enum StreamEvent {
    Chat(ChatEvent),
    Tool(ToolEvent),
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ToolEvent {
    /// A tool call is new or its status changed.
    ToolStep(ToolStep),
    /// A message of the user joined the reply ([`steer_chat`]).
    Steered(Steer),
}

/// What a chat may do besides answering. Everything is off unless named.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct ChatOptions {
    /// The model may use the tools Sky offers. Only possible when the user
    /// turned tools on in the settings.
    pub tools: bool,
    /// The conversation already holds content from outside (attached files,
    /// earlier tool results), which makes permission questions stricter.
    pub tainted: bool,
    /// The room left for memories (chapter 08), in tokens. Absent means the
    /// request must not use memory, as for temporary chats, titles and
    /// summaries.
    pub memory_tokens: Option<u32>,
    /// The open task folder (`folder_open`) the model may write in. Needs
    /// `tools`.
    pub folder: Option<String>,
}

/// Longest message that can join a running reply.
const MAX_STEER_BYTES: usize = 32 * 1024;
/// A task takes more steps than a question.
const FOLDER_LIMITS: (u32, u32) = (25, 50);

/// Streams a completion to `on_event`. Resolves once the stream finished,
/// failed, or was cancelled through [`cancel_chat`] (or because the window
/// that listens to `on_event` is gone).
#[tauri::command]
pub async fn chat(
    state: State<'_, AppState>,
    app: AppHandle,
    request_id: String,
    provider_id: String,
    request: ChatRequest,
    options: ChatOptions,
    on_event: Channel<StreamEvent>,
) -> Result<ChatOutcome, ProviderError> {
    validate_request_id(&request_id)?;
    request.validate()?;
    refuse_agent_fields(&request)?;
    if options.tools {
        check_tools_enabled(&state)?;
    }
    let folder_tools = match &options.folder {
        Some(_) if !options.tools => {
            return Err(ProviderError::InvalidRequest(
                "a task folder needs tools".into(),
            ))
        }
        Some(id) => Some(app.state::<FolderState>().tools(id)?),
        None => None,
    };
    let provider = state.providers.get(&provider_id)?;
    let info = provider.info();
    let host = ChatHost {
        kind: info.kind,
        meter: Arc::new(StoreMeter {
            app: app.clone(),
            provider_id: provider_id.clone(),
            provider_name: info.name.clone(),
        }),
        provider,
        steering: {
            let (app, id) = (app.clone(), request_id.clone());
            Box::new(move || app.state::<AppState>().take_steering(&id))
        },
        send: Box::new(move |event| on_event.send(event).is_ok()),
    };

    let run = async {
        // Before redaction, so hosted providers get memories redacted as well.
        let (request, remembered) = recall(
            &app,
            host.kind,
            request,
            options.memory_tokens,
        )
        .await?;
        let (request, _in_use) = plan_local(
            &app.state::<ResourcesState>(),
            &provider_id,
            host.provider.as_ref(),
            request,
        )
        .await;
        let mut tainted = options.tainted;
        if let Some(event) = remembered {
            // Memories may have come from documents or imports.
            tainted = true;
            if !host.emit(RunEvent::Chat(event)) {
                return Ok(ChatOutcome::Cancelled);
            }
        }
        if options.tools {
            state.accept_steering(&request_id);
            let mut limits = Limits::default();
            if folder_tools.is_some() {
                (limits.rounds, limits.calls) = FOLDER_LIMITS;
            }
            let own = folder_tools.as_ref().unwrap_or(&state.tools);
            let tools = app.state::<McpState>().with_tools(own).await;
            let session = Session {
                tools: &tools,
                broker: &state.permissions,
                recipient: recipient(&info, &request.model),
                tainted,
                limits,
                task: options.folder.clone(),
            };
            return Ok(match sky_agent::run(&session, &host, request).await? {
                RunOutcome::Completed => ChatOutcome::Completed,
                RunOutcome::Closed => ChatOutcome::Cancelled,
            });
        }
        let mut request = request;
        let mut stream = host.ask(&mut request).await?;
        while let Some(event) = stream.next().await {
            let Some(event) = keep_event(event?) else {
                continue;
            };
            // A closed channel means the window went away; stop generating.
            if !host.emit(RunEvent::Chat(event)) {
                return Ok(ChatOutcome::Cancelled);
            }
        }
        Ok::<_, ProviderError>(ChatOutcome::Completed)
    };
    run_stoppable(&state, &request_id, run).await
}

/// Registers the chat and then runs `work`, so that a stop reaches it from
/// the first step on. Reading memories, asking the server about a model and
/// redaction take time; a stop during them must keep the request from being
/// sent.
async fn run_stoppable(
    state: &AppState,
    request_id: &str,
    work: impl Future<Output = Result<ChatOutcome, ProviderError>>,
) -> Result<ChatOutcome, ProviderError> {
    // The guard unregisters the chat on every exit path.
    let (_guard, registration) = state.begin_chat(request_id)?;
    match Abortable::new(work, registration).await {
        Ok(outcome) => outcome,
        Err(_aborted) => Ok(ChatOutcome::Cancelled),
    }
}

/// The app's side of a chat: secrets are removed before a request leaves the
/// machine, and events go to the window.
struct ChatHost {
    provider: Arc<dyn Provider>,
    kind: ProviderKind,
    meter: Arc<dyn Meter>,
    /// Messages of the user that join the reply.
    steering: Box<dyn Fn() -> Vec<Steer> + Send + Sync>,
    send: Box<dyn Fn(StreamEvent) -> bool + Send + Sync>,
}

#[async_trait]
impl Host for ChatHost {
    /// Hosted providers never see secrets the redaction rules recognise. The
    /// user is told how many values were removed before the reply starts;
    /// with tools, again for what later rounds add. Every round counts as a
    /// request and stops at the user's monthly limit.
    async fn ask(&self, request: &mut ChatRequest) -> Result<ChatStream, ProviderError> {
        self.meter.check().await?;
        let (cleaned, redacted) =
            redact_off_thread(self.kind, std::mem::take(request)).await?;
        *request = cleaned;
        if let Some(event) = redacted {
            // A window that is gone is noticed with the next event.
            self.emit(RunEvent::Chat(event));
        }
        let stream = self.provider.chat(request.clone()).await?;
        Ok(metered(stream, self.meter.clone(), request.model.clone()))
    }

    fn steering(&self) -> Vec<Steer> {
        (self.steering)()
    }

    fn emit(&self, event: RunEvent) -> bool {
        (self.send)(match event {
            RunEvent::Chat(event) => StreamEvent::Chat(event),
            RunEvent::Step(step) => StreamEvent::Tool(ToolEvent::ToolStep(step)),
            RunEvent::Steered(steer) => StreamEvent::Tool(ToolEvent::Steered(steer)),
        })
    }
}

/// The window only offers tools when they are turned on; the setting is
/// checked here as well because the window is not trusted with it.
fn check_tools_enabled(state: &AppState) -> Result<(), ProviderError> {
    let settings = state
        .store
        .settings()
        .map_err(|e| ProviderError::Config(format!("the settings could not be read: {e}")))?;
    if settings.tools.enabled {
        Ok(())
    } else {
        Err(ProviderError::InvalidRequest(
            "tools are turned off in the settings".into(),
        ))
    }
}

/// Who receives what a tool reads, for the permission question. `None` when
/// it stays on this computer.
pub(super) fn recipient(info: &ProviderInfo, model: &str) -> Option<String> {
    if !memory::leaves_this_computer(info.kind, model) {
        return None;
    }
    if info.kind != ProviderKind::Remote {
        // A local server that passes the request on, such as Ollama's cloud
        // models: its own address would be misleading.
        return Some(format!("{} ({model})", info.name));
    }
    let host = url::Url::parse(&info.endpoint)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned));
    Some(match host {
        Some(host) => format!("{} ({host})", info.name),
        None => info.name.clone(),
    })
}

/// Adds what Sky remembers about the newest message to the request
/// ([`crate::memory::MemoryState::recall`]).
async fn recall(
    app: &AppHandle,
    kind: ProviderKind,
    request: ChatRequest,
    memory_tokens: Option<u32>,
) -> Result<(ChatRequest, Option<ChatEvent>), ProviderError> {
    let Some(budget) = memory_tokens else {
        return Ok((request, None));
    };
    let leaves = memory::leaves_this_computer(kind, &request.model);
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut request = request;
        let used = app
            .state::<MemoryState>()
            .recall(&mut request, budget, leaves);
        (request, memory::used_event(used))
    })
    .await
    .map_err(|e| ProviderError::Config(format!("background task failed: {e}")))
}

/// For local servers Sky manages: sets the context window, GPU offload and
/// idle timeout from the resource plan (ADR 0021) and marks the model as in
/// use, so the governor does not unload it mid-reply. Other providers pass
/// through unchanged. The WebView cannot set these options itself.
async fn plan_local(
    resources: &ResourcesState,
    provider_id: &str,
    provider: &dyn sky_providers::Provider,
    mut request: ChatRequest,
) -> (ChatRequest, Option<resources::UseGuard>) {
    if !resources::is_managed(provider) {
        return (request, None);
    }
    // Fills the spec cache when the model list was never fetched.
    let _ = resources::spec_for(resources, provider_id, provider, &request.model).await;
    request.runtime = Some(resources.runtime_options(provider_id, &request.model));
    let guard = resources.begin_use(provider_id, &request.model);
    (request, Some(guard))
}

/// Runs [`redact::apply_for_provider`] on the blocking pool: scanning a
/// large request is CPU work that must not stall an async worker. Local
/// providers skip it.
async fn redact_off_thread(
    kind: ProviderKind,
    request: ChatRequest,
) -> Result<(ChatRequest, Option<ChatEvent>), ProviderError> {
    if kind != ProviderKind::Remote {
        return Ok((request, None));
    }
    tauri::async_runtime::spawn_blocking(move || {
        let mut request = request;
        let event = redact::apply_for_provider(kind, &mut request);
        (request, event)
    })
    .await
    .map_err(|e| ProviderError::Config(format!("background task failed: {e}")))
}

/// Drops a [`ChatEvent::ToolCall`] in a chat without tools: the model
/// invented the call and nothing could answer it. The rest of the reply is
/// kept. In a chat with tools the run loop handles calls and passes on steps
/// only, so the WebView never sees a call.
fn keep_event(event: ChatEvent) -> Option<ChatEvent> {
    if let ChatEvent::ToolCall(call) = &event {
        // Only the name length: the name is model output.
        tracing::warn!(
            name_len = call.name.len(),
            "dropped a tool call the request did not offer tools for"
        );
        return None;
    }
    Some(event)
}

/// Hands a message to a running chat with tools, which reads it after the
/// step it is at. `false`: the chat takes none (any more), so the message has
/// to wait for the next turn. `id` comes back in [`ToolEvent::Steered`].
#[tauri::command]
pub fn steer_chat(
    state: State<'_, AppState>,
    request_id: String,
    id: String,
    text: String,
) -> Result<bool, ProviderError> {
    if text.trim().is_empty() || text.len() > MAX_STEER_BYTES || id.len() > 128 {
        return Err(ProviderError::InvalidRequest(
            "the message is empty or too long to join a reply".into(),
        ));
    }
    Ok(state.steer_chat(&request_id, Steer { id, text }))
}

/// Stops a running chat. Returns `false` if it had already finished.
#[tauri::command]
pub fn cancel_chat(state: State<'_, AppState>, request_id: String) -> bool {
    state.cancel_chat(&request_id)
}

/// Tool definitions come from the Rust-side `ToolSet`, never from the
/// WebView, and so do tool turns: they only exist while a run is going on
/// (ADR 0014). Audio needs its own consent flow and structured output has no
/// use in the chat window yet. The chat command refuses them instead of
/// forwarding them unchecked.
fn refuse_agent_fields(request: &ChatRequest) -> Result<(), ProviderError> {
    let unavailable = |what: &str| {
        Err(ProviderError::InvalidRequest(format!(
            "{what} cannot be sent from the chat window yet"
        )))
    };
    if !request.tools.is_empty() {
        return unavailable("tool definitions");
    }
    if request.response_format.is_some() {
        return unavailable("a response format");
    }
    for message in &request.messages {
        if !message.audio.is_empty() {
            return unavailable("audio");
        }
        if !message.tool_calls.is_empty() || message.role == sky_providers::Role::Tool {
            return unavailable("tool calls and tool results");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::Mutex;

    use sky_permissions::{
        Broker, Choice, Config, MemoryAudit, MemoryPolicyStore, PendingPrompt,
    };
    use sky_providers::{
        ChatMessage, ModelInfo, ProviderStatus, ResponseFormat, Role, ToolCall, ToolDefinition,
    };

    use super::super::usage::tests::FakeMeter;
    use super::*;

    #[test]
    fn a_recipient_is_named_whenever_the_request_leaves_this_computer() {
        let info = |kind, endpoint: &str| ProviderInfo {
            id: "p".into(),
            name: "Server".into(),
            kind,
            endpoint: endpoint.into(),
        };
        let local = info(ProviderKind::Local, "http://127.0.0.1:11434");
        assert_eq!(recipient(&local, "llama3:8b"), None);
        assert_eq!(
            recipient(&local, "big:cloud").as_deref(),
            Some("Server (big:cloud)")
        );
        let remote = info(ProviderKind::Remote, "https://api.example.com/v1");
        assert_eq!(
            recipient(&remote, "m").as_deref(),
            Some("Server (api.example.com)")
        );
    }

    /// R-56: the request must not go out when the user stops while Sky still
    /// prepares it (memories, model details, redaction).
    #[tokio::test]
    async fn a_stop_during_the_preparation_keeps_the_request_from_being_sent() {
        type Stop = fn(&AppState);
        let stops: [Stop; 2] = [
            |s| assert!(s.cancel_chat("c1")),
            crate::permissions::trigger_emergency_stop,
        ];
        for stop in stops {
            let state = AppState::new(
                None,
                None,
                None,
                Arc::new(crate::secrets::MemoryStore::default()),
            );
            let prepared = tokio::sync::Notify::new();
            let sent = std::cell::Cell::new(false);
            let chat = run_stoppable(&state, "c1", async {
                prepared.notified().await;
                sent.set(true);
                Ok(ChatOutcome::Completed)
            });
            let user = async {
                stop(&state);
                prepared.notify_one();
            };
            let (outcome, ()) = tokio::join!(chat, user);
            assert_eq!(outcome.unwrap(), ChatOutcome::Cancelled);
            assert!(!sent.get());
            // The id is free again.
            assert!(state.begin_chat("c1").is_ok());
        }
    }

    fn plain() -> ChatRequest {
        ChatRequest {
            model: "m".into(),
            messages: vec![ChatMessage::new(Role::User, "hi")],
            ..ChatRequest::default()
        }
    }

    #[test]
    fn plain_chat_passes() {
        assert!(refuse_agent_fields(&plain()).is_ok());
    }

    #[test]
    fn tool_calls_without_offered_tools_are_dropped() {
        let call = ChatEvent::ToolCall(ToolCall {
            id: "c".into(),
            name: "t".into(),
            arguments: serde_json::json!({}),
            signature: None,
        });
        assert!(keep_event(call).is_none());
        let text = ChatEvent::Delta {
            content: "hi".into(),
        };
        assert!(matches!(keep_event(text), Some(ChatEvent::Delta { .. })));
    }

    #[test]
    fn agent_fields_from_the_webview_are_refused() {
        let mut tools = plain();
        tools.tools.push(ToolDefinition {
            name: "t".into(),
            description: String::new(),
            parameters: serde_json::json!({"type": "object"}),
        });
        let mut format = plain();
        format.response_format = Some(ResponseFormat::Json);
        let mut calls = plain();
        let mut assistant = ChatMessage::new(Role::Assistant, "");
        assistant.tool_calls.push(ToolCall {
            id: "c".into(),
            name: "t".into(),
            arguments: serde_json::json!({}),
            signature: None,
        });
        calls.messages.push(assistant);
        let mut tool = plain();
        tool.messages.push(ChatMessage::new(Role::Tool, "result"));
        for request in [tools, format, calls, tool] {
            let err = refuse_agent_fields(&request).unwrap_err();
            assert!(matches!(err, ProviderError::InvalidRequest(_)), "{err:?}");
        }
    }

    /// A model that follows a script, one reply per request.
    struct Scripted {
        kind: ProviderKind,
        replies: Mutex<VecDeque<Vec<ChatEvent>>>,
        requests: Arc<Mutex<Vec<ChatRequest>>>,
    }

    #[async_trait]
    impl Provider for Scripted {
        fn info(&self) -> ProviderInfo {
            ProviderInfo {
                id: "p".into(),
                name: "Example AI".into(),
                kind: self.kind,
                endpoint: "https://api.example.com/v1".into(),
            }
        }

        async fn status(&self) -> ProviderStatus {
            unreachable!()
        }

        async fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
            unreachable!()
        }

        async fn chat(&self, request: ChatRequest) -> Result<ChatStream, ProviderError> {
            request.validate()?;
            self.requests.lock().unwrap().push(request);
            let reply = self.replies.lock().unwrap().pop_front().unwrap();
            Ok(futures_util::stream::iter(reply.into_iter().map(Ok)).boxed())
        }
    }

    fn done() -> ChatEvent {
        ChatEvent::Done {
            finish_reason: None,
            usage: None,
        }
    }

    /// One chat in which the model reads `~/notes.txt` with the built-in
    /// tools. Returns the requests it got, what the window received and the
    /// question the user was asked.
    async fn read_notes(
        kind: ProviderKind,
    ) -> (Vec<ChatRequest>, Vec<serde_json::Value>, PendingPrompt) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("notes.txt"),
            "Milk\npassword: hunter2-secret\n",
        )
        .unwrap();
        let tools = sky_agent::builtin::tools(Some(dir.path()), &[]).unwrap();
        let (broker, _) = Broker::new(
            Arc::new(MemoryPolicyStore::new()),
            Arc::new(MemoryAudit::default()),
            Config::default(),
        );
        let asked = Arc::new(Mutex::new(None));
        let (seen, user) = (asked.clone(), broker.clone());
        broker.set_notifier(move |prompt| {
            *seen.lock().unwrap() = Some(prompt.clone());
            user.resolve(prompt.id, Choice::AllowOnce).unwrap();
        });
        let requests = Arc::new(Mutex::new(Vec::new()));
        let provider = Arc::new(Scripted {
            kind,
            requests: requests.clone(),
            replies: Mutex::new(VecDeque::from([
                vec![
                    ChatEvent::ToolCall(ToolCall {
                        id: "c1".into(),
                        name: "read_file".into(),
                        arguments: serde_json::json!({"path": "~/notes.txt"}),
                        signature: None,
                    }),
                    done(),
                ],
                vec![
                    ChatEvent::Delta {
                        content: "Milk.".into(),
                    },
                    done(),
                ],
            ])),
        });
        let events = Arc::new(Mutex::new(Vec::new()));
        let window = events.clone();
        let session = Session {
            tools: &tools,
            broker: &broker,
            recipient: recipient(&provider.info(), "m"),
            tainted: false,
            limits: Limits::default(),
            task: None,
        };
        let meter = Arc::new(FakeMeter::default());
        let host = ChatHost {
            provider,
            kind,
            meter: meter.clone(),
            steering: Box::new(Vec::new),
            send: Box::new(move |event| {
                window
                    .lock()
                    .unwrap()
                    .push(serde_json::to_value(event).unwrap());
                true
            }),
        };
        sky_agent::run(&session, &host, plain()).await.unwrap();
        assert_eq!(meter.counted.lock().unwrap().len(), 2, "one per round");
        let requests = requests.lock().unwrap().clone();
        let events = events.lock().unwrap().clone();
        let prompt = asked.lock().unwrap().clone().unwrap();
        (requests, events, prompt)
    }

    #[tokio::test]
    async fn a_local_model_reads_a_file_after_the_user_agreed() {
        let (requests, events, prompt) = read_notes(ProviderKind::Local).await;
        assert!(prompt.scope.ends_with("notes.txt"));
        assert_eq!(prompt.source, "tool:read_file");
        assert_eq!(prompt.recipient, None);
        assert_eq!(requests.len(), 2);
        assert!(requests[1].messages[2].content.contains("hunter2-secret"));
        let steps: Vec<_> = events
            .iter()
            .filter(|e| e["type"] == "toolStep")
            .map(|e| e["status"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(steps, ["waiting", "running", "done"]);
        assert_eq!(events[0]["tool"], "read_file");
        assert_eq!(events[0]["id"], 1);
        assert!(
            events.iter().all(|e| !e.to_string().contains("hunter2")),
            "file contents are not sent to the window as events"
        );
        assert_eq!(events.last().unwrap()["type"], "done");
    }

    #[tokio::test]
    async fn a_hosted_model_is_named_and_never_gets_secrets_from_a_file() {
        let (requests, events, prompt) = read_notes(ProviderKind::Remote).await;
        assert_eq!(
            prompt.recipient.as_deref(),
            Some("Example AI (api.example.com)")
        );
        assert!(!prompt.choices.contains(&Choice::AllowAlways));
        let result = &requests[1].messages[2].content;
        assert!(result.contains("Milk"));
        assert!(result.contains("[redacted: password]"), "{result}");
        assert!(!result.contains("hunter2"));
        let redacted: Vec<_> = events.iter().filter(|e| e["type"] == "redacted").collect();
        assert_eq!(redacted.len(), 1);
        assert_eq!(redacted[0]["count"], 1);
    }

    #[tokio::test]
    async fn past_the_monthly_limit_nothing_is_sent() {
        let requests = Arc::new(Mutex::new(Vec::new()));
        let host = ChatHost {
            provider: Arc::new(Scripted {
                kind: ProviderKind::Remote,
                requests: requests.clone(),
                replies: Mutex::default(),
            }),
            kind: ProviderKind::Remote,
            meter: Arc::new(FakeMeter {
                full: true,
                ..FakeMeter::default()
            }),
            steering: Box::new(Vec::new),
            send: Box::new(|_| true),
        };
        let err = host.ask(&mut plain()).await.err().unwrap();
        assert_eq!(err.code(), "monthlyLimit");
        assert!(requests.lock().unwrap().is_empty());
    }

    #[test]
    fn tools_must_be_turned_on_in_the_settings() {
        let state = AppState::new(
            None,
            None,
            None,
            Arc::new(crate::secrets::MemoryStore::default()),
        );
        assert!(check_tools_enabled(&state).is_err());
        let patch = serde_json::from_value(serde_json::json!({"tools": {"enabled": true}}));
        state.store.update(patch.unwrap()).unwrap();
        assert!(check_tools_enabled(&state).is_ok());
    }
}
