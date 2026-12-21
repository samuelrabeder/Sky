import { describe, expect, it } from "vitest";
import { formatBytes, formatTimestamp } from "./format";

describe("formatBytes", () => {
  it("formats common sizes", () => {
    expect(formatBytes(0)).toBe("0 B");
    expect(formatBytes(999)).toBe("999 B");
    expect(formatBytes(1536)).toBe("1.54 KB");
    expect(formatBytes(2_000_000)).toBe("2 MB");
    expect(formatBytes(3_200_000_000)).toBe("3.2 GB");
    expect(formatBytes(14_500_000_000)).toBe("14.5 GB");
    expect(formatBytes(120_000_000_000)).toBe("120 GB");
  });
  it("uses the decimal separator of a given language", () => {
    expect(formatBytes(1536, "de")).toBe("1,54 KB");
    expect(formatBytes(3_200_000_000, "de")).toBe("3,2 GB");
    expect(formatBytes(120_000_000_000, "de")).toBe("120 GB");
    expect(formatBytes(1536, "en")).toBe("1.54 KB");
    expect(formatBytes(1_234, "de")).toBe("1,23 KB");
  });
  it("returns null for unusable values", () => {
    expect(formatBytes(null)).toBeNull();
    expect(formatBytes(undefined)).toBeNull();
    expect(formatBytes(-1)).toBeNull();
    expect(formatBytes(Number.NaN)).toBeNull();
  });
});

describe("formatTimestamp", () => {
  it("returns null for empty and the input for unparsable text", () => {
    expect(formatTimestamp(null)).toBeNull();
    expect(formatTimestamp("")).toBeNull();
    expect(formatTimestamp("yesterday")).toBe("yesterday");
  });
  it("formats a valid timestamp", () => {
    const text = formatTimestamp("2026-12-19T10:30:00Z", "en-US");
    expect(text).toMatch(/2026/);
  });
});
