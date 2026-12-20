import { useEffect, useId, useRef, useState } from "react";
import { api, errorMessage } from "../lib/api";
import { isImeKey } from "../lib/ime";
import { endpointHost } from "../lib/providerForm";
import { providerBadge } from "../lib/providers";
import {
  defaultModelProviderExists,
  providerOptions,
  SYSTEM_PROMPT_MAX,
  systemPromptLength,
  validateSystemPrompt,
} from "../lib/settings";
import type {
  AppInfo,
  AppSettings,
  ModelInfo,
  ModelRef,
  ProviderEntry,
  SettingsPatch,
  Theme,
} from "../lib/types";
import { dangerButton, Field, inputClass, secondaryButton } from "./AddProviderForm";
import { ProviderBadge } from "./Badges";
import { HotkeyRecorder } from "./HotkeyRecorder";

interface Props {
  providers: ProviderEntry[];
  settings: AppSettings | null;
  settingsError: string | null;
  info: AppInfo | null;
  /** Unsaved system prompt text from an earlier visit to Settings, or null. */
  systemPromptDraft: string | null;
  onSystemPromptDraft: (draft: string | null) => void;
  onSave: (patch: SettingsPatch) => Promise<AppSettings>;
  onReset: () => Promise<AppSettings>;
}

const THEMES: readonly { value: Theme; label: string }[] = [
  { value: "system", label: "System" },
  { value: "light", label: "Light" },
  { value: "dark", label: "Dark" },
];

const platform = () => (typeof navigator === "undefined" ? "" : navigator.platform);

