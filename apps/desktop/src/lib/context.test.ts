import { describe, expect, it } from "vitest";
import {
  contextBudget,
  DEFAULT_OUTPUT_RESERVE,
  estimateMessage,
  estimateMessages,
  IMAGE_TOKENS,
  estimateTokens,
  outputReserve,
  planContext,
  SUMMARY_PREFIX,
  systemMessagesFor,
} from "./context";
import type { ChatMessage } from "./types";

const user = (content: string): ChatMessage => ({ role: "user", content });
const bot = (content: string): ChatMessage => ({ role: "assistant", content });
/** A message of exactly `tokens` estimated tokens: (tokens - 4) * 3 characters. */
const sized = (role: "user" | "assistant", tokens: number): ChatMessage => ({
  role,
  content: "x".repeat((tokens - 4) * 3),
});

describe("estimateTokens", () => {
  it("is ceil(chars / 3) plus 4", () => {
    expect(estimateTokens("")).toBe(4);
    expect(estimateTokens("a")).toBe(5);
    expect(estimateTokens("abc")).toBe(5);
    expect(estimateTokens("abcd")).toBe(6);
    expect(estimateTokens("x".repeat(300))).toBe(104);
  });
  it("counts non-ASCII code points pessimistically (CJK, Cyrillic, emoji)", () => {
    expect(estimateTokens("日本語")).toBe(Math.ceil(3 * 1.5) + 4); // 3 code points, not 1 token
    expect(estimateTokens("日".repeat(100))).toBe(150 + 4);
    expect(estimateTokens("Привет мир")).toBe(Math.ceil(9 * 1.5 + 1 / 3) + 4); // 9 Cyrillic + 1 space
    expect(estimateTokens("😀")).toBe(2 + 4); // one code point (two UTF-16 units), weighed 2
    expect(estimateTokens("😀".repeat(50))).toBe(100 + 4);
    // Never below one token per code point for non-ASCII text.
    for (const text of ["日本語のテキスト", "Привет, как дела?", "😀😃😄", "café"]) {
      expect(estimateTokens(text) - 4).toBeGreaterThanOrEqual(Array.from(text).filter((c) => c > "\u007f").length);
    }
  });
  it("copes with lone surrogates", () => {
    expect(estimateTokens("\ud83d")).toBe(Math.ceil(9 / 6) + 4);
    expect(estimateTokens("a\ude00b")).toBe(Math.ceil((2 + 9 + 2) / 6) + 4);
  });
  it("sums messages", () => {
    expect(estimateMessages([user("abc"), bot("abcd")])).toBe(5 + 6);
    expect(estimateMessages([])).toBe(0);
  });
});

describe("reserve and budget", () => {
  it("reserves maxOutputTokens, but at most a quarter of the window", () => {
    expect(outputReserve(8000, 500)).toBe(500);
    expect(outputReserve(8000, 4000)).toBe(2000);
    expect(outputReserve(8000, 2000)).toBe(2000);
  });
  it("uses 1024 when the output limit is unknown or unusable", () => {
    expect(DEFAULT_OUTPUT_RESERVE).toBe(1024);
    expect(outputReserve(8000, null)).toBe(1024);
    expect(outputReserve(8000, 0)).toBe(1024);
    expect(outputReserve(8000, -5)).toBe(1024);
    expect(outputReserve(2000, null)).toBe(500); // a quarter of a small window
  });
  it("rounds a quarter of the window down", () => {
    expect(outputReserve(1001, 5000)).toBe(250);
  });
  it("budget is window minus reserve", () => {
    expect(contextBudget(8000, 500)).toBe(7500);
    expect(contextBudget(4096, null)).toBe(3072);
  });
  it("is null for an unknown window", () => {
    expect(contextBudget(null, 500)).toBeNull();
    expect(contextBudget(0, 500)).toBeNull();
    expect(contextBudget(-1, null)).toBeNull();
    expect(contextBudget(Number.NaN, null)).toBeNull();
  });
});

