import type { api as ipc } from "./api";
import type { TurnProvider } from "./conversation";
import { formatError, ipcErrorCode } from "./errors";
import type { PauseGate } from "./pause";
import {
  assistantMessage,
  createSerialQueue,
  createThrottle,
  finalPatch,
  parseSummary,
  PERSIST_INTERVAL_MS,
  treeFromStored,
  userMessage,
  type SerialQueue,
  type Timers,
} from "./persist";
import { sessionFor, type SessionPatch, type SessionsAction, type SessionsState, type Store } from "./sessions";
import type { ChatEvent, ConversationSummary } from "./types";
import type { Summary } from "./compress";
import type { Turn } from "./conversation";

/**
 * Saving open chats to the conversation store (chapter 07 part 3). Every write of a chat goes
 * through that chat's serial queue, so the store sees them in order (create, append, updates)
 * while the UI never waits for one. A chat whose write failed is not written again (the stored
 * copy would be inconsistent); it stays in memory with a notice. Temporary chats are never written.
 */

/** Per-chat bookkeeping that is not rendered. */
export interface Runtime {
  /** The session key the chat is shown under (a reopened conversation gets its id as key). */
  key: string;
  conversationId: string | null;
  queue: SerialQueue;
  /** A write failed: nothing more is written for this chat. */
  failed: boolean;
  /**
   * Why: "store" while the store as a whole was unusable (retried from memory once it is usable
   * again, M1), "write" for a failed write of this chat.
   */
  failure: "store" | "write" | null;
  /** The conversation is being deleted: new writes are dropped (`dropped` records that). */
  deleting: boolean;
  dropped: boolean;
  /** The conversation was deleted: nothing is ever written again. */
  deleted: boolean;
  /** The automatic title was asked for (once per chat and app run). */
  titleStarted: boolean;
  /** The running title request (M3), so a new message, a delete or a provider change can cancel it. */
  titleRequestId: string | null;
  /** The system prompt recorded when the conversation is created (also on a retry). */
  systemPrompt: string | null;
  /** Display pause of the running reply. */
  gate: PauseGate<ChatEvent> | null;
  /** Stop was pressed during the running request (checked after the summary step, ADR 0007). */
  stopRequested: boolean;
}

export type ConversationApi = Pick<
  typeof ipc,
  | "createConversation"
  | "getConversation"
  | "appendMessage"
  | "updateMessage"
  | "setActiveLeaf"
  | "setAutoTitle"
  | "setContextSummary"
  | "updateConversationModel"
>;

export interface PersistenceDeps {
  store: Store<SessionsState, SessionsAction>;
  api: ConversationApi;
  /** False outside the desktop shell: nothing is written. */
  enabled: () => boolean;
  /** A write was refused because the store is read-only (`storeError` is set already). */
  onStoreReadOnly: (message: string) => void;
  /** A conversation was created, renamed by the automatic title, etc. */
  onSummary?: (summary: ConversationSummary) => void;
  timers?: Timers;
}

export type Persistence = ReturnType<typeof createPersistence>;

