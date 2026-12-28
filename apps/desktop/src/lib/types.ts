// Mirrors the serde types in crates/sky-providers/src/types.rs.

/** ADR 0010: `tool` messages carry the result of one tool call. */
export type Role = "system" | "user" | "assistant" | "tool";

/** ADR 0007: an image sent with a message. `data` is base64 without a `data:` prefix. */
export interface ImageAttachment {
  mimeType: string;
  data: string;
}

/** ADR 0010: audio types Rust accepts (`ALLOWED_AUDIO_MIME_TYPES`); providers may accept fewer. */
export type AudioMimeType = "audio/wav" | "audio/mpeg" | "audio/ogg" | "audio/flac";

/** ADR 0010: an audio clip sent with a user message. `data` is base64 without a `data:` prefix. */
export interface AudioAttachment {
  mimeType: AudioMimeType;
  data: string;
}

/**
 * ADR 0010: a tool call the model made. Untrusted model output: it is validated and permitted in
 * Rust before anything acts on it, never in the WebView.
 */
export interface ToolCall {
  /** Pairs the call with its result (`ChatMessage.toolCallId`). */
  id: string;
  name: string;
  /** A JSON object; text the model left unparsable is kept as a string. */
  arguments: Record<string, unknown> | string;
  /** Opaque token some servers need back with the call (Gemini). Never shown. */
  signature?: string;
}

/**
 * One message. Which optional fields a role may carry (Rust rejects anything else):
 * `user`: images, audio; `assistant`: toolCalls; `tool`: toolCallId (required), toolError.
 */
export interface ChatMessage {
  role: Role;
  /** The text; for a `tool` message, the tool's result. */
  content: string;
  /** Omitted when the message has no images. */
  images?: ImageAttachment[];
  /** ADR 0010: omitted when the message has no audio. */
  audio?: AudioAttachment[];
  /** ADR 0010: tool calls of an assistant turn; each must be answered by a `tool` message. */
  toolCalls?: ToolCall[];
  /** ADR 0010: for `tool` messages, the id of the answered call. */
  toolCallId?: string;
  /** ADR 0010: for `tool` messages, true when the tool failed or was refused. */
  toolError?: boolean;
}

/** ADR 0010: a tool the model may call. */
export interface ToolDefinition {
  /** 1 to 64 characters from `[A-Za-z0-9_-]`. */
  name: string;
  description: string;
  /** JSON schema of the arguments; the root has `"type": "object"`. */
  parameters: Record<string, unknown>;
}

/** ADR 0010: constrains the answer to JSON. */
export type ResponseFormat =
  | { type: "json" }
  | {
      type: "jsonSchema";
      name: string;
      schema: Record<string, unknown>;
      /** Exact schema adherence where the protocol supports it; omitted means false. */
      strict?: boolean;
    };

export interface ChatRequest {
  model: string;
  messages: ChatMessage[];
  temperature?: number;
  /** Upper bound for generated tokens (`max_tokens` in Rust); omitted means the provider default. */
  maxTokens?: number;
  /** ADR 0006: set to true only when the model's `capabilities.reasoning` is true; otherwise omitted. */
  think?: boolean;
  /** ADR 0010: omitted when no tools are offered. */
  tools?: ToolDefinition[];
  /** ADR 0010: omitted for free text. */
  responseFormat?: ResponseFormat;
}

export interface Usage {
  promptTokens: number | null;
  completionTokens: number | null;
  /** Wall-clock time of the whole request. */
  totalDurationMs: number | null;
  /** Time the model spent generating tokens (excludes load and prompt evaluation). */
  evalDurationMs: number | null;
  /** Part of `promptTokens` the service read from its cache. */
  cachedTokens?: number;
  /** Part of `completionTokens` spent on reasoning. */
  reasoningTokens?: number;
  /** Cost in millionths of the service's own unit, if it reports one. */
  costMicros?: number;
}

