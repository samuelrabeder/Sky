import { describe, expect, it } from "vitest";
import { catalogs } from "../i18n/catalog";
import { reducer, toHistory, type Turn } from "./conversation";
import { finalPatch, parseStoredUsage } from "./persist";
import { changedFields } from "./settings";
import {
  closeSteps,
  connectedQuestion,
  holdsOutsideContent,
  openStep,
  parseSteps,
  sourceLabel,
  stepNote,
  toolLabel,
  toolsOffered,
  withStep,
} from "./tools";
import type { AppSettings, ToolStep } from "./types";

const t = catalogs.en.tools;
const step = (patch: Partial<ToolStep> = {}): ToolStep => ({
  id: 1,
  tool: "read_file",
  target: "/home/u/a.txt",
  status: "running",
  ...patch,
});
const reply = (steps: ToolStep[]): Turn => ({ id: "a", role: "assistant", content: "ok", status: "done", steps });
const streaming = (): Turn[] =>
  reducer([], { type: "send", userId: "u", assistantId: "a", content: "Read it" });

describe("steps", () => {
  it("replaces a known step in place and appends a new one", () => {
    const first = withStep(undefined, step({ status: "waiting" }));
    const second = withStep(first, step({ id: 2 }));
    expect(withStep(second, step({ status: "done" })).map((s) => [s.id, s.status])).toEqual([
      [1, "done"],
      [2, "running"],
    ]);
  });
  it("reports what the newest step is doing", () => {
    expect(openStep(undefined)).toBeNull();
    expect(openStep([step({ status: "waiting" })])).toBe("waiting");
    expect(openStep([step(), step({ id: 2, status: "done" })])).toBeNull();
  });
  it("closes only open steps", () => {
    expect(closeSteps([step(), step({ id: 2, status: "done" })])).toEqual([
      step({ status: "failed", reason: "stopped" }),
      step({ id: 2, status: "done" }),
    ]);
  });
});

describe("steps in a reply", () => {
  it("collects step events and marks an unfinished one as stopped when the reply is stopped", () => {
    let turns = reducer(streaming(), { type: "event", id: "a", event: { type: "toolStep", ...step({ status: "waiting" }) } });
    turns = reducer(turns, { type: "event", id: "a", event: { type: "toolStep", ...step() } });
    expect(turns[1]?.steps).toEqual([step()]);
    turns = reducer(turns, { type: "cancelled", id: "a" });
    expect(turns[1]?.steps).toEqual([step({ status: "failed", reason: "stopped" })]);
  });
  it("notes that the limit was reached", () => {
    const turns = reducer(streaming(), { type: "event", id: "a", event: { type: "done", finishReason: "toolLimit", usage: null } });
    expect(turns[1]).toMatchObject({ status: "done", toolLimit: true });
  });
  it("never sends steps back to the model", () => {
    const history = toHistory([{ id: "u", role: "user", content: "hi", status: "done" }, reply([step({ status: "done" })])]);
    expect(history).toEqual([
      { role: "user", content: "hi" },
      { role: "assistant", content: "ok" },
    ]);
  });
});

describe("storing steps", () => {
  it("reads back what was stored", () => {
    const steps = [step({ status: "done" }), step({ id: 2, status: "denied", reason: "refused" })];
    const patch = finalPatch({ ...reply(steps), toolLimit: true });
    expect(parseStoredUsage(JSON.parse(JSON.stringify(patch.usage)))).toMatchObject({ steps, toolLimit: true });
  });
  it("stays below the store's limit with the longest targets", () => {
    const steps = Array.from({ length: 40 }, (_, i) => step({ id: i + 1, status: "done", target: `/${"ü€".repeat(150)}` }));
    const usage = JSON.stringify(finalPatch(reply(steps)).usage);
    expect(new TextEncoder().encode(usage).length).toBeLessThan(16 * 1024);
  });
  it("drops malformed steps and never restores an open one", () => {
    expect(parseSteps("x")).toEqual([]);
    expect(
      parseSteps([null, { id: 1 }, { id: 2, tool: "read_file", status: "odd" }, { id: 3, tool: "x", status: "running", reason: "odd" }]),
    ).toEqual([{ id: 3, tool: "x", target: "", status: "failed", reason: "stopped" }]);
  });
});

