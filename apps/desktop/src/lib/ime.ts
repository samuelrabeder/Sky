/** The parts of a `KeyboardEvent` that tell whether an input method is handling the key. */
export interface ImeEventLike {
  isComposing?: boolean;
  keyCode?: number;
}

/**
 * True for keys an input method (IME) consumes, such as the Esc or Enter that closes or confirms
 * a candidate list. Handlers for Esc and Enter must ignore them. WebKit reports such a key with
 * `keyCode` 229, even after `compositionend` when `isComposing` is already false.
 */
export function isImeKey(event: ImeEventLike): boolean {
  return event.isComposing === true || event.keyCode === 229;
}
