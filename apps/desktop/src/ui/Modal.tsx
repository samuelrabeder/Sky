import { useEffect, useId, useRef, type ReactNode } from "react";
import { cx } from "./cx";
import { IconClose } from "./icons";
import { IconButton } from "./Button";

interface Props {
  open: boolean;
  title: string;
  description?: string;
  /** Called for Esc, the close button and a click on the backdrop. Not called when `blocking`. */
  onClose: () => void;
  /** For decisions that must be answered (permission requests): no Esc, no backdrop, no close button. */
  blocking?: boolean;
  /** Element that should take focus first; defaults to the first focusable element. */
  initialFocus?: "dialog" | "first";
  footer?: ReactNode;
  children?: ReactNode;
  width?: "sm" | "md" | "lg";
}

/**
 * A modal dialog on the native `<dialog>` element: the browser provides the focus trap, makes the
 * rest of the page inert, restores focus to the opener and handles Esc. The component adds a
 * title/description wiring and a blocking mode for permission prompts.
 */
export function Modal({ open, title, description, onClose, blocking = false, initialFocus = "first", footer, children, width = "md" }: Props) {
  const ref = useRef<HTMLDialogElement>(null);
  const titleId = useId();
  const descId = useId();

  useEffect(() => {
    const dlg = ref.current;
    if (!dlg) return;
    if (open && !dlg.open) {
      dlg.showModal();
      // showModal() focuses the first focusable element; a prompt can name a safer default
      // (the Deny button of a permission request) with data-autofocus.
      const preferred = dlg.querySelector<HTMLElement>("[data-autofocus]");
      if (preferred) preferred.focus();
      else if (initialFocus === "dialog") dlg.focus();
    } else if (!open && dlg.open) {
      dlg.close();
    }
  }, [open, initialFocus]);

  return (
    <dialog
      ref={ref}
      aria-labelledby={titleId}
      aria-describedby={description ? descId : undefined}
      onCancel={(e) => {
        // Esc: let the app decide, never let the browser close a blocking dialog on its own.
        e.preventDefault();
        if (!blocking) onClose();
      }}
      onClick={(e) => {
        if (!blocking && e.target === ref.current) onClose();
      }}
      className={cx(
        "sky-dialog sky-root m-auto max-h-[calc(100vh-32px)] w-[calc(100vw-32px)] overflow-hidden rounded-xl border border-line bg-surface p-0 text-fg shadow-pop",
        width === "sm" && "max-w-sm",
        width === "md" && "max-w-md",
        width === "lg" && "max-w-2xl",
        open && "sky-pop",
      )}
    >
      {open && (
        <div className="flex max-h-[calc(100vh-32px)] flex-col">
          <header className="flex items-start justify-between gap-3 px-4 pt-4">
            <div className="min-w-0">
              <h2 id={titleId} className="text-base font-semibold">
                {title}
              </h2>
              {description && (
                <p id={descId} className="mt-0.5 text-xs text-muted">
                  {description}
                </p>
              )}
            </div>
            {!blocking && (
              <IconButton label="Close" size="sm" onClick={onClose} className="-mr-1.5 -mt-1">
                <IconClose />
              </IconButton>
            )}
          </header>
          <div className="min-h-0 flex-1 overflow-y-auto px-4 py-3">{children}</div>
          {footer && <footer className="flex flex-wrap justify-end gap-2 border-t border-line px-4 py-3">{footer}</footer>}
        </div>
      )}
    </dialog>
  );
}
