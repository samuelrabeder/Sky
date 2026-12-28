import { Channel, invoke } from "@tauri-apps/api/core";
import type {
  MemoryConflict,
  MemoryDeleteAllReport,
  MemoryEntry,
  MemoryKind,
  MemoryOverview,
  MemoryPatch,
  MemoryResolution,
  MemorySaveResult,
} from "./memory";
import type { DotState } from "./dot";
import { formatError } from "./errors";
import type {
  AuditEntry,
  Capability,
  Choice,
  Mode,
  PermissionOverview,
  PromptEvent,
} from "./permissions";
import type { SpeechModelStatus } from "./speechModel";
import type { HotkeyCheck, VoiceStatus } from "./voice";
import type {
  AccountBalance,
  AddProviderArgs,
  AppInfo,
  FolderTask,
  AppSettings,
  ChatEvent,
  ChatOptions,
  ChatOutcome,
  ChatRequest,
  Conversation,
  ConversationSummary,
  DeleteAllReport,
  DiscoveredProvider,
  ExportFormat,
  MessagePatch,
  ModelDetails,
  ModelInfo,
  NewMessage,
  ModelPlan,
  Project,
  ProjectInput,
  ProviderEntry,
  ProviderPreset,
  ProviderStatus,
  PullEvent,
  PullOutcome,
  McpServer,
  NewMcpServer,
  RateLimits,
  SearchHit,
  ResourceStatus,
  SettingsPatch,
  StoredImage,
  UsageReport,
  StoredMessage,
  UpdateProviderArgs,
  TaskLevel,
  UndoneFile,
} from "./types";

