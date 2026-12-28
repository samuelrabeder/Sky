import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.fn<(cmd: string, args?: Record<string, unknown>) => Promise<unknown>>();
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (cmd: string, args?: Record<string, unknown>) => invoke(cmd, args),
  Channel: class {
    onmessage: (m: unknown) => void = () => undefined;
  },
}));

const { api } = await import("./api");
const { createPersistence } = await import("./chatPersistence");
const { createStore, initialSessions, newSession, sessionsReducer } = await import("./sessions");
import type { Timers } from "./persist";
import type { Turn } from "./conversation";
import type { ConversationSummary, StoredMessage } from "./types";

const summary = (id: string, extra: Partial<ConversationSummary> = {}): ConversationSummary => ({
  id,
  title: "",
  titleSource: "none",
  providerId: "ollama",
  model: "m",
  pinned: false,
  messageCount: 0,
  createdAt: 1,
  updatedAt: 1,
  projectId: null,
  ...extra,
});

function manualTimers() {
  let now = 0;
  const pending: { at: number; cb: () => void; id: number }[] = [];
  let next = 1;
  const timers: Timers = {
    now: () => now,
    set: (cb, ms) => {
      pending.push({ at: now + ms, cb, id: next });
      return next++;
    },
    clear: (h) => {
      const i = pending.findIndex((p) => p.id === h);
      if (i >= 0) pending.splice(i, 1);
    },
  };
  return {
    timers,
    advance(ms: number) {
      now += ms;
      for (const p of pending.filter((x) => x.at <= now)) {
        pending.splice(pending.indexOf(p), 1);
        p.cb();
      }
    },
  };
}

function setup(temporary = false) {
  const store = createStore(sessionsReducer, initialSessions("k"));
  if (temporary) store.dispatch({ type: "add", session: newSession("k", true), select: true });
  const clock = manualTimers();
  const onStoreReadOnly = vi.fn();
  const onSummary = vi.fn();
  const persistence = createPersistence({
    store,
    api,
    enabled: () => true,
    onStoreReadOnly,
    onSummary,
    timers: clock.timers,
  });
  /** Adds a question and its streaming reply to the chat, as App does before saving them. */
  const begin = (key = "k", parentId: string | null = null, n = 1) => {
    store.dispatch({
      type: "tree",
      key,
      action: { type: "send", parentId, userId: `u${n}`, assistantId: `a${n}`, content: `question ${n}` },
    });
    const turns = store.get().sessions[key]?.tree.turns ?? [];
    return {
      user: turns.find((t) => t.id === `u${n}`) as Turn,
      reply: turns.find((t) => t.id === `a${n}`) as Turn,
    };
  };
  return { store, persistence, clock, onStoreReadOnly, onSummary, begin };
}

/** Lets queued writes run. */
const settle = async () => {
  for (let i = 0; i < 20; i++) await Promise.resolve();
};

const calls = () => invoke.mock.calls.map(([cmd]) => cmd);
/** An IPC rejection as the backend sends it: `{ code, message }`. */
const ipcError = (code: string, message: string) => Object.assign(new Error(message), { code });
const like = (fields: object): unknown => expect.objectContaining(fields);

beforeEach(() => {
  invoke.mockReset();
  invoke.mockImplementation((cmd, args) => {
    if (cmd === "create_conversation") return Promise.resolve(summary("c1"));
    if (cmd === "append_message" || cmd === "update_message") return Promise.resolve({});
    if (cmd === "set_auto_title") return Promise.resolve(summary("c1", { title: args?.title as string, titleSource: "auto" }));
    if (cmd === "update_conversation_model") return Promise.resolve(summary("c1"));
    return Promise.resolve(null);
  });
});

