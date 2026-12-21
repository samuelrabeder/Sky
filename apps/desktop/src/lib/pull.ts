import type { Catalog } from "../i18n/catalog";
import type { PullEvent } from "./types";

type PullText = Catalog["models"]["pull"];

/** Aggregated state of one model pull. Ollama reports progress per downloaded layer (digest). */
export interface PullProgress {
  /** Latest status line from the server, e.g. "pulling manifest" or "verifying sha256 digest". */
  status: string;
  /** Bytes per layer, keyed by digest. */
  layers: Readonly<Record<string, { total: number; completed: number }>>;
  /** Highest whole percent shown so far; the displayed value never goes below it. */
  peakPercent: number | null;
  finished: boolean;
}

/** Status before the server reported anything; shown as `t.models.pull.starting` (see `pullStatus`). */
export const PULL_STARTING = "Starting…";
/** Status once the pull finished; shown as `t.models.pull.done`. */
export const PULL_DONE = "Done";

export const initialPullProgress: PullProgress = { status: PULL_STARTING, layers: {}, peakPercent: null, finished: false };

const nonNegative = (n: number | null): n is number => n !== null && Number.isFinite(n) && n >= 0;

/** Folds one event into the progress. Pure; never mutates its input. */
export function applyPullEvent(progress: PullProgress, event: PullEvent): PullProgress {
  if (event.type === "done") return { ...progress, status: PULL_DONE, finished: true };
  let layers = progress.layers;
  if (event.digest !== null && nonNegative(event.total)) {
    const previous = layers[event.digest];
    const reported = nonNegative(event.completed) ? event.completed : 0;
    // A layer never goes backwards (a coalesced or re-sent event may carry an older value).
    const completed = Math.max(previous?.completed ?? 0, reported);
    layers = { ...layers, [event.digest]: { total: event.total, completed: Math.min(completed, event.total) } };
  }
  const status = event.status.trim() === "" ? progress.status : event.status.trim();
  // A newly announced layer raises the total and would lower the ratio: keep the highest value.
  const current = rawPercent({ ...progress, layers });
  const peakPercent = current === null ? progress.peakPercent : Math.max(progress.peakPercent ?? 0, current);
  return { ...progress, status, layers, peakPercent };
}

export interface PullTotals {
  completed: number;
  total: number;
}

/** Bytes done and expected over all layers seen so far; null before any layer reported a size. */
export function pullTotals(progress: PullProgress): PullTotals | null {
  let completed = 0;
  let total = 0;
  for (const layer of Object.values(progress.layers)) {
    completed += layer.completed;
    total += layer.total;
  }
  return total > 0 ? { completed, total } : null;
}

function rawPercent(progress: PullProgress): number | null {
  const totals = pullTotals(progress);
  if (!totals) return null;
  return Math.max(0, Math.min(100, Math.floor((totals.completed / totals.total) * 100)));
}

/**
 * 0-100 (whole percent), or null while the size is unknown (e.g. while fetching the manifest).
 * Monotonic: it never goes back, even when a further layer is announced after the first ones.
 */
export function pullPercent(progress: PullProgress): number | null {
  if (progress.finished) return 100;
  const current = rawPercent(progress);
  if (current === null) return progress.peakPercent;
  return Math.max(current, progress.peakPercent ?? 0);
}

/**
 * The status line to show: Sky's own "Starting…" and "Done" in the language of `t`, the server's
 * status lines as received.
 */
export function pullStatus(progress: PullProgress, t: PullText): string {
  if (progress.finished) return t.done;
  return progress.status === PULL_STARTING ? t.starting : progress.status;
}

/** Text for a download that belongs to another provider than the one being shown. */
export function describeOtherPull(
  phase: "running" | "completed" | "cancelled" | "failed",
  model: string,
  providerName: string,
  t: PullText,
): string {
  switch (phase) {
    case "running":
      return t.otherRunning(model, providerName);
    case "completed":
      return t.otherCompleted(model, providerName);
    case "cancelled":
      return t.otherCancelled(model, providerName);
    case "failed":
      return t.otherFailed(model, providerName);
  }
}

/**
 * Text for a screen reader live region. It changes only when the status changes or the percentage
 * crosses a 10 % step, so it is not read out on every network chunk.
 */
export function pullAnnouncement(progress: PullProgress, t: PullText): string {
  const percent = pullPercent(progress);
  const status = pullStatus(progress, t);
  if (percent === null || progress.finished) return status;
  return t.statusPercent(status, Math.floor(percent / 10) * 10);
}

const MODEL_NAME = /^[A-Za-z0-9._:/@+-]+$/;

/**
 * Same rule as the backend (ADR 0005): 1-200 characters from `[A-Za-z0-9._:/@+-]`, no leading `/`
 * or `-`, no `..`. Returns a message, or null when the name is acceptable. The backend validates
 * again; this only saves a round trip.
 */
export function validateModelName(raw: string, t: PullText): string | null {
  const name = raw.trim();
  if (name === "") return t.nameEmpty;
  if (name.length > 200) return t.nameTooLong(200);
  if (!MODEL_NAME.test(name)) return t.nameCharacters;
  if (name.startsWith("/") || name.startsWith("-")) return t.nameStart;
  if (name.includes("..")) return t.nameDots;
  return null;
}
