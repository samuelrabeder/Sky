import type { DraftFile, DraftImage } from "./composer";
import type { Summary } from "./compress";
import { EMPTY_TREE, treeReducer, type Tree, type TreeAction } from "./tree";
import type { Turn } from "./conversation";
import type { ProviderKind, TitleSource } from "./types";

/**
 * Open chats (chapter 07 part 3). Several conversations can be open at once: each keeps its own
 * tree, summary, notes and running request, so a reply keeps streaming (and being saved) while
 * another chat is shown. Pure state; the side effects live in App.
 */

export interface ActiveRequest {
  requestId: string;
  assistantId: string;
  /** "summarising": the request asks the model to summarise earlier messages (ADR 0007). */
  phase: "summarising" | "streaming";
  /** The model works with tools: a waiting message can join between two steps (`canSteer`). */
  steerable?: boolean;
}

/** What the composer hands over when the user sends. */
export interface Outgoing {
  typed: string;
  files: DraftFile[];
  images: DraftImage[];
}

/** A message that waits for the running reply, with the target the user saw when queueing it. */
export interface QueuedMessage {
  id: string;
  message: Outgoing;
  providerId: string;
  model: string;
  /** Handed to the running reply; it leaves the queue once the model has read it. */
  steering?: boolean;
}

/** The task folder of a chat, and the provider and model the user agreed to read for. */
export interface SessionTask {
  id: string;
  providerId: string;
  model: string;
}

/** Why queued messages wait for the user instead of being sent after the reply. */
export type QueueHold = "stopped" | "failed" | "changed" | "refused";

/** Most messages waiting in one chat. */
export const QUEUE_MAX = 10;

export interface Session {
  /** Local key. Equal to `conversationId` for chats opened from the store. */
  key: string;
  /** Id in the store; null until the first message created it, and always for temporary chats. */
  conversationId: string | null;
  /** Never saved; discarded when the user leaves it. */
  temporary: boolean;
  title: string;
  titleSource: TitleSource;
  /** Provider and model this chat was last used with (from the store, or the last request). */
  providerId: string | null;
  model: string | null;
  /** The project the chat belongs to: its instructions are sent with every request. */
  projectId: string | null;
  tree: Tree;
  /** ADR 0007: summary of earlier turns used instead of them in requests. */
  summary: Summary | null;
  active: ActiveRequest | null;
  /** The display of the running reply is paused. */
  paused: boolean;
  /** "N earlier messages were not sent" for the latest request. */
  contextNote: string | null;
  /** Why a request was not made. */
  sendError: string | null;
  /** Why this chat is not being saved (store read-only, failed write); null while saving works. */
  saveError: string | null;
  /** The user's choice about tools in this chat; null follows the model (see `toolsOffered`). */
  tools: boolean | null;
  /** ADR 0023: the folder this chat works in. In memory only, like the permission itself. */
  task: SessionTask | null;
  /** Messages to send once the running reply is complete, oldest first. In memory only. */
  queue: readonly QueuedMessage[];
  queueHeld: QueueHold | null;
  /** The chat is being read from the store. */
  loading: boolean;
  /** Reading it from the store failed. */
  loadError: string | null;
}

export function newSession(key: string, temporary = false): Session {
  return {
    key,
    conversationId: null,
    temporary,
    title: "",
    titleSource: "none",
    providerId: null,
    model: null,
    projectId: null,
    tree: EMPTY_TREE,
    summary: null,
    active: null,
    paused: false,
    contextNote: null,
    sendError: null,
    saveError: null,
    tools: null,
    task: null,
    queue: [],
    queueHeld: null,
    loading: false,
    loadError: null,
  };
}

export interface SessionsState {
  sessions: Readonly<Record<string, Session>>;
  currentKey: string;
}

export type SessionPatch = Partial<Omit<Session, "key" | "tree">>;

export type SessionsAction =
  /** Adds (or replaces) a session; `select` also shows it. */
  | { type: "add"; session: Session; select: boolean }
  | { type: "select"; key: string }
  /** Forgets a session. The current one cannot be removed (select another first). */
  | { type: "remove"; key: string }
  | { type: "tree"; key: string; action: TreeAction }
  | { type: "patch"; key: string; patch: SessionPatch };

