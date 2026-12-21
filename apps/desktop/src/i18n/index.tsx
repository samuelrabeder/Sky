import { createContext, useContext, useMemo, type ReactNode } from "react";
import type { Language } from "../lib/types";
import { catalogs, type Catalog, type Lang } from "./catalog";

export { catalogs };
export type { Catalog, Lang };

/** Languages Sky has a catalogue for, by their own name (shown untranslated in the picker). */
export const LANGUAGE_NAMES: Record<Lang, string> = { en: "English", de: "Deutsch" };

/**
 * The language a setting resolves to: an explicit choice wins; "system" takes the first of the
 * system's preferred languages that Sky has, and English when there is none.
 */
export function resolveLanguage(setting: Language, preferred: readonly string[]): Lang {
  if (setting !== "system") return setting;
  for (const tag of preferred) {
    const base = tag.trim().toLowerCase().split(/[-_]/)[0];
    if (base === "de" || base === "en") return base;
  }
  return "en";
}

/** The WebView's preferred languages (the operating system's, in order). */
export function systemLanguages(): readonly string[] {
  if (typeof navigator === "undefined") return [];
  if (navigator.languages.length > 0) return navigator.languages;
  return navigator.language ? [navigator.language] : [];
}

/** localStorage key that mirrors the language setting, so the first paint is in the right language. */
export const LANGUAGE_KEY = "sky.language";

export function readStoredLanguage(storage: Pick<Storage, "getItem"> | null): Language | null {
  try {
    const v = storage?.getItem(LANGUAGE_KEY);
    return v === "system" || v === "en" || v === "de" ? v : null;
  } catch {
    return null;
  }
}

export function storeLanguage(storage: Pick<Storage, "setItem"> | null, language: Language): void {
  try {
    storage?.setItem(LANGUAGE_KEY, language);
  } catch {
    // Storage can be unavailable (private mode, quota); the settings store stays the source of truth.
  }
}

const I18n = createContext<{ lang: Lang; t: Catalog }>({ lang: "en", t: catalogs.en });

export function I18nProvider({ lang, children }: { lang: Lang; children?: ReactNode }) {
  const value = useMemo(() => ({ lang, t: catalogs[lang] }), [lang]);
  return <I18n.Provider value={value}>{children}</I18n.Provider>;
}

/** The strings of the current language. */
export function useT(): Catalog {
  return useContext(I18n).t;
}

/** The current language code (for `lang` attributes and number or date formatting). */
export function useLang(): Lang {
  return useContext(I18n).lang;
}
