import { useEffect, useRef, useState } from "react";
import { useT } from "../i18n";
import { copyButtonName, copyButtonText, copyText, type CopyState } from "../lib/clipboard";

export const actionButton =
  "rounded px-1.5 py-0.5 text-[11px] text-muted hover:bg-hover hover:text-fg focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none disabled:opacity-40 disabled:hover:bg-transparent";

/** Copies `text` and says what happened: "Copied" only when the clipboard accepted it. */
export function CopyButton(props: {
  text: string;
  /** Accessible name before copying ("Copy reply"). */
  label: string;
  /** What is copied, for the name after copying ("Copied: reply"). */
  what: string;
  disabled?: boolean;
  className?: string;
}) {
  const t = useT().chat.copy;
  const [state, setState] = useState<CopyState>("idle");
  const [reason, setReason] = useState("");
  const timer = useRef(0);

  useEffect(() => () => window.clearTimeout(timer.current), []);

  const copy = () => {
    void copyText(props.text, t).then((result) => {
      setState(result.ok ? "copied" : "failed");
      setReason(result.ok ? "" : result.reason);
      window.clearTimeout(timer.current);
      timer.current = window.setTimeout(() => setState("idle"), result.ok ? 1500 : 5000);
    });
  };

  return (
    <>
      <button
        type="button"
        aria-label={copyButtonName(state, props.label, props.what, t)}
        title={state === "failed" ? reason : props.label}
        disabled={props.disabled}
        onClick={copy}
        className={props.className ?? actionButton}
      >
        {copyButtonText(state, t)}
      </button>
      <span role="status" className="sr-only">
        {state === "copied" ? t.copiedStatus : state === "failed" ? t.failedStatus(reason) : ""}
      </span>
    </>
  );
}
