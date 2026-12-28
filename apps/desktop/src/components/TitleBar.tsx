import type { Ref } from "react";
import { useT } from "../i18n";
import type { ModelInfo, ProviderEntry, ProviderStatus } from "../lib/types";
import { Gear, History, Minus, Plus } from "./icons";
import { ModelPicker } from "./ModelPicker";
import { UsageMenu } from "./UsageMenu";

/** Height of the title bar; the slide-over chat list starts below it (`top-14`). */
export const TITLE_BAR_HEIGHT = "h-14";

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
  onOpenUsage: () => void;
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
  /** The chat list is docked beside the chat (wide window): its own button collapses it. */
  railDocked: boolean;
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
  onOpenUsage,
  settingsOpen,
  settingsButton,
  busy,
  turnCount,
  onToggleHistory,
  historyOpen,
  historyButton,
  backgroundActivity,
  railDocked,
}: Props) {
  const t = useT().titleBar;
  const provider = providers.find((p) => p.id === providerId);
  const name = provider?.name ?? t.provider;
  const dot =
    status === null
      ? "bg-subtle"
      : status.state === "available"
        ? "bg-ok"
        : "bg-danger";
  const title =
    status === null
      ? t.checking(name)
      : status.state === "available"
        ? `${name} ${status.version ?? ""}`.trim()
        : status.reason;

  return (
    <header
      data-tauri-drag-region
      className={`relative flex ${TITLE_BAR_HEIGHT} shrink-0 items-center gap-0.5 px-2`}
    >
      {!railDocked && (
        <span className="relative">
          <IconButton
            label={backgroundActivity ? t.chatsReplying : t.chats}
            title={historyOpen ? t.closeChats : t.chats}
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
              className="pointer-events-none absolute top-1.5 right-1.5 size-1.5 rounded-full bg-accent motion-safe:animate-pulse"
            />
          )}
        </span>
      )}
      <span role="img" className={`ml-1 size-2 shrink-0 rounded-full ${dot}`} title={title} aria-label={title} />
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
      <UsageMenu
        providers={providers}
        providerId={providerId}
        busy={busy}
        settingsOpen={settingsOpen}
        onSeeAll={onOpenUsage}
      />
      <div data-tauri-drag-region className="flex-1 self-stretch" />
      <IconButton
        label={t.settings}
        title={settingsOpen ? t.closeSettings : t.settings}
        onClick={onToggleSettings}
        disabled={busy}
        pressed={settingsOpen}
        ref={settingsButton}
      >
        <Gear />
      </IconButton>
      {/* A running reply keeps going in its own chat (chapter 07 part 3). The docked rail has its own. */}
      {!railDocked && (
        <IconButton label={t.newChat} onClick={onNewChat}>
          <Plus />
        </IconButton>
      )}
      <IconButton label={t.hide} onClick={onHide}>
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
      className="grid size-8 shrink-0 place-items-center rounded-full text-muted transition-colors hover:bg-hover hover:text-fg focus-visible:ring-2 focus-visible:ring-accent/50 focus-visible:outline-none disabled:opacity-40 aria-pressed:bg-hover aria-pressed:text-fg"
    >
      {children}
    </button>
  );
}
