import { useCallback, useEffect, useRef, useState } from "react";
import { api, errorMessage } from "../lib/api";
import { cancelWithRetry } from "../lib/cancel";
import { applyPullEvent, initialPullProgress, type PullProgress } from "../lib/pull";

export type PullPhase = "running" | "completed" | "cancelled" | "failed";

export interface PullState {
  requestId: string;
  providerId: string;
  model: string;
  phase: PullPhase;
  progress: PullProgress;
  error: string | null;
}

/**
 * Runs one model pull at a time. The state lives in the app (not in the Models section), so
 * closing Settings does not stop a download and reopening it shows the progress again.
 * `onFinished` runs once the pull ended in any way, so the model list can be refreshed.
 */
export function usePull(onFinished: (state: PullState) => void) {
  const [state, setState] = useState<PullState | null>(null);
  const current = useRef<PullState | null>(null);
  const finished = useRef(onFinished);
  useEffect(() => {
    finished.current = onFinished;
  });

  const update = useCallback((next: PullState | null) => {
    current.current = next;
    setState(next);
  }, []);

  const start = useCallback(
    (providerId: string, model: string) => {
      if (current.current?.phase === "running") return;
      const requestId = crypto.randomUUID();
      update({ requestId, providerId, model, phase: "running", progress: initialPullProgress, error: null });
      const end = (phase: PullPhase, error: string | null) => {
        const now = current.current;
        if (now?.requestId !== requestId) return;
        const next = { ...now, phase, error };
        update(next);
        finished.current(next);
      };
      api
        .pullModel(requestId, providerId, model, (event) => {
          const now = current.current;
          if (now?.requestId !== requestId || now.phase !== "running") return;
          update({ ...now, progress: applyPullEvent(now.progress, event) });
        })
        .then((outcome) => {
          end(outcome, null);
        })
        .catch((err: unknown) => {
          end("failed", errorMessage(err));
        });
    },
    [update],
  );

  const cancel = useCallback(() => {
    const now = current.current;
    if (now?.phase !== "running") return;
    const { requestId } = now;
    void cancelWithRetry(
      () => api.cancelPull(requestId),
      () => current.current?.requestId === requestId && current.current.phase === "running",
    );
  }, []);

  /** Hides the result of a finished pull. A running pull cannot be dismissed. */
  const dismiss = useCallback(() => {
    if (current.current && current.current.phase !== "running") update(null);
  }, [update]);

  return { state, start, cancel, dismiss };
}
