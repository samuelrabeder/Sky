import { describe, expect, it } from "vitest";
import {
  applyPullEvent,
  describeOtherPull,
  initialPullProgress,
  pullAnnouncement,
  pullPercent,
  pullStatus,
  pullTotals,
  validateModelName,
} from "./pull";
import type { PullEvent } from "./types";
import { catalogs } from "../i18n/catalog";

const t = catalogs.en.models.pull;

const progress = (
  status: string,
  digest: string | null,
  total: number | null,
  completed: number | null,
): PullEvent => ({ type: "progress", status, digest, total, completed });

const fold = (events: PullEvent[]) => events.reduce(applyPullEvent, initialPullProgress);

describe("applyPullEvent", () => {
  it("keeps only the status for events without sizes", () => {
    const p = fold([progress("pulling manifest", null, null, null)]);
    expect(p.status).toBe("pulling manifest");
    expect(pullTotals(p)).toBeNull();
    expect(pullPercent(p)).toBeNull();
  });

  it("aggregates several layers", () => {
    const p = fold([
      progress("pulling aaa", "aaa", 1000, 250),
      progress("pulling bbb", "bbb", 3000, 0),
      progress("pulling bbb", "bbb", 3000, 1750),
    ]);
    expect(pullTotals(p)).toEqual({ completed: 2000, total: 4000 });
    expect(pullPercent(p)).toBe(50);
    expect(p.status).toBe("pulling bbb");
  });

  it("replaces a layer's earlier value instead of adding to it", () => {
    const p = fold([progress("x", "aaa", 100, 10), progress("x", "aaa", 100, 60)]);
    expect(pullTotals(p)).toEqual({ completed: 60, total: 100 });
  });

  it("keeps the completed bytes of a layer when an event only states the total", () => {
    const p = fold([progress("x", "aaa", 100, 40), progress("x", "aaa", 100, null)]);
    expect(pullTotals(p)).toEqual({ completed: 40, total: 100 });
  });

  it("clamps completed to total and the percentage to 0-100", () => {
    const p = fold([progress("x", "aaa", 100, 500)]);
    expect(pullTotals(p)).toEqual({ completed: 100, total: 100 });
    expect(pullPercent(p)).toBe(100);
  });

  it("ignores layers with a zero or invalid total", () => {
    const p = fold([progress("x", "aaa", 0, 0), progress("x", "bbb", Number.NaN, 1)]);
    expect(pullTotals(p)).toBeNull();
  });

  it("keeps the previous status for a blank one", () => {
    const p = fold([progress("downloading", "aaa", 10, 1), progress("  ", null, null, null)]);
    expect(p.status).toBe("downloading");
  });

  it("does not mutate its input", () => {
    const before = fold([progress("x", "aaa", 10, 1)]);
    const copy = JSON.stringify(before);
    applyPullEvent(before, progress("y", "aaa", 10, 5));
    expect(JSON.stringify(before)).toBe(copy);
  });

  it("finishes on done with 100 percent", () => {
    const p = fold([progress("x", "aaa", 10, 1), { type: "done" }]);
    expect(p.finished).toBe(true);
    expect(pullPercent(p)).toBe(100);
    expect(p.status).toBe("Done");
  });
});

describe("pullPercent", () => {
  it("rounds down so 100 only appears when finished", () => {
    expect(pullPercent(fold([progress("x", "a", 1000, 999)]))).toBe(99);
  });
});

describe("pullAnnouncement", () => {
  it("changes only at 10 percent steps", () => {
    const at = (completed: number) => pullAnnouncement(fold([progress("pulling", "a", 100, completed)]), t);
    expect(at(11)).toBe(at(19));
    expect(at(19)).not.toBe(at(20));
    expect(at(25)).toBe("pulling, 20 percent");
  });
  it("is the bare status without sizes and after completion", () => {
    expect(pullAnnouncement(fold([progress("pulling manifest", null, null, null)]), t)).toBe("pulling manifest");
    expect(pullAnnouncement(fold([{ type: "done" }]), t)).toBe("Done");
  });
  it("translates Sky's own status words but not the server's", () => {
    const de = catalogs.de.models.pull;
    expect(pullStatus(initialPullProgress, t)).toBe("Starting…");
    expect(pullStatus(initialPullProgress, de)).toBe("Wird gestartet …");
    expect(pullAnnouncement(fold([{ type: "done" }]), de)).toBe("Fertig");
    expect(pullAnnouncement(fold([progress("pulling", "a", 100, 25)]), de)).toBe("pulling, 20 Prozent");
  });
});

describe("monotonic percent", () => {
  it("does not drop when a further layer is announced", () => {
    const events: PullEvent[] = [
      progress("pulling aaa", "aaa", 1000, 900),
      progress("pulling bbb", "bbb", 9000, 0),
    ];
    expect(pullPercent(fold(events.slice(0, 1)))).toBe(90);
    expect(pullPercent(fold(events))).toBe(90);
  });
  it("does not drop when an older value arrives for a layer", () => {
    const p = fold([progress("x", "aaa", 100, 60), progress("x", "aaa", 100, 20)]);
    expect(pullTotals(p)).toEqual({ completed: 60, total: 100 });
    expect(pullPercent(p)).toBe(60);
  });
  it("keeps rising afterwards and ends at 100", () => {
    const p = fold([
      progress("x", "aaa", 1000, 900),
      progress("x", "bbb", 9000, 0),
      progress("x", "aaa", 1000, 1000),
      progress("x", "bbb", 9000, 9000),
    ]);
    expect(pullPercent(p)).toBe(100);
    expect(pullPercent(applyPullEvent(p, { type: "done" }))).toBe(100);
  });
});

describe("describeOtherPull", () => {
  it("names the model and provider", () => {
    expect(describeOtherPull("running", "llama3.2", "Ollama", t)).toBe("Downloading llama3.2 on Ollama.");
    expect(describeOtherPull("failed", "m", "P", t)).toMatch(/failed/);
  });
});

describe("validateModelName", () => {
  it("accepts usual names", () => {
    for (const name of ["llama3.2", "qwen2.5:7b-instruct-q4_K_M", "hf.co/user/repo:Q4_K_M", "a@sha256+x"]) {
      expect(validateModelName(name, t)).toBeNull();
    }
  });
  it("trims before checking", () => {
    expect(validateModelName("  llama3.2  ", t)).toBeNull();
  });
  it("rejects empty, long and odd names", () => {
    expect(validateModelName("   ", t)).toMatch(/Enter/);
    expect(validateModelName("a".repeat(201), t)).toMatch(/200/);
    expect(validateModelName("a".repeat(200), t)).toBeNull();
    expect(validateModelName("bad name", t)).toMatch(/letters/);
    expect(validateModelName("x;rm", t)).toMatch(/letters/);
    expect(validateModelName("/abs", t)).toMatch(/start/);
    expect(validateModelName("-flag", t)).toMatch(/start/);
    expect(validateModelName("a/../b", t)).toMatch(/\.\./);
  });
});
