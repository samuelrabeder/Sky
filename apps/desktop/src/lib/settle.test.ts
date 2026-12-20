import { describe, expect, it, vi } from "vitest";
import { createSettle, LATE_EVENT_GRACE_MS } from "./settle";

describe("createSettle", () => {
  it("resolves at once when done was already seen", async () => {
    const settle = createSettle();
    settle.markDone();
    await expect(settle.wait()).resolves.toBeUndefined();
  });

  it("resolves when done arrives during the grace period, without waiting for it to end", async () => {
    vi.useFakeTimers();
    try {
      const settle = createSettle();
      let settled = false;
      void settle.wait(1000).then(() => (settled = true));
      await vi.advanceTimersByTimeAsync(10);
      expect(settled).toBe(false);
      settle.markDone();
      await vi.advanceTimersByTimeAsync(0);
      expect(settled).toBe(true);
    } finally {
      vi.useRealTimers();
    }
  });

  it("gives up after the grace period when done never arrives", async () => {
    vi.useFakeTimers();
    try {
      const settle = createSettle();
      let settled = false;
      void settle.wait().then(() => (settled = true));
      await vi.advanceTimersByTimeAsync(LATE_EVENT_GRACE_MS - 1);
      expect(settled).toBe(false);
      await vi.advanceTimersByTimeAsync(1);
      expect(settled).toBe(true);
    } finally {
      vi.useRealTimers();
    }
  });
});
