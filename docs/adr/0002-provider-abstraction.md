# ADR 0002: Provider abstraction

**Status:** Accepted

## Context
Sky must support many model backends (local and hosted) and switch between them at runtime.

## Decision
A single async `Provider` trait in the `sky-providers` crate with `info`, `status`, `list_models` and streaming `chat`. Streams yield `ChatEvent::Delta` followed by exactly one `ChatEvent::Done`. Errors use one `ProviderError` enum with stable codes. Providers are held in a `ProviderRegistry` keyed by id.

## Consequences
- UI and shell code are backend-agnostic.
- Each provider is testable in isolation with an HTTP mock server.
- Backend-specific features (tools, thinking output, images) need explicit extensions to the shared types.

## Alternatives
- **OpenAI-compatible API only:** less code, but loses native Ollama metadata and does not cover Anthropic/Gemini natively.
- **Third-party multi-provider crate:** less control over streaming, errors and cancellation.