export function initialSessions(key: string): SessionsState {
  return { sessions: { [key]: newSession(key) }, currentKey: key };
}

export function sessionsReducer(state: SessionsState, action: SessionsAction): SessionsState {
  switch (action.type) {
    case "add":
      return {
        sessions: { ...state.sessions, [action.session.key]: action.session },
        currentKey: action.select ? action.session.key : state.currentKey,
      };
    case "select":
      if (action.key === state.currentKey || !(action.key in state.sessions)) return state;
      return { ...state, currentKey: action.key };
    case "remove": {
      if (action.key === state.currentKey || !(action.key in state.sessions)) return state;
      const sessions = { ...state.sessions };
      // eslint-disable-next-line @typescript-eslint/no-dynamic-delete -- a record keyed by session
      delete sessions[action.key];
      return { ...state, sessions };
    }
    case "tree": {
      const session = state.sessions[action.key];
      if (!session) return state;
      const tree = treeReducer(session.tree, action.action);
      if (tree === session.tree) return state;
      return { ...state, sessions: { ...state.sessions, [action.key]: { ...session, tree } } };
    }
    case "patch": {
      const session = state.sessions[action.key];
      if (!session) return state;
      const entries = Object.entries(action.patch) as [keyof SessionPatch, unknown][];
      if (entries.every(([k, v]) => session[k] === v)) return state;
      return { ...state, sessions: { ...state.sessions, [action.key]: { ...session, ...action.patch } } };
    }
  }
}

/** The open session of a stored conversation, if any. */
export function sessionFor(state: SessionsState, conversationId: string): Session | undefined {
  return Object.values(state.sessions).find((s) => s.conversationId === conversationId);
}

/**
 * Sessions that can be forgotten: not shown, no running request, waiting message or task folder, and safely in the store (they are
 * read again when opened). Temporary and unsaved chats stay: memory is their only copy (a temporary
 * chat is discarded explicitly when the user leaves it, see App).
 */
export function collectable(state: SessionsState): string[] {
  return Object.values(state.sessions)
    .filter(
      (s) =>
        s.key !== state.currentKey &&
        s.active === null &&
        !s.loading &&
        !s.temporary &&
        s.task === null &&
        s.queue.length === 0 &&
        s.saveError === null &&
        (s.conversationId !== null || s.tree.turns.length === 0),
    )
    .map((s) => s.key);
}

/** Conversation ids with a reply running right now (for the history panel's indicator). */
export function streamingConversations(state: SessionsState): Set<string> {
  return new Set(
    Object.values(state.sessions)
      .filter((s) => s.active !== null && s.conversationId !== null)
      .map((s) => s.conversationId as string),
  );
}

/**
 * Open chats that exist only in memory (temporary, or not saved because the store failed), so the
 * history panel can still reach them. The shown chat is left out.
 */
export function memoryOnlySessions(state: SessionsState): Session[] {
  return Object.values(state.sessions).filter(
    (s) =>
      s.key !== state.currentKey &&
      s.tree.turns.length > 0 &&
      (s.temporary || s.saveError !== null),
  );
}

/**
 * Where a chat's earlier messages went (H1/H2 of the part 3 review): the provider id with its kind
 * and host at that time. `kind` and `host` are null when unknown (no fingerprint stored).
 */
export interface HeldWith {
  providerId: string;
  kind: ProviderKind | null;
  host: string | null;
}

/** A configured provider as it is now: where a request to it would go. */
export interface ProviderPoint {
  id: string;
  kind: ProviderKind;
  host: string | null;
}

/** The key of an approval to send a chat to a provider at a host (kept for this app run only). */
export function approvalKey(target: Pick<ProviderPoint, "id" | "host">): string {
  return `${target.id}|${target.host ?? ""}`;
}

/**
 * The provider the shown branch was held with: the fingerprint of the last reply on the active
 * path. A reply without one (or a path without replies) gives the chat's recorded provider with an
 * unknown kind and host; an empty path gives null.
 */
export function heldWith(path: readonly Turn[], chatProviderId: string | null): HeldWith | null {
  if (path.length === 0) return null;
  for (let i = path.length - 1; i >= 0; i--) {
    const turn = path[i];
    if (turn?.role !== "assistant") continue;
    if (turn.origin) return { providerId: turn.origin.providerId, kind: turn.origin.kind, host: turn.origin.host };
    break;
  }
  return chatProviderId === null ? null : { providerId: chatProviderId, kind: null, host: null };
}

