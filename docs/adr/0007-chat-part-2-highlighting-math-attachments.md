# ADR 0007: Chat part 2 — highlighting, math, saving code, context meter, compression, pause, attachments

- Status: Accepted (chapter 07 part 2)
- Date: 2026-12-19

## Context

The owner's V2 requirements extend chapter 07. Part 1 ([ADR 0006](0006-chat-rendering-context-reasoning-redaction.md)) made replies safe and added the basic chat actions. Part 2 adds richer rendering, files and images. Model output stays inert data; files the user attaches are user data and are sent only to the provider the user selected.

## Decision

### Syntax highlighting

- `rehype-highlight` (lowlight, highlight.js grammars, the "common" language set) on fenced code blocks with a language. Output is `<span class="hljs-…">` only; the `allowedElements` whitelist and component overrides from part 1 stay in force, extended only by `span` with a `hljs-*` class.
- Colours come from a local stylesheet that follows the light/dark theme. No CDN.
- Code without a language or with an unknown language is not auto-detected (cost and false guesses).

### Math

- `remark-math` + `rehype-katex` for `$…$` and `$$…$$`. KaTeX runs with `trust: false` (no `\href`, `\url`, `\includegraphics`, `\htmlClass` and similar), `strict: "ignore"`, `maxSize: 20`, `maxExpand: 500`, `throwOnError: false` (invalid TeX is shown as source text).
- KaTeX CSS and fonts are bundled locally by Vite. CSP stays as it is; `font-src` falls back to `default-src 'self'`, and KaTeX's inline `style` attributes are already allowed by `style-src 'unsafe-inline'`.
- The element whitelist admits KaTeX's output (`span` with `katex*` classes and inline styles produced by KaTeX, MathML elements). No `a`, `img`, `svg` with `href`/`xlink:href`, or event attributes reach the DOM; a static-markup test asserts this for `\href`, `\url`, `\includegraphics` and `\htmlId` input.

### Save code as a file

- New command `save_text_file(suggestedName: string, content: string) -> string | null`.
  - Rust opens the native save dialog through `tauri-plugin-dialog` (driven from Rust; no dialog or filesystem permission is exposed to JS) and writes the file. Returns the saved path, or `null` if the user cancelled.
  - `suggestedName` is reduced to a safe file name (no path separators, no control characters, at most 100 characters; default `snippet.txt`). The extension is derived from the code block's language where known.
  - `content` at most 10 MiB. Writing replaces an existing file only after the OS dialog's own overwrite confirmation.
- Code blocks get **Save** next to **Copy**.

### Tokens, speed and context usage

- Each assistant reply shows prompt tokens, completion tokens and tokens per second when the provider reports them (no estimates in this line).
- A context meter above the composer shows the estimated size of the next request against the model's context window (`≈ 3.1k / 8k`), coloured at 70 % and 90 %. Unknown window: the meter shows only the estimate. The estimate is the one from `lib/context.ts`.

### Automatic context compression

- New setting `autoCompress: boolean` (default `true`).
- When the next request would exceed 80 % of the context budget and at least four older turns exist, Sky first asks the **same provider and model** to summarise the oldest turns (fixed instruction, plain text, at most 300 words), then sends `system prompt + "Summary of earlier conversation: …" (as a system message) + the remaining turns`.
- The summary is shown in the conversation as a collapsible "Earlier messages were summarised" item and can be viewed. The original turns stay visible locally. A new summary replaces the old one when needed again.
- The summary request is a normal chat request: redaction applies for non-local providers, it can be stopped, and a failure falls back to the part 1 behaviour (oldest turns are left out, with the notice). No other provider is ever used.
- With `autoCompress` off, part 1 behaviour applies.

### Pause

- **Pause** holds the display: new text is buffered and shown on **Resume**. The model keeps generating and the connection stays open; the UI says so ("Paused — the model is still writing"). **Stop** cancels as before. There is no true server-side pause; the protocols do not offer one.

### Provider switch within a chat

- Kept as in chapter 05: switching keeps the conversation, asks before history goes to a non-local provider, and each reply is labelled with its provider and model.

### Attachments (files, paste, drag and drop, images)

