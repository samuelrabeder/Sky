import type { Ref } from "react";
import type { ModelInfo, ProviderEntry, ProviderStatus } from "../lib/types";
import { Gear, History, Minus, Plus } from "./icons";
import { ModelPicker } from "./ModelPicker";

interface Props {
  providers: ProviderEntry[];
  providerId: string;
  status: ProviderStatus | null;
  models: ModelInfo[];
  model: string;
  /** `clearConversation` is true once the user confirmed a switch that starts a new chat. */
  onProviderChange: (id: string, clearConversation: boolean) => void;
  onModelChange: (id: string) => void;
  onNewChat: () => void;
  onHide: () => void;
  onToggleSettings: () => void;
  settingsOpen: boolean;
  settingsButton: Ref<HTMLButtonElement>;
  busy: boolean;
  /** Number of turns in the conversation; decides whether switching provider needs confirmation. */
  turnCount: number;
  onToggleHistory: () => void;
  historyOpen: boolean;
  historyButton: Ref<HTMLButtonElement>;
  /** Another chat is replying in the background. */
  backgroundActivity: boolean;
}

export function TitleBar({
  providers,
  providerId,
  status,
  models,
  model,
  onProviderChange,
  onModelChange,
  onNewChat,
  onHide,
  onToggleSettings,
  settingsOpen,
  settingsButton,
  busy,
  turnCount,
  onToggleHistory,
  historyOpen,
  historyButton,
  backgroundActivity,
}: Props) {
  const provider = providers.find((p) => p.id === providerId);
  const name = provider?.name ?? "provider";
  const dot =
    status === null
      ? "bg-neutral-400"
      : status.state === "available"
        ? "bg-emerald-500"
        : "bg-rose-500";
  const title =
    status === null
      ? `Checking ${name}…`
      : status.state === "available"
        ? `${name} ${status.version ?? ""}`.trim()
        : status.reason;

  return (
    <header
      data-tauri-drag-region
      className="relative flex h-11 shrink-0 items-center gap-2 border-b border-black/5 px-3 dark:border-white/10"
    >
      {!settingsOpen && (
        <span className="relative">
          <IconButton
            label={backgroundActivity ? "Chats (a chat is replying)" : "Chats"}
            title={historyOpen ? "Close chats (Esc)" : "Chats"}
            onClick={onToggleHistory}
            expanded={historyOpen}
            controls="sky-history"
            ref={historyButton}
          >
            <History />
          </IconButton>
          {backgroundActivity && (
            <span
              aria-hidden="true"
              className="pointer-events-none absolute top-1 right-1 size-1.5 rounded-full bg-accent motion-safe:animate-pulse"
            />
          )}
        </span>
      )}
      <span role="img" className={`size-2 shrink-0 rounded-full ${dot}`} title={title} aria-label={title} />
      <span data-tauri-drag-region className="text-[13px] font-semibold tracking-tight">
        Sky
      </span>
      {!settingsOpen && (
        <ModelPicker
          providers={providers}
          providerId={providerId}
          onProviderChange={onProviderChange}
          status={status}
          models={models}
          model={model}
          onModelChange={onModelChange}
          disabled={busy}
          turnCount={turnCount}
        />
      )}
      <div data-tauri-drag-region className="flex-1 self-stretch" />
      <IconButton
        label="Settings"
        title={settingsOpen ? "Close settings (Esc)" : "Settings"}
        onClick={onToggleSettings}
        disabled={busy}
        pressed={settingsOpen}
        ref={settingsButton}
      >
        <Gear />
      </IconButton>
      {/* A running reply keeps going in its own chat (chapter 07 part 3). */}
      <IconButton label="New chat" onClick={onNewChat}>
        <Plus />
      </IconButton>
      <IconButton label="Hide (Esc)" onClick={onHide}>
        <Minus />
      </IconButton>
    </header>
  );
}

function IconButton({
  label,
  title = label,
  onClick,
  disabled,
  pressed,
  expanded,
  controls,
  ref,
  children,
}: {
  label: string;
  title?: string;
  onClick: () => void;
  disabled?: boolean;
  pressed?: boolean;
  expanded?: boolean;
  controls?: string;
  ref?: Ref<HTMLButtonElement>;
  children: React.ReactNode;
}) {
  return (
    <button
      ref={ref}
      type="button"
      title={title}
      aria-label={label}
      aria-pressed={pressed}
      aria-expanded={expanded}
      aria-controls={expanded ? controls : undefined}
      onClick={onClick}
      disabled={disabled}
      className="grid size-7 place-items-center rounded-md text-neutral-600 transition-colors hover:bg-black/5 hover:text-neutral-900 focus-visible:ring-2 focus-visible:ring-accent/50 focus-visible:outline-none disabled:opacity-40 dark:text-neutral-400 dark:hover:bg-white/10 dark:hover:text-white"
    >
      {children}
    </button>
  );
}
