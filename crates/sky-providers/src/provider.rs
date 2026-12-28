use async_trait::async_trait;
use futures_util::stream::BoxStream;

use crate::{
    AccountBalance, ChatEvent, ChatRequest, LoadedModel, ModelDetails, ModelInfo, ProviderError,
    ProviderInfo, ProviderStatus, PullEvent, RateLimits,
};

/// Stream of chat events. Dropping it cancels the underlying request.
pub type ChatStream = BoxStream<'static, Result<ChatEvent, ProviderError>>;

/// Stream of download progress. Dropping it cancels the download.
pub type PullStream = BoxStream<'static, Result<PullEvent, ProviderError>>;

#[async_trait]
pub trait Provider: Send + Sync {
    fn info(&self) -> ProviderInfo;

    /// Cheap reachability check. Never fails; problems are reported as
    /// [`ProviderStatus::Unavailable`].
    async fn status(&self) -> ProviderStatus;

    async fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError>;

    /// Starts a streaming chat completion. A successful stream yields zero or
    /// more [`ChatEvent::Delta`] (and [`ChatEvent::Reasoning`]) followed by exactly one [`ChatEvent::Done`].
    async fn chat(&self, request: ChatRequest) -> Result<ChatStream, ProviderError>;

    /// The rate limits on the latest response that carried any. Costs no
    /// request; `None` when the server has not reported limits.
    fn rate_limits(&self) -> Option<RateLimits> {
        None
    }

    /// Whether [`Provider::account`] is documented for this service.
    fn reports_account(&self) -> bool {
        false
    }

    /// Asks the service for the credit and spending of the configured key.
    async fn account(&self) -> Result<Vec<AccountBalance>, ProviderError> {
        Err(ProviderError::Unsupported(
            "this provider does not report the account's credit".into(),
        ))
    }

    /// Model management (details, download, delete), for providers that
    /// manage models on their own server. `None` for hosted APIs.
    fn model_manager(&self) -> Option<&dyn ModelManager> {
        None
    }
}

/// Installing and removing models on a provider's server. Model names are
/// validated with [`crate::validate_model_name`] before any request is sent.
#[async_trait]
pub trait ModelManager: Send + Sync {
    /// Metadata and capabilities of one installed model.
    async fn details(&self, model: &str) -> Result<ModelDetails, ProviderError>;

    /// Starts downloading `model`. A successful stream yields progress events
    /// followed by exactly one [`PullEvent::Done`]; one that ends without it
    /// yields an error instead. Dropping the stream cancels the download.
    async fn pull(&self, model: &str) -> Result<PullStream, ProviderError>;

    /// Deletes an installed model from the server.
    async fn delete(&self, model: &str) -> Result<(), ProviderError>;

    /// Models the server holds in memory right now.
    async fn loaded(&self) -> Result<Vec<LoadedModel>, ProviderError> {
        Err(ProviderError::Unsupported(
            "this provider does not report loaded models".into(),
        ))
    }

    /// Releases `model` from memory; the server loads it again on next use.
    async fn unload(&self, model: &str) -> Result<(), ProviderError> {
        let _ = model;
        Err(ProviderError::Unsupported(
            "this provider cannot unload models".into(),
        ))
    }
}
