import { createElement, Fragment, type ReactNode } from "react";
import { useT } from "../i18n";
import { formatShortcut } from "../lib/shortcut";
import type { AppInfo, ModelInfo, ProviderEntry, ProviderStatus } from "../lib/types";
import { Refresh } from "./icons";

/** A shell command: the same in every language. */
const PULL_COMMAND = "ollama pull llama3.2";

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

/** A catalogue sentence returned as parts (text and elements), rendered without list keys. */
export function sentence(parts: ReactNode[]): ReactNode {
  return createElement(Fragment, null, ...parts);
}

export function EmptyState({ provider, status, models, loadError, info, warnings, noProvider, onRetry, onOpenSettings }: Props) {
  const { chat } = useT();
  const t = chat.empty;
  let title = t.askAnything;
  let body: ReactNode = null;
  let detail: string | null = null;
  let retry = false;
  let openSettings = false;

  if (loadError) {
    title = t.somethingWrong;
    body = loadError;
    retry = true;
  } else if (noProvider) {
    title = t.noProvider;
    body = t.noProviderBody;
    openSettings = true;
  } else if (status === null) {
    title = t.connecting;
  } else if (status.state === "unavailable") {
    const name = provider?.name ?? t.theProvider;
    title = provider?.preset === "ollama" ? t.ollamaNotRunning : t.notAvailable(name);
    body =
      provider?.preset === "ollama"
        ? sentence(t.ollamaUnreachable(<code>{provider.endpoint}</code>))
        : sentence(t.cannotUse(name, provider ? <code>{provider.endpoint}</code> : null));
    detail = status.reason;
    retry = true;
  } else if (models.length === 0) {
    title = t.noModels;
    body =
      provider?.preset === "ollama"
        ? sentence(t.installModel(<code>{PULL_COMMAND}</code>))
        : t.listsNoModels(provider?.name ?? null);
    retry = true;
  } else if (info) {
    body = info.shortcutRegistered
      ? sentence(chat.pressShortcut(<Kbd>{formatShortcut(info.shortcut, navigator.platform)}</Kbd>))
      : t.noShortcut;
  }

  return (
    <div className="flex flex-1 flex-col items-center justify-center gap-2.5 px-8 pb-[5vh] text-center">
      <p className="text-[clamp(22px,3.2vw,32px)] leading-tight font-semibold tracking-[-0.04em]">{title}</p>
      {body && (
        <p className="selectable text-[13px] leading-relaxed text-muted">
          {body}
        </p>
      )}
      {detail && (
        <p className="selectable max-w-full text-[11px] leading-relaxed break-words text-muted">
          {detail}
        </p>
      )}
      {warnings.length > 0 && (
        <ul className="selectable mt-1 flex max-w-full flex-col gap-1 text-[11px] leading-relaxed text-warn">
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
          className="mt-2 inline-flex items-center gap-1.5 rounded-full border border-line px-3.5 py-1.5 text-[13px] hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none"
        >
          {t.openSettings}
        </button>
      )}
      {retry && (
        <button
          type="button"
          onClick={onRetry}
          className="mt-2 inline-flex items-center gap-1.5 rounded-full border border-line px-3.5 py-1.5 text-[13px] hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none"
        >
          <Refresh width={12} height={12} /> {t.retry}
        </button>
      )}
    </div>
  );
}

function Kbd({ children }: { children: React.ReactNode }) {
  return (
    <kbd className="rounded border border-line px-1 font-sans text-[11px]">
      {children}
    </kbd>
  );
}
