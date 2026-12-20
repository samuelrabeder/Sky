/** How long to wait for events that arrive after the `chat` command resolved. */
export const LATE_EVENT_GRACE_MS = 250;

export interface Settle {
  /** The `done` event was seen: nothing more is expected. */
  markDone: () => void;
  /** Resolves when `done` was seen or after `graceMs`, whichever comes first. */
  wait: (graceMs?: number) => Promise<void>;
}

/**
 * The command result and the events of a request travel separately, so the result can arrive
 * before the last events. A turn is finished only once `done` was seen or the grace period ended.
 * `timers` is injectable for tests.
 */
export function createSettle(
  timers: {
    set: (callback: () => void, ms: number) => unknown;
    clear: (handle: unknown) => void;
  } = { set: (cb, ms) => setTimeout(cb, ms), clear: (h) => clearTimeout(h as number) },
): Settle {
  let done = false;
  let release: (() => void) | null = null;
  return {
    markDone() {
      done = true;
      release?.();
    },
    wait(graceMs = LATE_EVENT_GRACE_MS) {
      if (done) return Promise.resolve();
      return new Promise<void>((resolve) => {
        const handle = timers.set(() => {
          release = null;
          resolve();
        }, graceMs);
        release = () => {
          timers.clear(handle);
          release = null;
          resolve();
        };
      });
    },
  };
}
