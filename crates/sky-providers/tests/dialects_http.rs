//! Where single OpenAI-compatible services differ: request fields, model
//! metadata, limits and account data. The bodies follow the services'
//! public references; the llama.cpp ones are copied from a running server.

use futures_util::StreamExt;
use serde_json::{json, Value};
use sky_providers::openai_compat::{OpenAiCompatConfig, OpenAiCompatProvider};
use sky_providers::{
    ChatEvent, ChatMessage, ChatRequest, Dialect, ModelInfo, Provider, ProviderKind, Role,
    ToolCall, ToolDefinition, Usage,
};
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const KEY: &str = "sk-test-key-123";
const DONE: &str = concat!(
    "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\n",
    "data: [DONE]\n\n",
);

fn provider(server: &MockServer, dialect: Dialect) -> OpenAiCompatProvider {
    OpenAiCompatProvider::new(OpenAiCompatConfig {
        id: "test".into(),
        name: "Test AI".into(),
        kind: ProviderKind::Remote,
        base_url: format!("{}/v1", server.uri()),
        api_key: Some(KEY.into()),
        requires_api_key: true,
        https_unless_loopback: true,
        dialect,
    })
    .unwrap()
}

fn request(messages: Vec<ChatMessage>) -> ChatRequest {
    ChatRequest {
        model: "m".into(),
        messages,
        max_tokens: Some(100),
        ..ChatRequest::default()
    }
}

fn with_tools(mut r: ChatRequest) -> ChatRequest {
    r.tools = vec![ToolDefinition {
        name: "clock".into(),
        description: "The time".into(),
        parameters: json!({"type": "object", "properties": {}}),
    }];
    r
}

/// The conversation after a tool call; `reasoning` is what came with it.
fn after_tool_call(reasoning: Option<&str>) -> Vec<ChatMessage> {
    let mut call = ChatMessage::assistant_tool_calls(
        "",
        vec![ToolCall {
            id: "c1".into(),
            name: "clock".into(),
            arguments: json!({}),
            signature: None,
        }],
    );
    call.reasoning = reasoning.map(Into::into);
    vec![
        ChatMessage::new(Role::User, "What time is it?"),
        call,
        ChatMessage::tool_result("c1", "12:00"),
    ]
}

async fn sent_body(dialect: Dialect, request: ChatRequest) -> Value {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(DONE, "text/event-stream"))
        .mount(&server)
        .await;
    let p = provider(&server, dialect);
    let events: Vec<_> = p.chat(request).await.unwrap().collect().await;
    assert!(events.iter().all(Result::is_ok));
    let sent = server.received_requests().await.unwrap();
    serde_json::from_slice(&sent[0].body).unwrap()
}

