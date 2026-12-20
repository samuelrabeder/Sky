export interface NavItem {
  label: string;
  disabled?: boolean;
}

/** Index of the next enabled item in `direction`, wrapping around; -1 when none is enabled. */
export function nextEnabled(items: readonly NavItem[], from: number, direction: 1 | -1): number {
  const n = items.length;
  if (n === 0) return -1;
  for (let step = 1; step <= n; step++) {
    const i = (((from + direction * step) % n) + n) % n;
    if (!items[i]?.disabled) return i;
  }
  return -1;
}

export function firstEnabled(items: readonly NavItem[]): number {
  return nextEnabled(items, -1, 1);
}

export function lastEnabled(items: readonly NavItem[]): number {
  return nextEnabled(items, items.length, -1);
}

/**
 * Type-ahead: the next enabled item after `from` whose label starts with `query` (case
 * insensitive), wrapping; -1 when none matches. Repeating one letter cycles through its items.
 */
export function typeahead(items: readonly NavItem[], from: number, query: string): number {
  const q = query.toLocaleLowerCase();
  if (q === "") return -1;
  const n = items.length;
  for (let step = 1; step <= n; step++) {
    const i = (((from + step) % n) + n) % n;
    const item = items[i];
    if (item && !item.disabled && item.label.toLocaleLowerCase().startsWith(q)) return i;
  }
  return -1;
}

/**
 * Type-ahead with a buffer of recently typed characters. A buffer of one repeated letter ("aa")
 * cycles through items starting with that letter; any other buffer ("ab") keeps the current item
 * if it still matches and otherwise searches forward.
 */
export function typeaheadBuffer(items: readonly NavItem[], current: number, buffer: string): number {
  if (buffer === "") return -1;
  const first = buffer[0] ?? "";
  const repeated = buffer.length > 1 && buffer.replaceAll(first, "") === "";
  if (repeated) return typeahead(items, current, first);
  return typeahead(items, buffer.length > 1 ? current - 1 : current, buffer);
}
