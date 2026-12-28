import type { Session, QueuedMessage } from "./sessions";
import type { FolderTask, ProviderEntry, TaskLevel, UndoneFile } from "./types";

/** Task folders (ADR 0023): the pure part of what the window shows and offers. */

/** The levels Sky offers, from the least to the most the model may do. */
export const LEVELS: readonly TaskLevel[] = ["plan", "ask", "acceptEdits"];

/** The last part of a path, on any system; the path itself for a root. */
export function folderName(path: string): string {
  return path.split(/[\\/]/).filter(Boolean).at(-1) ?? path;
}

/**
 * Who outside this computer gets what a task reads; null when it stays here. Mirrors `recipient` in
 * `src-tauri/src/features/chat`. The backend decides: a difference only leads to one more question.
 */
export function recipientOf(provider: Pick<ProviderEntry, "name" | "kind" | "endpoint">, model: string): string | null {
  if (provider.kind === "remote") {
    const host = URL.canParse(provider.endpoint) ? new URL(provider.endpoint).hostname : "";
    return host === "" ? provider.name : `${provider.name} (${host})`;
  }
  // A local Ollama also lists models that run on its operator's servers.
  return /[-:]cloud$/i.test(model.trim()) ? `${provider.name} (${model})` : null;
}

/** The new recipient the user has not agreed to for this task yet; null when nothing is open. */
export function newRecipient(task: FolderTask, now: string | null): string | null {
  return task.open && task.level !== null && now !== null && now !== task.recipient ? now : null;
}

/** Undo results in the groups the window reports. */
export function undoSummary(files: readonly UndoneFile[]): Record<UndoneFile["outcome"], string[]> {
  const of = (outcome: UndoneFile["outcome"]) => files.filter((f) => f.outcome === outcome).map((f) => f.path);
  return { restored: of("restored"), changed: of("changed"), failed: of("failed") };
}

/** Longest message, and most messages, that can join one reply: they are stored with it. */
export const STEER_MAX_CHARS = 2000;
export const STEER_MAX_COUNT = 8;

/**
 * Whether a waiting message can join the running reply instead: only text, only while the model works
 * with tools (it is read between two steps), and only for the model the user saw when queueing it.
 */
export function canSteer(session: Session, queued: QueuedMessage): boolean {
  const { active, tree } = session;
  if (!active?.steerable || queued.providerId !== session.providerId || queued.model !== session.model) return false;
  const { typed, files, images } = queued.message;
  if (files.length + images.length > 0 || typed.trim() === "" || typed.length > STEER_MAX_CHARS) return false;
  const joined = tree.turns.find((t) => t.id === active.assistantId)?.steered?.length ?? 0;
  const handedOver = session.queue.filter((q) => q.steering).length;
  return !queued.steering && joined + handedOver < STEER_MAX_COUNT;
}
