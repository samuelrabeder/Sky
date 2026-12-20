/**
 * Types and display logic for the permission system. The types mirror
 * `crates/sky-permissions` and `apps/desktop/src-tauri/src/permissions.rs`.
 */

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

export type PromptEvent = { type: "prompt"; prompt: PendingPrompt } | { type: "stopped"; stopped: boolean };

const CAPABILITY_TEXT: Record<Capability, { label: string; description: string }> = {
  "screen.capture": {
    label: "Take screenshots",
    description: "See what is on your screen.",
  },
  "screen.accessibility": {
    label: "Read windows",
    description: "Read text and controls of other apps through accessibility interfaces.",
  },
  "audio.record": {
    label: "Use the microphone",
    description: "Record audio for speech recognition.",
  },
  "input.keyboard": {
    label: "Type",
    description: "Press keys and type text in other apps.",
  },
  "input.mouse": {
    label: "Use the mouse",
    description: "Move the pointer, click and scroll.",
  },
  "app.launch": { label: "Open apps", description: "Start applications." },
  "app.control": {
    label: "Control apps",
    description: "Focus, move and close windows of other apps.",
  },
  "file.read": {
    label: "Read files",
    description: "Open and read files in folders you allow.",
  },
  "file.write": {
    label: "Write files",
    description: "Create and change files in folders you allow.",
  },
  "file.delete": {
    label: "Delete files",
    description: "Delete files. Confirmed every time.",
  },
  "shell.execute": {
    label: "Run commands",
    description: "Run programs and shell commands. Confirmed every time.",
  },
  "clipboard.read": {
    label: "Read the clipboard",
    description: "See what you copied.",
  },
  "clipboard.write": {
    label: "Write the clipboard",
    description: "Replace what is on the clipboard.",
  },
  "network.remote": {
    label: "Send data off this device",
    description: "Send content to a server on another machine.",
  },
  "memory.read": {
    label: "Read memory",
    description: "Use facts Sky remembered earlier.",
  },
  "memory.write": {
    label: "Remember things",
    description: "Store facts for later conversations.",
  },
  "system.settings": {
    label: "Change system settings",
    description: "Change settings of the operating system. Confirmed every time.",
  },
};

/** Lookup that tolerates identifiers a newer backend may send. */
function lookup<T>(table: Record<string, T>, key: string): T | undefined {
  return (table as Partial<Record<string, T>>)[key];
}

export function capabilityLabel(c: Capability): string {
  return lookup(CAPABILITY_TEXT, c)?.label ?? c;
}

export function capabilityDescription(c: Capability): string {
  return lookup(CAPABILITY_TEXT, c)?.description ?? "";
}

export const RISK_LABEL: Record<Risk, string> = {
  low: "Low risk",
  medium: "Medium risk",
  high: "High risk",
  critical: "Critical",
};

export const CHOICE_LABEL: Record<Choice, string> = {
  allowOnce: "Allow once",
  allowSession: "Allow for this session",
  allowAlways: "Always allow",
  deny: "Deny",
  denyAlways: "Always deny",
};

export const MODE_LABEL: Record<Mode, string> = {
  allowSession: "Allowed this session",
  allowAlways: "Always allowed",
  askAlways: "Always ask",
  denyAlways: "Always denied",
};

const REASON_LABEL: Record<Reason, string> = {
  grantAlways: "Allowed (permanent permission)",
  grantSession: "Allowed (this session)",
  userOnce: "Allowed once",
  userSession: "Allowed for the session",
  userAlways: "Allowed permanently",
  policyDeny: "Blocked (always denied)",
  userDenied: "Denied",
  userDeniedAlways: "Denied permanently",
  emergencyStop: "Blocked (emergency stop)",
  timeout: "Not answered in time",
  tooManyPrompts: "Blocked (too many questions)",
  invalidRequest: "Blocked (malformed request)",
  cancelled: "Withdrawn",
  noPrompter: "Blocked (no window to ask)",
};

export function reasonLabel(r: Reason): string {
  return lookup(REASON_LABEL, r) ?? r;
}

/** Human-readable form of a scope string. Unknown forms are shown as they are. */
export function describeScope(scope: string): string {
  if (scope === "*") return "Everywhere";
  const colon = scope.indexOf(":");
  if (colon < 0) return scope;
  const kind = scope.slice(0, colon);
  const value = scope.slice(colon + 1);
  switch (kind) {
    case "app":
      return `App: ${value}`;
    case "host":
      return `Server: ${value}`;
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
  if (state.prompts.some((p) => p.id === event.prompt.id)) return state;
  const prompts = [...state.prompts, event.prompt].sort((a, b) => a.id - b.id);
  return { ...state, prompts };
}
