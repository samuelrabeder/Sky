import { describe, expect, it } from "vitest";
import {
  applyPromptEvent,
  capabilityLabel,
  defaultMode,
  describeScope,
  orderedChoices,
  reasonLabel,
  scopedPolicies,
  secondsLeft,
  type Capability,
  type PendingPrompt,
  type PolicyView,
  type Reason,
} from "./permissions";
import { catalogs } from "../i18n/catalog";

const t = catalogs.en.permissions;

const prompt = (id: number, extra: Partial<PendingPrompt> = {}): PendingPrompt => ({
  id,
  capability: "file.read",
  scope: "path:/home/u/a.txt",
  risk: "medium",
  source: "automation",
  tainted: false,
  summary: "Read a file",
  choices: ["allowOnce", "allowSession", "allowAlways", "deny", "denyAlways"],
  pinned: false,
  recipient: null,
  change: null,
  requestedAtMs: 1_000_000,
  timeoutSecs: 60,
  ...extra,
});

const policy = (capability: Capability, scope: string, mode: PolicyView["mode"]): PolicyView => ({
  capability,
  scope,
  mode,
  risk: "medium",
  createdAt: 0,
});

describe("withdrawn questions", () => {
  it("leave the queue; an unknown id changes nothing", () => {
    const state = { prompts: [prompt(1), prompt(2)], stopped: false };
    expect(applyPromptEvent(state, { type: "withdrawn", id: 1 }).prompts.map((p) => p.id)).toEqual([2]);
    expect(applyPromptEvent(state, { type: "withdrawn", id: 9 })).toBe(state);
  });
});

describe("orderedChoices", () => {
  it("puts refusing first so the focused default is the safe one", () => {
    expect(orderedChoices(["allowAlways", "allowOnce", "deny", "allowSession", "denyAlways"])).toEqual([
      "deny",
      "denyAlways",
      "allowOnce",
      "allowSession",
      "allowAlways",
    ]);
  });
  it("keeps only offered choices", () => {
    expect(orderedChoices(["allowOnce", "deny"])).toEqual(["deny", "allowOnce"]);
  });
});

describe("applyPromptEvent", () => {
  const empty = { prompts: [] as PendingPrompt[], stopped: false };
  it("adds questions in id order without duplicates", () => {
    let s = applyPromptEvent(empty, { type: "prompt", prompt: prompt(2) });
    s = applyPromptEvent(s, { type: "prompt", prompt: prompt(1) });
    s = applyPromptEvent(s, { type: "prompt", prompt: prompt(2) });
    expect(s.prompts.map((p) => p.id)).toEqual([1, 2]);
  });
  it("drops waiting questions when the emergency stop starts", () => {
    const s = applyPromptEvent({ prompts: [prompt(1)], stopped: false }, { type: "stopped", stopped: true });
    expect(s).toEqual({ prompts: [], stopped: true });
    expect(applyPromptEvent(s, { type: "stopped", stopped: false }).stopped).toBe(false);
  });
});

describe("secondsLeft", () => {
  it("counts down and never goes negative", () => {
    expect(secondsLeft(prompt(1), 1_000_000)).toBe(60);
    expect(secondsLeft(prompt(1), 1_000_000 + 59_001)).toBe(1);
    expect(secondsLeft(prompt(1), 1_000_000 + 120_000)).toBe(0);
  });
});

describe("scopes and policies", () => {
  it("describes scopes", () => {
    expect(describeScope("*", t)).toBe("Everywhere");
    expect(describeScope("app:firefox", t)).toBe("App: firefox");
    expect(describeScope("app:integration:mcp.files/read_file", t)).toBe("Tool “read_file” of the server “files”");
    expect(describeScope("host:api.example.com", t)).toBe("Server: api.example.com");
    expect(describeScope("path:/home/u/docs", t)).toBe("/home/u/docs");
    expect(describeScope("odd", t)).toBe("odd");
  });
  it("reads the capability-wide mode from the wildcard entry, defaulting to ask", () => {
    const list = [policy("file.read", "*", "denyAlways"), policy("file.write", "path:/a", "allowAlways")];
    expect(defaultMode(list, "file.read")).toBe("denyAlways");
    expect(defaultMode(list, "file.write")).toBe("ask");
  });
  it("groups narrower entries by capability in the given order", () => {
    const list = [
      policy("file.write", "path:/a", "allowAlways"),
      policy("file.read", "*", "denyAlways"),
      policy("input.mouse", "app:x", "allowSession"),
    ];
    const groups = scopedPolicies(list, ["input.mouse", "file.read", "file.write"]);
    expect(groups.map((g) => g.capability)).toEqual(["input.mouse", "file.write"]);
  });
  it("falls back to the identifier for values a newer backend may send", () => {
    expect(capabilityLabel("file.read", t)).toBe("Read files");
    expect(capabilityLabel("future.thing" as Capability, t)).toBe("future.thing");
    expect(reasonLabel("somethingNew" as Reason, t)).toBe("somethingNew");
  });
  it("names capabilities, reasons and scopes in the catalogue's language, English by default", () => {
    expect(capabilityLabel("file.read")).toBe("Read files");
    expect(describeScope("*")).toBe("Everywhere");
    const de = catalogs.de.permissions;
    expect(capabilityLabel("file.read", de)).toBe("Dateien lesen");
    expect(reasonLabel("emergencyStop", de)).toBe("Blockiert (Not-Aus)");
    expect(describeScope("*", de)).toBe("Überall");
    expect(describeScope("host:api.example.com", de)).toBe("Server: api.example.com");
  });
});
