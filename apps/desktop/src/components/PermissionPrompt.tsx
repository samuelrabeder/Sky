import { useEffect, useRef, useState } from "react";
import { useT } from "../i18n";
import { sourceLabel } from "../lib/tools";
import {
  capabilityDescription,
  capabilityLabel,
  describeScope,
  orderedChoices,
  secondsLeft,
  type Choice,
  type PendingPrompt,
} from "../lib/permissions";

interface Props {
  prompt: PendingPrompt;
  /** Questions waiting behind this one. */
  queued: number;
  /** Never rejects: the parent closes the question and shows what went wrong. */
  onAnswer: (choice: Choice) => Promise<void>;
}

const button =
  "rounded-md px-2.5 py-1 text-[12px] font-medium focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none disabled:opacity-50 aria-disabled:opacity-50";

/** How long a question refuses to be allowed after it came into view. Denying works at once. */
const ALLOW_DELAY_MS = 500;

/**
 * A permission question. Everything shown comes from the backend, already cleaned of control and
 * bidirectional characters, and is rendered as text. The safest answer has focus, and Escape
 * denies, so a stray key press never allows anything. The model decides when a question comes, and
 * the next one appears in the same place: a click that was on its way, or the second half of a
 * double click, must not allow what nobody has read (R-54).
 */
export function PermissionPrompt({ prompt, queued, onAnswer }: Props) {
  const { permissionPrompt: t, permissions, tools } = useT();
  const [now, setNow] = useState(() => Date.now());
  const [armed, setArmed] = useState(false);
  const [busy, setBusy] = useState(false);
  const first = useRef<HTMLButtonElement>(null);
  const choices = orderedChoices(prompt.choices);
  const critical = prompt.risk === "critical";

  const tool = prompt.source.startsWith("tool:") ? prompt.source.slice("tool:".length) : "";
  const question = (tools.questions as Partial<Record<string, string>>)[tool] ?? prompt.summary;
  const rememberable = prompt.choices.some((c) => c === "allowSession" || c === "allowAlways");

  // The parent keys this component by question, so state starts fresh for each one. The keyboard
  // goes back to where it was once the question is gone.
  useEffect(() => {
    const before = document.activeElement;
    first.current?.focus();
    return () => {
      if (before instanceof HTMLElement && before.isConnected) before.focus();
    };
  }, []);

  useEffect(() => {
    let timer: number | undefined;
    const disarm = () => {
      window.clearTimeout(timer);
      setArmed(false);
    };
    const arm = () => {
      disarm();
      timer = window.setTimeout(() => setArmed(true), ALLOW_DELAY_MS);
    };
    // A question that came while the window was in the background has not been read yet: the click
    // that brings the window forward must not answer it.
    if (document.hasFocus()) arm();
    window.addEventListener("focus", arm);
    window.addEventListener("blur", disarm);
    return () => {
      window.clearTimeout(timer);
      window.removeEventListener("focus", arm);
      window.removeEventListener("blur", disarm);
    };
  }, []);

  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, []);

  const answer = (choice: Choice) => {
    if (busy) return;
    setBusy(true);
    void onAnswer(choice).finally(() => setBusy(false));
  };

  const titleId = `permission-title-${prompt.id}`;
  const descId = `permission-desc-${prompt.id}`;
  return (
    <div className="absolute inset-0 z-50 grid place-items-center bg-scrim p-3">
      <div
        role="alertdialog"
        aria-modal="true"
        aria-labelledby={titleId}
        aria-describedby={descId}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.preventDefault();
            e.stopPropagation();
            answer("deny");
          }
        }}
        className={`selectable w-full max-w-sm rounded-xl border bg-surface p-3 shadow-xl ${
          critical ? "border-danger" : "border-line"
        }`}
      >
        <p className="text-[11px] text-muted">
          {t.from(sourceLabel(prompt.source, tools))}
          {queued > 0 ? t.moreWaiting(queued) : ""}
        </p>
        <h2 id={titleId} className="mt-0.5 text-[14px] font-semibold">
          {capabilityLabel(prompt.capability, permissions)}
        </h2>
        <div id={descId} className="mt-1 space-y-1.5 text-[12px] leading-relaxed">
          {question && <p className="break-words">{question}</p>}
          <p className="break-all text-muted">
            <span className="font-medium">{t.appliesTo}</span>
            {describeScope(prompt.scope, permissions)}
          </p>
          <p className="text-muted">{capabilityDescription(prompt.capability, permissions)}</p>
          <p className={critical ? "font-medium text-danger" : "text-muted"}>
            {critical ? t.critical(permissions.risk[prompt.risk]) : permissions.risk[prompt.risk]}
          </p>
          {tool === "list_folder" && rememberable && <p className="text-muted">{tools.folderScope}</p>}
          {prompt.recipient !== null && (
            <p role="note" className="rounded-md bg-warn-soft px-2 py-1 break-words text-warn">
              {tools.recipient(prompt.recipient)}
            </p>
          )}
          {prompt.tainted && (
            <p
              role="note"
              className="rounded-md bg-warn-soft px-2 py-1 text-warn"
            >
              {t.tainted}
            </p>
          )}
          {prompt.pinned && <p className="text-muted">{t.pinned}</p>}
        </div>
        <div className="mt-3 flex flex-wrap justify-end gap-1.5">
          {choices.map((choice, index) => {
            const allow = choice.startsWith("allow");
            return (
              <button
                key={choice}
                ref={index === 0 ? first : undefined}
                type="button"
                disabled={busy}
                aria-disabled={allow && !armed}
                onClick={(e) => {
                  if (allow && (!armed || e.detail > 1)) return;
                  answer(choice);
                }}
                className={`${button} ${
                  allow
                    ? "bg-accent text-accent-fg hover:bg-accent/90"
                    : "bg-sunken hover:bg-hover"
                }`}
              >
                {permissions.choice[choice]}
              </button>
            );
          })}
        </div>
        <p className="mt-2 text-right text-[11px] text-muted" aria-live="off">
          {t.deniedIn(secondsLeft(prompt, now))}
        </p>
      </div>
    </div>
  );
}
