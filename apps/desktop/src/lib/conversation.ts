import { closeSteps, withStep } from "./tools";
import type { ChatEvent, ChatMessage, ImageAttachment, ProviderErrorCode, ProviderKind, ToolStep, Usage } from "./types";

/** An image on a sent message; the name is for display only and never sent. */
export interface TurnImage extends ImageAttachment {
  name: string;
  /** The small preview made when the image was attached (`data:` URL); never sent to a model. */
  thumb?: string;
}

/** A text file inlined into a sent message (ADR 0007). */
export interface TurnFile {
  name: string;
  text: string;
}

/** What a user message carries besides its typed text. */
export interface TurnAttachments {
  /** The typed text alone; `content` also holds the inlined files. */
  shown: string;
  files: TurnFile[];
  images: TurnImage[];
}

/** Which provider produced (or will produce) an assistant reply; remote ones carry a badge. */
export interface TurnProvider {
  name: string;
  remote: boolean;
  /** "Cloud" or "Network" for remote providers (see `providerBadge`). */
  badge?: "Cloud" | "Network";
}

/**
 * Where a reply's request went: the provider id plus its kind and host at that time (H1/H2 of the
 * part 3 review). Stored with the reply, so a chat is never moved to a provider that changed since
 * without the user's approval. `kind` and `host` are null when unknown (stored before they were kept).
 */
export interface TurnOrigin {
  providerId: string;
  kind: ProviderKind | null;
  host: string | null;
}

/** A message that joined a running reply, and the id of the tool step before it (0: none). */
export interface SteeredMessage {
  id: string;
  text: string;
  afterStep: number;
}

export interface Turn {
  id: string;
  role: "user" | "assistant";
  /**
   * The turn this one follows in the conversation tree (chapter 07 part 3); null for a first
   * message. Siblings (same parent) are alternative versions: edits and regenerated replies.
   */
  parentId?: string | null;
  provider?: TurnProvider;
  /** Assistant turns: where the request for this reply was sent. */
  origin?: TurnOrigin;
  content: string;
  /** Reasoning text (ADR 0006). Kept apart from `content` and never sent back to the model. */
  reasoning?: string;
  /** Tool calls of this reply (ADR 0014). Their results are not kept and never sent again. */
  steps?: ToolStep[];
  /** Messages of the user that joined this reply while it ran (ADR 0023). */
  steered?: SteeredMessage[];
  /** The model still wanted tools when the limit for one reply was reached. */
  toolLimit?: boolean;
  /** Values removed before sending this turn's request to a hosted provider. */
  redacted?: { count: number; kinds: string[] };
  /** Saved memories that were added to this turn's request. */
  memoryUsed?: number;
  /** `interrupted`: Sky ended while the reply was streaming (restored from the store). */
  status: "streaming" | "done" | "cancelled" | "error" | "interrupted";
  /** User turns only, and only when files or images were attached. */
  attachments?: TurnAttachments;
  error?: string;
  /** Provider error code of a failed turn, e.g. `contextLength`. */
  errorCode?: ProviderErrorCode;
  tokensPerSecond?: number;
  /** Token counts the provider reported for this reply (never estimates). */
  promptTokens?: number;
  completionTokens?: number;
}

export type Action =
  | {
      type: "send";
      userId: string;
      assistantId: string;
      content: string;
      attachments?: TurnAttachments;
      provider?: TurnProvider;
    }
  | { type: "event"; id: string; event: ChatEvent }
  /** The `chat` command resolved "completed": closes the turn if no `done` event arrived. */
  | { type: "finish"; id: string }
  | { type: "cancelled"; id: string }
  | { type: "failed"; id: string; error: string; code?: ProviderErrorCode }
  /** Replaces the trailing assistant turn with a new streaming one (same history is sent again). */
  | { type: "regenerate"; assistantId: string; provider?: TurnProvider }
  /**
   * Sends an edited user message: removes the turn `fromId` and everything after it, then adds the
   * new exchange, in one step. Until this happens an edit leaves the conversation untouched.
   */
  | {
      type: "edit";
      fromId: string;
      userId: string;
      assistantId: string;
      content: string;
      attachments?: TurnAttachments;
      provider?: TurnProvider;
    }
  | { type: "clear" };