export type ChatEvent =
  | { type: "delta"; content: string }
  /** ADR 0006: a chunk of reasoning text, kept apart from the answer. */
  | { type: "reasoning"; content: string }
  /** ADR 0006: values removed before sending to a hosted provider; sent once, before other events. */
  | { type: "redacted"; count: number; kinds: string[] }
  /** Chapter 08: how many saved memories were added to the request; sent once, before other events. */
  | { type: "memoryUsed"; count: number }
  /** ADR 0014: a tool call of the model is new or its status changed. */
  | ({ type: "toolStep" } & ToolStep)
  /** ADR 0023: a message of the user (`steerChat`) joined the running reply. */
  | { type: "steered"; id: string; text: string }
  /** `finishReason` is "toolLimit" when the model still wanted tools after a limit was reached. */
  | { type: "done"; finishReason: string | null; usage: Usage | null };

export type ToolStepStatus = "waiting" | "running" | "done" | "denied" | "failed";

export type ToolStepReason =
  | "refused"
  | "blocked"
  | "unanswered"
  | "repeated"
  | "stopped"
  | "limit"
  | "invalidCall"
  | "timeout"
  | "notFound"
  | "protected"
  | "outside"
  | "planning"
  | "unsupported"
  | "failed";

/** One tool call as the user sees it (mirrors `sky_agent::ToolStep`). */
export interface ToolStep {
  /** Counts from 1 within a reply. */
  id: number;
  tool: string;
  /** What the call is about, e.g. a path; may be empty. */
  target: string;
  status: ToolStepStatus;
  /** Why it was denied or failed. */
  reason?: ToolStepReason;
}

/** What a chat request may do besides answering (mirrors `ChatOptions` in features/chat). */
export interface ChatOptions {
  tools: boolean;
  /** The conversation already holds content from outside, so permission questions are stricter. */
  tainted: boolean;
  /** Tokens left for saved memories (chapter 08). Absent: this request does not use memory. */
  memoryTokens?: number;
  /** Id of an open task folder (`folderOpen`) the model may write in. Needs `tools`. */
  folder?: string;
}

/** What the model may do in a task folder without a question (mirrors `Level` in sky-permissions). */
export type TaskLevel = "plan" | "ask" | "acceptEdits";

/** A folder opened for a task, or an earlier one whose changes can still be undone (ADR 0023). */
export interface FolderTask {
  id: string;
  folder: string;
  /** Can be named in `ChatOptions`. Never after a restart or an emergency stop. */
  open: boolean;
  /** Milliseconds since the epoch. */
  startedAt: number;
  /** Oldest first. */
  changes: ChangedFile[];
  /** Null when the task has no grant any more, for example after permissions were revoked. */
  level: TaskLevel | null;
  /** Who outside this computer gets what the task reads, as agreed; null when it stays here. */
  recipient: string | null;
}

export interface ChangedFile {
  /** Relative to the folder, with `/` between the parts. */
  path: string;
  /** Sky made the file; undo deletes it. */
  created: boolean;
}

export interface UndoneFile {
  path: string;
  /** `changed`: someone else changed the file since, so it was left alone. */
  outcome: "restored" | "changed" | "failed";
}

/**
 * ADR 0010: one complete tool call of a provider. The backend handles these itself (ADR 0014) and
 * reports them as `toolStep`; the window never gets one.
 */
export type ToolCallEvent = { type: "toolCall" } & ToolCall;

/** Every event the providers' `ChatEvent` in Rust can carry. */
export type ProviderChatEvent = Exclude<ChatEvent, { type: "toolStep" | "steered" }> | ToolCallEvent;

export type ChatOutcome = "completed" | "cancelled";

/**
 * What a model can do, as reported by the server. `null` means the server did not say: never
 * treat it as `false` or `true` (ADR 0004).
 */
