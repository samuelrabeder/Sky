import { useId, useRef, useState } from "react";
import { errorMessage } from "../lib/api";
import { eventToAccelerator } from "../lib/hotkey";
import { isImeKey } from "../lib/ime";
import { formatShortcut, shortcutStatus } from "../lib/shortcut";
import type { AppInfo } from "../lib/types";
import { secondaryButton } from "./AddProviderForm";

interface Props {
  /** The stored accelerator. It only changes after the backend accepted a new one. */
  value: string;
  platform: string;
  /** What the shell really registered (`app_info`); null until it is known. */
  info: Pick<AppInfo, "shortcut" | "shortcutRegistered"> | null;
  /** Saves an accelerator; rejects with the backend error (the old value then stays active). */
  onSave: (accelerator: string) => Promise<void>;
}

/** Records a key combination and saves it as a Tauri accelerator. Esc cancels recording. */
export function HotkeyRecorder({ value, platform, info, onSave }: Props) {
  const [recording, setRecording] = useState(false);
  const [saving, setSaving] = useState(false);
  const [hint, setHint] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const button = useRef<HTMLButtonElement>(null);
  const hintId = useId();

  const status = shortcutStatus(value, info);
  const stop = () => {
    setRecording(false);
    setHint(null);
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (!recording || saving) return;
    // While recording every key belongs to the recorder, including Esc (cancel) and Tab. Keys that
    // belong to an input method are left alone (preventDefault above only stops the browser).
    e.preventDefault();
    e.stopPropagation();
    if (isImeKey(e.nativeEvent) || e.repeat) return;
    if (e.key === "Escape") {
      stop();
      return;
    }
    const result = eventToAccelerator(e.nativeEvent, platform);
    if (result.status === "pending") {
      setHint("Now press the final key.");
    } else if (result.status === "rejected") {
      setHint(result.reason);
    } else {
      stop();
      setSaving(true);
      setError(null);
      onSave(result.accelerator)
        .catch((err: unknown) => {
          setError(errorMessage(err));
        })
        .finally(() => {
          setSaving(false);
          button.current?.focus();
        });
    }
  };

  return (
    <div className="flex flex-col gap-1.5">
      <div className="flex flex-wrap items-center gap-2">
        <kbd
          aria-label={`Current shortcut: ${formatShortcut(value, platform)}`}
          className="rounded border border-black/10 px-1.5 py-0.5 font-sans text-[12px] dark:border-white/15"
        >
          {formatShortcut(value, platform)}
        </kbd>
        <button
          ref={button}
          type="button"
          aria-disabled={saving || undefined}
          aria-describedby={recording ? hintId : undefined}
          onClick={() => {
            if (saving) return;
            if (recording) {
              stop();
            } else {
              setError(null);
              setHint(
                `Press the new shortcut. Esc cancels. The current shortcut (${formatShortcut(
                  info && info.shortcutRegistered ? info.shortcut : value,
                  platform,
                )}) is global: pressing it while recording shows or hides Sky instead of recording it.`,
              );
              setRecording(true);
            }
          }}
          onKeyDown={onKeyDown}
          // Releasing Space or Enter must not "click" the button that is capturing keys.
          onKeyUp={(e) => {
            if (recording) e.preventDefault();
          }}
          onBlur={() => {
            if (recording) stop();
          }}
          className={`${secondaryButton} aria-disabled:opacity-40 ${recording ? "ring-2 ring-accent/60" : ""}`}
        >
          {saving ? "Saving…" : recording ? "Press keys…" : "Change shortcut"}
        </button>
      </div>
      <p id={hintId} role="status" className="text-[11px] text-neutral-600 empty:hidden dark:text-neutral-400">
        {recording ? hint : null}
      </p>
      {status.kind === "unregistered" && !error && (
        <p className="text-[11px] text-amber-800 dark:text-amber-300">
          The system did not accept the saved shortcut ({formatShortcut(value, platform)}); another app may use it. No global
          shortcut is active until you pick another one.
        </p>
      )}
      {status.kind === "differs" && !error && (
        <p className="text-[11px] text-amber-800 dark:text-amber-300">
          The shortcut in use right now is {formatShortcut(status.active, platform)}, not the saved one. Save a shortcut
          again or restart Sky to apply the saved one.
        </p>
      )}
      {error && (
        <p role="alert" className="selectable text-[12px] break-words text-rose-700 dark:text-rose-300">
          {error} The previous shortcut ({formatShortcut(value, platform)}) is still active.
        </p>
      )}
    </div>
  );
}
