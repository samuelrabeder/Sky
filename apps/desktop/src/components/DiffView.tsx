import { Fragment } from "react";
import { useT } from "../i18n";
import { numberLines, type FileChange, type NumberedLine } from "../lib/diff";

const ROW: Record<NumberedLine["kind"], string> = {
  context: "",
  add: "bg-ok/12",
  remove: "bg-danger/12",
};
const SIGN: Record<NumberedLine["kind"], string> = { context: " ", add: "+", remove: "−" };

/** "+3 −1", with the words for screen readers. */
export function ChangeCounts({ change }: { change: FileChange }) {
  const t = useT().diff;
  return (
    <span className="tabular-nums" title={t.counts(change.added, change.removed)}>
      <span className="sr-only">{t.counts(change.added, change.removed)}</span>
      <span aria-hidden="true" className="text-ok">
        +{change.added}
      </span>{" "}
      <span aria-hidden="true" className="text-danger">
        −{change.removed}
      </span>
    </span>
  );
}

/** The changed lines of one file. Text is shown as it comes from the backend, never as markup. */
export function DiffView({ change }: { change: FileChange }) {
  const t = useT().diff;
  if (change.hunks.length === 0) {
    return <p className="text-muted">{change.kind === "create" ? t.empty : t.nothing}</p>;
  }
  return (
    <div
      role="region"
      aria-label={t.region}
      tabIndex={0}
      className="min-h-0 flex-1 overflow-auto rounded-lg border border-line font-mono text-[12px] leading-5 [font-variant-ligatures:none] focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none"
    >
      <table className="w-full border-collapse">
        <thead className="sr-only">
          <tr>
            <th scope="col">{t.oldLine}</th>
            <th scope="col">{t.newLine}</th>
            <th scope="col">{t.content}</th>
          </tr>
        </thead>
        <tbody>
          {change.hunks.map((hunk, h) => (
            <Fragment key={`${hunk.oldStart}:${hunk.newStart}`}>
              {h > 0 && (
                <tr>
                  <td colSpan={3} title={t.gap} className="bg-sunken px-2 text-center text-muted select-none">
                    <span aria-hidden="true">⋯</span>
                    <span className="sr-only">{t.gap}</span>
                  </td>
                </tr>
              )}
              {numberLines(hunk).map((line) => (
                <tr key={`${line.old ?? ""}:${line.new ?? ""}`} className={`align-top ${ROW[line.kind]}`}>
                  <LineNumber value={line.old} />
                  <LineNumber value={line.new} />
                  <td className="w-full pr-3 break-all whitespace-pre-wrap">
                    <span aria-hidden="true" className="mr-1.5 inline-block w-2 text-muted select-none">
                      {SIGN[line.kind]}
                    </span>
                    {line.kind !== "context" && (
                      <span className="sr-only">{line.kind === "add" ? t.added : t.removed}: </span>
                    )}
                    {line.text}
                    {line.noNewline && <span className="ml-2 font-sans text-[11px] text-muted">({t.noNewline})</span>}
                  </td>
                </tr>
              ))}
            </Fragment>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function LineNumber({ value }: { value: number | null }) {
  return <td className="min-w-9 px-1.5 text-right text-muted tabular-nums select-none">{value}</td>;
}
