import type { SkyEvent } from "./events";

export type SpeechModelState = "missing" | "downloading" | "checking" | "installed";
/** Why the last download failed. */
export type SpeechModelProblem = "network" | "checksum" | "diskFull" | "io";

export interface SpeechModelCredit {
  name: string;
  author: string;
  licence: string;
  licenceUrl: string;
  sourceUrl: string;
}

/** Mirror of `ModelStatus` in `src-tauri/src/speech_model.rs`. */
export interface SpeechModelStatus {
  state: SpeechModelState;
  /** Bytes in place, out of `total`. */
  completed: number;
  total: number;
  problem: SpeechModelProblem | null;
  /** False when the user named their own folder: Sky then neither downloads nor deletes. */
  managed: boolean;
  credits: SpeechModelCredit[];
}

const STATES: readonly unknown[] = ["missing", "downloading", "checking", "installed"];

/** Checks the payload of `voice.model`; anything else is ignored. */
export function parseSpeechModelEvent(event: Pick<SkyEvent, "payload">): SpeechModelStatus | undefined {
  const p = event.payload;
  if (typeof p !== "object" || p === null) return undefined;
  const o = p as Partial<Record<keyof SpeechModelStatus, unknown>>;
  const ok =
    STATES.includes(o.state) &&
    typeof o.completed === "number" &&
    typeof o.total === "number" &&
    typeof o.managed === "boolean" &&
    Array.isArray(o.credits);
  return ok ? (p as SpeechModelStatus) : undefined;
}

/** Whole percent, rounded down: 100 only when everything is there. */
export function speechModelPercent({ completed, total }: Pick<SpeechModelStatus, "completed" | "total">): number {
  if (!(total > 0)) return 0;
  return Math.min(100, Math.max(0, Math.floor((completed / total) * 100)));
}
