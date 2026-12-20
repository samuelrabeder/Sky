import { describe, expect, it, vi } from "vitest";
import { composeMessage } from "./attachments";
import type { Turn } from "./conversation";
import {
  assistantMessage,
  createSerialQueue,
  createThrottle,
  finalPatch,
  fromStoredStatus,
  parseStoredUsage,
  parseSummary,
  splitComposed,
  summaryToStore,
  toStoredStatus,
  treeFromStored,
  userMessage,
  type Timers,
} from "./persist";
import type { StoredMessage } from "./types";

const stored = (m: Partial<StoredMessage> & Pick<StoredMessage, "id" | "role">): StoredMessage => ({
  conversationId: "c",
  parentId: null,
  content: "",
  status: "complete",
  createdAt: 0,
  updatedAt: 0,
  ...m,
});

describe("status mapping", () => {
  it("maps done to complete and back; the rest is unchanged", () => {
    expect(toStoredStatus("done")).toBe("complete");
    expect(toStoredStatus("cancelled")).toBe("cancelled");
    expect(fromStoredStatus("complete")).toBe("done");
    expect(fromStoredStatus("interrupted")).toBe("interrupted");
  });
});

describe("messages for the store", () => {
  const files = [{ name: "a.txt", text: "alpha\n" }];
  const user: Turn = {
    id: "u1",
    role: "user",
    parentId: null,
    content: composeMessage("Look", files),
    status: "done",
    attachments: {
      shown: "Look",
      files,
      images: [{ name: "p.png", mimeType: "image/png", data: "AAAA", thumb: "data:image/png;base64,AA" }],
    },
  };

  it("stores file metadata (the text is in the content) and images with thumbnails", () => {
    const m = userMessage(user);
    expect(m).toMatchObject({ id: "u1", parentId: null, role: "user", status: "complete" });
    expect(m.files).toEqual([{ name: "a.txt", bytes: 6 }]);
    expect(m.images).toEqual([{ mimeType: "image/png", data: "AAAA", thumb: "data:image/png;base64,AA" }]);
  });

  it("stores a new reply as streaming with its provider and model, and finalises it", () => {
    const reply: Turn = { id: "a1", role: "assistant", parentId: "u1", content: "", status: "streaming" };
    expect(assistantMessage(reply, "ollama", "m")).toEqual({
      id: "a1",
      parentId: "u1",
      role: "assistant",
      content: "",
      status: "streaming",
      providerId: "ollama",
      model: "m",
    });
    const done: Turn = {
      ...reply,
      content: "Hi",
      status: "done",
      promptTokens: 3,
      completionTokens: 2,
      redacted: { count: 1, kinds: ["email"] },
    };
    expect(finalPatch(done)).toEqual({
      content: "Hi",
      status: "complete",
      usage: { promptTokens: 3, completionTokens: 2, redacted: { count: 1, kinds: ["email"] } },
    });
    expect(finalPatch({ ...reply, status: "error", error: "boom", errorCode: "contextLength" })).toMatchObject({
      status: "error",
      error: "boom",
      usage: { errorCode: "contextLength" },
    });
  });

  it("splits stored content back into typed text and files", () => {
    const content = composeMessage("Typed", [
      { name: "a.txt", text: "one\n" },
      { name: "b.md", text: "```\ncode\n```" },
    ]);
    const split = splitComposed(content, [
      { name: "a.txt", bytes: 4 },
      { name: "b.md", bytes: 12 },
    ]);
    expect(split?.typed).toBe("Typed");
    expect(split?.files.map((f) => f.name)).toEqual(["a.txt", "b.md"]);
    expect(composeMessage(split?.typed ?? "", split?.files ?? [])).toBe(content);
  });

  it("refuses a split that does not reproduce the content", () => {
    expect(splitComposed("just text", [{ name: "a.txt", bytes: 3 }])).toBeNull();
    expect(splitComposed("x", [])).toBeNull();
  });
});

describe("treeFromStored", () => {
  it("restores turns, attachments, usage notes, interrupted replies and the active leaf", () => {
    const content = composeMessage("Q", [{ name: "f.txt", text: "body" }]);
    const tree = treeFromStored(
      [
        stored({ id: "s", role: "system", content: "sys" }),
        stored({ id: "u1", role: "user", parentId: "s", content, files: [{ name: "f.txt", bytes: 4 }] }),
        stored({
          id: "a1",
          role: "assistant",
          parentId: "u1",
          content: "partial",
          status: "interrupted",
          providerId: "cloud",
          reasoning: "",
          usage: { redacted: { count: 2, kinds: ["key"] }, promptTokens: "x" },
        }),
      ],
      "a1",
      (id) => (id === "cloud" ? { name: "Cloud", remote: true, badge: "Cloud" } : undefined),
    );
    expect(tree.leafId).toBe("a1");
    const [u, a] = tree.turns;
    expect(u).toMatchObject({ id: "u1", parentId: null, attachments: { shown: "Q", files: [{ name: "f.txt", text: "body" }] } });
    expect(a).toMatchObject({ status: "interrupted", provider: { name: "Cloud" }, redacted: { count: 2, kinds: ["key"] } });
    expect(a?.reasoning).toBeUndefined();
    expect(a?.promptTokens).toBeUndefined();
  });

  it("shows unsplittable content as one text without file chips", () => {
    const tree = treeFromStored(
      [stored({ id: "u1", role: "user", content: "edited by hand", files: [{ name: "f.txt", bytes: 4 }] })],
      null,
      () => undefined,
    );
    expect(tree.turns[0]?.attachments).toEqual({ shown: "edited by hand", files: [], images: [] });
    expect(tree.leafId).toBe("u1");
  });
});

