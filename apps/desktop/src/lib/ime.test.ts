import { describe, expect, it } from "vitest";
import { isImeKey } from "./ime";

describe("isImeKey", () => {
  it("is true while composing", () => {
    expect(isImeKey({ isComposing: true, keyCode: 13 })).toBe(true);
  });
  it("is true for WebKit's 229 after compositionend", () => {
    expect(isImeKey({ isComposing: false, keyCode: 229 })).toBe(true);
  });
  it("is false for ordinary keys", () => {
    expect(isImeKey({ isComposing: false, keyCode: 27 })).toBe(false);
    expect(isImeKey({})).toBe(false);
  });
});