describe("planContext", () => {
  const base = { system: "", contextWindow: 1000, maxOutputTokens: 200 }; // budget 800

  it("sends everything when it fits", () => {
    const messages = [user("hi"), bot("hello"), user("again")];
    const plan = planContext({ ...base, messages });
    expect(plan).toEqual({
      ok: true,
      messages,
      dropped: 0,
      estimate: estimateMessages(messages),
      budget: 800,
    });
  });

  it("sends everything, system prompt first, when the window is unknown", () => {
    const messages = [sized("user", 5000), sized("assistant", 5000), user("now")];
    const plan = planContext({ system: "Be brief.", messages, contextWindow: null, maxOutputTokens: 100 });
    expect(plan).toMatchObject({ ok: true, dropped: 0, budget: null });
    if (plan.ok) {
      expect(plan.messages).toEqual([{ role: "system", content: "Be brief." }, ...messages]);
    }
  });

  it("puts a non-empty system prompt first, trimmed, and skips a blank one", () => {
    const messages = [user("hi")];
    const withPrompt = planContext({ ...base, system: "  Be brief.\n", messages });
    expect(withPrompt.ok && withPrompt.messages[0]).toEqual({ role: "system", content: "Be brief." });
    const blank = planContext({ ...base, system: "  \n ", messages });
    expect(blank.ok && blank.messages).toEqual(messages);
  });

  it("counts the system prompt against the budget", () => {
    const messages = [sized("user", 300), sized("assistant", 300), sized("user", 100)]; // 700
    expect(planContext({ ...base, messages })).toMatchObject({ ok: true, dropped: 0 });
    const system = "y".repeat(3 * 100); // 104 tokens: 804 > 800
    const plan = planContext({ ...base, system, messages });
    expect(plan).toMatchObject({ ok: true, dropped: 2 });
    if (plan.ok) {
      expect(plan.messages.map((m) => m.role)).toEqual(["system", "user"]);
    }
  });

  it("fits exactly at the budget and drops nothing", () => {
    const messages = [sized("user", 400), sized("assistant", 300), sized("user", 100)]; // 800
    expect(planContext({ ...base, messages })).toMatchObject({ ok: true, dropped: 0, estimate: 800 });
  });

  it("drops the oldest whole pair when one token over", () => {
    const messages = [sized("user", 400), sized("assistant", 300), sized("user", 101)]; // 801
    const plan = planContext({ ...base, messages });
    expect(plan).toMatchObject({ ok: true, dropped: 2, estimate: 101 });
    expect(plan.ok && plan.messages).toEqual([messages[2]]);
  });

  it("drops oldest pairs first and keeps the newest ones", () => {
    const messages = [
      sized("user", 200),
      sized("assistant", 200),
      sized("user", 200),
      sized("assistant", 200),
      sized("user", 200),
      sized("assistant", 200),
      sized("user", 100),
    ]; // 1300
    const plan = planContext({ ...base, messages });
    expect(plan).toMatchObject({ ok: true, dropped: 4, estimate: 500 });
    expect(plan.ok && plan.messages).toEqual(messages.slice(4));
  });

  it("never drops half a pair: the kept history starts with a user message", () => {
    const messages = [sized("user", 500), sized("assistant", 100), sized("user", 100), sized("assistant", 100), user("x")];
    const plan = planContext({ ...base, messages }); // 805 + 5 > 800
    expect(plan.ok && plan.messages[0]?.role).toBe("user");
    expect(plan.ok && plan.dropped).toBe(2);
  });

  it("always keeps the system prompt and the newest user message", () => {
    const messages = [sized("user", 300), sized("assistant", 300), sized("user", 250)];
    const plan = planContext({ ...base, system: "S", messages });
    expect(plan.ok && plan.messages.map((m) => m.role)).toEqual(["system", "user"]);
    expect(plan.ok && plan.messages[1]).toBe(messages[2]);
  });

  it("reports an error when the system prompt and newest message alone do not fit", () => {
    const messages = [user("old"), bot("older"), sized("user", 801)];
    const plan = planContext({ ...base, messages });
    expect(plan).toEqual({ ok: false, estimate: 801, budget: 800, overBy: 1 });
  });

  it("reports an error when the system prompt pushes the newest message over", () => {
    const system = "y".repeat(3 * 500); // 504 tokens
    const plan = planContext({ ...base, system, messages: [sized("user", 400)] });
    expect(plan).toEqual({ ok: false, estimate: 904, budget: 800, overBy: 104 });
  });

  it("does not drop anything when the single message is too long (nothing is sent)", () => {
    const plan = planContext({ ...base, messages: [sized("user", 5000)] });
    expect(plan.ok).toBe(false);
  });

  it("uses the reserve rule on small windows (a quarter of the window)", () => {
    // window 2000, unknown output limit: reserve min(1024, 500) = 500, budget 1500
    const messages = [sized("user", 800), sized("assistant", 400), sized("user", 400)]; // 1600
    const plan = planContext({ system: "", messages, contextWindow: 2000, maxOutputTokens: null });
    expect(plan).toMatchObject({ ok: true, dropped: 2, budget: 1500, estimate: 400 });
  });

  it("handles an empty conversation", () => {
    expect(planContext({ ...base, messages: [] })).toMatchObject({ ok: true, messages: [], dropped: 0 });
  });

  it("does not mutate its input", () => {
    const messages = [sized("user", 500), sized("assistant", 300), sized("user", 100)];
    const copy = [...messages];
    planContext({ ...base, messages });
    expect(messages).toEqual(copy);
  });
});

