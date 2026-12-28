/** What a write would do to a file; mirrors `crates/sky-permissions/src/change.rs`. */
export interface FileChange {
  kind: "create" | "modify";
  /** Lines of the whole change, also those not in `hunks`. */
  added: number;
  removed: number;
  hunks: DiffHunk[];
  /** Lines were left out or cut. */
  truncated: boolean;
  lineEndings: boolean;
}

export interface DiffHunk {
  oldStart: number;
  newStart: number;
  lines: DiffLine[];
}

export interface DiffLine {
  kind: "context" | "add" | "remove";
  /** Hidden characters are already spelled out, such as `‹U+202E›`. */
  text: string;
  noNewline: boolean;
}

export interface NumberedLine extends DiffLine {
  /** Line number before and after; null where the line does not exist. */
  old: number | null;
  new: number | null;
}

/** The lines of a hunk with their numbers in the old and the new file. */
export function numberLines(hunk: DiffHunk): NumberedLine[] {
  let before = hunk.oldStart;
  let after = hunk.newStart;
  return hunk.lines.map((line) => ({
    ...line,
    old: line.kind === "add" ? null : before++,
    new: line.kind === "remove" ? null : after++,
  }));
}
