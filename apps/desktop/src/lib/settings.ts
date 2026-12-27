import type { Catalog } from "../i18n/catalog";
import type { AppSettings, ModelRef, ProviderInfo, ResourceSettings, SettingsPatch, VoiceSettings } from "./types";

/** Longest system prompt, in characters after trimming (ADR 0006); the backend enforces it too. */
export const SYSTEM_PROMPT_MAX = 8000;

/** Characters as the backend counts them (Unicode scalar values, not UTF-16 units), after trimming. */
export function systemPromptLength(text: string): number {
  return Array.from(text.trim()).length;
}

function isForbiddenControl(code: number): boolean {
  if (code === 0x09 || code === 0x0a || code === 0x0d) return false; // tab, newline, carriage return
  return code < 0x20 || (code >= 0x7f && code <= 0x9f);
}

/**
 * Checks a system prompt the way the backend does: at most 8000 code points after trimming and
 * no control characters except newline, carriage return and tab. Returns the problem (in the
 * language of `t`), or null.
 */
export function validateSystemPrompt(text: string, t: Catalog["settings"]): string | null {
  const length = systemPromptLength(text);
  if (length > SYSTEM_PROMPT_MAX) return t.systemPromptTooLong(length, SYSTEM_PROMPT_MAX);
  for (const ch of text) {
    const code = ch.codePointAt(0) ?? 0;
    if (isForbiddenControl(code)) {
      return t.systemPromptControl(code.toString(16).toUpperCase().padStart(4, "0"));
    }
  }
  return null;
}

/**
 * The model id of the default chat model, but only when `providerId` is the provider it names.
 * Used to prefer it over the remembered model for that provider.
 */
export function preferredModelFor(settings: AppSettings | null, providerId: string): string | null {
  const ref = settings?.defaultChatModel;
  return ref && ref.providerId === providerId ? ref.modelId : null;
}

/** Whether a default chat model still names a configured provider. */
export function defaultModelProviderExists(
  ref: ModelRef | null,
  providers: readonly Pick<ProviderInfo, "id">[],
): boolean {
  return ref !== null && providers.some((p) => p.id === ref.providerId);
}

/** Same model reference? (`null` equals `null`.) */
export function sameModelRef(a: ModelRef | null, b: ModelRef | null): boolean {
  if (a === null || b === null) return a === b;
  return a.providerId === b.providerId && a.modelId === b.modelId;
}

/** Same resource settings? */
export function sameResources(a: ResourceSettings, b: ResourceSettings): boolean {
  return (
    a.profile === b.profile &&
    a.ramBudgetMib === b.ramBudgetMib &&
    a.vramBudgetMib === b.vramBudgetMib &&
    a.idleUnloadSecs === b.idleUnloadSecs
  );
}

/** Same voice settings? */
export function sameVoice(a: VoiceSettings, b: VoiceSettings): boolean {
  return (
    a.enabled === b.enabled && a.pttHotkey === b.pttHotkey && a.autoSend === b.autoSend && a.language === b.language
  );
}

/** Keeps only the fields of `patch` that differ from `current`, so no-op saves are skipped. */
export function changedFields(current: AppSettings, patch: SettingsPatch): SettingsPatch {
  const out: SettingsPatch = {};
  if (patch.theme !== undefined && patch.theme !== current.theme) out.theme = patch.theme;
  if (patch.language !== undefined && patch.language !== current.language) out.language = patch.language;
  if (patch.hotkey !== undefined && patch.hotkey !== current.hotkey) out.hotkey = patch.hotkey;
  if (patch.autostart !== undefined && patch.autostart !== current.autostart) out.autostart = patch.autostart;
  if (patch.alwaysOnTop !== undefined && patch.alwaysOnTop !== current.alwaysOnTop) {
    out.alwaysOnTop = patch.alwaysOnTop;
  }
  if (patch.defaultChatModel !== undefined && !sameModelRef(patch.defaultChatModel, current.defaultChatModel)) {
    out.defaultChatModel = patch.defaultChatModel;
  }
  if (patch.firstRunCompleted !== undefined && patch.firstRunCompleted !== current.firstRunCompleted) {
    out.firstRunCompleted = patch.firstRunCompleted;
  }
  if (patch.autoCompress !== undefined && patch.autoCompress !== current.autoCompress) {
    out.autoCompress = patch.autoCompress;
  }
  if (patch.resources !== undefined && !sameResources(patch.resources, current.resources)) {
    out.resources = patch.resources;
  }
  if (patch.voice !== undefined && !sameVoice(patch.voice, current.voice)) {
    out.voice = patch.voice;
  }
  if (patch.tools !== undefined && patch.tools.enabled !== current.tools.enabled) {
    out.tools = patch.tools;
  }
  if (patch.systemPrompt !== undefined && patch.systemPrompt.trim() !== current.systemPrompt.trim()) {
    out.systemPrompt = patch.systemPrompt;
  }
  return out;
}

/**
 * Whether the welcome card belongs in the empty state. Not before the settings were read, and not
 * once it was dismissed in this session (a failed save of `firstRunCompleted` must not bring it
 * back on "New chat").
 */
export function showWelcome(settings: AppSettings | null, dismissed = false): boolean {
  return settings !== null && !settings.firstRunCompleted && !dismissed;
}

export interface ProviderOption {
  id: string;
  /** Plain text for a `<select>` option (options cannot hold badges). */
  label: string;
}

/** Providers for the default-model select, local first, hosted ones marked "(Cloud)" or "(Network)". */
export function providerOptions(
  providers: readonly (ProviderInfo & { preset?: string })[],
  badgeLabel: (p: ProviderInfo & { preset?: string }) => string | null,
): { local: ProviderOption[]; remote: ProviderOption[] } {
  const option = (p: ProviderInfo & { preset?: string }): ProviderOption => {
    const badge = badgeLabel(p);
    return { id: p.id, label: badge ? `${p.name} (${badge})` : p.name };
  };
  return {
    local: providers.filter((p) => p.kind === "local").map(option),
    remote: providers.filter((p) => p.kind === "remote").map(option),
  };
}
