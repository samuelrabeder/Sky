import { describe, expect, it } from "vitest";
import { applyTheme, isTheme, readStoredTheme, resolveTheme, storeTheme, THEME_KEY, themeClasses } from "./theme";

function fakeRoot() {
  const classes = new Set<string>();
  return {
    classes,
    classList: {
      toggle(token: string, force: boolean) {
        if (force) classes.add(token);
        else classes.delete(token);
        return force;
      },
    },
  };
}

describe("resolveTheme", () => {
  it("follows the OS only in system mode", () => {
    expect(resolveTheme("system", true)).toBe("dark");
    expect(resolveTheme("system", false)).toBe("light");
    expect(resolveTheme("light", true)).toBe("light");
    expect(resolveTheme("dark", false)).toBe("dark");
  });
});

describe("themeClasses / applyTheme", () => {
  it("uses no class for system", () => {
    expect(themeClasses("system")).toEqual({ dark: false, light: false });
  });
  it("sets exactly one class for an explicit theme and clears the other", () => {
    const root = fakeRoot();
    applyTheme(root, "dark");
    expect([...root.classes]).toEqual(["dark"]);
    applyTheme(root, "light");
    expect([...root.classes]).toEqual(["light"]);
    applyTheme(root, "system");
    expect([...root.classes]).toEqual([]);
  });
});

describe("isTheme", () => {
  it("accepts the three themes only", () => {
    expect(isTheme("dark")).toBe(true);
    expect(isTheme("system")).toBe(true);
    expect(isTheme("blue")).toBe(false);
    expect(isTheme(null)).toBe(false);
  });
});

describe("theme mirror", () => {
  const memory = () => {
    const data = new Map<string, string>();
    return {
      data,
      getItem: (k: string) => data.get(k) ?? null,
      setItem: (k: string, v: string) => void data.set(k, v),
    };
  };

  it("round-trips a theme", () => {
    const storage = memory();
    storeTheme(storage, "dark");
    expect(storage.data.get(THEME_KEY)).toBe("dark");
    expect(readStoredTheme(storage)).toBe("dark");
  });

  it("ignores missing, invalid and unavailable storage", () => {
    expect(readStoredTheme(null)).toBeNull();
    const storage = memory();
    expect(readStoredTheme(storage)).toBeNull();
    storage.setItem(THEME_KEY, "purple");
    expect(readStoredTheme(storage)).toBeNull();
    const broken = {
      getItem: () => {
        throw new Error("denied");
      },
      setItem: () => {
        throw new Error("denied");
      },
    };
    expect(readStoredTheme(broken)).toBeNull();
    expect(() => storeTheme(broken, "light")).not.toThrow();
    expect(() => storeTheme(null, "light")).not.toThrow();
  });
});