export function reducer(turns: Turn[], action: Action): Turn[] {
  switch (action.type) {
    case "send":
      return [
        ...turns,
        {
          id: action.userId,
          role: "user",
          content: action.content,
          status: "done",
          ...(action.attachments && { attachments: action.attachments }),
        },
        {
          id: action.assistantId,
          role: "assistant",
          content: "",
          status: "streaming",
          ...(action.provider && { provider: action.provider }),
        },
      ];
    case "event":
      return update(turns, action.id, (t) => {
        if (t.status !== "streaming") return t;
        const ev = action.event;
        if (ev.type === "delta") return { ...t, content: t.content + ev.content };
        if (ev.type === "reasoning") return { ...t, reasoning: (t.reasoning ?? "") + ev.content };
        if (ev.type === "redacted") {
          const kinds = [...new Set([...(t.redacted?.kinds ?? []), ...ev.kinds])];
          return { ...t, redacted: { count: (t.redacted?.count ?? 0) + ev.count, kinds } };
        }
        if (ev.type === "toolStep") {
          const { id, tool, target, status, reason } = ev;
          return { ...t, steps: withStep(t.steps, { id, tool, target, status, ...(reason && { reason }) }) };
        }
        if (ev.type === "steered") {
          const { id, text } = ev;
          return { ...t, steered: [...(t.steered ?? []), { id, text, afterStep: t.steps?.at(-1)?.id ?? 0 }] };
        }
        if (ev.type === "memoryUsed") return { ...t, memoryUsed: ev.count };
        const tokensPerSecond = throughput(ev.usage);
        const promptTokens = ev.usage?.promptTokens;
        const completionTokens = ev.usage?.completionTokens;
        return {
          ...ended(t, "done"),
          ...(ev.finishReason === "toolLimit" && { toolLimit: true }),
          ...(tokensPerSecond !== undefined && { tokensPerSecond }),
          ...(typeof promptTokens === "number" && { promptTokens }),
          ...(typeof completionTokens === "number" && { completionTokens }),
        };
      });
    case "finish":
      return update(turns, action.id, (t) => (t.status === "streaming" ? ended(t, "done") : t));
    case "cancelled":
      return update(turns, action.id, (t) =>
        t.status === "streaming" ? ended(t, "cancelled") : t,
      );
    case "failed":
      return update(turns, action.id, (t) => ({
        ...ended(t, "error"),
        error: action.error,
        ...(action.code && { errorCode: action.code }),
      }));
    case "regenerate": {
      const last = turns[turns.length - 1];
      if (last?.role !== "assistant") return turns;
      return [
        ...turns.slice(0, -1),
        {
          id: action.assistantId,
          role: "assistant",
          content: "",
          status: "streaming",
          ...(action.provider && { provider: action.provider }),
        },
      ];
    }
    case "edit": {
      const index = turns.findIndex((t) => t.id === action.fromId);
      if (index < 0) return turns;
      return reducer(turns.slice(0, index), {
        type: "send",
        userId: action.userId,
        assistantId: action.assistantId,
        content: action.content,
        ...(action.attachments && { attachments: action.attachments }),
        ...(action.provider && { provider: action.provider }),
      });
    }
    case "clear":
      return [];
  }
}

/** A reply that is over; a tool step still open then was stopped with it. */
function ended(turn: Turn, status: "done" | "cancelled" | "error"): Turn {
  return { ...turn, status, ...(turn.steps && { steps: closeSteps(turn.steps) }) };
}

function update(turns: Turn[], id: string, fn: (t: Turn) => Turn): Turn[] {
  const next = turns.map((t) => (t.id === id ? fn(t) : t));
  return next.some((t, i) => t !== turns[i]) ? next : turns; // keep identity on no-ops so React can skip the render
}

