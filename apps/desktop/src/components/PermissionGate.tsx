import { useEffect, useState, useSyncExternalStore } from "react";
import { useT } from "../i18n";
import { errorMessage, isTauri, permissionsApi } from "../lib/api";
import { applyPromptEvent, type Choice, type PendingPrompt } from "../lib/permissions";
import { stopState } from "../lib/stopState";
import { PermissionPrompt } from "./PermissionPrompt";

/**
 * Subscribes to permission questions for the lifetime of the window, shows the oldest one, and
 * shows a banner while the emergency stop is active.
 */
export function PermissionGate() {
  const t = useT().permissionPrompt;
  const [state, setState] = useState<{
    prompts: PendingPrompt[];
    stopped: boolean;
  }>({
    prompts: [],
    stopped: false,
  });
  const [resumeError, setResumeError] = useState<string | null>(null);
  const [answerError, setAnswerError] = useState<string | null>(null);

  useEffect(() => {
    if (!isTauri()) return;
    let active = true;
    permissionsApi
      .watch((event) => {
        if (!active) return;
        if (event.type === "stopped") stopState.set(event.stopped);
        setState((s) => applyPromptEvent(s, event));
      })
      .catch(() => undefined);
    return () => {
      active = false;
    };
  }, []);

  const stopped = useSyncExternalStore(stopState.subscribe, stopState.get);
  const current = state.prompts[0];

  const answer = async (choice: Choice) => {
    if (!current) return;
    setAnswerError(null);
    try {
      await permissionsApi.resolve(current.id, choice);
    } catch (err) {
      // The question is answered or gone either way, but a permanent choice was not saved. The
      // dialog closes, so the reason is shown here.
      setAnswerError(errorMessage(err));
    }
    setState((s) => ({
      ...s,
      prompts: s.prompts.filter((p) => p.id !== current.id),
    }));
  };

  return (
    <>
      {stopped && (
        <div
          role="status"
          className="flex shrink-0 items-center gap-2 border-b border-danger/40 bg-danger-soft px-3 py-1.5 text-[12px] text-danger"
        >
          <span className="flex-1">{t.stopped}</span>
          <button
            type="button"
            onClick={() => {
              setResumeError(null);
              permissionsApi
                .resume()
                .then((o) => stopState.set(o.stopped))
                .catch((err: unknown) => setResumeError(errorMessage(err)));
            }}
            className="rounded-md bg-surface/70 px-2 py-0.5 font-medium hover:bg-surface focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none"
          >
            {t.resume}
          </button>
          {resumeError && <span role="alert">{resumeError}</span>}
        </div>
      )}
      {answerError && (
        <div
          role="alert"
          className="flex shrink-0 items-center gap-2 border-b border-danger/40 bg-danger-soft px-3 py-1.5 text-[12px] text-danger"
        >
          <span className="selectable flex-1 break-words">{t.answerFailed(answerError)}</span>
          <button
            type="button"
            onClick={() => setAnswerError(null)}
            className="rounded-md bg-surface/70 px-2 py-0.5 font-medium hover:bg-surface focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none"
          >
            {t.close}
          </button>
        </div>
      )}
      {current && (
        <PermissionPrompt key={current.id} prompt={current} queued={state.prompts.length - 1} onAnswer={answer} />
      )}
    </>
  );
}
