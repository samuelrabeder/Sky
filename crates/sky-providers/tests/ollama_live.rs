//! Tests against a real Ollama server. Skipped unless `SKY_OLLAMA_LIVE_MODEL`
//! names an installed model, e.g.:
//!
//! ```sh
//! SKY_OLLAMA_LIVE_MODEL=llama3.2 cargo test -p sky-providers --test ollama_live
//! ```
//!
//! `SKY_OLLAMA_URL` overrides the server address.

use futures_util::StreamExt;
use sky_providers::ollama::{OllamaProvider, DEFAULT_BASE_URL};
use sky_providers::{
    ChatEvent, ChatMessage, ChatRequest, Provider, ProviderStatus, Role, ToolDefinition,
};

fn live() -> Option<(OllamaProvider, String)> {
    let model = std::env::var("SKY_OLLAMA_LIVE_MODEL").ok()?;
    let url = std::env::var("SKY_OLLAMA_URL").unwrap_or_else(|_| DEFAULT_BASE_URL.into());
    Some((OllamaProvider::new(&url).unwrap(), model))
}

#[tokio::test]
async fn live_status_models_and_chat() {
    let Some((p, model)) = live() else {
        eprintln!("SKY_OLLAMA_LIVE_MODEL not set; skipping");
        return;
    };
    assert!(matches!(p.status().await, ProviderStatus::Available { .. }));

    let models = p.list_models().await.unwrap();
    assert!(
        models
            .iter()
            .any(|m| m.id == model || m.display_name == model),
        "{model} not in {models:?}"
    );

    // Capabilities come from the real `/api/show`; every model completes text.
    let listed = models
        .iter()
        .find(|m| m.id == model || m.display_name == model)
        .unwrap();
    assert!(listed.capabilities.streaming);
    assert!(
        listed.capabilities.vision.is_some() && listed.capabilities.tool_calling.is_some(),
        "capabilities were not reported: {:?}",
        listed.capabilities
    );
    assert!(
        listed.capabilities.context_window.is_some_and(|n| n > 0),
        "no context window: {:?}",
        listed.capabilities
    );
    eprintln!("{} capabilities: {:?}", listed.id, listed.capabilities);

    let request = ChatRequest {
        model,
        messages: vec![ChatMessage::new(Role::User, "Say hello.")],
        temperature: Some(0.0),
        max_tokens: None,
        think: None,
        ..ChatRequest::default()
    };
    let events: Vec<_> = p.chat(request).await.unwrap().collect().await;
    let events: Vec<ChatEvent> = events.into_iter().map(Result::unwrap).collect();
    assert!(matches!(events.last(), Some(ChatEvent::Done { .. })));
    assert!(events.iter().any(|e| matches!(e, ChatEvent::Delta { .. })));
}

#[tokio::test]
async fn live_unknown_model_is_reported() {
    let Some((p, _)) = live() else { return };
    let request = ChatRequest {
        model: "sky-definitely-missing-model".into(),
        messages: vec![ChatMessage::new(Role::User, "hi")],
        temperature: None,
        max_tokens: None,
        think: None,
        ..ChatRequest::default()
    };
    assert_eq!(p.chat(request).await.err().unwrap().code(), "modelNotFound");
}

#[tokio::test]
async fn live_tool_call() {
    let Some((p, model)) = live() else { return };
    let models = p.list_models().await.unwrap();
    let listed = models
        .iter()
        .find(|m| m.id == model || m.display_name == model)
        .unwrap();
    if listed.capabilities.tool_calling != Some(true) {
        eprintln!("{model} cannot call tools; skipping");
        return;
    }
    let request = ChatRequest {
        model,
        messages: vec![ChatMessage::new(
            Role::User,
            "What is the weather in Vienna? Use the tool.",
        )],
        tools: vec![ToolDefinition {
            name: "get_weather".into(),
            description: "Current weather of a city".into(),
            parameters: serde_json::json!({"type": "object", "required": ["city"],
                "properties": {"city": {"type": "string"}}}),
        }],
        temperature: Some(0.0),
        ..ChatRequest::default()
    };
    let events: Vec<ChatEvent> = p
        .chat(request)
        .await
        .unwrap()
        .map(Result::unwrap)
        .collect()
        .await;
    assert!(
        events
            .iter()
            .any(|e| matches!(e, ChatEvent::ToolCall(call) if call.name == "get_weather")),
        "{events:?}"
    );
}
