import { useEffect, useId, useRef, useState } from "react";
import { api, errorMessage } from "../lib/api";
import { isImeKey } from "../lib/ime";
import { endpointHost } from "../lib/providerForm";
import { newlyReachable, presetName } from "../lib/providers";
import type {
  AddProviderArgs,
  DiscoveredProvider,
  ProviderEntry,
  ProviderPreset,
  ProviderStatus,
  UpdateProviderArgs,
} from "../lib/types";
import { AddProviderForm, inputClass, primaryButton, secondaryButton } from "./AddProviderForm";
import { InsecureTransportWarning, ProviderBadge } from "./Badges";
import { EditProviderForm } from "./EditProviderForm";

interface Props {
  providers: ProviderEntry[];
  /** Re-reads the provider list in the app after any change. */
  onChanged: () => Promise<void>;
  /** Called after a provider was removed, so the app can forget its remembered model. */
  onRemoved: (providerId: string) => void;
}

export function ProvidersSection({ providers, onChanged, onRemoved }: Props) {
  const [presets, setPresets] = useState<ProviderPreset[]>([]);
  const [presetError, setPresetError] = useState<string | null>(null);
  const [adding, setAdding] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [detecting, setDetecting] = useState(false);
  const [found, setFound] = useState<DiscoveredProvider[] | null>(null);
  const addButton = useRef<HTMLButtonElement>(null);
  const detectButton = useRef<HTMLButtonElement>(null);
  // Discovered servers being added, by key; a second click on the same Add is ignored.
  const addingKeys = useRef(new Set<string>());
  const [addingFound, setAddingFound] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    api
      .listProviderPresets()
      .then((list) => {
        if (!cancelled) setPresets(list);
      })
      .catch((err: unknown) => {
        if (!cancelled) setPresetError(errorMessage(err));
      });
    return () => {
      cancelled = true;
    };
  }, []);

  const add = async (args: AddProviderArgs) => {
    const entry = await api.addProvider(args);
    await onChanged();
    setAdding(false);
    setNotice(`Added ${entry.name}. Choose it in the model picker to use it.`);
    addButton.current?.focus();
  };

  const detect = () => {
    setDetecting(true);
    setError(null);
    setNotice(null);
    api
      .discoverLocalProviders()
      .then(setFound)
      .catch((err: unknown) => setError(errorMessage(err)))
      .finally(() => setDetecting(false));
  };

  const addDiscovered = (d: DiscoveredProvider) => {
    const key = `${d.preset}:${d.baseUrl}`;
    if (addingKeys.current.has(key)) return;
    addingKeys.current.add(key);
    setAddingFound(key);
    setError(null);
    api
      .addProvider({ preset: d.preset, baseUrl: d.baseUrl, confirmRemote: false })
      .then(async (entry) => {
        await onChanged();
        setNotice(`Added ${entry.name}. Choose it in the model picker to use it.`);
        // The row that held focus is gone now.
        detectButton.current?.focus();
      })
      .catch((err: unknown) => setError(errorMessage(err)))
      .finally(() => {
        addingKeys.current.delete(key);
        setAddingFound((cur) => (cur === key ? null : cur));
      });
  };

  const candidates = found ? newlyReachable(found, providers) : [];

  return (
    <div className="flex flex-col gap-3">
      <ul aria-label="Configured providers" className="flex flex-col gap-2">
        {providers.map((p) => (
          <ProviderRow
            key={p.id}
            provider={p}
            presets={presets}
            onChanged={onChanged}
            onRemoved={onRemoved}
            onNotice={setNotice}
          />
        ))}
      </ul>
      {providers.length === 0 && (
        <p className="text-[12px] text-neutral-600 dark:text-neutral-400">No providers configured.</p>
      )}
      <div className="flex flex-wrap gap-2">
        <button
          ref={addButton}
          type="button"
          disabled={presets.length === 0}
          aria-expanded={adding}
          onClick={() => {
            setAdding((v) => !v);
            setNotice(null);
          }}
          className={primaryButton}
        >
          Add provider
        </button>
        <button
          ref={detectButton}
          type="button"
          aria-disabled={detecting || undefined}
          onClick={() => {
            if (!detecting) detect();
          }}
          className={`${secondaryButton} aria-disabled:opacity-40`}
        >
          {detecting ? "Detecting…" : "Detect local servers"}
        </button>
      </div>
      {presetError && (
        <p role="alert" className="selectable text-[12px] break-words text-rose-700 dark:text-rose-300">
          {presetError}
        </p>
      )}
      {adding && (
        <AddProviderForm
          presets={presets}
          onSubmit={add}
          onCancel={() => {
            setAdding(false);
            addButton.current?.focus();
          }}
        />
      )}
      {found && (
        <div role="status" className="flex flex-col gap-2 text-[12px]">
          {candidates.length === 0 ? (
            <p className="text-neutral-600 dark:text-neutral-400">
              No new local servers found on their default ports.
            </p>
          ) : (
            <>
              <p className="font-medium">Found local servers:</p>
              <ul className="flex flex-col gap-1">
                {candidates.map((d) => (
                  <li key={`${d.preset}:${d.baseUrl}`} className="flex items-center gap-2">
                    <span className="min-w-0 flex-1 break-all">
                      {presetName(presets, d.preset)} <span className="text-neutral-600 dark:text-neutral-400">{d.baseUrl}</span>
                    </span>
                    <button
                      type="button"
                      aria-disabled={addingFound === `${d.preset}:${d.baseUrl}` || undefined}
                      onClick={() => addDiscovered(d)}
                      aria-label={`Add ${presetName(presets, d.preset)} at ${d.baseUrl}`}
                      className={`${secondaryButton} aria-disabled:opacity-40`}
                    >
                      {addingFound === `${d.preset}:${d.baseUrl}` ? "Adding…" : "Add"}
                    </button>
                  </li>
                ))}
              </ul>
            </>
          )}
        </div>
      )}
      <div aria-live="polite" className="empty:hidden">
        {notice && <p className="text-[12px] text-emerald-700 dark:text-emerald-300">{notice}</p>}
      </div>
      {error && (
        <p role="alert" className="selectable text-[12px] break-words text-rose-700 dark:text-rose-300">
          {error}
        </p>
      )}
    </div>
  );
}

