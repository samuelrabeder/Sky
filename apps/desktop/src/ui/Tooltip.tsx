import { cloneElement, useCallback, useEffect, useId, useRef, useState, type ReactElement } from "react";
import { createPortal } from "react-dom";
import { placePopup } from "./placement";

interface Props {
  text: string;
  children: ReactElement<Record<string, unknown>>;
  /** Delay before showing on hover; focus shows it at once. */
  delayMs?: number;
}

/**
 * A short description for a control, shown on hover and keyboard focus, hidden by Esc or when
 * the pointer and focus leave. It is wired with `aria-describedby`, so it supplements the
 * control's own accessible name and never replaces it. Never put essential information or
 * interactive content in a tooltip.
 */
export function Tooltip({ text, children, delayMs = 400 }: Props) {
  const id = useId();
  const [open, setOpen] = useState(false);
  const [pos, setPos] = useState<{ left: number; top: number } | null>(null);
  const anchor = useRef<HTMLSpanElement>(null);
  const bubble = useRef<HTMLDivElement>(null);
  const timer = useRef(0);

  const show = useCallback(
    (immediate: boolean) => {
      window.clearTimeout(timer.current);
      timer.current = window.setTimeout(() => {
        setOpen(true);
      }, immediate ? 0 : delayMs);
    },
    [delayMs],
  );
  const hide = useCallback(() => {
    window.clearTimeout(timer.current);
    setOpen(false);
  }, []);

  useEffect(() => () => {
    window.clearTimeout(timer.current);
  }, []);

  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") hide();
    };
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("keydown", onKey);
    };
  }, [open, hide]);

  useEffect(() => {
    const a = anchor.current;
    const b = bubble.current;
    if (!open || !a || !b) return;
    const r = a.getBoundingClientRect();
    const p = placePopup(
      { left: r.left, top: r.top, width: r.width, height: r.height },
      { width: b.offsetWidth, height: b.offsetHeight },
      { width: window.innerWidth, height: window.innerHeight },
    );
    setPos({ left: p.left, top: p.top });
  }, [open, text]);

  const child = cloneElement(children, { "aria-describedby": open ? id : undefined });

  return (
    <>
      <span
        ref={anchor}
        className="inline-flex"
        onMouseEnter={() => {
          show(false);
        }}
        onMouseLeave={hide}
        onFocus={() => {
          show(true);
        }}
        onBlur={hide}
      >
        {child}
      </span>
      {open &&
        createPortal(
          <div
            ref={bubble}
            id={id}
            role="tooltip"
            style={{ position: "fixed", left: pos?.left ?? 0, top: pos?.top ?? 0, visibility: pos ? "visible" : "hidden" }}
            className="sky-root pointer-events-none z-50 max-w-60 rounded-md bg-ink px-2 py-1 text-xs text-ink-fg shadow-pop"
          >
            {text}
          </div>,
          document.body,
        )}
    </>
  );
}
