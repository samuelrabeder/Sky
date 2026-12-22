//! Streaming chat completions.

use futures_util::future::Abortable;
use futures_util::StreamExt;
use sky_providers::{ChatEvent, ChatRequest, ProviderError, ProviderKind};
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, State};

use super::{ChatOutcome, Feature};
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

/// Streams a completion to `on_event`. Resolves once the stream finished,
/// failed, or was cancelled through [`cancel_chat`] (or because the window
/// that listens to `on_event` is gone).
///
/// `memory_tokens` is the room left for memories (chapter 08); absent means
/// the request must not use memory, as for temporary chats, titles and
/// summaries.
#[tauri::command]
pub async fn chat(
    state: State<'_, AppState>,
    app: AppHandle,
    request_id: String,
    provider_id: String,
    request: ChatRequest,
    memory_tokens: Option<u32>,
    on_event: Channel<ChatEvent>,
) -> Result<ChatOutcome, ProviderError> {
    validate_request_id(&request_id)?;
    request.validate()?;
    refuse_agent_fields(&request)?;
    let provider = state.providers.get(&provider_id)?;
    // Before redaction, so hosted providers get memories redacted as well.
    let (request, remembered) =
        recall(&app, provider.info().kind, request, memory_tokens).await?;
    let (request, _in_use) = plan_local(
        &app.state::<ResourcesState>(),
        &provider_id,
        provider.as_ref(),
        request,
    )
    .await;
    // Hosted providers never see secrets the redaction rules recognise. The
    // user is told once, before anything else, how many values were removed.
    let (request, redacted) = redact_off_thread(provider.info().kind, request).await?;
    // The guard unregisters the chat on every exit path below.
    let (_guard, registration) = state.begin_chat(&request_id)?;
    let tools_offered = !request.tools.is_empty();

    let run = async move {
        for event in [redacted, remembered].into_iter().flatten() {
            if on_event.send(event).is_err() {
                return Ok(ChatOutcome::Cancelled);
            }
        }
        let mut stream = provider.chat(request).await?;
        while let Some(event) = stream.next().await {
            let Some(event) = keep_event(event?, tools_offered) else {
                continue;
            };
            // A closed channel means the window went away; stop generating.
            if on_event.send(event).is_err() {
                return Ok(ChatOutcome::Cancelled);
            }
        }
        Ok::<_, ProviderError>(ChatOutcome::Completed)
    };
    match Abortable::new(run, registration).await {
        Ok(outcome) => outcome,
        Err(_aborted) => Ok(ChatOutcome::Cancelled),
    }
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

/// Drops a [`ChatEvent::ToolCall`] when the request offered no tools: the
/// model invented the call, nothing could answer it, and the WebView must
/// never see a call it could mistake for a requested one. The rest of the
/// reply is kept. This is the one place that rule is enforced for chats.
fn keep_event(event: ChatEvent, tools_offered: bool) -> Option<ChatEvent> {
    if !tools_offered {
        if let ChatEvent::ToolCall(call) = &event {
            // Only the name length: the name is model output.
            tracing::warn!(
                name_len = call.name.len(),
                "dropped a tool call the request did not offer tools for"
            );
            return None;
        }
    }
    Some(event)
}

/// Stops a running chat. Returns `false` if it had already finished.
#[tauri::command]
pub fn cancel_chat(state: State<'_, AppState>, request_id: String) -> bool {
    state.cancel_chat(&request_id)
}

/// Tools, structured output, audio and tool turns are part of the agent
/// pipeline (ADR 0010): tool definitions must come from the Rust-side
/// `ToolRegistry`, never from the WebView, and audio needs its own consent
/// flow. Until those exist the chat command refuses them instead of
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
    use super::*;
    use sky_providers::{ChatMessage, ResponseFormat, Role, ToolCall, ToolDefinition};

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
        assert!(keep_event(call.clone(), false).is_none());
        assert!(matches!(
            keep_event(call, true),
            Some(ChatEvent::ToolCall(_))
        ));
        let text = ChatEvent::Delta {
            content: "hi".into(),
        };
        assert!(matches!(
            keep_event(text, false),
            Some(ChatEvent::Delta { .. })
        ));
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
}
