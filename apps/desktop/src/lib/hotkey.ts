/** The parts of a `KeyboardEvent` used to build an accelerator; injectable for tests. */
export interface HotkeyEventLike {
  /** Physical key, e.g. "KeyA", "Digit1", "F5", "Space". Layout independent. */
  code: string;
  ctrlKey: boolean;
  metaKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
}

export type HotkeyResult =
  /** A complete, acceptable combination. */
  | { status: "ok"; accelerator: string }
  /** Only modifiers are held so far: keep listening. */
  | { status: "pending" }
  /** A key combination that cannot be used; `reason` is shown to the user. */
  | { status: "rejected"; reason: string };

export function isMacPlatform(platform: string): boolean {
  return /mac/i.test(platform);
}

const MODIFIER_CODES: ReadonlySet<string> = new Set([
  "ControlLeft",
  "ControlRight",
  "ShiftLeft",
  "ShiftRight",
  "AltLeft",
  "AltRight",
  "MetaLeft",
  "MetaRight",
  "OS",
  "AltGraph",
  "CapsLock",
  "NumLock",
  "ScrollLock",
  "Fn",
]);

/** `KeyboardEvent.code` values that are named the same way in a Tauri accelerator. */
const NAMED_KEYS: Readonly<Record<string, string>> = {
  Space: "Space",
  Enter: "Enter",
  Tab: "Tab",
  Backspace: "Backspace",
  Delete: "Delete",
  Insert: "Insert",
  Home: "Home",
  End: "End",
  PageUp: "PageUp",
  PageDown: "PageDown",
  ArrowUp: "Up",
  ArrowDown: "Down",
  ArrowLeft: "Left",
  ArrowRight: "Right",
};

/** Accelerator key name for a physical key, or null if Sky does not accept the key. */
export function keyName(code: string): string | null {
  const letter = /^Key([A-Z])$/.exec(code);
  if (letter?.[1]) return letter[1];
  const digit = /^Digit([0-9])$/.exec(code);
  if (digit?.[1]) return digit[1];
  const fn = /^F([1-9]|1[0-9]|2[0-4])$/.exec(code);
  if (fn) return code;
  return NAMED_KEYS[code] ?? null;
}

/**
 * Converts a key event into a Tauri accelerator such as "CommandOrControl+Shift+Space".
 *
 * - Cmd on macOS and Ctrl elsewhere both map to `CommandOrControl`, so a stored hotkey means the
 *   same physical gesture on every platform. Ctrl on macOS stays `Control`; the Windows/Super key
 *   elsewhere is `Super`.
 * - Modifier-only presses are "pending". A combination needs at least one of Ctrl/Cmd, Alt or
 *   Super besides Shift; a bare key or Shift+key would fire while typing.
 * - Escape is not accepted: the recorder uses it to cancel.
 */
export function eventToAccelerator(e: HotkeyEventLike, platform: string): HotkeyResult {
  if (MODIFIER_CODES.has(e.code)) return { status: "pending" };
  if (e.code === "Escape") return { status: "rejected", reason: "Escape cancels recording." };
  const key = keyName(e.code);
  if (key === null) {
    return {
      status: "rejected",
      reason: "That key is not supported. Use a letter, digit, function key, arrow, Space or Enter.",
    };
  }
  const mac = isMacPlatform(platform);
  const parts: string[] = [];
  const commandOrControl = mac ? e.metaKey : e.ctrlKey;
  if (commandOrControl) parts.push("CommandOrControl");
  if (mac && e.ctrlKey) parts.push("Control");
  if (e.altKey) parts.push("Alt");
  if (e.shiftKey) parts.push("Shift");
  if (!mac && e.metaKey) parts.push("Super");
  if (parts.length === 0 || (parts.length === 1 && e.shiftKey)) {
    return {
      status: "rejected",
      reason: "Add Ctrl/Cmd, Alt or Super: a shortcut without one would trigger while you type.",
    };
  }
  return { status: "ok", accelerator: [...parts, key].join("+") };
}
