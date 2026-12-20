import type { Theme } from "./types";

/** The part of `HTMLElement` used to apply a theme; injectable for tests. */
export interface ClassTarget {
  classList: { toggle(token: string, force: boolean): boolean };
}

export function isTheme(value: unknown): value is Theme {
  return value === "system" || value === "light" || value === "dark";
}

/** The theme actually shown, given whether the OS prefers dark. */
export function resolveTheme(theme: Theme, systemPrefersDark: boolean): "light" | "dark" {
  if (theme === "system") return systemPrefersDark ? "dark" : "light";
  return theme;
}

/**
 * Classes on `<html>`. `dark` forces dark, `light` forces light, none follows the OS. The CSS
 * variant in styles.css reads exactly these two classes, so the media query only applies in
 * "system" mode.
 */
export function themeClasses(theme: Theme): { dark: boolean; light: boolean } {
  return { dark: theme === "dark", light: theme === "light" };
}

export function applyTheme(root: ClassTarget, theme: Theme): void {
  const { dark, light } = themeClasses(theme);
  root.classList.toggle("dark", dark);
  root.classList.toggle("light", light);
}

/** localStorage key that mirrors the stored theme so it can be applied before the first paint. */
export const THEME_KEY = "sky.theme";

/** The subset of `Storage` used for the mirror; injectable for tests. */
export interface ThemeStorage {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

/** The mirrored theme, or null if there is none, it is invalid, or storage is unavailable. */
export function readStoredTheme(storage: ThemeStorage | null): Theme | null {
  try {
    const value = storage?.getItem(THEME_KEY) ?? null;
    return isTheme(value) ? value : null;
  } catch {
    return null;
  }
}

/** Mirrors the theme. A storage failure is ignored: the next start just flashes once. */
export function storeTheme(storage: ThemeStorage | null, theme: Theme): void {
  try {
    storage?.setItem(THEME_KEY, theme);
  } catch {
    /* not mirrored */
  }
}