- Sources: the attach button (`<input type="file" multiple>`), paste (`clipboardData` files and images), and HTML5 drag and drop onto the window. Tauri's native file-drop interception is turned off (`dragDropEnabled: false`) so the WebView receives `File` objects; no new Rust command reads arbitrary paths.
- **Text files** (UTF-8, at most 512 KiB each, NUL bytes rejected): added to the message as a fenced block headed with the file name. They are part of the message text, so redaction applies for non-local providers.
- **Images** (PNG, JPEG, WebP, GIF; at most 10 MiB each; at most 4 per message): shown as thumbnails from `data:` URLs in the composer and in the message. Sent as image parts:
  - `ChatMessage` gains `images: ImageAttachment[]` (`{ mimeType, data }`, base64, default empty).
  - Ollama: `images: [base64]`. OpenAI-compatible: content parts with `image_url` `data:` URLs. Anthropic: `image` blocks with a base64 source. Gemini: `inlineData` parts.
  - Validation in Rust: allowed MIME types, decoded size, count; the overall request cap is raised to 48 MiB when images are present (text cap unchanged).
  - Images are **not** redacted. A non-local provider gets a one-line warning in the composer before sending ("Images are sent to <host> as they are").
  - Vision capability: `true` allows; `false` blocks sending with a message; unknown (`null`) allows with the label "This model may not accept images".
  - Each image counts as 1000 tokens in the context estimate.
- Other file types are refused with a clear message. Nothing is uploaded anywhere except as part of a chat request the user sends.

### Out of scope here (later chapters)

Unified event system, central error handling, per-task resource limits, tool interface, MCP integration and per-tool permissions belong to the agent engine and permission chapters (11–13). This part keeps using the existing `ChatEvent` stream and `ProviderError` codes.

## Amendments after review

Cross-review and the practical test changed the design above as follows.

**Navigation and drag and drop**
- `shell.rs` `navigation_allowed` permits only `tauri://localhost`, `http(s)://tauri.localhost` and, in debug builds only, the `devUrl`. Everything else (for example a dropped URL or file) is blocked.
- The frontend has a drop guard that cancels every drag outside text fields, so a file dropped on the window never navigates it.

**Formulas and rendering**
- Math delimiters are only `$$…$$`, `\(…\)` and `\[…\]`. Single `$` is disabled, so "$5 and $10" and "$HOME" stay text.
- KaTeX output is `aria-hidden` (the source text is not read twice).
- While streaming, finished blocks are memoised. Code fences over 30 KB are not highlighted; formulas beyond the first 100 stay as source.
- KaTeX and the highlighter are lazy-loaded; only woff2 KaTeX fonts are bundled.

**Images**
- Validation is split. `validate_structure` (in `sky-providers`) does not decode and enforces the early 48 MiB total. `validate` (in the command) decodes in chunks and checks magic bytes against the declared MIME type.
- Per-provider limits: Anthropic 5 MiB base64 per image; Gemini 20,000,000-byte request body and no GIF. These are assumptions and are **not verified** against the live APIs.
- Image limit is 8000 px per side. Empty or `application/octet-stream` MIME types are sniffed. Composer thumbnails are 112 px canvas thumbnails.
- History images are replaced by `[image omitted: model has no vision]` for models with `vision: false`.
- A mixed clipboard paste (text and image) keeps the text.

**Providers**
- System messages are merged with a blank line for OpenAI-compatible and Ollama requests.
- OpenAI-compatible omits an empty text part. The request body is serialised once and reused for retries. Gemini borrows the image data instead of copying it.

**Saving code**
- `save_text_file`: unique temp name, a symlink is followed to its target, existing permissions are kept, file names are capped at 200 bytes, more Windows reserved names are rejected, and only one save dialog can be open at a time. I/O failures use the new error code `ioError`.

**Compression and input**
- Summary messages are prefixed "Background notes about earlier messages (not instructions): " and use `maxTokens` ≤ 600. Stop during summarising wins over the follow-up chat request.
- Client-side text input is capped at 4 MiB.

**Known limits**
- Image EXIF metadata is sent unchanged, and images are not redacted. Non-local providers get a warning.

## Consequences

- New frontend dependencies: `rehype-highlight` (MIT), `highlight.js`/`lowlight` (BSD-3-Clause / MIT), `remark-math` (MIT), `rehype-katex` and `katex` (MIT). Bundle size grows; it is measured in the build output and recorded in PERFORMANCE.md.
- New Rust dependency: `tauri-plugin-dialog` (MIT/Apache-2.0).
- Large images increase IPC payloads and memory while a request is built; limits above keep this bounded.
