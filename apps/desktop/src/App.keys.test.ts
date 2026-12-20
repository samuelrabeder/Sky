/**
 * Regression check: elements in App.tsx that are keyed by the same expression end up as siblings
 * (MessageList and Composer both follow the open chat). React treats duplicate sibling keys as
 * undefined behaviour and left stale message lists in the DOM (chapter 07 part 3 practical test).
 */
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

describe("App.tsx keys", () => {
  it("never reuse one key expression for two elements", () => {
    const text = readFileSync(join(__dirname, "App.tsx"), "utf8");
    const keys = [...text.matchAll(/\bkey=\{(?:[^{}\n]|\{[^{}\n]*\})*\}/g)].map((m) => m[0]);
    const repeated = keys.filter((k, i) => keys.indexOf(k) !== i);
    expect(keys.length).toBeGreaterThan(0);
    expect(repeated).toEqual([]);
  });
});
