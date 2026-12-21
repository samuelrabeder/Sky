import { useEffect, useId, useRef, useState } from "react";
import { useT, type Catalog } from "../i18n";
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
  const t = useT().providers;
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
    setNotice(t.added(entry.name));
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
        setNotice(t.added(entry.name));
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
      <ul aria-label={t.listLabel} className="flex flex-col gap-2">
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
        <p className="text-[12px] text-muted">{t.none}</p>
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
          {t.add}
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
          {detecting ? t.detecting : t.detect}
        </button>
      </div>
      {presetError && (
        <p role="alert" className="selectable text-[12px] break-words text-danger">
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
            <p className="text-muted">{t.noneFound}</p>
          ) : (
            <>
              <p className="font-medium">{t.found}</p>
              <ul className="flex flex-col gap-1">
                {candidates.map((d) => (
                  <li key={`${d.preset}:${d.baseUrl}`} className="flex items-center gap-2">
                    <span className="min-w-0 flex-1 break-all">
                      {presetName(presets, d.preset)} <span className="text-muted">{d.baseUrl}</span>
                    </span>
                    <button
                      type="button"
                      aria-disabled={addingFound === `${d.preset}:${d.baseUrl}` || undefined}
                      onClick={() => addDiscovered(d)}
                      aria-label={t.addFoundLabel(presetName(presets, d.preset), d.baseUrl)}
                      className={`${secondaryButton} aria-disabled:opacity-40`}
                    >
                      {addingFound === `${d.preset}:${d.baseUrl}` ? t.adding : t.addShort}
                    </button>
                  </li>
                ))}
              </ul>
            </>
          )}
        </div>
      )}
      <div aria-live="polite" className="empty:hidden">
        {notice && <p className="text-[12px] text-ok">{notice}</p>}
      </div>
      {error && (
        <p role="alert" className="selectable text-[12px] break-words text-danger">
          {error}
        </p>
      )}
    </div>
  );
}

type Mode = "idle" | "confirmRemove" | "confirmClearKey" | "editKey" | "edit";

function keyStatus(p: ProviderEntry, t: Catalog["providers"]): string {
  if (p.hasApiKey) return t.keyStored;
  return p.requiresApiKey ? t.keyMissing : t.keyNotRequired;
}

function ProviderRow(props: {
  provider: ProviderEntry;
  presets: ProviderPreset[];
  onChanged: () => Promise<void>;
  onRemoved: (id: string) => void;
  onNotice: (message: string | null) => void;
}) {
  const { provider: p } = props;
  const t = useT().providers;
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
    props.onNotice(t.saved(entry.name));
    closeEditor();
  };

  const saveKey = (apiKey: string) => {
    // Hand the key over and drop it from state immediately; it is never shown again.
    setNewKey("");
    return run(async () => {
      await api.setApiKey(p.id, apiKey);
      await props.onChanged();
      props.onNotice(apiKey === "" ? t.keyRemoved(p.name) : t.keySaved(p.name));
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
      className="flex flex-col gap-2 rounded-xl border border-line p-3"
    >
      <div className="flex items-center gap-2">
        <span className="min-w-0 flex-1 truncate text-[13px] font-medium">{p.name}</span>
        {p.kind === "remote" ? (
          <ProviderBadge provider={p} />
        ) : (
          <span className="rounded-full bg-sunken px-1.5 py-px text-[10px] leading-4 font-medium">
            {t.local}
          </span>
        )}
      </div>
      <dl className="selectable grid grid-cols-[auto_1fr] gap-x-2 gap-y-0.5 text-[11px] text-muted">
        <dt>{t.type}</dt>
        <dd>{presetName(props.presets, p.preset)}</dd>
        <dt>{t.endpoint}</dt>
        <dd className="break-all">{p.endpoint}</dd>
        <dt>{t.key}</dt>
        <dd>{keyStatus(p, t)}</dd>
      </dl>
      {p.insecureTransport && <InsecureTransportWarning host={endpointHost(p.endpoint)} />}
      {test !== null && (
        <p role="status" className="selectable text-[12px] break-words">
          {test === "testing"
            ? t.testing
            : test.state === "available"
              ? t.reachable(test.version)
              : t.unavailable(test.reason)}
        </p>
      )}
      {error && (
        <p role="alert" className="selectable text-[12px] break-words text-danger">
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
            {t.newKeyFor(p.name)}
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
                {t.clearKey}
              </button>
            )}
            <button
              type="button"
              disabled={busy}
              onClick={closeEditor}
              className={secondaryButton}
            >
              {t.cancel}
            </button>
            <button type="submit" disabled={busy || newKey.trim() === ""} className={primaryButton}>
              {t.saveKey}
            </button>
          </div>
        </form>
      )}
      {mode === "confirmRemove" && (
        <div role="alertdialog" aria-label={t.removeLabel(p.name)} className="flex flex-col gap-2 text-[12px]">
          <p>{t.removeConfirm(p.name, p.hasApiKey)}</p>
          <div className="flex justify-end gap-2">
            <button
              ref={cancelRef}
              type="button"
              disabled={busy}
              onClick={closeEditor}
              className={secondaryButton}
            >
              {t.cancel}
            </button>
            <button
              type="button"
              disabled={busy}
              onClick={() => void remove()}
              className="rounded-full bg-danger px-3 py-1 text-[12px] text-surface hover:opacity-80 focus-visible:ring-2 focus-visible:ring-danger/60 focus-visible:outline-none disabled:opacity-40"
            >
              {t.remove}
            </button>
          </div>
        </div>
      )}
      {mode === "confirmClearKey" && (
        <div role="alertdialog" aria-label={t.clearKeyLabel(p.name)} className="flex flex-col gap-2 text-[12px]">
          <p>{t.clearKeyConfirm(p.name)}</p>
          <div className="flex justify-end gap-2">
            <button ref={cancelRef} type="button" disabled={busy} onClick={closeEditor} className={secondaryButton}>
              {t.cancel}
            </button>
            <button
              type="button"
              disabled={busy}
              onClick={() => void saveKey("")}
              className="rounded-full bg-danger px-3 py-1 text-[12px] text-surface hover:opacity-80 focus-visible:ring-2 focus-visible:ring-danger/60 focus-visible:outline-none disabled:opacity-40"
            >
              {t.clearKey}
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
            aria-label={t.testLabel(p.name)}
            className={secondaryButton}
          >
            {t.test}
          </button>
          <button
            ref={editButton}
            type="button"
            disabled={busy}
            onClick={() => {
              props.onNotice(null);
              setMode("edit");
            }}
            aria-label={t.editLabel(p.name)}
            className={secondaryButton}
          >
            {t.edit}
          </button>
          {(p.requiresApiKey || p.hasApiKey || p.preset === "custom") && (
            <button
              ref={keyButton}
              type="button"
              disabled={busy}
              onClick={() => setMode("editKey")}
              aria-label={p.hasApiKey ? t.updateKeyLabel(p.name) : t.setKeyLabel(p.name)}
              className={secondaryButton}
            >
              {p.hasApiKey ? t.updateKey : t.setKey}
            </button>
          )}
          <button
            ref={removeButton}
            type="button"
            disabled={busy || !p.removable}
            title={p.removable ? undefined : t.builtIn}
            onClick={() => setMode("confirmRemove")}
            aria-label={t.removeLabel(p.name)}
            className={secondaryButton}
          >
            {t.remove}
          </button>
        </div>
      )}
    </li>
  );
}