describe("saving a chat", () => {
  it("creates the conversation, then appends the question and the streaming reply in order", async () => {
    const { store, persistence, begin, onSummary } = setup();
    const { user, reply } = begin();
    store.dispatch({ type: "patch", key: "k", patch: { providerId: "ollama", model: "m" } });
    await persistence.appendExchange("k", user, reply, "ollama", "m", "Be brief.");
    expect(invoke.mock.calls).toEqual([
      ["create_conversation", { providerId: "ollama", model: "m", systemPrompt: "Be brief." }],
      ["append_message", { conversationId: "c1", message: like({ id: "u1", parentId: null, role: "user", status: "complete" }) }],
      [
        "append_message",
        {
          conversationId: "c1",
          message: like({ id: "a1", parentId: "u1", role: "assistant", status: "streaming", providerId: "ollama", model: "m" }),
        },
      ],
    ]);
    expect(store.get().sessions.k?.conversationId).toBe("c1");
    expect(onSummary).toHaveBeenCalledWith(summary("c1"));
  });

  it("saves partial content at most every 2 s and the final state once", async () => {
    const { store, persistence, begin, clock } = setup();
    const { user, reply } = begin();
    void persistence.appendExchange("k", user, reply, "ollama", "m", null);
    const writer = persistence.streamWriter("k", "a1");
    const delta = (content: string) => {
      store.dispatch({ type: "tree", key: "k", action: { type: "event", id: "a1", event: { type: "delta", content } } });
      writer.push();
    };
    delta("Hel");
    await settle();
    delta("lo");
    delta(" there");
    await settle();
    const updates = () => invoke.mock.calls.filter(([cmd]) => cmd === "update_message");
    expect(updates()).toEqual([["update_message", { id: "a1", patch: { content: "Hel", status: "streaming" } }]]);
    clock.advance(2000);
    await settle();
    expect(updates()[1]).toEqual(["update_message", { id: "a1", patch: { content: "Hello there", status: "streaming" } }]);
    delta("!");
    store.dispatch({ type: "tree", key: "k", action: { type: "finish", id: "a1" } });
    await writer.finish();
    clock.advance(10_000);
    await settle();
    expect(updates()).toHaveLength(3);
    expect(updates()[2]).toEqual(["update_message", { id: "a1", patch: { content: "Hello there!", status: "complete" } }]);
  });

  it("finalises a stopped reply as cancelled", async () => {
    const { store, persistence, begin } = setup();
    const { user, reply } = begin();
    void persistence.appendExchange("k", user, reply, "ollama", "m", null);
    const writer = persistence.streamWriter("k", "a1");
    store.dispatch({ type: "tree", key: "k", action: { type: "cancelled", id: "a1" } });
    await writer.finish();
    expect(invoke.mock.calls.at(-1)).toEqual(["update_message", { id: "a1", patch: { content: "", status: "cancelled" } }]);
  });

  it("never writes a temporary chat", async () => {
    const { persistence, begin } = setup(true);
    const { user, reply } = begin();
    await persistence.appendExchange("k", user, reply, "ollama", "m", null);
    const writer = persistence.streamWriter("k", "a1");
    writer.push();
    await writer.finish();
    await persistence.saveLeaf("k", "a1");
    await persistence.saveSummary("k", null);
    await persistence.saveAutoTitle(persistence.runtime("k"), "T");
    persistence.bindModel("k", "cloud", "x");
    await settle();
    expect(invoke).not.toHaveBeenCalled();
  });

  it("records a model switch of a chat that was used before", async () => {
    const { store, persistence, begin } = setup();
    const { user, reply } = begin();
    persistence.bindModel("k", "ollama", "m");
    await persistence.appendExchange("k", user, reply, "ollama", "m", null);
    expect(calls()).not.toContain("update_conversation_model");
    persistence.bindModel("k", "ollama", "other");
    await settle();
    expect(invoke.mock.calls.at(-1)).toEqual(["update_conversation_model", { id: "c1", providerId: "ollama", model: "other" }]);
    expect(store.get().sessions.k?.model).toBe("other");
  });

  it("shows the stored automatic title (a user title wins in the store)", async () => {
    const { store, persistence, begin } = setup();
    const { user, reply } = begin();
    void persistence.appendExchange("k", user, reply, "ollama", "m", null);
    await persistence.saveAutoTitle(persistence.runtime("k"), "Bread baking");
    expect(store.get().sessions.k).toMatchObject({ title: "Bread baking", titleSource: "auto" });
  });

  it("saves the automatic title after the chat was left and forgotten (H3)", async () => {
    const { store, persistence, begin, onSummary } = setup();
    const { user, reply } = begin();
    void persistence.appendExchange("k", user, reply, "ollama", "m", null);
    const rt = persistence.runtime("k");
    store.dispatch({ type: "add", session: newSession("other"), select: true });
    store.dispatch({ type: "remove", key: "k" });
    persistence.forget("k");
    await persistence.saveAutoTitle(rt, "Bread baking");
    expect(invoke).toHaveBeenCalledWith("set_auto_title", { id: "c1", title: "Bread baking" });
    expect(onSummary).toHaveBeenLastCalledWith(like({ id: "c1", title: "Bread baking", titleSource: "auto" }));
    expect(store.get().sessions.k).toBeUndefined();
    expect(persistence.existing("k")).toBeUndefined();
    expect(persistence.existing(null, "c1")).toBe(rt);
    expect(persistence.existing("nope", "nope")).toBeUndefined();
    // Opened again meanwhile: the open chat shows it.
    store.dispatch({ type: "add", session: { ...newSession("c1"), conversationId: "c1" }, select: true });
    await persistence.saveAutoTitle(rt, "Sourdough");
    expect(store.get().sessions.c1).toMatchObject({ title: "Sourdough", titleSource: "auto" });
  });
});

