/** Whether a drag carries files (as opposed to text or a link dragged inside the page). */
export function dragHasFiles(data: { types: readonly string[] | DOMStringList } | null | undefined): boolean {
  if (!data) return false;
  return Array.from(data.types).includes("Files");
}

/** Something that may be inside a text field: only `closest` is needed. */
interface MaybeElement {
  closest?: (selectors: string) => unknown;
}

/** Whether a drag or drop target is a text field (`textarea` or `input`) or inside one. */
export function isTextFieldTarget(target: unknown): boolean {
  const el = target as MaybeElement | null | undefined;
  if (!el || typeof el.closest !== "function") return false;
  return el.closest("textarea, input") != null;
}

/**
 * Whether the window-wide guard must cancel a `dragover` or `drop`. Every drag is cancelled
 * (files, links, `text/uri-list`, `text/html`), because a drop the page does not handle makes the
 * WebView navigate to it. The one exception is a drag without files over a text field, where the
 * browser inserts the dragged text. File drops are always cancelled here; the composer reads them.
 */
export function shouldCancelDrag(data: { types: readonly string[] | DOMStringList } | null | undefined, target: unknown): boolean {
  if (dragHasFiles(data)) return true;
  return !isTextFieldTarget(target);
}

/** The few parts of a window the guard needs; a fake can stand in for it in tests. */
export interface DropGuardTarget {
  addEventListener(type: "dragover" | "drop", listener: (e: DragEvent) => void): void;
  removeEventListener(type: "dragover" | "drop", listener: (e: DragEvent) => void): void;
}

/**
 * Keeps the WebView from navigating to anything dropped anywhere in the window (including
 * Settings, where there is no drop target): files, links and HTML. Text dropped into a text field
 * still works. The composer handles file drops itself when it is shown.
 * @returns a function that removes the listeners.
 */
export function installDropGuard(target: DropGuardTarget = window): () => void {
  const stop = (e: DragEvent) => {
    if (shouldCancelDrag(e.dataTransfer, e.target)) e.preventDefault();
  };
  target.addEventListener("dragover", stop);
  target.addEventListener("drop", stop);
  return () => {
    target.removeEventListener("dragover", stop);
    target.removeEventListener("drop", stop);
  };
}
