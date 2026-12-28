import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { api, errorMessage, isTauri } from "./lib/api";
import { holdsOutsideContent, isWriteTool, openStep, toolsOffered } from "./lib/tools";
import { dotState, ERROR_MS } from "./lib/dot";
import { lacksImageData, turnsLackingImages } from "./lib/lazyImages";
import { useWindowFocus } from "./hooks/useWindowFocus";
import { chatSystemPrompt, sortProjects } from "./lib/projects";
import { cancelWithRetry } from "./lib/cancel";
import { composeMessage, imageProblem, textProblem, withoutImages } from "./lib/attachments";
import {
  afterSummary,
  buildSummaryRequest,
  planCompression,
  signature,
  summaryApplies,
  summaryMaxTokens,
  summaryRequestFits,
  type Summary,
} from "./lib/compress";
import type { DraftFile, DraftImage } from "./lib/composer";
import { estimateMessages, planContext, systemMessagesFor, type ContextPlanOk } from "./lib/context";
import {
  historyEntries,
  sameItems,
  settledTurns,
  toHistory,
  withUserMessage,
  type Turn,
  type TurnAttachments,
  type TurnOrigin,
  type TurnProvider,
} from "./lib/conversation";
import { ipcErrorCode } from "./lib/errors";
import { onSkyEvent } from "./lib/events";
import { coalesceEvents, createFrameBatcher } from "./lib/frames";
import { HISTORY_PAGE, replaceSummary, storeWideError } from "./lib/history";
import { createPauseGate } from "./lib/pause";
import { createPersistence, type Runtime } from "./lib/chatPersistence";
import { summaryToStore } from "./lib/persist";
import { createSettle } from "./lib/settle";
import { memoryRoom } from "./lib/memory";
import {
  contextNotice,
  heldNotice,
  imagesOmittedNotice,
  providerConflictNotice,
  tooLongNotice,
  unsavedNotice,
} from "./lib/notices";
import {
  conversationMustClear,
  providerBadge,
  resolveModelId,
  resolveProviderId,
  resolveStartupProviderId,
  startupDefaultUsable,
  switchAllowed,
  switchNeedsConfirmation,
} from "./lib/providers";
import { endpointHost } from "./lib/providerForm";
import { focusRefreshMode } from "./lib/refresh";
import { createSelectionStore } from "./lib/selection";
import {
  adoptDecision,
  approvalKey,
  collectable,
  createStore,
  heldPromptShown,
  heldWith,
  initialSessions,
  memoryOnlySessions,
  newSession,
  sendConflict,
  sessionFor,
  sessionsReducer,
  streamingConversations,
  QUEUE_MAX,
  type Outgoing,
  type ProviderPoint,
  type QueuedMessage,
  type Session,
  type SessionPatch,
} from "./lib/sessions";
import { preferredModelFor, showWelcome } from "./lib/settings";
import { applyTheme, storeTheme } from "./lib/theme";
import {
  fallbackTitle,
  sanitiseTitle,
  TITLE_MAX_TOKENS,
  TITLE_TIMEOUT_MS,
  titleExchange,
  titleMessages,
} from "./lib/title";
import { activePath, deepestLatest, pathStructure, pathTurns, treeShape, type TreeAction } from "./lib/tree";
import type {
  AppInfo,
  AppSettings,
  ChatEvent,
  ChatOptions,
  ChatMessage,
  ConversationSummary,
  ExportFormat,
  ModelInfo,
  ModelRef,
  Project,
  ProjectInput,
  ProviderEntry,
  ProviderStatus,
  SettingsPatch,
} from "./lib/types";
import { useTaskFolder } from "./hooks/useTaskFolder";
import { canSteer, recipientOf } from "./lib/folders";
import { stopState } from "./lib/stopState";
import { usePull } from "./hooks/usePull";
import { useMediaQuery, WIDE_WINDOW } from "./hooks/useMediaQuery";
import { catalogs, I18nProvider, readStoredLanguage, resolveLanguage, storeLanguage, systemLanguages } from "./i18n";
import { TitleBar } from "./components/TitleBar";
import { MessageList } from "./components/MessageList";
import { Composer } from "./components/Composer";
import { TaskPanel, TaskSetup } from "./components/TaskPanel";
import { QueuedMessages } from "./components/QueuedMessages";
import { ComposerNotices, HeldBanner } from "./components/ComposerNotices";
import { EmptyState } from "./components/EmptyState";
import { HistoryPanel, type MemoryChat } from "./components/HistoryPanel";
import { UnavailableBanner } from "./components/UnavailableBanner";
import { PermissionGate } from "./components/PermissionGate";
import { SettingsPanel, type SettingsSection } from "./components/SettingsPanel";
import { Welcome } from "./components/Welcome";

const selection = createSelectionStore(typeof localStorage === "undefined" ? null : localStorage);

interface ProviderSnapshot {
  providers: ProviderEntry[];
  /** The provider the snapshot is about; null when no provider is configured. */
  providerId: string | null;
  status: ProviderStatus | null;
  /** Null when the provider is unavailable and models could not be listed. */
  models: ModelInfo[] | null;
  /** The saved default chat model was not used at startup (hosted, and gone or unreachable). */
  defaultRejected: boolean;
}

/**
 * Loads the provider list and the status and models of the selected provider only. At startup the
 * default chat model's provider (Settings) is used if it exists; otherwise the remembered provider
 * is restored only if it is local. A hosted default is kept only if that provider is available
 * and still lists the saved model; otherwise startup falls back to the local-only rule.
 * Afterwards the current provider is kept.
 */
async function loadProviderState(
  preferredId: string | null,
  startup: boolean,
  defaultChatModel: ModelRef | null,
): Promise<ProviderSnapshot> {
  const providers = await api.listProviders();
  const load = async (id: string) => {
    const status = await api.providerStatus(id);
    const models = status.state === "available" ? await api.listModels(id) : null;
    return { status, models };
  };
  if (!startup) {
    const providerId = resolveProviderId(providers, preferredId);
    if (!providerId) return { providers, providerId, status: null, models: null, defaultRejected: false };
    return { providers, providerId, ...(await load(providerId)), defaultRejected: false };
  }
  const remembered = selection.provider();
  let providerId = resolveStartupProviderId(providers, remembered, defaultChatModel);
  let defaultRejected = false;
  const target = providers.find((p) => p.id === providerId);
  if (defaultChatModel && target?.kind === "remote" && providerId === defaultChatModel.providerId) {
    const loaded = await load(providerId).catch(() => null);
    if (loaded && startupDefaultUsable(target, defaultChatModel, loaded.status, loaded.models)) {
      return { providers, providerId, ...loaded, defaultRejected };
    }
    defaultRejected = true;
    providerId = resolveStartupProviderId(providers, remembered, defaultChatModel, true);
  }
  if (!providerId) return { providers, providerId, status: null, models: null, defaultRejected };
  return { providers, providerId, ...(await load(providerId)), defaultRejected };
}


/** Where a request to `p` goes now (for the H1/H2 checks). */
function pointOf(p: ProviderEntry): ProviderPoint {
  return { id: p.id, kind: p.kind, host: endpointHost(p.endpoint) };
}

/** The fingerprint stored with a reply sent to `p`. */
function originOf(p: ProviderEntry): TurnOrigin {
  return { providerId: p.id, kind: p.kind, host: endpointHost(p.endpoint) };
}

function turnProvider(target: ProviderEntry): TurnProvider {
  const badge = providerBadge(target)?.label;
  return { name: target.name, remote: target.kind === "remote", ...(badge && { badge }) };
}

/** A sent message being edited: its text and attachments go back into the composer. */
interface EditState {
  turnId: string;
  text: string;
  files: DraftFile[];
  images: DraftImage[];
}

const storeUnavailable = (message: string) => `${message.trim().replace(/[.\s]+$/, "")}.`;

