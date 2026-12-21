import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { de, en } from "../i18n/messages/dot";
import { DOT_STATES } from "../lib/dot";
import { Dot } from "./Dot";

const render = (state: (typeof DOT_STATES)[number], strings = en) =>
  renderToStaticMarkup(createElement(Dot, { state, strings, onActivate: () => undefined }));

describe("Dot", () => {
  it("renders every state as data-phase with a spoken name", () => {
    for (const state of DOT_STATES) {
      const html = render(state);
      expect(html).toContain(`data-phase="${state}"`);
      expect(html).toContain(`aria-label="${en.label(en.state[state])}"`);
      expect(html).toMatch(/^<div class="dock"[^>]*><button type="button" class="orb"/);
    }
  });

  it("speaks German when given the German strings", () => {
    expect(render("thinking", de)).toContain('aria-label="Sky: denkt nach. Klicken öffnet den Chat."');
  });

  it("names every state in both languages", () => {
    for (const state of DOT_STATES) {
      expect(en.state[state]).not.toBe("");
      expect(de.state[state]).not.toBe("");
    }
  });
});

describe("dot.css", () => {
  const css = readFileSync(new URL("./dot.css", import.meta.url), "utf8");
  const motionStart = css.indexOf("@media (prefers-reduced-motion: no-preference)");
  const outside = css.slice(0, motionStart);
  const motion = css.slice(motionStart);

  it("animates only when the system allows motion", () => {
    expect(motionStart).toBeGreaterThan(0);
    expect(outside).not.toMatch(/\banimation(-name)?\s*:/);
    expect(outside).not.toMatch(/\btransition\s*:/);
  });

  it("keeps the still states still (no repaint while nothing happens)", () => {
    for (const still of ["idle", "armed", "typing", "paused", "error"]) {
      expect(motion).not.toContain(`[data-phase="${still}"]`);
    }
    // Rules without a phase may only set delays, which do nothing without an animation.
    const unscoped = motion
      .split("}")
      .filter((rule) => rule.includes("{") && !rule.includes("data-phase") && !rule.includes("@media"));
    for (const rule of unscoped) expect(rule).not.toMatch(/animation\s*:/);
  });

  it("gives every active state a motion", () => {
    for (const active of ["listening", "thinking", "working", "writing", "speaking"]) {
      expect(motion).toContain(`[data-phase="${active}"]`);
    }
  });
});
