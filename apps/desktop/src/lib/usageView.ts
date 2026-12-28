import type { ModelUsage, RateLimit, UsageLimit, UsageReport, UsageTotals } from "./types";
import { METER_DANGER, METER_WARN, type MeterLevel } from "./usage";

// Numbers for the usage button, its panel and Settings, Usage. Only what a service reported or the
// user set is shown: a bar exists only where there is a limit to compare with.

export const PERIODS = ["today", "week", "month"] as const;
export type Period = (typeof PERIODS)[number];

export interface Share {
  /** 0..1, capped. */
  ratio: number;
  percent: number;
  level: MeterLevel;
}

/** How much of `limit` is used. A started percent is not rounded up to 100 before the limit is reached. */
export function shareOf(used: number, limit: number): Share {
  const raw = limit > 0 ? used / limit : 1;
  const ratio = Math.min(1, Math.max(0, raw));
  return {
    ratio,
    percent: raw >= 1 ? 100 : Math.min(99, Math.round(ratio * 100)),
    level: raw >= METER_DANGER ? "danger" : raw >= METER_WARN ? "warn" : "ok",
  };
}

export function tokensOf(u: UsageTotals): number {
  return u.promptTokens + u.completionTokens;
}

export function limitOf(report: UsageReport | null, providerId: string): UsageLimit | null {
  return report?.limits.find((l) => l.providerId === providerId) ?? null;
}

/** Requests of this month whose tokens are unknown, so the limit does not include them. */
export function uncountedOf(report: UsageReport, providerId: string): number {
  return report.month.reduce((n, u) => (u.providerId === providerId ? n + u.uncounted : n), 0);
}

export interface ModelRow {
  providerId: string;
  modelId: string;
  today: number;
  week: number;
  month: number;
}

/** One row per model with the tokens of each period, most used this month first. */
export function modelRows(report: UsageReport): ModelRow[] {
  const rows = new Map<string, ModelRow>();
  for (const period of PERIODS) {
    for (const u of report[period]) {
      const key = JSON.stringify([u.providerId, u.modelId]);
      const row = rows.get(key) ?? { providerId: u.providerId, modelId: u.modelId, today: 0, week: 0, month: 0 };
      row[period] = tokensOf(u);
      rows.set(key, row);
    }
  }
  // A week can begin in the previous month, so the month alone does not order every row.
  return [...rows.values()].sort((a, b) => b.month - a.month || b.week - a.week);
}

export function sum(rows: readonly ModelUsage[]): UsageTotals {
  const total: UsageTotals = {
    requests: 0,
    uncounted: 0,
    promptTokens: 0,
    completionTokens: 0,
    cachedTokens: 0,
    reasoningTokens: 0,
    costMicros: null,
  };
  for (const u of rows) {
    total.requests += u.requests;
    total.uncounted += u.uncounted;
    total.promptTokens += u.promptTokens;
    total.completionTokens += u.completionTokens;
    total.cachedTokens += u.cachedTokens;
    total.reasoningTokens += u.reasoningTokens;
  }
  // Costs are in each provider's own unit, so they are never added up.
  return total;
}

/** The used part of a service's rate limit, or null when it did not name both numbers. */
export function rateShare(limit: RateLimit): { used: number; limit: number; share: Share } | null {
  if (limit.limit === null || limit.remaining === null || limit.limit <= 0) return null;
  const used = Math.max(0, limit.limit - limit.remaining);
  return { used, limit: limit.limit, share: shareOf(used, limit.limit) };
}

/**
 * A typed token limit: "500000", "500.000", "500k", "1.5M" or "1,5 M". Null when it is not a whole
 * number of tokens the backend accepts.
 */
export function parseTokenLimit(text: string): number | null {
  const m = /^(\d[\d.,\s]*?)\s*([km])?$/i.exec(text.trim());
  if (!m) return null;
  const digits = (m[1] ?? "").replace(/\s/g, "");
  const unit = m[2]?.toLowerCase();
  let value: number;
  if (/^\d+$/.test(digits)) value = Number(digits);
  else if (/^\d{1,3}(?:([.,])\d{3})(?:\1\d{3})*$/.test(digits) && !unit) value = Number(digits.replace(/[.,]/g, ""));
  else if (/^\d+[.,]\d+$/.test(digits) && unit) value = Number(digits.replace(",", "."));
  else return null;
  value = Math.round(value * (unit === "m" ? 1_000_000 : unit === "k" ? 1000 : 1));
  return value >= 1 && Number.isSafeInteger(value) ? value : null;
}
