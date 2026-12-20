/** The few fields of a hast node that rendering needs (avoids depending on the hast types). */
export interface HastNode {
  type: string;
  value?: string;
  tagName?: string;
  properties?: Record<string, unknown>;
  children?: HastNode[];
}

/** All text below a node, concatenated. */
export function hastText(node: HastNode | undefined): string {
  if (!node) return "";
  if (typeof node.value === "string" && node.type === "text") return node.value;
  return (node.children ?? []).map(hastText).join("");
}

const LANGUAGE = /^language-([A-Za-z0-9_+#.-]{1,32})$/;

/** The language of a fenced code block's `<code>` element, from its `language-*` class; else null. */
export function codeLanguage(code: HastNode | undefined): string | null {
  const classes = code?.properties?.className;
  if (!Array.isArray(classes)) return null;
  for (const c of classes as unknown[]) {
    if (typeof c === "string") {
      const m = LANGUAGE.exec(c);
      if (m?.[1]) return m[1];
    }
  }
  return null;
}

/** Code of a fenced block without the final newline Markdown adds. */
export function codeText(code: HastNode | undefined): string {
  return hastText(code).replace(/\n$/, "");
}

export const MAX_SHOWN_URL = 300;

/** Bidirectional controls (embeddings, overrides, isolates): they can make text read as something else. */
const BIDI_CONTROLS = /[\u202a-\u202e\u2066-\u2069]/g;

/** Removes the bidirectional control characters U+202A–U+202E and U+2066–U+2069. */
export function stripBidi(text: string): string {
  return text.replace(BIDI_CONTROLS, "");
}

/** A URL for display as text only; bidi controls are removed and very long ones (data: URLs) are cut. */
export function shownUrl(url: string): string {
  const chars = Array.from(stripBidi(url));
  return chars.length > MAX_SHOWN_URL ? `${chars.slice(0, MAX_SHOWN_URL).join("")}…` : chars.join("");
}

/** Class names are kept only if they are plain tokens: letters, digits, `-` and `_`. */
const CLASS_TOKEN = /^[A-Za-z][A-Za-z0-9_-]{0,40}$/;

/** The plain class tokens of a hast `className` value, joined; undefined when none are left. */
export function safeClassName(value: unknown, max = 12): string | undefined {
  const tokens = (Array.isArray(value) ? (value as unknown[]) : typeof value === "string" ? value.split(/\s+/) : [])
    .filter((t): t is string => typeof t === "string" && CLASS_TOKEN.test(t))
    .slice(0, max);
  return tokens.length > 0 ? tokens.join(" ") : undefined;
}

/** Only syntax-highlighting classes (`hljs`, `hljs-keyword`, …) pass; anything else is dropped. */
export function hljsClassName(value: unknown): string | undefined {
  const tokens = safeClassName(value, 6)?.split(" ").filter((t) => t === "hljs" || t.startsWith("hljs-"));
  return tokens && tokens.length > 0 ? tokens.join(" ") : undefined;
}

const LENGTH = /^-?\d{1,6}(\.\d{1,8})?(em|ex|px|%)?$/;
const COLOUR = /^(#[0-9a-fA-F]{3,8}|[a-zA-Z]{3,20})$/;
const BORDER_STYLE = /^(solid|dashed|dotted|none)$/;
const POSITION = /^(relative|absolute)$/;

/** KaTeX's inline styles (React camelCase names): sizes, offsets and colours only, no `url()` and no `var()`. */
const STYLE_VALUES: Record<string, RegExp> = {
  height: LENGTH, minWidth: LENGTH, width: LENGTH, top: LENGTH, bottom: LENGTH, left: LENGTH, right: LENGTH,
  verticalAlign: LENGTH, marginLeft: LENGTH, marginRight: LENGTH, marginTop: LENGTH, marginBottom: LENGTH,
  paddingLeft: LENGTH, paddingRight: LENGTH, borderBottomWidth: LENGTH, borderRightWidth: LENGTH,
  borderTopWidth: LENGTH, borderLeftWidth: LENGTH, borderWidth: LENGTH, borderStyle: BORDER_STYLE,
  // Column lines of `array` environments (`{c|c}`, `{c:c}`).
  borderRightStyle: /^(solid|dashed)$/, margin: LENGTH, borderColor: COLOUR,
  color: COLOUR, backgroundColor: COLOUR, position: POSITION,
};

/**
 * Filters an inline style object from KaTeX output down to known layout properties with plain
 * values. Returns undefined if nothing is left. Strings (which would be parsed by the browser) are refused.
 */
export function safeStyle(style: unknown): Record<string, string> | undefined {
  if (typeof style !== "object" || style === null) return undefined;
  const out: Record<string, string> = {};
  for (const [key, value] of Object.entries(style as Record<string, unknown>)) {
    const rule = Object.hasOwn(STYLE_VALUES, key) ? STYLE_VALUES[key] : undefined;
    const text = typeof value === "number" ? String(value) : value;
    if (rule && typeof text === "string" && rule.test(text.trim())) out[key] = text.trim();
  }
  return Object.keys(out).length > 0 ? out : undefined;
}

/** An attribute value check: attribute name → pattern its (string or number) value must match. */
export type AttributeSpec = Record<string, RegExp>;

/**
 * Keeps only the attributes named in `spec` whose values match. Everything else (`href`, `src`,
 * `on*`, `style` as text, unknown names) is dropped. Used for MathML and SVG produced by KaTeX.
 */
export function pickAttributes(props: Record<string, unknown>, spec: AttributeSpec): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [name, pattern] of Object.entries(spec)) {
    const value = props[name];
    const text = typeof value === "number" ? String(value) : value;
    if (typeof text === "string" && pattern.test(text)) out[name] = text;
  }
  return out;
}

const WORD = /^[A-Za-z0-9 .,%+\-#]{1,64}$/;
const BOOL = /^(true|false)$/;
const MATHML_ATTRIBUTES: AttributeSpec = {
  display: /^(block|inline)$/, mathvariant: WORD, encoding: /^[A-Za-z0-9/+.-]{1,40}$/, stretchy: BOOL, fence: BOOL,
  separator: BOOL, accent: BOOL, accentunder: BOOL, lspace: WORD, rspace: WORD, minsize: WORD, maxsize: WORD,
  linethickness: WORD, width: WORD, height: WORD, depth: WORD, voffset: WORD, columnalign: WORD,
  columnspacing: WORD, rowspacing: WORD, displaystyle: BOOL, scriptlevel: WORD, notation: WORD,
  mathcolor: WORD, mathbackground: WORD, mathsize: WORD,
};

const SVG_NUMBER = /^-?\d{1,8}(\.\d{1,8})?(em|ex|px|%)?$/;
/** Attributes KaTeX puts on the `svg`, `path` and `line` elements of radicals, arrows and \cancel. */
export const SVG_ATTRIBUTES: Record<"svg" | "path" | "line", AttributeSpec> = {
  svg: {
    width: SVG_NUMBER,
    height: SVG_NUMBER,
    viewBox: /^(-?\d{1,8}(\.\d{1,8})? ){3}-?\d{1,8}(\.\d{1,8})?$/,
    preserveAspectRatio: /^[A-Za-z ]{1,40}$/,
  },
  path: { d: /^[MmLlHhVvCcSsQqTtAaZz0-9eE.,\s-]{1,4000}$/ },
  line: { x1: SVG_NUMBER, y1: SVG_NUMBER, x2: SVG_NUMBER, y2: SVG_NUMBER, strokeWidth: SVG_NUMBER },
};

export const MATHML_TAGS = [
  "math", "semantics", "annotation", "mrow", "mi", "mo", "mn", "ms", "mtext", "mspace", "msup", "msub",
  "msubsup", "mfrac", "msqrt", "mroot", "mover", "munder", "munderover", "mtable", "mtr", "mtd", "mstyle",
  "mpadded", "mphantom", "menclose", "mmultiscripts", "mprescripts", "none", "merror",
] as const;

export function mathmlAttributes(props: Record<string, unknown>): Record<string, string> {
  return pickAttributes(props, MATHML_ATTRIBUTES);
}

/** A copy of `nodes` whose very last text loses one trailing newline (the one Markdown adds). */
export function withoutFinalNewline(nodes: readonly HastNode[] | undefined): HastNode[] {
  const copy = (nodes ?? []).map((n): HastNode => ({ ...n, ...(n.children && { children: [...n.children] }) }));
  const trim = (list: HastNode[]): boolean => {
    for (let i = list.length - 1; i >= 0; i--) {
      const node = list[i];
      if (!node) continue;
      if (node.type === "text" && typeof node.value === "string") {
        if (node.value === "") continue;
        list[i] = { ...node, value: node.value.replace(/\n$/, "") };
        return true;
      }
      if (node.children && node.children.length > 0) {
        const children = [...node.children];
        if (trim(children)) {
          list[i] = { ...node, children };
          return true;
        }
      }
    }
    return false;
  };
  trim(copy);
  return copy;
}

/** Code blocks longer than this (in characters) are shown without highlighting (cost while streaming). */
export const MAX_HIGHLIGHT_CHARS = 30 * 1024;
/** At most this many formulas of one reply are typeset; the rest are shown as their TeX source. */
export const MAX_FORMULAS = 100;

const MATH_CLASSES = ["math-inline", "math-display", "language-math"];

function classList(node: HastNode): unknown[] {
  const value = node.properties?.className;
  return Array.isArray(value) ? (value as unknown[]) : [];
}

/**
 * Caps the rendering work of one parsed reply (a rehype step that runs before KaTeX and the
 * highlighter): formulas past `MAX_FORMULAS` lose their math classes, so they stay code text
 * (display ones labelled `tex`), and code blocks over `MAX_HIGHLIGHT_CHARS` get `nohighlight`.
 */
export function limitRenderWork(tree: HastNode, limits = { formulas: MAX_FORMULAS, highlightChars: MAX_HIGHLIGHT_CHARS }): void {
  let formulas = 0;
  const visit = (node: HastNode, parent: HastNode | undefined) => {
    if (node.type === "element") {
      const classes = classList(node);
      const isMath = classes.some((c) => typeof c === "string" && MATH_CLASSES.includes(c));
      const inPre = node.tagName === "code" && parent?.type === "element" && parent.tagName === "pre";
      if (isMath) {
        formulas += 1;
        if (formulas > limits.formulas) {
          node.properties = { ...node.properties, className: inPre ? ["language-tex", "nohighlight"] : [] };
          return;
        }
      } else if (inPre && hastText(node).length > limits.highlightChars) {
        node.properties = { ...node.properties, className: ["nohighlight", ...classes] };
        return;
      }
    }
    for (const child of node.children ?? []) visit(child, node);
  };
  visit(tree, undefined);
}
