import { invoke } from "@tauri-apps/api/core";
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import type {
  AccountBalance,
  AppInfo,
  AppSettings,
  ChatEvent,
  ChatOutcome,
  DiscoveredProvider,
  FolderTask,
  McpServer,
  ModelDetails,
  ModelInfo,
  NewMcpServer,
  ProviderEntry,
  ProviderError,
  ProviderPreset,
  ProviderStatus,
  PullEvent,
  RateLimits,
  SettingsPatch,
  TaskLevel,
  UndoneFile,
  UsageReport,
} from "../../lib/types";
import type { PromptEvent } from "../../lib/permissions";
import type { UpdateChannel, UpdateStatus } from "../../lib/updates";
import type { SpeechModelStatus } from "../../lib/speechModel";
import type { HotkeyCheck, VoiceStatus } from "../../lib/voice";
import { recipientOf } from "../../lib/folders";
import { FakeMemory, type MemorySeed } from "./memory";
import { FakeStore, type StoreSeed } from "./store";

// A scripted stand-in for the Rust commands in src-tauri/src/commands.rs. It is only loaded by
// harness.html (a test entry point); the production build never includes it. Playwright drives
// it through `window.__skyMock`, and can preset it before load through `window.__skyMockInit`.

/** One step of a scripted chat reply. `delay` is milliseconds after the previous step. */
export type ChatStep =
  | { delay?: number; event: ChatEvent }
  /** The `chat` command rejects with this error (stream aborted by the backend). */
  | { delay?: number; error: ProviderError }
  /** Nothing more happens until `cancel_chat` is called for this request. */
  | { delay?: number; hang: true }
  /** The `chat` command resolves with this outcome now. */
  | { delay?: number; outcome: ChatOutcome };

export interface Scenario {
  providers: ProviderEntry[];
  /** Status per provider id; missing means available. */
  status: Record<string, ProviderStatus>;
  /** Models per provider id; missing means none. */
  models: Record<string, ModelInfo[]>;
  settings: AppSettings;
  appInfo: AppInfo;
  /** Script for every `chat` call that has no entry left in `chatQueue`. */
  chat: ChatStep[];
  /** Scripts for the next `chat` calls, consumed one per call. */
  chatQueue: ChatStep[][];
  /** Commands that reject with this error on every call until removed. */
  failures: Record<string, ProviderError>;
  /** Commands that reject once with this error, then work again. */
  failOnce: Record<string, ProviderError>;
  /** Artificial latency of every command, in milliseconds. */
  latency: number;
  /** What `voice_status` reports besides `enabled`, which follows the settings. */
  voice: Omit<VoiceStatus, "enabled">;
  /** The speech model. Installing only reports the start; a spec sends the rest as `voice.model`. */
  speechModel: SpeechModelStatus;
  /** What `voice_check_hotkey` answers. */
  hotkeyCheck: HotkeyCheck;
  /**
   * Saved chats, read when the page loads. Null (the default): the conversation commands are
   * unknown, so the app keeps chats in memory only, as with an unavailable store.
   */
  store: StoreSeed | null;
  /** What the update commands report. Null (the default): they are unknown and fail. */
  updates: UpdateStatus | null;
  /** What `usage_report` answers; limits set or counts deleted later change it. */
  usage: UsageReport;
  /** What a provider named as its rate limits; missing means nothing yet. */
  rateLimits: Record<string, RateLimits>;
  /** Credit per provider; missing means the service cannot tell. */
  accounts: Record<string, AccountBalance[]>;
  /** Connected tool servers; `mcpStart` is what the system dialog answers ("hang": the start lasts until it is stopped), `mcpTools` what a server offers. */
  mcp: McpServer[];
  mcpStart: boolean | "hang";
  mcpTools: McpServer["tools"];
  /** Task folders; `pickedTaskFolder` is what the folder dialog answers, `steer` whether a running reply takes a message. */
  folders: FolderTask[];
  pickedTaskFolder: string | null;
  steer: boolean;
  /** Saved memories, read when the page loads. The default is off and empty, as in a new install. */
  memory: MemorySeed;
}

export interface RecordedCall {
  cmd: string;
  args: unknown;
  at: number;
}

