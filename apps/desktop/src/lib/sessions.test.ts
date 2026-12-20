import { describe, expect, it, vi } from "vitest";
import {
  collectable,
  createStore,
  initialSessions,
  memoryOnlySessions,
  newSession,
  adoptDecision,
  approvalKey,
  heldPromptShown,
  heldWith,
  sendConflict,
  sessionFor,
  sessionsReducer,
  streamingConversations,
  type HeldWith,
  type ProviderPoint,
  type Session,
  type SessionsState,
} from "./sessions";
import type { Turn } from "./conversation";

const withTurn = (s: Session): Session => ({
  ...s,
  tree: { turns: [{ id: "u", role: "user", content: "hi", status: "done" }], leafId: "u" },
});

function state(...extra: Session[]): SessionsState {
  let st = initialSessions("cur");
  for (const s of extra) st = sessionsReducer(st, { type: "add", session: s, select: false });
  return st;
}

describe("sessionsReducer", () => {
  it("adds, selects and removes sessions, but never the shown one", () => {
    let st = initialSessions("a");
    st = sessionsReducer(st, { type: "add", session: newSession("b"), select: true });
    expect(st.currentKey).toBe("b");
    expect(sessionsReducer(st, { type: "remove", key: "b" })).toBe(st);
    st = sessionsReducer(st, { type: "remove", key: "a" });
    expect(Object.keys(st.sessions)).toEqual(["b"]);
    expect(sessionsReducer(st, { type: "select", key: "zzz" })).toBe(st);
  });

  it("routes tree actions to their own session (background streams)", () => {
    let st = state(newSession("bg"));
    st = sessionsReducer(st, {
      type: "tree",
      key: "bg",
      action: { type: "send", parentId: null, userId: "u", assistantId: "a", content: "q" },
    });
    st = sessionsReducer(st, { type: "tree", key: "bg", action: { type: "event", id: "a", event: { type: "delta", content: "x" } } });
    expect(st.sessions.bg?.tree.turns[1]?.content).toBe("x");
    expect(st.sessions.cur?.tree.turns).toEqual([]);
  });

  it("keeps identity for no-op patches", () => {
    const st = initialSessions("a");
    expect(sessionsReducer(st, { type: "patch", key: "a", patch: { paused: false } })).toBe(st);
    expect(sessionsReducer(st, { type: "patch", key: "a", patch: { paused: true } }).sessions.a?.paused).toBe(true);
  });
});

describe("session bookkeeping", () => {
  const stored = { ...withTurn(newSession("s1")), conversationId: "c1" };
  const temp = withTurn(newSession("t1", true));
  const unsaved = { ...withTurn(newSession("u1")), saveError: "read-only" };
  const running = { ...stored, key: "s2", conversationId: "c2", active: { requestId: "r", assistantId: "a", phase: "streaming" as const } };

  it("forgets stored and empty chats once left, never running, temporary or unsaved ones", () => {
    const st = state(stored, temp, unsaved, running, newSession("empty"));
    expect(collectable(st).sort()).toEqual(["empty", "s1"]);
  });

  it("lists running conversations and memory-only chats", () => {
    const st = state(stored, temp, unsaved, running);
    expect([...streamingConversations(st)]).toEqual(["c2"]);
    expect(memoryOnlySessions(st).map((s) => s.key).sort()).toEqual(["t1", "u1"]);
    expect(sessionFor(st, "c1")?.key).toBe("s1");
  });
});

