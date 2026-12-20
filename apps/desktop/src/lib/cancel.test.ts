import { describe, expect, it, vi } from "vitest";
import { cancelWithRetry } from "./cancel";

const instant = () => vi.fn<(ms: number) => Promise<void>>(() => Promise.resolve());

describe("cancelWithRetry", () => {
  it("returns immediately when the backend acknowledges", async () => {
    const cancel = vi.fn(() => Promise.resolve(true));
    const sleep = instant();
    expect(await cancelWithRetry(cancel, () => true, { sleep })).toBe(true);
    expect(cancel).toHaveBeenCalledTimes(1);
    expect(sleep).not.toHaveBeenCalled();
  });

  it("retries every 50 ms until the request is known to the backend", async () => {
    let calls = 0;
    const cancel = vi.fn(() => Promise.resolve(++calls === 3));
    const sleep = instant();
    expect(await cancelWithRetry(cancel, () => true, { sleep })).toBe(true);
    expect(cancel).toHaveBeenCalledTimes(3);
    expect(sleep.mock.calls).toEqual([[50], [50]]);
  });

  it("gives up after 5 retries", async () => {
    const cancel = vi.fn(() => Promise.resolve(false));
    expect(await cancelWithRetry(cancel, () => true, { sleep: instant() })).toBe(false);
    expect(cancel).toHaveBeenCalledTimes(6);
  });

  it("stops retrying once the request is no longer active", async () => {
    let active = true;
    const cancel = vi.fn(() => Promise.resolve(false));
    const sleep = vi.fn(() => {
      active = false; // the chat finished while we were waiting
      return Promise.resolve();
    });
    expect(await cancelWithRetry(cancel, () => active, { sleep })).toBe(false);
    expect(cancel).toHaveBeenCalledTimes(1);
  });

  it("does not retry when the request is already inactive", async () => {
    const cancel = vi.fn(() => Promise.resolve(false));
    const sleep = instant();
    await cancelWithRetry(cancel, () => false, { sleep });
    expect(cancel).toHaveBeenCalledTimes(1);
    expect(sleep).not.toHaveBeenCalled();
  });

  it("treats rejections as failed attempts and never rejects", async () => {
    let calls = 0;
    const cancel = vi.fn(() => (++calls < 3 ? Promise.reject(new Error("ipc")) : Promise.resolve(true)));
    expect(await cancelWithRetry(cancel, () => true, { sleep: instant() })).toBe(true);
    const failing = vi.fn(() => Promise.reject(new Error("ipc")));
    expect(await cancelWithRetry(failing, () => true, { sleep: instant(), retries: 2 })).toBe(false);
    expect(failing).toHaveBeenCalledTimes(3);
  });
});
