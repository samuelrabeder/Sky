import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { contrast } from "./contrast";

const css = readFileSync(new URL("./tokens.css", import.meta.url), "utf8");

/** Variables declared in the first block that starts with `selector {`. */
function block(selector: string): Record<string, string> {
  const start = css.indexOf(`${selector} {`);
  if (start < 0) throw new Error(`no block for ${selector}`);
  const end = css.indexOf("}", start);
  const vars: Record<string, string> = {};
  for (const m of css.slice(start, end).matchAll(/--sky-([a-z-]+):\s*([^;]+);/g)) {
    if (m[1] && m[2]) vars[m[1]] = m[2].trim();
  }
  return vars;
}

const light = block(":root");
const dark = block(":root.dark");
// The media-query copy sits one level deeper; read it from its own selector.
const system = block("  :root:not(.light)");

const themes = { light, dark } as const;

describe("tokens", () => {
  it("declares the same variables in light and dark", () => {
    expect(Object.keys(dark).sort()).toEqual(Object.keys(light).sort());
  });

  it("keeps the system-dark block identical to .dark", () => {
    expect(system).toEqual(dark);
  });

  // Text pairs: WCAG 2.2 AA, 4.5:1 for normal text.
  const textPairs: [string, string][] = [
    ["fg", "canvas"],
    ["fg", "surface"],
    ["fg", "sunken"],
    ["fg", "rail"],
    ["muted", "rail"],
    ["muted", "canvas"],
    ["muted", "surface"],
    ["muted", "sunken"],
    ["subtle", "surface"],
    ["subtle", "canvas"],
    ["accent", "surface"],
    ["accent", "canvas"],
    ["accent", "accent-soft"],
    ["accent-fg", "accent"],
    ["ink-fg", "ink"],
    ["danger", "surface"],
    ["danger", "danger-soft"],
    ["warn", "surface"],
    ["warn", "warn-soft"],
    ["ok", "surface"],
    ["ok", "ok-soft"],
    ["fg", "danger-soft"],
    ["fg", "warn-soft"],
    ["fg", "ok-soft"],
    ["fg", "accent-soft"],
    ["muted", "danger-soft"],
    ["muted", "warn-soft"],
    ["muted", "ok-soft"],
    ["muted", "accent-soft"],
  ];

  for (const [name, vars] of Object.entries(themes)) {
    describe(name, () => {
      for (const [fg, bg] of textPairs) {
        it(`text ${fg} on ${bg} has contrast >= 4.5`, () => {
          expect(contrast(vars[fg] ?? "", vars[bg] ?? "")).toBeGreaterThanOrEqual(4.5);
        });
      }
      // Non-text UI (control outlines, focus ring): WCAG 1.4.11, 3:1.
      for (const [fg, bg] of [
        ["control", "surface"],
        ["control", "canvas"],
        ["accent", "surface"],
        ["accent", "canvas"],
      ] as const) {
        it(`outline ${fg} against ${bg} has contrast >= 3`, () => {
          expect(contrast(vars[fg] ?? "", vars[bg] ?? "")).toBeGreaterThanOrEqual(3);
        });
      }
    });
  }
});

describe("contrast()", () => {
  it("matches the WCAG reference values", () => {
    expect(contrast("#000000", "#ffffff")).toBeCloseTo(21, 5);
    expect(contrast("#ffffff", "#ffffff")).toBeCloseTo(1, 5);
    expect(contrast("#777777", "#ffffff")).toBeCloseTo(4.48, 2);
  });
  it("rejects non-hex input", () => {
    expect(() => contrast("red", "#fff")).toThrow();
  });
});