export interface ModelCapabilities {
  /** Always true for implemented providers. */
  streaming: boolean;
  vision: boolean | null;
  audioInput: boolean | null;
  toolCalling: boolean | null;
  structuredOutput: boolean | null;
  reasoning: boolean | null;
  /** Input token limit. */
  contextWindow: number | null;
  /** Output token limit. */
  maxOutputTokens: number | null;
}

export interface ModelInfo {
  id: string;
  displayName: string;
  sizeBytes: number | null;
  family: string | null;
  parameterSize: string | null;
  quantization: string | null;
  capabilities: ModelCapabilities;
  /** Transformer shape, local servers only. */
  architecture?: ModelArchitecture | null;
}

export interface ModelArchitecture {
  layers: number;
  kvHeads: number;
  headDim: number;
  /** Trained context length in tokens. */
  contextLength: number;
}

export type ProviderKind = "local" | "remote";

export interface ProviderInfo {
  id: string;
  name: string;
  kind: ProviderKind;
  endpoint: string;
}

/** Preset identifiers from ADR 0004. */
export type PresetId =
  | "ollama"
  | "lmStudio"
  | "llamaCpp"
  | "openai"
  | "openrouter"
  | "deepseek"
  | "mistral"
  | "anthropic"
  | "gemini"
  | "custom";

export interface ProviderPreset {
  preset: PresetId;
  name: string;
  kind: ProviderKind;
  /** Null for `custom`: the user supplies the URL. */
  defaultBaseUrl: string | null;
  requiresApiKey: boolean;
}

/** A configured provider instance. The key itself never reaches the webview. */
export interface ProviderEntry extends ProviderInfo {
  preset: PresetId;
  requiresApiKey: boolean;
  hasApiKey: boolean;
  removable: boolean;
  /** True when the provider can show details of, pull and delete models (Ollama only). */
  canManageModels: boolean;
  /** True when the endpoint is set by the environment (SKY_OLLAMA_URL) and cannot be edited. */
  endpointLocked: boolean;
  /** True when the endpoint is plain http to a host that is not on this machine (not encrypted). */
  insecureTransport: boolean;
}

export interface DiscoveredProvider {
  preset: PresetId;
  baseUrl: string;
  reachable: boolean;
}

export interface AddProviderArgs {
  preset: PresetId;
  name?: string;
  baseUrl?: string;
  apiKey?: string;
  /** True only after the user confirmed that messages will leave this machine. */
  confirmRemote: boolean;
}

export interface UpdateProviderArgs {
  providerId: string;
  name?: string;
  baseUrl?: string;
  /** True only after the user confirmed that messages will leave this machine. */
  confirmRemote: boolean;
}

export type ProviderStatus =
  | { state: "available"; version: string | null }
  | { state: "unavailable"; reason: string };

/** Stable codes from `ProviderError::code` in crates/sky-providers/src/error.rs. */
export type ProviderErrorCode =
  | "unreachable"
  | "http"
  | "modelNotFound"
  | "invalidResponse"
  | "upstream"
  | "timeout"
  | "interrupted"
  | "invalidRequest"
  | "config"
  | "unknownProvider"
  | "auth"
  | "rateLimited"
  | "contextLength"
  /** The user's own monthly limit for the provider is used up. */
  | "monthlyLimit"
  /** A local file operation failed (e.g. saving a code block). */
  | "ioError"
  // ADR 0005
  | "invalidSetting"
  | "settingFailed"
  | "unsupported";

export interface ProviderError {
  code: ProviderErrorCode;
  message: string;
  /** Present for `rateLimited` when the server said how long to wait. */
  retryAfterMs?: number;
}

export interface UsageTotals {
  requests: number;
  /** Requests without token counts (stopped replies, silent servers); the sums miss these. */
  uncounted: number;
  /** Includes `cachedTokens`. */
  promptTokens: number;
  /** Includes `reasoningTokens`. */
  completionTokens: number;
  cachedTokens: number;
  reasoningTokens: number;
  /** Millionths of the provider's own unit; null when it never reported a cost. */
  costMicros: number | null;
}

