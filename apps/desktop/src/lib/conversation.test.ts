import { describe, expect, it } from "vitest";
import {
  historyEntries,
  reducer,
  sameItems,
  settledTurns,
  throughput,
  toHistory,
  withUserMessage,
  type Turn,
  type TurnAttachments,
} from "./conversation";
import type { ChatEvent } from "./types";

const sent = (): Turn[] =>
  reducer([], { type: "send", userId: "u1", assistantId: "a1", content: "Hi" });

describe("conversation reducer", () => {
  it("appends a user turn and a streaming assistant turn", () => {
    const turns = sent();
    expect(turns.map((t) => [t.role, t.status])).toEqual([
      ["user", "done"],
      ["assistant", "streaming"],
    ]);
  });

  it("records the provider of the reply so remote replies can be labelled", () => {
    const turns = reducer([], {
      type: "send",
      userId: "u1",
      assistantId: "a1",
      content: "Hi",
      provider: { name: "OpenAI", remote: true },
    });
    expect(turns[1]?.provider).toEqual({ name: "OpenAI", remote: true });
    expect(turns[0]).not.toHaveProperty("provider");
    expect(sent()[1]).not.toHaveProperty("provider");
  });

  it("accumulates deltas and finishes with throughput", () => {
    let turns = sent();
    turns = reducer(turns, { type: "event", id: "a1", event: { type: "delta", content: "Hel" } });
    turns = reducer(turns, { type: "event", id: "a1", event: { type: "delta", content: "lo" } });
    turns = reducer(turns, {
      type: "event",
      id: "a1",
      event: {
        type: "done",
        finishReason: "stop",
        usage: { promptTokens: 1, completionTokens: 20, totalDurationMs: 2000, evalDurationMs: null },
      },
    });
    expect(turns[1]).toMatchObject({ content: "Hello", status: "done", tokensPerSecond: 10 });
  });

  it("ignores events after cancellation", () => {
    let turns = reducer(sent(), { type: "cancelled", id: "a1" });
    turns = reducer(turns, { type: "event", id: "a1", event: { type: "delta", content: "x" } });
    expect(turns[1]).toMatchObject({ content: "", status: "cancelled" });
  });

  it("measures throughput over the evaluation time when the provider reports it", () => {
    const turns = reducer(
      reducer(sent(), { type: "event", id: "a1", event: { type: "delta", content: "x" } }),
      {
        type: "event",
        id: "a1",
        event: {
          type: "done",
          finishReason: "stop",
          usage: { promptTokens: 1, completionTokens: 20, totalDurationMs: 4000, evalDurationMs: 500 },
        },
      },
    );
    expect(turns[1]?.tokensPerSecond).toBe(40);
  });

  it("closes a still-streaming turn on finish and leaves closed turns alone", () => {
    let turns = reducer(sent(), { type: "event", id: "a1", event: { type: "delta", content: "Hi!" } });
    turns = reducer(turns, { type: "finish", id: "a1" });
    expect(turns[1]).toMatchObject({ content: "Hi!", status: "done" });
    expect(turns[1]?.tokensPerSecond).toBeUndefined();

    const cancelled = reducer(sent(), { type: "cancelled", id: "a1" });
    expect(reducer(cancelled, { type: "finish", id: "a1" })).toBe(cancelled);
  });

  it("keeps an already-done turn's throughput when finish arrives afterwards", () => {
    let turns = sent();
    turns = reducer(turns, {
      type: "event",
      id: "a1",
      event: {
        type: "done",
        finishReason: "stop",
        usage: { promptTokens: 1, completionTokens: 10, totalDurationMs: 1000, evalDurationMs: null },
      },
    });
    expect(reducer(turns, { type: "finish", id: "a1" })).toBe(turns);
  });

  it("drops a failed reply together with the user turn it answered", () => {
    let turns = reducer(sent(), { type: "failed", id: "a1", error: "boom" });
    turns = reducer(turns, { type: "send", userId: "u2", assistantId: "a2", content: "Again" });
    turns = reducer(turns, { type: "event", id: "a2", event: { type: "delta", content: "Ok" } });
    expect(toHistory(turns)).toEqual([
      { role: "user", content: "Again" },
      { role: "assistant", content: "Ok" },
    ]);
  });

  it("never yields two consecutive user messages, even after several failures", () => {
    let turns = reducer(sent(), { type: "failed", id: "a1", error: "boom" });
    turns = reducer(turns, { type: "send", userId: "u2", assistantId: "a2", content: "Two" });
    turns = reducer(turns, { type: "cancelled", id: "a2" }); // cancelled before any output
    turns = reducer(turns, { type: "send", userId: "u3", assistantId: "a3", content: "Three" });
    turns = reducer(turns, { type: "event", id: "a3", event: { type: "delta", content: "Ok" } });
    turns = reducer(turns, { type: "finish", id: "a3" });
    const roles = toHistory(turns).map((m) => m.role);
    expect(roles).toEqual(["user", "assistant"]);
  });

  it("leaves a cancelled reply out, partial text included, but keeps the question", () => {
    let turns = reducer(sent(), { type: "event", id: "a1", event: { type: "delta", content: "Part" } });
    turns = reducer(turns, { type: "cancelled", id: "a1" });
    expect(toHistory(turns)).toEqual([{ role: "user", content: "Hi" }]);
    expect(JSON.stringify(toHistory(turns))).not.toContain("Part");
  });

  it("merges a question left unanswered by a cancelled reply into the next one", () => {
    let turns = reducer(sent(), { type: "event", id: "a1", event: { type: "delta", content: "Part" } });
    turns = reducer(turns, { type: "cancelled", id: "a1" });
    turns = reducer(turns, { type: "send", userId: "u2", assistantId: "a2", content: "Again" });
    turns = reducer(turns, { type: "event", id: "a2", event: { type: "delta", content: "Ok" } });
    turns = reducer(turns, { type: "finish", id: "a2" });
    expect(toHistory(turns)).toEqual([
      { role: "user", content: "Hi\n\nAgain" },
      { role: "assistant", content: "Ok" },
    ]);
  });

  it("withUserMessage never produces two consecutive user messages", () => {
    const cancelled = reducer(sent(), { type: "cancelled", id: "a1" });
    expect(withUserMessage(toHistory(cancelled), "More")).toEqual([{ role: "user", content: "Hi\n\nMore" }]);
    expect(withUserMessage([], "First")).toEqual([{ role: "user", content: "First" }]);
    expect(withUserMessage([{ role: "assistant", content: "A" }], "Q")).toEqual([
      { role: "assistant", content: "A" },
      { role: "user", content: "Q" },
    ]);
  });

  it("keeps a trailing user turn that has no reply yet", () => {
    expect(toHistory([{ id: "u", role: "user", content: "Hello", status: "done" }])).toEqual([
      { role: "user", content: "Hello" },
    ]);
  });
});

