//! Turns a streaming HTTP body of server-sent events into a [`ChatStream`].

use std::collections::VecDeque;
use std::time::Duration;

use bytes::Bytes;
use futures_util::stream::{self, BoxStream, StreamExt};

use crate::http::{body_error, invalid_response, timeout_error};
use crate::sse::{EventTooLarge, SseDecoder, SseEvent};
use crate::{ChatEvent, ChatStream, ProviderError};

/// Provider-specific interpretation of server-sent events.
pub(crate) trait SseHandler: Send + 'static {
    /// Handles one event. A [`ChatEvent::Done`] ends the stream; so does an
    /// error.
    fn on_event(&mut self, event: SseEvent) -> Result<Vec<ChatEvent>, ProviderError>;

    /// Called when the body ends without a terminal event having been
    /// produced. Return the closing events if the protocol allows ending
    /// this way, or an error.
    fn on_end(&mut self) -> Result<Vec<ChatEvent>, ProviderError>;
}

struct State<H> {
    provider: String,
    bytes: BoxStream<'static, reqwest::Result<Bytes>>,
    decoder: SseDecoder,
    handler: H,
    pending: VecDeque<Result<ChatEvent, ProviderError>>,
    finished: bool,
    /// Whether any body data arrived yet; selects which timeout applies.
    started: bool,
    first_chunk_timeout: Duration,
    idle_timeout: Duration,
}

pub(crate) fn sse_chat_stream<H: SseHandler>(
    provider: &str,
    bytes: BoxStream<'static, reqwest::Result<Bytes>>,
    first_chunk_timeout: Duration,
    idle_timeout: Duration,
    handler: H,
) -> ChatStream {
    let state = State {
        provider: provider.to_owned(),
        bytes,
        decoder: SseDecoder::default(),
        handler,
        pending: VecDeque::new(),
        finished: false,
        started: false,
        first_chunk_timeout,
        idle_timeout,
    };
    stream::unfold(state, |mut st| async move {
        loop {
            if let Some(item) = st.pending.pop_front() {
                if item.is_err() || matches!(item, Ok(ChatEvent::Done { .. })) {
                    st.finished = true;
                    st.pending.clear();
                }
                return Some((item, st));
            }
            if st.finished {
                return None;
            }
            let limit = if st.started {
                st.idle_timeout
            } else {
                st.first_chunk_timeout
            };
            match tokio::time::timeout(limit, st.bytes.next()).await {
                Err(_elapsed) => st.pending.push_back(Err(timeout_error(
                    &st.provider,
                    format!("no data received for {limit:?}"),
                ))),
                Ok(Some(Ok(chunk))) => {
                    st.started = true;
                    match st.decoder.push(&chunk) {
                        Ok(events) => st.handle(events),
                        Err(e) => st.too_large(e),
                    }
                }
                Ok(Some(Err(e))) => st.pending.push_back(Err(body_error(&st.provider, &e))),
                Ok(None) => {
                    match st.decoder.finish() {
                        Ok(last) => st.handle(last),
                        Err(e) => st.too_large(e),
                    }
                    if st.pending.is_empty() {
                        match st.handler.on_end() {
                            Ok(events) => st.pending.extend(events.into_iter().map(Ok)),
                            Err(e) => st.pending.push_back(Err(e)),
                        }
                        if st.pending.is_empty() {
                            st.pending.push_back(Err(invalid_response(
                                &st.provider,
                                "stream ended before completion",
                            )));
                        }
                    }
                }
            }
        }
    })
    .boxed()
}

impl<H: SseHandler> State<H> {
    fn handle(&mut self, events: impl IntoIterator<Item = SseEvent>) {
        for event in events {
            match self.handler.on_event(event) {
                Ok(out) => self.pending.extend(out.into_iter().map(Ok)),
                Err(e) => {
                    self.pending.push_back(Err(e));
                    return;
                }
            }
        }
    }

    fn too_large(&mut self, e: EventTooLarge) {
        self.pending.push_back(Err(invalid_response(
            &self.provider,
            format!("stream event exceeds {} bytes", e.limit),
        )));
    }
}
