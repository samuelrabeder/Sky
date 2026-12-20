import { useEffect, useRef, useState } from "react";
import { copyButtonName, copyButtonText, copyText, type CopyState } from "../lib/clipboard";

export const actionButton =
  "rounded px-1.5 py-0.5 text-[11px] text-neutral-600 hover:bg-black/5 hover:text-neutral-900 focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none disabled:opacity-40 disabled:hover:bg-transparent dark:text-neutral-400 dark:hover:bg-white/10 dark:hover:text-neutral-100";

/** Copies `text` and says what happened: "Copied" only when the clipboard accepted it. */
export function CopyButton(props: { text: string; label: string; disabled?: boolean; className?: string }) {
  const [state, setState] = useState<CopyState>("idle");
  const [reason, setReason] = useState("");
  const timer = useRef(0);

  useEffect(() => () => window.clearTimeout(timer.current), []);

  const copy = () => {
    void copyText(props.text).then((result) => {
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
        aria-label={copyButtonName(state, props.label)}
        title={state === "failed" ? reason : props.label}
        disabled={props.disabled}
        onClick={copy}
        className={props.className ?? actionButton}
      >
        {copyButtonText(state)}
      </button>
      <span role="status" className="sr-only">
        {state === "copied" ? "Copied to the clipboard." : state === "failed" ? `Copy failed. ${reason}` : ""}
      </span>
    </>
  );
}
