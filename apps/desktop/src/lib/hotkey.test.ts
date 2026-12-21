import { describe, expect, it } from "vitest";
import { catalogs } from "../i18n/catalog";
import { eventToAccelerator, keyName, type HotkeyEventLike } from "./hotkey";

const t = catalogs.en.settings.hotkey;

const ev = (code: string, mods: Partial<Omit<HotkeyEventLike, "code">> = {}): HotkeyEventLike => ({
  code,
  ctrlKey: false,
  metaKey: false,
  altKey: false,
  shiftKey: false,
  ...mods,
});

describe("eventToAccelerator", () => {
  it("maps Ctrl to CommandOrControl on Windows and Linux", () => {
    expect(eventToAccelerator(ev("Space", { ctrlKey: true, shiftKey: true }), "Win32", t)).toEqual({
      status: "ok",
      accelerator: "CommandOrControl+Shift+Space",
    });
    expect(eventToAccelerator(ev("KeyK", { ctrlKey: true }), "Linux x86_64", t)).toEqual({
      status: "ok",
      accelerator: "CommandOrControl+K",
    });
  });

  it("maps Cmd to CommandOrControl and keeps Ctrl as Control on macOS", () => {
    expect(eventToAccelerator(ev("Space", { metaKey: true, shiftKey: true }), "MacIntel", t)).toEqual({
      status: "ok",
      accelerator: "CommandOrControl+Shift+Space",
    });
    expect(eventToAccelerator(ev("KeyJ", { ctrlKey: true, altKey: true }), "MacIntel", t)).toEqual({
      status: "ok",
      accelerator: "Control+Alt+J",
    });
    expect(eventToAccelerator(ev("KeyJ", { ctrlKey: true, metaKey: true }), "MacIntel", t)).toEqual({
      status: "ok",
      accelerator: "CommandOrControl+Control+J",
    });
  });

  it("uses the Windows/Super key as Super outside macOS", () => {
    expect(eventToAccelerator(ev("KeyS", { metaKey: true, altKey: true }), "Linux x86_64", t)).toEqual({
      status: "ok",
      accelerator: "Alt+Super+S",
    });
  });

  it("orders modifiers canonically", () => {
    const r = eventToAccelerator(
      ev("Digit5", { ctrlKey: true, altKey: true, shiftKey: true }),
      "Win32",
      t,
    );
    expect(r).toEqual({ status: "ok", accelerator: "CommandOrControl+Alt+Shift+5" });
  });

  it("uses the physical key, not the character, so Alt and Shift do not change it", () => {
    expect(eventToAccelerator(ev("KeyA", { altKey: true, shiftKey: true }), "MacIntel", t)).toEqual({
      status: "ok",
      accelerator: "Alt+Shift+A",
    });
  });

  it("waits while only modifiers are held", () => {
    for (const code of ["ControlLeft", "ShiftRight", "AltLeft", "MetaLeft", "MetaRight"]) {
      expect(eventToAccelerator(ev(code, { ctrlKey: true }), "Win32", t)).toEqual({ status: "pending" });
    }
  });

  it("rejects a plain key", () => {
    expect(eventToAccelerator(ev("KeyA"), "Win32", t).status).toBe("rejected");
    expect(eventToAccelerator(ev("Space"), "MacIntel", t).status).toBe("rejected");
    expect(eventToAccelerator(ev("F5"), "Win32", t).status).toBe("rejected");
  });

  it("rejects Shift plus a key", () => {
    expect(eventToAccelerator(ev("KeyA", { shiftKey: true }), "Win32", t).status).toBe("rejected");
    expect(eventToAccelerator(ev("Digit1", { shiftKey: true }), "MacIntel", t).status).toBe("rejected");
  });

  it("rejects Escape and unsupported keys with a reason", () => {
    const esc = eventToAccelerator(ev("Escape", { ctrlKey: true }), "Win32", t);
    expect(esc.status).toBe("rejected");
    const odd = eventToAccelerator(ev("Backquote", { ctrlKey: true }), "Win32", t);
    expect(odd).toMatchObject({ status: "rejected" });
    expect(odd.status === "rejected" && odd.reason).toMatch(/not supported/);
    expect(esc).toEqual({ status: "rejected", reason: "Escape cancels recording." });
  });

  it("gives the reason in the language of the catalogue", () => {
    const de = eventToAccelerator(ev("KeyA", { shiftKey: true }), "Win32", catalogs.de.settings.hotkey);
    expect(de).toEqual({ status: "rejected", reason: catalogs.de.settings.hotkey.needsModifier });
    expect(de.status === "rejected" && de.reason).toMatch(/^Nimm Ctrl\/Cmd, Alt oder Super/);
  });

  it("accepts function keys and arrows with a modifier", () => {
    expect(eventToAccelerator(ev("F12", { altKey: true }), "Win32", t)).toEqual({
      status: "ok",
      accelerator: "Alt+F12",
    });
    expect(eventToAccelerator(ev("ArrowUp", { ctrlKey: true }), "Win32", t)).toEqual({
      status: "ok",
      accelerator: "CommandOrControl+Up",
    });
  });
});

describe("keyName", () => {
  it("names letters, digits and function keys", () => {
    expect(keyName("KeyQ")).toBe("Q");
    expect(keyName("Digit0")).toBe("0");
    expect(keyName("F1")).toBe("F1");
    expect(keyName("F24")).toBe("F24");
  });
  it("rejects what accelerators do not cover here", () => {
    expect(keyName("F25")).toBeNull();
    expect(keyName("F0")).toBeNull();
    expect(keyName("Numpad1")).toBeNull();
    expect(keyName("Minus")).toBeNull();
    expect(keyName("")).toBeNull();
  });
});
