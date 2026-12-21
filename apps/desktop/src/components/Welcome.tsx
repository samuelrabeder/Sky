import { useEffect, useRef, useState } from "react";
import { useT } from "../i18n";
import { api, errorMessage } from "../lib/api";
import { formatShortcut } from "../lib/shortcut";
import { newlyReachable, presetName } from "../lib/providers";
import type { AppInfo, DiscoveredProvider, ProviderEntry, ProviderPreset, ProviderStatus } from "../lib/types";
import { primaryButton, secondaryButton } from "./AddProviderForm";
import { sentence } from "./EmptyState";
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
  const { chat } = useT();
  const t = chat.welcome;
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
    ollamaLine = t.ollamaMissing;
  } else if (fresh === null) {
    ollamaLine = t.checkingOllama;
  } else if (fresh.status?.state === "available") {
    ollamaLine = t.ollamaRunning(fresh.status.version);
  } else {
    ollamaLine = sentence(t.ollamaNotFound(<code>{ollama.endpoint}</code>));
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
      <h1 className="text-[15px] font-semibold tracking-tight">{t.title}</h1>
      <p className="selectable max-w-sm text-[12px] leading-relaxed text-muted">
        {t.intro}
      </p>
      <p role="status" className="selectable max-w-sm text-[12px] leading-relaxed font-medium">
        {ollamaLine}
      </p>
      {info?.shortcutRegistered && (
        <p className="text-[12px] text-muted">
          {sentence(
            chat.pressShortcut(
              <kbd className="rounded border border-line px-1 font-sans text-[11px]">
                {formatShortcut(info.shortcut, navigator.platform)}
              </kbd>,
            ),
          )}
        </p>
      )}
      {found && (
        <div role="status" className="flex max-w-sm flex-col gap-1.5 text-[12px]">
          {candidates.length === 0 ? (
            <p className="text-muted">{t.noneFound}</p>
          ) : (
            <>
              <p className="font-medium">{t.found}</p>
              <ul className="flex flex-col gap-1">
                {candidates.map((d) => (
                  <li key={`${d.preset}:${d.baseUrl}`} className="flex items-center gap-2">
                    <span className="min-w-0 flex-1 text-left break-all">
                      {presetName(presets, d.preset)}{" "}
                      <span className="text-muted">{d.baseUrl}</span>
                    </span>
                    <button
                      type="button"
                      aria-disabled={addingFound === `${d.preset}:${d.baseUrl}` || undefined}
                      onClick={() => add(d)}
                      aria-label={t.addAt(presetName(presets, d.preset), d.baseUrl)}
                      className={`${secondaryButton} aria-disabled:opacity-40`}
                    >
                      {addingFound === `${d.preset}:${d.baseUrl}` ? t.adding : t.add}
                    </button>
                  </li>
                ))}
              </ul>
            </>
          )}
        </div>
      )}
      {warnings.length > 0 && (
        <ul className="selectable flex max-w-sm flex-col gap-1 text-[11px] leading-relaxed text-warn">
          {warnings.map((w) => (
            <li key={w} className="break-words">
              {w}
            </li>
          ))}
        </ul>
      )}
      {error && (
        <p role="alert" className="selectable max-w-sm text-[12px] break-words text-danger">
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
          {detecting ? t.detecting : t.detect}
        </button>
        {canManage && (
          <button type="button" onClick={() => onOpenSettings("models")} className={secondaryButton}>
            {t.getModel}
          </button>
        )}
        <button type="button" onClick={() => onOpenSettings("general")} className={secondaryButton}>
          {t.openSettings}
        </button>
        <button
          type="button"
          aria-disabled={finishing || undefined}
          onClick={() => {
            if (!finishing) done();
          }}
          className={`${primaryButton} aria-disabled:opacity-30`}
        >
          {t.done}
        </button>
      </div>
    </div>
  );
}
