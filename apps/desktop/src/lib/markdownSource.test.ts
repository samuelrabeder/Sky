import { describe, expect, it } from "vitest";
import { mayContainCode, mayContainMath, normalizeMathDelimiters, splitBlocks } from "./markdownSource";

describe("normalizeMathDelimiters", () => {
  it("rewrites \\(…\\) to inline $$…$$", () => {
    expect(normalizeMathDelimiters("a \\(x^2\\) b")).toBe("a $$x^2$$ b");
  });

  it("rewrites \\[…\\] on its own lines to a $$ block, keeping indentation", () => {
    expect(normalizeMathDelimiters("\\[\n  x\n\\]")).toBe("$$\nx\n$$");
    expect(normalizeMathDelimiters("- item\n\n  \\[ x \\]")).toBe("- item\n\n  $$\n  x\n  $$");
  });

  it("rewrites \\[…\\] inside running text to inline display-style math", () => {
    expect(normalizeMathDelimiters("so \\[x\\] holds")).toBe("so $$\\displaystyle x$$ holds");
  });

  it("leaves code spans and fenced blocks alone", () => {
    const source = "`\\(a\\)` and ``x \\(b\\) ` y``\n\n```\n\\(c\\)\n\\[d\\]\n```\n\n~~~\n\\(e\\)\n~~~";
    expect(normalizeMathDelimiters(source)).toBe(source);
  });

  it("leaves escaped, unclosed, empty and paragraph-spanning delimiters alone", () => {
    for (const source of ["\\\\(x\\\\)", "\\(x", "\\(\\)", "\\( a\n\nb \\)", "\\(a $$ b\\)"]) {
      expect(normalizeMathDelimiters(source), source).toBe(source);
    }
  });

  it("returns text without delimiters unchanged", () => {
    expect(normalizeMathDelimiters("$5 and $10")).toBe("$5 and $10");
  });
});

describe("splitBlocks", () => {
  it("keeps finished blocks identical as the reply grows (only the last one is parsed again)", () => {
    const full = "Intro paragraph.\n\n## Heading\n\n- a\n- b\n\n```js\nlet x = 1;\n\nlet y = 2;\n```\n\nThe end of it.";
    let previous: string[] = [];
    for (let n = 1; n <= full.length; n++) {
      const blocks = splitBlocks(full.slice(0, n));
      // Every block except the last of the previous step is unchanged.
      for (let i = 0; i < previous.length - 1; i++) expect(blocks[i]).toBe(previous[i]);
      previous = blocks;
    }
  });
  it("splits at blank lines between top-level blocks and joins back to the source", () => {
    const source = "# T\n\nPara one.\n\nPara two.\n";
    expect(splitBlocks(source)).toEqual(["# T", "Para one.", "Para two.\n"]);
    expect(splitBlocks(source).join("\n\n")).toBe(source);
  });

  it("never splits inside fenced code or $$ blocks", () => {
    const source = "```\na\n\nb\n```\n\n$$\nx\n\ny\n$$\n\nend\n";
    expect(splitBlocks(source)).toEqual(["```\na\n\nb\n```", "$$\nx\n\ny\n$$", "end\n"]);
  });

  it("keeps loose lists, indented continuations and definitions with their block", () => {
    expect(splitBlocks("- a\n\n- b\n\n  more")).toEqual(["- a\n\n- b\n\n  more"]);
    expect(splitBlocks("1. a\n\n2. b")).toHaveLength(1);
    expect(splitBlocks("text[^1]\n\n[^1]: note")).toHaveLength(1);
  });

  it("waits for the line after a blank line to be complete before splitting", () => {
    expect(splitBlocks("a\n\n-")).toEqual(["a\n\n-"]);
    expect(splitBlocks("a\n\nb")).toEqual(["a\n\nb"]);
    expect(splitBlocks("a\n\nb\n")).toEqual(["a", "b\n"]);
  });

  it("round-trips extra blank lines and an unfinished fence", () => {
    for (const source of ["a\n\n\nb", "a\n\n```ts\nconst x", "", "a\n\n"]) {
      expect(splitBlocks(source).join("\n\n"), JSON.stringify(source)).toBe(source);
    }
  });
});

describe("mayContainMath / mayContainCode", () => {
  it("detects what needs KaTeX or the highlighter", () => {
    expect(mayContainMath("$5 and $10")).toBe(false);
    expect(mayContainMath("$$x$$")).toBe(true);
    expect(mayContainMath("\\(x\\)")).toBe(true);
    expect(mayContainCode("text `inline`")).toBe(false);
    expect(mayContainCode("text\n```js\nx\n```")).toBe(true);
    expect(mayContainCode("~~~\nx\n~~~")).toBe(true);
  });
});
