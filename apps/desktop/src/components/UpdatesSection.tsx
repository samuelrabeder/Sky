import { useCallback, useEffect, useRef, useState } from "react";
import { errorMessage } from "../lib/api";
import {
  formatCheckTime,
  launchNotice,
  progressText,
  UPDATE_CHANNELS,
  updatesApi,
  type UpdateChannel,
  type UpdateStatus,
} from "../lib/updates";
import { dangerButton, primaryButton, secondaryButton } from "./AddProviderForm";

/** Version, channel, checking, installing and going back. */
export function UpdatesSection() {
  const [status, setStatus] = useState<UpdateStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [confirmRollback, setConfirmRollback] = useState(false);
  const mounted = useRef(true);

  const refresh = useCallback(async () => {
    try {
      const s = await updatesApi.status();
      if (mounted.current) setStatus(s);
    } catch (e) {
      if (mounted.current) setError(errorMessage(e));
    }
  }, []);

  useEffect(() => {
    mounted.current = true;
    updatesApi.status().then(
      (s) => {
        if (mounted.current) setStatus(s);
      },
      (e: unknown) => {
        if (mounted.current) setError(errorMessage(e));
      },
    );
    return () => {
      mounted.current = false;
    };
  }, []);

  // Progress lives in the backend; poll only while something is running.
  const phase = status?.progress.phase ?? "idle";
  useEffect(() => {
    if (!busy && phase === "idle") return;
    const id = window.setInterval(() => void refresh(), 500);
    return () => window.clearInterval(id);
  }, [busy, phase, refresh]);

  const run = async (action: () => Promise<UpdateStatus | null>) => {
    setBusy(true);
    setError(null);
    try {
      const next = await action();
      if (next && mounted.current) setStatus(next);
    } catch (e) {
      if (mounted.current) setError(errorMessage(e));
    } finally {
      if (mounted.current) setBusy(false);
      void refresh();
    }
  };

  if (!status) {
    return <p className="text-[12px] text-neutral-600 dark:text-neutral-400">{error ?? "Loading…"}</p>;
  }

  const notice = launchNotice(status.launch);
  const progress = progressText(status.progress);
  const working = busy || status.progress.phase !== "idle";
  const channelHint = UPDATE_CHANNELS.find((c) => c.value === status.channel)?.hint;

  return (
    <div className="flex flex-col gap-3 text-[12px]">
      <div>
        <div className="font-semibold">Sky {status.currentVersion}</div>
        <div className="text-neutral-600 dark:text-neutral-400">
          {status.runningChannel} channel build · installed as {status.source}
        </div>
      </div>

      {notice && (
        <p role="status" className="rounded-lg bg-black/5 px-2.5 py-2 dark:bg-white/10">
          {notice}
        </p>
      )}
      {status.warnings.map((w) => (
        <p key={w} role="status" className="rounded-lg bg-amber-500/10 px-2.5 py-2 text-amber-900 dark:text-amber-200">
          {w}
        </p>
      ))}

      <div className="flex flex-col gap-1">
        <label htmlFor="update-channel" className="font-semibold">
          Release channel
        </label>
        <select
          id="update-channel"
          value={status.channel}
          disabled={working || !status.canCheck}
          onChange={(e) =>
            void run(() => updatesApi.setPrefs(e.target.value as UpdateChannel, status.autoCheck))
          }
          className="w-40 rounded-lg border border-black/10 bg-white px-2 py-1.5 outline-none focus-visible:ring-2 focus-visible:ring-accent/50 disabled:opacity-50 dark:border-white/15 dark:bg-neutral-800"
        >
          {UPDATE_CHANNELS.map((c) => (
            <option key={c.value} value={c.value}>
              {c.label}
            </option>
          ))}
        </select>
        {channelHint && <span className="text-neutral-600 dark:text-neutral-400">{channelHint}</span>}
      </div>

      {status.unavailableReason ? (
        <p className="text-neutral-600 dark:text-neutral-400">{status.unavailableReason}</p>
      ) : (
        <>
          <label className="flex cursor-pointer items-start gap-2">
            <input
              type="checkbox"
              className="mt-0.5"
              checked={status.autoCheck}
              disabled={working}
              onChange={(e) => void run(() => updatesApi.setPrefs(status.channel, e.target.checked))}
            />
            <span>
              Check for updates once a day
              <span className="block text-neutral-600 dark:text-neutral-400">
                Off by default. A check downloads one small file from the update server and sends no
                identifier. Sky never installs anything without you.
              </span>
            </span>
          </label>

          <div className="flex flex-wrap items-center gap-2">
            <button type="button" className={secondaryButton} disabled={working} onClick={() => void run(updatesApi.check)}>
              Check now
            </button>
            <span className="text-neutral-600 dark:text-neutral-400">
              Last checked: {formatCheckTime(status.lastCheckAt)}
            </span>
          </div>

          {status.available ? (
            <div className="flex flex-col gap-2 rounded-lg border border-black/10 p-2.5 dark:border-white/15">
              <div className="font-semibold">Sky {status.available.version} is available</div>
              {status.available.notes && (
                <pre className="max-h-32 overflow-y-auto whitespace-pre-wrap font-sans text-neutral-700 dark:text-neutral-300">
                  {status.available.notes}
                </pre>
              )}
              <div>
                <button
                  type="button"
                  className={primaryButton}
                  disabled={working}
                  onClick={() => {
                    const version = status.available?.version;
                    if (version) void run(async () => (await updatesApi.install(version), null));
                  }}
                >
                  Install and restart
                </button>
              </div>
              <span className="text-neutral-600 dark:text-neutral-400">
                Your settings are backed up first, so you can go back.
              </span>
            </div>
          ) : (
            status.lastCheckAt !== null && <p>Sky is up to date on the {status.channel} channel.</p>
          )}
        </>
      )}

      {progress && (
        <p role="status" aria-live="polite">
          {progress}
        </p>
      )}
      {error && (
        <p role="alert" className="text-rose-700 dark:text-rose-400">
          {error}
        </p>
      )}

      {status.rollbackTarget && !status.unavailableReason && (
        <div className="flex flex-col gap-2 border-t border-black/5 pt-3 dark:border-white/10">
          <div className="font-semibold">Go back to {status.rollbackTarget}</div>
          <p className="text-neutral-600 dark:text-neutral-400">
            Installs {status.rollbackTarget} again and restores the settings saved before the last update. Changes
            made since then are kept as <code>*.before-restore-*</code> files, not deleted.
          </p>
          {confirmRollback ? (
            <div className="flex gap-2">
              <button
                type="button"
                className={dangerButton}
                disabled={working}
                onClick={() => void run(async () => (await updatesApi.rollback(), null))}
              >
                Go back and restart
              </button>
              <button type="button" className={secondaryButton} onClick={() => setConfirmRollback(false)}>
                Cancel
              </button>
            </div>
          ) : (
            <div>
              <button type="button" className={secondaryButton} disabled={working} onClick={() => setConfirmRollback(true)}>
                Go back to {status.rollbackTarget}…
              </button>
            </div>
          )}
        </div>
      )}

      {status.history.length > 0 && (
        <details>
          <summary className="cursor-pointer text-neutral-600 dark:text-neutral-400">History</summary>
          <ul className="mt-1 flex flex-col gap-0.5">
            {[...status.history].reverse().map((h) => (
              <li key={`${h.at}-${h.kind}-${h.to}`}>
                {h.kind === "updated" ? "Updated" : h.kind === "rolledBack" ? "Went back" : "Not installed"}{" "}
                {h.from} → {h.to} · {new Date(h.at * 1000).toLocaleDateString()}
              </li>
            ))}
          </ul>
        </details>
      )}
    </div>
  );
}
