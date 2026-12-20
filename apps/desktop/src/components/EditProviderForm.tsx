import { useEffect, useId, useRef, useState } from "react";
import { formatError } from "../lib/errors";
import { isImeKey } from "../lib/ime";
import {
  buildUpdateRequest,
  consentText,
  editDefaults,
  endpointHost,
  isInsecureHttp,
  updateEditForm,
  validateEditForm,
  type EditForm,
} from "../lib/providerForm";
import type { ProviderEntry, ProviderKind, UpdateProviderArgs } from "../lib/types";
import { InsecureTransportWarning } from "./Badges";
import { Field, inputClass, primaryButton, secondaryButton } from "./AddProviderForm";

interface Props {
  provider: ProviderEntry;
  /** Kind of the provider's preset; a local preset pointed at another machine becomes remote. */
  presetKind: ProviderKind;
  /** Resolves when the provider was updated; rejects with the backend error. */
  onSubmit: (args: UpdateProviderArgs) => Promise<void>;
  onCancel: () => void;
}

/** Edits name and base URL of a configured provider (`update_provider`). */
export function EditProviderForm({ provider, presetKind, onSubmit, onCancel }: Props) {
  const [form, setForm] = useState<EditForm>(() => editDefaults(provider));
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const first = useRef<HTMLInputElement>(null);
  const ids = { name: useId(), url: useId(), consent: useId(), lock: useId() };
  const locked = provider.endpointLocked;

  useEffect(() => {
    first.current?.focus();
  }, []);

  const validation = validateEditForm(provider, presetKind, form);
  const host = endpointHost(form.baseUrl);
  const patch = (change: Partial<EditForm>) => {
    setForm((f) => updateEditForm(f, change));
  };

  const submit = () => {
    if (!validation.canSubmit || pending) return;
    setError(null);
    setPending(true);
    onSubmit(buildUpdateRequest(provider, form))
      .catch((err: unknown) => {
        setError(formatError(err));
      })
      .finally(() => setPending(false));
  };

  return (
    <form
      aria-label={`Edit ${provider.name}`}
      className="flex flex-col gap-3 rounded-lg border border-black/10 p-3 dark:border-white/15"
      onSubmit={(e) => {
        e.preventDefault();
        submit();
      }}
      onKeyDown={(e) => {
        // Keys that belong to an input method (candidate list, composition) are not ours.
        if (isImeKey(e.nativeEvent)) {
          if (e.key === "Enter") e.preventDefault(); // no implicit submit while confirming a candidate
          return;
        }
        if (e.key === "Escape") {
          e.preventDefault(); // close the form first; a second Esc leaves Settings
          if (!pending) onCancel();
        }
      }}
    >
      <Field id={ids.name} label="Name">
        <input
          id={ids.name}
          ref={first}
          type="text"
          value={form.name}
          readOnly={pending}
          aria-disabled={pending || undefined}
          onChange={(e) => {
            if (!pending) patch({ name: e.target.value });
          }}
          className={inputClass}
        />
      </Field>
      <Field id={ids.url} label="Base URL">
        <input
          id={ids.url}
          type="url"
          inputMode="url"
          spellCheck={false}
          autoComplete="off"
          value={form.baseUrl}
          readOnly={locked || pending}
          aria-disabled={locked || pending || undefined}
          aria-describedby={locked ? ids.lock : undefined}
          onChange={(e) => {
            if (!locked && !pending) patch({ baseUrl: e.target.value });
          }}
          className={`${inputClass} selectable ${locked ? "opacity-70" : ""}`}
        />
        {locked && (
          <span id={ids.lock} className="text-[11px] text-neutral-600 dark:text-neutral-400">
            Set by SKY_OLLAMA_URL. Unset that variable to change the address here.
          </span>
        )}
      </Field>
      {isInsecureHttp(form.baseUrl) && <InsecureTransportWarning host={host} />}
      {validation.consentRequired && (
        <label
          htmlFor={ids.consent}
          className="flex items-start gap-2 rounded-lg bg-amber-50 p-2 text-[12px] leading-relaxed text-amber-900 dark:bg-amber-400/10 dark:text-amber-200"
        >
          <input
            id={ids.consent}
            type="checkbox"
            checked={form.consent}
            aria-disabled={pending || undefined}
            onChange={(e) => {
              if (!pending) patch({ consent: e.target.checked });
            }}
            className="mt-0.5 size-3.5 shrink-0 accent-accent"
          />
          <span>{consentText(host, true)}</span>
        </label>
      )}
      {validation.errors.length > 0 && (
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
        <button
          type="button"
          onClick={() => {
            if (!pending) onCancel();
          }}
          aria-disabled={pending || undefined}
          className={`${secondaryButton} aria-disabled:opacity-40`}
        >
          Cancel
        </button>
        <button
          type="submit"
          disabled={!validation.canSubmit}
          aria-disabled={pending || undefined}
          className={`${primaryButton} aria-disabled:opacity-30`}
        >
          {pending ? "Saving…" : "Save changes"}
        </button>
      </div>
    </form>
  );
}
