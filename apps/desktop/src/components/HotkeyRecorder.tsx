import { useId, useRef, useState } from "react";
import { useT } from "../i18n";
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
  const t = useT().settings.hotkey;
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
    const result = eventToAccelerator(e.nativeEvent, platform, t);
    if (result.status === "pending") {
      setHint(t.finalKey);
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
          aria-label={t.current(formatShortcut(value, platform))}
          className="rounded border border-line px-1.5 py-0.5 font-sans text-[12px]"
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
                t.recordHint(formatShortcut(info && info.shortcutRegistered ? info.shortcut : value, platform)),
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
          {saving ? t.saving : recording ? t.pressKeys : t.change}
        </button>
      </div>
      <p id={hintId} role="status" className="text-[11px] text-muted empty:hidden">
        {recording ? hint : null}
      </p>
      {status.kind === "unregistered" && !error && (
        <p className="text-[11px] text-warn">{t.unregistered(formatShortcut(value, platform))}</p>
      )}
      {status.kind === "differs" && !error && (
        <p className="text-[11px] text-warn">{t.differs(formatShortcut(status.active, platform))}</p>
      )}
      {error && (
        <p role="alert" className="selectable text-[12px] break-words text-danger">
          {t.failed(error, formatShortcut(value, platform))}
        </p>
      )}
    </div>
  );
}