describe("store failures", () => {
  it("keeps a chat in memory with a notice when the store is read-only, and stops writing", async () => {
    invoke.mockImplementation((cmd) =>
      cmd === "create_conversation"
        ? Promise.reject(new Error("unused"))
        : Promise.resolve(null),
    );
    invoke.mockImplementationOnce(() => Promise.reject(ipcError("storeReadOnly", "attempt to write a readonly database")));
    const { store, persistence, begin, onStoreReadOnly } = setup();
    const { user, reply } = begin();
    await persistence.appendExchange("k", user, reply, "ollama", "m", null);
    const notice = "Chats cannot be saved right now: attempt to write a readonly database";
    expect(store.get().sessions.k?.saveError).toBe(notice);
    expect(onStoreReadOnly).toHaveBeenCalledWith(notice);
    expect(persistence.storeError()).toBe(notice);
    // Listing still works on a read-only store; that does not make it writable.
    expect(persistence.storeUnavailable(null)).toBe(notice);
    invoke.mockClear();
    await persistence.streamWriter("k", "a1").finish();
    // Another chat does not even try once the store refused writes.
    store.dispatch({ type: "add", session: newSession("k2"), select: false });
    const second = begin("k2", null, 2);
    await persistence.appendExchange("k2", second.user, second.reply, "ollama", "m", null);
    expect(invoke).not.toHaveBeenCalled();
    expect(store.get().sessions.k2?.saveError).toBe(notice);
  });

  it("stops writing a chat after any failed write", async () => {
    invoke.mockImplementation((cmd) =>
      cmd === "create_conversation" ? Promise.resolve(summary("c1")) : Promise.reject(ipcError("ioError", "disk full")),
    );
    const { store, persistence, begin, onStoreReadOnly } = setup();
    const { user, reply } = begin();
    await persistence.appendExchange("k", user, reply, "ollama", "m", null);
    expect(store.get().sessions.k?.saveError).toBe("The file could not be saved: disk full");
    expect(onStoreReadOnly).not.toHaveBeenCalled();
    invoke.mockClear();
    await persistence.saveLeaf("k", "a1");
    expect(invoke).not.toHaveBeenCalled();
  });

  it("writes nothing more for a deleted conversation", async () => {
    const { persistence, begin } = setup();
    const { user, reply } = begin();
    await persistence.appendExchange("k", user, reply, "ollama", "m", null);
    persistence.deleted("c1");
    invoke.mockClear();
    await persistence.saveLeaf("k", "a1");
    expect(invoke).not.toHaveBeenCalled();
  });
});

