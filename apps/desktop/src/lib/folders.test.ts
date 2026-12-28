import { describe, expect, it } from "vitest";
import { canSteer, folderName, newRecipient, recipientOf, STEER_MAX_CHARS, STEER_MAX_COUNT, undoSummary } from "./folders";
import { reducer, toHistory, type Turn } from "./conversation";
import { newSession, type QueuedMessage, type Session } from "./sessions";
import { EMPTY_TREE } from "./tree";
import { parseSteered } from "./tools";
import type { FolderTask } from "./types";

const task: FolderTask = { id: "t", folder: "/home/u/site", open: true, startedAt: 0, changes: [], level: "ask", recipient: null };
const queued = (patch: Partial<QueuedMessage> = {}): QueuedMessage => ({
  id: "q",
  message: { typed: "Use tabs", files: [], images: [] },
  providerId: "p",
  model: "m",
  ...patch,
});
const running = (patch: Partial<Session> = {}): Session => ({
  ...newSession("s"),
  providerId: "p",
  model: "m",
  active: { requestId: "r", assistantId: "a", phase: "streaming", steerable: true },
  ...patch,
});

describe("task folders", () => {
  it("names a folder on any system", () => {
    expect(folderName("/home/u/site")).toBe("site");
    expect(folderName("C:\\Users\\u\\Site\\")).toBe("Site");
    expect(folderName("/")).toBe("/");
  });

  it("names the recipient as the backend does", () => {
    const cloud = { name: "OpenAI", kind: "remote", endpoint: "https://api.openai.com/v1" } as const;
    const local = { name: "Ollama", kind: "local", endpoint: "http://127.0.0.1:11434" } as const;
    expect(recipientOf(cloud, "x")).toBe("OpenAI (api.openai.com)");
    expect(recipientOf({ ...cloud, endpoint: "?" }, "x")).toBe("OpenAI");
    expect(recipientOf(local, "qwen3:4b")).toBeNull();
    expect(recipientOf(local, "gpt-oss:120b-cloud")).toBe("Ollama (gpt-oss:120b-cloud)");
  });

  it("asks for a new recipient only while the task has a grant", () => {
    expect(newRecipient(task, "OpenAI")).toBe("OpenAI");
    expect(newRecipient({ ...task, recipient: "OpenAI" }, "OpenAI")).toBeNull();
    expect(newRecipient({ ...task, recipient: "OpenAI" }, null)).toBeNull();
    expect(newRecipient({ ...task, level: null }, "OpenAI")).toBeNull();
    expect(newRecipient({ ...task, open: false }, "OpenAI")).toBeNull();
  });

  it("groups what undo did", () => {
    const files = [
      { path: "a", outcome: "restored" },
      { path: "b", outcome: "changed" },
    ] as const;
    expect(undoSummary(files)).toEqual({ restored: ["a"], changed: ["b"], failed: [] });
  });
});

describe("a message that joins a running reply", () => {
  it("must be text for the model that is answering with tools", () => {
    expect(canSteer(running(), queued())).toBe(true);
    expect(canSteer(running({ active: null }), queued())).toBe(false);
    expect(canSteer(running({ active: { requestId: "r", assistantId: "a", phase: "streaming" } }), queued())).toBe(false);
    expect(canSteer(running(), queued({ model: "other" }))).toBe(false);
    expect(canSteer(running(), queued({ steering: true }))).toBe(false);
    const message = { typed: "x", files: [], images: [] };
    expect(canSteer(running(), queued({ message: { ...message, typed: "x".repeat(STEER_MAX_CHARS + 1) } }))).toBe(false);
    expect(canSteer(running(), queued({ message: { ...message, files: [{} as never] } }))).toBe(false);
  });

  it("is limited in number, counting those that were read and those handed over", () => {
    const steered = Array.from({ length: STEER_MAX_COUNT - 1 }, (_, i) => ({ id: String(i), text: "x", afterStep: 0 }));
    const turns = [{ id: "a", role: "assistant", content: "", status: "streaming", steered }] as Turn[];
    const session = running({ tree: { ...EMPTY_TREE, turns } });
    expect(canSteer(session, queued())).toBe(true);
    expect(canSteer({ ...session, queue: [queued({ id: "other", steering: true })] }, queued())).toBe(false);
  });

  it("is kept with the reply and counts as part of the question", () => {
    let turns = reducer([], { type: "send", userId: "u", assistantId: "a", content: "Fix it" });
    const event = (e: Parameters<typeof reducer>[1] & { type: "event" }) => (turns = reducer(turns, e));
    event({ type: "event", id: "a", event: { type: "toolStep", id: 3, tool: "read_file", target: "", status: "done" } });
    event({ type: "event", id: "a", event: { type: "steered", id: "q", text: "Use tabs" } });
    event({ type: "event", id: "a", event: { type: "delta", content: "Done" } });
    expect(turns[1]?.steered).toEqual([{ id: "q", text: "Use tabs", afterStep: 3 }]);
    const question = { role: "user", content: "Fix it\n\nUse tabs" };
    expect(toHistory(reducer(turns, { type: "finish", id: "a" }))).toEqual([question, { role: "assistant", content: "Done" }]);
    // A stopped reply is left out, what the user wrote is not.
    expect(toHistory(reducer(turns, { type: "cancelled", id: "a" }))).toEqual([question]);
    expect(toHistory(reducer(turns, { type: "failed", id: "a", error: "x" }))).toEqual([]);
  });

  it("is read back from the store without malformed entries", () => {
    const good = { id: "q", text: "x", afterStep: 0 };
    expect(parseSteered([good, { id: 1 }, null])).toEqual([good]);
    expect(parseSteered("x")).toEqual([]);
  });
});
