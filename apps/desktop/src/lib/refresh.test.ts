import { describe, expect, it } from "vitest";
import { focusRefreshMode } from "./refresh";

describe("focusRefreshMode", () => {
  it("refreshes local providers fully every time", () => {
    expect(focusRefreshMode("local", Date.now(), Date.now())).toBe("full");
    expect(focusRefreshMode(undefined, 0, 10)).toBe("full");
  });
  it("checks remote providers' status only, at most once per minute", () => {
    expect(focusRefreshMode("remote", 0, 100_000)).toBe("status");
    expect(focusRefreshMode("remote", 100_000, 130_000)).toBe("none");
    expect(focusRefreshMode("remote", 100_000, 160_000)).toBe("status");
  });
  it("honours a custom interval", () => {
    expect(focusRefreshMode("remote", 0, 5, 10)).toBe("none");
    expect(focusRefreshMode("remote", 0, 10, 10)).toBe("status");
  });
});
