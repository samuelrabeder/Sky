import { useCallback, useSyncExternalStore } from "react";

/**
 * Windows at least this wide keep the chat list docked as a side rail (Sky v6 layout). Narrower
 * windows (the default 420 px window included) open it as a slide-over instead.
 */
export const WIDE_WINDOW = "(min-width: 761px)";

/** Whether `query` matches now; re-renders when that changes. False where matchMedia is missing. */
export function useMediaQuery(query: string): boolean {
  const subscribe = useCallback(
    (onChange: () => void) => {
      if (typeof window === "undefined" || typeof window.matchMedia !== "function") return () => undefined;
      const list = window.matchMedia(query);
      list.addEventListener("change", onChange);
      return () => list.removeEventListener("change", onChange);
    },
    [query],
  );
  const read = () =>
    typeof window !== "undefined" && typeof window.matchMedia === "function" && window.matchMedia(query).matches;
  return useSyncExternalStore(subscribe, read, () => false);
}
