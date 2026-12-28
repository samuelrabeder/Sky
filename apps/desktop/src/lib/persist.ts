import { composeMessage, displayName, utf8Length, type TextFile } from "./attachments";
import type { Summary } from "./compress";
import { throughput, type Turn, type TurnAttachments, type TurnOrigin, type TurnProvider } from "./conversation";
import type { SteeredMessage } from "./conversation";
import { parseSteered, parseSteps, storableSteps } from "./tools";
import { initialLeaf, type Tree } from "./tree";
import type {
  MessagePatch,
  MessageStatus,
  NewMessage,
  ProviderErrorCode,
  ProviderKind,
  StoredFile,
  StoredMessage,
  ToolStep,
  Usage,
} from "./types";

/**
 * Mapping between the UI's turns and the conversation store (chapter 07 part 3), plus the small
 * scheduling helpers used to save streaming replies. Pure apart from the timers handed in.
 */

/** Partial content of a streaming reply is saved at most this often. */
export const PERSIST_INTERVAL_MS = 2000;

/**
 * What the frontend keeps in a message's opaque `usage` column: the reported token counts and the
 * notes shown under a reply, so a stored reply reads the same after a restart.
 */
export interface StoredUsage {
  promptTokens?: number;
  completionTokens?: number;
  tokensPerSecond?: number;
  redacted?: { count: number; kinds: string[] };
  memoryUsed?: number;
  errorCode?: ProviderErrorCode;
  /** Tool calls of the reply, without their results. */
  steps?: ToolStep[];
  /** Messages of the user that joined the reply. */
  steered?: SteeredMessage[];
  toolLimit?: boolean;
  /**
   * Where the request for this reply went: the provider's kind and host at that time (no schema
   * change: it lives in the opaque `usage` JSON). Compared with the provider when a chat is opened.
   */
  provider?: { kind: ProviderKind; host: string | null };
}

export function toStoredStatus(status: Turn["status"]): MessageStatus {
  return status === "done" ? "complete" : status;
}

export function fromStoredStatus(status: MessageStatus): Turn["status"] {
  return status === "complete" ? "done" : status;
}

function storedUsage(turn: Turn): StoredUsage | undefined {
  const usage: StoredUsage = {
    ...(turn.promptTokens !== undefined && { promptTokens: turn.promptTokens }),
    ...(turn.completionTokens !== undefined && { completionTokens: turn.completionTokens }),
    ...(turn.tokensPerSecond !== undefined && { tokensPerSecond: turn.tokensPerSecond }),
    ...(turn.redacted && { redacted: turn.redacted }),
    ...(turn.memoryUsed !== undefined && { memoryUsed: turn.memoryUsed }),
    ...(turn.errorCode && { errorCode: turn.errorCode }),
    ...(turn.steps && turn.steps.length > 0 && { steps: storableSteps(turn.steps) }),
    ...(turn.steered && turn.steered.length > 0 && { steered: turn.steered }),
    ...(turn.toolLimit && { toolLimit: true }),
    ...(turn.origin?.kind && { provider: { kind: turn.origin.kind, host: turn.origin.host } }),
  };
  return Object.keys(usage).length > 0 ? usage : undefined;
}

const finiteNumber = (v: unknown): v is number => typeof v === "number" && Number.isFinite(v);

/** Reads `StoredUsage` back; anything malformed is dropped field by field. */
export function parseStoredUsage(raw: unknown): StoredUsage {
  if (typeof raw !== "object" || raw === null) return {};
  const r = raw as Record<string, unknown>;
  const out: StoredUsage = {};
  if (finiteNumber(r.promptTokens)) out.promptTokens = r.promptTokens;
  if (finiteNumber(r.completionTokens)) out.completionTokens = r.completionTokens;
  if (finiteNumber(r.tokensPerSecond)) out.tokensPerSecond = r.tokensPerSecond;
  // A raw provider `Usage` (another writer) still gives the speed.
  if (out.tokensPerSecond === undefined && finiteNumber(r.completionTokens)) {
    const speed = throughput({
      promptTokens: finiteNumber(r.promptTokens) ? r.promptTokens : null,
      completionTokens: r.completionTokens,
      totalDurationMs: finiteNumber(r.totalDurationMs) ? r.totalDurationMs : null,
      evalDurationMs: finiteNumber(r.evalDurationMs) ? r.evalDurationMs : null,
    } satisfies Usage);
    if (speed !== undefined) out.tokensPerSecond = speed;
  }
  const red: unknown = r.redacted;
  if (typeof red === "object" && red !== null) {
    const { count, kinds } = red as Record<string, unknown>;
    if (finiteNumber(count) && Array.isArray(kinds)) {
      out.redacted = { count, kinds: kinds.filter((k): k is string => typeof k === "string") };
    }
  }
  if (finiteNumber(r.memoryUsed) && r.memoryUsed > 0) out.memoryUsed = r.memoryUsed;
  if (typeof r.errorCode === "string" && r.errorCode !== "") out.errorCode = r.errorCode as ProviderErrorCode;
  const steps = parseSteps(r.steps);
  if (steps.length > 0) out.steps = steps;
  const steered = parseSteered(r.steered);
  if (steered.length > 0) out.steered = steered;
  if (r.toolLimit === true) out.toolLimit = true;
  const provider: unknown = r.provider;
  if (typeof provider === "object" && provider !== null) {
    const { kind, host } = provider as Record<string, unknown>;
    if ((kind === "local" || kind === "remote") && (host === null || typeof host === "string")) {
      out.provider = { kind, host };
    }
  }
  return out;
}

