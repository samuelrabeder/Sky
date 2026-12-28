import { describe, expect, it } from "vitest";
import type { ModelUsage, UsageReport } from "./types";
import { limitOf, modelRows, parseTokenLimit, rateShare, shareOf, sum, uncountedOf } from "./usageView";

const used = (providerId: string, modelId: string, tokens: number, patch: Partial<ModelUsage> = {}): ModelUsage => ({
  providerId,
  modelId,
  requests: 1,
  uncounted: 0,
  promptTokens: tokens,
  completionTokens: 0,
  cachedTokens: 0,
  reasoningTokens: 0,
  costMicros: null,
  ...patch,
});

const report: UsageReport = {
  today: [used("a", "m", 5)],
  week: [used("a", "m", 20), used("b", "m", 90)],
  month: [used("a", "x", 70, { uncounted: 2 }), used("a", "m", 30, { uncounted: 1 })],
  days: [],
  limits: [{ providerId: "a", monthlyTokens: 100, usedTokens: 100, resetsAt: 0 }],
};

describe("usage view", () => {
  it("shows 100 % only when the limit is reached", () => {
    expect(shareOf(999, 1000)).toMatchObject({ percent: 99, level: "danger" });
    expect(shareOf(1000, 1000)).toMatchObject({ percent: 100, ratio: 1 });
    expect(shareOf(5000, 1000)).toMatchObject({ percent: 100, ratio: 1 });
    expect(shareOf(700, 1000).level).toBe("warn");
    expect(shareOf(0, 1000)).toMatchObject({ percent: 0, level: "ok" });
  });

  it("joins the periods per provider and model", () => {
    expect(modelRows(report)).toEqual([
      { providerId: "a", modelId: "x", today: 0, week: 0, month: 70 },
      { providerId: "a", modelId: "m", today: 5, week: 20, month: 30 },
      // Used this week, but last month.
      { providerId: "b", modelId: "m", today: 0, week: 90, month: 0 },
    ]);
  });

  it("finds the limit and the uncounted requests of one provider", () => {
    expect(limitOf(report, "a")?.monthlyTokens).toBe(100);
    expect(limitOf(report, "b")).toBeNull();
    expect(limitOf(null, "a")).toBeNull();
    expect(uncountedOf(report, "a")).toBe(3);
    expect(uncountedOf(report, "b")).toBe(0);
  });

  it("never adds up costs of different units", () => {
    const total = sum([used("a", "m", 1, { costMicros: 5 }), used("b", "m", 2, { costMicros: 7 })]);
    expect(total).toMatchObject({ requests: 2, promptTokens: 3, costMicros: null });
  });

  it("compares a rate limit only when the service named both numbers", () => {
    const base = { name: "requests", resetsAt: null };
    expect(rateShare({ ...base, limit: 50, remaining: 40 })).toMatchObject({ used: 10, limit: 50 });
    expect(rateShare({ ...base, limit: 50, remaining: null })).toBeNull();
    expect(rateShare({ ...base, limit: null, remaining: 3 })).toBeNull();
    expect(rateShare({ ...base, limit: 10, remaining: 12 })?.used).toBe(0);
  });

  it.each([
    ["500000", 500_000],
    ["500.000", 500_000],
    ["1,000,000", 1_000_000],
    ["1 000 000", 1_000_000],
    ["500k", 500_000],
    ["1.5M", 1_500_000],
    [" 1,5 m ", 1_500_000],
    ["", null],
    ["0", null],
    ["-5", null],
    ["1.5", null],
    ["1.000,000", null],
    ["abc", null],
    ["1e9", null],
    ["99999999999M", null],
  ])("reads %j as %j", (text, tokens) => {
    expect(parseTokenLimit(text)).toBe(tokens);
  });
});