/**
 * Generation speed in tokens per second. Prefers the model's own evaluation time, which
 * excludes model loading and prompt processing, and falls back to the total request time.
 */
export function throughput(usage: Usage | null): number | undefined {
  if (!usage?.completionTokens || usage.completionTokens <= 0) return undefined;
  const tokens = usage.completionTokens;
  const ms = [usage.evalDurationMs, usage.totalDurationMs].find((v) => v !== null && v > 0);
  return ms ? (tokens * 1000) / ms : undefined;
}

/** A message of the history together with the last turn it was built from. */
export interface HistoryEntry {
  message: ChatMessage;
  /** Id of the last turn that contributed to the message (a reply's id, or the newest merged question). */
  lastTurnId: string;
}

/**
 * Messages sent to the model: only `content` (and images of user messages), never reasoning.
 *
 * - A reply that failed or is empty is dropped together with the user message it answered.
 * - A cancelled or interrupted reply is dropped too, partial text included (a half sentence is not
 *   a reliable answer to build on), but the user message before it stays: the question was asked.
 * - What the user added while a reply ran counts as part of the question.
 * - A user message that is left without a reply is merged with the next one (joined by a blank
 *   line), so the history never contains two consecutive user turns.
 */
export function historyEntries(turns: Turn[]): HistoryEntry[] {
  const history: HistoryEntry[] = [];
  /** User messages waiting for a reply, oldest first. */
  let pending: Turn[] = [];
  const userMessage = (questions: Turn[]): ChatMessage => {
    const images = questions.flatMap((q) => q.attachments?.images ?? []).map(({ mimeType, data }) => ({ mimeType, data }));
    return {
      role: "user",
      content: questions.map((q) => q.content).join("\n\n"),
      ...(images.length > 0 && { images }),
    };
  };
  for (const t of turns) {
    if (t.role === "user") {
      pending.push(t);
      continue;
    }
    const question = pending.pop();
    if (question) {
      const added = (t.steered ?? []).map((s) => s.text);
      pending.push(added.length === 0 ? question : { ...question, content: [question.content, ...added].join("\n\n") });
    }
    // The question stays pending; a partial answer (stopped, or cut off by a crash) is not used.
    if (t.status === "cancelled" || t.status === "interrupted") continue;
    const usable = t.status !== "error" && t.content.trim() !== "";
    if (usable) {
      const last = pending[pending.length - 1];
      if (last) history.push({ message: userMessage(pending), lastTurnId: last.id });
      history.push({ message: { role: "assistant", content: t.content }, lastTurnId: t.id });
      pending = [];
    } else {
      pending.pop(); // the failed or empty reply takes its own question with it
    }
  }
  // Trailing user turns have no reply yet (the request being composed); keep them.
  const last = pending[pending.length - 1];
  if (last) history.push({ message: userMessage(pending), lastTurnId: last.id });
  return history;
}

export function toHistory(turns: Turn[]): ChatMessage[] {
  return historyEntries(turns).map((e) => e.message);
}

/** The history plus a new user message; merged into a trailing unanswered one (see `toHistory`). */
export function withUserMessage(
  history: readonly ChatMessage[],
  content: string,
  images: readonly ImageAttachment[] = [],
): ChatMessage[] {
  const last = history[history.length - 1];
  if (last?.role !== "user") {
    return [...history, { role: "user", content, ...(images.length > 0 && { images: [...images] }) }];
  }
  const merged = [...(last.images ?? []), ...images];
  return [
    ...history.slice(0, -1),
    { role: "user", content: `${last.content}\n\n${content}`, ...(merged.length > 0 && { images: merged }) },
  ];
}

/** The turns that are no longer changing: every turn except a reply that is still streaming. */
export function settledTurns(turns: readonly Turn[]): Turn[] {
  return turns.filter((t) => t.status !== "streaming");
}

/** Whether two lists hold the same items (by identity) in the same order. */
export function sameItems<T>(a: readonly T[], b: readonly T[]): boolean {
  return a.length === b.length && a.every((item, i) => item === b[i]);
}
