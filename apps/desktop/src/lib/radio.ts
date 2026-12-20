/**
 * Whether a click on a radio input is a deliberate choice. Arrow keys (and Home/End) only move
 * focus between radios, but browsers also fire a click and change event for them; those must not
 * select anything. A mouse click, Space or Enter does.
 */
export function shouldApplyRadio(lastKey: string | null): boolean {
  if (lastKey === null) return true;
  return !/^(Arrow(Up|Down|Left|Right)|Home|End|PageUp|PageDown)$/.test(lastKey);
}
