import { describe, expect, it } from "vitest";
import { formatShortcut, normalizeAccelerator, shortcutStatus } from "./shortcut";

describe("formatShortcut", () => {
  it("uses symbols on macOS", () => {
    expect(formatShortcut("CommandOrControl+Shift+Space", "MacIntel")).toBe("⌘⇧Space");
  });
  it("uses names elsewhere", () => {
    expect(formatShortcut("CommandOrControl+Shift+Space", "Win32")).toBe("Ctrl+Shift+Space");
  });
  it("formats Control and Super", () => {
    expect(formatShortcut("Control+Alt+J", "MacIntel")).toBe("⌃⌥J");
    expect(formatShortcut("Alt+Super+S", "Linux x86_64")).toBe("Alt+Super+S");
  });
  it("formats a recorded combination the way it is shown in Settings", () => {
    expect(formatShortcut("CommandOrControl+Alt+Shift+5", "Win32")).toBe("Ctrl+Alt+Shift+5");
  });
});

describe("normalizeAccelerator", () => {
  it("ignores aliases, case and modifier order", () => {
    expect(normalizeAccelerator("CmdOrCtrl+Shift+Space")).toBe(normalizeAccelerator("shift+CommandOrControl+space"));
    expect(normalizeAccelerator("Option+K")).toBe(normalizeAccelerator("Alt+k"));
  });
  it("tells different keys apart", () => {
    expect(normalizeAccelerator("Alt+J")).not.toBe(normalizeAccelerator("Alt+K"));
  });
});

describe("shortcutStatus", () => {
  const stored = "CommandOrControl+Shift+Space";
  it("is ok without info or when both agree", () => {
    expect(shortcutStatus(stored, null)).toEqual({ kind: "ok" });
    expect(shortcutStatus(stored, { shortcut: "CmdOrCtrl+Shift+Space", shortcutRegistered: true })).toEqual({ kind: "ok" });
  });
  it("reports a refused shortcut", () => {
    expect(shortcutStatus(stored, { shortcut: stored, shortcutRegistered: false })).toEqual({ kind: "unregistered" });
  });
  it("reports a different active shortcut", () => {
    expect(shortcutStatus(stored, { shortcut: "Alt+J", shortcutRegistered: true })).toEqual({
      kind: "differs",
      active: "Alt+J",
    });
  });
});
