/** Formats a Tauri accelerator (e.g. "CommandOrControl+Shift+Space") for display. */
export function formatShortcut(accelerator: string, platform: string): string {
  const mac = /mac/i.test(platform);
  const parts = accelerator.split("+").map((p) => {
    switch (p) {
      case "CommandOrControl":
      case "CmdOrCtrl":
        return mac ? "⌘" : "Ctrl";
      case "Shift":
        return mac ? "⇧" : "Shift";
      case "Alt":
      case "Option":
        return mac ? "⌥" : "Alt";
      case "Control":
      case "Ctrl":
        return mac ? "⌃" : "Ctrl";
      case "Super":
      case "Meta":
      case "Cmd":
      case "Command":
        return mac ? "⌘" : "Super";
      default:
        return p;
    }
  });
  return parts.join(mac ? "" : "+");
}

const MODIFIER_ALIASES: Readonly<Record<string, string>> = {
  commandorcontrol: "cmdorctrl",
  cmdorctrl: "cmdorctrl",
  control: "ctrl",
  ctrl: "ctrl",
  option: "alt",
  alt: "alt",
  super: "super",
  meta: "super",
  cmd: "super",
  command: "super",
  shift: "shift",
};

/** Canonical form for comparing two accelerators written differently (aliases, case, order). */
export function normalizeAccelerator(accelerator: string): string {
  const parts = accelerator
    .split("+")
    .map((p) => p.trim())
    .filter((p) => p !== "");
  const key = (parts.pop() ?? "").toLowerCase();
  const modifiers = parts.map((p) => MODIFIER_ALIASES[p.toLowerCase()] ?? p.toLowerCase()).sort();
  return [...modifiers, key].join("+");
}

export type ShortcutStatus =
  /** Registered and equal to the stored one, or not known yet. */
  | { kind: "ok" }
  /** The system refused the shortcut: nothing is registered. */
  | { kind: "unregistered" }
  /** Registered, but a different one than the stored setting. */
  | { kind: "differs"; active: string };

/** Compares the stored shortcut with the one the shell really registered (`app_info`). */
export function shortcutStatus(
  stored: string,
  info: { shortcut: string; shortcutRegistered: boolean } | null,
): ShortcutStatus {
  if (!info) return { kind: "ok" };
  if (!info.shortcutRegistered) return { kind: "unregistered" };
  if (normalizeAccelerator(info.shortcut) !== normalizeAccelerator(stored)) {
    return { kind: "differs", active: info.shortcut };
  }
  return { kind: "ok" };
}