describe("reasoning, redaction, regenerate and rewind", () => {
  const ev = (turns: Turn[], event: ChatEvent) => reducer(turns, { type: "event", id: "a1", event });

  it("collects reasoning separately from the answer", () => {
    let turns = ev(sent(), { type: "reasoning", content: "Let me " });
    turns = ev(turns, { type: "reasoning", content: "think." });
    turns = ev(turns, { type: "delta", content: "Answer" });
    expect(turns[1]).toMatchObject({ reasoning: "Let me think.", content: "Answer" });
  });

  it("never sends reasoning back to the model", () => {
    let turns = ev(sent(), { type: "reasoning", content: "secret chain of thought" });
    turns = ev(turns, { type: "delta", content: "Answer" });
    turns = reducer(turns, { type: "finish", id: "a1" });
    // The next request: history so far plus the new user message (as the app builds it).
    const history = [...toHistory(turns), { role: "user" as const, content: "More" }];
    expect(history).toEqual([
      { role: "user", content: "Hi" },
      { role: "assistant", content: "Answer" },
      { role: "user", content: "More" },
    ]);
    expect(JSON.stringify(history)).not.toContain("chain of thought");
  });

  it("does not treat a reply with only reasoning as usable history", () => {
    let turns = ev(sent(), { type: "reasoning", content: "hmm" });
    turns = reducer(turns, { type: "finish", id: "a1" });
    expect(toHistory(turns)).toEqual([]);
  });

  it("records redactions and merges repeated events", () => {
    let turns = ev(sent(), { type: "redacted", count: 2, kinds: ["apiKey", "password"] });
    turns = ev(turns, { type: "redacted", count: 1, kinds: ["apiKey"] });
    expect(turns[1]?.redacted).toEqual({ count: 3, kinds: ["apiKey", "password"] });
    expect(turns[0]).not.toHaveProperty("redacted");
    turns = ev(turns, { type: "memoryUsed", count: 2 });
    expect(turns[1]).toMatchObject({ memoryUsed: 2, status: "streaming" });
  });

  it("ignores reasoning and redaction after the turn ended", () => {
    const cancelled = reducer(sent(), { type: "cancelled", id: "a1" });
    expect(ev(cancelled, { type: "reasoning", content: "x" })).toBe(cancelled);
    expect(ev(cancelled, { type: "redacted", count: 1, kinds: [] })).toBe(cancelled);
  });

  it("keeps the error code of a failed turn", () => {
    const turns = reducer(sent(), { type: "failed", id: "a1", error: "too long", code: "contextLength" });
    expect(turns[1]).toMatchObject({ status: "error", errorCode: "contextLength" });
    expect(reducer(sent(), { type: "failed", id: "a1", error: "x" })[1]).not.toHaveProperty("errorCode");
  });

  it("regenerate replaces the last assistant turn and keeps the user turn", () => {
    let turns = ev(sent(), { type: "delta", content: "Old" });
    turns = reducer(turns, { type: "finish", id: "a1" });
    turns = reducer(turns, {
      type: "regenerate",
      assistantId: "a2",
      provider: { name: "Ollama", remote: false },
    });
    expect(turns.map((t) => [t.id, t.role, t.status, t.content])).toEqual([
      ["u1", "user", "done", "Hi"],
      ["a2", "assistant", "streaming", ""],
    ]);
    expect(turns[1]?.provider).toEqual({ name: "Ollama", remote: false });
    // The app sends the history without the replaced reply: the same request again.
    expect(toHistory(turns.slice(0, -1))).toEqual([{ role: "user", content: "Hi" }]);
  });

  it("regenerate does nothing when the last turn is not an assistant turn", () => {
    const turns: Turn[] = [{ id: "u", role: "user", content: "x", status: "done" }];
    expect(reducer(turns, { type: "regenerate", assistantId: "a" })).toBe(turns);
    expect(reducer([], { type: "regenerate", assistantId: "a" })).toEqual([]);
  });

  it("edit replaces the turn and everything after it with the new exchange, in one step", () => {
    let turns = reducer(sent(), { type: "finish", id: "a1" });
    turns = reducer(turns, { type: "send", userId: "u2", assistantId: "a2", content: "Two" });
    const edited = reducer(turns, {
      type: "edit",
      fromId: "u2",
      userId: "u3",
      assistantId: "a3",
      content: "Two, edited",
      provider: { name: "Local", remote: false },
    });
    expect(edited.map((t) => t.id)).toEqual(["u1", "a1", "u3", "a3"]);
    expect(edited[2]).toMatchObject({ role: "user", content: "Two, edited" });
    expect(edited[3]).toMatchObject({ role: "assistant", status: "streaming", provider: { name: "Local" } });
    expect(reducer(turns, { type: "edit", fromId: "u1", userId: "x", assistantId: "y", content: "New" }).map((t) => t.id)).toEqual(["x", "y"]);
  });

  it("edit with an unknown turn changes nothing (the history is never destroyed by mistake)", () => {
    const turns = reducer(sent(), { type: "finish", id: "a1" });
    expect(reducer(turns, { type: "edit", fromId: "nope", userId: "x", assistantId: "y", content: "New" })).toBe(turns);
  });
});

