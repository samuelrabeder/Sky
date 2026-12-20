import { describe, expect, it } from "vitest";
import { isNearBottom } from "./scroll";

describe("isNearBottom", () => {
  const m = (scrollTop: number) => ({ scrollHeight: 1000, clientHeight: 400, scrollTop });

  it("is true at the very bottom", () => {
    expect(isNearBottom(m(600))).toBe(true);
  });
  it("is true within the default 48px threshold", () => {
    expect(isNearBottom(m(552))).toBe(true);
    expect(isNearBottom(m(551))).toBe(false);
  });
  it("is false when scrolled up", () => {
    expect(isNearBottom(m(0))).toBe(false);
  });
  it("is true for content shorter than the viewport", () => {
    expect(isNearBottom({ scrollHeight: 200, clientHeight: 400, scrollTop: 0 })).toBe(true);
  });
  it("honours a custom threshold", () => {
    expect(isNearBottom(m(500), 100)).toBe(true);
    expect(isNearBottom(m(499), 100)).toBe(false);
  });
});
