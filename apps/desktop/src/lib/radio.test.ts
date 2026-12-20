import { describe, expect, it } from "vitest";
import { shouldApplyRadio } from "./radio";

describe("shouldApplyRadio", () => {
  it("applies mouse clicks, Space and Enter", () => {
    expect(shouldApplyRadio(null)).toBe(true);
    expect(shouldApplyRadio(" ")).toBe(true);
    expect(shouldApplyRadio("Enter")).toBe(true);
  });
  it.each(["ArrowDown", "ArrowUp", "ArrowLeft", "ArrowRight", "Home", "End"])("ignores %s", (key) => {
    expect(shouldApplyRadio(key)).toBe(false);
  });
});
