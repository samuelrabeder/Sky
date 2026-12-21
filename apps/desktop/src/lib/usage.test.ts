import { describe, expect, it } from "vitest";
import { catalogs } from "../i18n/catalog";
import { contextMeter, formatTokens, usageLine } from "./usage";

describe("formatTokens", () => {
  it("abbreviates thousands and millions", () => {
    expect(formatTokens(0)).toBe("0");
    expect(formatTokens(950)).toBe("950");
    expect(formatTokens(1000)).toBe("1k");
    expect(formatTokens(3100)).toBe("3.1k");
    expect(formatTokens(8192)).toBe("8.2k");
    expect(formatTokens(32768)).toBe("32.8k");
    expect(formatTokens(128000)).toBe("128k");
    expect(formatTokens(1_500_000)).toBe("1.5M");
    expect(formatTokens(-5)).toBe("0");
    expect(formatTokens(Number.NaN)).toBe("0");
  });
});

describe("usageLine", () => {
  it("lists only what the provider reported", () => {
    expect(usageLine({ promptTokens: 120, completionTokens: 45, tokensPerSecond: 32.14 }, catalogs.en.chat.usage)).toBe(
      "120 prompt · 45 completion · 32.1 tok/s",
    );
    expect(usageLine({ completionTokens: 45 }, catalogs.en.chat.usage)).toBe("45 completion");
    expect(usageLine({ promptTokens: 0, completionTokens: 0 }, catalogs.en.chat.usage)).toBe("0 prompt · 0 completion");
    expect(usageLine({}, catalogs.en.chat.usage)).toBeNull();
    expect(usageLine({ promptTokens: 5, completionTokens: 2 }, catalogs.de.chat.usage)).toBe("5 Prompt · 2 Antwort");
  });
});

describe("contextMeter", () => {
  it("shows an estimate against the window", () => {
    expect(contextMeter(3100, 8000)).toEqual({ label: "≈ 3.1k / 8k", ratio: 3100 / 8000, level: "ok" });
  });
  it("turns to warning at 70 % and danger at 90 %", () => {
    expect(contextMeter(699, 1000).level).toBe("ok");
    expect(contextMeter(700, 1000).level).toBe("warn");
    expect(contextMeter(899, 1000).level).toBe("warn");
    expect(contextMeter(900, 1000).level).toBe("danger");
    expect(contextMeter(5000, 1000).ratio).toBe(1);
  });
  it("shows only the estimate when the window is unknown", () => {
    expect(contextMeter(3100, null)).toEqual({ label: "≈ 3.1k", ratio: null, level: "ok" });
    expect(contextMeter(10, 0).ratio).toBeNull();
  });
});
