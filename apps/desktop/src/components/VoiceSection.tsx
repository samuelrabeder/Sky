import { useCallback, useEffect, useId, useRef, useState } from "react";
import { useT } from "../i18n";
import { api, errorMessage, isTauri } from "../lib/api";
import { eventToAccelerator } from "../lib/hotkey";
import { isImeKey } from "../lib/ime";
import { formatShortcut } from "../lib/shortcut";
import type { AppSettings, SettingsPatch, VoiceLanguage, VoiceSettings } from "../lib/types";
import { voiceBlocker, type VoiceBlocker, type VoiceStatus } from "../lib/voice";
import { Field, inputClass, secondaryButton } from "./AddProviderForm";
import { SpeechModelCard, useSpeechModel } from "./SpeechModelCard";

interface Props {
  settings: AppSettings | null;
  settingsError: string | null;
  onSave: (patch: SettingsPatch) => Promise<AppSettings>;
}

const platform = () => (typeof navigator === "undefined" ? "" : navigator.platform);
const muted = "text-[11px] text-muted";
const LANGUAGES: readonly VoiceLanguage[] = ["auto", "de", "en"];

function blockerText(blocker: VoiceBlocker, t: ReturnType<typeof useT>["voice"]): string {
  return blocker.kind === "noRecognizer" ? t.noRecognizer : t.modelsMissing(blocker.shown, blocker.more);
}

/** V6-4: voice input on or off, the push-to-talk key, auto-send, language. */
export function VoiceSection({ settings, settingsError, onSave }: Props) {
  const { voice: t } = useT();
  const [status, setStatus] = useState<VoiceStatus | null>(null);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const languageId = useId();
  const model = useSpeechModel();

  const refresh = useCallback(() => {
    if (!isTauri()) return;
    api
      .voiceStatus()
      .then(setStatus)
      .catch(() => {
        setStatus(null);
      });
  }, []);
  const voiceEnabled = settings?.voice.enabled;
  useEffect(() => {
    refresh();
  }, [refresh, voiceEnabled]);

  if (!settings) {
    return (
      <p role="alert" className="selectable text-[12px] break-words text-danger">
        {t.settingsUnavailable(settingsError)}
      </p>
    );
  }
  const voice = settings.voice;

  const save = async (patch: Partial<VoiceSettings>) => {
    setPending(true);
    setError(null);
    try {
      await onSave({ voice: { ...voice, ...patch } });
      refresh();
    } catch (err: unknown) {
      setError(errorMessage(err));
      throw err;
    } finally {
      setPending(false);
    }
  };
  const saveQuietly = (patch: Partial<VoiceSettings>) => {
    save(patch).catch(() => undefined);
  };

  // Sky's own folder: the card below says what is missing and fetches it.
  const showModel =
    model?.managed === true &&
    status?.available === true &&
    (voice.enabled || model.state !== "missing" || model.completed > 0);
  const found = voice.enabled && status ? voiceBlocker(status) : null;
  const blocker = found?.kind === "modelsMissing" && showModel ? null : found;
  const hotkey = status?.hotkey;

  return (
    <div className="flex flex-col gap-4">
      <fieldset className="flex flex-col gap-1.5" aria-busy={pending}>
        <legend className="mb-1 text-[12px] font-semibold">{t.section}</legend>
        <label className="flex cursor-pointer items-start gap-1.5 text-[12px]">
          <input
            type="checkbox"
            checked={voice.enabled}
            aria-disabled={pending || undefined}
            onChange={(e) => {
              if (!pending) saveQuietly({ enabled: e.target.checked });
            }}
            className="mt-0.5 size-3 accent-accent"
          />
          <span>
            {t.enable}
            <span className={`block ${muted}`}>{t.enableHint}</span>
          </span>
        </label>
      </fieldset>

      {blocker && (
        <p role="status" className="selectable text-[12px] break-words text-warn">
          {blockerText(blocker, t)}
        </p>
      )}

      {showModel && <SpeechModelCard model={model} />}

      {voice.enabled && (
        <>
          <section aria-label={t.keySection} className="flex flex-col gap-1.5">
            <h3 className="text-[12px] font-semibold">{t.keySection}</h3>
            <KeyRecorder
              value={voice.pttHotkey}
              onSave={async (pttHotkey) => {
                const check = await api.voiceCheckHotkey(pttHotkey);
                if (!check.ok) {
                  throw new Error(
                    `${check.problem ?? t.keyUnusable}${check.suggestion ? t.tryInstead(formatShortcut(check.suggestion, platform())) : ""}`,
                  );
                }
                await save({ pttHotkey });
              }}
            />
            {hotkey && !hotkey.registered && hotkey.problem && (
              <div role="alert" className="selectable flex flex-col gap-1 text-[12px] text-danger">
                <p className="break-words">{t.keyInactive(formatShortcut(hotkey.accelerator, platform()), hotkey.problem)}</p>
                {hotkey.suggestion && (
                  <div>
                    <button
                      type="button"
                      className={secondaryButton}
                      disabled={pending}
                      onClick={() => {
                        if (hotkey.suggestion) saveQuietly({ pttHotkey: hotkey.suggestion });
                      }}
                    >
                      {t.useInstead(formatShortcut(hotkey.suggestion, platform()))}
                    </button>
                  </div>
                )}
              </div>
            )}
            {hotkey?.registered && hotkey.warning && (
              <p role="status" className="text-[11px] text-warn">
                {hotkey.warning}
              </p>
            )}
            <p className={muted}>{t.keyHelp}</p>
          </section>

          <fieldset className="flex flex-col gap-1.5" aria-busy={pending}>
            <legend className="mb-1 text-[12px] font-semibold">{t.afterSection}</legend>
            <label className="flex cursor-pointer items-start gap-1.5 text-[12px]">
              <input
                type="checkbox"
                checked={voice.autoSend}
                aria-disabled={pending || undefined}
                onChange={(e) => {
                  if (!pending) saveQuietly({ autoSend: e.target.checked });
                }}
                className="mt-0.5 size-3 accent-accent"
              />
              <span>
                {t.autoSend}
                <span className={`block ${muted}`}>{t.autoSendHint}</span>
              </span>
            </label>
          </fieldset>

          <Field id={languageId} label={t.language}>
            <select
              id={languageId}
              className={inputClass}
              value={voice.language}
              disabled={pending}
              onChange={(e) => {
                saveQuietly({ language: e.target.value as VoiceLanguage });
              }}
            >
              {LANGUAGES.map((l) => (
                <option key={l} value={l}>
                  {t.languages[l]}
                </option>
              ))}
            </select>
          </Field>
        </>
      )}

      {error && (
        <p role="alert" className="selectable text-[12px] break-words text-danger">
          {error}
        </p>
      )}
    </div>
  );
}

