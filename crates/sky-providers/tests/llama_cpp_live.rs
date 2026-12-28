//! Test against a real llama.cpp server with a tool-capable model. Skipped
//! unless `SKY_LLAMA_CPP_LIVE_URL` names it:
//!
//! ```sh
//! llama-server -m model.gguf --port 8099 --jinja
//! SKY_LLAMA_CPP_LIVE_URL=http://127.0.0.1:8099/v1 cargo test -p sky-providers --test llama_cpp_live
//! ```

use futures_util::StreamExt;
use serde_json::json;
use sky_providers::{
    build_provider, ChatEvent, ChatMessage, ChatRequest, ProviderConfig, ProviderStatus, Role,
    ToolDefinition,
};

#[tokio::test]
async fn live_models_chat_usage_and_tools() {
    let Ok(url) = std::env::var("SKY_LLAMA_CPP_LIVE_URL") else {
        eprintln!("SKY_LLAMA_CPP_LIVE_URL not set; skipping");
        return;
    };
    let config = ProviderConfig {
        id: "llama".into(),
        preset: "llamaCpp".into(),
        name: String::new(),
        base_url: Some(url),
    };
    let p = build_provider(&config, None).unwrap();
    assert!(matches!(p.status().await, ProviderStatus::Available { .. }));

    let models = p.list_models().await.unwrap();
    eprintln!("{models:?}");
    let caps = &models[0].capabilities;
    assert!(caps.context_window.is_some_and(|n| n > 0));
    assert!(caps.vision.is_some());
    assert_eq!(caps.tool_calling, Some(true));

    let mut request = ChatRequest {
        model: models[0].id.clone(),
        messages: vec![ChatMessage::new(Role::User, "Say hello.")],
        temperature: Some(0.0),
        max_tokens: Some(64),
        ..ChatRequest::default()
    };
    let events: Vec<ChatEvent> = p
        .chat(request.clone())
        .await
        .unwrap()
        .map(Result::unwrap)
        .collect()
        .await;
    assert!(events.iter().any(|e| matches!(e, ChatEvent::Delta { .. })));
    let Some(ChatEvent::Done {
        usage: Some(usage), ..
    }) = events.last()
    else {
        panic!("no usage: {events:?}");
    };
    eprintln!("{usage:?}");
    assert!(usage.prompt_tokens.is_some_and(|n| n > 0));
    assert!(usage.completion_tokens.is_some_and(|n| n > 0));
    assert!(usage.eval_duration_ms.is_some());

    request.tools = vec![ToolDefinition {
        name: "get_weather".into(),
        description: "Current weather of a city".into(),
        parameters: json!({"type": "object", "required": ["city"],
            "properties": {"city": {"type": "string"}}}),
    }];
    request.messages = vec![ChatMessage::new(
        Role::User,
        "What is the weather in Vienna? Use the tool.",
    )];
    let events: Vec<ChatEvent> = p
        .chat(request.clone())
        .await
        .unwrap()
        .map(Result::unwrap)
        .collect()
        .await;
    let call = events
        .iter()
        .find_map(|e| match e {
            ChatEvent::ToolCall(call) => Some(call.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no tool call: {events:?}"));
    eprintln!("{call:?}");
    assert_eq!(call.name, "get_weather");

    // The result goes back and the model answers in text.
    let id = call.id.clone();
    request
        .messages
        .push(ChatMessage::assistant_tool_calls("", vec![call]));
    request
        .messages
        .push(ChatMessage::tool_result(id, "Sunny, 21 degrees"));
    let events: Vec<ChatEvent> = p
        .chat(request)
        .await
        .unwrap()
        .map(Result::unwrap)
        .collect()
        .await;
    let text: String = events
        .iter()
        .filter_map(|e| match e {
            ChatEvent::Delta { content } => Some(content.as_str()),
            _ => None,
        })
        .collect();
    eprintln!("{text}");
    assert!(text.contains("21"), "{text}");
}
