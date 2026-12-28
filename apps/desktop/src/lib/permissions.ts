/**
 * Types and display logic for the permission system. The types mirror
 * `crates/sky-permissions` and `apps/desktop/src-tauri/src/permissions.rs`. Texts live in the
 * `permissions` catalogue area.
 */

import { catalogs, type Catalog } from "../i18n/catalog";
import type { FileChange } from "./diff";

export type Capability =
  | "screen.capture"
  | "screen.accessibility"
  | "audio.record"
  | "input.keyboard"
  | "input.mouse"
  | "app.launch"
  | "app.control"
  | "file.read"
  | "file.write"
  | "file.delete"
  | "shell.execute"
  | "clipboard.read"
  | "clipboard.write"
  | "network.remote"
  | "memory.read"
  | "memory.write"
  | "system.settings";

export type Risk = "low" | "medium" | "high" | "critical";

/** Stored decision. `allowSession` lives in memory only. */
export type Mode = "allowSession" | "allowAlways" | "askAlways" | "denyAlways";

export type Choice = "allowOnce" | "allowSession" | "allowAlways" | "deny" | "denyAlways";

export type Reason =
  | "grantAlways"
  | "grantSession"
  | "userOnce"
  | "userSession"
  | "userAlways"
  | "policyDeny"
  | "taskGrant"
  | "taskPlan"
  | "userDenied"
  | "userDeniedAlways"
  | "emergencyStop"
  | "timeout"
  | "tooManyPrompts"
  | "invalidRequest"
  | "cancelled"
  | "noPrompter";

export interface PendingPrompt {
  id: number;
  capability: Capability;
  /** `*`, `app:<id>`, `host:<name>`, `path:<absolute path>` or `other:<text>`. */
  scope: string;
  risk: Risk;
  source: string;
  /** Untrusted content (screen, web, files) led to this request. */
  tainted: boolean;
  summary: string;
  choices: Choice[];
  /** An "always ask" entry applies; remembering is not offered. */
  pinned: boolean;
  /** Who receives what is read, when that is not on this computer; the answer is then never remembered. */
  recipient: string | null;
  /** What a write would do to the file in `scope`; such a question is never remembered as allowed. */
  change: FileChange | null;
  requestedAtMs: number;
  timeoutSecs: number;
}

export interface PolicyView {
  capability: Capability;
  scope: string;
  mode: Mode;
  risk: Risk;
  createdAt: number;
}

export interface CapabilityInfo {
  id: Capability;
  risk: Risk;
  rememberable: boolean;
}

export interface PermissionOverview {
  capabilities: CapabilityInfo[];
  policies: PolicyView[];
  pending: PendingPrompt[];
  stopped: boolean;
  /** Global shortcut that triggers the emergency stop; null when none could be registered. */
  stopHotkey: string | null;
}

export interface AuditEntry {
  atMs: number;
  capability: Capability;
  scope: string;
  source: string;
  tainted: boolean;
  allowed: boolean;
  reason: Reason;
}

export type PromptEvent = { type: "prompt"; prompt: PendingPrompt } | { type: "stopped"; stopped: boolean }
  /** The question is over without an answer: withdrawn, or its time ran out. */
  | { type: "withdrawn"; id: number };

type PermissionsText = Catalog["permissions"];
const EN = catalogs.en.permissions;

/** Lookup that tolerates identifiers a newer backend may send. */
function lookup<T>(table: Record<string, T>, key: string): T | undefined {
  return (table as Partial<Record<string, T>>)[key];
}

/** Name of a capability (English unless `t` is given); an unknown id is shown as it is. */
export function capabilityLabel(c: Capability, t: PermissionsText = EN): string {
  return lookup(t.capabilities, c)?.label ?? c;
}

export function capabilityDescription(c: Capability, t: PermissionsText = EN): string {
  return lookup(t.capabilities, c)?.description ?? "";
}

/** English labels; prefer `t.permissions.risk` (and `choice`, `mode`) from the catalogue. */
export const RISK_LABEL: Record<Risk, string> = EN.risk;

export const CHOICE_LABEL: Record<Choice, string> = EN.choice;

export const MODE_LABEL: Record<Mode, string> = EN.mode;

export function reasonLabel(r: Reason, t: PermissionsText = EN): string {
  return lookup(t.reason, r) ?? r;
}

/** Human-readable form of a scope string. Unknown forms are shown as they are. */
export function describeScope(scope: string, t: PermissionsText = EN): string {
  if (scope === "*") return t.scope.everywhere;
  const colon = scope.indexOf(":");
  if (colon < 0) return scope;
  const kind = scope.slice(0, colon);
  const value = scope.slice(colon + 1);
  switch (kind) {
    case "app": {
      const [, server, tool] = /^integration:(?:mcp\.)?([^/]+)\/(.+)$/.exec(value) ?? [];
      if (server && tool) return t.scope.connectedTool(tool, server);
      return t.scope.app(value);
    }
    case "host":
      return t.scope.server(value);
    case "path":
      return value;
    default:
      return value;
  }
}

/**
 * What the capability-wide setting shows: the mode of the `*` entry, or "ask" when there is none
 * (asking is the default).
 */
export type DefaultChoice = "ask" | "allowAlways" | "askAlways" | "denyAlways" | "allowSession";

export function defaultMode(policies: PolicyView[], capability: Capability): DefaultChoice {
  const entry = policies.find((p) => p.capability === capability && p.scope === "*");
  return entry ? entry.mode : "ask";
}

/** Entries narrower than `*`, grouped by capability in the given capability order. */
export function scopedPolicies(
  policies: PolicyView[],
  order: Capability[],
): { capability: Capability; entries: PolicyView[] }[] {
  return order
    .map((capability) => ({
      capability,
      entries: policies.filter((p) => p.capability === capability && p.scope !== "*"),
    }))
    .filter((g) => g.entries.length > 0);
}

/** Order buttons from the safest to the most permissive so a hasty click is the cautious one. */
export function orderedChoices(choices: Choice[]): Choice[] {
  const order: Choice[] = ["deny", "denyAlways", "allowOnce", "allowSession", "allowAlways"];
  return order.filter((c) => choices.includes(c));
}

/** Seconds left before a question times out, never negative. */
export function secondsLeft(prompt: PendingPrompt, nowMs: number): number {
  const deadline = prompt.requestedAtMs + prompt.timeoutSecs * 1000;
  return Math.max(0, Math.ceil((deadline - nowMs) / 1000));
}

/** Applies a channel event to the list of waiting questions (oldest first, no duplicates). */
export function applyPromptEvent(
  state: { prompts: PendingPrompt[]; stopped: boolean },
  event: PromptEvent,
): { prompts: PendingPrompt[]; stopped: boolean } {
  if (event.type === "stopped") {
    return {
      prompts: event.stopped ? [] : state.prompts,
      stopped: event.stopped,
    };
  }
  if (event.type === "withdrawn") {
    const prompts = state.prompts.filter((p) => p.id !== event.id);
    return prompts.length === state.prompts.length ? state : { ...state, prompts };
  }
  if (state.prompts.some((p) => p.id === event.prompt.id)) return state;
  const prompts = [...state.prompts, event.prompt].sort((a, b) => a.id - b.id);
  return { ...state, prompts };
}