/** Records a key combination for push-to-talk. Esc cancels. */
function KeyRecorder({ value, onSave }: { value: string; onSave: (accelerator: string) => Promise<void> }) {
  const { voice: t, settings } = useT();
  const [recording, setRecording] = useState(false);
  const [saving, setSaving] = useState(false);
  const [hint, setHint] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const button = useRef<HTMLButtonElement>(null);
  const hintId = useId();

  const stop = () => {
    setRecording(false);
    setHint(null);
  };
  const onKeyDown = (e: React.KeyboardEvent) => {
    if (!recording || saving) return;
    e.preventDefault();
    e.stopPropagation();
    if (isImeKey(e.nativeEvent) || e.repeat) return;
    if (e.key === "Escape") {
      stop();
      return;
    }
    const result = eventToAccelerator(e.nativeEvent, platform(), settings.hotkey);
    if (result.status === "pending") {
      setHint(settings.hotkey.finalKey);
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
          aria-label={t.currentKey(formatShortcut(value, platform()))}
          className="rounded border border-line px-1.5 py-0.5 font-sans text-[12px]"
        >
          {formatShortcut(value, platform())}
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
              setHint(t.recordHint);
              setRecording(true);
            }
          }}
          onKeyDown={onKeyDown}
          onKeyUp={(e) => {
            if (recording) e.preventDefault();
          }}
          onBlur={() => {
            if (recording) stop();
          }}
          className={`${secondaryButton} aria-disabled:opacity-40 ${recording ? "ring-2 ring-accent/60" : ""}`}
        >
          {saving ? settings.hotkey.saving : recording ? settings.hotkey.pressKeys : settings.hotkey.change}
        </button>
      </div>
      <p id={hintId} role="status" className="text-[11px] text-muted empty:hidden">
        {recording ? hint : null}
      </p>
      {error && (
        <p role="alert" className="selectable text-[12px] break-words text-danger">
          {t.keyFailed(error, formatShortcut(value, platform()))}
        </p>
      )}
    </div>
  );
}
