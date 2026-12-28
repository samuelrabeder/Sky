//! Provider abstraction for Sky.
//!
//! Every model backend (local or remote) implements [`Provider`]. The desktop
//! app talks only to this trait, so adding a backend never touches UI code.

pub mod anthropic;
pub mod gemini;
mod http;
mod limits;
mod ndjson;
pub mod ollama;
pub mod openai_compat;
mod presets;
mod provider;
mod registry;
mod responses;
mod retry;
mod sse;
mod sse_stream;
mod tool_stream;
mod types;

mod error;

pub use error::ProviderError;
pub use http::{is_insecure_endpoint, is_loopback_endpoint};
pub use limits::{AccountBalance, RateLimit, RateLimits};
pub use openai_compat::Dialect;
pub use presets::{build_provider, preset, presets, ProviderConfig, ProviderPreset};
pub use provider::{ChatStream, ModelManager, Provider, PullStream};
pub use registry::ProviderRegistry;
pub use retry::RetryPolicy;
pub use types::{
    is_cloud_model_name, json_depth_at_most, json_len, validate_model_name, validate_tool_name,
    AudioAttachment, ChatEvent, ChatMessage, ChatRequest, ImageAttachment, KeepAlive, LoadedModel,
    ModelArchitecture, ModelCapabilities, ModelDetails, ModelInfo, ProviderInfo, ProviderKind,
    ProviderStatus, PullEvent, ResponseFormat, Role, RuntimeOptions, ToolCall, ToolDefinition,
    Usage, ALLOWED_AUDIO_MIME_TYPES, ALLOWED_IMAGE_MIME_TYPES, MAX_AUDIO_BYTES,
    MAX_AUDIO_PER_MESSAGE, MAX_CONTENT_BYTES, MAX_IMAGES_PER_MESSAGE, MAX_IMAGE_BYTES,
    MAX_JSON_DEPTH, MAX_LICENSE_CHARS, MAX_MANAGED_MODEL_LEN, MAX_SCHEMA_BYTES, MAX_TOOLS,
    MAX_TOOLS_BYTES, MAX_TOOL_ARGUMENTS_BYTES, MAX_TOOL_CALLS_PER_MESSAGE, MAX_TOOL_CALL_ID_LEN,
    MAX_TOOL_DESCRIPTION_CHARS, MAX_TOOL_NAME_LEN,
};