async fn models(dialect: Dialect, list: Value, extra: Option<(&str, Value)>) -> Vec<ModelInfo> {
    let server = MockServer::start().await;
    Mock::given(path("/v1/models"))
        .respond_with(ResponseTemplate::new(200).set_body_json(list))
        .mount(&server)
        .await;
    if let Some((at, body)) = extra {
        Mock::given(path(at))
            .and(header("authorization", format!("Bearer {KEY}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .expect(1)
            .mount(&server)
            .await;
    }
    provider(&server, dialect).list_models().await.unwrap()
}

#[tokio::test]
async fn deepseek_gets_reasoning_back_with_tools() {
    let r = with_tools(request(after_tool_call(Some("I need the clock."))));
    let body = sent_body(Dialect::DeepSeek, r).await;
    assert_eq!(
        body["messages"][1]["reasoning_content"],
        "I need the clock."
    );
    assert!(body.get("thinking").is_none());
}

#[tokio::test]
async fn deepseek_answers_without_reasoning_when_an_earlier_one_is_missing() {
    let r = with_tools(request(after_tool_call(None)));
    let body = sent_body(Dialect::DeepSeek, r).await;
    assert_eq!(body["thinking"], json!({"type": "disabled"}));
    assert!(body["messages"][1].get("reasoning_content").is_none());
    // A first question has no earlier reasoning to miss.
    let r = with_tools(request(vec![ChatMessage::new(Role::User, "hi")]));
    assert!(sent_body(Dialect::DeepSeek, r)
        .await
        .get("thinking")
        .is_none());
}

#[tokio::test]
async fn reasoning_goes_to_nobody_else() {
    let mut old = ChatMessage::new(Role::Assistant, "Hello");
    old.reasoning = Some("private".into());
    let chat = || {
        request(vec![
            ChatMessage::new(Role::User, "hi"),
            old.clone(),
            ChatMessage::new(Role::User, "and?"),
        ])
    };
    for (dialect, r) in [
        (Dialect::Generic, with_tools(chat())),
        (Dialect::OpenRouter, with_tools(chat())),
        (Dialect::DeepSeek, chat()),
    ] {
        let body = sent_body(dialect, r).await;
        assert!(!body.to_string().contains("private"), "{dialect:?}: {body}");
    }
}

#[tokio::test]
async fn usage_details_and_limits_are_read() {
    let server = MockServer::start().await;
    let stream = concat!(
        "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\n",
        "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":30,\"completion_tokens\":12,\"prompt_tokens_details\":{\"cached_tokens\":20},\"completion_tokens_details\":{\"reasoning_tokens\":5},\"cost\":0.00123},\"timings\":{\"predicted_ms\":1035.948}}\n\n",
        "data: [DONE]\n\n",
    );
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("x-ratelimit-limit-tokens", "150000")
                .insert_header("x-ratelimit-remaining-tokens", "149984")
                .insert_header("x-ratelimit-reset-tokens", "6m0s")
                .set_body_raw(stream, "text/event-stream"),
        )
        .mount(&server)
        .await;
    let p = provider(&server, Dialect::OpenRouter);
    assert_eq!(p.rate_limits(), None);
    let hi = request(vec![ChatMessage::new(Role::User, "hi")]);
    let mut events: Vec<_> = p.chat(hi).await.unwrap().collect().await;
    let Some(Ok(ChatEvent::Done { usage, .. })) = events.pop() else {
        panic!("no end: {events:?}");
    };
    assert_eq!(
        usage,
        Some(Usage {
            prompt_tokens: Some(30),
            completion_tokens: Some(12),
            cached_tokens: Some(20),
            reasoning_tokens: Some(5),
            cost_micros: Some(1230),
            eval_duration_ms: Some(1036),
            total_duration_ms: None,
        })
    );
    let limits = p.rate_limits().unwrap().limits;
    assert_eq!(limits.len(), 1);
    assert_eq!(limits[0].name, "tokens");
    assert_eq!(limits[0].remaining, Some(149_984));
}

#[tokio::test]
async fn limits_on_a_refused_request_are_kept() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(429)
                .insert_header("x-ratelimit-limit-requests", "10")
                .insert_header("x-ratelimit-remaining-requests", "0"),
        )
        .mount(&server)
        .await;
    let p = provider(&server, Dialect::Mistral);
    assert_eq!(p.list_models().await.unwrap_err().code(), "rateLimited");
    assert_eq!(p.rate_limits().unwrap().limits[0].remaining, Some(0));
}

#[tokio::test]
async fn a_limit_error_inside_the_stream_is_one() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            "data: {\"error\":{\"code\":429,\"message\":\"slow down\"}}\n\n",
            "text/event-stream",
        ))
        .mount(&server)
        .await;
    let hi = request(vec![ChatMessage::new(Role::User, "hi")]);
    let p = provider(&server, Dialect::OpenRouter);
    let events: Vec<_> = p.chat(hi).await.unwrap().collect().await;
    assert_eq!(events[0].as_ref().unwrap_err().code(), "rateLimited");
}

#[tokio::test]
async fn openrouter_reports_the_key() {
    let server = MockServer::start().await;
    Mock::given(path("/v1/key"))
        .and(header("authorization", format!("Bearer {KEY}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": {
            "label": "k", "limit": 10, "limit_remaining": 7.5, "usage": 40.25,
            "usage_daily": 0.5, "usage_weekly": 1.25, "usage_monthly": 2.5,
            "is_free_tier": false
        }})))
        .mount(&server)
        .await;
    let p = provider(&server, Dialect::OpenRouter);
    assert!(p.reports_account());
    let account = p.account().await.unwrap();
    assert_eq!(account.len(), 1);
    assert_eq!(account[0].currency, "credits");
    assert_eq!(account[0].remaining, Some(7.5));
    assert_eq!(account[0].used_this_month, Some(2.5));
}

#[tokio::test]
async fn deepseek_reports_the_balance_beside_the_versioned_path() {
    let server = MockServer::start().await;
    Mock::given(path("/user/balance"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "is_available": true,
            "balance_infos": [{"currency": "CNY", "total_balance": "110.00",
                "granted_balance": "10.00", "topped_up_balance": "100.00"}]
        })))
        .mount(&server)
        .await;
    let account = provider(&server, Dialect::DeepSeek)
        .account()
        .await
        .unwrap();
    assert_eq!(account[0].currency, "CNY");
    assert_eq!(account[0].remaining, Some(110.0));
    assert_eq!(account[0].limit, None);
}

