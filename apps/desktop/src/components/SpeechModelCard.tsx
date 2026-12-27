import { useEffect, useState } from "react";
import { useLang, useT } from "../i18n";
import { api, errorMessage, isTauri } from "../lib/api";
import { onSkyEvent } from "../lib/events";
import { formatBytes } from "../lib/format";
import { parseSpeechModelEvent, speechModelPercent, type SpeechModelStatus } from "../lib/speechModel";
import { dangerButton, secondaryButton } from "./AddProviderForm";

const muted = "text-[11px] text-muted";

/** The speech model's state. The download runs in the backend and goes on when this unmounts. */
export function useSpeechModel(): SpeechModelStatus | null {
  const [status, setStatus] = useState<SpeechModelStatus | null>(null);
  useEffect(() => {
    if (!isTauri()) return;
    const stop = onSkyEvent("voice.model", (event) => {
      const next = parseSpeechModelEvent(event);
      if (next) setStatus(next);
    });
    api
      .voiceModelStatus()
      // An event that came first is newer than this answer.
      .then((s) => setStatus((prev) => prev ?? s))
      .catch(() => undefined);
    return stop;
  }, []);
  return status;
}

/** Downloading, checking and deleting the speech model; size, source and licences come first. */
export function SpeechModelCard({ model }: { model: SpeechModelStatus }) {
  const t = useT().voice.model;
  const lang = useLang();
  const [error, setError] = useState<string | null>(null);
  const [confirming, setConfirming] = useState(false);

  const running = model.state === "downloading" || model.state === "checking";
  const installed = model.state === "installed";
  const size = formatBytes(model.total, lang) ?? "";
  const percent = speechModelPercent(model);
  const announced = Math.floor(percent / 10) * 10;

  const run = (action: () => Promise<unknown>) => {
    setError(null);
    setConfirming(false);
    action().catch((err: unknown) => {
      setError(errorMessage(err));
    });
  };

  const problem = running || !model.problem ? null : t.problems[model.problem];

  return (
    <section aria-label={t.section} className="flex flex-col gap-1.5 rounded-lg border border-line p-2">
      <h3 className="text-[12px] font-semibold">{t.section}</h3>
      {!running && <p className="text-[12px]">{installed ? t.installed(size) : t.missing(size)}</p>}
      {!running && !installed && model.completed > 0 && (
        <p className={muted}>{t.partly(formatBytes(model.completed, lang) ?? "")}</p>
      )}
      <ul className={`flex flex-col gap-1 ${muted}`}>
        {model.credits.map((c) => (
          <li key={c.name} className="selectable break-words">
            {t.credit(c.name, c.author, c.licence)}
            <span className="block break-all">{c.sourceUrl}</span>
            <span className="block break-all">{c.licenceUrl}</span>
          </li>
        ))}
      </ul>

      {running && (
        <>
          <div
            role="progressbar"
            aria-label={t.progressLabel}
            aria-valuemin={0}
            aria-valuemax={100}
            aria-valuenow={percent}
            className="h-1.5 w-full overflow-hidden rounded-full bg-sunken"
          >
            <div className="h-full rounded-full bg-accent transition-[width]" style={{ width: `${percent}%` }} />
          </div>
          <p className={muted}>
            {model.state === "checking" ? t.checking : t.downloading} · {percent}% ·{" "}
            {formatBytes(model.completed, lang) ?? ""} / {size}
          </p>
        </>
      )}

      {(problem ?? error) && (
        <p role="alert" className="selectable text-[12px] break-words text-danger">
          {problem ?? error}
        </p>
      )}

      <div className="flex flex-wrap gap-2">
        {/* One element for all states, so that the focus stays when the action changes. The second
            click of a double click must not stop what the first one started. */}
        <button
          type="button"
          className={secondaryButton}
          onClick={(e) => {
            if (e.detail > 1) return;
            run(running ? api.voiceModelCancel : api.voiceModelInstall);
          }}
        >
          {running ? t.stop : installed ? t.check : model.completed > 0 ? t.resume : t.download(size)}
        </button>
        {!running && (installed || model.completed > 0) && (
          <button
            type="button"
            className={dangerButton}
            onClick={(e) => {
              if (e.detail > 1) return;
              if (confirming) run(api.voiceModelRemove);
              else setConfirming(true);
            }}
          >
            {confirming ? t.removeNow : t.remove}
          </button>
        )}
        {!running && confirming && (
          <button type="button" className={secondaryButton} onClick={() => setConfirming(false)}>
            {t.keep}
          </button>
        )}
      </div>

      {/* Announced politely: every 10 %, and the end. */}
      <div role="status" aria-live="polite" className="sr-only">
        {running ? t.announceProgress(announced) : installed ? t.announceInstalled : null}
      </div>
    </section>
  );
}
