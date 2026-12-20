import { useEffect, useRef, useState } from "react";
import {
  CHOICE_LABEL,
  RISK_LABEL,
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
  /** Rejects with a message when the answer was not accepted. */
  onAnswer: (choice: Choice) => Promise<void>;
}

const button =
  "rounded-md px-2.5 py-1 text-[12px] font-medium focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none disabled:opacity-50";

/**
 * A permission question. Everything shown comes from the backend, already cleaned of control and
 * bidirectional characters, and is rendered as text. The safest answer has focus, and Escape
 * denies, so a stray key press never allows anything.
 */
export function PermissionPrompt({ prompt, queued, onAnswer }: Props) {
  const [now, setNow] = useState(() => Date.now());
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const first = useRef<HTMLButtonElement>(null);
  const choices = orderedChoices(prompt.choices);
  const critical = prompt.risk === "critical";

  // The parent keys this component by question, so state starts fresh for each one.
  useEffect(() => {
    first.current?.focus();
  }, []);

  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, []);

  const answer = (choice: Choice) => {
    if (busy) return;
    setBusy(true);
    setError(null);
    onAnswer(choice)
      .catch((err: unknown) => setError(err instanceof Error ? err.message : String(err)))
      .finally(() => setBusy(false));
  };

  const titleId = `permission-title-${prompt.id}`;
  const descId = `permission-desc-${prompt.id}`;
  return (
    <div className="absolute inset-0 z-50 grid place-items-center bg-black/40 p-3">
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
        className={`selectable w-full max-w-sm rounded-xl border bg-white p-3 shadow-xl dark:bg-neutral-800 ${
          critical ? "border-red-400 dark:border-red-500/60" : "border-black/10 dark:border-white/10"
        }`}
      >
        <p className="text-[11px] text-neutral-500 dark:text-neutral-400">
          Permission request from {prompt.source}
          {queued > 0 ? ` · ${queued} more waiting` : ""}
        </p>
        <h2 id={titleId} className="mt-0.5 text-[14px] font-semibold">
          {capabilityLabel(prompt.capability)}
        </h2>
        <div id={descId} className="mt-1 space-y-1.5 text-[12px] leading-relaxed">
          {prompt.summary && <p className="break-words">{prompt.summary}</p>}
          <p className="break-all text-neutral-600 dark:text-neutral-300">
            <span className="font-medium">Applies to: </span>
            {describeScope(prompt.scope)}
          </p>
          <p className="text-neutral-500 dark:text-neutral-400">{capabilityDescription(prompt.capability)}</p>
          <p className={critical ? "font-medium text-red-700 dark:text-red-300" : "text-neutral-500"}>
            {RISK_LABEL[prompt.risk]}
            {critical ? ". This is confirmed every time and cannot be remembered." : ""}
          </p>
          {prompt.tainted && (
            <p
              role="note"
              className="rounded-md bg-amber-100 px-2 py-1 text-amber-900 dark:bg-amber-400/20 dark:text-amber-200"
            >
              Content from your screen, a web page or a file influenced this request. Only allow it if you expected it.
            </p>
          )}
          {prompt.pinned && <p className="text-neutral-500">You chose to be asked every time for this.</p>}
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
                onClick={() => answer(choice)}
                className={`${button} ${
                  allow
                    ? "bg-accent text-white hover:bg-accent/90"
                    : "bg-black/5 hover:bg-black/10 dark:bg-white/10 dark:hover:bg-white/15"
                }`}
              >
                {CHOICE_LABEL[choice]}
              </button>
            );
          })}
        </div>
        <p className="mt-2 text-right text-[11px] text-neutral-500" aria-live="off">
          Denied automatically in {secondsLeft(prompt, now)} s
        </p>
        {error && (
          <p role="alert" className="mt-1 text-[11px] text-red-700 dark:text-red-300">
            {error}
          </p>
        )}
      </div>
    </div>
  );
}
