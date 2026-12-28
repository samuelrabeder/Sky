import { expect, it } from "vitest";
import { numberLines, type DiffLine } from "./diff";

const line = (kind: DiffLine["kind"]): DiffLine => ({ kind, text: "", noNewline: false });

it("counts removed lines in the old file only and added ones in the new file only", () => {
  const lines = numberLines({
    oldStart: 4,
    newStart: 9,
    lines: [line("context"), line("remove"), line("remove"), line("add"), line("context")],
  });
  expect(lines.map((l) => [l.old, l.new])).toEqual([
    [4, 9],
    [5, null],
    [6, null],
    [null, 10],
    [7, 11],
  ]);
});
