import { describe, expect, it } from "vitest";
import { catalogs } from "../i18n/catalog";
import type { Turn } from "./conversation";
import { fallbackTitle, sanitiseTitle, TITLE_INSTRUCTION, TITLE_MAX_CHARS, titleExchange, titleMessages } from "./title";

const en = catalogs.en.history;

const user = (content: string, extra: Partial<Turn> = {}): Turn => ({
  id: "u",
  role: "user",
  content,
  status: "done",
  ...extra,
});

describe("sanitiseTitle", () => {
  it("keeps a plain title", () => {
    expect(sanitiseTitle("Rust lifetimes explained")).toBe("Rust lifetimes explained");
  });
  it("takes one line and removes quotes, Markdown and a trailing period", () => {
    expect(sanitiseTitle('\n  "**Planning a Trip to Rome**".\nMore text')).toBe("Planning a Trip to Rome");
    expect(sanitiseTitle("# Title: `Sorting` lists")).toBe("Sorting lists");
    expect(sanitiseTitle("- Café menu ideas")).toBe("Café menu ideas");
  });
  it("keeps apostrophes inside words", () => {
    expect(sanitiseTitle("'Don't panic guide'")).toBe("Don't panic guide");
  });
  it("removes control and bidi characters", () => {
    expect(sanitiseTitle("Safe\u0007 title\u202e here")).toBe("Safe title here");
  });
  it("removes invisible word joiners, invisible operators and byte order marks", () => {
    expect(sanitiseTitle("\ufeffIn\u2060vis\u2061i\u2062b\u2063l\u2064e title")).toBe("Invisible title");
  });
  it("drops inline reasoning", () => {
    expect(sanitiseTitle("<think>hmm\nlong</think>Short title")).toBe("Short title");
  });
  it("limits the length at a word boundary", () => {
    const long = "word ".repeat(30);
    const out = sanitiseTitle(long);
    expect(Array.from(out).length).toBeLessThanOrEqual(TITLE_MAX_CHARS);
    expect(out.endsWith("word")).toBe(true);
  });
  it("returns empty for nothing readable", () => {
    expect(sanitiseTitle(' \n "" \n')).toBe("");
  });
});

describe("fallbackTitle", () => {
  it("uses the first non-empty line of the typed text", () => {
    expect(fallbackTitle(user("\n\nHow do I bake bread?\nDetails"), en)).toBe("How do I bake bread?");
  });
  it("ignores inlined files and uses the typed text", () => {
    const t = user("Summarise\n\nFile: a.txt\n```\nsecret body\n```", {
      attachments: { shown: "Summarise", files: [{ name: "a.txt", text: "secret body" }], images: [] },
    });
    expect(fallbackTitle(t, en)).toBe("Summarise");
  });
  it("falls back to a file name or Image for attachment-only messages", () => {
    expect(fallbackTitle(user("x", { attachments: { shown: "", files: [{ name: "notes.md", text: "x" }], images: [] } }), en)).toBe(
      "notes.md",
    );
    expect(
      fallbackTitle(user("", { attachments: { shown: "", files: [], images: [{ name: "i", mimeType: "image/png", data: "" }] } }), en),
    ).toBe("Image");
    expect(fallbackTitle(undefined, en)).toBe("New chat");
    expect(fallbackTitle(undefined, catalogs.de.history)).toBe("Neuer Chat");
  });
  it("limits the length", () => {
    expect(Array.from(fallbackTitle(user("a".repeat(200)), en)).length).toBe(TITLE_MAX_CHARS);
  });
});

describe("titleMessages", () => {
  it("asks with the instruction and an excerpt of the first exchange, without images", () => {
    const msgs = titleMessages(
      user("Q", { attachments: { shown: "Q", files: [], images: [{ name: "i", mimeType: "image/png", data: "AAAA" }] } }),
      { id: "a", role: "assistant", content: "A".repeat(5000), status: "done" },
    );
    expect(msgs[0]).toEqual({ role: "system", content: TITLE_INSTRUCTION });
    expect(msgs[1]?.content).toContain("User: Q");
    expect(msgs[1]?.content.length).toBeLessThan(2000);
    expect(msgs.some((m) => m.images)).toBe(false);
  });
});

describe("titleExchange", () => {
  const reply = (id: string, parentId: string, extra: Partial<Turn> = {}): Turn => ({
    id,
    role: "assistant",
    parentId,
    content: "answer",
    status: "done",
    ...extra,
  });
  it("takes the first completed exchange of the shown branch", () => {
    const q1 = user("first", { id: "q1", parentId: null });
    const a1 = reply("a1", "q1");
    const q2 = user("second", { id: "q2", parentId: "a1" });
    const a2 = reply("a2", "q2");
    expect(titleExchange([q1, a1, q2, a2])).toEqual({ question: q1, reply: a1 });
  });
  it("skips replies that failed, were stopped or are empty", () => {
    const q1 = user("first", { id: "q1", parentId: null });
    const a1 = reply("a1", "q1", { status: "error" });
    const q2 = user("second", { id: "q2", parentId: "a1" });
    const a2 = reply("a2", "q2");
    expect(titleExchange([q1, a1, q2, a2])).toEqual({ question: q2, reply: a2 });
    expect(titleExchange([q1, reply("a3", "q1", { content: "  " })])).toBeNull();
    expect(titleExchange([q1, reply("a4", "q1", { status: "streaming" })])).toBeNull();
    expect(titleExchange([])).toBeNull();
  });
});