/** The new user message as it goes to `append_message`. */
export function userMessage(turn: Turn): NewMessage {
  const files: StoredFile[] = (turn.attachments?.files ?? []).map((f) => ({ name: f.name, bytes: utf8Length(f.text) }));
  const images = (turn.attachments?.images ?? []).map(({ mimeType, data, thumb }) => ({
    mimeType,
    data,
    ...(thumb !== undefined && { thumb }),
  }));
  return {
    id: turn.id,
    parentId: turn.parentId ?? null,
    role: "user",
    content: turn.content,
    ...(files.length > 0 && { files }),
    ...(images.length > 0 && { images }),
    status: "complete",
  };
}

/**
 * A reply as it goes to `append_message`: usually new and still empty (streaming), or a finished
 * one saved later from memory. Its usage carries the provider fingerprint from the start.
 */
export function assistantMessage(turn: Turn, providerId: string | null, model: string | null): NewMessage {
  const usage = storedUsage(turn);
  return {
    id: turn.id,
    parentId: turn.parentId ?? null,
    role: "assistant",
    content: turn.content,
    ...(turn.reasoning !== undefined && { reasoning: turn.reasoning }),
    status: toStoredStatus(turn.status),
    ...(turn.error !== undefined && { error: turn.error }),
    ...(providerId !== null && providerId !== "" && { providerId }),
    ...(model !== null && model !== "" && { model }),
    ...(usage && { usage }),
  };
}

/** The final state of a reply, for `update_message`. */
export function finalPatch(turn: Turn): MessagePatch {
  const usage = storedUsage(turn);
  return {
    content: turn.content,
    ...(turn.reasoning !== undefined && { reasoning: turn.reasoning }),
    status: toStoredStatus(turn.status),
    ...(turn.error !== undefined && { error: turn.error }),
    ...(usage && { usage }),
  };
}

/**
 * Splits stored content back into the typed text and the inlined files, using the stored file
 * names and sizes. Only accepted when composing the parts again gives exactly the stored content;
 * otherwise null (the message is then shown and edited as one text).
 */
