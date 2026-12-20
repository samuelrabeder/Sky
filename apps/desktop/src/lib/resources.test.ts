import { describe, expect, it } from "vitest";
import {
  describeNotice,
  formatMib,
  parseBudget,
  parseIdleMinutes,
  ramPressure,
  usageRows,
  withProfile,
} from "./resources";
import type { ResourceSnapshot } from "./types";

const GIB = 1024 ** 3;

describe("formatMib", () => {
  it("uses binary units", () => {
    expect(formatMib(512)).toBe("512 MiB");
    expect(formatMib(1536)).toBe("1.5 GiB");
    expect(formatMib(2048)).toBe("2 GiB");
    expect(formatMib(12288)).toBe("12 GiB");
    expect(formatMib(-1)).toBe("–");
  });
});

describe("parseBudget", () => {
  it("accepts empty and in-range values", () => {
    expect(parseBudget("", "RAM")).toEqual({ value: null });
    expect(parseBudget(" 4096 ", "RAM")).toEqual({ value: 4096 });
  });
  it("rejects fractions, signs and out-of-range values", () => {
    for (const bad of ["1.5", "-1", "abc", "255", "99999999"]) {
      expect(parseBudget(bad, "RAM")).toHaveProperty("error");
    }
  });
});

describe("parseIdleMinutes", () => {
  it("converts minutes to seconds and caps at one week", () => {
    expect(parseIdleMinutes("")).toEqual({ value: null });
    expect(parseIdleMinutes("0")).toEqual({ value: 0 });
    expect(parseIdleMinutes("10")).toEqual({ value: 600 });
    expect(parseIdleMinutes("10080")).toEqual({ value: 604800 });
    expect(parseIdleMinutes("10081")).toHaveProperty("error");
  });
});

describe("withProfile", () => {
  const custom = {
    profile: "custom" as const,
    ramBudgetMib: 4096,
    vramBudgetMib: null,
    idleUnloadSecs: 0,
  };
  it("keeps budgets only for custom", () => {
    expect(withProfile(custom, "eco")).toEqual({
      profile: "eco",
      ramBudgetMib: null,
      vramBudgetMib: null,
      idleUnloadSecs: null,
    });
    expect(withProfile({ ...custom, profile: "balanced" }, "custom")).toEqual(
      custom,
    );
  });
});

describe("ramPressure", () => {
  const sys = (avail: number | null, total = 16 * GIB) => ({
    ramTotal: total,
    ramAvailable: avail,
    vramTotal: null,
    vramFree: null,
  });
  it("matches the governor's thresholds", () => {
    expect(ramPressure(sys(8 * GIB))).toBe("normal");
    expect(ramPressure(sys(1.2 * GIB))).toBe("elevated");
    expect(ramPressure(sys(0.4 * GIB))).toBe("critical");
    expect(ramPressure(sys(null))).toBeNull();
    expect(ramPressure(sys(GIB, 0))).toBeNull();
  });
});

describe("usageRows", () => {
  it("drops empty categories and sorts by size", () => {
    const snapshot: ResourceSnapshot = {
      byCategory: {
        backend: { ramBytes: 100, vramBytes: 0 },
        inference: { ramBytes: 1000, vramBytes: 500 },
        embeddings: { ramBytes: 0, vramBytes: 0 },
      },
      total: { ramBytes: 1100, vramBytes: 500 },
      components: [],
      system: {
        ramTotal: 0,
        ramAvailable: null,
        vramTotal: null,
        vramFree: null,
      },
    };
    expect(usageRows(snapshot).map((r) => r.category)).toEqual([
      "inference",
      "backend",
    ]);
  });
});

describe("describeNotice", () => {
  it("explains every notice in plain words", () => {
    expect(
      describeNotice({
        kind: "contextReduced",
        requested: 32768,
        granted: 8192,
      }),
    ).toContain("8,192 of 32,768");
    expect(
      describeNotice({ kind: "tooLarge", neededMib: 20480, budgetMib: 8192 }),
    ).toContain("20 GiB");
    expect(
      describeNotice({ kind: "kvQuantisationWouldHelp", contextWithQ8: 16384 }),
    ).toContain("q8_0");
  });
});
