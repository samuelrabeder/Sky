import type { ProviderKind } from "./types";

/** Remote providers are checked at most this often when the window regains focus. */
export const REMOTE_FOCUS_INTERVAL_MS = 60_000;

export type FocusRefresh = "full" | "status" | "none";

/**
 * What to refresh when the window gains focus. Local providers re-read status and models. A
 * remote provider is never asked for its model list on focus (it may be billed or rate limited):
 * only its status, and at most once per interval.
 */
export function focusRefreshMode(
  kind: ProviderKind | null | undefined,
  lastStatusAt: number,
  now: number,
  intervalMs: number = REMOTE_FOCUS_INTERVAL_MS,
): FocusRefresh {
  if (kind !== "remote") return "full";
  return now - lastStatusAt >= intervalMs ? "status" : "none";
}
