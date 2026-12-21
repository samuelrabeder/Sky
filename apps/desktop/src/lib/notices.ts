import type { Catalog } from "../i18n/catalog";
import type { ContextPlan } from "./context";

/** The catalogue area with the notice texts. */
export type NoticeText = Catalog["chat"]["notices"];

/** "bearerToken" becomes "bearer token": kinds the UI does not know yet stay readable. */
export function humanizeKind(kind: string): string {
  return kind.replace(/([a-z0-9])([A-Z])/g, "$1 $2").toLowerCase();
}

/** "N values were removed before sending (kinds)" for a `redacted` event. */
export function redactionNotice(count: number, kinds: readonly string[], t: NoticeText): string {
  const known: Record<string, string> = t.kinds;
  const labels = [...new Set(kinds.map((k) => known[k] ?? humanizeKind(k)))];
  return t.redacted(count, labels.join(", "));
}

/** Shown above the composer when earlier messages were left out of a request. */
export function contextNotice(dropped: number, t: NoticeText): string {
  return t.contextDropped(dropped);
}

/** The error for a request whose system prompt and newest message alone exceed the budget. */
export function tooLongNotice(plan: Extract<ContextPlan, { ok: false }>, t: NoticeText): string {
  return t.tooLong(plan.overBy, plan.budget);
}

/** Shown above the composer when images of earlier messages were not sent to a model without vision. */
export function imagesOmittedNotice(omitted: number, t: NoticeText): string {
  return t.imagesOmitted(omitted);
}

/**
 * Shown in a chat that is kept in memory only because the store could not save it. The store's
 * reason comes from Rust and stays as received.
 */
export function unsavedNotice(reason: string, t: NoticeText): string {
  return t.unsaved(reason.trim().replace(/[.\s]+$/, ""));
}

/** "Name (host)", or the name alone when the host is unknown. */
function at(name: string, host: string | null): string {
  return host ? `${name} (${host})` : name;
}

/**
 * Shown when sending would move a chat's earlier messages somewhere they were not sent before
 * without the user's approval (H1/H2). `held` is null when the chat's provider no longer exists.
 */
export function providerConflictNotice(
  held: { name: string; host: string | null } | null,
  target: { name: string; host: string | null },
  t: NoticeText,
): string {
  if (!held) return t.providerGone(at(target.name, target.host));
  return t.providerConflict(at(held.name, held.host), at(target.name, target.host), held.name);
}

/**
 * The question above the composer when a stored chat's provider is not used by itself:
 * "This chat was held with X (host). Continue there?", naming the new host if it moved.
 */
export function heldNotice(name: string, heldHost: string | null, nowHost: string | null, t: NoticeText): string {
  const held = at(name, heldHost);
  if (nowHost === null || nowHost === heldHost) return t.held(held);
  return heldHost === null ? t.heldSendsTo(held, name, nowHost) : t.heldNowSendsTo(held, name, nowHost);
}
