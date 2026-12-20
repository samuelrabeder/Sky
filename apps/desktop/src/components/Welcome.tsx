import { useEffect, useRef, useState } from "react";
import { api, errorMessage } from "../lib/api";
import { formatShortcut } from "../lib/shortcut";
import { newlyReachable, presetName } from "../lib/providers";
import type { AppInfo, DiscoveredProvider, ProviderEntry, ProviderPreset, ProviderStatus } from "../lib/types";
import { primaryButton, secondaryButton } from "./AddProviderForm";
import type { SettingsSection } from "./SettingsPanel";

interface Props {
  providers: ProviderEntry[];
  info: AppInfo | null;
  warnings: string[];
  /** Re-reads the providers in the app (after one was added). */
  onChanged: () => Promise<void>;
  onOpenSettings: (section: SettingsSection) => void;
  /** Marks the welcome as seen. Rejects with the backend error. */
  onDone: () => Promise<void>;
}

interface Check {
  providerId: string;
  tick: number;
  status: ProviderStatus | null;
  error: string | null;
}

/** First-run card shown in the empty state until the user presses Done. */
export function Welcome({ providers, info, warnings, onChanged, onOpenSettings, onDone }: Props) {
  const ollama = providers.find((p) => p.preset === "ollama");
  const ollamaId = ollama?.id ?? null;
  const canManage = providers.some((p) => p.canManageModels);
  const [tick, setTick] = useState(0);
  const [check, setCheck] = useState<Check | null>(null);
  const [detecting, setDetecting] = useState(false);
  const [found, setFound] = useState<DiscoveredProvider[] | null>(null);
  const [presets, setPresets] = useState<ProviderPreset[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [finishing, setFinishing] = useState(false);
  const [addingFound, setAddingFound] = useState<string | null>(null);
  const addingKeys = useRef(new Set<string>());
  const detectButton = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    if (ollamaId === null) return;
    let cancelled = false;
    api
      .providerStatus(ollamaId)
      .then((status) => {
        if (!cancelled) setCheck({ providerId: ollamaId, tick, status, error: null });
      })
      .catch((err: unknown) => {
        if (!cancelled) setCheck({ providerId: ollamaId, tick, status: null, error: errorMessage(err) });
      });
    return () => {
      cancelled = true;
    };
  }, [ollamaId, tick]);

  useEffect(() => {
    let cancelled = false;
    api
      .listProviderPresets()
      .then((list) => {
        if (!cancelled) setPresets(list);
      })
      .catch(() => undefined); // only used for display names
    return () => {
      cancelled = true;
    };
  }, []);

  const fresh = check && check.providerId === ollamaId && check.tick === tick ? check : null;
  let ollamaLine: React.ReactNode;
  if (ollama === undefined) {
    ollamaLine = "Ollama is not set up yet. Install Ollama from ollama.com, then press “Detect local servers”.";
  } else if (fresh === null) {
    ollamaLine = "Checking for Ollama…";
  } else if (fresh.status?.state === "available") {
    ollamaLine = `Ollama is running${fresh.status.version ? ` (version ${fresh.status.version})` : ""}.`;
  } else {
    ollamaLine = (
      <>
        Ollama was not found at <code>{ollama.endpoint}</code>. Install Ollama from ollama.com and start it, then press
        “Detect local servers”.
      </>
    );
  }

  const detect = () => {
    setDetecting(true);
    setError(null);
    setTick((t) => t + 1);
    api
      .discoverLocalProviders()
      .then(setFound)
      .catch((err: unknown) => setError(errorMessage(err)))
      .finally(() => setDetecting(false));
  };

  const add = (d: DiscoveredProvider) => {
    const key = `${d.preset}:${d.baseUrl}`;
    if (addingKeys.current.has(key)) return; // a second click while the first one runs
    addingKeys.current.add(key);
    setAddingFound(key);
    setError(null);
    api
      .addProvider({ preset: d.preset, baseUrl: d.baseUrl, confirmRemote: false })
      .then(async () => {
        setFound((list) => list?.filter((x) => x !== d) ?? null);
        await onChanged();
        detectButton.current?.focus(); // the row that held focus is gone
      })
      .catch((err: unknown) => setError(errorMessage(err)))
      .finally(() => {
        addingKeys.current.delete(key);
        setAddingFound((cur) => (cur === key ? null : cur));
      });
  };

  const done = () => {
    setFinishing(true);
    setError(null);
    onDone()
      .catch((err: unknown) => {
        setError(errorMessage(err));
        setFinishing(false);
      });
  };

  const candidates = found ? newlyReachable(found, providers) : [];

  return (
    <div className="flex min-h-0 flex-1 flex-col items-center justify-center gap-3 overflow-y-auto px-6 py-4 text-center">
      <h1 className="text-[15px] font-semibold tracking-tight">Welcome to Sky</h1>
      <p className="selectable max-w-sm text-[12px] leading-relaxed text-neutral-600 dark:text-neutral-400">
        Sky chats with models running on this computer. Nothing is sent anywhere unless you add a cloud provider and choose
        it yourself.
      </p>
      <p role="status" className="selectable max-w-sm text-[12px] leading-relaxed font-medium">
        {ollamaLine}
      </p>
      {info?.shortcutRegistered && (
        <p className="text-[12px] text-neutral-600 dark:text-neutral-400">
          Press{" "}
          <kbd className="rounded border border-black/10 px-1 font-sans text-[11px] dark:border-white/15">
            {formatShortcut(info.shortcut, navigator.platform)}
          </kbd>{" "}
          anywhere to show or hide Sky.
        </p>
      )}
      {found && (
        <div role="status" className="flex max-w-sm flex-col gap-1.5 text-[12px]">
          {candidates.length === 0 ? (
            <p className="text-neutral-600 dark:text-neutral-400">No new local servers found on their default ports.</p>
          ) : (
            <>
              <p className="font-medium">Found local servers:</p>
              <ul className="flex flex-col gap-1">
                {candidates.map((d) => (
                  <li key={`${d.preset}:${d.baseUrl}`} className="flex items-center gap-2">
                    <span className="min-w-0 flex-1 text-left break-all">
                      {presetName(presets, d.preset)}{" "}
                      <span className="text-neutral-600 dark:text-neutral-400">{d.baseUrl}</span>
                    </span>
                    <button
                      type="button"
                      aria-disabled={addingFound === `${d.preset}:${d.baseUrl}` || undefined}
                      onClick={() => add(d)}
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
      {warnings.length > 0 && (
        <ul className="selectable flex max-w-sm flex-col gap-1 text-[11px] leading-relaxed text-amber-800 dark:text-amber-300">
          {warnings.map((w) => (
            <li key={w} className="break-words">
              {w}
            </li>
          ))}
        </ul>
      )}
      {error && (
        <p role="alert" className="selectable max-w-sm text-[12px] break-words text-rose-700 dark:text-rose-300">
          {error}
        </p>
      )}
      <div className="flex flex-wrap justify-center gap-2">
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
        {canManage && (
          <button type="button" onClick={() => onOpenSettings("models")} className={secondaryButton}>
            Get a model
          </button>
        )}
        <button type="button" onClick={() => onOpenSettings("general")} className={secondaryButton}>
          Open settings
        </button>
        <button
          type="button"
          aria-disabled={finishing || undefined}
          onClick={() => {
            if (!finishing) done();
          }}
          className={`${primaryButton} aria-disabled:opacity-30`}
        >
          Done
        </button>
      </div>
    </div>
  );
}
