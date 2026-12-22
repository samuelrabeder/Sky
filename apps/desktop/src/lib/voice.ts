import type { SkyEvent } from "./events";

/** State of the push-to-talk key (mirror of `HotkeyStatus` in `src-tauri/src/voice.rs`). */
export interface HotkeyStatus {
  accelerator: string;
  registered: boolean;
  /** Why the key is not registered (only when voice input is on). */
  problem: string | null;
  /** Registered, but likely to clash with something (an input method switcher). */
  warning: string | null;
  /** A free key to use instead, set together with `problem`. */
  suggestion: string | null;
}

export type DictationState = "idle" | "listening" | "transcribing";

export interface VoiceStatus {
  /** This build contains the recognizer. */
  available: boolean;
  /** Model files missing from the models folder (names only). */
  modelsMissing: string[];
  enabled: boolean;
  loaded: boolean;
  state: DictationState;
  hotkey: HotkeyStatus;
}

export interface HotkeyCheck {
  ok: boolean;
  problem: string | null;
  warning: string | null;
  suggestion: string | null;
}

/** What `voice.*` bus events carry (mirror of `VoiceEvent` in `sky-voice`); `kind` is the tag. */
export type VoiceEvent =
  | { kind: "state"; state: DictationState }
  | { kind: "level"; db: number }
  | { kind: "partial"; text: string }
  | { kind: "transcript"; text: string }
  | { kind: "noSpeech" }
  | { kind: "timeout" }
  | { kind: "autoStopped" }
  | { kind: "error"; message: string };

const STATES: readonly string[] = ["idle", "listening", "transcribing"];

/** Checks the shape of a `voice.*` payload; anything else is ignored. */
export function parseVoiceEvent(event: Pick<SkyEvent, "payload">): VoiceEvent | undefined {
  const p = event.payload;
  if (typeof p !== "object" || p === null) return undefined;
  const o = p as Record<string, unknown>;
  switch (o.kind) {
    case "state":
      return typeof o.state === "string" && STATES.includes(o.state)
        ? { kind: "state", state: o.state as DictationState }
        : undefined;
    case "level":
      return typeof o.db === "number" && Number.isFinite(o.db) ? { kind: "level", db: o.db } : undefined;
    case "partial":
    case "transcript":
      return typeof o.text === "string" ? { kind: o.kind, text: o.text } : undefined;
    case "error":
      return typeof o.message === "string" ? { kind: "error", message: o.message } : undefined;
    case "noSpeech":
    case "timeout":
    case "autoStopped":
      return { kind: o.kind };
    default:
      return undefined;
  }
}

/** Input level for the Dot's wave and the meter: -60 dBFS (silence) maps to 0, -10 dBFS to 1. */
export function levelFromDb(db: number): number {
  if (!Number.isFinite(db)) return 0;
  return Math.min(1, Math.max(0, (db + 60) / 50));
}

/** What the UI shows about a running or just finished dictation. */
export interface DictationView {
  state: DictationState;
  /** 0..1, for the wave and the meter. */
  level: number;
  /** Live hypothesis while recording; empty otherwise. */
  partial: string;
  /** Something the user should see (nothing heard, failure); cleared by the next recording. */
  notice: DictationNotice | null;
}

/** A notice by kind: the words come from the catalogue (`voice.notices`); an error carries the backend's text. */
export type DictationNotice = { kind: "noSpeech" | "timeout" | "autoStopped" } | { kind: "error"; message: string };

export const IDLE_VIEW: DictationView = {
  state: "idle",
  level: 0,
  partial: "",
  notice: null,
};

/** The view after `event`. Transcripts are not part of the view; the caller delivers them. */
export function reduceDictation(view: DictationView, event: VoiceEvent): DictationView {
  switch (event.kind) {
    case "state":
      if (event.state === "listening") return { state: "listening", level: 0, partial: "", notice: null };
      if (event.state === "transcribing") return { ...view, state: "transcribing", level: 0 };
      return { ...view, state: "idle", level: 0, partial: "" };
    case "level":
      return view.state === "listening" ? { ...view, level: levelFromDb(event.db) } : view;
    case "partial":
      return view.state === "idle" ? view : { ...view, partial: event.text };
    case "transcript":
      return { ...view, partial: "" };
    case "noSpeech":
    case "timeout":
    case "autoStopped":
      return { ...view, notice: { kind: event.kind } };
    case "error":
      // The recording may go on after an error; only a state event says that it ended.
      return { ...view, notice: { kind: "error", message: event.message } };
  }
}

/**
 * Puts dictated text into the draft. The draft is never replaced or reordered: the text is
 * appended after what is there, separated by one space unless the draft already ends in
 * whitespace (a new line stays a new line).
 */
export function insertDictation(draft: string, text: string): string {
  const spoken = text.trim();
  if (spoken === "") return draft;
  if (draft === "" || /\s$/.test(draft)) return draft + spoken;
  return `${draft} ${spoken}`;
}

/** What `canAutoSend` needs to know. */
export interface AutoSendContext {
  /** The setting; off by default. */
  enabled: boolean;
  /** The draft was empty when the recording started. */
  draftEmptyAtStart: boolean;
  /** The draft is empty now: the user typed nothing while speaking. */
  draftEmptyNow: boolean;
  /** Files or images are attached. */
  hasAttachments: boolean;
  /** The selected model runs on this computer (or a loopback server). */
  localModel: boolean;
  /** A message can be sent right now (a model is ready and no answer is streaming). */
  canSend: boolean;
  /** An earlier message is being edited: dictation then belongs to the edit. */
  editing: boolean;
}

/**
 * Whether the dictated text may be sent without a click. Only when the setting is on, the draft
 * was and still is empty, nothing is attached, the model is local and sending works right now.
 * Anything else puts the text into the draft for the user to check.
 */
export function canAutoSend(c: AutoSendContext): boolean {
  return (
    c.enabled && c.draftEmptyAtStart && c.draftEmptyNow && !c.hasAttachments && c.localModel && c.canSend && !c.editing
  );
}

/** Why dictation cannot work right now (the settings page words it), or null when it can. */
export type VoiceBlocker = { kind: "noRecognizer" } | { kind: "modelsMissing"; shown: string; more: number };

/** Only meaningful while voice input is on. */
export function voiceBlocker(status: Pick<VoiceStatus, "available" | "modelsMissing">): VoiceBlocker | null {
  if (!status.available) return { kind: "noRecognizer" };
  if (status.modelsMissing.length > 0) {
    return {
      kind: "modelsMissing",
      shown: status.modelsMissing.slice(0, 3).join(", "),
      more: Math.max(0, status.modelsMissing.length - 3),
    };
  }
  return null;
}