#[tokio::test]
async fn services_without_a_documented_account_endpoint_are_not_asked() {
    let server = MockServer::start().await;
    for dialect in [Dialect::Generic, Dialect::OpenAi, Dialect::Mistral] {
        let p = provider(&server, dialect);
        assert!(!p.reports_account());
        assert_eq!(p.account().await.unwrap_err().code(), "unsupported");
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn mistral_models_carry_their_flags_and_embedding_models_are_left_out() {
    let card = |id: &str, chat: bool| {
        json!({"id": id, "object": "model", "max_context_length": 131072,
            "capabilities": {"completion_chat": chat, "function_calling": true,
                "vision": false, "reasoning": true}})
    };
    let cards = json!([card("chat", true), card("embed", false)]);
    for list in [json!({"object": "list", "data": cards}), cards.clone()] {
        let found = models(Dialect::Mistral, list, None).await;
        assert_eq!(found.len(), 1);
        let c = &found[0].capabilities;
        assert_eq!(found[0].id, "chat");
        assert_eq!(c.tool_calling, Some(true));
        assert_eq!(c.vision, Some(false));
        assert_eq!(c.reasoning, Some(true));
        assert_eq!(c.context_window, Some(131_072));
    }
}

#[tokio::test]
async fn llama_cpp_models_carry_the_context_in_use_and_tool_support() {
    let list = json!({"object": "list",
        "models": [{"name": "m.gguf", "capabilities": ["completion"]}],
        "data": [{"id": "m.gguf", "object": "model", "owned_by": "llamacpp",
            "architecture": {"input_modalities": ["text"], "output_modalities": ["text"]},
            "meta": {"vocab_type": 2, "n_vocab": 151936, "n_ctx": 4096, "n_ctx_train": 32768,
                "n_embd": 896, "n_params": 630167424, "size": 485452288,
                "ftype": "Q4_K - Medium"}}]});
    let props = json!({"modalities": {"vision": false, "video": false, "audio": false},
        "chat_template_caps": {"supports_tools": true}});
    let found = models(Dialect::LlamaCpp, list, Some(("/props", props))).await;
    let m = &found[0];
    assert_eq!(m.capabilities.context_window, Some(4096));
    assert_eq!(m.capabilities.tool_calling, Some(true));
    assert_eq!(m.capabilities.vision, Some(false));
    assert_eq!(m.parameter_size.as_deref(), Some("630M"));
    assert_eq!(m.quantization.as_deref(), Some("Q4_K - Medium"));
    assert_eq!(m.size_bytes, Some(485_452_288));
}

#[tokio::test]
async fn lm_studio_models_are_described_by_its_own_api() {
    let list = json!({"object": "list", "data": [
        {"id": "org/vision-model"}, {"id": "embed"}, {"id": "unknown"}]});
    let own = json!({"models": [
        {"type": "llm", "key": "org/vision-model", "display_name": "Vision Model",
            "quantization": {"name": "4bit", "bits_per_weight": 4}, "size_bytes": 5000,
            "params_string": "26B", "max_context_length": 262144, "format": "gguf",
            "loaded_instances": [{"id": "org/vision-model", "config": {"context_length": 8192}}],
            "capabilities": {"vision": true, "trained_for_tool_use": true}},
        {"type": "embedding", "key": "embed", "loaded_instances": []}]});
    let found = models(Dialect::LmStudio, list, Some(("/api/v1/models", own))).await;
    assert_eq!(
        found.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        ["org/vision-model", "unknown"]
    );
    let m = &found[0];
    assert_eq!(m.display_name, "Vision Model");
    assert_eq!(m.capabilities.context_window, Some(8192));
    assert_eq!(m.capabilities.vision, Some(true));
    assert_eq!(m.capabilities.tool_calling, Some(true));
    assert_eq!(m.capabilities.reasoning, Some(false));
    assert_eq!(m.parameter_size.as_deref(), Some("26B"));
    assert_eq!(found[1].capabilities.vision, None);
}

#[tokio::test]
async fn an_older_local_server_still_lists_its_models() {
    for dialect in [Dialect::LmStudio, Dialect::LlamaCpp] {
        let found = models(dialect, json!({"data": [{"id": "m"}]}), None).await;
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].capabilities.tool_calling, None);
    }
}

/// Hosted services count reasoning towards the limit; a local model would
/// only use the extra room to write more.
#[tokio::test]
async fn only_hosted_services_get_room_for_unasked_reasoning() {
    for (dialect, expected) in [
        (Dialect::DeepSeek, 24 + 2048),
        (Dialect::OpenRouter, 24 + 2048),
        (Dialect::Mistral, 24 + 2048),
        (Dialect::LlamaCpp, 24),
        (Dialect::LmStudio, 24),
        (Dialect::Generic, 24),
    ] {
        let mut r = request(vec![ChatMessage::new(Role::User, "Title?")]);
        r.max_tokens = Some(24);
        r.think = Some(false);
        assert_eq!(sent_body(dialect, r).await["max_tokens"], expected);
    }
}