export function splitComposed(content: string, files: readonly StoredFile[]): { typed: string; files: TextFile[] } | null {
  if (files.length === 0) return null;
  let rest = content;
  const found: TextFile[] = [];
  for (let i = files.length - 1; i >= 0; i--) {
    const meta = files[i];
    if (!meta) return null;
    const marker = `File: ${displayName(meta.name)}\n`;
    let at = rest.lastIndexOf(marker);
    while (at > 0 && !rest.startsWith("\n\n", at - 2)) at = rest.lastIndexOf(marker, at - 1);
    if (at < 0) return null;
    const block = rest.slice(at + marker.length);
    const fenceEnd = block.indexOf("\n");
    const fence = /^`+/.exec(block)?.[0];
    if (!fence || fenceEnd < 0 || !block.endsWith(fence)) return null;
    const body = block.slice(fenceEnd + 1, block.length - fence.length);
    const text = utf8Length(body) === meta.bytes ? body : body.endsWith("\n") ? body.slice(0, -1) : body;
    found.unshift({ name: meta.name, text });
    rest = at === 0 ? "" : rest.slice(0, at - 2);
  }
  const typed = rest;
  return composeMessage(typed, found) === content ? { typed, files: found } : null;
}

function storedAttachments(message: StoredMessage): TurnAttachments | undefined {
  const files = message.files ?? [];
  const images = (message.images ?? []).map((img, i) => ({
    name: `Image ${i + 1}`,
    mimeType: img.mimeType,
    // Empty until loaded when a thumbnail stands in for the image (lib/lazyImages).
    data: img.data ?? "",
    ...(img.thumb !== undefined && { thumb: img.thumb }),
  }));
  if (files.length === 0 && images.length === 0) return undefined;
  const split = splitComposed(message.content, files);
  if (split) return { shown: split.typed, files: split.files, images };
  // The files cannot be told apart from the text: show the whole text and no file chips (an edit
  // then works on that text, so nothing is lost).
  return { shown: message.content, files: [], images };
}

/**
 * Turns of a stored conversation. System messages are not turns (the system prompt comes from the
 * settings); a turn whose parent is one of them is attached to that message's parent instead.
 */
export function treeFromStored(
  messages: readonly StoredMessage[],
  activeLeafId: string | null,
  providerFor: (providerId: string) => TurnProvider | undefined,
): Tree {
  const skipped = new Map<string, string | null>();
  for (const m of messages) if (m.role === "system") skipped.set(m.id, m.parentId);
  const parentFor = (id: string | null): string | null => {
    let current = id;
    const seen = new Set<string>();
    while (current !== null && skipped.has(current) && !seen.has(current)) {
      seen.add(current);
      current = skipped.get(current) ?? null;
    }
    return current;
  };
  const turns: Turn[] = [];
  for (const m of messages) {
    if (m.role === "system") continue;
    const base = { id: m.id, parentId: parentFor(m.parentId), content: m.content, status: fromStoredStatus(m.status) };
    if (m.role === "user") {
      const attachments = storedAttachments(m);
      turns.push({ ...base, role: "user", status: "done", ...(attachments && { attachments }) });
      continue;
    }
    const usage = parseStoredUsage(m.usage);
    const provider = m.providerId ? providerFor(m.providerId) : undefined;
    const origin: TurnOrigin | undefined = m.providerId
      ? { providerId: m.providerId, kind: usage.provider?.kind ?? null, host: usage.provider?.host ?? null }
      : undefined;
    turns.push({
      ...base,
      role: "assistant",
      ...(provider && { provider }),
      ...(origin && { origin }),
      ...(m.reasoning !== undefined && m.reasoning !== "" && { reasoning: m.reasoning }),
      ...(m.error !== undefined && { error: m.error }),
      ...(usage.errorCode && { errorCode: usage.errorCode }),
      ...(usage.redacted && { redacted: usage.redacted }),
      ...(usage.steps && { steps: usage.steps }),
      ...(usage.steered && { steered: usage.steered }),
      ...(usage.toolLimit && { toolLimit: true }),
      ...(usage.memoryUsed !== undefined && { memoryUsed: usage.memoryUsed }),
      ...(usage.promptTokens !== undefined && { promptTokens: usage.promptTokens }),
      ...(usage.completionTokens !== undefined && { completionTokens: usage.completionTokens }),
      ...(usage.tokensPerSecond !== undefined && { tokensPerSecond: usage.tokensPerSecond }),
    });
  }
  const leaf = activeLeafId === null ? null : parentFor(activeLeafId);
  return { turns, leafId: initialLeaf(turns, leaf) };
}

/** A stored compression summary, or null when it is missing or malformed. */
export function parseSummary(raw: unknown): Summary | null {
  if (typeof raw !== "object" || raw === null) return null;
  const r = raw as Record<string, unknown>;
  if (typeof r.text !== "string" || r.text === "") return null;
  if (!finiteNumber(r.covered) || !Number.isInteger(r.covered) || r.covered <= 0) return null;
  if (typeof r.signature !== "string") return null;
  if (r.afterTurnId !== null && typeof r.afterTurnId !== "string") return null;
  return { text: r.text, covered: r.covered, signature: r.signature, afterTurnId: r.afterTurnId };
}

/**
 * The summary to store after a request, or undefined to leave the stored one alone (M5): a summary
 * that does not apply to the branch being sent (another branch, an earlier edit) is kept, not
 * overwritten with null, so switching back still finds it.
 */
export function summaryToStore(existing: Summary | null, applied: Summary | null): Summary | undefined {
  return applied !== null && applied !== existing ? applied : undefined;
}

/** Runs tasks one after another; a failed task does not stop the next one. */
export interface SerialQueue {
  run: <T>(task: () => Promise<T>) => Promise<T>;
  /** Resolves once every task queued so far has ended. */
  idle: () => Promise<void>;
}

export function createSerialQueue(): SerialQueue {
  let tail: Promise<unknown> = Promise.resolve();
  return {
    run(task) {
      const result = tail.then(task);
      tail = result.catch(() => undefined);
      return result;
    },
    idle: () => tail.then(() => undefined),
  };
}

export interface Timers {
  now: () => number;
  set: (callback: () => void, ms: number) => unknown;
  clear: (handle: unknown) => void;
}

const realTimers: Timers = {
  now: () => Date.now(),
  set: (cb, ms) => setTimeout(cb, ms),
  clear: (h) => clearTimeout(h as number),
};

/**
 * Calls `run` at most once per `intervalMs` while `push` keeps being called: the first push runs
 * at once, later ones are folded into one trailing call. `cancel` drops a pending call (the caller
 * then writes the final state itself).
 */
export function createThrottle(run: () => void, intervalMs = PERSIST_INTERVAL_MS, timers: Timers = realTimers) {
  let last = -Infinity;
  let handle: unknown = null;
  const fire = () => {
    handle = null;
    last = timers.now();
    run();
  };
  return {
    push() {
      if (handle !== null) return;
      const wait = last + intervalMs - timers.now();
      if (wait <= 0) fire();
      else handle = timers.set(fire, wait);
    },
    cancel() {
      if (handle !== null) timers.clear(handle);
      handle = null;
    },
  };
}