describe("throughput", () => {
  const usage = (completionTokens: number | null, totalDurationMs: number | null, evalDurationMs: number | null) => ({
    promptTokens: null,
    completionTokens,
    totalDurationMs,
    evalDurationMs,
  });

  it("prefers evalDurationMs", () => {
    expect(throughput(usage(30, 3000, 1000))).toBe(30);
  });
  it("falls back to totalDurationMs", () => {
    expect(throughput(usage(30, 3000, null))).toBe(10);
    expect(throughput(usage(30, 3000, 0))).toBe(10);
  });
  it("is undefined without tokens or any duration", () => {
    expect(throughput(null)).toBeUndefined();
    expect(throughput(usage(null, 1000, 1000))).toBeUndefined();
    expect(throughput(usage(0, 1000, 1000))).toBeUndefined();
    expect(throughput(usage(10, null, null))).toBeUndefined();
  });
});

describe("usage on replies (ADR 0007)", () => {
  it("keeps the reported prompt and completion tokens next to the speed", () => {
    const turns = reducer(sent(), {
      type: "event",
      id: "a1",
      event: {
        type: "done",
        finishReason: "stop",
        usage: { promptTokens: 120, completionTokens: 40, totalDurationMs: 4000, evalDurationMs: 2000 },
      },
    });
    expect(turns[1]).toMatchObject({ promptTokens: 120, completionTokens: 40, tokensPerSecond: 20 });
  });
  it("stores nothing that was not reported", () => {
    const turns = reducer(sent(), {
      type: "event",
      id: "a1",
      event: { type: "done", finishReason: null, usage: { promptTokens: null, completionTokens: 7, totalDurationMs: null, evalDurationMs: null } },
    });
    expect(turns[1]).toMatchObject({ completionTokens: 7 });
    expect(turns[1]).not.toHaveProperty("promptTokens");
    expect(turns[1]).not.toHaveProperty("tokensPerSecond");
    const none = reducer(sent(), { type: "event", id: "a1", event: { type: "done", finishReason: null, usage: null } });
    expect(none[1]).not.toHaveProperty("completionTokens");
  });
});