type Mode = "idle" | "confirmRemove" | "confirmClearKey" | "editKey" | "edit";

function keyStatus(p: ProviderEntry): string {
  if (p.hasApiKey) return "API key stored in the OS credential store";
  return p.requiresApiKey ? "No API key: add one to use this provider" : "No API key (not required)";
}

function ProviderRow(props: {
  provider: ProviderEntry;
  presets: ProviderPreset[];
  onChanged: () => Promise<void>;
  onRemoved: (id: string) => void;
  onNotice: (message: string | null) => void;
}) {
  const { provider: p } = props;
  const [mode, setMode] = useState<Mode>("idle");
  const [busy, setBusy] = useState(false);
  const [test, setTest] = useState<ProviderStatus | "testing" | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [newKey, setNewKey] = useState("");
  const keyId = useId();
  const cancelRef = useRef<HTMLButtonElement>(null);
  const keyInput = useRef<HTMLInputElement>(null);
  const removeButton = useRef<HTMLButtonElement>(null);
  const keyButton = useRef<HTMLButtonElement>(null);
  const editButton = useRef<HTMLButtonElement>(null);

  // Where focus goes when an inline editor closes: back to the button that opened it.
  const returnTo = useRef<"remove" | "key" | "edit" | null>(null);
  const closeEditor = () => {
    returnTo.current =
      mode === "edit" ? "edit" : mode === "editKey" || mode === "confirmClearKey" ? "key" : "remove";
    setNewKey("");
    setMode("idle");
  };

  useEffect(() => {
    if (mode === "confirmRemove" || mode === "confirmClearKey") cancelRef.current?.focus();
    if (mode === "editKey") keyInput.current?.focus();
    if (mode === "idle" && returnTo.current) {
      const target = { key: keyButton, edit: editButton, remove: removeButton }[returnTo.current];
      target.current?.focus();
      returnTo.current = null;
    }
  }, [mode]);

  const run = async (action: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    try {
      await action();
    } catch (err: unknown) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  const runTest = () => {
    setTest("testing");
    setError(null);
    api
      .providerStatus(p.id)
      .then(setTest)
      .catch((err: unknown) => {
        setTest(null);
        setError(errorMessage(err));
      });
  };

  const remove = () =>
    run(async () => {
      await api.removeProvider(p.id);
      props.onRemoved(p.id);
      await props.onChanged();
    });

  const presetKind = props.presets.find((x) => x.preset === p.preset)?.kind ?? p.kind;

  const saveEdit = async (args: UpdateProviderArgs) => {
    const entry = await api.updateProvider(args);
    await props.onChanged();
    props.onNotice(`Saved ${entry.name}.`);
    closeEditor();
  };

  const saveKey = (apiKey: string) => {
    // Hand the key over and drop it from state immediately; it is never shown again.
    setNewKey("");
    return run(async () => {
      await api.setApiKey(p.id, apiKey);
      await props.onChanged();
      props.onNotice(apiKey === "" ? `Removed the key of ${p.name}.` : `Saved the key of ${p.name}.`);
      closeEditor();
    });
  };

  const escape = (e: React.KeyboardEvent) => {
    if (e.key === "Escape" && !e.defaultPrevented && !isImeKey(e.nativeEvent) && mode !== "idle") {
      e.preventDefault(); // close the inline editor first; a second Esc leaves Settings
      closeEditor();
    }
  };

  return (
    <li
      aria-label={p.name}
      onKeyDown={escape}
      className="flex flex-col gap-2 rounded-xl border border-black/10 p-3 dark:border-white/15"
    >
      <div className="flex items-center gap-2">
        <span className="min-w-0 flex-1 truncate text-[13px] font-medium">{p.name}</span>
        {p.kind === "remote" ? (
          <ProviderBadge provider={p} />
        ) : (
          <span className="rounded-full bg-black/5 px-1.5 py-px text-[10px] leading-4 font-medium dark:bg-white/10">
            Local
          </span>
        )}
      </div>
      <dl className="selectable grid grid-cols-[auto_1fr] gap-x-2 gap-y-0.5 text-[11px] text-neutral-600 dark:text-neutral-400">
        <dt>Type</dt>
        <dd>{presetName(props.presets, p.preset)}</dd>
        <dt>Endpoint</dt>
        <dd className="break-all">{p.endpoint}</dd>
        <dt>Key</dt>
        <dd>{keyStatus(p)}</dd>
      </dl>
      {p.insecureTransport && <InsecureTransportWarning host={endpointHost(p.endpoint)} />}
      {test !== null && (
        <p role="status" className="selectable text-[12px] break-words">
          {test === "testing"
            ? "Testing…"
            : test.state === "available"
              ? `Reachable${test.version ? ` (version ${test.version})` : ""}.`
              : `Unavailable: ${test.reason}`}
        </p>
      )}
      {error && (
        <p role="alert" className="selectable text-[12px] break-words text-rose-700 dark:text-rose-300">
          {error}
        </p>
      )}
      {mode === "edit" && (
        <EditProviderForm provider={p} presetKind={presetKind} onSubmit={saveEdit} onCancel={closeEditor} />
      )}
      {mode === "editKey" && (
        <form
          className="flex flex-col gap-2"
          onSubmit={(e) => {
            e.preventDefault();
            if (newKey.trim() !== "") void saveKey(newKey.trim());
          }}
        >
          <label htmlFor={keyId} className="text-[12px] font-medium">
            New API key for {p.name}
          </label>
          <input
            id={keyId}
            ref={keyInput}
            type="password"
            autoComplete="off"
            spellCheck={false}
            value={newKey}
            readOnly={busy}
            aria-disabled={busy || undefined}
            onChange={(e) => {
              if (!busy) setNewKey(e.target.value);
            }}
            onKeyDown={(e) => {
              // The Enter that confirms an IME candidate must not submit the form.
              if (e.key === "Enter" && isImeKey(e.nativeEvent)) e.preventDefault();
            }}
            className={`${inputClass} selectable`}
          />
          <div className="flex flex-wrap justify-end gap-2">
            {p.hasApiKey && (
              <button
                type="button"
                disabled={busy}
                onClick={() => {
                  setNewKey("");
                  setMode("confirmClearKey");
                }}
                className={secondaryButton}
              >
                Clear key
              </button>
            )}
            <button
              type="button"
              disabled={busy}
              onClick={closeEditor}
              className={secondaryButton}
            >
              Cancel
            </button>
            <button type="submit" disabled={busy || newKey.trim() === ""} className={primaryButton}>
              Save key
            </button>
          </div>
        </form>
      )}
      {mode === "confirmRemove" && (
        <div role="alertdialog" aria-label={`Remove ${p.name}`} className="flex flex-col gap-2 text-[12px]">
          <p>Remove {p.name}{p.hasApiKey ? " and delete its stored API key" : ""}?</p>
          <div className="flex justify-end gap-2">
            <button
              ref={cancelRef}
              type="button"
              disabled={busy}
              onClick={closeEditor}
              className={secondaryButton}
            >
              Cancel
            </button>
            <button
              type="button"
              disabled={busy}
              onClick={() => void remove()}
              className="rounded-full bg-rose-700 px-3 py-1 text-[12px] text-white hover:opacity-80 focus-visible:ring-2 focus-visible:ring-rose-400 focus-visible:outline-none disabled:opacity-40"
            >
              Remove
            </button>
          </div>
        </div>
      )}
      {mode === "confirmClearKey" && (
        <div role="alertdialog" aria-label={`Clear key of ${p.name}`} className="flex flex-col gap-2 text-[12px]">
          <p>Delete the stored API key of {p.name}? It stops working until you set a new key.</p>
          <div className="flex justify-end gap-2">
            <button ref={cancelRef} type="button" disabled={busy} onClick={closeEditor} className={secondaryButton}>
              Cancel
            </button>
            <button
              type="button"
              disabled={busy}
              onClick={() => void saveKey("")}
              className="rounded-full bg-rose-700 px-3 py-1 text-[12px] text-white hover:opacity-80 focus-visible:ring-2 focus-visible:ring-rose-400 focus-visible:outline-none disabled:opacity-40"
            >
              Clear key
            </button>
          </div>
        </div>
      )}
      {mode === "idle" && (
        <div className="flex flex-wrap gap-2">
          <button
            type="button"
            disabled={busy || test === "testing"}
            onClick={runTest}
            aria-label={`Test ${p.name}`}
            className={secondaryButton}
          >
            Test
          </button>
          <button
            ref={editButton}
            type="button"
            disabled={busy}
            onClick={() => {
              props.onNotice(null);
              setMode("edit");
            }}
            aria-label={`Edit ${p.name}`}
            className={secondaryButton}
          >
            Edit
          </button>
          {(p.requiresApiKey || p.hasApiKey || p.preset === "custom") && (
            <button
              ref={keyButton}
              type="button"
              disabled={busy}
              onClick={() => setMode("editKey")}
              aria-label={`${p.hasApiKey ? "Update" : "Set"} API key for ${p.name}`}
              className={secondaryButton}
            >
              {p.hasApiKey ? "Update key" : "Set key"}
            </button>
          )}
          <button
            ref={removeButton}
            type="button"
            disabled={busy || !p.removable}
            title={p.removable ? undefined : "This provider is built in and cannot be removed"}
            onClick={() => setMode("confirmRemove")}
            aria-label={`Remove ${p.name}`}
            className={secondaryButton}
          >
            Remove
          </button>
        </div>
      )}
    </li>
  );
}