describe("store availability", () => {
  it("refuses writes while the store is unusable, and writes those chats from memory once it is usable", async () => {
    const { store, persistence, begin } = setup();
    expect(persistence.storeUnavailable("Saved chats could not be listed.")).toBe("Saved chats could not be listed.");
    const { user, reply } = begin();
    await persistence.appendExchange("k", user, reply, "ollama", "m", "Be brief.");
    expect(invoke).not.toHaveBeenCalled();
    expect(store.get().sessions.k?.saveError).toBe("Saved chats could not be listed.");
    store.dispatch({ type: "tree", key: "k", action: { type: "event", id: "a1", event: { type: "delta", content: "Hi" } } });
    store.dispatch({ type: "tree", key: "k", action: { type: "finish", id: "a1" } });
    expect(persistence.storeUnavailable(null)).toBeNull();
    await settle();
    expect(store.get().sessions.k?.saveError).toBeNull();
    expect(invoke.mock.calls).toEqual([
      ["create_conversation", { providerId: undefined, model: undefined, systemPrompt: "Be brief." }],
      ["append_message", { conversationId: "c1", message: like({ id: "u1", role: "user" }) }],
      ["append_message", { conversationId: "c1", message: like({ id: "a1", content: "Hi", status: "complete" }) }],
      ["set_active_leaf", { conversationId: "c1", leafId: "a1" }],
    ]);
    invoke.mockClear();
    store.dispatch({ type: "add", session: newSession("k2"), select: false });
    const second = begin("k2", null, 2);
    await persistence.appendExchange("k2", second.user, second.reply, "ollama", "m", null);
    expect(calls()).toEqual(["create_conversation", "append_message", "append_message"]);
  });

  it("adds only what the store is missing when a stored chat is written again", async () => {
    const { store, persistence, begin } = setup();
    const first = begin();
    await persistence.appendExchange("k", first.user, first.reply, "ollama", "m", null);
    persistence.storeUnavailable("Down.");
    const second = begin("k", "a1", 2);
    await persistence.appendExchange("k", second.user, second.reply, "ollama", "m", null);
    expect(store.get().sessions.k?.saveError).toBe("Down.");
    invoke.mockClear();
    invoke.mockImplementation((cmd) =>
      cmd === "get_conversation"
        ? Promise.resolve({
            summary: summary("c1"),
            systemPrompt: null,
            contextSummary: null,
            activeLeafId: "a1",
            messages: [{ id: "u1" }, { id: "a1" }],
          })
        : Promise.resolve({}),
    );
    persistence.storeUnavailable(null);
    await settle();
    expect(calls()).toEqual(["get_conversation", "update_message", "append_message", "append_message", "set_active_leaf"]);
    expect(invoke.mock.calls[2]).toEqual(["append_message", { conversationId: "c1", message: like({ id: "u2", parentId: "a1" }) }]);
  });

  it("does not retry a chat whose own write failed, nor after a read-only store", async () => {
    invoke.mockImplementation((cmd) =>
      cmd === "create_conversation" ? Promise.resolve(summary("c1")) : Promise.reject(ipcError("invalidRequest", "too big")),
    );
    const { persistence, begin } = setup();
    const { user, reply } = begin();
    await persistence.appendExchange("k", user, reply, "ollama", "m", null);
    persistence.storeUnavailable("Down.");
    invoke.mockClear();
    persistence.storeUnavailable(null);
    await settle();
    expect(invoke).not.toHaveBeenCalled();
  });
});

