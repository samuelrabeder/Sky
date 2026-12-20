import { describe, expect, it } from "vitest";
import { neighborAfterRemoval, trapFocusIndex } from "./focus";

describe("neighborAfterRemoval", () => {
  it("prefers the next item, then the previous one", () => {
    expect(neighborAfterRemoval(["a", "b", "c"], "b")).toBe("c");
    expect(neighborAfterRemoval(["a", "b", "c"], "c")).toBe("b");
    expect(neighborAfterRemoval(["a", "b"], "a")).toBe("b");
  });
  it("is null for the last remaining or an unknown item", () => {
    expect(neighborAfterRemoval(["a"], "a")).toBeNull();
    expect(neighborAfterRemoval(["a"], "x")).toBeNull();
  });
});

describe("trapFocusIndex", () => {
  it("wraps at both ends and lets the browser move inside", () => {
    expect(trapFocusIndex(3, 2, false)).toBe(0);
    expect(trapFocusIndex(3, 0, true)).toBe(2);
    expect(trapFocusIndex(3, 1, false)).toBeNull();
    expect(trapFocusIndex(3, 1, true)).toBeNull();
  });
  it("pulls focus back in from outside and ignores an empty dialog", () => {
    expect(trapFocusIndex(3, -1, false)).toBe(0);
    expect(trapFocusIndex(3, -1, true)).toBe(2);
    expect(trapFocusIndex(0, -1, false)).toBeNull();
  });
});