export interface SkyMock {
  scenario: Scenario;
  calls: RecordedCall[];
  /** Merges a partial scenario into the current one. */
  set: (patch: Partial<Scenario>) => void;
  /** Calls of one command, in order. */
  callsOf: (cmd: string) => RecordedCall[];
  /** Request ids of chats that are still running. */
  activeChats: () => string[];
  /** Sends an event into the newest running reply. */
  chatEvent: (event: ChatEvent) => void;
  /** Sends a permission question, its withdrawal or the emergency stop to the window. */
  permission: (event: PromptEvent) => void;
  /** Sends an event on the app event bus, as the backend would. */
  emitSky: (topic: string, payload: unknown) => Promise<unknown>;
}

declare global {
  interface Window {
    __skyMock?: SkyMock;
    __skyMockInit?: Partial<Scenario>;
    /** Installed by `mockIPC`; only `runCallback` is used here. */
    __TAURI_INTERNALS__: { runCallback: (id: number, data: unknown) => void };
  }
}

const caps = (patch: Partial<ModelInfo["capabilities"]> = {}): ModelInfo["capabilities"] => ({
  streaming: true,
  vision: null,
  audioInput: null,
  toolCalling: null,
  structuredOutput: null,
  reasoning: null,
  contextWindow: null,
  maxOutputTokens: null,
  ...patch,
});

export const OLLAMA: ProviderEntry = {
  id: "ollama",
  name: "Ollama",
  kind: "local",
  endpoint: "http://127.0.0.1:11434",
  preset: "ollama",
  requiresApiKey: false,
  hasApiKey: false,
  removable: false,
  canManageModels: true,
  endpointLocked: false,
  insecureTransport: false,
};

export function defaultScenario(): Scenario {
  return {
    providers: [OLLAMA],
    status: {},
    models: {
      ollama: [
        {
          id: "test-model:3b",
          displayName: "test-model:3b",
          sizeBytes: 2_000_000_000,
          family: "test",
          parameterSize: "3B",
          quantization: "Q4_K_M",
          capabilities: caps({ contextWindow: 32768 }),
        },
        {
          id: "other-model:7b",
          displayName: "other-model:7b",
          sizeBytes: 4_700_000_000,
          family: "test",
          parameterSize: "7B",
          quantization: "Q4_K_M",
          capabilities: caps({ toolCalling: true }),
        },
      ],
    },
    settings: {
      theme: "system",
      language: "system",
      hotkey: "CommandOrControl+Shift+Space",
      autostart: false,
      alwaysOnTop: false,
      defaultChatModel: null,
      firstRunCompleted: true,
      systemPrompt: "",
      autoCompress: true,
      resources: { profile: "balanced", ramBudgetMib: null, vramBudgetMib: null, idleUnloadSecs: null },
      voice: { enabled: false, pttHotkey: "Control+Space", autoSend: false, language: "auto" },
      tools: { enabled: false },
    },
    appInfo: {
      version: "0.1.0",
      shortcut: "CommandOrControl+Shift+Space",
      shortcutRegistered: true,
      warnings: [],
    },
    chat: [
      { delay: 10, event: { type: "delta", content: "Hello from the fake backend." } },
      { delay: 10, event: { type: "done", finishReason: "stop", usage: null } },
    ],
    chatQueue: [],
    failures: {},
    failOnce: {},
    latency: 0,
    voice: {
      available: true,
      modelsMissing: [],
      loaded: false,
      state: "idle",
      hotkey: { accelerator: "Control+Space", registered: true, problem: null, warning: null, suggestion: null },
    },
    speechModel: {
      state: "installed",
      completed: 672_251_245,
      total: 672_251_245,
      problem: null,
      managed: true,
      credits: [
        {
          name: "Parakeet TDT 0.6b v3",
          author: "NVIDIA; converted to ONNX (int8) by the sherpa-onnx project",
          licence: "CC BY 4.0",
          licenceUrl: "https://creativecommons.org/licenses/by/4.0/",
          sourceUrl: "https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3",
        },
        {
          name: "Silero VAD",
          author: "Silero Team",
          licence: "MIT",
          licenceUrl: "https://github.com/snakers4/silero-vad/blob/master/LICENSE",
          sourceUrl: "https://github.com/snakers4/silero-vad",
        },
      ],
    },
    hotkeyCheck: { ok: true, problem: null, warning: null, suggestion: null },
    store: null,
    updates: null,
    usage: { today: [], week: [], month: [], days: [], limits: [] },
    rateLimits: {},
    accounts: {},
    mcp: [],
    mcpStart: true,
    mcpTools: [],
    folders: [],
    pickedTaskFolder: null,
    steer: true,
    memory: {},
  };
}