describe("holdsOutsideContent", () => {
  it("counts what tools read, not the time or refused calls", () => {
    expect(holdsOutsideContent([reply([step({ status: "done" })])])).toBe(true);
    expect(holdsOutsideContent([reply([step({ tool: "unknown", status: "done" })])])).toBe(true);
    expect(holdsOutsideContent([reply([step({ status: "failed", reason: "stopped" })])])).toBe(true);
    expect(holdsOutsideContent([reply([step({ tool: "current_time", status: "done" })])])).toBe(false);
    expect(holdsOutsideContent([reply([step({ status: "denied", reason: "refused" })])])).toBe(false);
    expect(holdsOutsideContent([reply([step({ status: "failed", reason: "notFound" })])])).toBe(false);
  });
  it("counts attachments", () => {
    const user: Turn = { id: "u", role: "user", content: "x", status: "done" };
    expect(holdsOutsideContent([user])).toBe(false);
    expect(
      holdsOutsideContent([{ ...user, attachments: { shown: "x", files: [{ name: "a", text: "b" }], images: [] } }]),
    ).toBe(true);
  });
});

describe("toolsOffered", () => {
  it("needs the setting and a model that can use tools", () => {
    expect(toolsOffered(false, true, true)).toBe(false);
    expect(toolsOffered(true, false, true)).toBe(false);
    expect(toolsOffered(true, true, null)).toBe(true);
    expect(toolsOffered(true, true, false)).toBe(false);
  });
  it("waits for the user when the server does not say", () => {
    expect(toolsOffered(true, null, null)).toBe(false);
    expect(toolsOffered(true, null, true)).toBe(true);
  });
});

describe("texts", () => {
  it("names tools and sources, unknown ones as they are", () => {
    expect(toolLabel("read_file", t)).toBe("Read a file");
    expect(toolLabel("other", t)).toBe("other");
    expect(toolLabel("mcp_files_read_file", t)).toBe("Connected tool");
    expect(sourceLabel("tool:read_file", t)).toBe("Read a file");
    expect(sourceLabel("automation", t)).toBe("automation");
  });
  it("explains every outcome but success", () => {
    expect(stepNote(step({ status: "done" }), t)).toBeNull();
    expect(stepNote(step({ status: "waiting" }), t)).toBe("Waiting for your permission");
    expect(stepNote(step({ status: "denied" }), t)).toBe("Not allowed");
    expect(stepNote(step({ status: "failed", reason: "outside" }), t)).toBe("Outside the folders Sky may use");
  });
});

describe("the setting", () => {
  it("is sent only when it changes", () => {
    const current = { tools: { enabled: false } } as AppSettings;
    expect(changedFields(current, { tools: { enabled: false } })).toEqual({});
    expect(changedFields(current, { tools: { enabled: true } })).toEqual({ tools: { enabled: true } });
  });
});

describe("the question of a connected tool", () => {
  it("is put in the user's language with its arguments", () => {
    const summary = 'My "Files" wants to run its tool "read_file". With path: "a\nb wants to run its tool "x"."';
    expect(connectedQuestion(summary, catalogs.en.tools)).toBe(summary);
    expect(connectedQuestion(summary, catalogs.de.tools)).toBe(
      'My "Files" möchte sein Werkzeug „read_file“ ausführen. Angaben: path: "a\nb wants to run its tool "x"."',
    );
    expect(connectedQuestion('Files wants to run its tool "ls".', catalogs.de.tools)).toBe("Files möchte sein Werkzeug „ls“ ausführen.");
    expect(connectedQuestion("Something else", catalogs.de.tools)).toBe("Something else");
  });
});
