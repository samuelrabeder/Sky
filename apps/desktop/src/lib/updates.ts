import { invoke } from "@tauri-apps/api/core";

export type UpdateChannel = "stable" | "beta" | "nightly";

export const UPDATE_CHANNELS: readonly { value: UpdateChannel; label: string; hint: string }[] = [
  { value: "stable", label: "Stable", hint: "Tested releases. Recommended." },
  { value: "beta", label: "Beta", hint: "Release candidates; may have bugs." },
  { value: "nightly", label: "Nightly", hint: "Automatic builds; expect breakage." },
];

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
export function launchNotice(outcome: LaunchOutcome): string | null {
  switch (outcome.kind) {
    case "updatedFrom":
      return `Sky was updated from ${outcome.from}.`;
    case "updateNotApplied":
      return `The update to ${outcome.target} did not install; Sky is still on the previous version.`;
    case "downgraded":
      return `This version is older than ${outcome.from}, which ran here before. Data written by the newer version may be read-only.`;
    case "crashLoop":
      return `Version ${outcome.to} was started ${outcome.launches} times without running normally. You can go back to ${outcome.from} below.`;
    default:
      return null;
  }
}

export function progressText(p: UpdateStatus["progress"]): string | null {
  switch (p.phase) {
    case "checking":
      return "Checking…";
    case "downloading": {
      const mb = (n: number) => (n / 1_000_000).toFixed(1);
      return p.total ? `Downloading ${mb(p.downloaded)} of ${mb(p.total)} MB…` : `Downloading ${mb(p.downloaded)} MB…`;
    }
    case "installing":
      return "Installing…";
    case "restarting":
      return "Restarting…";
    default:
      return null;
  }
}

export function formatCheckTime(unixSeconds: number | null, now: number = Date.now()): string {
  if (unixSeconds === null) return "never";
  const minutes = Math.floor((now / 1000 - unixSeconds) / 60);
  if (minutes < 1) return "just now";
  if (minutes < 60) return `${minutes} min ago`;
  const hours = Math.floor(minutes / 60);
  if (hours < 48) return `${hours} h ago`;
  return new Date(unixSeconds * 1000).toLocaleDateString();
}
