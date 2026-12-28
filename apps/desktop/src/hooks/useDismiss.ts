import { useEffect, useEffectEvent, type RefObject } from "react";

/** Closes an open panel on a click outside `root`, or on Esc while the focus is elsewhere. */
export function useDismiss(open: boolean, root: RefObject<HTMLElement | null>, onDismiss: () => void): void {
  const dismiss = useEffectEvent(onDismiss);
  useEffect(() => {
    if (!open) return;
    const outside = (e: Event) => !(e.target instanceof Node && root.current?.contains(e.target));
    const onPointerDown = (e: PointerEvent) => {
      if (outside(e)) dismiss();
    };
    // Captured, so Esc in the composer closes the panel instead of reaching the window-level
    // handler that hides Sky.
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented || !outside(e)) return;
      e.preventDefault();
      dismiss();
    };
    document.addEventListener("pointerdown", onPointerDown);
    document.addEventListener("keydown", onKeyDown, true);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      document.removeEventListener("keydown", onKeyDown, true);
    };
  }, [open, root]);
}
