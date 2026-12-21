/**
 * V6-2 lint: no hard-coded UI text in the app's components. Every visible string and every
 * accessible name comes from the catalogue (`useT()`), so German and English stay complete.
 *
 * Flagged: JSX text with letters; string literals (or templates) in text-bearing attributes; string
 * literals reached directly from a JSX child expression through `?:`, `&&`, `||`, `??` or
 * parentheses. Not flagged: class names, ids, keys, data attributes and other non-text attributes,
 * strings passed to functions, and the brand words in ALLOWED.
 */
import { readdirSync, readFileSync } from "node:fs";
import ts from "typescript";
import { describe, expect, it } from "vitest";
import { catalogs } from "./catalog";

const TEXT_ATTRIBUTES = new Set(["aria-label", "title", "placeholder", "alt", "label", "aria-valuetext", "aria-description"]);
/** Product and protocol names that are the same in every language. */
const ALLOWED = new Set(["Sky", "Ollama", "MCP", "OpenAI", "Anthropic", "Gemini", "LM Studio", "llama.cpp", "API", "URL", "JSON", "Markdown"]);

const root = new URL("../", import.meta.url);
const files = [
  "App.tsx",
  ...readdirSync(new URL("components/", root))
    .filter((f) => f.endsWith(".tsx"))
    .map((f) => `components/${f}`),
  ...readdirSync(new URL("dot/", root))
    .filter((f) => f.endsWith(".tsx"))
    .map((f) => `dot/${f}`),
];

function hasWords(text: string): boolean {
  let t = ` ${text.replace(/\s+/g, " ")} `;
  for (const brand of ALLOWED) t = t.split(brand).join(" ");
  return /[A-Za-zÄÖÜäöüß]{2,}/.test(t);
}

function literalsIn(expr: ts.Expression, out: ts.Node[]): void {
  if (ts.isStringLiteral(expr) || ts.isNoSubstitutionTemplateLiteral(expr)) {
    if (hasWords(expr.text)) out.push(expr);
  } else if (ts.isTemplateExpression(expr)) {
    const text = expr.head.text + expr.templateSpans.map((s) => s.literal.text).join(" ");
    if (hasWords(text)) out.push(expr);
  } else if (ts.isParenthesizedExpression(expr)) {
    literalsIn(expr.expression, out);
  } else if (ts.isConditionalExpression(expr)) {
    literalsIn(expr.whenTrue, out);
    literalsIn(expr.whenFalse, out);
  } else if (ts.isBinaryExpression(expr)) {
    const op = expr.operatorToken.kind;
    if (op === ts.SyntaxKind.AmpersandAmpersandToken || op === ts.SyntaxKind.BarBarToken || op === ts.SyntaxKind.QuestionQuestionToken) {
      literalsIn(expr.right, out);
      if (op !== ts.SyntaxKind.AmpersandAmpersandToken) literalsIn(expr.left, out);
    }
  }
}

/** Hard-coded UI text in one file, as "line: text". */
export function hardCoded(path: string, source: string): string[] {
  const file = ts.createSourceFile(path, source, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
  const found: ts.Node[] = [];
  const visit = (node: ts.Node): void => {
    if (ts.isJsxText(node) && hasWords(node.text)) found.push(node);
    if (ts.isJsxAttribute(node) && TEXT_ATTRIBUTES.has(node.name.getText(file)) && node.initializer) {
      const init = node.initializer;
      if (ts.isStringLiteral(init)) {
        if (hasWords(init.text)) found.push(init);
      } else if (ts.isJsxExpression(init) && init.expression) {
        literalsIn(init.expression, found);
      }
    }
    if (ts.isJsxExpression(node) && node.expression && !ts.isJsxAttribute(node.parent)) {
      literalsIn(node.expression, found);
    }
    ts.forEachChild(node, visit);
  };
  visit(file);
  return found.map((n) => {
    const { line } = file.getLineAndCharacterOfPosition(n.getStart(file));
    return `${line + 1}: ${n.getText(file).replace(/\s+/g, " ").trim().slice(0, 80)}`;
  });
}

describe("hard-coded UI strings", () => {
  for (const f of files) {
    it(`${f} takes its text from the catalogue`, () => {
      expect(hardCoded(f, readFileSync(new URL(f, root), "utf8"))).toEqual([]);
    });
  }
});

describe("the checker", () => {
  it("finds JSX text, text attributes and literals in child expressions", () => {
    const src = `const A = () => <p title="Hello there" className="text-sm">Plain words {busy ? "Wait" : t.x} {n && "Shown"} {fmt("call arg")}</p>;`;
    expect(hardCoded("a.tsx", src).map((l) => l.replace(/^\d+: /, ""))).toEqual([
      '"Hello there"',
      "Plain words",
      '"Wait"',
      '"Shown"',
    ]);
  });
  it("lets brand names, punctuation and class names through", () => {
    expect(hardCoded("b.tsx", `const B = () => <span className="flex gap-2" aria-label="Sky">Sky · {"…"}</span>;`)).toEqual([]);
  });
});

describe("catalogue", () => {
  /** Every key path with the kind of value (string or function and its arity). */
  function shape(o: Record<string, unknown>, prefix = ""): string[] {
    return Object.entries(o).flatMap(([k, v]) =>
      v !== null && typeof v === "object"
        ? shape(v as Record<string, unknown>, `${prefix}${k}.`)
        : [`${prefix}${k}:${typeof v === "function" ? `fn${(v as (...a: unknown[]) => unknown).length}` : typeof v}`],
    );
  }
  it("has the same keys and kinds in German and English", () => {
    expect(shape(catalogs.de)).toEqual(shape(catalogs.en));
  });
  it("has no empty strings", () => {
    const empty = (o: Record<string, unknown>, p = ""): string[] =>
      Object.entries(o).flatMap(([k, v]) =>
        typeof v === "string" ? (v.trim() === "" ? [p + k] : []) : v && typeof v === "object" ? empty(v as Record<string, unknown>, `${p}${k}.`) : [],
      );
    expect([...empty(catalogs.en), ...empty(catalogs.de)]).toEqual([]);
  });
});