export interface ModelUsage extends UsageTotals {
  providerId: string;
  modelId: string;
}

export interface DayUsage extends UsageTotals {
  /** Local date, YYYY-MM-DD. */
  date: string;
  providerId: string;
}

export interface UsageLimit {
  providerId: string;
  monthlyTokens: number;
  /** Prompt and reply tokens since the first of the month. */
  usedTokens: number;
  /** Start of next month, milliseconds since the epoch. */
  resetsAt: number;
}

/** A connected tool server (Model Context Protocol over stdio). */
export interface McpServer {
  id: string;
  name: string;
  command: string;
  args: string[];
  /** Folder it starts in; null means an empty temporary folder. */
  cwd: string | null;
  /** Names of its environment variables. The values never leave the backend. */
  envNames: string[];
  running: boolean;
  /** Why it is not running, when it failed. May hold text of the server. */
  error: string | null;
  /** Empty while it does not run. The texts come from the server. */
  tools: { name: string; description: string }[];
}

export interface NewMcpServer {
  /** 1 to 40 characters. */
  name: string;
  command: string;
  args: string[];
  cwd: string | null;
  /** At most 8 variables; the values are stored as credentials. */
  env: Record<string, string>;
}

/** Local periods: today, the week from Monday, the calendar month. Most used first. */
export interface UsageReport {
  today: ModelUsage[];
  week: ModelUsage[];
  month: ModelUsage[];
  /** The last 30 days, oldest first; days without use are absent. */
  days: DayUsage[];
  limits: UsageLimit[];
}

/** One rate limit as the service named it, e.g. "requests" or "input-tokens". */
export interface RateLimit {
  name: string;
  limit: number | null;
  remaining: number | null;
  /** Milliseconds since the epoch. */
  resetsAt: number | null;
}

export interface RateLimits {
  /** Milliseconds since the epoch. */
  observedAt: number;
  limits: RateLimit[];
}

/** Credit of an API key. Amounts are in `currency`; null means not reported. */
export interface AccountBalance {
  currency: string;
  remaining: number | null;
  limit: number | null;
  usedToday: number | null;
  usedThisWeek: number | null;
  usedThisMonth: number | null;
}

export interface AppInfo {
  version: string;
  /** Accelerator string, e.g. "CommandOrControl+Shift+Space". */
  shortcut: string;
  /** False when the OS refused the global shortcut (taken by another app, etc.). */
  shortcutRegistered: boolean;
  /** Non-fatal configuration problems found at startup (e.g. an invalid SKY_OLLAMA_URL). */
  warnings: string[];
}

// --- ADR 0005: settings store and model management ---

export type Theme = "system" | "light" | "dark";

/** UI language (V6-2); "system" follows the operating system and falls back to English. */
export type Language = "system" | "en" | "de";

export interface ModelRef {
  providerId: string;
  modelId: string;
}

export interface AppSettings {
  theme: Theme;
  language: Language;
  /** Tauri accelerator, e.g. "CommandOrControl+Shift+Space". */
  hotkey: string;
  autostart: boolean;
  alwaysOnTop: boolean;
  /** Used at startup before the remembered selection; null means "decide automatically". */
  defaultChatModel: ModelRef | null;
  firstRunCompleted: boolean;
  /** ADR 0006: sent as the first `system` message when non-empty. At most 8000 characters. */
  systemPrompt: string;
  /** ADR 0007: summarise older turns when the context fills up. Default true. */
  autoCompress: boolean;
  /** ADR 0021: memory profile and budgets for local models. */
  resources: ResourceSettings;
  /** Voice input (dictation and push-to-talk). Off by default. */
  voice: VoiceSettings;
  /** Tools the model may use in chats (ADR 0014). Off by default. */
  tools: ToolSettings;
}

export interface ToolSettings {
  enabled: boolean;
}