export default function App() {
  const [providers, setProviders] = useState<ProviderEntry[]>([]);
  // Empty until the first load picks one; a remembered remote provider is never restored.
  const [providerId, setProviderId] = useState<string>("");
  const [providersLoaded, setProvidersLoaded] = useState(false);
  const [status, setStatus] = useState<ProviderStatus | null>(null);
  const [models, setModels] = useState<ModelInfo[]>([]);
  const [model, setModelState] = useState<string>("");
  const [view, setView] = useState<"chat" | "settings">("chat");
  const [settings, setSettings] = useState<AppSettings | null>(null);
  // UI language (V6-2): the setting once loaded, before that the mirrored choice (no English flash).
  const [initialLanguage] = useState(() => readStoredLanguage(typeof localStorage === "undefined" ? null : localStorage) ?? "system");
  const languageSetting = settings?.language ?? initialLanguage;
  const lang = resolveLanguage(languageSetting, systemLanguages());
  /** Strings for this component (App renders the provider); children read them with `useT()`. */
  const t = catalogs[lang];
  /** The same strings for callbacks, so a language change does not recreate them. */
  const tRef = useRef(t);
  useLayoutEffect(() => {
    tRef.current = t;
    document.documentElement.lang = lang;
  }, [t, lang]);
  useEffect(() => {
    if (settings) storeLanguage(typeof localStorage === "undefined" ? null : localStorage, settings.language);
  }, [settings]);
  const [loadError, setLoadError] = useState<string | null>(() => (isTauri() ? null : t.chat.app.notInShell));
  const [info, setInfo] = useState<AppInfo | null>(null);
  const [settingsError, setSettingsError] = useState<string | null>(null);
  const [settingsSection, setSettingsSection] = useState<SettingsSection>("general");
  // Set once the welcome was dismissed or the first message was sent: it never comes back on "New chat".
  const [welcomeDismissed, setWelcomeDismissed] = useState(false);
  const [chatClearedNote, setChatClearedNote] = useState<string | null>(null);
  const [startupNote, setStartupNote] = useState<string | null>(null);
  // The sent user message being edited. The conversation is untouched until the edit is sent.
  const [edit, setEdit] = useState<EditState | null>(null);
  // A new value moves focus to the composer.
  const [focusNonce, setFocusNonce] = useState(0);
  // Unsaved system prompt text that Settings could not save (kept while Settings is closed).
  const [systemPromptDraft, setSystemPromptDraft] = useState<string | null>(null);
  // Chat history (chapter 07 part 3).
  const [historyOpen, setHistoryOpen] = useState(false);
  // Sky v6 layout: a wide window keeps the chat list docked as a side rail (collapsible); a narrow
  // one opens it as the modal slide-over (`historyOpen`).
  const wide = useMediaQuery(WIDE_WINDOW);
  const [railOpen, setRailOpen] = useState(true);
  const docked = wide && railOpen;
  const slideOver = historyOpen && !wide;
  const [conversations, setConversations] = useState<ConversationSummary[] | null>(null);
  const [listError, setListError] = useState<string | null>(null);
  const [projects, setProjects] = useState<Project[] | null>(null);
  const [projectsError, setProjectsError] = useState<string | null>(null);
  const projectsRef = useRef<Project[] | null>(null);
  useLayoutEffect(() => {
    projectsRef.current = projects;
  }, [projects]);
  // The store refuses writes as a whole: new chats are kept in memory only.
  const [storeError, setStoreError] = useState<string | null>(null);
  // H1/H2: providers (by id and host) the user allowed a stored chat to continue with, for this
  // app run only (never saved). The ref is read by callbacks, the state by rendering.
  const approvedRef = useRef(new Set<string>());
  const [approved, setApproved] = useState<ReadonlySet<string>>(() => new Set());
  // The session whose "Continue with X?" question was raised when it was shown.
  const [confirmFor, setConfirmFor] = useState<string | null>(null);
  // Counts manual provider and model picks: a chat that finishes loading after one does not
  // override it.
  const pickSeq = useRef(0);
  // Focus goes back to the history button once the panel is gone (its title bar is inert while open).
  const [historyFocusNonce, setHistoryFocusNonce] = useState(0);

  // Mirrors of state for async callbacks that must not close over stale values.
  const refreshSeq = useRef(0);
  const providerIdRef = useRef(providerId);
  const providersRef = useRef<ProviderEntry[]>([]);
  const modelsRef = useRef<ModelInfo[]>([]);
  const startedRef = useRef(false);
  const lastStatusAt = useRef(0);
  const modelRef = useRef(model);
  const settingsButton = useRef<HTMLButtonElement>(null);
  const historyButton = useRef<HTMLButtonElement>(null);
  const settingsRef = useRef<AppSettings | null>(null);
  // The first settings read has settled (success or failure); focus must not start a refresh earlier.
  const settingsReadyRef = useRef(false);
  // A refresh was skipped (or dropped) because a chat was running; run it when the chat ends.
  const pendingRefreshRef = useRef(false);
  const refreshingRef = useRef(false);

  // Open chats (several at once): each has its own turn tree, summary, notes and running request,
  // so a reply keeps streaming, and being saved, while another chat is shown.
  const [store] = useState(() => createStore(sessionsReducer, initialSessions(crypto.randomUUID())));
  const sessions = useSyncExternalStore(store.subscribe, store.get);
  const current = sessions.sessions[sessions.currentKey] as Session;
  const [persistence] = useState(() =>
    createPersistence({
      store,
      api,
      enabled: isTauri,
      onStoreReadOnly: (message) => {
        setStoreError(storeUnavailable(message));
      },
      onSummary: (summary) => {
        setConversations((list) =>
          list === null
            ? list
            : list.some((c) => c.id === summary.id)
              ? replaceSummary(list, summary)
              : [summary, ...list],
        );
      },
    }),
  );

  // The shown chat: its active branch, oldest first. The path and its sibling positions are worked
  // out again only when the tree's shape changes, not on every streamed token.
  const [structure, setStructure] = useState(() => pathStructure(current.tree));
  if (structure.shape !== treeShape(current.tree)) setStructure(pathStructure(current.tree));
  const turns = useMemo(() => pathTurns(current.tree, structure), [current.tree, structure]);
  const branches = structure.branches;
  const { active, summary, paused, contextNote, sendError } = current;
  // The edit only counts while its message is still part of the shown branch.
  const editing = edit && turns.some((t) => t.id === edit.turnId) ? edit : null;

  useLayoutEffect(() => {
    modelsRef.current = models;
  }, [models]);

  const sessionOf = useCallback((key: string) => store.get().sessions[key], [store]);
  const currentSession = useCallback(() => {
    const state = store.get();
    return state.sessions[state.currentKey] as Session;
  }, [store]);
  const patch = useCallback(
    (key: string, value: SessionPatch) => {
      store.dispatch({ type: "patch", key, patch: value });
    },
    [store],
  );
  const toolsEnabled = settings?.tools.enabled ?? false;
  const folders = useTaskFolder({ sessions, patch });
  /** The chat whose folder choice is open. */
  const [folderSetup, setFolderSetup] = useState<string | null>(null);
  const { refresh: refreshTasks, isOpen: taskOpen, forgetAll: forgetTasks } = folders;
  // The emergency stop closes task folders, and revoking permissions (Settings) takes their level.
  const stopped = useSyncExternalStore(stopState.subscribe, stopState.get);
  const settingsShown = view === "settings";
  const replying = active !== null;
  useEffect(() => {
    void refreshTasks();
  }, [refreshTasks, stopped, settingsShown, replying]);
  const treeAction = useCallback(
    (key: string, action: TreeAction) => {
      store.dispatch({ type: "tree", key, action });
    },
    [store],
  );

  /** Sets the model and remembers it for the provider it belongs to. */
  const commitModel = useCallback((providerForModel: string, next: string) => {
    modelRef.current = next;
    setModelState(next);
    if (providerForModel) selection.setModel(providerForModel, next);
  }, []);

  /**
   * Shows the chat `key`. The chat that is left keeps running if it is replying; an idle temporary
   * chat is discarded, and stored chats nobody looks at are forgotten (read again when opened).
   */
  const showSession = useCallback(
    (key: string) => {
      const left = currentSession();
      if (left.key === key) return;
      store.dispatch({ type: "select", key });
      if (left.temporary && left.active === null) {
        store.dispatch({ type: "remove", key: left.key });
        persistence.forget(left.key);
      }
      for (const gone of collectable(store.get())) {
        store.dispatch({ type: "remove", key: gone });
        persistence.forget(gone);
      }
      setEdit(null);
      setFocusNonce((n) => n + 1);
    },
    [store, persistence, currentSession],
  );

  /** Shows a new, empty chat (an empty one of the same kind that is shown already is reused). */
  const startChat = useCallback(
    (temporary: boolean, projectId: string | null = null) => {
      const shown = currentSession();
      const blank =
        shown.tree.turns.length === 0 && shown.conversationId === null && !shown.loading && shown.loadError === null;
      if (blank && shown.temporary === temporary && shown.active === null) {
        patch(shown.key, { contextNote: null, sendError: null, projectId });
        setEdit(null);
        setFocusNonce((n) => n + 1);
        return;
      }
      const key = crypto.randomUUID();
      store.dispatch({ type: "add", session: { ...newSession(key, temporary), projectId }, select: false });
      showSession(key);
    },
    [store, patch, currentSession, showSession],
  );

  const refresh = useCallback((): Promise<void> => {
    if (!isTauri()) return Promise.resolve();
    // Never reshuffle models or status under a running request of the shown chat; catch up when
    // it ends. (Replies in other chats carry their provider and model with them.)
    if (currentSession().active) {
      pendingRefreshRef.current = true;
      return Promise.resolve();
    }
    const seq = ++refreshSeq.current;
    refreshingRef.current = true;
    const stale = () => seq !== refreshSeq.current;
    return loadProviderState(providerIdRef.current, !startedRef.current, settingsRef.current?.defaultChatModel ?? null)
      .then((snapshot) => {
        if (stale()) return;
        startedRef.current = true;
        // A provider with earlier messages that now sends to another host (an edit made it remote,
        // or moved it): the history must not follow it there, so a new chat is started.
        const selectedNow = providerIdRef.current;
        const after = snapshot.providers.find((p) => p.id === selectedNow);
        if (
          conversationMustClear(
            activePath(currentSession().tree).length,
            providersRef.current.find((p) => p.id === selectedNow),
            after,
          )
        ) {
          startChat(currentSession().temporary);
          setChatClearedNote(tRef.current.chat.app.providerMoved(after?.name ?? null, (after && endpointHost(after.endpoint)) ?? null));
        }
        if (snapshot.defaultRejected) {
          setStartupNote(tRef.current.chat.app.defaultModelUnavailable);
        }
        providersRef.current = snapshot.providers;
        setProviders(snapshot.providers);
        setProvidersLoaded(true);
        setLoadError(null);
        const id = snapshot.providerId;
        if (id === null) {
          // No (local) provider to select: show the empty state instead of guessing one.
          providerIdRef.current = "";
          setProviderId("");
          setStatus(null);
          setModels([]);
          commitModel("", "");
          return;
        }
        // The selected provider only changes here if it no longer exists (the user removed it).
        const providerChanged = id !== providerIdRef.current;
        if (providerChanged) {
          providerIdRef.current = id;
          setProviderId(id);
          selection.setProvider(id);
          setModels([]);
          // A default model from Settings wins over the remembered one once the models are known.
          const preferred = preferredModelFor(settingsRef.current, id);
          commitModel("", preferred ? "" : (selection.model(id) ?? ""));
        }
        setStatus(snapshot.status);
        lastStatusAt.current = Date.now();
        if (snapshot.models) {
          const list = snapshot.models;
          setModels(list);
          // Keep the user's choice unless that model no longer exists.
          commitModel(
            id,
            resolveModelId(list, modelRef.current, selection.model(id), preferredModelFor(settingsRef.current, id)),
          );
        }
      })
      .catch((err: unknown) => {
        // Transient failure: keep what we know and surface the error.
        if (!stale()) setLoadError(errorMessage(err));
      })
      .finally(() => {
        if (!stale()) refreshingRef.current = false;
      });
  }, [commitModel, currentSession, startChat]);

  /** Status only: what a remote provider gets on window focus (no model listing). */
  const refreshStatus = useCallback(() => {
    const id = providerIdRef.current;
    if (!isTauri() || currentSession().active || !id) return;
    lastStatusAt.current = Date.now();
    const seq = ++refreshSeq.current;
    api
      .providerStatus(id)
      .then((next) => {
        if (seq !== refreshSeq.current || providerIdRef.current !== id) return;
        setStatus(next);
        setLoadError(null);
        // It came back and we have no models yet: now a full load is warranted.
        if (next.state === "available" && modelsRef.current.length === 0) void refresh();
      })
      .catch((err: unknown) => {
        if (seq === refreshSeq.current) setLoadError(errorMessage(err));
      });
  }, [refresh, currentSession]);

  /** Makes `id` the selected provider (and `preferredModel` its model once listed, if it is). */
  const applyProvider = useCallback(
    (id: string, preferredModel: string | null = null) => {
      providerIdRef.current = id;
      selection.setProvider(id);
      setProviderId(id);
      setStatus(null);
      setModels([]);
      setLoadError(null);
      if (preferredModel) selection.setModel(id, preferredModel);
      commitModel("", selection.model(id) ?? "");
      lastStatusAt.current = 0;
      void refresh();
    },
    [commitModel, refresh],
  );

  /** Cancels the chat's running title request (M3); its fallback title is saved instead. */
  const cancelTitle = useCallback((rt: Runtime | undefined) => {
    const id = rt?.titleRequestId ?? null;
    if (!rt || id === null) return;
    rt.titleRequestId = null;
    void api.cancelChat(id).catch(() => undefined);
  }, []);

  /**
   * V6-8: a remote provider is selected only after it answered a status check with its saved key.
   * Otherwise the selection stays and the reason is shown; nothing is sent anywhere. Resolves false
   * when another pick happened meanwhile.
   */
  const authorizeSwitch = useCallback(
    async (target: ProviderEntry): Promise<boolean> => {
      if (target.kind !== "remote") return true;
      const seq = pickSeq.current;
      let status: ProviderStatus | null = null;
      let failure: string | null = null;
      try {
        status = await api.providerStatus(target.id);
      } catch (err) {
        failure = errorMessage(err);
      }
      if (seq !== pickSeq.current) return false;
      if (switchAllowed(target, status)) return true;
      const strings = tRef.current.chat.app;
      const reason = failure ?? (status?.state === "unavailable" ? status.reason : strings.noAnswer);
      patch(currentSession().key, { sendError: strings.switchRefused(target.name, reason) });
      return false;
    },
    [currentSession, patch],
  );

  const selectProvider = useCallback(
    async (id: string, clearConversation = false) => {
      if (currentSession().active || id === providerIdRef.current) return;
      pickSeq.current++;
      const candidate = providersRef.current.find((p) => p.id === id);
      if (!candidate || !(await authorizeSwitch(candidate))) return;
      // The check may have taken a moment: take the state as it is now.
      const shown = currentSession();
      if (shown.active || id === providerIdRef.current) return;
      const known = providersRef.current;
      const target = known.find((p) => p.id === id);
      if (!target) return;
      // Earlier messages must not reach another kind of provider: the switch starts a new chat
      // (the earlier one stays in the history). Same rule as the picker's confirmation.
      const selected = known.find((p) => p.id === providerIdRef.current);
      if (switchNeedsConfirmation(activePath(shown.tree).length, selected?.kind, target.kind)) {
        if (!clearConversation) return;
        startChat(shown.temporary);
      }
      // Notes about the previous request do not describe this provider; neither does its title.
      const now = currentSession();
      patch(now.key, { contextNote: null, sendError: null });
      cancelTitle(persistence.existing(now.key));
      setConfirmFor(null);
      applyProvider(id);
    },
    [applyProvider, authorizeSwitch, currentSession, patch, startChat, cancelTitle, persistence],
  );

  const selectModel = useCallback(
    (id: string) => {
      pickSeq.current++;
      if (id !== modelRef.current) patch(currentSession().key, { contextNote: null, sendError: null });
      commitModel(providerIdRef.current, id);
    },
    [commitModel, currentSession, patch],
  );

  /**
   * After a chat is shown: use the provider and model it was held with when that is safe (H1). A
   * local provider at the host the chat was held with is selected; a remote one only when the user
   * approved it in this app run, or when it is selected already and may receive the chat. In every
   * other case the selection stays and the chat asks "Continue with X?" above the composer. The
   * picker's confirmation rules apply to changes the user makes afterwards.
   */
  const adoptChatModel = useCallback(
    (session: Session | undefined) => {
      if (!session || session.active || session.loading || session.loadError !== null) return;
      const path = activePath(session.tree);
      const held = heldWith(path, session.providerId);
      const id = held?.providerId ?? session.providerId;
      const target = id === null ? undefined : providersRef.current.find((p) => p.id === id);
      const decision = adoptDecision({
        turnCount: path.length,
        held,
        target: target && pointOf(target),
        selectedId: providerIdRef.current,
        approved: approvedRef.current,
      });
      setConfirmFor(decision === "confirm" ? session.key : null);
      if (decision !== "adopt" || !target) return;
      if (target.id !== providerIdRef.current) {
        applyProvider(target.id, session.model);
      } else if (session.model && session.model !== modelRef.current && modelsRef.current.some((m) => m.id === session.model)) {
        commitModel(target.id, session.model);
      }
    },
    [applyProvider, commitModel],
  );

  /**
   * "Continue with X": the user approves sending the shown chat to the provider it was held with,
   * at the host it has now (for this app run only), and that provider is selected.
   */
  const continueHeld = useCallback(async () => {
    const shown = currentSession();
    if (shown.active) return;
    const held = heldWith(activePath(shown.tree), shown.providerId);
    const target = held ? providersRef.current.find((p) => p.id === held.providerId) : undefined;
    if (!target) return;
    if (target.id !== providerIdRef.current) {
      pickSeq.current++;
      if (!(await authorizeSwitch(target))) return;
    }
    const session = currentSession();
    if (session.key !== shown.key || session.active) return;
    approvedRef.current.add(approvalKey(pointOf(target)));
    setApproved(new Set(approvedRef.current));
    setConfirmFor(null);
    patch(session.key, { sendError: null });
    if (target.id !== providerIdRef.current) {
      cancelTitle(persistence.existing(session.key));
      applyProvider(target.id, session.model);
    } else if (session.model && session.model !== modelRef.current && modelsRef.current.some((m) => m.id === session.model)) {
      commitModel(target.id, session.model);
    }
    setFocusNonce((n) => n + 1);
  }, [currentSession, patch, applyProvider, authorizeSwitch, commitModel, cancelTitle, persistence]);

  useEffect(() => {
    // Settings come first: the default chat model decides which provider is selected at startup.
    const settingsLoaded = isTauri()
      ? api
          .getSettings()
          .then((loaded) => {
            settingsRef.current = loaded;
            setSettings(loaded);
            setSettingsError(null);
          })
          .catch((err: unknown) => {
            setSettingsError(errorMessage(err));
          })
      : Promise.resolve();
    void settingsLoaded.then(() => {
      settingsReadyRef.current = true;
      return refresh();
    });
    const onFocus = () => {
      // Before the settings are read the startup rules (default model) cannot be applied yet.
      if (!settingsReadyRef.current) return;
      const kind = providersRef.current.find((p) => p.id === providerIdRef.current)?.kind;
      const mode = focusRefreshMode(kind, lastStatusAt.current, Date.now());
      if (mode === "full") void refresh();
      else if (mode === "status") refreshStatus();
    };
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, [refresh, refreshStatus]);

  useEffect(() => {
    if (!isTauri()) return;
    let cancelled = false;
    api
      .appInfo()
      .then((next) => {
        if (!cancelled) setInfo(next);
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, []);

  /**
   * Reads the saved chats. A read-only or failing store means it cannot be used: chats are then kept
   * in memory only (with a notice) until a later read succeeds, which writes them from memory. Any
   * other failure is shown in the history panel only (M1).
   */
  const loadConversations = useCallback(() => {
    if (!isTauri()) return;
    api
      .listConversations(HISTORY_PAGE)
      .then((list) => {
        setConversations(list);
        setListError(null);
        setStoreError(persistence.storeUnavailable(null));
      })
      .catch((err: unknown) => {
        const message = errorMessage(err);
        setListError(message);
        if (storeWideError(err)) setStoreError(persistence.storeUnavailable(storeUnavailable(message)));
      });
    api
      .listProjects()
      .then((list) => {
        setProjects(sortProjects(list));
        setProjectsError(null);
      })
      .catch((err: unknown) => {
        setProjectsError(errorMessage(err));
      });
  }, [persistence]);

  useEffect(() => {
    loadConversations();
  }, [loadConversations]);

  const reloadInfo = useCallback(() => {
    if (!isTauri()) return;
    api
      .appInfo()
      .then(setInfo)
      .catch(() => undefined);
  }, []);

  // ADR 0021: local models report the context window Sky will request, which follows the
  // resource profile and the detected hardware. Read the list again when either changes.
  useEffect(() => {
    if (!isTauri()) return;
    return onSkyEvent("resources.limitsChanged", () => void refresh());
  }, [refresh]);

  /** Saves a settings patch. Resolves with the stored result; rejects with the backend error. */
  const saveSettings = useCallback(
    async (patchValue: SettingsPatch): Promise<AppSettings> => {
      const stored = await api.updateSettings(patchValue);
      settingsRef.current = stored;
      setSettings(stored);
      setSettingsError(null);
      if (patchValue.hotkey !== undefined) reloadInfo();
      return stored;
    },
    [reloadInfo],
  );

  const resetSettings = useCallback(async (): Promise<AppSettings> => {
    const stored = await api.resetSettings();
    settingsRef.current = stored;
    setSettings(stored);
    setSettingsError(null);
    reloadInfo();
    return stored;
  }, [reloadInfo]);

  // Applies and mirrors the stored theme (load, save and reset all go through `settings`). Before
  // the settings are read, main.tsx has already applied the mirrored one: do not override it.
  const loadedTheme = settings?.theme ?? null;
  useLayoutEffect(() => {
    if (loadedTheme === null) return;
    applyTheme(document.documentElement, loadedTheme);
    storeTheme(typeof localStorage === "undefined" ? null : localStorage, loadedTheme);
  }, [loadedTheme]);

  // A finished pull changed the installed models: re-read providers and models.
  const pull = usePull(() => {
    void refresh();
  });

  const openSettings = useCallback((section: SettingsSection) => {
    setHistoryOpen(false);
    setSettingsSection(section);
    setView("settings");
  }, []);

  const openUsage = useCallback(() => openSettings("usage"), [openSettings]);

  const hide = useCallback(() => {
    if (isTauri()) void getCurrentWindow().hide();
  }, []);

  const closeSettings = useCallback(() => {
    setView("chat");
    // Settings are an overlay over the chat: the composer takes the keyboard back when usable.
    setFocusNonce((n) => n + 1);
  }, []);

  const cancelEdit = useCallback(() => {
    setEdit(null);
    setFocusNonce((n) => n + 1);
  }, []);

  /** Closes the history panel; focus goes back to its button once the title bar is usable again. */
  const closeHistory = useCallback(() => {
    setHistoryOpen(false);
    setHistoryFocusNonce((n) => n + 1);
  }, []);

  // Runs before the composer's own focus effect, so a chosen chat that can be written in still
  // gets the keyboard (see `focusNonce`).
  useLayoutEffect(() => {
    if (historyFocusNonce > 0) historyButton.current?.focus();
  }, [historyFocusNonce]);

  const toggleHistory = useCallback(() => {
    if (wide) {
      // Only the collapsed rail has a Chats button in the title bar: it docks the rail again.
      loadConversations();
      setRailOpen(true);
      return;
    }
    if (historyOpen) {
      closeHistory();
      return;
    }
    loadConversations();
    setHistoryOpen(true);
  }, [wide, historyOpen, closeHistory, loadConversations]);

  /** Collapses the docked rail; focus moves to the Chats button that takes its place. */
  const collapseRail = useCallback(() => {
    setRailOpen(false);
    setHistoryFocusNonce((n) => n + 1);
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      // Escape also dismisses IME candidate lists and is handled by open widgets first.
      // keyCode 229 is how WebKit reports keys handled by an IME.
      // eslint-disable-next-line @typescript-eslint/no-deprecated -- only signal available there
      if (e.key !== "Escape" || e.defaultPrevented || e.isComposing || e.keyCode === 229) return;
      e.preventDefault();
      // Settings and the history are views of this window: Esc leaves them before it hides it.
      if (view === "settings") closeSettings();
      else if (slideOver) closeHistory();
      else if (editing) cancelEdit();
      else hide();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [hide, view, closeSettings, editing, cancelEdit, slideOver, closeHistory]);

  /**
   * Asks the chat's provider for a short title after its first completed reply (in the background;
   * nothing waits for it), from the first completed exchange of the shown branch. Falls back to the
   * first line of the first question. The title is saved through the chat's own queue, also after
   * the chat was left (H3); a new message, a delete or a provider change cancels the request (M3).
   */
  const autoTitle = useCallback(
    (key: string, targetId: string, chatModel: string) => {
      const session = sessionOf(key);
      const rt = persistence.runtime(key);
      if (!session || session.temporary || session.titleSource !== "none" || rt.titleStarted || rt.failed) return;
      if (persistence.storeError() !== null) return;
      const path = activePath(session.tree);
      const exchange = titleExchange(path);
      if (!exchange) return;
      rt.titleStarted = true;
      const fallback = fallbackTitle(path.find((turn) => turn.role === "user"), tRef.current.history);
      const requestId = crypto.randomUUID();
      rt.titleRequestId = requestId;
      let text = "";
      const timer = setTimeout(() => {
        void api.cancelChat(requestId).catch(() => undefined);
      }, TITLE_TIMEOUT_MS);
      void api
        .chat(
          requestId,
          targetId,
          {
            model: chatModel,
            messages: titleMessages(exchange.question, exchange.reply),
            maxTokens: TITLE_MAX_TOKENS,
            think: false,
          },
          (event) => {
            if (event.type === "delta") text += event.content;
          },
        )
        .then(
          (outcome) => (outcome === "completed" ? sanitiseTitle(text) : ""),
          () => "",
        )
        .then((title) => {
          clearTimeout(timer);
          if (rt.titleRequestId === requestId) rt.titleRequestId = null;
          void persistence.saveAutoTitle(rt, title === "" ? fallback : title);
        });
    },
    [persistence, sessionOf],
  );

  /**
   * Starts a reply in the chat `key`: plans what fits into the model's context, applies `begin`
   * (which adds the assistant turn) and streams the answer. Returns false, with nothing changed, if
   * the request cannot be made. `history` ends with the user message to answer; `turnIds[i]` is
   * the last turn that history message `i` was built from.
   *
   * With automatic compression (ADR 0007) the model is first asked, under its own request id, to
   * summarise the oldest messages; if that fails the oldest messages are left out instead.
   *
   * Everything here is keyed by the chat, never by "the shown chat": the reply keeps streaming and
   * being saved when the user switches to another chat.
   */
  const sendQueuedRef = useRef<(key: string, byUser: boolean) => boolean>(() => false);
  const run = useCallback(
    (
      key: string,
      target: ProviderEntry,
      history: ChatMessage[],
      turnIds: readonly string[],
      begin: Extract<TreeAction, { type: "send" | "regenerate" }>,
    ): boolean => {
      const chatModel = model;
      const ui = tRef.current.chat;
      const assistantId = begin.assistantId;
      const capabilities = modelsRef.current.find((m) => m.id === chatModel)?.capabilities;
      const contextWindow = capabilities?.contextWindow ?? null;
      const maxOutputTokens = capabilities?.maxOutputTokens ?? null;
      const existing = sessionOf(key)?.summary ?? null;
      const withTools = toolsOffered(
        settingsRef.current?.tools.enabled ?? false,
        capabilities?.toolCalling ?? null,
        sessionOf(key)?.tools ?? null,
      );
      const projectId = sessionOf(key)?.projectId ?? null;
      const project = projectsRef.current?.find((p) => p.id === projectId) ?? null;
      // Never answer without the instructions the user set for this chat.
      if (projectId !== null && project === null) {
        patch(key, { sendError: tRef.current.projects.notLoaded });
        loadConversations();
        return false;
      }
      const system = chatSystemPrompt(settingsRef.current?.systemPrompt ?? "", project, withTools);
      const compression = planCompression({
        enabled: settingsRef.current?.autoCompress ?? true,
        system,
        history,
        existing,
        contextWindow,
        maxOutputTokens,
      });
      /** The context plan for a given summary (or none), plus images, as one verdict. */
      const planWith = (
        applied: Summary | null,
      ): { ok: true; plan: ContextPlanOk; omitted: number } | { ok: false; error: string } => {
        const plan = planContext({
          system,
          ...(applied && { summary: applied.text }),
          messages: applied ? history.slice(applied.covered) : history,
          contextWindow,
          maxOutputTokens,
        });
        if (!plan.ok) return { ok: false, error: tooLongNotice(plan, ui.notices) };
        // A model without vision gets earlier images as a marker instead (the composer already
        // refuses new images for it). Applied to what is sent only, so a stored summary stays valid.
        const sent = capabilities?.vision === false ? withoutImages(plan.messages) : { messages: plan.messages, omitted: 0 };
        const problem = textProblem(sent.messages, ui.attachments) ?? imageProblem(sent.messages, ui.attachments);
        return problem
          ? { ok: false, error: problem }
          : { ok: true, plan: { ...plan, messages: sent.messages }, omitted: sent.omitted };
      };
      const wanted =
        compression.action === "summarise"
          ? {
              plan: compression,
              request: buildSummaryRequest(compression.older, compression.previous?.text ?? null),
            }
          : null;
      // A summary request that would not fit the model itself is not made.
      const job = wanted && summaryRequestFits(wanted.request, contextWindow, maxOutputTokens) ? wanted : null;
      const stored = compression.action === "none" ? compression.summary : compression.previous;
      const first = planWith(stored);
      // Without compression the request must be possible right now.
      if (job === null && !first.ok) {
        patch(key, { sendError: first.error });
        return false;
      }
      // Whatever is left out or summarised, the newest message is sent as it is: refuse it now
      // (keeping the draft) if its text alone is over the backend's limit.
      const newest = history[history.length - 1];
      const tooBig = textProblem([...systemMessagesFor(system), ...(newest ? [newest] : [])], ui.attachments);
      if (tooBig) {
        patch(key, { sendError: tooBig });
        return false;
      }

      refreshSeq.current++; // a refresh still in flight must not touch state now
      if (refreshingRef.current) {
        refreshingRef.current = false;
        pendingRefreshRef.current = true; // its result is dropped: redo it when the chat ends
      }
      setWelcomeDismissed(true);
      setChatClearedNote(null);
      setStartupNote(null);
      const rt = persistence.runtime(key);
      rt.stopRequested = false;
      // The title request of this chat would compete with the new request (M3).
      cancelTitle(rt);
      patch(key, { sendError: null, contextNote: null });
      persistence.bindModel(key, target.id, chatModel);
      treeAction(key, begin);
      // Saved in the background, in order: the question (unless regenerating), then the reply.
      const turnsNow = sessionOf(key)?.tree.turns ?? [];
      const reply = turnsNow.find((t) => t.id === assistantId);
      const question = begin.type === "send" ? turnsNow.find((t) => t.id === begin.userId) : undefined;
      if (reply) {
        void persistence.appendExchange(key, question ?? null, reply, target.id, chatModel, system.trim() === "" ? null : system);
      }
      const writer = persistence.streamWriter(key, assistantId);

      /** What to do when the request is over, however it ended (the turn is closed already). */
      const finishRequest = (failed: boolean) => {
        const waiting = (sessionOf(key)?.queue.length ?? 0) > 0;
        const ending = sessionOf(key)?.tree.turns.find((t) => t.id === assistantId)?.status;
        void writer.finish();
        patch(key, { active: null, paused: false });
        rt.gate = null;
        // A failed request is the best hint that the provider changed; re-check it. Changes made
        // while it ran (a download, a delete, an edited provider) are picked up now too.
        const pending = pendingRefreshRef.current;
        pendingRefreshRef.current = false;
        if (failed || pending) void refresh();
        // The next queued message goes out only after a complete reply; the title can wait for it.
        // What the reply did not take any more is an ordinary waiting message again.
        const queue = sessionOf(key)?.queue ?? [];
        if (queue.some((q) => q.steering)) patch(key, { queue: queue.map((q) => ({ ...q, steering: false })) });
        if (waiting && ending === "done" && sendQueuedRef.current(key, false)) return;
        if (waiting && ending !== "done") {
          patch(key, { queueHeld: ending === "cancelled" ? "stopped" : "failed" });
        }
        if (!failed) autoTitle(key, target.id, chatModel);
      };

      /** Streams the answer for an accepted plan. */
      const stream = (plan: ContextPlanOk, applied: Summary | null, note: string | null, omitted: number) => {
        const requestId = crypto.randomUUID();
        // A summary that does not apply to this branch stays stored for the branch it was made for (M5).
        const changed = summaryToStore(sessionOf(key)?.summary ?? null, applied);
        if (changed) void persistence.saveSummary(key, changed);
        const notes = [
          note ?? (plan.dropped > 0 ? contextNotice(plan.dropped, ui.notices) : null),
          omitted > 0 ? imagesOmittedNotice(omitted, ui.notices) : null,
        ].filter((n): n is string => n !== null);
        patch(key, {
          ...(changed && { summary: changed }),
          contextNote: notes.length > 0 ? notes.join(". ") : null,
          active: { requestId, assistantId, phase: "streaming", steerable: withTools },
        });
        // Display pause: held batches are delivered, in order, on resume or when the request ends.
        const gate = createPauseGate<ChatEvent>((events) => {
          for (const event of coalesceEvents(events)) treeAction(key, { type: "event", id: assistantId, event });
          writer.push();
        });
        rt.gate = gate;
        // At most one render per animation frame, however fast tokens arrive.
        // (a timer inside the batcher covers hidden windows, where frames may never run).
        const batcher = createFrameBatcher<ChatEvent>({
          onFlush: (events) => {
            gate.push(events);
          },
          schedule: (cb) => requestAnimationFrame(cb),
          cancel: (handle) => cancelAnimationFrame(handle),
        });
        // The command result can arrive before the last events: the turn is closed once `done`
        // was seen or a short grace period passed, so late deltas are still applied.
        const settle = createSettle();
        const onEvent = (event: ChatEvent) => {
          if (event.type === "done") settle.markDone();
          // The model has read it: it is part of this reply now and must not be sent again.
          if (event.type === "steered") {
            patch(key, { queue: (sessionOf(key)?.queue ?? []).filter((q) => q.id !== event.id) });
          }
          if (event.type === "toolStep" && event.status === "done" && isWriteTool(event.tool)) void refreshTasks();
          batcher.push(event);
        };
        let failed = false;
        const branch = sessionOf(key);
        const options: ChatOptions = {
          tools: withTools,
          ...(withTools && branch?.task && taskOpen(branch.task.id) && { folder: branch.task.id }),
          tainted: branch ? holdsOutsideContent(activePath(branch.tree)) : true,
          // Temporary chats never use memory; the backend decides whether it is on.
          ...(branch?.temporary === false && { memoryTokens: memoryRoom(plan) }),
        };
        api
          .chat(
            requestId,
            target.id,
            {
              model: chatModel,
              messages: plan.messages,
              // Reasoning is requested only from models that report it (never guessed).
              ...(capabilities?.reasoning === true && { think: true }),
            },
            onEvent,
            options,
          )
          .then(async (outcome) => {
            await settle.wait();
            batcher.flush();
            gate.resume();
            treeAction(
              key,
              outcome === "cancelled" ? { type: "cancelled", id: assistantId } : { type: "finish", id: assistantId },
            );
            // A first successful reply ends the first run for good (best effort: the local
            // dismissal above already keeps the welcome away if saving fails).
            if (outcome === "completed" && settingsRef.current && !settingsRef.current.firstRunCompleted) {
              void saveSettings({ firstRunCompleted: true }).catch(() => undefined);
            }
          })
          .catch((err: unknown) => {
            failed = true;
            batcher.flush();
            gate.resume();
            const code = ipcErrorCode(err);
            treeAction(key, {
              type: "failed",
              id: assistantId,
              error: errorMessage(err),
              ...(code && code !== "notFound" && code !== "storeReadOnly" && code !== "serverFailed" && { code }),
            });
          })
          .finally(() => {
            finishRequest(failed);
          });
      };

      if (job === null) {
        if (first.ok) stream(first.plan, stored, null, first.omitted);
        return true;
      }

      // Summarise first. Stop cancels this request like any other; nothing else is sent then.
      const summaryId = crypto.randomUUID();
      patch(key, { active: { requestId: summaryId, assistantId, phase: "summarising" } });
      let text = "";
      /** Falls back to leaving the oldest messages out (part 1 behaviour). */
      const fallback = (reason: string) => {
        const plan = planWith(stored);
        if (!plan.ok) {
          treeAction(key, { type: "failed", id: assistantId, error: plan.error });
          finishRequest(false);
          return;
        }
        const outcome =
          plan.plan.dropped > 0
            ? `${contextNotice(plan.plan.dropped, ui.notices)}.`
            : ui.app.sentWithoutSummary;
        stream(plan.plan, stored, `${reason} ${outcome}`, plan.omitted);
      };
      const stopped = () => {
        treeAction(key, { type: "cancelled", id: assistantId });
        finishRequest(false);
      };
      api
        .chat(
          summaryId,
          target.id,
          { model: chatModel, messages: job.request, maxTokens: summaryMaxTokens(maxOutputTokens), think: false },
          (event) => {
            if (event.type === "delta") text += event.content;
            // Values removed from the summary request are reported on the reply it serves.
            else if (event.type === "redacted") treeAction(key, { type: "event", id: assistantId, event });
          },
        )
        // Two handlers rather than then/catch: a failure while streaming the answer must not be
        // mistaken for a failed summary.
        .then(
          (outcome) => {
            const step = afterSummary(outcome, rt.stopRequested, text);
            if (step.kind === "stop") {
              stopped();
              return;
            }
            if (step.kind === "empty") {
              fallback(ui.app.summaryEmpty);
              return;
            }
            const next: Summary = {
              text: step.text,
              covered: job.plan.covered,
              signature: signature(history.slice(0, job.plan.covered)),
              afterTurnId: turnIds[job.plan.covered - 1] ?? null,
            };
            const plan = planWith(next);
            if (plan.ok) stream(plan.plan, next, null, plan.omitted);
            else fallback(ui.app.summaryTooBig);
          },
          (err: unknown) => {
            if (rt.stopRequested) stopped();
            else fallback(ui.app.summaryFailed(errorMessage(err)));
          },
        );
      return true;
    },
    [model, refresh, saveSettings, persistence, patch, sessionOf, treeAction, autoTitle, cancelTitle, loadConversations, refreshTasks, taskOpen],
  );

  /**
   * The provider to answer in the shown chat, or null (with the reason on the chat) when its
   * earlier messages must not go there (H1/H2): a remote provider gets them only when the branch
   * was held with that provider at that host, or the user approved it in this app run. The stored
   * fingerprint is compared, never the provider's current kind.
   */
  const targetFor = useCallback(
    (session: Session, path: readonly Turn[]): ProviderEntry | null => {
      const target = providers.find((p) => p.id === providerIdRef.current);
      if (!target) return null;
      const held = heldWith(path, session.providerId);
      const heldEntry = held ? providers.find((p) => p.id === held.providerId) : undefined;
      const heldPoint = heldEntry && pointOf(heldEntry);
      const point = pointOf(target);
      if (sendConflict(path.length, held, heldPoint, point, approvedRef.current) !== null) {
        patch(session.key, {
          sendError: providerConflictNotice(
            heldEntry ? { name: heldEntry.name, host: held?.host ?? heldPoint?.host ?? null } : null,
            { name: target.name, host: point.host },
            tRef.current.chat.notices,
          ),
        });
        return null;
      }
      return target;
    },
    [providers, patch],
  );

  // --- Image bytes of stored chats (ADR 0013): loaded per message after the chat opens ---
  const imageLoads = useRef(new Set<string>());
  const loadImages = useCallback(
    (key: string, ids: readonly string[]) => {
      for (const id of ids) {
        if (imageLoads.current.has(id)) continue;
        imageLoads.current.add(id);
        api
          .getMessageImages(id)
          .then((images) => {
            treeAction(key, { type: "images", id, images: images.map(({ mimeType, data }) => ({ mimeType, data: data ?? "" })) });
            const turn = sessionOf(key)?.tree.turns.find((t) => t.id === id);
            // Stored images that do not match the message are not mixed in (see withImageData).
            if (turn && lacksImageData(turn)) {
              patch(key, { sendError: tRef.current.chat.app.imagesLoadFailed(tRef.current.chat.app.imagesMismatch) });
            }
          })
          .catch((e: unknown) => {
            if (sessionOf(key)) patch(key, { sendError: tRef.current.chat.app.imagesLoadFailed(errorMessage(e)) });
          })
          .finally(() => {
            imageLoads.current.delete(id);
          });
      }
    },
    [treeAction, sessionOf, patch],
  );
  /**
   * Whether every image of `turns` has its bytes. If not, they are requested (again, after a
   * failure) and the user is told to try again in a moment.
   */
  const imagesReady = useCallback(
    (key: string, turns: readonly Turn[]): boolean => {
      const missing = turnsLackingImages(turns);
      if (missing.length === 0) return true;
      patch(key, { sendError: tRef.current.chat.app.imagesLoading });
      loadImages(key, missing);
      return false;
    },
    [patch, loadImages],
  );

  /** Sends a message in the chat `key`; `editing` replaces an earlier message of it. */
  const deliver = useCallback(
    (key: string, message: Outgoing, editing: EditState | null): boolean => {
      const session = sessionOf(key);
      if (!session || session.active || session.loading || session.loadError !== null || !model || status?.state !== "available") {
        return false;
      }
      const path = activePath(session.tree);
      const target = targetFor(session, path);
      if (!target) return false;
      const assistantId = crypto.randomUUID();
      const editIndex = editing ? path.findIndex((t) => t.id === editing.turnId) : -1;
      // An edited message becomes a new version next to the old one: the history is what came
      // before it, and the new turn hangs where the edited one did.
      const before = editIndex >= 0 ? path.slice(0, editIndex) : path;
      if (!imagesReady(session.key, before) || message.images.some((i) => i.data === "")) return false;
      const parentId = editIndex >= 0 ? (path[editIndex]?.parentId ?? null) : (path[path.length - 1]?.id ?? null);
      const entries = historyEntries(before);
      const content = composeMessage(message.typed, message.files);
      const images = message.images.map(({ mimeType, data }) => ({ mimeType, data }));
      const history = withUserMessage(
        entries.map((e) => e.message),
        content,
        images,
      );
      const provider = turnProvider(target);
      const origin = originOf(target);
      const userId = crypto.randomUUID();
      const attachments: TurnAttachments | undefined =
        message.files.length > 0 || message.images.length > 0
          ? {
              shown: message.typed,
              files: message.files.map(({ name, text }) => ({ name, text })),
              images: message.images.map(({ name, mimeType, data, thumb }) => ({
                name,
                mimeType,
                data,
                ...(thumb !== undefined && { thumb }),
              })),
            }
          : undefined;
      const started = run(
        session.key,
        target,
        history,
        entries.map((e) => e.lastTurnId),
        { type: "send", parentId, userId, assistantId, content, provider, origin, ...(attachments && { attachments }) },
      );
      return started;
    },
    [model, status, run, sessionOf, targetFor, imagesReady],
  );

  const send = useCallback(
    (message: Outgoing): boolean => {
      const started = deliver(currentSession().key, message, editing);
      if (started) setEdit(null);
      return started;
    },
    [deliver, currentSession, editing],
  );

  /**
   * Sends the oldest queued message of a chat. By itself (after a complete reply) only to the
   * provider and model that were selected when it was queued: a message never goes somewhere the
   * user did not see. Otherwise the queue is held until the user sends it.
   */
  const sendQueued = useCallback(
    (key: string, byUser: boolean): boolean => {
      const session = sessionOf(key);
      const next = session?.queue[0];
      if (!session || !next || session.active || (session.queueHeld !== null && !byUser)) return false;
      if (!byUser && (next.providerId !== providerIdRef.current || next.model !== model)) {
        patch(key, { queueHeld: "changed" });
        return false;
      }
      const started = deliver(key, next.message, null);
      patch(key, started ? { queue: session.queue.slice(1), queueHeld: null } : { queueHeld: "refused" });
      return started;
    },
    [sessionOf, model, deliver, patch],
  );
  useLayoutEffect(() => {
    sendQueuedRef.current = sendQueued;
  }, [sendQueued]);

  const queueMessage = useCallback(
    (message: Outgoing): boolean => {
      const { key, active: running, queue } = currentSession();
      const target = providerIdRef.current;
      if (!running || !target || !model) return false;
      if (queue.length >= QUEUE_MAX) {
        patch(key, { sendError: tRef.current.queue.full(QUEUE_MAX) });
        return false;
      }
      patch(key, { queue: [...queue, { id: crypto.randomUUID(), message, providerId: target, model }], sendError: null });
      return true;
    },
    [currentSession, model, patch],
  );

  /** Takes a message out of the queue of the shown chat. */
  const unqueue = useCallback(
    (id: string): QueuedMessage | undefined => {
      const { key, queue, queueHeld } = currentSession();
      const rest = queue.filter((q) => q.id !== id);
      patch(key, { queue: rest, queueHeld: rest.length === 0 ? null : queueHeld });
      return queue.find((q) => q.id === id);
    },
    [currentSession, patch],
  );
  /** Hands a waiting message to the running reply. It stays in the queue until the model has read it. */
  const steer = useCallback(
    async (id: string) => {
      const session = currentSession();
      const { key, active: running } = session;
      const queued = session.queue.find((q) => q.id === id);
      if (!running || !queued || !canSteer(session, queued)) return;
      const mark = (steering: boolean) => {
        const queue = sessionOf(key)?.queue ?? [];
        if (queue.some((q) => q.id === id)) patch(key, { queue: queue.map((q) => (q.id === id ? { ...q, steering } : q)) });
      };
      mark(true);
      const taken = await api.steerChat(running.requestId, id, queued.message.typed).catch(() => false);
      // The reply ended meanwhile: the message goes out after it, as it would have anyway.
      if (!taken) mark(false);
    },
    [currentSession, sessionOf, patch],
  );
  const [restored, setRestored] = useState<QueuedMessage | null>(null);

  /** Asks again for the last reply of the shown branch; the new reply becomes another version. */
  const regenerate = useCallback(() => {
    const session = currentSession();
    const path = activePath(session.tree);
    const lastTurn = path[path.length - 1];
    if (session.active || lastTurn?.role !== "assistant" || !model || status?.state !== "available") return;
    const question = path[path.length - 2];
    if (question?.role !== "user" || lastTurn.parentId !== question.id) return;
    const target = targetFor(session, path);
    if (!target) return;
    if (!imagesReady(session.key, path.slice(0, -1))) return;
    const assistantId = crypto.randomUUID();
    const entries = historyEntries(path.slice(0, -1));
    const history = entries.map((e) => e.message);
    if (history[history.length - 1]?.role !== "user") return;
    const started = run(
      session.key,
      target,
      history,
      entries.map((e) => e.lastTurnId),
      { type: "regenerate", parentId: question.id, assistantId, provider: turnProvider(target), origin: originOf(target) },
    );
    // Keep the keyboard where it can work: the replaced reply's buttons are gone.
    if (started) setFocusNonce((n) => n + 1);
  }, [model, status, run, currentSession, targetFor, imagesReady]);

  /** Shows another version of a turn: the branch below it down to its newest leaf. */
  const selectBranch = useCallback(
    (turnId: string) => {
      const session = currentSession();
      if (session.active) return;
      const leaf = deepestLatest(session.tree, turnId);
      if (leaf === session.tree.leafId) return;
      treeAction(session.key, { type: "select", leafId: leaf });
      void persistence.saveLeaf(session.key, leaf);
    },
    [currentSession, treeAction, persistence],
  );

  /**
   * Starts editing the last user message: its text and attachments go into the composer. Nothing
   * changes until the edited message is sent (as a new version); Cancel (or Esc) leaves it as it was.
   */
  const editLast = useCallback(() => {
    const session = currentSession();
    if (session.active) return;
    const path = activePath(session.tree);
    let index = path.length - 1;
    while (index >= 0 && path[index]?.role !== "user") index--;
    const turn: Turn | undefined = path[index];
    if (!turn || !imagesReady(session.key, [turn])) return;
    const encoder = new TextEncoder();
    setEdit({
      turnId: turn.id,
      text: turn.attachments ? turn.attachments.shown : turn.content,
      files: (turn.attachments?.files ?? []).map((f, i) => ({
        id: `edit-file-${i}`,
        name: f.name,
        text: f.text,
        size: encoder.encode(f.text).length,
      })),
      images: (turn.attachments?.images ?? []).map((img, i) => ({ id: `edit-image-${i}`, ...img })),
    });
  }, [currentSession, imagesReady]);

  /** Typing in the composer makes the notes about the previous request stale. */
  const onComposerInput = useCallback(() => {
    patch(currentSession().key, { contextNote: null, sendError: null });
  }, [patch, currentSession]);

  const newChat = useCallback(() => {
    setChatClearedNote(null);
    startChat(false);
  }, [startChat]);

  const stop = useCallback(() => {
    const session = currentSession();
    const running = session.active;
    if (!running) return;
    persistence.runtime(session.key).stopRequested = true;
    // Held text is shown as soon as the request ends; Stop itself needs no resume first.
    void cancelWithRetry(
      () => api.cancelChat(running.requestId),
      () => sessionOf(session.key)?.active?.requestId === running.requestId,
    );
  }, [currentSession, persistence, sessionOf]);

  const togglePause = useCallback(() => {
    const session = currentSession();
    const gate = persistence.runtime(session.key).gate;
    if (!gate) return;
    if (gate.paused) {
      gate.resume();
      patch(session.key, { paused: false });
    } else {
      gate.pause();
      patch(session.key, { paused: true });
    }
  }, [currentSession, persistence, patch]);

  // --- History panel actions ---

  const providerFor = useCallback(
    (id: string): TurnProvider | undefined => {
      const entry = providersRef.current.find((p) => p.id === id);
      return entry ? turnProvider(entry) : undefined;
    },
    [],
  );

  /**
   * Closes the history panel after a choice. Focus goes to its button, and from there to the
   * composer when the chosen chat can be written in (see `focusNonce`).
   */
  const leaveHistory = useCallback(() => {
    setHistoryOpen(false);
    setHistoryFocusNonce((n) => n + 1);
  }, []);

  /** Reads a stored conversation into the session `key` (again, after a failed read: M4). */
  const loadSession = useCallback(
    (key: string, conversationId: string) => {
      patch(key, { loading: true, loadError: null });
      const seq = pickSeq.current;
      void persistence.load(key, conversationId, providerFor).then(() => {
        // Only now is the branch, and so the provider it was held with, known. A provider or model
        // the user picked while it loaded is kept.
        if (store.get().currentKey === key && pickSeq.current === seq) adoptChatModel(sessionOf(key));
      });
    },
    [patch, persistence, providerFor, store, adoptChatModel, sessionOf],
  );

  /** Shows a chat that is open already (a running, temporary or unsaved one). */
  const openSession = useCallback(
    (key: string) => {
      leaveHistory();
      if (currentSession().key === key) setFocusNonce((n) => n + 1);
      showSession(key);
      adoptChatModel(sessionOf(key));
    },
    [showSession, adoptChatModel, sessionOf, leaveHistory, currentSession],
  );

  /** Shows a stored conversation: the open chat if there is one, else it is read from the store. */
  const openConversation = useCallback(
    (id: string) => {
      const open = sessionFor(store.get(), id);
      if (open) {
        // A chat that could not be read is read again (M4).
        if (open.loadError !== null && !open.loading) loadSession(open.key, id);
        openSession(open.key);
        return;
      }
      leaveHistory();
      const listed = conversations?.find((c) => c.id === id);
      const session: Session = {
        ...newSession(id),
        conversationId: id,
        loading: true,
        title: listed?.title ?? "",
        titleSource: listed?.titleSource ?? "none",
        providerId: listed?.providerId ?? null,
        model: listed?.model ?? null,
        projectId: listed?.projectId ?? null,
      };
      store.dispatch({ type: "add", session, select: false });
      showSession(id);
      setConfirmFor(null);
      loadSession(id, id);
    },
    [store, conversations, openSession, showSession, loadSession, leaveHistory],
  );

  /** "Try again" on a chat that could not be opened. */
  const retryOpen = useCallback(() => {
    const session = currentSession();
    if (session.conversationId !== null && !session.loading) loadSession(session.key, session.conversationId);
  }, [currentSession, loadSession]);

  const renameConversation = useCallback(
    async (id: string, title: string) => {
      const next = await api.renameConversation(id, title);
      setConversations((list) => (list ? replaceSummary(list, next) : list));
      const open = sessionFor(store.get(), id);
      if (open) patch(open.key, { title: next.title, titleSource: next.titleSource });
    },
    [store, patch],
  );

  const pinConversation = useCallback(async (id: string, pinned: boolean) => {
    const next = await api.setPinned(id, pinned);
    setConversations((list) => (list ? replaceSummary(list, next) : list));
  }, []);

  const moveConversation = useCallback(
    async (id: string, projectId: string | null) => {
      const next = await api.setConversationProject(id, projectId);
      setConversations((list) => (list ? replaceSummary(list, next) : list));
      const open = sessionFor(store.get(), id);
      if (open) patch(open.key, { projectId: next.projectId });
    },
    [store, patch],
  );

  const createProject = useCallback(async (input: ProjectInput) => {
    const project = await api.createProject(input);
    setProjects((list) => sortProjects([...(list ?? []), project]));
    return project;
  }, []);

  const updateProject = useCallback(async (id: string, input: ProjectInput) => {
    const project = await api.updateProject(id, input);
    setProjects((list) => sortProjects((list ?? []).map((p) => (p.id === id ? project : p))));
  }, []);

  /** Deletes a project; its chats, open ones included, go on without it. */
  const deleteProject = useCallback(
    async (id: string) => {
      await api.deleteProject(id);
      setProjects((list) => list?.filter((p) => p.id !== id) ?? null);
      setConversations((list) => list?.map((c) => (c.projectId === id ? { ...c, projectId: null } : c)) ?? null);
      for (const s of Object.values(store.get().sessions)) {
        if (s.projectId === id) patch(s.key, { projectId: null });
      }
    },
    [store, patch],
  );

  /** Forgets an open chat that is not shown or is replaced by a new one. */
  const dropSession = useCallback(
    (key: string) => {
      if (key === store.get().currentKey) startChat(false);
      if (key !== store.get().currentKey) {
        store.dispatch({ type: "remove", key });
        persistence.forget(key);
      }
    },
    [store, persistence, startChat],
  );

  /**
   * Deletes a stored conversation (M2). A chat with a running reply is not deleted (stop it first);
   * its title request is cancelled, its queued writes end first, and nothing is written for it
   * while and after it is deleted (writing resumes if deleting fails).
   */
  const deleteConversation = useCallback(
    async (id: string) => {
      const before = sessionFor(store.get(), id);
      if (before?.active) throw new Error(tRef.current.history.stopBeforeDelete);
      cancelTitle(persistence.existing(before?.key ?? null, id));
      await persistence.remove(id, () => api.deleteConversation(id));
      setConversations((list) => (list ? list.filter((c) => c.id !== id) : list));
      const open = sessionFor(store.get(), id);
      if (open && open.active === null) dropSession(open.key);
    },
    [store, persistence, cancelTitle, dropSession],
  );

  /**
   * Deletes every saved chat (R-15: the backend also cleans Sky's own copies of the database).
   * `oldVersions` also deletes the old file versions kept for tasks.
   * Refused while any saved chat has a running reply; queued writes end first, then nothing more is
   * written for the deleted chats and their open sessions are closed.
   */
  const deleteAllConversations = useCallback(async (oldVersions: boolean) => {
    const saved = Object.values(store.get().sessions).filter((s) => s.conversationId !== null);
    if (saved.some((s) => s.active !== null)) throw new Error(tRef.current.history.stopBeforeDeleteAll);
    for (const s of saved) cancelTitle(persistence.existing(s.key, s.conversationId ?? undefined));
    await Promise.all(saved.flatMap((s) => (s.conversationId === null ? [] : [persistence.idle(s.conversationId)])));
    const report = await api.deleteAllConversations();
    for (const s of saved) {
      if (s.conversationId !== null) persistence.deleted(s.conversationId);
    }
    setConversations([]);
    for (const s of saved) {
      const open = store.get().sessions[s.key];
      if (open && open.active === null) dropSession(open.key);
    }
    // Last, so that a failure here does not leave the chats in place.
    if (oldVersions) await forgetTasks();
    return report;
  }, [store, persistence, cancelTitle, dropSession, forgetTasks]);

  /** Discards a chat that exists in memory only (temporary or not saved); never a running one. */
  const discardSession = useCallback(
    (key: string) => {
      const session = sessionOf(key);
      if (!session || session.active !== null) return;
      cancelTitle(persistence.existing(key));
      dropSession(key);
    },
    [sessionOf, cancelTitle, persistence, dropSession],
  );

  /** Exports what is stored, after the chat's queued writes ended (M2). */
  const exportConversation = useCallback(
    async (id: string, format: ExportFormat) => {
      await persistence.idle(id);
      return api.exportConversation(id, format);
    },
    [persistence],
  );

  const searchConversations = useCallback((query: string) => api.searchConversations(query, 50), []);

  /** New chat from the history panel: the panel closes and the composer takes focus. */
  const startFromHistory = useCallback(
    (temporary: boolean) => {
      leaveHistory();
      setChatClearedNote(null);
      startChat(temporary);
    },
    [startChat, leaveHistory],
  );

  const startInProject = useCallback(
    (projectId: string) => {
      leaveHistory();
      setChatClearedNote(null);
      startChat(false, projectId);
    },
    [startChat, leaveHistory],
  );

  const provider = providers.find((p) => p.id === providerId) ?? null;
  const selectedModel = models.find((m) => m.id === model);
  const noProvider = providersLoaded && provider === null;
  const ready =
    status?.state === "available" && models.some((m) => m.id === model) && !loadError;
  const busy = active !== null;
  const chatUsable = ready && !current.loading && current.loadError === null;
  const retry = () => void refresh();

  // The estimate of the next request without the draft (system prompt, summary, messages), and the
  // summary only while it still matches the conversation (an edit of an earlier turn makes it stale).
  const toolsOn = toolsOffered(
    settings?.tools.enabled ?? false,
    selectedModel?.capabilities.toolCalling ?? null,
    current.tools,
  );
  const task = folders.tasks.find((x) => x.id === current.task?.id) ?? null;
  const taskRecipient = provider && model ? recipientOf(provider, model) : null;
  const currentProject = projects?.find((p) => p.id === current.projectId) ?? null;
  const generalPrompt = settings?.systemPrompt ?? "";
  const editingTurnId = editing?.turnId ?? null;
  // Keyed on the settled turns: a streaming reply changes `turns` every frame, but the estimate
  // and the summary check only need to run again once a turn is added, removed or finished.
  const [settled, setSettled] = useState(() => settledTurns(turns));
  const nextSettled = settledTurns(turns);
  if (!sameItems(settled, nextSettled)) setSettled(nextSettled);
  const { baseTokens, shownSummary } = useMemo(() => {
    const index = editingTurnId === null ? -1 : settled.findIndex((t) => t.id === editingTurnId);
    const history = toHistory(index >= 0 ? settled.slice(0, index) : settled);
    const applied = summaryApplies(summary, history) ? summary : null;
    const systemPrompt = chatSystemPrompt(generalPrompt, currentProject, toolsOn);
    return {
      baseTokens:
        estimateMessages(systemMessagesFor(systemPrompt, applied?.text)) +
        estimateMessages(applied ? history.slice(applied.covered) : history),
      shownSummary: summaryApplies(summary, toHistory(settled)) ? summary : null,
    };
  }, [settled, editingTurnId, summary, generalPrompt, currentProject, toolsOn]);
  const imageWarning =
    provider?.kind === "remote"
      ? t.chat.app.imageWarning(endpointHost(provider.endpoint) ?? provider.name)
      : null;

  // Back from Settings: the composer takes focus when usable (closeSettings); otherwise the gear.
  const previousView = useRef(view);
  useEffect(() => {
    if (previousView.current === "settings" && view === "chat" && !ready) settingsButton.current?.focus();
    previousView.current = view;
  });

  const streamingIds = useMemo(() => streamingConversations(sessions), [sessions]);
  const memoryChats = useMemo(
    (): MemoryChat[] =>
      memoryOnlySessions(sessions).map((s) => ({
        key: s.key,
        title: s.title !== "" ? s.title : fallbackTitle(s.tree.turns.find((turn) => turn.role === "user"), t.history),
        temporary: s.temporary,
        streaming: s.active !== null,
      })),
    [sessions, t],
  );
  const backgroundActivity = Object.values(sessions.sessions).some(
    (s) => s.key !== sessions.currentKey && s.active !== null,
  );

  // The Sky Dot (V6-3) mirrors the shown chat. A failure shows for ERROR_MS after it happens; opening
  // a chat whose last reply failed earlier does not count as one.
  // Typing counts only while this window has the focus: a draft left behind is not typing.
  const [hasDraft, setHasDraft] = useState(false);
  const focused = useWindowFocus();
  const lastTurn = turns.at(-1);
  const errorSignal = sendError ?? (lastTurn?.status === "error" ? lastTurn.id : null);
  const [seenError, setSeenError] = useState({ key: current.key, signal: errorSignal });
  const [failed, setFailed] = useState(false);
  if (seenError.key !== current.key || seenError.signal !== errorSignal) {
    setSeenError({ key: current.key, signal: errorSignal });
    setFailed(seenError.key === current.key && errorSignal !== null);
  }
  useEffect(() => {
    if (!failed) return;
    const timer = setTimeout(() => {
      setFailed(false);
    }, ERROR_MS);
    return () => {
      clearTimeout(timer);
    };
  }, [failed]);
  const dot = dotState({
    phase: active?.phase ?? null,
    // Not tied to the turn's status: it is done a moment before the request itself ends.
    hasText: lastTurn?.role === "assistant" && lastTurn.content !== "",
    tool: openStep(lastTurn?.steps),
    paused,
    failed,
    typing: hasDraft && focused,
    voice: null,
  });
  // The shown branch's images are fetched right after the chat opens, so sending again, editing
  // or regenerating rarely waits for them.
  const lackingImages = turns.some(lacksImageData);
  useEffect(() => {
    if (!lackingImages || current.loading) return;
    loadImages(current.key, turnsLackingImages(turns));
  }, [lackingImages, current.loading, current.key, turns, loadImages]);

  useEffect(() => {
    if (!isTauri()) return;
    api.dotSetState(dot).catch((e: unknown) => {
      console.warn("sky: the Dot did not take the new state", errorMessage(e));
    });
  }, [dot]);

  const warnings = [
    ...(info?.warnings ?? []),
    ...(settingsError ? [t.chat.app.settingsLoadFailed(settingsError)] : []),
    ...(chatClearedNote ? [chatClearedNote] : []),
    ...(startupNote ? [startupNote] : []),
  ];

  let unavailableReason: string | null = null;
  if (loadError) unavailableReason = loadError;
  else if (status?.state === "unavailable") unavailableReason = status.reason;
  else if (status && models.length === 0) unavailableReason = t.chat.app.noModelsListed;

  // H1/H2: "Continue with X?" when the shown chat's provider was not selected by itself, or when
  // sending to the selected one is refused (so a stored remote chat never ends in a dead end).
  const heldNow = useMemo(() => heldWith(turns, current.providerId), [turns, current.providerId]);
  const heldEntry = heldNow ? (providers.find((p) => p.id === heldNow.providerId) ?? null) : null;
  const showHeld =
    !busy &&
    !current.loading &&
    heldPromptShown({
      turnCount: turns.length,
      held: heldNow,
      heldTarget: heldEntry ? pointOf(heldEntry) : undefined,
      selected: provider ? pointOf(provider) : undefined,
      approved,
      raised: confirmFor === current.key,
    });
  const heldText =
    showHeld && heldEntry && heldNow
      ? heldNotice(heldEntry.name, heldNow.host, endpointHost(heldEntry.endpoint), t.chat.notices)
      : null;

  // Why the shown chat is not saved: it is temporary, or the store refused it (never pretended).
  const saveNotice = current.temporary
    ? null
    : current.saveError !== null
      ? unsavedNotice(current.saveError, t.chat.notices)
      : storeError !== null && isTauri()
        ? unsavedNotice(storeError, t.chat.notices)
        : null;

  const historyPanel = (docked || slideOver) && (
    <HistoryPanel
      // Docked and slide-over are different widgets (focus, Escape): switching remounts it.
      key={docked ? "rail" : "slide-over"}
      docked={docked}
      conversations={conversations}
      listError={listError}
      storeError={storeError}
      currentConversationId={current.conversationId}
      streaming={streamingIds}
      memoryChats={memoryChats}
      onClose={docked ? collapseRail : closeHistory}
      onOpen={openConversation}
      onOpenSession={openSession}
      onDiscardSession={discardSession}
      onNewChat={startFromHistory}
      onRename={renameConversation}
      onPin={pinConversation}
      onDelete={deleteConversation}
      onDeleteAll={deleteAllConversations}
      changedTasks={folders.tasks.filter((x) => x.changes.length > 0).length}
      onExport={exportConversation}
      onSearch={searchConversations}
      onRetry={loadConversations}
      projects={projects}
      projectsError={projectsError}
      onNewChatIn={startInProject}
      onMove={moveConversation}
      onCreateProject={createProject}
      onUpdateProject={updateProject}
      onDeleteProject={deleteProject}
      onPickFolder={api.pickProjectFolder}
    />
  );

  return (
    <I18nProvider lang={lang}>
      <div className="relative flex h-full bg-canvas text-fg">
        {docked && (
          <div className="contents" inert={view === "settings"}>
            {historyPanel}
          </div>
        )}
        {/* Not positioned: the slide-over and permission prompts cover the whole window. */}
        <div className="flex min-w-0 flex-1 flex-col">
          <PermissionGate />
          {/* The title bar and chat are inert under the slide-over and the Settings overlay (modal). */}
          <div className="contents" inert={slideOver || view === "settings"}>
            <TitleBar
              providers={providers}
              providerId={providerId}
              status={status}
              models={models}
              model={model}
              onProviderChange={(id, clear) => void selectProvider(id, clear)}
              onModelChange={selectModel}
              onNewChat={newChat}
              onHide={hide}
              onToggleSettings={() => {
                if (view === "settings") setView("chat");
                else openSettings("general");
              }}
              onOpenUsage={openUsage}
              settingsOpen={view === "settings"}
              settingsButton={settingsButton}
              busy={busy}
              turnCount={turns.length}
              onToggleHistory={toggleHistory}
              historyOpen={wide ? docked : historyOpen}
              historyButton={historyButton}
              backgroundActivity={backgroundActivity}
              railDocked={docked}
            />
          </div>
          <div className="flex min-h-0 flex-1 flex-col" inert={slideOver || view === "settings"}>
            {(current.temporary || saveNotice || currentProject) && (
              <div
                role="status"
                className="selectable flex shrink-0 flex-wrap items-center gap-2 border-b border-line px-4 py-1.5 text-[11px]"
              >
                {current.temporary && (
                  <span className="rounded-full border border-control px-2 py-0.5 font-medium">
                    {t.chat.app.temporaryNotSaved}
                  </span>
                )}
                {currentProject && (
                  <span className="max-w-full truncate rounded-full border border-control px-2 py-0.5 font-medium">
                    {t.projects.inProject(currentProject.name)}
                  </span>
                )}
                {saveNotice && <span className="break-words text-warn">{saveNotice}</span>}
              </div>
            )}
            {current.loading ? (
              <div role="status" className="flex flex-1 items-center justify-center text-[12px] text-muted">
                {t.chat.app.openingChat}
              </div>
            ) : current.loadError !== null ? (
              <div role="alert" className="selectable flex flex-1 flex-col items-center justify-center gap-2 px-6 text-center text-[12px]">
                <p className="break-words text-danger">{t.chat.app.openFailed(current.loadError)}</p>
                <div className="flex flex-wrap justify-center gap-2">
                  {current.conversationId !== null && (
                    <button
                      type="button"
                      onClick={retryOpen}
                      className="rounded-full border border-control px-3 py-0.5 hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none"
                    >
                      {t.chat.app.tryAgain}
                    </button>
                  )}
                  <button
                    type="button"
                    onClick={newChat}
                    className="rounded-full border border-control px-3 py-0.5 hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none"
                  >
                    {t.chat.app.startNewChat}
                  </button>
                </div>
              </div>
            ) : turns.length === 0 && showWelcome(settings, welcomeDismissed) ? (
              <Welcome
                providers={providers}
                info={info}
                warnings={warnings}
                onChanged={refresh}
                onOpenSettings={openSettings}
                onDone={async () => {
                  await saveSettings({ firstRunCompleted: true });
                  setWelcomeDismissed(true);
                }}
              />
            ) : turns.length === 0 ? (
              <EmptyState
                provider={provider}
                status={status}
                models={models}
                loadError={loadError}
                info={info}
                warnings={warnings}
                noProvider={noProvider}
                onRetry={retry}
                onOpenSettings={() => openSettings("providers")}
              />
            ) : (
              <MessageList
                // A fresh list per chat: scroll position and "follow" state belong to one chat. The key
                // must differ from the Composer's (a sibling): duplicate keys leave stale lists in the DOM.
                key={`list:${current.key}`}
                turns={turns}
                busy={busy}
                canRegenerate={chatUsable && editing === null}
                editingId={editing?.turnId ?? null}
                onRegenerate={regenerate}
                onEdit={editLast}
                onNewChat={newChat}
                onOpenUsage={openUsage}
                summary={shownSummary}
                summarising={active?.phase === "summarising"}
                branches={branches}
                onSelectBranch={selectBranch}
              />
            )}
            {/* Banners, notices and the composer share the reading column of the messages. */}
            <div className="mx-auto flex w-full max-w-[46.5rem] shrink-0 flex-col">
              {turns.length > 0 && !busy && unavailableReason && (
                <UnavailableBanner
                  providerName={provider?.name ?? null}
                  reason={unavailableReason}
                  warnings={warnings}
                  onRetry={retry}
                />
              )}
              {heldText !== null && heldEntry && (
                <HeldBanner text={heldText} providerName={heldEntry.name} onContinue={() => void continueHeld()} onNewChat={newChat} />
              )}
              {/* The Dot's state for screen readers; typing is left out (it would echo every draft). */}
              <p role="status" className="sr-only">
                {t.dot.status(t.dot.state[dot === "typing" ? "idle" : dot])}
              </p>
              <ComposerNotices contextNote={contextNote} sendError={sendError} />
              {task && current.task ? (
                <TaskPanel
                  key={task.id}
                  task={task}
                  recipient={taskRecipient}
                  blocked={toolsOn ? null : selectedModel?.capabilities.toolCalling === false ? "noTools" : "toolsOff"}
                  busy={busy}
                  pending={folders.pending}
                  error={folders.error}
                  onLevel={(level) => {
                    // Whoever was agreed to get what is read stays the same: a level is not a consent.
                    if (current.task) void folders.grant(current.key, task.id, level, current.task.providerId, current.task.model);
                  }}
                  onAllowRecipient={() => {
                    if (task.level && provider) void folders.grant(current.key, task.id, task.level, provider.id, model);
                  }}
                  onClose={() => {
                    void folders.close(task.id);
                    setFocusNonce((n) => n + 1);
                  }}
                  onUndo={(path) => folders.undo(task.id, path)}
                  onForget={() => void folders.forget(task.id)}
                  onHide={() => {
                    patch(current.key, { task: null });
                    setFocusNonce((n) => n + 1);
                  }}
                />
              ) : (
                toolsEnabled &&
                folderSetup === current.key && (
                  <TaskSetup
                    recipient={taskRecipient}
                    earlier={folders.tasks.filter((x) => !x.open)}
                    pending={folders.pending}
                    error={folders.error}
                    onPick={() => {
                      if (!provider || !model) return;
                      const key = current.key;
                      void folders.open(key, provider.id, model).then((opened) => {
                        if (!opened) return;
                        // The user wants the model to work there, also when its server does not say
                        // whether it can use tools.
                        patch(key, { tools: true });
                        setFolderSetup(null);
                        setFocusNonce((n) => n + 1);
                      });
                    }}
                    onCancel={() => {
                      setFolderSetup(null);
                      setFocusNonce((n) => n + 1);
                    }}
                    onShow={(id) => {
                      patch(current.key, { task: { id, providerId, model } });
                      setFolderSetup(null);
                    }}
                  />
                )
              )}
              <QueuedMessages
                queue={current.queue}
                held={current.queueHeld}
                busy={busy}
                hasDraft={hasDraft || editing !== null}
                canSteer={(queued) => canSteer(current, queued)}
                onSteer={(id) => void steer(id)}
                onSendNow={() => sendQueued(current.key, true)}
                onEdit={(id) => {
                  const taken = unqueue(id);
                  if (!taken) return;
                  setRestored(taken);
                  setFocusNonce((n) => n + 1);
                }}
                onRemove={(id) => {
                  unqueue(id);
                  setFocusNonce((n) => n + 1);
                }}
              />
              <Composer
                // One draft per chat: switching chats does not carry the text over.
                key={`composer:${current.key}`}
                focusOnMount={focusNonce > 0}
                editing={
                  editing ? { id: editing.turnId, text: editing.text, files: editing.files, images: editing.images } : null
                }
                onCancelEdit={cancelEdit}
                focusNonce={focusNonce}
                onInput={onComposerInput}
                onDraftChange={setHasDraft}
                disabled={!chatUsable}
                busy={busy}
                placeholder={
                  chatUsable
                    ? provider?.kind === "remote"
                      ? t.chat.app.placeholderRemote(provider.name)
                      : current.temporary
                        ? t.chat.app.placeholderTemporary
                        : t.chat.app.placeholder
                    : current.loading
                      ? t.chat.app.openingChat
                      : t.chat.app.waitingForModel
                }
                onSend={send}
                onStop={stop}
                onQueue={queueMessage}
                restore={restored}
                vision={selectedModel?.capabilities.vision ?? null}
                imageWarning={imageWarning}
                baseTokens={baseTokens}
                contextWindow={selectedModel?.capabilities.contextWindow ?? null}
                tools={
                  settings?.tools.enabled
                    ? {
                        on: toolsOn,
                        supported: selectedModel?.capabilities.toolCalling !== false,
                        onToggle: () => {
                          patch(current.key, { tools: !toolsOn });
                        },
                      }
                    : null
                }
                folder={
                  toolsEnabled && !task && selectedModel?.capabilities.toolCalling !== false
                    ? {
                        open: folderSetup === current.key,
                        onToggle: () => {
                          setFolderSetup((k) => (k === current.key ? null : current.key));
                          void refreshTasks();
                        },
                      }
                    : null
                }
                pause={active?.phase === "streaming" ? { paused, onToggle: togglePause } : null}
                voice={
                  settings?.voice.enabled
                    ? { enabled: true, autoSend: settings.voice.autoSend, localModel: provider?.kind === "local" }
                    : null
                }
              />
            </div>
          </div>
          {slideOver && historyPanel}
        </div>
        {view === "settings" && (
          <div className="absolute inset-0 z-40 grid place-items-center bg-scrim p-2 min-[761px]:p-8">
            <div
              role="dialog"
              aria-modal="true"
              aria-labelledby="settings-title"
              className="sky-pop flex h-full max-h-[680px] w-full max-w-[770px] flex-col overflow-hidden rounded-dialog border border-line bg-canvas shadow-pop"
            >
              <SettingsPanel
                providers={providers}
                providerId={providerId}
                settings={settings}
                settingsError={settingsError}
                info={info}
                initialSection={settingsSection}
                pull={pull}
                systemPromptDraft={systemPromptDraft}
                onSystemPromptDraft={setSystemPromptDraft}
                onSaveSettings={saveSettings}
                onResetSettings={resetSettings}
                onChanged={refresh}
                onRemoved={(id) => selection.forget(id)}
                onClose={closeSettings}
              />
            </div>
          </div>
        )}
      </div>
    </I18nProvider>
  );
}