describe("provider fingerprint (H1/H2)", () => {
  const origin = { providerId: "cloud", kind: "remote" as const, host: "api.example.com" };
  it("stores where a reply's request went inside its usage, from the start", () => {
    const reply: Turn = { id: "a1", role: "assistant", parentId: "u1", content: "", status: "streaming", origin };
    expect(assistantMessage(reply, "cloud", "m").usage).toEqual({ provider: { kind: "remote", host: "api.example.com" } });
    expect(finalPatch({ ...reply, content: "x", status: "done" }).usage).toEqual({
      provider: { kind: "remote", host: "api.example.com" },
    });
  });

  it("reads it back as the reply's origin, unknown when missing or malformed", () => {
    const tree = treeFromStored(
      [
        stored({ id: "u1", role: "user", content: "q" }),
        stored({ id: "a1", role: "assistant", parentId: "u1", providerId: "cloud", usage: { provider: origin } }),
        stored({ id: "a2", role: "assistant", parentId: "u1", providerId: "lm", usage: { provider: { kind: "cloud" } } }),
        stored({ id: "a3", role: "assistant", parentId: "u1" }),
      ],
      "a1",
      () => undefined,
    );
    expect(tree.turns[1]?.origin).toEqual(origin);
    expect(tree.turns[2]?.origin).toEqual({ providerId: "lm", kind: null, host: null });
    expect(tree.turns[3]?.origin).toBeUndefined();
    expect(parseStoredUsage({ provider: { kind: "local", host: null } }).provider).toEqual({ kind: "local", host: null });
    expect(parseStoredUsage({ provider: { kind: "local", host: 3 } }).provider).toBeUndefined();
  });
});

describe("summaryToStore (M5)", () => {
  const s = { text: "S", covered: 2, signature: "ab", afterTurnId: "t" };
  it("stores a new summary and never replaces one with null", () => {
    expect(summaryToStore(null, s)).toBe(s);
    expect(summaryToStore({ ...s }, s)).toBe(s);
    expect(summaryToStore(s, s)).toBeUndefined();
    expect(summaryToStore(s, null)).toBeUndefined();
    expect(summaryToStore(null, null)).toBeUndefined();
  });
});

describe("parsers", () => {
  it("reads speed from a raw provider usage", () => {
    expect(parseStoredUsage({ completionTokens: 10, evalDurationMs: 1000 }).tokensPerSecond).toBe(10);
    expect(parseStoredUsage(null)).toEqual({});
    expect(parseStoredUsage({ errorCode: 5 })).toEqual({});
  });

  it("accepts valid summaries only", () => {
    const ok = { text: "S", covered: 2, signature: "ab", afterTurnId: "t" };
    expect(parseSummary(ok)).toEqual(ok);
    expect(parseSummary({ ...ok, covered: 0 })).toBeNull();
    expect(parseSummary({ ...ok, text: "" })).toBeNull();
    expect(parseSummary({ ...ok, afterTurnId: 3 })).toBeNull();
    expect(parseSummary("nope")).toBeNull();
  });
});

describe("createSerialQueue", () => {
  it("runs tasks in order and keeps going after a failure", async () => {
    const q = createSerialQueue();
    const log: string[] = [];
    const first = q.run(async () => {
      await Promise.resolve();
      log.push("a");
    });
    const failing = q.run(() => Promise.reject(new Error("x")));
    const third = q.run(() => {
      log.push("c");
      return Promise.resolve(3);
    });
    await first;
    await expect(failing).rejects.toThrow("x");
    await expect(third).resolves.toBe(3);
    await q.idle();
    expect(log).toEqual(["a", "c"]);
  });
});

describe("createThrottle", () => {
  function fakeTimers() {
    let now = 0;
    const pending: { at: number; cb: () => void; id: number }[] = [];
    let next = 1;
    const timers: Timers = {
      now: () => now,
      set: (cb, ms) => {
        const id = next++;
        pending.push({ at: now + ms, cb, id });
        return id;
      },
      clear: (h) => {
        const i = pending.findIndex((p) => p.id === h);
        if (i >= 0) pending.splice(i, 1);
      },
    };
    const advance = (ms: number) => {
      now += ms;
      for (const p of [...pending].filter((x) => x.at <= now)) {
        pending.splice(pending.indexOf(p), 1);
        p.cb();
      }
    };
    return { timers, advance };
  }

  it("runs at once, then at most every interval with one trailing call", () => {
    const { timers, advance } = fakeTimers();
    const run = vi.fn();
    const t = createThrottle(run, 2000, timers);
    t.push();
    expect(run).toHaveBeenCalledTimes(1);
    t.push();
    t.push();
    advance(1999);
    expect(run).toHaveBeenCalledTimes(1);
    advance(1);
    expect(run).toHaveBeenCalledTimes(2);
    advance(5000);
    t.push();
    expect(run).toHaveBeenCalledTimes(3);
  });

  it("drops the pending call on cancel", () => {
    const { timers, advance } = fakeTimers();
    const run = vi.fn();
    const t = createThrottle(run, 2000, timers);
    t.push();
    t.push();
    t.cancel();
    advance(10_000);
    expect(run).toHaveBeenCalledTimes(1);
  });
});
