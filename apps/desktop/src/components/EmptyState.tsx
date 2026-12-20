import { formatShortcut } from "../lib/shortcut";
import type { AppInfo, ModelInfo, ProviderEntry, ProviderStatus } from "../lib/types";
import { Refresh } from "./icons";

interface Props {
  provider: ProviderEntry | null;
  status: ProviderStatus | null;
  models: ModelInfo[];
  loadError: string | null;
  info: AppInfo | null;
  /** Startup warnings and settings problems to show under the message. */
  warnings: string[];
  /** The provider list is loaded but nothing is selected (none exists, or none is local). */
  noProvider: boolean;
  onRetry: () => void;
  onOpenSettings: () => void;
}

export function EmptyState({ provider, status, models, loadError, info, warnings, noProvider, onRetry, onOpenSettings }: Props) {
  let title = "Ask anything";
  let body: React.ReactNode = null;
  let detail: string | null = null;
  let retry = false;
  let openSettings = false;

  if (loadError) {
    title = "Something went wrong";
    body = loadError;
    retry = true;
  } else if (noProvider) {
    title = "No provider selected — open Settings";
    body = "Sky does not choose a cloud or network provider for you. Add or pick one in Settings.";
    openSettings = true;
  } else if (status === null) {
    title = "Connecting…";
  } else if (status.state === "unavailable") {
    const name = provider?.name ?? "The provider";
    title = provider?.preset === "ollama" ? "Ollama is not running" : `${name} is not available`;
    body =
      provider?.preset === "ollama" ? (
        <>
          Sky could not reach Ollama at <code>{provider.endpoint}</code>. Start Ollama, then retry.
        </>
      ) : (
        <>
          Sky could not use {name}
          {provider ? (
            <>
              {" "}
              at <code>{provider.endpoint}</code>
            </>
          ) : null}
          . Check the server or key in Settings, then retry. Sky will not switch to another provider.
        </>
      );
    detail = status.reason;
    retry = true;
  } else if (models.length === 0) {
    title = "No models available";
    body =
      provider?.preset === "ollama" ? (
        <>
          Install one with <code>ollama pull llama3.2</code>, then retry.
        </>
      ) : (
        <>{provider?.name ?? "This provider"} lists no models. Load one in the server, then retry.</>
      );
    retry = true;
  } else if (info) {
    body = info.shortcutRegistered ? (
      <>
        Press <Kbd>{formatShortcut(info.shortcut, navigator.platform)}</Kbd> anywhere to show or hide
        Sky.
      </>
    ) : (
      "Global shortcut unavailable — use the tray icon to show or hide Sky."
    );
  }

  return (
    <div className="flex flex-1 flex-col items-center justify-center gap-2 px-8 text-center">
      <p className="text-[15px] font-semibold tracking-tight">{title}</p>
      {body && (
        <p className="selectable text-[12px] leading-relaxed text-neutral-600 dark:text-neutral-400">
          {body}
        </p>
      )}
      {detail && (
        <p className="selectable max-w-full text-[11px] leading-relaxed break-words text-neutral-600 dark:text-neutral-400">
          {detail}
        </p>
      )}
      {warnings.length > 0 && (
        <ul className="selectable mt-1 flex max-w-full flex-col gap-1 text-[11px] leading-relaxed text-amber-800 dark:text-amber-300">
          {warnings.map((w) => (
            <li key={w} className="break-words">
              {w}
            </li>
          ))}
        </ul>
      )}
      {openSettings && (
        <button
          type="button"
          onClick={onOpenSettings}
          className="mt-2 inline-flex items-center gap-1.5 rounded-full border border-black/10 px-3 py-1 text-[12px] hover:bg-black/5 focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none dark:border-white/15 dark:hover:bg-white/10"
        >
          Open Settings
        </button>
      )}
      {retry && (
        <button
          type="button"
          onClick={onRetry}
          className="mt-2 inline-flex items-center gap-1.5 rounded-full border border-black/10 px-3 py-1 text-[12px] hover:bg-black/5 focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none dark:border-white/15 dark:hover:bg-white/10"
        >
          <Refresh width={12} height={12} /> Retry
        </button>
      )}
    </div>
  );
}

function Kbd({ children }: { children: React.ReactNode }) {
  return (
    <kbd className="rounded border border-black/10 px-1 font-sans text-[11px] dark:border-white/15">
      {children}
    </kbd>
  );
}
