/**
 * Display-only pause (ADR 0007). While paused, items (batches of events) are held back; the model
 * keeps generating. `resume` hands everything over in order, `release` does the same and also ends
 * the pause for good (the request is over, or Stop was pressed).
 */
export interface PauseGate<T> {
  /** Delivers `items` now, or holds them while paused. */
  push: (items: readonly T[]) => void;
  pause: () => void;
  /** Delivers what was held and lets new items through again. */
  resume: () => void;
  readonly paused: boolean;
  /** Number of items being held. */
  readonly held: number;
}

export function createPauseGate<T>(deliver: (items: T[]) => void): PauseGate<T> {
  let paused = false;
  let queue: T[] = [];
  const flush = () => {
    if (queue.length === 0) return;
    const items = queue;
    queue = [];
    deliver(items);
  };
  return {
    push(items) {
      if (items.length === 0) return;
      if (paused) queue.push(...items);
      else deliver([...items]);
    },
    pause() {
      paused = true;
    },
    resume() {
      paused = false;
      flush();
    },
    get paused() {
      return paused;
    },
    get held() {
      return queue.length;
    },
  };
}