export function GeneralSection({
  providers,
  settings,
  settingsError,
  info,
  systemPromptDraft,
  onSystemPromptDraft,
  onSave,
  onReset,
}: Props) {
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [confirmReset, setConfirmReset] = useState(false);
  const themeName = useId();
  const cancelReset = useRef<HTMLButtonElement>(null);
  const resetButton = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    if (confirmReset) cancelReset.current?.focus();
  }, [confirmReset]);

  if (!settings) {
    return (
      <p role="alert" className="selectable text-[12px] break-words text-rose-700 dark:text-rose-300">
        Settings are not available{settingsError ? `: ${settingsError}` : "."}
      </p>
    );
  }

  /** Saves one patch; errors are shown and the stored value stays as it was. */
  const save = async (patch: SettingsPatch): Promise<boolean> => {
    setPending(true);
    setError(null);
    try {
      await onSave(patch);
      return true;
    } catch (err: unknown) {
      setError(errorMessage(err));
      return false;
    } finally {
      setPending(false);
    }
  };

  const reset = () => {
    setPending(true);
    setError(null);
    onReset()
      .then(() => {
        setConfirmReset(false);
        resetButton.current?.focus();
      })
      .catch((err: unknown) => setError(errorMessage(err)))
      .finally(() => setPending(false));
  };

  return (
    <div className="flex flex-col gap-4">
      <fieldset className="flex flex-col gap-1.5" aria-busy={pending}>
        <legend className="mb-1 text-[12px] font-semibold">Theme</legend>
        <div className="flex flex-wrap gap-3">
          {THEMES.map((t) => (
            <label key={t.value} className="flex cursor-pointer items-center gap-1.5 text-[12px]">
              <input
                type="radio"
                name={themeName}
                value={t.value}
                checked={settings.theme === t.value}
                aria-disabled={pending || undefined}
                onChange={() => {
                  if (!pending) void save({ theme: t.value });
                }}
                className="size-3 accent-accent"
              />
              {t.label}
            </label>
          ))}
        </div>
        <p className="text-[11px] text-neutral-600 dark:text-neutral-400">
          System follows the operating system and changes with it.
        </p>
      </fieldset>

      <div className="flex flex-col gap-1.5">
        <p className="text-[12px] font-semibold" id={`${themeName}-hotkey`}>
          Global shortcut
        </p>
        <HotkeyRecorder
          value={settings.hotkey}
          platform={platform()}
          info={info}
          onSave={async (hotkey) => {
            setPending(true);
            try {
              await onSave({ hotkey });
            } finally {
              setPending(false);
            }
          }}
        />
        <p className="text-[11px] text-neutral-600 dark:text-neutral-400">
          Shows or hides Sky from any app. It needs Ctrl, Cmd, Alt or Super plus a letter, digit, function or arrow key.
        </p>
      </div>

      <fieldset className="flex flex-col gap-2" aria-busy={pending}>
        <legend className="mb-1 text-[12px] font-semibold">Window and startup</legend>
        <Toggle
          label="Start Sky when I sign in"
          checked={settings.autostart}
          disabled={pending}
          onChange={(autostart) => void save({ autostart })}
        />
        <Toggle
          label="Keep Sky above other windows"
          checked={settings.alwaysOnTop}
          disabled={pending}
          onChange={(alwaysOnTop) => void save({ alwaysOnTop })}
        />
      </fieldset>

      <fieldset className="flex flex-col gap-1.5" aria-busy={pending}>
        <legend className="mb-1 text-[12px] font-semibold">Long chats</legend>
        <Toggle
          label="Summarise earlier messages when the context fills up"
          checked={settings.autoCompress}
          disabled={pending}
          onChange={(autoCompress) => void save({ autoCompress })}
        />
        <p className="text-[11px] text-neutral-600 dark:text-neutral-400">
          Sky asks the same model to summarise the oldest messages before sending. The summary request is a normal
          chat request: with a cloud provider it goes there too. Off: the oldest messages are left out instead.
        </p>
      </fieldset>

      <SystemPromptField
        value={settings.systemPrompt}
        keptDraft={systemPromptDraft}
        onKeepDraft={onSystemPromptDraft}
        disabled={pending}
        onSave={(systemPrompt) => save({ systemPrompt })}
        onSaveQuietly={(systemPrompt) => onSave({ systemPrompt })}
      />

      <DefaultModelPicker
        providers={providers}
        value={settings.defaultChatModel}
        disabled={pending}
        onSave={(defaultChatModel) => save({ defaultChatModel })}
      />

      {error && (
        <p role="alert" className="selectable text-[12px] break-words text-rose-700 dark:text-rose-300">
          {error}
        </p>
      )}

      <div className="flex flex-col gap-2 border-t border-black/5 pt-3 dark:border-white/10">
        {confirmReset ? (
          <div
            role="alertdialog"
            aria-label="Reset settings"
            className="flex flex-col gap-2 text-[12px]"
            onKeyDown={(e) => {
              if (e.key === "Escape" && !pending && !isImeKey(e.nativeEvent)) {
                e.preventDefault(); // close the confirmation first; a second Esc leaves Settings
                setConfirmReset(false);
                resetButton.current?.focus();
              }
            }}
          >
            <p>
              Reset theme, shortcut, startup, window, system prompt and default model settings to their defaults? Providers, API keys and
              installed models are not changed.
            </p>
            <div className="flex justify-end gap-2">
              <button
                ref={cancelReset}
                type="button"
                aria-disabled={pending || undefined}
                onClick={() => {
                  if (pending) return;
                  setConfirmReset(false);
                  resetButton.current?.focus();
                }}
                className={`${secondaryButton} aria-disabled:opacity-40`}
              >
                Cancel
              </button>
              <button
                type="button"
                aria-disabled={pending || undefined}
                onClick={() => {
                  if (!pending) reset();
                }}
                className={`${dangerButton} aria-disabled:opacity-40`}
              >
                Reset
              </button>
            </div>
          </div>
        ) : (
          <div>
            <button
              ref={resetButton}
              type="button"
              aria-disabled={pending || undefined}
              onClick={() => {
                if (!pending) setConfirmReset(true);
              }}
              className={`${secondaryButton} aria-disabled:opacity-40`}
            >
              Reset to defaults
            </button>
          </div>
        )}
      </div>
    </div>
  );
}