export function createPersistence(deps: PersistenceDeps) {
  const { store, api } = deps;
  const runtimes = new Map<string, Runtime>();
  const byConversation = new Map<string, Runtime>();
  /** Why the store refuses writes as a whole (read-only, unavailable), or null. */
  let storeError: string | null = null;
  /** A write was refused as read-only: reads may still work, so a good list does not clear it. */
  let readOnly = false;

  const patch = (key: string, value: SessionPatch) => {
    store.dispatch({ type: "patch", key, patch: value });
  };
  const sessionOf = (key: string) => store.get().sessions[key];

  function runtime(key: string): Runtime {
    let rt = runtimes.get(key);
    if (!rt) {
      const conversationId = sessionOf(key)?.conversationId ?? null;
      rt = (conversationId !== null ? byConversation.get(conversationId) : undefined) ?? {
        key,
        conversationId,
        queue: createSerialQueue(),
        failed: false,
        failure: null,
        deleting: false,
        dropped: false,
        deleted: false,
        titleStarted: false,
        titleRequestId: null,
        systemPrompt: null,
        gate: null,
        stopRequested: false,
      };
      rt.key = key;
      runtimes.set(key, rt);
      if (conversationId !== null) byConversation.set(conversationId, rt);
    }
    return rt;
  }

  async function ensureConversation(rt: Runtime, systemPrompt: string | null): Promise<string> {
    if (rt.conversationId !== null) return rt.conversationId;
    const s = sessionOf(rt.key);
    const summary = await api.createConversation(s?.providerId ?? undefined, s?.model ?? undefined, systemPrompt, s?.projectId ?? undefined);
    rt.conversationId = summary.id;
    byConversation.set(summary.id, rt);
    patch(rt.key, { conversationId: summary.id });
    deps.onSummary?.(summary);
    return summary.id;
  }

  /** Marks the chat as not saved and why; a read-only store stops writes for every chat. */
  function fail(rt: Runtime, err: unknown) {
    if (rt.failed) return;
    rt.failed = true;
    rt.failure = "write";
    const message = formatError(err);
    patch(rt.key, { saveError: message });
    if (ipcErrorCode(err) === "storeReadOnly") {
      rt.failure = "store";
      storeError = message;
      readOnly = true;
      deps.onStoreReadOnly(message);
    }
  }

  /**
   * Queues a write for the chat of `rt` (creating its conversation first when `create` and needed).
   * Resolves when the write ended or was skipped; never rejects (a failure is shown on the chat).
   */
  function enqueue(rt: Runtime, op: (conversationId: string) => Promise<unknown>, create: boolean): Promise<void> {
    if (!deps.enabled() || rt.failed || rt.deleted) return Promise.resolve();
    if (rt.deleting) {
      rt.dropped = true;
      return Promise.resolve();
    }
    if (storeError !== null) {
      rt.failed = true;
      rt.failure = "store";
      patch(rt.key, { saveError: storeError });
      return Promise.resolve();
    }
    return rt.queue
      .run(async () => {
        if (rt.failed || rt.deleted) return;
        const id = create ? await ensureConversation(rt, rt.systemPrompt) : rt.conversationId;
        if (id !== null) await op(id);
      })
      .catch((err: unknown) => {
        fail(rt, err);
      });
  }

  /** Queues a write for the chat `key`; temporary chats are never written. */
  function persist(key: string, op: (conversationId: string) => Promise<unknown>): Promise<void> {
    const session = sessionOf(key);
    if (!deps.enabled() || !session || session.temporary) return Promise.resolve();
    return enqueue(runtime(key), op, true);
  }

  /**
   * Writes a chat that was not saved while the store was unusable again from memory (M1): the
   * conversation if it is missing, every turn the store does not have yet (in creation order, so
   * parents come first), the final state of the replies it has, the shown branch and the summary.
   */
  function resync(rt: Runtime): void {
    const session = sessionOf(rt.key);
    rt.failed = false;
    rt.failure = null;
    if (!session || session.temporary) return;
    patch(rt.key, { saveError: null });
    const stored = rt.conversationId !== null;
    void enqueue(
      rt,
      async (id) => {
        const s = sessionOf(rt.key) ?? session;
        const existing = stored ? await api.getConversation(id) : null;
        const have = new Set(existing?.messages.map((m) => m.id) ?? []);
        for (const turn of s.tree.turns) {
          if (turn.role === "user") {
            if (!have.has(turn.id)) await api.appendMessage(id, userMessage(turn));
          } else if (!have.has(turn.id)) {
            await api.appendMessage(id, assistantMessage(turn, turn.origin?.providerId ?? s.providerId, s.model));
          } else {
            await api.updateMessage(turn.id, finalPatch(turn));
          }
        }
        if (s.tree.leafId !== null) await api.setActiveLeaf(id, s.tree.leafId);
        if (s.summary) await api.setContextSummary(id, s.summary);
        if (s.titleSource === "auto" && s.title !== "") deps.onSummary?.(await api.setAutoTitle(id, s.title));
      },
      true,
    );
  }

  const turnOf = (rt: Runtime, id: string): Turn | undefined =>
    sessionOf(rt.key)?.tree.turns.find((t) => t.id === id);

  return {
    runtime,

    /** The bookkeeping of an open chat or a stored conversation, without creating any. */
    existing(key: string | null, conversationId: string | null = null): Runtime | undefined {
      return (key !== null ? runtimes.get(key) : undefined) ?? (conversationId !== null ? byConversation.get(conversationId) : undefined);
    },

    /** Why the store refuses writes as a whole, or null. */
    storeError: () => storeError,
    /**
     * The result of reading the chat list: a message when the store cannot be used (new chats then
     * stay in memory), null when it worked. Returns the store error now in force: a read-only
     * store found by a write stays in force until Sky restarts.
     */
    storeUnavailable(message: string | null): string | null {
      const before = storeError;
      if (message !== null) storeError = message;
      else if (!readOnly) storeError = null;
      // Usable again: chats that were refused because of it are written from memory now.
      if (before !== null && storeError === null) {
        for (const rt of new Set([...runtimes.values(), ...byConversation.values()])) {
          if (rt.failed && rt.failure === "store" && !rt.deleted) resync(rt);
        }
      }
      return storeError;
    },

    /**
     * Saves a new exchange (or a regenerated reply): the user turn if given, then the reply. The
     * system prompt is recorded with the conversation when this creates it.
     */
    appendExchange(
      key: string,
      user: Turn | null,
      reply: Turn,
      providerId: string,
      model: string,
      systemPrompt: string | null,
    ): Promise<void> {
      const messages = [...(user ? [userMessage(user)] : []), assistantMessage(reply, providerId, model)];
      const rt = runtime(key);
      if (rt.conversationId === null) rt.systemPrompt = systemPrompt;
      return persist(key, async (id) => {
        for (const message of messages) await api.appendMessage(id, message);
      });
    },

    /**
     * Saves a streaming reply: partial content at most every 2 s while it streams (`push`), and
     * its final state once (`finish`, after the turn was closed).
     */
    streamWriter(key: string, assistantId: string) {
      const rt = runtime(key);
      const throttle = createThrottle(
        () => {
          void persist(rt.key, () => {
            const t = turnOf(rt, assistantId);
            // Already closed: the final write that follows carries the rest.
            if (t?.status !== "streaming") return Promise.resolve();
            return api.updateMessage(assistantId, {
              content: t.content,
              ...(t.reasoning !== undefined && { reasoning: t.reasoning }),
              status: "streaming",
            });
          });
        },
        PERSIST_INTERVAL_MS,
        deps.timers,
      );
      return {
        push: () => {
          throttle.push();
        },
        finish: (): Promise<void> => {
          throttle.cancel();
          const t = turnOf(rt, assistantId);
          if (!t) return Promise.resolve();
          const final = finalPatch(t);
          return persist(rt.key, () => api.updateMessage(assistantId, final));
        },
      };
    },

    /** Records the provider and model a chat is used with (stored once the chat exists). */
    bindModel(key: string, providerId: string, model: string): void {
      const s = sessionOf(key);
      if (!s || (s.providerId === providerId && s.model === model)) return;
      const wasBound = s.providerId !== null;
      patch(key, { providerId, model });
      if (wasBound) void persist(key, (id) => api.updateConversationModel(id, providerId, model).then(deps.onSummary));
    },

    saveSummary(key: string, summary: Summary | null): Promise<void> {
      return persist(key, (id) => api.setContextSummary(id, summary));
    },

    saveLeaf(key: string, leafId: string): Promise<void> {
      return persist(key, (id) => api.setActiveLeaf(id, leafId));
    },

    /**
     * Sets the automatic title of the chat of `rt` (the store keeps a title the user set). Works
     * after the chat was left and forgotten (H3): it goes through the chat's own queue, and the open
     * chat, if any, and the list show the stored title.
     */
    saveAutoTitle(rt: Runtime, title: string): Promise<void> {
      return enqueue(
        rt,
        async (id) => {
          const summary = await api.setAutoTitle(id, title);
          const open = sessionFor(store.get(), summary.id);
          if (open) patch(open.key, { title: summary.title, titleSource: summary.titleSource });
          deps.onSummary?.(summary);
        },
        false,
      );
    },

    /**
     * Reads a stored conversation into the session `key` (already added, `loading`). Writes still
     * queued for it (a reply that ended after its chat was left) finish first.
     */
    async load(
      key: string,
      conversationId: string,
      providerFor: (providerId: string) => TurnProvider | undefined,
    ): Promise<ConversationSummary | null> {
      const rt = byConversation.get(conversationId);
      if (rt) {
        rt.key = key;
        runtimes.set(key, rt);
        await rt.queue.idle();
        // The stored copy is what is shown now: writes may go on from it (unless the store is
        // unusable as a whole, which the next write finds out again).
        if (!rt.deleted) {
          rt.failed = false;
          rt.failure = null;
        }
      } else {
        runtime(key);
      }
      try {
        const conversation = await api.getConversation(conversationId);
        const tree = treeFromStored(conversation.messages, conversation.activeLeafId, providerFor);
        store.dispatch({ type: "tree", key, action: { type: "load", tree } });
        const { summary } = conversation;
        patch(key, {
          loading: false,
          loadError: null,
          summary: parseSummary(conversation.contextSummary),
          title: summary.title,
          titleSource: summary.titleSource,
          providerId: summary.providerId,
          model: summary.model,
          projectId: summary.projectId,
        });
        return summary;
      } catch (err) {
        patch(key, { loading: false, loadError: formatError(err) });
        return null;
      }
    },

    /** The session `key` was forgotten; its queued writes still run. */
    forget(key: string): void {
      runtimes.delete(key);
    },

    /** Resolves once every write queued so far for the conversation has ended (before an export). */
    idle(conversationId: string): Promise<void> {
      return byConversation.get(conversationId)?.queue.idle() ?? Promise.resolve();
    },

    /**
     * Deletes a conversation with `remove` (M2): new writes are dropped from now on, writes already
     * queued end first, then it is deleted. If deleting fails, writing resumes; a chat that lost a
     * write meanwhile is marked as not saved.
     */
    async remove(conversationId: string, remove: () => Promise<unknown>): Promise<void> {
      const rt = byConversation.get(conversationId);
      if (!rt) {
        await remove();
        return;
      }
      rt.deleting = true;
      rt.dropped = false;
      // Read after the awaits: writes may have been dropped meanwhile.
      const lostWrite = (): boolean => rt.dropped && !rt.failed;
      try {
        await rt.queue.idle();
        await remove();
      } catch (err) {
        rt.deleting = false;
        if (lostWrite()) {
          rt.failed = true;
          rt.failure = "write";
          patch(rt.key, { saveError: "A change to this chat was not saved while it was being deleted" });
        }
        throw err;
      }
      rt.deleting = false;
      rt.deleted = true;
      rt.failed = true;
      byConversation.delete(conversationId);
    },

    /** The conversation was deleted (all chats at once): nothing more is written for it. */
    deleted(conversationId: string): void {
      const rt = byConversation.get(conversationId);
      if (rt) {
        rt.deleted = true;
        rt.failed = true;
      }
      byConversation.delete(conversationId);
    },
  };
}
