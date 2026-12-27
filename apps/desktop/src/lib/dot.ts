/**
 * The Sky Dot's states (V6-3) and how the chat window derives one from what it is doing. The Rust
 * side (`features/dot`) accepts exactly these names.
 */
export const DOT_STATES = [
  "idle",
  "armed",
  "listening",
  "typing",
  "thinking",
  "working",
  "writing",
  "speaking",
  "paused",
  "error",
] as const;

export type DotState = (typeof DOT_STATES)[number];

/** Voice states come from voice input (V6-4); until then they are never set. */
export type VoiceActivity = "armed" | "listening" | "speaking" | null;

export interface DotInputs {
  /** The shown chat's request: a summary of older turns, or the reply itself. */
  phase: "summarising" | "streaming" | null;
  /** The reply has produced visible text (before that Sky is thinking). */
  hasText: boolean;
  /** What a tool of the reply is doing: running, or waiting for the user's permission. */
  tool: "waiting" | "running" | null;
  /** The display of the reply is paused. */
  paused: boolean;
  /** A request just failed (shown for a few seconds, see ERROR_MS). */
  failed: boolean;
  /** The user is writing a draft in the composer. */
  typing: boolean;
  voice: VoiceActivity;
}

/** How long the Dot shows an error before it goes back to idle. */
export const ERROR_MS = 4000;

/**
 * The state to show. Precedence: listening to the user beats everything (they are talking); then
 * a failure, a pause (also while a permission question is open), Sky's own work (summarising, a tool,
 * thinking, writing), speaking, readiness for
 * voice, typing, and idle.
 */
export function dotState(i: DotInputs): DotState {
  if (i.voice === "listening") return "listening";
  if (i.failed) return "error";
  if (i.phase !== null && i.paused) return "paused";
  if (i.phase === "summarising") return "working";
  if (i.phase === "streaming" && i.tool !== null) return i.tool === "waiting" ? "paused" : "working";
  if (i.phase === "streaming") return i.hasText ? "writing" : "thinking";
  if (i.voice === "speaking") return "speaking";
  if (i.voice === "armed") return "armed";
  if (i.typing) return "typing";
  return "idle";
}

/** Whether `value` is a Dot state (input from the backend is checked, not trusted). */
export function isDotState(value: unknown): value is DotState {
  return typeof value === "string" && (DOT_STATES as readonly string[]).includes(value);
}
