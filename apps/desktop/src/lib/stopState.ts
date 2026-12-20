/**
 * Whether the emergency stop is on, shared by the banner and the Permissions settings page so
 * both always show the same state. Written from backend responses and channel events only.
 */
type Listener = () => void;

let stopped = false;
const listeners = new Set<Listener>();

export const stopState = {
  get: (): boolean => stopped,
  set: (next: boolean): void => {
    if (next === stopped) return;
    stopped = next;
    for (const l of listeners) l();
  },
  subscribe: (listener: Listener): (() => void) => {
    listeners.add(listener);
    return () => {
      listeners.delete(listener);
    };
  },
};
