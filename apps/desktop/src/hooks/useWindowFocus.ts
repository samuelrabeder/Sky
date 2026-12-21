import { useSyncExternalStore } from "react";

function subscribe(onChange: () => void): () => void {
  if (typeof window === "undefined") return () => undefined;
  window.addEventListener("focus", onChange);
  window.addEventListener("blur", onChange);
  return () => {
    window.removeEventListener("focus", onChange);
    window.removeEventListener("blur", onChange);
  };
}

const read = () => typeof document !== "undefined" && document.hasFocus();

/** Whether this window has the keyboard focus; re-renders when that changes. False without a DOM. */
export function useWindowFocus(): boolean {
  return useSyncExternalStore(subscribe, read, () => false);
}
