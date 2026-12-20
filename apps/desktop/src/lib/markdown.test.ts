import { describe, expect, it } from "vitest";
import {
  codeLanguage,
  codeText,
  hastText,
  hljsClassName,
  mathmlAttributes,
  MAX_SHOWN_URL,
  pickAttributes,
  safeClassName,
  safeStyle,
  shownUrl,
  stripBidi,
  SVG_ATTRIBUTES,
  withoutFinalNewline,
  type HastNode,
} from "./markdown";

const text = (value: string): HastNode => ({ type: "text", value });
const el = (tagName: string, children: HastNode[], properties: Record<string, unknown> = {}): HastNode => ({
  type: "element",
  tagName,
  properties,
  children,
});

describe("hastText", () => {
  it("concatenates all text below a node", () => {
    expect(hastText(el("p", [text("a "), el("em", [text("b")]), text(" c")]))).toBe("a b c");
  });
  it("is empty without a node", () => {
    expect(hastText(undefined)).toBe("");
    expect(hastText(el("br", []))).toBe("");
  });
});

describe("codeLanguage", () => {
  it("reads language-* classes", () => {
    expect(codeLanguage(el("code", [], { className: ["language-ts"] }))).toBe("ts");
    expect(codeLanguage(el("code", [], { className: ["x", "language-c++"] }))).toBe("c++");
  });
  it("is null without a usable language class", () => {
    expect(codeLanguage(undefined)).toBeNull();
    expect(codeLanguage(el("code", []))).toBeNull();
    expect(codeLanguage(el("code", [], { className: "language-ts" }))).toBeNull();
    expect(codeLanguage(el("code", [], { className: ["language-<b>"] }))).toBeNull();
    expect(codeLanguage(el("code", [], { className: ["language-" + "a".repeat(40)] }))).toBeNull();
  });
});

describe("codeText", () => {
  it("drops the final newline only", () => {
    expect(codeText(el("code", [text("a\nb\n")]))).toBe("a\nb");
    expect(codeText(el("code", [text("a\n\n")]))).toBe("a\n");
  });
});

describe("shownUrl", () => {
  it("keeps short URLs and cuts very long ones", () => {
    expect(shownUrl("https://example.com/a")).toBe("https://example.com/a");
    const long = "data:image/png;base64," + "A".repeat(5000);
    const shown = shownUrl(long);
    expect(Array.from(shown).length).toBe(MAX_SHOWN_URL + 1);
    expect(shown.endsWith("…")).toBe(true);
  });
});

describe("stripBidi", () => {
  it("removes embeddings, overrides and isolates and nothing else", () => {
    const controls = "\u202a\u202b\u202c\u202d\u202e\u2066\u2067\u2068\u2069";
    expect(stripBidi(`a${controls}b`)).toBe("ab");
    expect(stripBidi("שלום مرحبا")).toBe("שלום مرحبا"); // RTL text itself stays
    expect(stripBidi("\u200fmark\u200e")).toBe("\u200fmark\u200e"); // marks are not in the stripped set
  });
  it("shownUrl hides a spoofing override", () => {
    expect(shownUrl("https://example.com/\u202egpj.exe")).toBe("https://example.com/gpj.exe");
  });
});

describe("safeClassName and hljsClassName", () => {
  it("keeps plain class tokens and drops the rest", () => {
    expect(safeClassName(["katex", "mord", "bad class", "<x>", "a".repeat(80)])).toBe("katex mord");
    expect(safeClassName("a b")).toBe("a b");
    expect(safeClassName([])).toBeUndefined();
    expect(safeClassName(42)).toBeUndefined();
  });
  it("hljsClassName passes only highlighter classes", () => {
    expect(hljsClassName(["hljs-keyword"])).toBe("hljs-keyword");
    expect(hljsClassName(["hljs-title", "function_"])).toBe("hljs-title");
    expect(hljsClassName(["sr-only", "hidden"])).toBeUndefined();
    expect(hljsClassName(undefined)).toBeUndefined();
  });
});

