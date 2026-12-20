import { describe, expect, it } from "vitest";
import { stopState } from "./stopState";

describe("stopState", () => {
  it("notifies subscribers on change only", () => {
    let calls = 0;
    const off = stopState.subscribe(() => calls++);
    stopState.set(true);
    stopState.set(true);
    expect(stopState.get()).toBe(true);
    stopState.set(false);
    off();
    stopState.set(true);
    expect(calls).toBe(2);
    stopState.set(false);
  });
});
