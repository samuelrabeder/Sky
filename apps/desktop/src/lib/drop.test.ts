import { describe, expect, it } from "vitest";
import { dragHasFiles, installDropGuard, isTextFieldTarget, shouldCancelDrag, type DropGuardTarget } from "./drop";

describe("dragHasFiles", () => {
  it("is true only for drags that carry files", () => {
    expect(dragHasFiles({ types: ["Files"] })).toBe(true);
    expect(dragHasFiles({ types: ["text/plain", "Files"] })).toBe(true);
    expect(dragHasFiles({ types: ["text/plain"] })).toBe(false);
    expect(dragHasFiles({ types: [] })).toBe(false);
    expect(dragHasFiles(null)).toBe(false);
    expect(dragHasFiles(undefined)).toBe(false);
  });
});

/** A fake element: `closest` answers whether it is inside a text field. */
const element = (inTextField: boolean) => ({
  closest: (selector: string) => (inTextField && selector.includes("textarea") ? {} : null),
});

describe("isTextFieldTarget", () => {
  it("recognises text fields and their descendants only", () => {
    expect(isTextFieldTarget(element(true))).toBe(true);
    expect(isTextFieldTarget(element(false))).toBe(false);
    expect(isTextFieldTarget(null)).toBe(false);
    expect(isTextFieldTarget({})).toBe(false); // e.g. the window or a text node
  });
});

describe("shouldCancelDrag", () => {
  const outside = element(false);
  const field = element(true);
  it("cancels every kind of drag outside text fields", () => {
    expect(shouldCancelDrag({ types: ["Files"] }, outside)).toBe(true);
    expect(shouldCancelDrag({ types: ["text/uri-list", "text/plain"] }, outside)).toBe(true);
    expect(shouldCancelDrag({ types: ["text/html", "text/plain"] }, outside)).toBe(true);
    expect(shouldCancelDrag({ types: ["text/plain"] }, outside)).toBe(true);
    expect(shouldCancelDrag({ types: [] }, outside)).toBe(true);
    expect(shouldCancelDrag(null, outside)).toBe(true);
    expect(shouldCancelDrag({ types: ["text/uri-list"] }, {})).toBe(true);
  });
  it("lets text and links be dropped into a text field, but never files", () => {
    expect(shouldCancelDrag({ types: ["text/plain"] }, field)).toBe(false);
    expect(shouldCancelDrag({ types: ["text/uri-list", "text/plain"] }, field)).toBe(false);
    expect(shouldCancelDrag({ types: ["text/html"] }, field)).toBe(false);
    expect(shouldCancelDrag({ types: ["Files"] }, field)).toBe(true);
    expect(shouldCancelDrag({ types: ["text/plain", "Files"] }, field)).toBe(true);
  });
});

describe("installDropGuard", () => {
  function fakeWindow() {
    const listeners = new Map<string, Set<(e: DragEvent) => void>>();
    const target: DropGuardTarget = {
      addEventListener(type, l) {
        const set = listeners.get(type) ?? new Set();
        set.add(l);
        listeners.set(type, set);
      },
      removeEventListener(type, l) {
        listeners.get(type)?.delete(l);
      },
    };
    const fire = (type: "dragover" | "drop", types: string[], over: unknown) => {
      let prevented = false;
      const event = { dataTransfer: { types }, target: over, preventDefault: () => (prevented = true) };
      for (const l of listeners.get(type) ?? []) l(event as unknown as DragEvent);
      return prevented;
    };
    return { target, fire, count: () => [...listeners.values()].reduce((n, s) => n + s.size, 0) };
  }

  it("cancels dragover and drop of links, HTML and files outside text fields", () => {
    const w = fakeWindow();
    installDropGuard(w.target);
    for (const type of ["dragover", "drop"] as const) {
      expect(w.fire(type, ["text/uri-list"], element(false))).toBe(true);
      expect(w.fire(type, ["text/html"], element(false))).toBe(true);
      expect(w.fire(type, ["Files"], element(false))).toBe(true);
      expect(w.fire(type, ["Files"], element(true))).toBe(true);
      expect(w.fire(type, ["text/plain"], element(true))).toBe(false);
    }
  });

  it("removes its listeners", () => {
    const w = fakeWindow();
    const remove = installDropGuard(w.target);
    expect(w.count()).toBe(2);
    remove();
    expect(w.count()).toBe(0);
  });
});