export type VoiceLanguage = "auto" | "de" | "en";

export interface VoiceSettings {
  enabled: boolean;
  /** Tauri accelerator of the push-to-talk key (hold to record). */
  pttHotkey: string;
  /** Send dictated text without a click; only for an empty draft, without attachments, local model. */
  autoSend: boolean;
  language: VoiceLanguage;
}

export type ResourceProfile = "eco" | "balanced" | "performance" | "custom";

/** Budgets apply to the `custom` profile only; null means "as in Balanced". */
export interface ResourceSettings {
  profile: ResourceProfile;
  ramBudgetMib: number | null;
  vramBudgetMib: number | null;
  /** 0 keeps models loaded until memory is needed. */
  idleUnloadSecs: number | null;
}

export type ResourceCategory =
  | "backend"
  | "webView"
  | "inference"
  | "speechToText"
  | "textToSpeech"
  | "visionOcr"
  | "embeddings";

export interface ResourceUsage {
  ramBytes: number;
  vramBytes: number;
}

export interface ResourceComponent {
  reporter: string;
  id: string;
  category: ResourceCategory;
  usage: ResourceUsage;
  inUse: boolean;
  unloadable: boolean;
}

export type Pressure = "normal" | "elevated" | "critical";

export interface ResourceSnapshot {
  byCategory: Partial<Record<ResourceCategory, ResourceUsage>>;
  total: ResourceUsage;
  components: ResourceComponent[];
  system: { ramTotal: number; ramAvailable: number | null; vramTotal: number | null; vramFree: number | null };
}

export interface HardwareInfo {
  os: string;
  arch: string;
  cpuModel: string;
  logicalCores: number;
  ramTotalMib: number;
  gpus: { name: string; vramTotalMib: number | null; unifiedMemory: boolean }[];
}

export interface ResourceLimits {
  ramBudgetMib: number;
  vramBudgetMib: number;
  idleUnloadSecs: number | null;
  maxLoadedModels: number;
  contextCap: number;
  ramAssumed: boolean;
}

export interface ResourceStatus {
  /** null while the hardware is being detected. */
  hardware: HardwareInfo | null;
  limits: ResourceLimits;
  /** null until the first measurement. */
  snapshot: ResourceSnapshot | null;
}

export type PlanNotice =
  | { kind: "contextReduced"; requested: number; granted: number }
  | { kind: "partialOffload"; gpuPercent: number }
  | { kind: "cpuOnly" }
  | { kind: "tooLarge"; neededMib: number; budgetMib: number }
  | { kind: "kvQuantisationWouldHelp"; contextWithQ8: number }
  | { kind: "ramUnknown" };

export interface ModelPlan {
  fit: "gpu" | "partial" | "cpu" | "tooLarge";
  context: number;
  gpuLayers: number | null;
  estimatedMib: number;
  kv: string;
  /** The estimate uses the model size only; the architecture was unknown. */
  heuristic: boolean;
  notices: PlanNotice[];
}

export type SettingsPatch = Partial<AppSettings>;

export interface ModelDetails {
  id: string;
  family: string | null;
  families: string[];
  parameterSize: string | null;
  quantization: string | null;
  format: string | null;
  sizeBytes: number | null;
  /** RFC 3339 as reported by the server. */
  modifiedAt: string | null;
  capabilities: ModelCapabilities;
  /** First 2000 characters of the licence text. */
  license: string | null;
  architecture?: ModelArchitecture | null;
}

export type PullEvent =
  | {
      type: "progress";
      status: string;
      digest: string | null;
      total: number | null;
      completed: number | null;
    }
  | { type: "done" };

export type PullOutcome = "completed" | "cancelled";

// --- Chapter 07 part 3: conversation persistence (mirrors the conversations feature in src-tauri) ---

/** Who set a conversation's title: nobody yet, the automatic title request, or the user. */
export type TitleSource = "none" | "auto" | "user";