/**
 * The system prompt (ADR 0006): sent as the first message of every request when not empty. It is
 * checked here like the backend does (see `validateSystemPrompt`) and the problem is shown under
 * the field; an invalid prompt is never sent to be saved. It is saved when the field loses focus
 * and with the Save button. Leaving Settings never drops an edit: a valid one is saved quietly,
 * one that is invalid (or that the backend refuses) is kept by the app, and the field shows it,
 * with its error, the next time Settings opens.
 */
function SystemPromptField(props: {
  value: string;
  /** Text kept from an earlier visit that could not be saved; null when there is none. */
  keptDraft: string | null;
  onKeepDraft: (draft: string | null) => void;
  disabled: boolean;
  onSave: (systemPrompt: string) => Promise<boolean>;
  /** Saves without touching this component's state (used while it unmounts). */
  onSaveQuietly: (systemPrompt: string) => Promise<unknown>;
}) {
  const { value } = props;
  const [draft, setDraft] = useState(props.keptDraft ?? value);
  const [syncedValue, setSyncedValue] = useState(value);
  const fieldId = useId();
  const saveButton = useRef<HTMLButtonElement>(null);
  // Latest values for the unmount flush below.
  const latest = useRef({ draft, value, props });
  useEffect(() => {
    latest.current = { draft, value, props };
  });
  // A stored change from elsewhere (reset, a save) replaces the draft.
  if (value !== syncedValue) {
    setSyncedValue(value);
    setDraft(value);
  }

  const dirty = draft.trim() !== value.trim();
  const length = systemPromptLength(draft);
  const problem = validateSystemPrompt(draft);

  const save = () => {
    if (!dirty || props.disabled || problem !== null) return;
    const text = draft.trim();
    void props.onSave(text).then((saved) => {
      if (saved) setDraft(text);
    });
  };

  useEffect(
    () => () => {
      const { draft: d, value: v, props: p } = latest.current;
      if (d.trim() === v.trim()) {
        p.onKeepDraft(null);
      } else if (validateSystemPrompt(d) !== null) {
        p.onKeepDraft(d); // invalid: keep it, the error shows when Settings reopens
      } else {
        p.onKeepDraft(null);
        // The backend may still refuse it: then the text is kept like an invalid one.
        void p.onSaveQuietly(d.trim()).catch(() => p.onKeepDraft(d));
      }
    },
    [],
  );

  return (
    <div className="flex flex-col gap-1.5">
      <label htmlFor={fieldId} className="text-[12px] font-semibold">
        System prompt
      </label>
      <p id={`${fieldId}-help`} className="text-[11px] text-neutral-600 dark:text-neutral-400">
        Instructions Sky sends first with every request, to whichever provider you have selected (including cloud
        providers). Leave it empty to send none.
      </p>
      <textarea
        id={fieldId}
        rows={4}
        value={draft}
        aria-describedby={`${fieldId}-help ${fieldId}-count${problem ? ` ${fieldId}-error` : ""}`}
        aria-invalid={problem !== null || undefined}
        onChange={(e) => setDraft(e.target.value)}
        onBlur={(e) => {
          // Clicking Save blurs the field first; let the button do the saving.
          if (e.relatedTarget !== saveButton.current) save();
        }}
        className={`${inputClass} selectable resize-y`}
      />
      {problem && (
        <p id={`${fieldId}-error`} role="alert" className="selectable text-[11px] break-words text-rose-700 dark:text-rose-300">
          {problem} It is not saved while this is the case.
        </p>
      )}
      <div className="flex items-center justify-between gap-2">
        <span
          id={`${fieldId}-count`}
          className={`text-[11px] ${length > SYSTEM_PROMPT_MAX ? "text-rose-700 dark:text-rose-300" : "text-neutral-600 dark:text-neutral-400"}`}
        >
          {length} / {SYSTEM_PROMPT_MAX} characters{dirty ? " · not saved" : ""}
        </span>
        <button
          ref={saveButton}
          type="button"
          disabled={!dirty || problem !== null}
          aria-disabled={props.disabled || undefined}
          onClick={save}
          className={`${secondaryButton} disabled:opacity-40`}
        >
          Save
        </button>
      </div>
    </div>
  );
}

