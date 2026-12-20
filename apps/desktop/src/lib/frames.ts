import type { ChatEvent } from "./types";

/**
 * Merges neighbouring `delta` events and neighbouring `reasoning` events so a burst of tokens
 * becomes one reducer step. Order between different event types is kept.
 */
export function coalesceEvents(events: readonly ChatEvent[]): ChatEvent[] {
  const out: ChatEvent[] = [];
  for (const ev of events) {
    const prev = out[out.length - 1];
    if (prev && (ev.type === "delta" || ev.type === "reasoning") && prev.type === ev.type) {
      out[out.length - 1] = { type: ev.type, content: prev.content + ev.content };
    } else {
      out.push(ev);
    }
  }
  return out;
}

export interface FrameBatcher<T> {
  /** Queues an item; at most one flush is scheduled however many items arrive. */
  push: (item: T) => void;
  /** Flushes queued items now (call before ending a turn so nothing is left behind). */
  flush: () => void;
  readonly pending: number;
}

/** How long a batch may wait for an animation frame before a timer flushes it (hidden windows). */
export const FRAME_FALLBACK_MS = 250;

/**
 * Collects items and hands them over together, once per animation frame. `schedule` and `cancel`
 * wrap `requestAnimationFrame` / `cancelAnimationFrame` (injected so this is testable). A hidden
 * window may never run animation frames, so a timer (`fallbackMs`) flushes the batch regardless.
 */
export function createFrameBatcher<T>(options: {
  onFlush: (items: T[]) => void;
  schedule: (callback: () => void) => number;
  cancel: (handle: number) => void;
  fallbackMs?: number;
  setTimer?: (callback: () => void, ms: number) => number;
  clearTimer?: (handle: number) => void;
}): FrameBatcher<T> {
  const fallbackMs = options.fallbackMs ?? FRAME_FALLBACK_MS;
  const setTimer = options.setTimer ?? ((cb, ms) => Number(globalThis.setTimeout(cb, ms)));
  const clearTimer = options.clearTimer ?? ((h) => globalThis.clearTimeout(h));
  let queue: T[] = [];
  let handle: number | null = null;
  let timer: number | null = null;
  const flush = () => {
    if (handle !== null) {
      options.cancel(handle);
      handle = null;
    }
    if (timer !== null) {
      clearTimer(timer);
      timer = null;
    }
    if (queue.length === 0) return;
    const items = queue;
    queue = [];
    options.onFlush(items);
  };
  return {
    push(item) {
      queue.push(item);
      if (handle === null) {
        handle = options.schedule(() => {
          handle = null; // this frame ran: do not cancel it again
          flush();
        });
        timer = setTimer(() => {
          timer = null;
          flush();
        }, fallbackMs);
      }
    },
    flush,
    get pending() {
      return queue.length;
    },
  };
}