describe("deleting", () => {
  it("waits for queued writes, drops new ones and deletes", async () => {
    let release: () => void = () => undefined;
    invoke.mockImplementation((cmd) => {
      if (cmd === "create_conversation") return Promise.resolve(summary("c1"));
      if (cmd === "update_message") return new Promise((resolve) => (release = () => resolve({})));
      return Promise.resolve({});
    });
    const { store, persistence, begin } = setup();
    const { user, reply } = begin();
    void persistence.appendExchange("k", user, reply, "ollama", "m", null);
    store.dispatch({ type: "tree", key: "k", action: { type: "finish", id: "a1" } });
    void persistence.streamWriter("k", "a1").finish();
    await settle();
    const del = vi.fn(() => api.deleteConversation("c1"));
    const removing = persistence.remove("c1", del);
    await settle();
    expect(del).not.toHaveBeenCalled();
    await persistence.saveLeaf("k", "a1");
    release();
    await removing;
    expect(calls().filter((c) => c === "set_active_leaf")).toEqual([]);
    expect(calls().at(-1)).toBe("delete_conversation");
    invoke.mockClear();
    await persistence.saveLeaf("k", "a1");
    expect(invoke).not.toHaveBeenCalled();
  });

  it("resumes writing when deleting fails, marking a chat that lost a write", async () => {
    const { store, persistence, begin } = setup();
    const { user, reply } = begin();
    await persistence.appendExchange("k", user, reply, "ollama", "m", null);
    const failing = persistence.remove("c1", () => Promise.reject(new Error("busy")));
    await expect(failing).rejects.toThrow("busy");
    invoke.mockClear();
    await persistence.saveLeaf("k", "a1");
    expect(calls()).toEqual(["set_active_leaf"]);
    let reject: (e: Error) => void = () => undefined;
    const second = persistence.remove("c1", () => new Promise((_, r) => (reject = r)));
    await settle();
    await persistence.saveLeaf("k", "a1");
    reject(new Error("busy"));
    await expect(second).rejects.toThrow("busy");
    expect(store.get().sessions.k?.saveError).toContain("not saved");
  });

  it("lets an export wait for the chat's queued writes", async () => {
    let release: () => void = () => undefined;
    invoke.mockImplementation((cmd) => {
      if (cmd === "create_conversation") return Promise.resolve(summary("c1"));
      if (cmd === "update_message") return new Promise((resolve) => (release = () => resolve({})));
      return Promise.resolve({});
    });
    const { store, persistence, begin } = setup();
    const { user, reply } = begin();
    void persistence.appendExchange("k", user, reply, "ollama", "m", null);
    store.dispatch({ type: "tree", key: "k", action: { type: "finish", id: "a1" } });
    void persistence.streamWriter("k", "a1").finish();
    await settle();
    let idle = false;
    void persistence.idle("c1").then(() => (idle = true));
    await settle();
    expect(idle).toBe(false);
    release();
    await settle();
    expect(idle).toBe(true);
    await persistence.idle("unknown");
  });
});

