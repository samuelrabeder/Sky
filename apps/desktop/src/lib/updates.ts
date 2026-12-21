import { invoke } from "@tauri-apps/api/core";
import type { Catalog } from "../i18n/catalog";

type UpdatesText = Catalog["updates"];

export type UpdateChannel = "stable" | "beta" | "nightly";

/** The channels in the order they are offered; names and hints are in `t.updates.channels`. */
export const UPDATE_CHANNELS: readonly UpdateChannel[] = ["stable", "beta", "nightly"];

export type UpdatePolicy =
  | { kind: "inApp" }
  | { kind: "externalManager"; manager: string }
  | { kind: "manual"; manager: string };

export type LaunchOutcome =
  | { kind: "normal" }
  | { kind: "updatedFrom"; from: string }
  | { kind: "updateNotApplied"; target: string }
  | { kind: "downgraded"; from: string }
  | { kind: "crashLoop"; from: string; to: string; launches: number };

export interface UpdateStatus {
  currentVersion: string;
  runningChannel: UpdateChannel;
  channel: UpdateChannel;
  autoCheck: boolean;
  source: string;
  policy: UpdatePolicy;
  canCheck: boolean;
  unavailableReason: string | null;
  launch: LaunchOutcome;
  /** Unix seconds. */
  lastCheckAt: number | null;
  available: { version: string; notes: string | null; date: string | null } | null;
  rollbackTarget: string | null;
  progress: { phase: "idle" | "checking" | "downloading" | "installing" | "restarting"; downloaded: number; total: number | null };
  history: { at: number; kind: "updated" | "rolledBack" | "notApplied"; from: string; to: string }[];
  warnings: string[];
}

export const updatesApi = {
  status: () => invoke<UpdateStatus>("update_status"),
  setPrefs: (channel: UpdateChannel, autoCheck: boolean) =>
    invoke<UpdateStatus>("update_set_prefs", { channel, autoCheck }),
  check: () => invoke<UpdateStatus>("update_check"),
  install: (version: string) => invoke<null>("update_install", { version }),
  rollback: () => invoke<null>("update_rollback"),
};

/** One sentence about what the last start found, or null when there is nothing to say. */
export function launchNotice(outcome: LaunchOutcome, t: UpdatesText): string | null {
  switch (outcome.kind) {
    case "updatedFrom":
      return t.launch.updatedFrom(outcome.from);
    case "updateNotApplied":
      return t.launch.notApplied(outcome.target);
    case "downgraded":
      return t.launch.downgraded(outcome.from);
    case "crashLoop":
      return t.launch.crashLoop(outcome.to, outcome.launches, outcome.from);
    default:
      return null;
  }
}

export function progressText(p: UpdateStatus["progress"], t: UpdatesText): string | null {
  switch (p.phase) {
    case "checking":
      return t.progress.checking;
    case "downloading":
      return p.total ? t.progress.downloadingOf(p.downloaded, p.total) : t.progress.downloading(p.downloaded);
    case "installing":
      return t.progress.installing;
    case "restarting":
      return t.progress.restarting;
    default:
      return null;
  }
}

export function formatCheckTime(unixSeconds: number | null, t: UpdatesText, now: number = Date.now()): string {
  if (unixSeconds === null) return t.checked.never;
  const minutes = Math.floor((now / 1000 - unixSeconds) / 60);
  if (minutes < 1) return t.checked.justNow;
  if (minutes < 60) return t.checked.minutesAgo(minutes);
  const hours = Math.floor(minutes / 60);
  if (hours < 48) return t.checked.hoursAgo(hours);
  return t.formatDate(new Date(unixSeconds * 1000));
}
