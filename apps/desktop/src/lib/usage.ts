import type { Catalog } from "../i18n/catalog";

/** Token counts for display: 950 stays "950", 3100 becomes "3.1k", 12000 "12k", 1,500,000 "1.5M". */
export function formatTokens(n: number): string {
  if (!Number.isFinite(n) || n < 0) return "0";
  if (n < 1000) return String(Math.round(n));
  if (n < 1_000_000) {
    const k = n / 1000;
    return `${k >= 100 || Number.isInteger(k) ? Math.round(k) : k.toFixed(1).replace(/\.0$/, "")}k`;
  }
  const m = n / 1_000_000;
  return `${Number.isInteger(m) ? m : m.toFixed(1).replace(/\.0$/, "")}M`;
}

export interface ReplyUsage {
  promptTokens?: number;
  completionTokens?: number;
  tokensPerSecond?: number;
}

/**
 * The per-reply line: prompt tokens, completion tokens and tokens per second, each only when the
 * provider reported it (no estimates). Null when nothing was reported.
 */
export function usageLine(usage: ReplyUsage, t: Catalog["chat"]["usage"]): string | null {
  const parts: string[] = [];
  if (usage.promptTokens !== undefined) parts.push(t.prompt(usage.promptTokens));
  if (usage.completionTokens !== undefined) parts.push(t.completion(usage.completionTokens));
  if (usage.tokensPerSecond !== undefined) parts.push(`${usage.tokensPerSecond.toFixed(1)} tok/s`);
  return parts.length === 0 ? null : parts.join(" · ");
}

export type MeterLevel = "ok" | "warn" | "danger";

export interface Meter {
  /** "≈ 3.1k / 8k", or "≈ 3.1k" when the window is unknown. */
  label: string;
  /** Share of the window, 0..1 (capped); null when the window is unknown. */
  ratio: number | null;
  level: MeterLevel;
}

export const METER_WARN = 0.7;
export const METER_DANGER = 0.9;

/** The context meter: the estimate against the model's window; warning from 70 %, danger from 90 %. */
export function contextMeter(estimate: number, contextWindow: number | null): Meter {
  const used = formatTokens(estimate);
  if (contextWindow === null || !Number.isFinite(contextWindow) || contextWindow <= 0) {
    return { label: `≈ ${used}`, ratio: null, level: "ok" };
  }
  const share = estimate / contextWindow;
  const level: MeterLevel = share >= METER_DANGER ? "danger" : share >= METER_WARN ? "warn" : "ok";
  return { label: `≈ ${used} / ${formatTokens(contextWindow)}`, ratio: Math.min(1, share), level };
}