const PRESETS: ProviderPreset[] = [
  { preset: "ollama", name: "Ollama", kind: "local", defaultBaseUrl: "http://127.0.0.1:11434", requiresApiKey: false },
  { preset: "lmStudio", name: "LM Studio", kind: "local", defaultBaseUrl: "http://127.0.0.1:1234/v1", requiresApiKey: false },
  { preset: "openai", name: "OpenAI", kind: "remote", defaultBaseUrl: "https://api.openai.com/v1", requiresApiKey: true },
  { preset: "custom", name: "Custom", kind: "local", defaultBaseUrl: null, requiresApiKey: false },
];

/** What `Channel` serialises to; the mocked invoke receives the instance itself. */
interface ChannelLike {
  id: number;
}

function isChannel(value: unknown): value is ChannelLike {
  return typeof value === "object" && value !== null && "id" in value && typeof value.id === "number";
}

/** Ends a tool server's start that hangs. */
let stopStart: (() => void) | undefined;

const sleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

function err(code: ProviderError["code"], message: string): ProviderError {
  return { code, message };
}

/**
 * Rejects the command the way Tauri does: with the serialised `ProviderError` object itself, not an
 * `Error`. The app's error handling is written against exactly that shape.
 */
function fail(error: ProviderError): never {
  // eslint-disable-next-line @typescript-eslint/only-throw-error -- mirrors the real IPC rejection
  throw error;
}

/** Sends one message through a channel exactly as the Rust side does: `{ index, message }`. */
function makeSender(channel: ChannelLike) {
  let index = 0;
  return (message: ChatEvent | PullEvent | PromptEvent) => {
    window.__TAURI_INTERNALS__.runCallback(channel.id, { index, message });
    index++;
  };
}

/** Replaces channels with a marker so recorded calls can be read from Playwright. */
function recordable(args: unknown): unknown {
  if (typeof args !== "object" || args === null) return args;
  const out: Record<string, unknown> = {};
  for (const [key, value] of Object.entries(args)) out[key] = isChannel(value) ? "[channel]" : value;
  return structuredClone(out);
}

