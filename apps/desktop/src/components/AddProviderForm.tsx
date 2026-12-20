import { useEffect, useId, useRef, useState } from "react";
import {
  buildAddRequest,
  consentText,
  endpointHost,
  formDefaults,
  isInsecureHttp,
  updateForm,
  validateAddForm,
  type AddForm,
} from "../lib/providerForm";
import { formatError } from "../lib/errors";
import { InsecureTransportWarning } from "./Badges";
import { groupByKind } from "../lib/providers";
import type { AddProviderArgs, PresetId, ProviderPreset } from "../lib/types";

interface Props {
  presets: ProviderPreset[];
  /** Resolves when the provider was added; rejects with the backend error. */
  onSubmit: (args: AddProviderArgs) => Promise<void>;
  onCancel: () => void;
}

export function AddProviderForm({ presets, onSubmit, onCancel }: Props) {
  const [presetId, setPresetId] = useState<PresetId | "">(presets[0]?.preset ?? "");
  const preset = presets.find((p) => p.preset === presetId);
  const [form, setForm] = useState<AddForm>(() => (presets[0] ? formDefaults(presets[0]) : emptyForm));
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const first = useRef<HTMLSelectElement>(null);
  const ids = { preset: useId(), name: useId(), url: useId(), key: useId(), consent: useId(), hint: useId() };
  const groups = groupByKind(presets);

  useEffect(() => {
    first.current?.focus();
  }, []);

  if (!preset) {
    return <p className="text-[12px] text-neutral-600 dark:text-neutral-400">No provider presets available.</p>;
  }

  const validation = validateAddForm(preset, form);
  const host = endpointHost(form.baseUrl);
  const showKey = preset.requiresApiKey || preset.preset === "custom";
  const patch = (next: Partial<AddForm>) => {
    setForm((f) => updateForm(f, next));
  };

  const submit = () => {
    if (!validation.canSubmit || pending) return;
    const args = buildAddRequest(preset, form);
    setError(null);
    setPending(true);
    // The key is dropped from state as soon as it has been handed over.
    patch({ apiKey: "" });
    onSubmit(args)
      .catch((err: unknown) => {
        setError(formatError(err));
      })
      .finally(() => setPending(false));
  };

  return (
    <form
      aria-label="Add provider"
      className="flex flex-col gap-3 rounded-xl border border-black/10 p-3 dark:border-white/15"
      onSubmit={(e) => {
        e.preventDefault();
        submit();
      }}
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          e.preventDefault(); // close the form first; a second Esc leaves Settings
          if (!pending) onCancel(); // a request in flight cannot be abandoned half way
        }
      }}
    >
      <Field id={ids.preset} label="Provider type">
        <select
          ref={first}
          id={ids.preset}
          value={presetId}
          disabled={pending}
          onChange={(e) => {
            const next = presets.find((p) => p.preset === e.target.value);
            if (!next) return;
            setPresetId(next.preset);
            setForm(formDefaults(next));
            setError(null);
          }}
          className={inputClass}
        >
          <optgroup label="Local">
            {groups.local.map((p) => (
              <option key={p.preset} value={p.preset}>
                {p.name}
              </option>
            ))}
          </optgroup>
          <optgroup label="Cloud">
            {groups.remote.map((p) => (
              <option key={p.preset} value={p.preset}>
                {p.name}
              </option>
            ))}
          </optgroup>
        </select>
      </Field>
      <Field id={ids.name} label="Name (optional)">
        <input
          id={ids.name}
          type="text"
          value={form.name}
          placeholder={preset.name}
          disabled={pending}
          onChange={(e) => patch({ name: e.target.value })}
          className={inputClass}
        />
      </Field>
      <Field id={ids.url} label={preset.defaultBaseUrl === null ? "Base URL (required)" : "Base URL"}>
        <input
          id={ids.url}
          type="url"
          inputMode="url"
          spellCheck={false}
          autoComplete="off"
          value={form.baseUrl}
          placeholder="https://host/v1"
          disabled={pending}
          onChange={(e) => patch({ baseUrl: e.target.value })}
          className={`${inputClass} selectable`}
        />
      </Field>
      {isInsecureHttp(form.baseUrl) && <InsecureTransportWarning host={host} />}
      {showKey && (
        <Field id={ids.key} label={preset.requiresApiKey ? "API key" : "API key (optional)"}>
          <input
            id={ids.key}
            type="password"
            autoComplete="off"
            spellCheck={false}
            value={form.apiKey}
            disabled={pending}
            aria-describedby={ids.hint}
            onChange={(e) => patch({ apiKey: e.target.value })}
            className={`${inputClass} selectable`}
          />
          <span id={ids.hint} className="text-[11px] text-neutral-600 dark:text-neutral-400">
            Stored in the operating system's credential store. Sky never shows it again.
          </span>
        </Field>
      )}
      {validation.consentRequired && (
        <label
          htmlFor={ids.consent}
          className="flex items-start gap-2 rounded-lg bg-amber-50 p-2 text-[12px] leading-relaxed text-amber-900 dark:bg-amber-400/10 dark:text-amber-200"
        >
          <input
            id={ids.consent}
            type="checkbox"
            checked={form.consent}
            disabled={pending}
            onChange={(e) => patch({ consent: e.target.checked })}
            className="mt-0.5 size-3.5 shrink-0 accent-accent"
          />
          <span>{consentText(host)}</span>
        </label>
      )}
      {form.baseUrl.trim() !== "" && validation.errors.length > 0 && (
        <ul className="text-[11px] text-rose-700 dark:text-rose-300">
          {validation.errors.map((message) => (
            <li key={message}>{message}</li>
          ))}
        </ul>
      )}
      {error && (
        <p role="alert" className="selectable text-[12px] break-words text-rose-700 dark:text-rose-300">
          {error}
        </p>
      )}
      <div className="flex justify-end gap-2">
        <button type="button" onClick={onCancel} disabled={pending} className={secondaryButton}>
          Cancel
        </button>
        <button type="submit" disabled={!validation.canSubmit || pending} className={primaryButton}>
          {pending ? "Adding…" : "Add provider"}
        </button>
      </div>
    </form>
  );
}

const emptyForm: AddForm = { name: "", baseUrl: "", apiKey: "", consent: false };

export function Field(props: { id: string; label: string; children: React.ReactNode }) {
  return (
    <div className="flex flex-col gap-1">
      <label htmlFor={props.id} className="text-[12px] font-medium">
        {props.label}
      </label>
      {props.children}
    </div>
  );
}

export const inputClass =
  "rounded-lg border border-black/10 bg-white px-2 py-1.5 text-[12px] outline-none focus-visible:ring-2 focus-visible:ring-accent/50 disabled:opacity-50 dark:border-white/15 dark:bg-neutral-800";
export const secondaryButton =
  "rounded-full border border-black/10 px-3 py-1 text-[12px] hover:bg-black/5 focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none disabled:opacity-40 dark:border-white/15 dark:hover:bg-white/10";
export const primaryButton =
  "rounded-full bg-neutral-900 px-3 py-1 text-[12px] text-white hover:opacity-80 focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:ring-offset-2 focus-visible:outline-none disabled:opacity-30 dark:bg-white dark:text-neutral-900";
export const dangerButton =
  "rounded-full bg-rose-700 px-3 py-1 text-[12px] text-white hover:opacity-80 focus-visible:ring-2 focus-visible:ring-rose-400 focus-visible:outline-none disabled:opacity-40";
