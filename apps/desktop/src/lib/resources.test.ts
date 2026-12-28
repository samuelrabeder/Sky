import { describe, expect, it } from "vitest";
import {
  componentName,
  describeNotice,
  formatMib,
  parseBudget,
  parseIdleMinutes,
  ramPressure,
  usageRows,
  withProfile,
} from "./resources";
import type { ResourceSnapshot } from "./types";
import { catalogs } from "../i18n/catalog";

const t = catalogs.en.resources;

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

describe("componentName", () => {
  it("names speech recognition in the user's language and leaves models alone", () => {
    expect(componentName("speech", catalogs.de.resources)).toBe("Spracherkennung");
    expect(componentName("ollama/qwen3:8b", t)).toBe("ollama/qwen3:8b");
  });
});

describe("parseBudget", () => {
  it("accepts empty and in-range values", () => {
    expect(parseBudget("", "RAM", t)).toEqual({ value: null });
    expect(parseBudget(" 4096 ", "RAM", t)).toEqual({ value: 4096 });
  });
  it("rejects fractions, signs and out-of-range values", () => {
    for (const bad of ["1.5", "-1", "abc", "255", "99999999"]) {
      expect(parseBudget(bad, "RAM", t)).toHaveProperty("error");
    }
  });
});

describe("parseIdleMinutes", () => {
  it("converts minutes to seconds and caps at one week", () => {
    expect(parseIdleMinutes("", t)).toEqual({ value: null });
    expect(parseIdleMinutes("0", t)).toEqual({ value: 0 });
    expect(parseIdleMinutes("10", t)).toEqual({ value: 600 });
    expect(parseIdleMinutes("10080", t)).toEqual({ value: 604800 });
    expect(parseIdleMinutes("10081", t)).toHaveProperty("error");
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
    expect(usageRows(snapshot, t).map((r) => r.category)).toEqual([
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
      }, t),
    ).toContain("8,192 of 32,768");
    expect(
      describeNotice({ kind: "tooLarge", neededMib: 20480, budgetMib: 8192 }, t),
    ).toContain("20 GiB");
    expect(
      describeNotice({ kind: "kvQuantisationWouldHelp", contextWithQ8: 16384 }, t),
    ).toContain("q8_0");
  });
  it("keeps the English wording and number format, and uses German numbers in German", () => {
    expect(describeNotice({ kind: "contextReduced", requested: 32768, granted: 8192 }, t)).toBe(
      "Context limited to 8,192 of 32,768 tokens to fit the budget.",
    );
    expect(describeNotice({ kind: "contextReduced", requested: 32768, granted: 8192 }, catalogs.de.resources)).toBe(
      "Kontext auf 8.192 von 32.768 Tokens begrenzt, damit er ins Budget passt.",
    );
    expect(parseBudget("abc", "RAM budget", t)).toEqual({ error: "RAM budget must be a whole number of MiB." });
    expect(parseIdleMinutes("10081", t)).toEqual({ error: "Idle time can be at most one week (10080 minutes)." });
  });
});

describe("resource texts", () => {
  it("counts threads in German with singular and plural", () => {
    expect(t.cpuValue("", 8)).toBe("Unknown, 8 threads");
    expect(catalogs.de.resources.cpuValue("", 1)).toBe("Unbekannt, 1 Thread");
    expect(catalogs.de.resources.cpuValue("Ryzen", 8)).toBe("Ryzen, 8 Threads");
  });
});