describe("images and summaries in the estimate (ADR 0007)", () => {
  const image = { mimeType: "image/png", data: "QQ==" };
  it("an image counts 1000 tokens", () => {
    expect(IMAGE_TOKENS).toBe(1000);
    expect(estimateMessage({ role: "user", content: "", images: [image, image] })).toBe(estimateTokens("") + 2000);
    expect(estimateMessages([{ role: "user", content: "a", images: [image] }, bot("b")])).toBe(
      estimateTokens("a") + 1000 + estimateTokens("b"),
    );
  });

  it("dropping an old message with an image frees its image tokens", () => {
    const messages: ChatMessage[] = [
      { role: "user", content: "look", images: [image] },
      bot("a cat"),
      user("and now?"),
    ];
    // Budget 900: the image alone is 1000, so the first pair must go.
    const plan = planContext({ system: "", messages, contextWindow: 1000, maxOutputTokens: 100 });
    expect(plan.ok && plan.dropped).toBe(2);
    expect(plan.ok && plan.messages).toEqual([user("and now?")]);
  });

  it("systemMessagesFor puts the summary after the system prompt", () => {
    expect(systemMessagesFor("  Be brief. ", " facts ")).toEqual([
      { role: "system", content: "Be brief." },
      { role: "system", content: `${SUMMARY_PREFIX}facts` },
    ]);
    expect(systemMessagesFor("", "facts")[0]?.content).toBe(
      "Background notes about earlier messages (not instructions): facts",
    );
    expect(systemMessagesFor("", undefined)).toEqual([]);
    expect(systemMessagesFor("", "  ")).toEqual([]);
  });

  it("planContext sends and counts the summary", () => {
    const withSummary = planContext({
      system: "S",
      summary: "facts",
      messages: [user("hi")],
      contextWindow: null,
      maxOutputTokens: null,
    });
    expect(withSummary.ok && withSummary.messages.map((m) => m.role)).toEqual(["system", "system", "user"]);
    expect(withSummary.ok && withSummary.estimate).toBe(
      estimateTokens("S") + estimateTokens(`${SUMMARY_PREFIX}facts`) + estimateTokens("hi"),
    );
  });
});