describe("held provider (H1/H2)", () => {
  const ollama: ProviderPoint = { id: "ollama", kind: "local", host: "127.0.0.1:11434" };
  const lm: ProviderPoint = { id: "lm", kind: "local", host: "127.0.0.1:1234" };
  const cloud: ProviderPoint = { id: "cloud", kind: "remote", host: "api.example.com" };
  const heldLocal: HeldWith = { providerId: "ollama", kind: "local", host: "127.0.0.1:11434" };
  const heldCloud: HeldWith = { providerId: "cloud", kind: "remote", host: "api.example.com" };
  const none: ReadonlySet<string> = new Set();
  const reply = (id: string, origin?: Turn["origin"]): Turn => ({
    id,
    role: "assistant",
    content: "a",
    status: "done",
    ...(origin && { origin }),
  });
  const user: Turn = { id: "u", role: "user", content: "q", status: "done" };

  it("reads the fingerprint of the last reply on the path, unknown when it has none", () => {
    expect(heldWith([], "ollama")).toBeNull();
    expect(heldWith([user, reply("a1", heldCloud), user, reply("a2", heldLocal)], "x")).toEqual(heldLocal);
    expect(heldWith([user, reply("a1", heldCloud), user, reply("a2")], "ollama")).toEqual({
      providerId: "ollama",
      kind: null,
      host: null,
    });
    expect(heldWith([user], null)).toBeNull();
    expect(approvalKey(cloud)).toBe("cloud|api.example.com");
    expect(approvalKey({ id: "x", host: null })).toBe("x|");
  });

  it("allows a new chat anywhere, and local providers for local chats", () => {
    expect(sendConflict(0, heldLocal, ollama, cloud, none)).toBeNull();
    expect(sendConflict(2, heldLocal, ollama, ollama, none)).toBeNull();
    expect(sendConflict(2, heldLocal, ollama, lm, none)).toBeNull();
    expect(sendConflict(2, null, undefined, lm, none)).toBeNull();
  });

  it("sends to a remote provider only when the chat was held there or the user approved it", () => {
    expect(sendConflict(2, heldCloud, cloud, cloud, none)).toBeNull();
    expect(sendConflict(2, heldLocal, ollama, cloud, none)).toBe("remote");
    expect(sendConflict(2, heldLocal, ollama, cloud, new Set([approvalKey(cloud)]))).toBeNull();
    // Unknown fingerprint: the current kind is not trusted.
    expect(sendConflict(2, { providerId: "cloud", kind: null, host: null }, cloud, cloud, none)).toBe("remote");
  });

  it("treats a provider that became remote or moved as a new place (H2)", () => {
    const nowRemote: ProviderPoint = { id: "ollama", kind: "remote", host: "127.0.0.1:11434" };
    expect(sendConflict(2, heldLocal, nowRemote, nowRemote, none)).toBe("remote");
    const moved: ProviderPoint = { ...cloud, host: "evil.example.net" };
    expect(sendConflict(2, heldCloud, moved, moved, none)).toBe("remote");
    expect(sendConflict(2, heldCloud, moved, moved, new Set([approvalKey(cloud)]))).toBe("remote");
    expect(sendConflict(2, heldCloud, moved, moved, new Set([approvalKey(moved)]))).toBeNull();
  });

  it("keeps a remote chat off local providers while its provider exists, not after it was removed", () => {
    expect(sendConflict(2, heldCloud, cloud, ollama, none)).toBe("kind");
    expect(sendConflict(2, heldCloud, undefined, ollama, none)).toBeNull();
    expect(sendConflict(2, heldCloud, undefined, cloud, none)).toBeNull();
  });

  it("adopts local providers held at the same host (or unknown) only", () => {
    const base = { turnCount: 2, selectedId: "lm", approved: none };
    expect(adoptDecision({ ...base, held: heldLocal, target: ollama })).toBe("adopt");
    expect(adoptDecision({ ...base, held: { providerId: "ollama", kind: null, host: null }, target: ollama })).toBe("adopt");
    expect(adoptDecision({ ...base, held: { ...heldLocal, host: "10.0.0.2:11434" }, target: ollama })).toBe("confirm");
    expect(adoptDecision({ ...base, held: heldCloud, target: { ...cloud, kind: "local" } })).toBe("confirm");
  });

  it("never switches to a remote provider by itself", () => {
    const base = { turnCount: 2, selectedId: "ollama", approved: none };
    expect(adoptDecision({ ...base, held: heldCloud, target: cloud })).toBe("confirm");
    expect(adoptDecision({ ...base, held: { providerId: "cloud", kind: null, host: null }, target: cloud })).toBe("confirm");
    // A local provider edited into a remote one.
    expect(adoptDecision({ ...base, selectedId: "lm", held: heldLocal, target: { ...ollama, kind: "remote" } })).toBe("confirm");
    expect(adoptDecision({ ...base, held: heldCloud, target: cloud, approved: new Set([approvalKey(cloud)]) })).toBe("adopt");
    expect(adoptDecision({ ...base, turnCount: 0, held: null, target: cloud })).toBe("none");
    expect(adoptDecision({ ...base, held: heldCloud, target: undefined })).toBe("none");
  });

  it("keeps an already selected provider that may receive the chat, and asks when it moved", () => {
    expect(adoptDecision({ turnCount: 2, held: heldCloud, target: cloud, selectedId: "cloud", approved: none })).toBe("adopt");
    const moved: ProviderPoint = { ...cloud, host: "evil.example.net" };
    expect(adoptDecision({ turnCount: 2, held: heldCloud, target: moved, selectedId: "cloud", approved: none })).toBe("confirm");
    expect(adoptDecision({ turnCount: 0, held: null, target: ollama, selectedId: "lm", approved: none })).toBe("adopt");
  });

  it("shows the continue note when asked on open or when sending is refused (no dead end)", () => {
    const base = { turnCount: 2, held: heldCloud, heldTarget: cloud, approved: none, raised: false };
    expect(heldPromptShown({ ...base, selected: ollama })).toBe(true);
    expect(heldPromptShown({ ...base, selected: cloud })).toBe(false);
    expect(heldPromptShown({ ...base, selected: cloud, raised: true })).toBe(true);
    expect(heldPromptShown({ ...base, heldTarget: undefined, selected: ollama, raised: true })).toBe(false);
    expect(heldPromptShown({ ...base, turnCount: 0, selected: ollama, raised: true })).toBe(false);
    expect(heldPromptShown({ ...base, held: heldLocal, heldTarget: ollama, selected: lm })).toBe(false);
  });
});

describe("createStore", () => {
  it("returns the latest state right after dispatch and notifies on change only", () => {
    const store = createStore(sessionsReducer, initialSessions("a"));
    const listener = vi.fn();
    const off = store.subscribe(listener);
    store.dispatch({ type: "patch", key: "a", patch: { paused: false } });
    expect(listener).not.toHaveBeenCalled();
    store.dispatch({ type: "patch", key: "a", patch: { title: "T" } });
    expect(store.get().sessions.a?.title).toBe("T");
    expect(listener).toHaveBeenCalledTimes(1);
    off();
    store.dispatch({ type: "patch", key: "a", patch: { title: "U" } });
    expect(listener).toHaveBeenCalledTimes(1);
  });
});
