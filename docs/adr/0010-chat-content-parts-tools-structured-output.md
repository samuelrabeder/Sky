# ADR 0010: Chat content parts, tool calls and structured output

- Status: Accepted (phase 0)
- Date: 2026-12-20

## Context

Chapter 07 part 2 (attachments), chapter 09 (audio) and chapter 13 (tools, structured output) need richer messages than text. Four protocols are involved: OpenAI Chat Completions (and compatibles), Ollama `/api/chat`, Anthropic Messages and Gemini `generateContent`. The existing frontend sends `{ role, content, images? }` and must keep working unchanged.

## Decision

1. **Optional additive fields instead of a parts enum.** `ChatMessage` gains `audio[]` (user messages only), `toolCalls[]` (assistant only), `toolCallId` (required on the new `tool` role) and `toolError` (tool only). Empty fields are omitted, so the wire shape of existing messages is unchanged.
2. **Validation before any traffic.** Role and field rules; every tool call is answered by exactly one directly following `tool` message; ids and names are checked; arguments have depth ≤ 64 and size ≤ 1 MiB; tool counts and byte budgets are capped; audio type, size and signature are checked.
3. **Request options.** `ChatRequest` gains `tools[]` and `responseFormat` (`json`, or `jsonSchema { name, schema, strict }`).
4. **Streamed tool calls** arrive as `ChatEvent::ToolCall { type: "toolCall", id, name, arguments, signature? }`. Existing events are unchanged. Arguments that are not a valid JSON object are kept as a raw string (replayable only on OpenAI-compatible providers).
5. **Each provider maps only documented shapes**, otherwise the request fails with `unsupported`/`invalidRequest` before sending:
   - OpenAI-compatible: audio as `input_audio` (wav, mp3); structured output as `json_object` / `json_schema`.
   - Ollama: no audio; `format` is `json` or a schema.
   - Anthropic: no audio; structured output only as a schema through `output_config.format`.
   - Gemini: audio as `inlineData` (wav, mp3, mpeg, ogg, flac); `responseMimeType` + `responseJsonSchema`; tools through `parametersJsonSchema`.
6. **Tool calls are untrusted data.** `sky-agent::tool` parses them into validated `Action`s and never executes anything. `sky-agent` validates against a JSON-schema subset: `type` (including unions and `integer`), `properties`, `required`, `additionalProperties`, `items`, `enum`, `const`, `minLength`/`maxLength`, `minItems`/`maxItems`, numeric bounds and boolean schemas. Other keywords (`$ref`, `anyOf`, `pattern`, `format`, …) are refused at registration. `PermissionHint { effect: readOnly | modifies | destructive, capabilities, leavesDevice }` is data only; the broker (`sky-permissions`) decides.

### Why not a parts enum

The protocols order parts differently (Anthropic puts tool results first and images before text; Gemini puts calls before responses; Ollama has no parts). An enum would change the wire shape for callers and stored conversations (migration 3), and ordering inside a message is not needed today.

## Consequences

- Interleaved text and images inside one message cannot be expressed. A new attachment kind means a new field plus role rules.
- Structured output differs per provider; callers check the capability first.
- Until the agent pipeline exists, the `chat` command refuses `tools`, `responseFormat`, `audio`, `toolCalls` and `tool`-role messages coming from the WebView. Tool-call arguments are redacted for remote providers.

## Not verified

No live provider calls were made. The OpenAI audio formats and the streamed `delta.tool_calls` shape are from documentation knowledge; the Gemini `functionResponse` `{output}`/`{error}` keys come from a search snippet; Anthropic `output_config` with `anthropic-version: 2023-06-01` is unverified. All of this is covered by `wiremock` tests only.

## Amendments after review

- Tool-call arguments of one reply are capped at 4 MiB in total (same as `MAX_CONTENT_BYTES`), so every accepted reply can be sent back.
- Tool calls that arrive although the request offered no tools are dropped in the chat command (logged without content), the rest of the reply is shown.
- `sky-agent`: callers handling a model reply must use `parse_offered` / `parse_all_offered`, which refuse registered tools that were not offered in that request. Schema validation is linear in input size; integers beyond 2^53 are compared exactly.
- Mappers: Gemini and Ollama send tool results in call order; Anthropic replaces tool ids outside `^[a-zA-Z0-9_-]+$` consistently in `tool_use` and `tool_result`; Gemini receives MP3 as `audio/mp3`.