export function installBackend(): SkyMock {
  const scenario: Scenario = { ...defaultScenario(), ...(window.__skyMockInit ?? {}) };
  const store = scenario.store ? new FakeStore(scenario.store) : null;
  const memory = new FakeMemory(scenario.memory);
  const calls: RecordedCall[] = [];
  /** Running chats and pulls: request id -> cancel. */
  const running = new Map<string, () => void>();

  let sendChat: ((event: ChatEvent) => void) | null = null;
  let sendPermission: ((event: PromptEvent) => void) | null = null;

  const provider = (id: unknown): ProviderEntry => {
    const found = scenario.providers.find((p) => p.id === id);
    if (!found) fail(err("unknownProvider", `unknown provider: ${String(id)}`));
    return found;
  };

  async function runChat(args: Record<string, unknown>): Promise<ChatOutcome> {
    const requestId = String(args.requestId);
    provider(args.providerId);
    const channel = args.onEvent;
    if (!isChannel(channel)) fail(err("invalidRequest", "missing channel"));
    const send = makeSender(channel);
    sendChat = send;
    const script = scenario.chatQueue.shift() ?? scenario.chat;
    let cancel: () => void = () => undefined;
    const cancelled = new Promise<"cancelled">((resolve) => {
      cancel = () => resolve("cancelled");
    });
    running.set(requestId, cancel);
    try {
      for (const step of script) {
        if (step.delay) {
          if ((await Promise.race([sleep(step.delay).then(() => "go" as const), cancelled])) === "cancelled") {
            return "cancelled";
          }
        }
        if ("hang" in step) return await cancelled;
        if ("error" in step) fail(step.error);
        if ("outcome" in step) return step.outcome;
        send(step.event);
      }
      return "completed";
    } finally {
      running.delete(requestId);
    }
  }

  async function runPull(args: Record<string, unknown>): Promise<"completed" | "cancelled"> {
    const channel = args.onEvent;
    if (!isChannel(channel)) fail(err("invalidRequest", "missing channel"));
    const send = makeSender(channel);
    const requestId = String(args.requestId);
    const state = { stopped: false };
    running.set(requestId, () => {
      state.stopped = true;
    });
    try {
      for (let completed = 0; completed <= 100; completed += 25) {
        if (state.stopped) return "cancelled";
        send({ type: "progress", status: "pulling", digest: "sha256:0", total: 100, completed });
        await sleep(20);
      }
      send({ type: "done" });
      return "completed";
    } finally {
      running.delete(requestId);
    }
  }

  async function handle(cmd: string, raw: unknown): Promise<unknown> {
    const args = (typeof raw === "object" && raw !== null ? raw : {}) as Record<string, unknown>;
    calls.push({ cmd, args: recordable(raw), at: Date.now() });
    if (scenario.latency > 0) await sleep(scenario.latency);
    const once = scenario.failOnce[cmd];
    if (once) {
      // eslint-disable-next-line @typescript-eslint/no-dynamic-delete -- test double bookkeeping
      delete scenario.failOnce[cmd];
      fail(once);
    }
    const failure = scenario.failures[cmd];
    if (failure) fail(failure);

    const stored = store?.handle(cmd, args);
    if (stored !== undefined) return stored;
    const remembered = memory.handle(cmd, args);
    if (remembered !== undefined) return remembered;
    switch (cmd) {
      case "app_info":
        return scenario.appInfo;
      case "list_providers":
        return scenario.providers;
      case "list_provider_presets":
        return PRESETS;
      case "discover_local_providers":
        return [] satisfies DiscoveredProvider[];
      case "provider_status":
        provider(args.providerId);
        return scenario.status[String(args.providerId)] ?? ({ state: "available", version: "0.0-test" } satisfies ProviderStatus);
      case "list_models": {
        provider(args.providerId);
        const status = scenario.status[String(args.providerId)];
        if (status?.state === "unavailable") fail(err("unreachable", status.reason));
        return scenario.models[String(args.providerId)] ?? [];
      }
      case "get_settings":
        return scenario.settings;
      case "update_settings": {
        const patch = (args.patch ?? {}) as SettingsPatch;
        scenario.settings = { ...scenario.settings, ...patch };
        return scenario.settings;
      }
      case "reset_settings":
        scenario.settings = { ...defaultScenario().settings, firstRunCompleted: scenario.settings.firstRunCompleted };
        return scenario.settings;
      case "update_status":
      case "update_check":
      case "update_set_prefs": {
        if (!scenario.updates) fail(err("unsupported", `the fake backend does not know ${cmd}`));
        if (cmd === "update_check") scenario.updates = { ...scenario.updates, lastCheckAt: Math.floor(Date.now() / 1000) };
        if (cmd === "update_set_prefs") {
          scenario.updates = { ...scenario.updates, channel: args.channel as UpdateChannel, autoCheck: args.autoCheck === true };
        }
        return scenario.updates;
      }
      case "voice_status":
        return { ...scenario.voice, enabled: scenario.settings.voice.enabled };
      case "voice_toggle":
      case "voice_cancel":
        return null;
      case "voice_model_status":
        return scenario.speechModel;
      case "voice_model_install":
      case "voice_model_cancel":
      case "voice_model_remove": {
        const m = scenario.speechModel;
        scenario.speechModel =
          cmd === "voice_model_install"
            ? { ...m, state: "downloading", problem: null }
            : cmd === "voice_model_cancel"
              ? { ...m, state: "missing" }
              : { ...m, state: "missing", completed: 0, problem: null };
        void window.__skyMock?.emitSky("voice.model", scenario.speechModel);
        return cmd === "voice_model_cancel" ? true : null;
      }
      case "voice_check_hotkey":
        return scenario.hotkeyCheck;
      case "mcp_servers":
        return structuredClone(scenario.mcp);
      case "mcp_add": {
        const { env, ...server } = args.server as NewMcpServer;
        const id = `mcp.${server.name.toLowerCase()}`;
        scenario.mcp.push({ ...server, id, envNames: Object.keys(env), running: false, error: null, tools: [] });
        return id;
      }
      case "mcp_start":
      case "mcp_stop": {
        const server = scenario.mcp.find((s) => s.id === args.id);
        if (!server) fail(err("invalidRequest", "no such server"));
        if (cmd === "mcp_stop") stopStart?.();
        else if (scenario.mcpStart === "hang") await new Promise<void>((resolve) => (stopStart = resolve));
        server.running = cmd === "mcp_start" && scenario.mcpStart === true;
        server.tools = server.running ? scenario.mcpTools : [];
        return cmd === "mcp_start" ? server.running : null;
      }
      case "mcp_remove":
        scenario.mcp = scenario.mcp.filter((s) => s.id !== args.id);
        return null;
      case "folder_tasks":
        return structuredClone(scenario.folders.filter((t) => t.open || t.changes.length > 0));
      case "folder_open": {
        if (scenario.pickedTaskFolder === null) return null;
        const p = provider(args.providerId);
        const task: FolderTask = {
          id: `t${String(scenario.folders.length + 1)}`,
          folder: scenario.pickedTaskFolder,
          open: true,
          startedAt: 1_700_000_000_000,
          changes: [],
          level: "ask",
          recipient: recipientOf(p, String(args.model)),
        };
        scenario.folders.unshift(task);
        return structuredClone(task);
      }
      case "folder_grant": {
        const task = scenario.folders.find((t) => t.id === args.id && t.open);
        if (!task) fail(err("invalidRequest", "the task folder is not open any more"));
        task.level = args.level as TaskLevel;
        task.recipient = recipientOf(provider(args.providerId), String(args.model));
        return structuredClone(task);
      }
      case "folder_close": {
        const task = scenario.folders.find((t) => t.id === args.id);
        if (task) Object.assign(task, { open: false, level: null, recipient: null });
        return null;
      }
      case "folder_undo": {
        const task = scenario.folders.find((t) => t.id === args.id);
        if (!task) fail(err("invalidRequest", "no such task"));
        const chosen = task.changes.filter((c) => args.path === null || c.path === args.path);
        // A file named like this was changed by someone else since.
        const done = chosen.map((c): UndoneFile => ({ path: c.path, outcome: c.path.includes("touched") ? "changed" : "restored" }));
        task.changes = task.changes.filter((c) => !done.some((d) => d.path === c.path && d.outcome === "restored"));
        return done;
      }
      case "folder_forget":
        scenario.folders = scenario.folders.filter((t) => t.id !== args.id);
        return null;
      case "steer_chat":
        return scenario.steer && running.has(String(args.requestId));
      case "pick_project_folder":
        return scenario.store?.pickedFolder ?? null;
      case "usage_report":
        return structuredClone(scenario.usage);
      case "set_usage_limit": {
        const { usage } = scenario;
        const { providerId, monthlyTokens } = args as { providerId: string; monthlyTokens: number | null };
        const old = usage.limits.find((l) => l.providerId === providerId);
        usage.limits = usage.limits.filter((l) => l !== old);
        if (monthlyTokens !== null) {
          const usedTokens = usage.month
            .filter((u) => u.providerId === providerId)
            .reduce((n, u) => n + u.promptTokens + u.completionTokens, 0);
          usage.limits.push({ providerId, monthlyTokens, usedTokens, resetsAt: old?.resetsAt ?? 1_800_000_000_000 });
        }
        return null;
      }
      case "clear_usage":
        scenario.usage = {
          today: [],
          week: [],
          month: [],
          days: [],
          limits: scenario.usage.limits.map((l) => ({ ...l, usedTokens: 0 })),
        };
        return null;
      case "provider_limits":
        return scenario.rateLimits[provider(args.providerId).id] ?? null;
      case "provider_account":
        return scenario.accounts[provider(args.providerId).id] ?? null;
      case "watch_permission_prompts":
        if (!isChannel(args.onEvent)) fail(err("invalidRequest", "missing channel"));
        sendPermission = makeSender(args.onEvent);
        return null;
      case "resolve_permission_prompt":
        return null;
      case "chat":
        return runChat(args);
      case "cancel_chat":
      case "cancel_pull": {
        const stop = running.get(String(args.requestId));
        if (!stop) return false;
        stop();
        return true;
      }
      case "model_details": {
        const id = String(args.modelId);
        const model = (scenario.models[String(args.providerId)] ?? []).find((m) => m.id === id);
        if (!model) fail(err("modelNotFound", `model ${id} not found`));
        return {
          id,
          family: model.family,
          families: model.family ? [model.family] : [],
          parameterSize: model.parameterSize,
          quantization: model.quantization,
          format: "gguf",
          sizeBytes: model.sizeBytes,
          modifiedAt: "2026-01-01T00:00:00Z",
          capabilities: model.capabilities,
          license: null,
        } satisfies ModelDetails;
      }
      case "pull_model":
        return runPull(args);
      case "delete_model": {
        const key = String(args.providerId);
        scenario.models[key] = (scenario.models[key] ?? []).filter((m) => m.id !== args.modelId);
        return null;
      }
      case "add_provider": {
        const preset = PRESETS.find((p) => p.preset === args.preset);
        if (!preset) fail(err("config", "unknown preset"));
        if (preset.kind === "remote" && args.confirmRemote !== true) fail(err("config", "remote not confirmed"));
        const entry: ProviderEntry = {
          id: `${preset.preset}-${scenario.providers.length}`,
          name: typeof args.name === "string" && args.name !== "" ? args.name : preset.name,
          kind: preset.kind,
          endpoint: typeof args.baseUrl === "string" && args.baseUrl !== "" ? args.baseUrl : (preset.defaultBaseUrl ?? ""),
          preset: preset.preset,
          requiresApiKey: preset.requiresApiKey,
          hasApiKey: typeof args.apiKey === "string" && args.apiKey !== "",
          removable: true,
          canManageModels: preset.preset === "ollama",
          endpointLocked: false,
          insecureTransport: false,
        };
        scenario.providers = [...scenario.providers, entry];
        return entry;
      }
      case "update_provider": {
        const current = provider(args.providerId);
        const next: ProviderEntry = {
          ...current,
          ...(typeof args.name === "string" && { name: args.name }),
          ...(typeof args.baseUrl === "string" && { endpoint: args.baseUrl }),
        };
        scenario.providers = scenario.providers.map((p) => (p.id === current.id ? next : p));
        return next;
      }
      case "set_api_key": {
        const current = provider(args.providerId);
        const next = { ...current, hasApiKey: args.apiKey !== "" };
        scenario.providers = scenario.providers.map((p) => (p.id === current.id ? next : p));
        return next;
      }
      case "dot_set_state":
        return null;
      case "remove_provider":
        provider(args.providerId);
        scenario.providers = scenario.providers.filter((p) => p.id !== args.providerId);
        return null;
      default:
        // Window plugin calls (hide, show, ...) are recorded and succeed with nothing.
        if (cmd.startsWith("plugin:")) return null;
        fail(err("unsupported", `the fake backend does not know ${cmd}`));
    }
  }

  mockWindows("main");
  mockIPC((cmd, args) => handle(cmd, args), { shouldMockEvents: true });

  const mock: SkyMock = {
    scenario,
    calls,
    set: (patch) => Object.assign(scenario, patch),
    callsOf: (cmd) => calls.filter((c) => c.cmd === cmd),
    permission: (event) => {
      if (!sendPermission) throw new Error("the window does not watch permission questions");
      sendPermission(event);
    },
    chatEvent: (event) => sendChat?.(event),
    activeChats: () => [...running.keys()],
    // Goes through the mocked event plugin, not the webview `emit` API, which the app never uses.
    emitSky: (topic, payload) =>
      invoke("plugin:event|emit", { event: "sky://event", payload: { topic, payload, ts: Date.now() } }),
  };
  window.__skyMock = mock;
  return mock;
}