describe("opening a stored conversation", () => {
  const message = (m: Partial<StoredMessage> & Pick<StoredMessage, "id" | "role">): StoredMessage => ({
    conversationId: "c9",
    parentId: null,
    content: "",
    status: "complete",
    createdAt: 0,
    updatedAt: 0,
    ...m,
  });

  it("restores the tree, the active branch, the summary and interrupted replies", async () => {
    invoke.mockImplementation((cmd) =>
      cmd === "get_conversation"
        ? Promise.resolve({
            summary: summary("c9", { title: "Old chat", titleSource: "user" }),
            systemPrompt: null,
            contextSummary: { text: "S", covered: 2, signature: "x", afterTurnId: "a1" },
            activeLeafId: "a2",
            messages: [
              message({ id: "u1", role: "user", content: "q" }),
              message({ id: "a1", role: "assistant", parentId: "u1", content: "first" }),
              message({ id: "a2", role: "assistant", parentId: "u1", content: "par", status: "interrupted" }),
            ],
          })
        : Promise.resolve(null),
    );
    const { store, persistence } = setup();
    store.dispatch({ type: "add", session: { ...newSession("c9"), conversationId: "c9", loading: true }, select: true });
    const loaded = await persistence.load("c9", "c9", () => undefined);
    expect(loaded?.title).toBe("Old chat");
    const s = store.get().sessions.c9;
    expect(s).toMatchObject({ loading: false, title: "Old chat", titleSource: "user", summary: { text: "S", covered: 2 } });
    expect(s?.tree.leafId).toBe("a2");
    expect(s?.tree.turns.find((t) => t.id === "a2")?.status).toBe("interrupted");
    expect(invoke).toHaveBeenCalledWith("get_conversation", { id: "c9" });
  });

  it("writes again to a reopened conversation whose earlier write failed", async () => {
    invoke.mockImplementation((cmd) => {
      if (cmd === "create_conversation") return Promise.resolve(summary("c1"));
      if (cmd === "set_active_leaf") return Promise.reject(ipcError("ioError", "locked"));
      if (cmd === "get_conversation") {
        return Promise.resolve({ summary: summary("c1"), systemPrompt: null, contextSummary: null, activeLeafId: null, messages: [] });
      }
      return Promise.resolve({});
    });
    const { store, persistence, begin } = setup();
    const { user, reply } = begin();
    await persistence.appendExchange("k", user, reply, "ollama", "m", null);
    await persistence.saveLeaf("k", "a1");
    expect(persistence.runtime("k").failed).toBe(true);
    store.dispatch({ type: "add", session: newSession("other"), select: true });
    store.dispatch({ type: "remove", key: "k" });
    persistence.forget("k");
    store.dispatch({ type: "add", session: { ...newSession("c1"), conversationId: "c1", loading: true }, select: true });
    await persistence.load("c1", "c1", () => undefined);
    expect(persistence.runtime("c1").failed).toBe(false);
  });

  it("reports a missing conversation on the chat", async () => {
    invoke.mockImplementation(() => Promise.reject(ipcError("notFound", "")));
    const { store, persistence } = setup();
    store.dispatch({ type: "add", session: { ...newSession("gone"), conversationId: "gone", loading: true }, select: true });
    expect(await persistence.load("gone", "gone", () => undefined)).toBeNull();
    expect(store.get().sessions.gone).toMatchObject({ loading: false, loadError: "That chat no longer exists." });
  });

  it("waits for writes still queued for the conversation before reading it", async () => {
    let release: () => void = () => undefined;
    invoke.mockImplementation((cmd) => {
      if (cmd === "create_conversation") return Promise.resolve(summary("c1"));
      if (cmd === "update_message") return new Promise((resolve) => (release = () => resolve({})));
      if (cmd === "get_conversation") {
        return Promise.resolve({ summary: summary("c1"), systemPrompt: null, contextSummary: null, activeLeafId: null, messages: [] });
      }
      return Promise.resolve({});
    });
    const { store, persistence, begin } = setup();
    const { user, reply } = begin();
    void persistence.appendExchange("k", user, reply, "ollama", "m", null);
    store.dispatch({ type: "tree", key: "k", action: { type: "finish", id: "a1" } });
    void persistence.streamWriter("k", "a1").finish();
    await settle();
    // The chat was left and forgotten; now it is opened again from the history.
    store.dispatch({ type: "add", session: newSession("other"), select: true });
    store.dispatch({ type: "remove", key: "k" });
    persistence.forget("k");
    store.dispatch({ type: "add", session: { ...newSession("c1"), conversationId: "c1", loading: true }, select: true });
    const loading = persistence.load("c1", "c1", () => undefined);
    await settle();
    expect(calls()).not.toContain("get_conversation");
    release();
    await loading;
    expect(calls().indexOf("get_conversation")).toBeGreaterThan(calls().indexOf("update_message"));
  });
});

describe("conversation commands", () => {
  it("send camelCase arguments", async () => {
    await api.listConversations(500, 42);
    await api.listConversations(50, 42, "c7");
    await api.listConversations();
    await api.setActiveLeaf("c", "m");
    await api.renameConversation("c", "T");
    await api.setPinned("c", true);
    await api.setContextSummary("c", null);
    await api.deleteConversation("c");
    await api.deleteAllConversations();
    await api.searchConversations("rust", 50);
    await api.exportConversation("c", "json");
    expect(invoke.mock.calls).toEqual([
      ["list_conversations", { limit: 500, before: 42 }],
      ["list_conversations", { limit: 50, before: 42, beforeId: "c7" }],
      ["list_conversations", {}],
      ["set_active_leaf", { conversationId: "c", leafId: "m" }],
      ["rename_conversation", { id: "c", title: "T" }],
      ["set_pinned", { id: "c", pinned: true }],
      ["set_context_summary", { id: "c", summary: null }],
      ["delete_conversation", { id: "c" }],
      ["delete_all_conversations", undefined],
      ["search_conversations", { query: "rust", limit: 50 }],
      ["export_conversation", { id: "c", format: "json" }],
    ]);
  });
});
