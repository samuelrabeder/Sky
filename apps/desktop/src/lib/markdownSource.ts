/**
 * Source-level helpers for rendering model replies: math delimiters and splitting a streaming
 * reply into top-level blocks. They work on the Markdown text before it is parsed and never touch
 * fenced code blocks or inline code spans.
 */

const FENCE = /^\s*(`{3,}|~{3,})/;

/** A part of the source: either a fenced code block (kept verbatim) or other text. */
interface Segment {
  code: boolean;
  text: string;
}

/** Splits the source into fenced code blocks and the text between them (line based). */
function segments(source: string): Segment[] {
  const out: Segment[] = [];
  const lines = source.split("\n");
  let fence: string | null = null;
  let current: string[] = [];
  const flush = (code: boolean) => {
    if (current.length > 0) out.push({ code, text: current.join("\n") });
    current = [];
  };
  for (const line of lines) {
    if (fence === null) {
      const m = FENCE.exec(line);
      if (m?.[1]) {
        flush(false);
        fence = m[1];
        current.push(line);
        continue;
      }
      current.push(line);
    } else {
      current.push(line);
      const trimmed = line.trim();
      if (trimmed.length >= fence.length && trimmed.split("").every((c) => c === fence?.[0])) {
        flush(true);
        fence = null;
      }
    }
  }
  flush(fence !== null);
  // Segments were split on "\n"; joining them back with "\n" restores the source exactly.
  return out;
}

/** Whether the backslash at `index` is itself escaped (preceded by an odd number of backslashes). */
function escaped(text: string, index: number): boolean {
  let count = 0;
  for (let i = index - 1; i >= 0 && text[i] === "\\"; i--) count++;
  return count % 2 === 1;
}

/** The length of the run of `char` starting at `index`. */
function runLength(text: string, index: number, char: string): number {
  let n = 0;
  while (text[index + n] === char) n++;
  return n;
}

/**
 * Rewrites `\(…\)` to inline `$$…$$` and `\[…\]` to display math, outside code. A `\[…\]` that
 * fills its own lines becomes a `$$` block (keeping the line's indentation, so it stays inside a
 * list item); one inside running text becomes inline display-style math.
 */
function rewriteText(text: string): string {
  let out = "";
  let i = 0;
  while (i < text.length) {
    const ch = text[i];
    if (ch === "`") {
      // A code span: copy it verbatim up to the closing run of the same length.
      const n = runLength(text, i, "`");
      let j = i + n;
      let close = -1;
      while (j < text.length) {
        const k = text.indexOf("`", j);
        if (k === -1) break;
        const m = runLength(text, k, "`");
        if (m === n) {
          close = k;
          break;
        }
        j = k + m;
      }
      const end = close === -1 ? i + n : close + n;
      out += text.slice(i, end);
      i = end;
      continue;
    }
    if (ch === "\\" && !escaped(text, i) && (text[i + 1] === "(" || text[i + 1] === "[")) {
      const display = text[i + 1] === "[";
      const closer = display ? "\\]" : "\\)";
      let k = text.indexOf(closer, i + 2);
      while (k !== -1 && escaped(text, k)) k = text.indexOf(closer, k + 1);
      const inner = k === -1 ? "" : text.slice(i + 2, k);
      // No closing delimiter, an empty formula, a blank line or `$$` inside: leave it alone.
      if (k === -1 || inner.trim() === "" || /\n\s*\n/.test(inner) || inner.includes("$$")) {
        out += text.slice(i, i + 2);
        i += 2;
        continue;
      }
      const end = k + 2;
      if (display) {
        const lineStart = text.lastIndexOf("\n", i - 1) + 1;
        const before = text.slice(lineStart, i);
        const lineEnd = text.indexOf("\n", end);
        const after = text.slice(end, lineEnd === -1 ? text.length : lineEnd);
        if (/^[\s>]*$/.test(before) && after.trim() === "") {
          const indent = before;
          const body = inner.trim().split("\n").map((l) => l.trim()).join(`\n${indent}`);
          out += `$$\n${indent}${body}\n${indent}$$`;
          i = end;
          continue;
        }
        out += `$$\\displaystyle ${inner.trim()}$$`;
      } else {
        out += `$$${inner.trim()}$$`;
      }
      i = end;
      continue;
    }
    out += ch ?? "";
    i++;
  }
  return out;
}

/**
 * Makes `\(…\)` and `\[…\]` render as math (single `$` is never math: "$5 and $10" stays text).
 * Fenced code and inline code are left exactly as they are.
 */
export function normalizeMathDelimiters(source: string): string {
  if (!source.includes("\\(") && !source.includes("\\[")) return source;
  return segments(source)
    .map((s) => (s.code ? s.text : rewriteText(s.text)))
    .join("\n");
}

/** A line that may continue the previous block after a blank line (list, footnote, reference, indent). */
const CONTINUES = /^(\s|[-*+]\s|\d{1,9}[.)]\s|\[\^?[^\]]*\]:)/;

/**
 * Splits a reply into top-level blocks for incremental rendering while it streams. A split is made
 * only at a blank line outside fenced code and `$$` blocks, before a line that cannot belong to the
 * previous block (not indented, not a list item, not a footnote or link definition) and that is
 * complete, so a block that is not the last never changes as more text arrives. Joining the
 * blocks with "\n\n" gives the source back. The finished reply is always rendered in one piece,
 * so cross-block references (footnotes, reference links) resolve at the end.
 */
export function splitBlocks(source: string): string[] {
  const lines = source.split("\n");
  const blocks: string[] = [];
  let current: string[] = [];
  let fence: string | null = null;
  let math = false;
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i] ?? "";
    if (fence !== null) {
      current.push(line);
      const trimmed = line.trim();
      if (trimmed.length >= fence.length && trimmed.split("").every((c) => c === fence?.[0])) fence = null;
      continue;
    }
    const m = FENCE.exec(line);
    if (m?.[1]) {
      fence = m[1];
      current.push(line);
      continue;
    }
    if (line.trim() === "$$") math = !math;
    if (!math && line.trim() === "" && current.length > 0) {
      const next = lines[i + 1];
      // The next line must be complete (followed by a newline): a line still being written can
      // look like a new block and then turn into a list item, which would change a finished block.
      const complete = i + 2 < lines.length;
      if (complete && next !== undefined && next.trim() !== "" && !CONTINUES.test(next)) {
        blocks.push(current.join("\n"));
        current = [];
        continue;
      }
    }
    current.push(line);
  }
  if (current.length > 0 || blocks.length === 0) blocks.push(current.join("\n"));
  return blocks;
}

/** Whether the source has something that needs KaTeX: `$$` or a `\(`/`\[` delimiter. */
export function mayContainMath(source: string): boolean {
  return source.includes("$$") || source.includes("\\(") || source.includes("\\[") || /```\s*math/.test(source);
}

/** Whether the source has a fenced code block (the only kind that is highlighted). */
export function mayContainCode(source: string): boolean {
  return /(^|\n)\s*(```|~~~)/.test(source);
}
