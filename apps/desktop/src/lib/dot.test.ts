import { describe, expect, it } from "vitest";
import { DOT_STATES, dotState, isDotState, type DotInputs } from "./dot";

const base: DotInputs = { phase: null, hasText: false, tool: null, paused: false, failed: false, typing: false, voice: null };

describe("dotState", () => {
  it("is idle with nothing going on", () => {
    expect(dotState(base)).toBe("idle");
  });
  it("follows a reply: thinking until text arrives, then writing", () => {
    expect(dotState({ ...base, phase: "streaming" })).toBe("thinking");
    expect(dotState({ ...base, phase: "streaming", hasText: true })).toBe("writing");
    expect(dotState({ ...base, phase: "summarising" })).toBe("working");
  });
  it("shows a pause only while a request runs", () => {
    expect(dotState({ ...base, phase: "streaming", hasText: true, paused: true })).toBe("paused");
    expect(dotState({ ...base, paused: true })).toBe("idle");
  });
  it("works while a tool runs and pauses while permission is awaited", () => {
    expect(dotState({ ...base, phase: "streaming", tool: "running" })).toBe("working");
    expect(dotState({ ...base, phase: "streaming", hasText: true, tool: "waiting" })).toBe("paused");
    expect(dotState({ ...base, tool: "waiting" })).toBe("idle");
  });
  it("puts errors above work and listening above everything", () => {
    expect(dotState({ ...base, phase: "streaming", failed: true })).toBe("error");
    expect(dotState({ ...base, failed: true, voice: "listening" })).toBe("listening");
  });
  it("shows typing only when Sky itself is not busy", () => {
    expect(dotState({ ...base, typing: true })).toBe("typing");
    expect(dotState({ ...base, typing: true, phase: "streaming" })).toBe("thinking");
    expect(dotState({ ...base, typing: true, voice: "armed" })).toBe("armed");
    expect(dotState({ ...base, voice: "speaking" })).toBe("speaking");
  });
  it("reaches every state", () => {
    const reached = new Set<string>();
    const phases = [null, "summarising", "streaming"] as const;
    const voices = [null, "armed", "listening", "speaking"] as const;
    for (const phase of phases)
      for (const voice of voices)
        for (const flags of Array.from({ length: 16 }, (_, n) => n))
          reached.add(
            dotState({ phase, voice, tool: null, hasText: !!(flags & 1), paused: !!(flags & 2), failed: !!(flags & 4), typing: !!(flags & 8) }),
          );
    expect([...reached].sort()).toEqual([...DOT_STATES].sort());
  });
  it("checks values from outside", () => {
    expect(isDotState("writing")).toBe(true);
    expect(isDotState("dancing")).toBe(false);
    expect(isDotState(3)).toBe(false);
  });
});