export const api = {
  appInfo: () => invoke<AppInfo>("app_info"),
  listProviders: () => invoke<ProviderEntry[]>("list_providers"),
  listProviderPresets: () => invoke<ProviderPreset[]>("list_provider_presets"),
  addProvider: (args: AddProviderArgs) => invoke<ProviderEntry>("add_provider", { ...args }),
  updateProvider: (args: UpdateProviderArgs) => invoke<ProviderEntry>("update_provider", { ...args }),
  /** An empty `apiKey` deletes the stored key. */
  setApiKey: (providerId: string, apiKey: string) =>
    invoke<ProviderEntry>("set_api_key", { providerId, apiKey }),
  removeProvider: (providerId: string) => invoke<null>("remove_provider", { providerId }),
  discoverLocalProviders: () => invoke<DiscoveredProvider[]>("discover_local_providers"),
  providerStatus: (providerId: string) => invoke<ProviderStatus>("provider_status", { providerId }),
  listModels: (providerId: string) => invoke<ModelInfo[]>("list_models", { providerId }),
  cancelChat: (requestId: string) => invoke<boolean>("cancel_chat", { requestId }),
  /** Tells the Sky Dot what the chat is doing (V6-3). */
  dotSetState: (state: DotState) => invoke<null>("dot_set_state", { state }),
  getSettings: () => invoke<AppSettings>("get_settings"),
  /** Returns the stored result. Rejects with `invalidSetting` / `settingFailed`; the old value stays. */
  updateSettings: (patch: SettingsPatch) => invoke<AppSettings>("update_settings", { patch }),
  resetSettings: () => invoke<AppSettings>("reset_settings"),
  modelDetails: (providerId: string, modelId: string) =>
    invoke<ModelDetails>("model_details", { providerId, modelId }),
  pullModel(
    requestId: string,
    providerId: string,
    model: string,
    onEvent: (event: PullEvent) => void,
  ): Promise<PullOutcome> {
    const channel = new Channel<PullEvent>();
    channel.onmessage = onEvent;
    return invoke<PullOutcome>("pull_model", { requestId, providerId, model, onEvent: channel });
  },
  cancelPull: (requestId: string) => invoke<boolean>("cancel_pull", { requestId }),
  /** ADR 0021: hardware, active budgets and the latest memory measurement. */
  resourceStatus: () => invoke<ResourceStatus>("resource_status"),
  /** Connected tool servers with their state and, while they run, their tools. */
  mcpServers: () => invoke<McpServer[]>("mcp_servers"),
  /** Saves a server without starting it. Resolves to its id. */
  mcpAdd: (server: NewMcpServer) => invoke<string>("mcp_add", { server }),
  /** Stops and deletes a server, its stored values and the permissions remembered for its tools. */
  mcpRemove: (id: string) => invoke<null>("mcp_remove", { id }),
  /** Asks in a system dialog, then starts the server. `false`: the user said no. May take a minute. */
  mcpStart: (id: string, german: boolean) => invoke<boolean>("mcp_start", { id, german }),
  mcpStop: (id: string) => invoke<null>("mcp_stop", { id }),
  /**
   * Hands a message to a running reply that uses tools; the model reads it after the current step.
   * True means it waits there, a `steered` event says that it was read. If the reply ends first, it was not.
   */
  steerChat: (requestId: string, id: string, text: string) => invoke<boolean>("steer_chat", { requestId, id, text }),
  /** Lets the user pick a task folder in the system dialog; null when they cancelled. Starts at "ask". */
  folderOpen: (providerId: string, model: string) => invoke<FolderTask | null>("folder_open", { providerId, model }),
  /** Sets the level of an open task, and that what it reads may go to this provider. */
  folderGrant: (id: string, level: TaskLevel, providerId: string, model: string) =>
    invoke<FolderTask>("folder_grant", { id, level, providerId, model }),
  /** Open task folders and earlier ones with changes to undo, newest first. */
  folderTasks: () => invoke<FolderTask[]>("folder_tasks"),
  /** Ends writing there. Its changes can still be undone. */
  folderClose: (id: string) => invoke<null>("folder_close", { id }),
  /** Undoes one file (`path` as in `changes`) or, without it, the whole task. */
  folderUndo: (id: string, path?: string) => invoke<UndoneFile[]>("folder_undo", { id, path: path ?? null }),
  /** Deletes the old content kept for undo. The files stay as they are. */
  folderForget: (id: string) => invoke<null>("folder_forget", { id }),
  /** Token counts for today, this week, this month and the last 30 days, and the monthly limits. */
  usageReport: () => invoke<UsageReport>("usage_report"),
  /** `null` removes the limit. A chat past the limit fails with `monthlyLimit`. */
  setUsageLimit: (providerId: string, monthlyTokens: number | null) =>
    invoke<null>("set_usage_limit", { providerId, monthlyTokens }),
  /** Deletes the counts and keeps the limits. */
  clearUsage: () => invoke<null>("clear_usage"),
  /** Rate limits from the service's latest answer; null when it named none yet. Sends nothing. */
  providerLimits: (providerId: string) => invoke<RateLimits | null>("provider_limits", { providerId }),
  /** Asks the service for the key's credit (one request); null when it has no such endpoint. */
  providerAccount: (providerId: string) =>
    invoke<AccountBalance[] | null>("provider_account", { providerId }),
  voiceStatus: () => invoke<VoiceStatus>("voice_status"),
  /** Click on the microphone: starts a recording, or ends the running one (text arrives as `voice.transcript`). */
  voiceToggle: () => invoke<null>("voice_toggle"),
  /** Throws the running recording away; no text is delivered. */
  voiceCancel: () => invoke<null>("voice_cancel"),
  /** Checks a push-to-talk key before saving it; suggests another one when it is taken. */
  voiceCheckHotkey: (accelerator: string) => invoke<HotkeyCheck>("voice_check_hotkey", { accelerator }),
  voiceModelStatus: () => invoke<SpeechModelStatus>("voice_model_status"),
  /** Starts the download (or checks an installed model); progress arrives as `voice.model`. */
  voiceModelInstall: () => invoke<null>("voice_model_install"),
  voiceModelCancel: () => invoke<boolean>("voice_model_cancel"),
  voiceModelRemove: () => invoke<null>("voice_model_remove"),
  memoryOverview: () => invoke<MemoryOverview>("memory_overview"),
  memoryConfigure: (patch: { enabled?: boolean; allowRemote?: boolean }) =>
    invoke<MemoryOverview>("memory_configure", { ...patch }),
  /** Newest first; with a query the best matches (then `offset` does not apply). */
  memoryList: (query: string, offset: number, limit: number) =>
    invoke<MemoryEntry[]>("memory_list", { query, offset, limit }),
  memoryAdd: (kind: MemoryKind, content: string, confirmSensitive: boolean) =>
    invoke<MemorySaveResult>("memory_add", { kind, content, confirmSensitive }),
  memoryUpdate: (id: string, patch: MemoryPatch) => invoke<MemorySaveResult>("memory_update", { id, patch }),
  memoryDelete: (id: string) => invoke<null>("memory_delete", { id }),
  memoryConflicts: () => invoke<MemoryConflict[]>("memory_conflicts"),
  memoryResolveConflict: (id: number, resolution: MemoryResolution) =>
    invoke<null>("memory_resolve_conflict", { id, resolution }),
  /** Deletes every memory and its backups. */
  memoryDeleteAll: () => invoke<MemoryDeleteAllReport>("memory_delete_all"),
  /** Opens the native save dialog. Resolves with the saved path, or null when the user cancelled. */
  memoryExport: () => invoke<string | null>("memory_export"),
  /** How a local model would run under the active profile; null when Sky cannot plan it. */
  modelPlan: (providerId: string, modelId: string) =>
    invoke<ModelPlan | null>("model_plan", { providerId, modelId }),
  /** Releases a model from the local server's memory; refused while it answers a chat. */
  unloadModel: (providerId: string, modelId: string) => invoke<null>("unload_model", { providerId, modelId }),
  deleteModel: (providerId: string, modelId: string) =>
    invoke<null>("delete_model", { providerId, modelId }),
  /**
   * ADR 0007: opens the native save dialog and writes `content`. Resolves with the saved path, or
   * null when the user cancelled.
   */
  saveTextFile: (suggestedName: string, content: string) =>
    invoke<string | null>("save_text_file", { suggestedName, content }),
  chat(
    requestId: string,
    providerId: string,
    request: ChatRequest,
    onEvent: (event: ChatEvent) => void,
    options: ChatOptions = { tools: false, tainted: false },
  ): Promise<ChatOutcome> {
    const channel = new Channel<ChatEvent>();
    channel.onmessage = onEvent;
    return invoke<ChatOutcome>("chat", { requestId, providerId, request, options, onEvent: channel });
  },

  // --- Chapter 07 part 3: stored conversations. Temporary chats never reach these commands. ---

  /**
   * Pinned first, then most recently updated. `before` is an `updatedAt` cursor; `beforeId` (the id
   * of the last chat of the previous page) breaks ties between chats with the same time.
   */
  listConversations: (limit?: number, before?: number, beforeId?: string) =>
    invoke<ConversationSummary[]>("list_conversations", {
      ...(limit !== undefined && { limit }),
      ...(before !== undefined && { before }),
      ...(before !== undefined && beforeId !== undefined && { beforeId }),
    }),
  createConversation: (providerId?: string, model?: string, systemPrompt?: string | null, projectId?: string) =>
    invoke<ConversationSummary>("create_conversation", {
      ...(providerId !== undefined && { providerId }),
      ...(model !== undefined && { model }),
      ...(systemPrompt !== undefined && { systemPrompt }),
      ...(projectId !== undefined && { projectId }),
    }),
  getConversation: (id: string) => invoke<Conversation>("get_conversation", { id }),
  /** The images of one stored message with their bytes (`getConversation` may leave them out). */
  getMessageImages: (messageId: string) => invoke<StoredImage[]>("get_message_images", { messageId }),
  /** Also makes the new message the conversation's active leaf. */
  appendMessage: (conversationId: string, message: NewMessage) =>
    invoke<StoredMessage>("append_message", { conversationId, message }),
  updateMessage: (id: string, patch: MessagePatch) => invoke<StoredMessage>("update_message", { id, patch }),
  setActiveLeaf: (conversationId: string, leafId: string) =>
    invoke<null>("set_active_leaf", { conversationId, leafId }),
  renameConversation: (id: string, title: string) =>
    invoke<ConversationSummary>("rename_conversation", { id, title }),
  /** Leaves a title the user set unchanged. */
  setAutoTitle: (id: string, title: string) => invoke<ConversationSummary>("set_auto_title", { id, title }),
  setPinned: (id: string, pinned: boolean) => invoke<ConversationSummary>("set_pinned", { id, pinned }),
  setContextSummary: (id: string, summary: unknown) => invoke<null>("set_context_summary", { id, summary }),
  updateConversationModel: (id: string, providerId: string, model: string) =>
    invoke<ConversationSummary>("update_conversation_model", { id, providerId, model }),
  deleteConversation: (id: string) => invoke<null>("delete_conversation", { id }),
  deleteAllConversations: () => invoke<DeleteAllReport>("delete_all_conversations"),
  searchConversations: (query: string, limit?: number) =>
    invoke<SearchHit[]>("search_conversations", { query, ...(limit !== undefined && { limit }) }),
  /** Opens the native save dialog. Resolves with the saved path, or null when the user cancelled. */
  exportConversation: (id: string, format: ExportFormat) =>
    invoke<string | null>("export_conversation", { id, format }),

  // --- Projects: named groups of chats. ---

  listProjects: () => invoke<Project[]>("list_projects"),
  createProject: (project: ProjectInput) => invoke<Project>("create_project", { project }),
  /** Replaces the name, the instructions and the folder. */
  updateProject: (id: string, project: ProjectInput) => invoke<Project>("update_project", { id, project }),
  /** The project's chats stay, outside of any project. */
  deleteProject: (id: string) => invoke<null>("delete_project", { id }),
  setConversationProject: (id: string, projectId: string | null) =>
    invoke<ConversationSummary>("set_conversation_project", { id, projectId }),
  /** Opens the native folder dialog. Resolves with null when the user cancelled. */
  pickProjectFolder: () => invoke<string | null>("pick_project_folder"),
};