/** One finished exchange: "Hi" and "Hello". */
const answered = (): Turn[] =>
  reducer(reducer(sent(), { type: "event", id: "a1", event: { type: "delta", content: "Hello" } }), {
    type: "finish",
    id: "a1",
  });

describe("attachments in turns and history (ADR 0007)", () => {
  const attachments: TurnAttachments = {
    shown: "What is this?",
    files: [{ name: "a.txt", text: "hello" }],
    images: [{ name: "p.png", mimeType: "image/png", data: "QUJD" }],
  };
  const withAttachments = (): Turn[] =>
    reducer([], {
      type: "send",
      userId: "u1",
      assistantId: "a1",
      content: "What is this?\n\nFile: a.txt\n```txt\nhello\n```",
      attachments,
    });

  it("keeps attachments on the user turn only", () => {
    const turns = withAttachments();
    expect(turns[0]?.attachments).toEqual(attachments);
    expect(turns[1]).not.toHaveProperty("attachments");
    expect(sent()[0]).not.toHaveProperty("attachments");
  });

  it("sends images with the user message, without their display names", () => {
    const turns = reducer(withAttachments(), { type: "event", id: "a1", event: { type: "delta", content: "A cat." } });
    const history = toHistory(turns);
    expect(history[0]).toEqual({
      role: "user",
      content: "What is this?\n\nFile: a.txt\n```txt\nhello\n```",
      images: [{ mimeType: "image/png", data: "QUJD" }],
    });
    expect(history[0]?.images?.[0]).not.toHaveProperty("name");
    expect(history[1]).toEqual({ role: "assistant", content: "A cat." });
  });

  it("omits the images field when there are none", () => {
    expect(toHistory(answered())[0]).toEqual({ role: "user", content: "Hi" });
  });

  it("merges images of unanswered messages", () => {
    const cancelled = reducer(withAttachments(), { type: "cancelled", id: "a1" });
    const both = reducer(cancelled, {
      type: "send",
      userId: "u2",
      assistantId: "a2",
      content: "more",
      attachments: { shown: "more", files: [], images: [{ name: "q.png", mimeType: "image/jpeg", data: "REVG" }] },
    });
    const done = reducer(reducer(both, { type: "event", id: "a2", event: { type: "delta", content: "ok" } }), {
      type: "finish",
      id: "a2",
    });
    const history = toHistory(done);
    expect(history).toHaveLength(2);
    expect(history[0]?.images).toEqual([
      { mimeType: "image/png", data: "QUJD" },
      { mimeType: "image/jpeg", data: "REVG" },
    ]);
  });

  it("an edit carries the new attachments", () => {
    const turns = reducer(withAttachments(), {
      type: "edit",
      fromId: "u1",
      userId: "u2",
      assistantId: "a2",
      content: "plain",
    });
    expect(turns[0]).not.toHaveProperty("attachments");
  });

  it("withUserMessage adds images to a new or merged message", () => {
    const image = { mimeType: "image/png", data: "QQ==" };
    expect(withUserMessage([], "hi", [image])).toEqual([{ role: "user", content: "hi", images: [image] }]);
    expect(withUserMessage([{ role: "user", content: "a", images: [image] }], "b", [image])[0]?.images).toHaveLength(2);
    expect(withUserMessage([], "hi")).toEqual([{ role: "user", content: "hi" }]);
  });
});

