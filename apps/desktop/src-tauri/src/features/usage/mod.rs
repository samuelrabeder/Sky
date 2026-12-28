//! Token counts per provider and model, the user's monthly limits, and what
//! a service says about its own limits and the key's credit.

use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use async_trait::async_trait;
use futures_util::{Stream, StreamExt};
use sky_providers::{AccountBalance, ChatEvent, ChatStream, ProviderError, RateLimits, Usage};
use sky_store::{now_secs, UsageLimit, UsageRecord, UsageReport};
use tauri::{AppHandle, Manager, State};

use super::{blocking, Feature};
use crate::error::AppError;
use crate::settings::store_error;
use crate::state::AppState;

include!("manifest.rs");

pub const FEATURE: Feature = Feature {
    manifest: MANIFEST,
    handler,
    setup: None,
};

/// Sums for today, this week and this month, the last days, and the limits.
#[tauri::command]
pub async fn usage_report(app: AppHandle) -> Result<UsageReport, AppError> {
    blocking(&app, |s| {
        s.store.usage_report(now_secs()).map_err(store_error)
    })
    .await
}

/// Sets or, with `null`, removes the monthly limit of a provider. A chat
/// with a provider whose limit is reached fails with `monthlyLimit`.
#[tauri::command]
pub async fn set_usage_limit(
    app: AppHandle,
    provider_id: String,
    monthly_tokens: Option<u64>,
) -> Result<(), AppError> {
    blocking(&app, move |s| {
        if monthly_tokens.is_some() {
            s.providers.get(&provider_id)?;
        }
        s.store
            .set_usage_limit(&provider_id, monthly_tokens)
            .map_err(store_error)
    })
    .await
}

/// Deletes the counts; this also starts the monthly limits at zero again.
#[tauri::command]
pub async fn clear_usage(app: AppHandle) -> Result<(), AppError> {
    blocking(&app, |s| {
        s.store.clear_usage().map(|_| ()).map_err(store_error)
    })
    .await
}

/// The service's rate limits as of its latest response that named any. Sends
/// nothing.
#[tauri::command]
pub fn provider_limits(
    state: State<'_, AppState>,
    provider_id: String,
) -> Result<Option<RateLimits>, ProviderError> {
    Ok(state.providers.get(&provider_id)?.rate_limits())
}

/// Asks the service for the credit and spending of the key. `null` when it
/// has no documented way to tell; nothing is sent then.
#[tauri::command]
pub async fn provider_account(
    state: State<'_, AppState>,
    provider_id: String,
) -> Result<Option<Vec<AccountBalance>>, ProviderError> {
    let provider = state.providers.get(&provider_id)?;
    if !provider.reports_account() {
        return Ok(None);
    }
    provider.account().await.map(Some)
}

/// Counts the requests of one chat.
#[async_trait]
pub trait Meter: Send + Sync {
    /// Refuses the next request when the user's monthly limit is reached.
    async fn check(&self) -> Result<(), ProviderError>;

    /// Called once per request that reached the model. Must not block.
    fn record(&self, model: &str, usage: Option<&Usage>);
}

/// The [`Meter`] of the app: counts in the store.
pub struct StoreMeter {
    pub app: AppHandle,
    pub provider_id: String,
    pub provider_name: String,
}

#[async_trait]
impl Meter for StoreMeter {
    async fn check(&self) -> Result<(), ProviderError> {
        let (id, name) = (self.provider_id.clone(), self.provider_name.clone());
        blocking(&self.app, move |s| {
            // A limit that cannot be read must not let requests through.
            let limit = s.store.usage_limit(&id, now_secs()).map_err(|e| {
                ProviderError::Config(format!("the monthly limit could not be read: {e}"))
            })?;
            refuse_when_reached(limit.as_ref(), name)
        })
        .await
    }

    fn record(&self, model: &str, usage: Option<&Usage>) {
        let app = self.app.clone();
        let provider_id = self.provider_id.clone();
        let model = model.to_owned();
        let record = usage.map(to_record).unwrap_or_default();
        tauri::async_runtime::spawn_blocking(move || {
            let store = &app.state::<AppState>().store;
            if store.read_only_reason().is_some() {
                return;
            }
            if let Err(e) = store.record_usage(&provider_id, &model, &record, now_secs()) {
                tracing::warn!("token counts could not be saved: {e}");
            }
        });
    }
}

