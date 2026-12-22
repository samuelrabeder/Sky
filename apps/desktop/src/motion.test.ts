/**
 * Reduced motion: every looping Tailwind animation in the app's components must be gated with
 * `motion-safe:`, so it stops under `prefers-reduced-motion: reduce`. One-shot entry animations
 * (`animate-in`, `animate-slide-in`) are switched off in styles.css and checked by e2e/app/layout.spec.ts.
 */
import { readdirSync, readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const root = new URL("./", import.meta.url);
const files = [
  "App.tsx",
  ...readdirSync(new URL("components/", root))
    .filter((f) => f.endsWith(".tsx"))
    .map((f) => `components/${f}`),
  ...readdirSync(new URL("ui/", root))
    .filter((f) => f.endsWith(".tsx"))
    .map((f) => `ui/${f}`),
  ...readdirSync(new URL("dot/", root))
    .filter((f) => f.endsWith(".tsx"))
    .map((f) => `dot/${f}`),
];

const LOOPING = /(^|[\s"'`{])((?:[a-z-]+:)*)animate-(pulse|spin|ping|bounce)\b/g;

describe("reduced motion", () => {
  it("scans the app's component files", () => {
    expect(files.length).toBeGreaterThan(10);
  });

  it.each(files)("%s gates looping animations with motion-safe:", (file) => {
    const source = readFileSync(new URL(file, root), "utf8");
    const ungated: string[] = [];
    for (const match of source.matchAll(LOOPING)) {
      if (!(match[2] ?? "").split(":").includes("motion-safe")) {
        const line = source.slice(0, match.index).split("\n").length;
        ungated.push(`${file}:${line} animate-${match[3]}`);
      }
    }
    expect(ungated).toEqual([]);
  });
});
