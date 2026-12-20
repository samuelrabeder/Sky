import { useEffect, useState, useSyncExternalStore } from "react";
import { errorMessage, isTauri, permissionsApi } from "../lib/api";
import { applyPromptEvent, type Choice, type PendingPrompt } from "../lib/permissions";
import { stopState } from "../lib/stopState";
import { PermissionPrompt } from "./PermissionPrompt";

/**
 * Subscribes to permission questions for the lifetime of the window, shows the oldest one, and
 * shows a banner while the emergency stop is active.
 */
export function PermissionGate() {
  const [state, setState] = useState<{
    prompts: PendingPrompt[];
    stopped: boolean;
  }>({
    prompts: [],
    stopped: false,
  });
  const [resumeError, setResumeError] = useState<string | null>(null);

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
    try {
      await permissionsApi.resolve(current.id, choice);
    } catch (err) {
      // A permanent choice that could not be saved still answered the question; show why.
      const message = errorMessage(err);
      setState((s) => ({
        ...s,
        prompts: s.prompts.filter((p) => p.id !== current.id),
      }));
      throw new Error(message, { cause: err });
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
          className="flex shrink-0 items-center gap-2 border-b border-red-300 bg-red-50 px-3 py-1.5 text-[12px] text-red-900 dark:border-red-500/40 dark:bg-red-500/15 dark:text-red-100"
        >
          <span className="flex-1">Emergency stop is on. Sky refuses every action that needs permission.</span>
          <button
            type="button"
            onClick={() => {
              setResumeError(null);
              permissionsApi
                .resume()
                .then((o) => stopState.set(o.stopped))
                .catch((err: unknown) => setResumeError(errorMessage(err)));
            }}
            className="rounded-md bg-white/70 px-2 py-0.5 font-medium hover:bg-white focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none dark:bg-white/10 dark:hover:bg-white/20"
          >
            Resume
          </button>
          {resumeError && <span role="alert">{resumeError}</span>}
        </div>
      )}
      {current && (
        <PermissionPrompt key={current.id} prompt={current} queued={state.prompts.length - 1} onAnswer={answer} />
      )}
    </>
  );
}