/** `disabled` is only advertised (aria-disabled) and ignored: a focused switch must keep focus while saving. */
function Toggle(props: { label: string; checked: boolean; disabled: boolean; onChange: (checked: boolean) => void }) {
  return (
    <label className="flex cursor-pointer items-center gap-2 text-[12px]">
      <input
        type="checkbox"
        role="switch"
        checked={props.checked}
        aria-disabled={props.disabled || undefined}
        onChange={(e) => {
          if (!props.disabled) props.onChange(e.target.checked);
        }}
        className="size-3.5 accent-accent"
      />
      {props.label}
    </label>
  );
}

type ModelLoad =
  | { providerId: string; models: ModelInfo[]; error: null }
  | { providerId: string; models: null; error: string };

/**
 * Chooses the model Sky starts with. Models are read from the chosen provider when the user picks
 * it (and for a local saved default); a hosted provider is never queried unasked.
 */
function DefaultModelPicker(props: {
  providers: ProviderEntry[];
  value: ModelRef | null;
  disabled: boolean;
  onSave: (ref: ModelRef | null) => Promise<boolean>;
}) {
  const { providers, value } = props;
  const exists = defaultModelProviderExists(value, providers);
  const savedProvider = exists && value ? providers.find((p) => p.id === value.providerId) : undefined;
  // What the saved setting says; the local choice below follows it whenever it changes (a save,
  // a reset, a removed provider) and otherwise belongs to the user.
  const savedKey = savedProvider && value ? `${value.providerId}\n${value.modelId}` : "";
  const [syncedKey, setSyncedKey] = useState(savedKey);
  const [selectedState, setSelected] = useState<string>(savedProvider?.id ?? "");
  // The provider whose models are (to be) loaded; null until needed.
  const [wantedState, setWanted] = useState<string | null>(savedProvider?.kind === "local" ? savedProvider.id : null);
  const [load, setLoad] = useState<ModelLoad | null>(null);
  const [retryTick, setRetryTick] = useState(0);
  const providerField = useId();
  const modelField = useId();
  // A provider that was removed meanwhile is no longer a choice.
  const selected = providers.some((p) => p.id === selectedState) ? selectedState : "";
  if (savedKey !== syncedKey) {
    setSyncedKey(savedKey);
    // Saving a model of the provider that is shown already keeps its loaded list.
    if ((savedProvider?.id ?? "") !== selected) {
      setSelected(savedProvider?.id ?? "");
      setWanted(savedProvider?.kind === "local" ? savedProvider.id : null);
      setLoad(null);
    }
  }
  const wanted = providers.some((p) => p.id === wantedState) ? wantedState : null;
  const wantedEndpoint = providers.find((p) => p.id === wanted)?.endpoint ?? "";

  useEffect(() => {
    if (wanted === null) return;
    let cancelled = false;
    api
      .listModels(wanted)
      .then((models) => {
        if (!cancelled) setLoad({ providerId: wanted, models, error: null });
      })
      .catch((err: unknown) => {
        if (!cancelled) setLoad({ providerId: wanted, models: null, error: errorMessage(err) });
      });
    return () => {
      cancelled = true;
    };
    // The endpoint is a dependency: an edited address means another server to list.
  }, [wanted, wantedEndpoint, retryTick]);

  const provider = providers.find((p) => p.id === selected);
  const loadForSelected = load?.providerId === selected ? load : null;
  const loading = wanted === selected && selected !== "" && loadForSelected === null;
  const options = providerOptions(providers, (p) => providerBadge(p)?.label ?? null);
  const savedModelForSelected = value && value.providerId === selected ? value.modelId : "";
  const listed = loadForSelected?.models ?? [];
  const savedUnlisted = savedModelForSelected !== "" && !listed.some((m) => m.id === savedModelForSelected);
  const savedLabel = loadForSelected?.models ? `${savedModelForSelected} (not available)` : savedModelForSelected;
  const host = provider ? endpointHost(provider.endpoint) : null;
  // Controls stay focusable while a save runs; they only ignore input (aria-disabled).
  const busy = props.disabled;

  const chooseProvider = (id: string) => {
    if (busy) return;
    setSelected(id);
    setLoad(null);
    if (id === "") {
      setWanted(null);
      if (value) void props.onSave(null);
    } else {
      setWanted(id);
    }
  };

  return (
    <div className="flex flex-col gap-2">
      <p className="text-[12px] font-semibold">Default chat model</p>
      <p className="text-[11px] text-neutral-600 dark:text-neutral-400">
        Sky starts with this model selected. Without one it picks a local provider and the model you used last.
      </p>
      {value && !exists && (
        <p role="status" className="text-[11px] text-amber-800 dark:text-amber-300">
          The saved default ({value.modelId}) belongs to a provider that no longer exists, so Sky ignores it.
          <button
            type="button"
            aria-disabled={busy || undefined}
            onClick={() => {
              if (!busy) void props.onSave(null);
            }}
            className="ml-1 underline focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none"
          >
            Clear it
          </button>
        </p>
      )}
      <Field id={providerField} label="Provider">
        <div className="flex items-center gap-2">
          <select
            id={providerField}
            value={selected}
            aria-disabled={busy || undefined}
            onChange={(e) => chooseProvider(e.target.value)}
            className={`${inputClass} min-w-0 flex-1`}
          >
            <option value="">Automatic</option>
            {options.local.length > 0 && (
              <optgroup label="Local">
                {options.local.map((o) => (
                  <option key={o.id} value={o.id}>
                    {o.label}
                  </option>
                ))}
              </optgroup>
            )}
            {options.remote.length > 0 && (
              <optgroup label="Cloud and network">
                {options.remote.map((o) => (
                  <option key={o.id} value={o.id}>
                    {o.label}
                  </option>
                ))}
              </optgroup>
            )}
          </select>
          {provider && <ProviderBadge provider={provider} />}
        </div>
      </Field>
      {provider && (
        <Field id={modelField} label="Model">
          <select
            id={modelField}
            value={savedModelForSelected}
            aria-disabled={busy || loading || undefined}
            onChange={(e) => {
              if (busy || loading) return;
              if (e.target.value !== "") void props.onSave({ providerId: provider.id, modelId: e.target.value });
            }}
            className={inputClass}
          >
            {savedModelForSelected === "" && (
              <option value="">{loading ? "Loading models…" : "Choose a model"}</option>
            )}
            {savedUnlisted && <option value={savedModelForSelected}>{savedLabel}</option>}
            {listed.map((m) => (
              <option key={m.id} value={m.id}>
                {m.displayName}
              </option>
            ))}
          </select>
          {wanted !== selected && (
            <button
              type="button"
              aria-disabled={busy || undefined}
              onClick={() => {
                if (!busy) setWanted(selected);
              }}
              className={`${secondaryButton} self-start aria-disabled:opacity-40`}
            >
              Load models from {provider.name}
            </button>
          )}
          {loadForSelected?.error && (
            <span role="alert" className="selectable flex flex-col items-start gap-1 text-[11px] break-words text-rose-700 dark:text-rose-300">
              {loadForSelected.error}
              <button
                type="button"
                onClick={() => {
                  setLoad(null);
                  setRetryTick((t) => t + 1);
                }}
                className={secondaryButton}
              >
                Retry
              </button>
            </span>
          )}
          {loadForSelected?.models?.length === 0 && (
            <span role="status" className="text-[11px] text-neutral-600 dark:text-neutral-400">
              This provider lists no models.
            </span>
          )}
        </Field>
      )}
      {provider?.kind === "remote" && (
        <p className="text-[11px] text-amber-800 dark:text-amber-300">
          With this default, Sky starts with {provider.name} selected, and messages you send go to{" "}
          {host ?? "the address you configured"}. You are choosing this explicitly.
        </p>
      )}
    </div>
  );
}
