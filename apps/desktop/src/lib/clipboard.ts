import type { Catalog } from "../i18n/catalog";

/** The catalogue area with the copy texts. */
export type CopyText = Catalog["chat"]["copy"];

export interface ClipboardLike {
  writeText: (text: string) => Promise<void>;
}

export type CopyResult = { ok: true } | { ok: false; reason: string };

/** The page's clipboard, or undefined where the WebView does not provide one. */
export function pageClipboard(): ClipboardLike | undefined {
  if (typeof navigator === "undefined") return undefined;
  return (navigator as { clipboard?: ClipboardLike }).clipboard;
}

/** Copies text. Never claims success: a missing or rejecting clipboard is reported as a failure. */
export async function copyText(
  text: string,
  t: CopyText,
  clipboard: ClipboardLike | undefined = pageClipboard(),
): Promise<CopyResult> {
  if (!clipboard || typeof clipboard.writeText !== "function") {
    return { ok: false, reason: t.unavailable };
  }
  try {
    await clipboard.writeText(text);
    return { ok: true };
  } catch (err: unknown) {
    const reason = err instanceof Error && err.message !== "" ? err.message : t.refused;
    return { ok: false, reason };
  }
}

export type CopyState = "idle" | "copied" | "failed";

/** Visible text of the copy button for a state. */
export function copyButtonText(state: CopyState, t: CopyText): string {
  return state === "copied" ? t.copied : state === "failed" ? t.failed : t.copy;
}

/**
 * Accessible name of the copy button. It always contains the visible text (label in name), and
 * adds what is copied: "Copy reply", "Copied: reply", "Copy failed: reply". `label` is the idle
 * name ("Copy reply"), `what` the thing copied ("reply").
 */
export function copyButtonName(state: CopyState, label: string, what: string, t: CopyText): string {
  if (state === "idle") return label;
  return t.named(copyButtonText(state, t), what);
}

/** The parts of a paste's `DataTransfer` that decide who handles it; a fake can stand in for it in tests. */
export interface PasteData {
  files: { length: number };
  getData: (format: string) => string;
}

/**
 * Whether a paste should attach its files instead of inserting text. Text wins: copying from many
 * apps puts both the text and a picture of it on the clipboard, and the user wants the text. Only a
 * paste that carries files and no plain text is taken over.
 */
export function pasteTakesFiles(data: PasteData | null | undefined): boolean {
  if (!data || data.files.length === 0) return false;
  return data.getData("text/plain") === "";
}