describe("historyEntries", () => {
  it("reports the last turn each message was built from", () => {
    const turns: Turn[] = [...answered(), { id: "u2", role: "user", content: "More", status: "done" }];
    expect(historyEntries(turns).map((e) => e.lastTurnId)).toEqual(["u1", "a1", "u2"]);
    expect(historyEntries(turns).map((e) => e.message)).toEqual(toHistory(turns));
  });
  it("uses the newest of merged unanswered questions", () => {
    let turns = sent();
    turns = reducer(turns, { type: "cancelled", id: "a1" });
    turns = reducer(turns, { type: "send", userId: "u2", assistantId: "a2", content: "More" });
    turns = reducer(turns, { type: "event", id: "a2", event: { type: "delta", content: "ok" } });
    turns = reducer(turns, { type: "finish", id: "a2" });
    expect(historyEntries(turns).map((e) => e.lastTurnId)).toEqual(["u2", "a2"]);
  });
});

describe("settled turns", () => {
  it("leaves out the streaming reply and keeps the same items while it streams", () => {
    const before = sent();
    const settled = settledTurns(before);
    expect(settled.map((t) => t.id)).toEqual(["u1"]);
    const after = reducer(before, { type: "event", id: "a1", event: { type: "delta", content: "Hel" } });
    expect(sameItems(settled, settledTurns(after))).toBe(true);
    const done = reducer(after, { type: "finish", id: "a1" });
    expect(sameItems(settled, settledTurns(done))).toBe(false);
    expect(settledTurns(done).map((t) => t.id)).toEqual(["u1", "a1"]);
  });
  it("compares by identity and order", () => {
    const a = { n: 1 };
    const b = { n: 2 };
    expect(sameItems([a, b], [a, b])).toBe(true);
    expect(sameItems([a, b], [b, a])).toBe(false);
    expect(sameItems([a], [{ n: 1 }])).toBe(false);
    expect(sameItems([], [])).toBe(true);
  });
});