export const errorMessage = formatError;

export function isTauri(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export const permissionsApi = {
  /** Subscribes this window to permission questions and emergency-stop changes. */
  watch(onEvent: (event: PromptEvent) => void): Promise<null> {
    const channel = new Channel<PromptEvent>();
    channel.onmessage = onEvent;
    return invoke<null>("watch_permission_prompts", { onEvent: channel });
  },
  overview: () => invoke<PermissionOverview>("permission_overview"),
  resolve: (promptId: number, choice: Choice) =>
    invoke<null>("resolve_permission_prompt", { promptId, choice }),
  set: (capability: Capability, scope: string, mode: Mode) =>
    invoke<PermissionOverview>("set_permission", { capability, scope, mode }),
  revoke: (capability: Capability, scope: string) =>
    invoke<PermissionOverview>("revoke_permission", { capability, scope }),
  /** Removes every allow; refusals and "always ask" stay. */
  revokeAll: () => invoke<PermissionOverview>("revoke_all_permissions"),
  reset: () => invoke<PermissionOverview>("reset_permissions"),
  audit: (limit?: number) => invoke<AuditEntry[]>("permission_audit", { limit }),
  clearAudit: () => invoke<null>("clear_permission_audit"),
  emergencyStop: () => invoke<PermissionOverview>("emergency_stop"),
  resume: () => invoke<PermissionOverview>("resume_permissions"),
};
