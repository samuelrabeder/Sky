export interface KeyLike {
  key: string;
  ctrlKey: boolean;
  metaKey: boolean;
}

/** F5, Ctrl/Cmd+R and Ctrl/Cmd+Shift+R: reloading would drop the whole conversation. */
export function isReloadShortcut(e: KeyLike): boolean {
  return e.key === "F5" || ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "r");
}

/**
 * Release builds should behave like an app, not a web page: no reload shortcuts and no native
 * context menu, except on selectable text where Copy and Paste are useful.
 * @returns a function that removes the listeners.
 */
export function installProductionGuards(target: Window = window): () => void {
  const onKeyDown = (e: KeyboardEvent) => {
    if (isReloadShortcut(e)) e.preventDefault();
  };
  const onContextMenu = (e: MouseEvent) => {
    if (!(e.target instanceof Element && e.target.closest(".selectable"))) e.preventDefault();
  };
  target.addEventListener("keydown", onKeyDown, true);
  target.addEventListener("contextmenu", onContextMenu, true);
  return () => {
    target.removeEventListener("keydown", onKeyDown, true);
    target.removeEventListener("contextmenu", onContextMenu, true);
  };
}