describe("safeStyle (array column lines)", () => {
  it("keeps the border and margin styles of array column separators", () => {
    expect(safeStyle({ borderRightStyle: "solid", borderRightWidth: "0.04em", margin: "0 -0.5em" })).toEqual({
      borderRightStyle: "solid",
      borderRightWidth: "0.04em",
    });
    expect(safeStyle({ borderRightStyle: "dashed", borderWidth: "0.04em", margin: "-0.5em" })).toEqual({
      borderRightStyle: "dashed",
      borderWidth: "0.04em",
      margin: "-0.5em",
    });
    expect(safeStyle({ borderRightStyle: "url(x)" })).toBeUndefined();
  });
});

describe("safeStyle", () => {
  it("keeps KaTeX layout values", () => {
    expect(safeStyle({ height: "0.6444em", verticalAlign: "-0.0833em", marginRight: "0.05em", top: "-3.2em" })).toEqual({
      height: "0.6444em",
      verticalAlign: "-0.0833em",
      marginRight: "0.05em",
      top: "-3.2em",
    });
    expect(safeStyle({ color: "#cc0000", borderBottomWidth: "0.04em" })).toEqual({
      color: "#cc0000",
      borderBottomWidth: "0.04em",
    });
  });
  it("drops unknown properties and anything that could load or position content", () => {
    expect(safeStyle({ backgroundImage: "url(https://evil.example/x.png)" })).toBeUndefined();
    expect(safeStyle({ color: "url(https://evil.example)" })).toBeUndefined();
    expect(safeStyle({ height: "calc(100vh)" })).toBeUndefined();
    expect(safeStyle({ position: "fixed", zIndex: "9999", height: "1em" })).toEqual({ height: "1em" });
    expect(safeStyle({ content: "'x'", behavior: "x" })).toBeUndefined();
    expect(safeStyle({ constructor: "x", __proto__: "y" })).toBeUndefined();
  });
  it("refuses style text (the browser would parse it) and non-objects", () => {
    expect(safeStyle("height:1em")).toBeUndefined();
    expect(safeStyle(null)).toBeUndefined();
    expect(safeStyle(undefined)).toBeUndefined();
  });
});

describe("pickAttributes", () => {
  it("keeps only listed attributes with valid values", () => {
    const out = pickAttributes(
      { width: "400em", height: "1.08em", viewBox: "0 0 400000 1080", href: "https://evil.example", onLoad: "x()", "xlink:href": "y" },
      SVG_ATTRIBUTES.svg,
    );
    expect(out).toEqual({ width: "400em", height: "1.08em", viewBox: "0 0 400000 1080" });
  });
  it("refuses invalid values", () => {
    expect(pickAttributes({ d: "M0 0 L1 1 <script>" }, SVG_ATTRIBUTES.path)).toEqual({});
    expect(pickAttributes({ d: "M0 0h10v10z" }, SVG_ATTRIBUTES.path)).toEqual({ d: "M0 0h10v10z" });
    expect(pickAttributes({ strokeWidth: "url(#x)" }, SVG_ATTRIBUTES.line)).toEqual({});
    expect(pickAttributes({ x1: 0, y2: "100%" }, SVG_ATTRIBUTES.line)).toEqual({ x1: "0", y2: "100%" });
  });
  it("MathML attributes: known ones only", () => {
    expect(mathmlAttributes({ display: "block", href: "https://evil.example", mathvariant: "bold", onclick: "x" })).toEqual({
      display: "block",
      mathvariant: "bold",
    });
    expect(mathmlAttributes({ display: "javascript:" })).toEqual({});
  });
});

describe("withoutFinalNewline", () => {
  it("removes one trailing newline from the last text, also inside spans", () => {
    const nodes = [text("a "), el("span", [text("b\n")], { className: ["hljs-x"] })];
    const out = withoutFinalNewline(nodes);
    expect(hastText({ type: "root", children: out })).toBe("a b");
    expect(hastText({ type: "root", children: nodes })).toBe("a b\n"); // the input is not changed
  });
  it("leaves other text alone and copes with empty input", () => {
    expect(hastText({ type: "root", children: withoutFinalNewline([text("a\n\n")]) })).toBe("a\n");
    expect(withoutFinalNewline(undefined)).toEqual([]);
  });
});