export interface ConversationSummary {
  id: string;
  title: string;
  titleSource: TitleSource;
  providerId: string | null;
  model: string | null;
  pinned: boolean;
  messageCount: number;
  /** Unix milliseconds. */
  createdAt: number;
  updatedAt: number;
  /** The project the chat belongs to, if any. */
  projectId: string | null;
}

/** A named group of chats (mirrors the projects feature in src-tauri). */
export interface Project {
  id: string;
  name: string;
  /** Sent in front of every chat of the project; empty means none. */
  instructions: string;
  /** Absolute path. It grants no access. */
  folder: string | null;
  createdAt: number;
  updatedAt: number;
}

export type ProjectInput = Pick<Project, "name" | "instructions" | "folder">;

/** An image stored with a message. `data` is base64 without a `data:` prefix. */
export interface StoredImage {
  mimeType: string;
  /**
   * Standard base64. Left out by `get_conversation` when a thumbnail stands in for the image;
   * `get_message_images` returns it.
   */
  data?: string;
  /** Small preview (`data:` URL), when one was made at attach time. */
  thumb?: string;
  /** Size of the image in bytes, also when `data` was left out. */
  bytes: number;
}

/** Metadata of a text file whose text is already inlined into the message content. */
export interface StoredFile {
  name: string;
  bytes: number;
}

export type StoredRole = "system" | "user" | "assistant";

/** `interrupted`: the app ended while the reply was streaming (set when the store opens). */
export type MessageStatus = "complete" | "streaming" | "cancelled" | "error" | "interrupted";

export interface StoredMessage {
  id: string;
  conversationId: string;
  parentId: string | null;
  role: StoredRole;
  content: string;
  reasoning?: string;
  files?: StoredFile[];
  images?: StoredImage[];
  status: MessageStatus;
  error?: string;
  providerId?: string;
  model?: string;
  /** Opaque to Rust; the frontend stores `StoredUsage` (see `lib/persist.ts`). */
  usage?: unknown;
  createdAt: number;
  updatedAt: number;
}

export interface Conversation {
  summary: ConversationSummary;
  systemPrompt: string | null;
  /** Opaque to Rust: the compression summary (`Summary` in `lib/compress.ts`) or null. */
  contextSummary: unknown;
  activeLeafId: string | null;
  /** The whole tree, ordered by `createdAt`. */
  messages: StoredMessage[];
}

/** An image sent to the store with a new message: bytes are required. */
export interface NewImage {
  mimeType: string;
  /** Standard base64. */
  data: string;
  thumb?: string;
}

export interface NewMessage {
  /** 1 to 64 characters from `[A-Za-z0-9_-]`; generated in Rust when omitted. */
  id?: string;
  parentId: string | null;
  role: StoredRole;
  content: string;
  reasoning?: string;
  files?: StoredFile[];
  images?: NewImage[];
  status: MessageStatus;
  error?: string;
  providerId?: string;
  model?: string;
  usage?: unknown;
}

export interface MessagePatch {
  content?: string;
  reasoning?: string;
  status?: MessageStatus;
  error?: string;
  usage?: unknown;
}

/** What deleting all chats removed (R-15: Sky's own database copies are cleaned too). */
export interface DeleteAllReport {
  deleted: number;
  /** Database copies deleted: pre-migration backups, files moved aside, copies set aside by a rollback. */
  copiesDeleted: number;
  /** Update snapshots from which the chats were removed. */
  snapshotsCleaned: number;
  /** Set when a copy could not be cleaned: history may remain there. */
  residue: string | null;
}

export interface SearchHit {
  conversationId: string;
  title: string;
  /** Null when the title matched rather than a message. */
  messageId: string | null;
  /** Plain text; the match is wrapped in U+0001 … U+0002 (rendered as `<mark>`, never as HTML). */
  snippet: string;
  updatedAt: number;
}

export type ExportFormat = "markdown" | "json";
