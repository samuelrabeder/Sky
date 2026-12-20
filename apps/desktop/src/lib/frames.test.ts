import { describe, expect, it } from "vitest";
import { coalesceEvents, createFrameBatcher } from "./frames";
import type { ChatEvent } from "./types";

const delta = (content: string): ChatEvent => ({ type: "delta", content });
const reasoning = (content: string): ChatEvent => ({ type: "reasoning", content });
const done: ChatEvent = { type: "done", finishReason: "stop", usage: null };

describe("coalesceEvents", () => {
  it("merges neighbouring deltas and neighbouring reasoning chunks", () => {
    expect(coalesceEvents([delta("a"), delta("b"), reasoning("x"), reasoning("y"), delta("c")])).toEqual([
      delta("ab"),
      reasoning("xy"),
      delta("c"),
    ]);
  });
  it("keeps other events and their order", () => {
    const redacted: ChatEvent = { type: "redacted", count: 1, kinds: ["apiKey"] };
    expect(coalesceEvents([redacted, delta("a"), delta("b"), done])).toEqual([redacted, delta("ab"), done]);
  });
  it("handles an empty list and does not mutate its input", () => {
    expect(coalesceEvents([])).toEqual([]);
    const input = [delta("a"), delta("b")];
    coalesceEvents(input);
    expect(input).toEqual([delta("a"), delta("b")]);
  });
});

function fakeFrames() {
  let next = 1;
  const callbacks = new Map<number, () => void>();
  return {
    schedule: (cb: () => void) => {
      const h = next++;
      callbacks.set(h, cb);
      return h;
    },
    cancel: (h: number) => void callbacks.delete(h),
    /** Runs the pending frame callbacks, like a browser frame. */
    frame() {
      const pending = [...callbacks.values()];
      callbacks.clear();
      pending.forEach((cb) => cb());
    },
    get scheduled() {
      return callbacks.size;
    },
  };
}

describe("createFrameBatcher", () => {
  it("flushes at most once per frame however many items arrive", () => {
    const frames = fakeFrames();
    const flushed: number[][] = [];
    const batcher = createFrameBatcher<number>({ onFlush: (items) => flushed.push(items), ...frames });
    for (let i = 0; i < 50; i++) batcher.push(i);
    expect(flushed).toEqual([]);
    expect(frames.scheduled).toBe(1);
    expect(batcher.pending).toBe(50);
    frames.frame();
    expect(flushed).toHaveLength(1);
    expect(flushed[0]).toHaveLength(50);
    expect(batcher.pending).toBe(0);
  });

  it("schedules a new frame for items that arrive after a flush", () => {
    const frames = fakeFrames();
    const flushed: number[][] = [];
    const batcher = createFrameBatcher<number>({ onFlush: (items) => flushed.push(items), ...frames });
    batcher.push(1);
    frames.frame();
    batcher.push(2);
    batcher.push(3);
    frames.frame();
    expect(flushed).toEqual([[1], [2, 3]]);
  });

  it("flush() hands over queued items immediately and cancels the scheduled frame", () => {
    const frames = fakeFrames();
    const flushed: number[][] = [];
    const batcher = createFrameBatcher<number>({ onFlush: (items) => flushed.push(items), ...frames });
    batcher.push(1);
    batcher.push(2);
    batcher.flush();
    expect(flushed).toEqual([[1, 2]]);
    expect(frames.scheduled).toBe(0);
    frames.frame();
    expect(flushed).toEqual([[1, 2]]);
  });

  it("flush() on an empty queue does nothing", () => {
    const frames = fakeFrames();
    const flushed: number[][] = [];
    const batcher = createFrameBatcher<number>({ onFlush: (items) => flushed.push(items), ...frames });
    batcher.flush();
    expect(flushed).toEqual([]);
  });
});

describe("createFrameBatcher fallback timer", () => {
  function fakeTimers() {
    let next = 1;
    const timers = new Map<number, () => void>();
    return {
      setTimer: (cb: () => void) => {
        const h = next++;
        timers.set(h, cb);
        return h;
      },
      clearTimer: (h: number) => void timers.delete(h),
      fire() {
        const pending = [...timers.values()];
        timers.clear();
        pending.forEach((cb) => cb());
      },
      get active() {
        return timers.size;
      },
    };
  }

  it("flushes by timer when no animation frame ever runs (hidden window)", () => {
    const frames = fakeFrames();
    const timers = fakeTimers();
    const flushed: number[][] = [];
    const batcher = createFrameBatcher<number>({ onFlush: (i) => flushed.push(i), ...frames, ...timers });
    batcher.push(1);
    batcher.push(2);
    expect(timers.active).toBe(1);
    timers.fire();
    expect(flushed).toEqual([[1, 2]]);
    expect(frames.scheduled).toBe(0); // the pending frame was cancelled
    expect(batcher.pending).toBe(0);
  });

  it("a frame that runs first clears the timer", () => {
    const frames = fakeFrames();
    const timers = fakeTimers();
    const flushed: number[][] = [];
    const batcher = createFrameBatcher<number>({ onFlush: (i) => flushed.push(i), ...frames, ...timers });
    batcher.push(1);
    frames.frame();
    expect(flushed).toEqual([[1]]);
    expect(timers.active).toBe(0);
    batcher.push(2); // arms both again
    expect(timers.active).toBe(1);
    expect(frames.scheduled).toBe(1);
  });

  it("flush() clears the timer too", () => {
    const frames = fakeFrames();
    const timers = fakeTimers();
    const batcher = createFrameBatcher<number>({ onFlush: () => undefined, ...frames, ...timers });
    batcher.push(1);
    batcher.flush();
    expect(timers.active).toBe(0);
    expect(frames.scheduled).toBe(0);
  });
});
