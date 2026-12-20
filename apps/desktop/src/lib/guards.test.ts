import { describe, expect, it } from "vitest";
import { isReloadShortcut } from "./guards";

const key = (k: string, mods: { ctrlKey?: boolean; metaKey?: boolean } = {}) => ({
  key: k,
  ctrlKey: false,
  metaKey: false,
  ...mods,
});

describe("isReloadShortcut", () => {
  it("matches F5", () => expect(isReloadShortcut(key("F5"))).toBe(true));
  it("matches Ctrl+R, Cmd+R and the shifted forms", () => {
    expect(isReloadShortcut(key("r", { ctrlKey: true }))).toBe(true);
    expect(isReloadShortcut(key("R", { ctrlKey: true }))).toBe(true);
    expect(isReloadShortcut(key("r", { metaKey: true }))).toBe(true);
  });
  it("ignores plain r and other keys", () => {
    expect(isReloadShortcut(key("r"))).toBe(false);
    expect(isReloadShortcut(key("Enter", { ctrlKey: true }))).toBe(false);
  });
});