/** Whether `held` is exactly the remote provider `target` (same id, still remote, same host). */
function sameRemote(held: HeldWith | null, target: ProviderPoint): boolean {
  return (
    held !== null &&
    held.kind === "remote" &&
    target.kind === "remote" &&
    held.providerId === target.id &&
    held.host === target.host
  );
}

/**
 * Why this chat's earlier messages must not be sent to `target` now, or null when they may:
 * - "remote": the target is remote and is neither the remote provider and host the chat was held
 *   with nor approved for this app run (a provider that became remote or moved to another host
 *   counts as new: H2);
 * - "kind": the chat was held with a remote provider that still exists and the target is local
 *   (the same rule as the picker: switching kinds starts a new chat). A chat whose remote
 *   provider was removed may continue locally.
 * The comparison uses the stored fingerprint, never the provider's current kind.
 */
export function sendConflict(
  turnCount: number,
  held: HeldWith | null,
  heldTarget: ProviderPoint | undefined,
  target: ProviderPoint,
  approved: ReadonlySet<string>,
): "remote" | "kind" | null {
  if (turnCount === 0) return null;
  if (target.kind === "remote") {
    return approved.has(approvalKey(target)) || sameRemote(held, target) ? null : "remote";
  }
  return held?.kind === "remote" && heldTarget !== undefined ? "kind" : null;
}

/**
 * What to do with the chat's own provider when a chat is shown (H1):
 * - "adopt": select it (a local provider the chat was held with at the same host, or with an
 *   unknown fingerprint; a remote one only when approved for this app run or already selected and
 *   allowed);
 * - "confirm": leave the selection alone and ask ("Continue with X?");
 * - "none": nothing to adopt (no provider recorded, the provider was removed, or an empty chat
 *   recorded with a remote provider: Sky never switches to one by itself).
 */
export function adoptDecision(input: {
  turnCount: number;
  held: HeldWith | null;
  /** The chat's provider as it is now (from `held`, else the recorded one); undefined if removed. */
  target: ProviderPoint | undefined;
  selectedId: string;
  approved: ReadonlySet<string>;
}): "adopt" | "confirm" | "none" {
  const { turnCount, held, target, selectedId, approved } = input;
  if (!target) return "none";
  if (turnCount === 0 || held === null) return target.kind === "local" ? "adopt" : "none";
  // Already selected and allowed to receive this chat: nothing switches.
  if (target.id === selectedId && sendConflict(turnCount, held, target, target, approved) === null) return "adopt";
  if (target.kind === "local") {
    return held.kind === null || (held.kind === "local" && held.host === target.host) ? "adopt" : "confirm";
  }
  return approved.has(approvalKey(target)) ? "adopt" : "confirm";
}

/**
 * Whether the "Continue with X?" note shows for the shown chat: the chat has a branch, its
 * provider still exists, and either opening it asked for confirmation (`raised`) or sending to the
 * selected provider is refused.
 */
export function heldPromptShown(input: {
  turnCount: number;
  held: HeldWith | null;
  heldTarget: ProviderPoint | undefined;
  selected: ProviderPoint | undefined;
  approved: ReadonlySet<string>;
  raised: boolean;
}): boolean {
  const { turnCount, held, heldTarget, selected, approved, raised } = input;
  if (turnCount === 0 || held === null || !heldTarget) return false;
  if (raised) return true;
  return selected !== undefined && sendConflict(turnCount, held, heldTarget, selected, approved) !== null;
}

/** A tiny synchronous store: `get` always returns the latest state, also right after `dispatch`. */
export interface Store<S, A> {
  get: () => S;
  dispatch: (action: A) => void;
  subscribe: (listener: () => void) => () => void;
}

export function createStore<S, A>(reduce: (state: S, action: A) => S, initial: S): Store<S, A> {
  let state = initial;
  const listeners = new Set<() => void>();
  return {
    get: () => state,
    dispatch(action) {
      const next = reduce(state, action);
      if (next === state) return;
      state = next;
      for (const listener of [...listeners]) listener();
    },
    subscribe(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
  };
}
