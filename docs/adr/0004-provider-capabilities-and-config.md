# ADR 0004: Provider capabilities, configuration and secrets

Status: accepted (2026-12-19), chapter 05.

## Context

Sky must support local servers (Ollama, LM Studio, llama.cpp server) and hosted APIs (OpenAI, Anthropic, Google Gemini, OpenRouter, DeepSeek, Mistral, custom endpoints). Callers need to know what a model can do without a hardcoded model list, users need to add and remove providers at runtime, and API keys must never touch disk in plain text. Hosted providers must never be used without an explicit user decision.

## Decision

### Capabilities are per model and may be unknown

`ModelInfo` gains `capabilities: ModelCapabilities`:

| Field (JSON) | Type | Meaning |
|---|---|---|
| `streaming` | `bool` | Always `true` for implemented providers |
| `vision` | `bool \| null` | Image input |
| `audioInput` | `bool \| null` | Audio input |
| `toolCalling` | `bool \| null` | Function/tool calls |
| `structuredOutput` | `bool \| null` | JSON-schema constrained output |
| `reasoning` | `bool \| null` | Separate reasoning ("thinking") output |
| `contextWindow` | `number \| null` | Input token limit |
| `maxOutputTokens` | `number \| null` | Output token limit |

`null` means the server did not say. Values come only from server metadata (for example Ollama `/api/show`, OpenRouter's model list, Gemini `models.list`); they are never filled from a table of model names. Text chat is implied for every listed model.

### Provider kinds and presets

A provider instance has an `id` (slug, unique), a `preset`, a display `name`, a `kind` (`local` / `remote`) and a `baseUrl`. Presets only carry protocol, default base URL, whether a key is required and the kind:

| Preset | Protocol | Default base URL | Kind | Key |
|---|---|---|---|---|
| `ollama` | Ollama native | `http://127.0.0.1:11434` | local | no |
| `lmStudio` | OpenAI-compatible | `http://127.0.0.1:1234/v1` | local | no |
| `llamaCpp` | OpenAI-compatible | `http://127.0.0.1:8080/v1` | local | no |
| `openai` | OpenAI-compatible | `https://api.openai.com/v1` | remote | yes |
| `openrouter` | OpenAI-compatible | `https://openrouter.ai/api/v1` | remote | yes |
| `deepseek` | OpenAI-compatible | `https://api.deepseek.com/v1` | remote | yes |
| `mistral` | OpenAI-compatible | `https://api.mistral.ai/v1` | remote | yes |
| `anthropic` | Anthropic Messages | `https://api.anthropic.com/v1` | remote | yes |
| `gemini` | Gemini API | `https://generativelanguage.googleapis.com/v1beta` | remote | yes |
| `custom` | OpenAI-compatible | user-supplied | local if the host is loopback, else remote | optional |

### Errors

New `ProviderError` variants and codes: `auth` (401/403, bad or missing key), `rateLimited` (429, with `retryAfterMs`), `contextLength` (prompt too long). Requests are retried with exponential backoff and jitter (max 3 attempts, honouring `Retry-After`, capped at 20 s) only for retryable errors and only **before the first event has been emitted**; a stream that already produced output is never replayed.

### Configuration and secrets

- Provider instances are stored in `providers.json` in the app config directory (written atomically). It holds no secrets. Chapter 06 may move it into SQLite; the format is versioned (`"version": 1`).
- API keys live only in the OS credential store (Keychain, Windows Credential Manager, Secret Service) under service `dev.sky.desktop`, account `provider:<id>`. If no credential store is available, Sky refuses to save the key and says so. There is no plain-text fallback.
- Keys are never sent to the webview: the UI only sees `hasApiKey`.

### Consent and routing

- Adding a remote provider requires an explicit confirmation in the UI that names where messages will be sent.
- Every chat names its provider and model explicitly. Sky never falls back from a local to a remote provider, and never switches provider without a user action.
- The UI marks remote providers visibly wherever a model is chosen and while a reply streams.

## IPC contract (chapter 05)

| Command | Arguments | Result |
|---|---|---|
| `list_provider_presets` | – | `ProviderPreset[]` (`preset`, `name`, `kind`, `defaultBaseUrl \| null`, `requiresApiKey`) |
| `list_providers` | – | `ProviderEntry[]` = `ProviderInfo` (`id`, `name`, `kind`, `endpoint`) + `preset`, `requiresApiKey`, `hasApiKey`, `removable` |
| `add_provider` | `preset`, `name?`, `baseUrl?`, `apiKey?` | `ProviderEntry` |
| `update_provider` | `providerId`, `name?`, `baseUrl?` | `ProviderEntry` |
| `set_api_key` | `providerId`, `apiKey` (empty string deletes) | `ProviderEntry` |
| `remove_provider` | `providerId` | `null` (also deletes the stored key) |
| `discover_local_providers` | – | `{ preset, baseUrl, reachable }[]` for the local presets on their default ports |
| `provider_status`, `list_models`, `chat`, `cancel_chat`, `app_info` | unchanged | `ModelInfo` gains `capabilities` |

## Consequences

- Capability-dependent features (screen understanding, agent mode) can be enabled per model without guessing.
- Unknown capabilities are common for OpenAI-compatible servers; the UI must show "unknown" rather than hide or assume.
- Linux users without a Secret Service daemon cannot store API keys until one is running; local providers keep working.

## Alternatives rejected

- A bundled table of model capabilities: goes stale quickly and violates the no-hardcoded-model-list rule.
- Encrypted key file with an app-held key: the key would sit next to the file; no real protection.
- Automatic failover to another provider: sends user data to a destination the user did not choose.
