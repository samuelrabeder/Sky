import type { ContextPlan } from "./context";

const KIND_LABELS: Record<string, string> = {
  privateKey: "private key",
  apiKey: "API key",
  cardNumber: "card number",
  password: "password",
};

/** "bearerToken" becomes "bearer token": kinds the UI does not know yet stay readable. */
export function humanizeKind(kind: string): string {
  return kind.replace(/([a-z0-9])([A-Z])/g, "$1 $2").toLowerCase();
}

/** "N values were removed before sending (kinds)" for a `redacted` event. */
export function redactionNotice(count: number, kinds: readonly string[]): string {
  const labels = [...new Set(kinds.map((k) => KIND_LABELS[k] ?? humanizeKind(k)))];
  const what = count === 1 ? "1 value was" : `${count} values were`;
  return labels.length > 0 ? `${what} removed before sending (${labels.join(", ")})` : `${what} removed before sending`;
}

/** Shown above the composer when earlier messages were left out of a request. */
export function contextNotice(dropped: number): string {
  return dropped === 1
    ? "1 earlier message was not sent (context estimate)"
    : `${dropped} earlier messages were not sent (context estimate)`;
}

/** The error for a request whose system prompt and newest message alone exceed the budget. */
export function tooLongNotice(plan: Extract<ContextPlan, { ok: false }>): string {
  return (
    `This message is too long for the model's context window: about ${plan.overBy} tokens over ` +
    `the estimated limit of ${plan.budget}. Shorten the message or the system prompt (estimate, not exact).`
  );
}

/** Shown above the composer when images of earlier messages were not sent to a model without vision. */
export function imagesOmittedNotice(omitted: number): string {
  return omitted === 1
    ? "1 image from earlier messages was not sent: this model has no vision"
    : `${omitted} images from earlier messages were not sent: this model has no vision`;
}

/** Shown in a chat that is kept in memory only because the store could not save it. */
export function unsavedNotice(reason: string): string {
  const text = reason.trim().replace(/[.\s]+$/, "");
  return `${text === "" ? "This chat could not be saved" : text}. This chat is kept in memory only until Sky closes.`;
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
): string {
  if (!held) {
    return `This chat was held with a provider that no longer exists. Start a new chat to send messages to ${at(target.name, target.host)}.`;
  }
  return (
    `This chat was held with ${at(held.name, held.host)}. Its messages are not sent to ` +
    `${at(target.name, target.host)} without your approval: continue with ${held.name}, or start a new chat.`
  );
}

/**
 * The question above the composer when a stored chat's provider is not used by itself:
 * "This chat was held with X (host). Continue there?", naming the new host if it moved.
 */
export function heldNotice(name: string, heldHost: string | null, nowHost: string | null): string {
  const where =
    nowHost === null || nowHost === heldHost
      ? ""
      : heldHost === null
        ? ` ${name} sends to ${nowHost}.`
        : ` ${name} now sends to ${nowHost}.`;
  return `This chat was held with ${at(name, heldHost)}.${where} Continue there?`;
}
