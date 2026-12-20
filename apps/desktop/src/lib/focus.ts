/**
 * The item that should receive focus after `removed` leaves the list: the one that took its place
 * (the next), else the previous one, else null (the list is empty now).
 */
export function neighborAfterRemoval(ids: readonly string[], removed: string): string | null {
  const index = ids.indexOf(removed);
  if (index === -1) return null;
  return ids[index + 1] ?? ids[index - 1] ?? null;
}

/**
 * Focus trap step (dialogs): the index to focus when Tab (or Shift+Tab) leaves the item at
 * `current`, or null when the browser's own move stays inside. `current` -1 means focus is outside
 * the list (it is pulled back to the first or last item).
 */
export function trapFocusIndex(count: number, current: number, backwards: boolean): number | null {
  if (count === 0) return null;
  if (current < 0) return backwards ? count - 1 : 0;
  if (backwards && current === 0) return count - 1;
  if (!backwards && current === count - 1) return 0;
  return null;
}