fn refuse_when_reached(limit: Option<&UsageLimit>, provider: String) -> Result<(), ProviderError> {
    match limit {
        Some(limit) if limit.reached() => Err(ProviderError::MonthlyLimit {
            provider,
            tokens: limit.monthly_tokens,
        }),
        _ => Ok(()),
    }
}

fn to_record(usage: &Usage) -> UsageRecord {
    UsageRecord {
        prompt_tokens: usage.prompt_tokens,
        completion_tokens: usage.completion_tokens,
        cached_tokens: usage.cached_tokens,
        reasoning_tokens: usage.reasoning_tokens,
        cost_micros: usage.cost_micros,
    }
}

/// Passes `stream` on and counts it once: with the reported usage at its end,
/// or as uncounted when it fails or is dropped before.
pub fn metered(stream: ChatStream, meter: Arc<dyn Meter>, model: String) -> ChatStream {
    Metered {
        stream,
        meter: Some(meter),
        model,
    }
    .boxed()
}

struct Metered {
    stream: ChatStream,
    /// Taken when the request is counted.
    meter: Option<Arc<dyn Meter>>,
    model: String,
}

impl Stream for Metered {
    type Item = Result<ChatEvent, ProviderError>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let next = self.stream.poll_next_unpin(cx);
        if let Poll::Ready(Some(Ok(ChatEvent::Done { usage, .. }))) = &next {
            if let Some(meter) = self.meter.take() {
                meter.record(&self.model, usage.as_ref());
            }
        }
        next
    }
}

impl Drop for Metered {
    fn drop(&mut self) {
        if let Some(meter) = self.meter.take() {
            meter.record(&self.model, None);
        }
    }
}

#[cfg(test)]
pub mod tests {
    use std::sync::Mutex;

    use futures_util::stream;

    use super::*;

    /// Remembers what was counted; refuses when told to.
    #[derive(Default)]
    pub struct FakeMeter {
        pub full: bool,
        pub counted: Mutex<Vec<(String, Option<Usage>)>>,
    }

    #[async_trait]
    impl Meter for FakeMeter {
        async fn check(&self) -> Result<(), ProviderError> {
            let limit = UsageLimit {
                provider_id: "p".into(),
                monthly_tokens: 10,
                used_tokens: if self.full { 10 } else { 9 },
                resets_at: 0,
            };
            refuse_when_reached(Some(&limit), "P".into())
        }

        fn record(&self, model: &str, usage: Option<&Usage>) {
            let mut counted = self.counted.lock().unwrap();
            counted.push((model.to_owned(), usage.cloned()));
        }
    }

    fn delta() -> Result<ChatEvent, ProviderError> {
        Ok(ChatEvent::Delta {
            content: "hi".into(),
        })
    }

    fn start(events: Vec<Result<ChatEvent, ProviderError>>) -> (Arc<FakeMeter>, ChatStream) {
        let meter = Arc::new(FakeMeter::default());
        let stream = metered(stream::iter(events).boxed(), meter.clone(), "m".into());
        (meter, stream)
    }

    #[tokio::test]
    async fn a_finished_reply_is_counted_once() {
        let usage = Usage {
            prompt_tokens: Some(3),
            ..Usage::default()
        };
        let done = Ok(ChatEvent::Done {
            finish_reason: None,
            usage: Some(usage.clone()),
        });
        let (meter, stream) = start(vec![delta(), done]);
        assert_eq!(stream.count().await, 2);
        assert_eq!(
            *meter.counted.lock().unwrap(),
            [("m".to_owned(), Some(usage))]
        );
    }

    #[tokio::test]
    async fn stopped_and_failed_replies_are_counted_as_unknown() {
        let (meter, mut stream) = start(vec![delta(), delta()]);
        stream.next().await;
        assert!(meter.counted.lock().unwrap().is_empty());
        drop(stream);
        assert_eq!(*meter.counted.lock().unwrap(), [("m".to_owned(), None)]);

        let (meter, stream) = start(vec![delta(), Err(ProviderError::Config("x".into()))]);
        assert_eq!(stream.count().await, 2);
        assert_eq!(*meter.counted.lock().unwrap(), [("m".to_owned(), None)]);
    }

    #[tokio::test]
    async fn a_reached_limit_has_its_own_code() {
        assert!(FakeMeter::default().check().await.is_ok());
        let full = FakeMeter {
            full: true,
            ..FakeMeter::default()
        };
        let err = full.check().await.unwrap_err();
        assert_eq!(err.code(), "monthlyLimit");
        assert!(!err.is_retryable());
        assert!(refuse_when_reached(None, "P".into()).is_ok());
    }
}
