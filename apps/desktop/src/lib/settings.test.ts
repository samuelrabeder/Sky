import { describe, expect, it } from "vitest";
import {
  changedFields,
  defaultModelProviderExists,
  preferredModelFor,
  providerOptions,
  sameModelRef,
  SYSTEM_PROMPT_MAX,
  systemPromptLength,
  validateSystemPrompt,
  showWelcome,
} from "./settings";
import type { AppSettings } from "./types";
import { catalogs } from "../i18n/catalog";

const t = catalogs.en.settings;

const base: AppSettings = {
  theme: "system",
  language: "system",
  hotkey: "CommandOrControl+Shift+Space",
  autostart: false,
  alwaysOnTop: true,
  defaultChatModel: null,
  firstRunCompleted: false,
  systemPrompt: "",
  autoCompress: true,
  tools: { enabled: false },
  resources: { profile: "balanced", ramBudgetMib: null, vramBudgetMib: null, idleUnloadSecs: null },
  voice: { enabled: false, pttHotkey: "Control+Space", autoSend: false, language: "auto" },
};

describe("preferredModelFor", () => {
  it("returns the model only for the provider it names", () => {
    const s = { ...base, defaultChatModel: { providerId: "ollama", modelId: "m1" } };
    expect(preferredModelFor(s, "ollama")).toBe("m1");
    expect(preferredModelFor(s, "other")).toBeNull();
  });
  it("is null without settings or default", () => {
    expect(preferredModelFor(null, "ollama")).toBeNull();
    expect(preferredModelFor(base, "ollama")).toBeNull();
  });
});

describe("defaultModelProviderExists", () => {
  it("checks the provider list", () => {
    const providers = [{ id: "ollama" }, { id: "x" }];
    expect(defaultModelProviderExists({ providerId: "x", modelId: "m" }, providers)).toBe(true);
    expect(defaultModelProviderExists({ providerId: "gone", modelId: "m" }, providers)).toBe(false);
    expect(defaultModelProviderExists(null, providers)).toBe(false);
  });
});

describe("sameModelRef", () => {
  it("compares both fields and treats null as equal to null", () => {
    expect(sameModelRef(null, null)).toBe(true);
    expect(sameModelRef(null, { providerId: "a", modelId: "b" })).toBe(false);
    expect(sameModelRef({ providerId: "a", modelId: "b" }, { providerId: "a", modelId: "b" })).toBe(true);
    expect(sameModelRef({ providerId: "a", modelId: "b" }, { providerId: "a", modelId: "c" })).toBe(false);
  });
});

describe("changedFields", () => {
  it("compares resource settings by value", () => {
    expect(changedFields(base, { resources: { ...base.resources } })).toEqual({});
    const eco = { ...base.resources, profile: "eco" as const };
    expect(changedFields(base, { resources: eco })).toEqual({ resources: eco });
    const budget = { ...base.resources, ramBudgetMib: 4096 };
    expect(changedFields(base, { resources: budget })).toEqual({ resources: budget });
  });

  it("drops unchanged fields", () => {
    expect(changedFields(base, { theme: "system", autostart: true })).toEqual({ autostart: true });
  });
  it("detects a cleared default model", () => {
    const s = { ...base, defaultChatModel: { providerId: "a", modelId: "b" } };
    expect(changedFields(s, { defaultChatModel: null })).toEqual({ defaultChatModel: null });
    expect(changedFields(s, { defaultChatModel: { providerId: "a", modelId: "b" } })).toEqual({});
  });
  it("is empty for an empty patch", () => {
    expect(changedFields(base, {})).toEqual({});
  });
  it("compares the system prompt after trimming", () => {
    const s = { ...base, systemPrompt: "Be brief." };
    expect(changedFields(s, { systemPrompt: "  Be brief.\n" })).toEqual({});
    expect(changedFields(s, { systemPrompt: "Be verbose." })).toEqual({ systemPrompt: "Be verbose." });
    expect(changedFields(s, { systemPrompt: "" })).toEqual({ systemPrompt: "" });
    expect(changedFields(s, { autoCompress: true })).toEqual({});
    expect(changedFields(s, { autoCompress: false })).toEqual({ autoCompress: false });
  });
});

describe("systemPromptLength", () => {
  it("counts characters after trimming, one per Unicode scalar value", () => {
    expect(SYSTEM_PROMPT_MAX).toBe(8000);
    expect(systemPromptLength("  abc \n")).toBe(3);
    expect(systemPromptLength("")).toBe(0);
    expect(systemPromptLength("😀😀")).toBe(2); // two UTF-16 pairs, two characters
  });
});

describe("showWelcome", () => {
  it("waits for settings and respects firstRunCompleted", () => {
    expect(showWelcome(null)).toBe(false);
    expect(showWelcome(base)).toBe(true);
    expect(showWelcome({ ...base, firstRunCompleted: true })).toBe(false);
    expect(showWelcome(base, true)).toBe(false);
  });
});

describe("providerOptions", () => {
  it("splits by kind and labels hosted providers", () => {
    const providers = [
      { id: "ollama", name: "Ollama", kind: "local" as const, endpoint: "http://127.0.0.1:11434" },
      { id: "openai", name: "OpenAI", kind: "remote" as const, endpoint: "https://api.openai.com/v1" },
    ];
    const out = providerOptions(providers, (p) => (p.kind === "remote" ? "Cloud" : null));
    expect(out.local).toEqual([{ id: "ollama", label: "Ollama" }]);
    expect(out.remote).toEqual([{ id: "openai", label: "OpenAI (Cloud)" }]);
  });
});

describe("validateSystemPrompt", () => {
  it("accepts ordinary text, empty text and allowed whitespace controls", () => {
    expect(validateSystemPrompt("", t)).toBeNull();
    expect(validateSystemPrompt("Be brief.\r\n\tIndented\nline", t)).toBeNull();
    expect(validateSystemPrompt("日本語 😀", t)).toBeNull();
  });
  it("allows exactly 8000 code points after trimming and rejects more", () => {
    expect(validateSystemPrompt(`  ${"a".repeat(8000)}  `, t)).toBeNull();
    expect(validateSystemPrompt("😀".repeat(8000), t)).toBeNull(); // code points, not UTF-16 units
    const message = validateSystemPrompt("a".repeat(8001), t);
    expect(message).toContain("too long");
    expect(message).toContain("8001");
  });
  it("rejects control characters other than \\n, \\r and \\t", () => {
    expect(validateSystemPrompt("a\u0000b", t)).toContain("U+0000");
    expect(validateSystemPrompt("bell\u0007", t)).toContain("U+0007");
    expect(validateSystemPrompt("a\u001bb", t)).toContain("U+001B");
    expect(validateSystemPrompt("a\u007fb", t)).toContain("U+007F");
    expect(validateSystemPrompt("a\u0085b", t)).toContain("U+0085");
    expect(validateSystemPrompt("a\u009fb", t)).toContain("U+009F");
    expect(validateSystemPrompt("a\u00a0b", t)).toBeNull(); // no-break space is not a control
  });
  it("words the problem in the catalogue's language", () => {
    expect(validateSystemPrompt("a".repeat(8001), t)).toBe(
      "The system prompt is too long: 8001 of 8000 characters allowed.",
    );
    expect(validateSystemPrompt("a".repeat(12001), catalogs.de.settings)).toBe(
      "Der System-Prompt ist zu lang: 12.001 von 8.000 erlaubten Zeichen.",
    );
    expect(validateSystemPrompt("a\u0007", catalogs.de.settings)).toContain("Steuerzeichen (U+0007)");
  });
});
