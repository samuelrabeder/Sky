import { useId, useMemo, useRef, useState, type KeyboardEvent } from "react";
import {
  Badge,
  Banner,
  Button,
  ContextMenuArea,
  Dropdown,
  EmptyState,
  IconButton,
  IconChevronDown,
  IconCheck,
  IconCloud,
  IconMinus,
  IconMore,
  IconPencil,
  IconPin,
  IconPlus,
  IconSearch,
  IconSidebar,
  IconGear,
  IconTrash,
  Kbd,
  Skeleton,
  TextField,
  cx,
} from "../ui";
import { ComposerBar, MessageLog, StatusDot } from "./parts";
import type { ChatMessageVM, ConversationVM, ModelVM, ProviderVM } from "./types";

export type ChatPhase = "ready" | "streaming" | "offline" | "no-model" | "loading";

interface ChatCommon {
  messages: ChatMessageVM[];
  phase: ChatPhase;
  provider: ProviderVM;
  model: string;
  models: ModelVM[];
  providers: ProviderVM[];
  onSend: (text: string) => void;
  onStop: () => void;
  onRegenerate: () => void;
  onNewChat: () => void;
  onModelChange: (id: string) => void;
  onProviderChange: (id: string) => void;
  onOpenSettings: () => void;
  onHide: () => void;
  shortcut: string;
}

function phaseBanner(phase: ChatPhase, providerName: string) {
  if (phase === "offline") {
    return (
      <Banner tone="warn" title={`${providerName} is not running`}>
        Start it and Sky reconnects on its own. Nothing was sent anywhere.
      </Banner>
    );
  }
  if (phase === "no-model") {
    return (
      <Banner tone="info" title="No model installed">
        Pick a model in the library to start chatting.
      </Banner>
    );
  }
  return null;
}

function Empty({ shortcut }: { shortcut: string }) {
  return (
    <div className="grid h-full place-items-center">
      <div className="text-center">
        <p className="text-base font-semibold">Ask anything</p>
        <p className="mt-1 text-xs text-muted">
          <Kbd>{shortcut}</Kbd> shows or hides Sky from anywhere.
        </p>
      </div>
    </div>
  );
}

/** The 420×560 floating window: one line of chrome, the conversation, one input. */
export function CompactWindow(props: ChatCommon) {
  const busy = props.phase === "streaming";
  const disabled = props.phase === "offline" || props.phase === "no-model" || props.phase === "loading";
  return (
    <div className="sky-root flex h-full min-h-0 flex-col">
      <header className="flex h-11 shrink-0 items-center gap-2 border-b border-line px-3" data-drag-region>
        <StatusDot
          state={props.provider.status}
          label={props.provider.status === "available" ? `${props.provider.name} is running` : props.provider.status === "checking" ? `Checking ${props.provider.name}` : `${props.provider.name} is not running`}
        />
        <span className="text-sm font-semibold tracking-tight">Sky</span>
        <ModelSelector
          providers={props.providers}
          providerId={props.provider.id}
          models={props.models}
          value={props.model}
          onChange={props.onModelChange}
          onProviderChange={props.onProviderChange}
          disabled={busy}
          compact
        />
        <div className="flex-1" />
        <IconButton label="New chat" onClick={props.onNewChat} disabled={busy}>
          <IconPlus />
        </IconButton>
        <IconButton label="Settings" onClick={props.onOpenSettings} disabled={busy}>
          <IconGear />
        </IconButton>
        <IconButton label="Hide (Esc)" onClick={props.onHide}>
          <IconMinus />
        </IconButton>
      </header>
      {props.phase === "loading" ? (
        <div className="flex flex-1 flex-col gap-3 px-4 py-4" role="status" aria-label="Loading conversation">
          <Skeleton className="h-4 w-2/3" />
          <Skeleton className="h-4 w-full" />
          <Skeleton className="h-4 w-4/5" />
        </div>
      ) : (
        <MessageLog messages={props.messages} busy={busy} empty={<Empty shortcut={props.shortcut} />} onRegenerate={props.onRegenerate} />
      )}
      <ComposerBar busy={busy} disabled={disabled} onSend={props.onSend} onStop={props.onStop} hint={phaseBanner(props.phase, props.provider.name)} placeholder={disabled ? "Unavailable" : "Message Sky…"} />
    </div>
  );
}

/** The larger window: conversation list on the left, chat on the right. The list collapses below 640px. */
export function ExpandedChat(props: ChatCommon & { conversations: ConversationVM[]; activeId: string; onSelect: (id: string) => void }) {
  const [listOpen, setListOpen] = useState(true);
  const busy = props.phase === "streaming";
  return (
    <div className="sky-root @container flex h-full min-h-0">
      {listOpen && (
        <aside aria-label="Conversations" className="hidden w-60 shrink-0 flex-col border-r border-line bg-sunken/50 @min-[640px]:flex">
          <ChatHistory
            conversations={props.conversations}
            activeId={props.activeId}
            onSelect={props.onSelect}
            onNew={props.onNewChat}
            onAction={() => {
              /* the lab does not mutate fixtures */
            }}
            embedded
          />
        </aside>
      )}
      <div className="flex min-w-0 flex-1 flex-col">
        <header className="flex h-11 shrink-0 items-center gap-2 border-b border-line px-3">
          <IconButton
            label={listOpen ? "Hide conversations" : "Show conversations"}
            pressed={listOpen}
            onClick={() => {
              setListOpen((o) => !o);
            }}
            className="@max-[639px]:hidden"
          >
            <IconSidebar />
          </IconButton>
          <ModelSelector providers={props.providers} providerId={props.provider.id} models={props.models} value={props.model} onChange={props.onModelChange} onProviderChange={props.onProviderChange} disabled={busy} />
          <div className="flex-1" />
          <IconButton label="New chat" onClick={props.onNewChat} disabled={busy}>
            <IconPlus />
          </IconButton>
          <IconButton label="Settings" onClick={props.onOpenSettings} disabled={busy}>
            <IconGear />
          </IconButton>
        </header>
        <MessageLog messages={props.messages} busy={busy} empty={<Empty shortcut={props.shortcut} />} onRegenerate={props.onRegenerate} />
        <ComposerBar busy={busy} disabled={props.phase === "offline" || props.phase === "no-model"} onSend={props.onSend} onStop={props.onStop} hint={phaseBanner(props.phase, props.provider.name)} />
      </div>
    </div>
  );
}

/**
 * Model selector: a combobox with a search field, models grouped by provider. Local providers
 * are listed first; a remote provider carries a "Cloud" badge, because choosing it sends
 * messages off this machine. Arrow keys move through the list, Enter picks, Esc closes.
 */
export function ModelSelector({
  providers,
  providerId,
  models,
  value,
  onChange,
  onProviderChange,
  disabled,
  compact,
}: {
  providers: ProviderVM[];
  providerId: string;
  models: ModelVM[];
  value: string;
  onChange: (id: string) => void;
  onProviderChange: (id: string) => void;
  disabled?: boolean;
  compact?: boolean;
}) {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [active, setActive] = useState(0);
  const listId = useId();
  const input = useRef<HTMLInputElement>(null);
  const button = useRef<HTMLButtonElement>(null);
  const provider = providers.find((p) => p.id === providerId);
  const current = models.find((m) => m.id === value && m.providerId === providerId);

  const rows = useMemo(() => {
    const q = query.trim().toLocaleLowerCase();
    return models.filter((m) => m.installed && (q === "" || m.name.toLocaleLowerCase().includes(q)));
  }, [models, query]);

  const close = (focusButton: boolean) => {
    setOpen(false);
    setQuery("");
    if (focusButton) button.current?.focus();
  };
  const pick = (m: ModelVM) => {
    if (m.providerId !== providerId) onProviderChange(m.providerId);
    onChange(m.id);
    close(true);
  };
  const onKeyDown = (e: KeyboardEvent) => {
    if (e.key === "ArrowDown") {
      e.preventDefault();
      setActive((a) => Math.min(a + 1, rows.length - 1));
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      setActive((a) => Math.max(a - 1, 0));
    } else if (e.key === "Home") {
      e.preventDefault();
      setActive(0);
    } else if (e.key === "End") {
      e.preventDefault();
      setActive(Math.max(rows.length - 1, 0));
    } else if (e.key === "Enter") {
      e.preventDefault();
      const row = rows[active];
      if (row) pick(row);
    } else if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      close(true);
    } else if (e.key === "Tab") {
      close(false);
    }
  };

  return (
    <div className="relative min-w-0">
      <button
        ref={button}
        type="button"
        disabled={disabled}
        aria-haspopup="listbox"
        aria-expanded={open}
        onClick={() => {
          setOpen((o) => !o);
          setActive(Math.max(rows.findIndex((m) => m.id === value), 0));
        }}
        className={cx(
          "flex h-8 max-w-full min-w-0 items-center gap-1.5 rounded-md border border-transparent px-2 text-sm text-fg transition-colors hover:bg-sunken disabled:opacity-50",
          open && "bg-sunken",
        )}
      >
        <span className="truncate">{current?.name ?? (value || "Select model")}</span>
        {provider?.kind === "remote" && <Badge tone="warn">Cloud</Badge>}
        {!compact && current?.context && <span className="hidden text-xs text-muted min-[480px]:inline">{current.context}</span>}
        <IconChevronDown width={14} height={14} className="shrink-0 text-muted" />
      </button>
      {open && (
        <div
          // Closing on blur keeps focus handling honest when the user clicks elsewhere.
          onBlur={(e) => {
            if (!e.currentTarget.contains(e.relatedTarget)) close(false);
          }}
          className="sky-pop absolute top-full left-0 z-30 mt-1.5 w-[min(20rem,calc(100vw-1.5rem))] overflow-hidden rounded-lg border border-line bg-surface shadow-pop"
        >
          <div className="border-b border-line p-1.5">
            <TextField
              label="Search models"
              hideLabel
              placeholder="Search models"
              leading={<IconSearch width={14} height={14} />}
              value={query}
              autoFocus
              ref={input}
              role="combobox"
              aria-expanded
              aria-controls={listId}
              aria-activedescendant={rows[active] ? `${listId}-${rows[active].providerId}-${rows[active].id}` : undefined}
              aria-autocomplete="list"
              onChange={(e) => {
                setQuery(e.target.value);
                setActive(0);
              }}
              onKeyDown={onKeyDown}
            />
          </div>
          <ul id={listId} role="listbox" aria-label="Models" className="max-h-72 overflow-y-auto p-1">
            {rows.length === 0 && (
              <li role="presentation" className="px-2 py-3 text-center text-xs text-muted">
                No model matches “{query}”.
              </li>
            )}
            {rows.map((m, i) => {
              const p = providers.find((x) => x.id === m.providerId);
              const selected = m.id === value && m.providerId === providerId;
              return (
                <li
                  key={`${m.providerId}/${m.id}`}
                  id={`${listId}-${m.providerId}-${m.id}`}
                  role="option"
                  aria-selected={selected}
                  onMouseMove={() => {
                    setActive(i);
                  }}
                  onMouseDown={(e) => {
                    e.preventDefault();
                  }}
                  onClick={() => {
                    pick(m);
                  }}
                  className={cx("flex cursor-default items-center gap-2 rounded-md px-2 py-1.5 text-sm", i === active && "bg-sunken")}
                >
                  <span className="grid size-4 shrink-0 place-items-center text-accent">{selected && <IconCheck width={14} height={14} />}</span>
                  <span className="min-w-0 flex-1">
                    <span className="block truncate">{m.name}</span>
                    <span className="block truncate text-2xs text-muted">
                      {p?.name}
                      {m.params ? ` · ${m.params}` : ""}
                      {m.context ? ` · ${m.context} ctx` : ""}
                    </span>
                  </span>
                  {p?.kind === "remote" && <IconCloud width={14} height={14} className="shrink-0 text-warn" aria-label="Cloud" role="img" />}
                  {m.vision && <Badge>Vision</Badge>}
                </li>
              );
            })}
          </ul>
        </div>
      )}
    </div>
  );
}

/** Conversation list with search, pinned items first and a per-item menu (also on right click). */
export function ChatHistory({
  conversations,
  activeId,
  onSelect,
  onNew,
  onAction,
  embedded,
}: {
  conversations: ConversationVM[];
  activeId: string;
  onSelect: (id: string) => void;
  onNew: () => void;
  onAction: (action: "rename" | "pin" | "delete" | "export", id: string) => void;
  embedded?: boolean;
}) {
  const [query, setQuery] = useState("");
  const q = query.trim().toLocaleLowerCase();
  const shown = conversations
    .filter((c) => q === "" || c.title.toLocaleLowerCase().includes(q) || c.preview.toLocaleLowerCase().includes(q))
    .sort((a, b) => Number(b.pinned ?? false) - Number(a.pinned ?? false));
  return (
    <div className={cx("flex min-h-0 flex-1 flex-col", !embedded && "sky-root h-full")}>
      <div className="flex items-center gap-2 p-2">
        <div className="min-w-0 flex-1">
          <TextField label="Search conversations" hideLabel placeholder="Search" leading={<IconSearch width={14} height={14} />} value={query} onChange={(e) => {
            setQuery(e.target.value);
          }} type="search" />
        </div>
        <IconButton label="New chat" onClick={onNew}>
          <IconPlus />
        </IconButton>
      </div>
      {shown.length === 0 ? (
        <EmptyState title={q ? "No matches" : "No conversations yet"}>{q ? `Nothing matches “${query}”.` : "Your conversations appear here and stay on this computer."}</EmptyState>
      ) : (
        <ul aria-label="Conversations" className="min-h-0 flex-1 overflow-y-auto px-1.5 pb-2">
          {shown.map((c) => (
            <li key={c.id} className="group relative">
              <ContextMenuArea
                label={`Actions for ${c.title}`}
                items={[
                  { id: "rename", label: "Rename", icon: <IconPencil width={14} height={14} /> },
                  { id: "pin", label: c.pinned ? "Unpin" : "Pin", icon: <IconPin width={14} height={14} /> },
                  { id: "export", label: "Export as Markdown" },
                  { id: "delete", label: "Delete", icon: <IconTrash width={14} height={14} />, danger: true },
                ]}
                onSelect={(a) => {
                  onAction(a as "rename" | "pin" | "delete" | "export", c.id);
                }}
                className="rounded-md"
                focusable={false}
              >
                <button
                  type="button"
                  aria-current={c.id === activeId ? "true" : undefined}
                  onClick={() => {
                    onSelect(c.id);
                  }}
                  className={cx("flex w-full flex-col rounded-md px-2.5 py-1.5 text-left transition-colors hover:bg-sunken", c.id === activeId && "bg-sunken")}
                >
                  <span className="flex items-center gap-1 pr-6">
                    {c.pinned && <IconPin width={12} height={12} className="shrink-0 text-muted" aria-label="Pinned" role="img" />}
                    <span className="truncate text-sm font-medium">{c.title}</span>
                  </span>
                  <span className="truncate text-2xs text-muted">
                    {c.updated} · {c.preview}
                  </span>
                </button>
              </ContextMenuArea>
              <div className="absolute top-1.5 right-1 opacity-0 transition-opacity group-focus-within:opacity-100 group-hover:opacity-100">
                <Dropdown
                  label={`More actions for ${c.title}`}
                  align="end"
                  items={[
                    { id: "rename", label: "Rename" },
                    { id: "pin", label: c.pinned ? "Unpin" : "Pin" },
                    { id: "export", label: "Export as Markdown" },
                    { id: "delete", label: "Delete", danger: true },
                  ]}
                  onSelect={(a) => {
                    onAction(a as "rename" | "pin" | "delete" | "export", c.id);
                  }}
                  trigger={({ props, ref }) => (
                    <IconButton label={`More actions for ${c.title}`} size="sm" ref={ref} {...props}>
                      <IconMore />
                    </IconButton>
                  )}
                />
              </div>
            </li>
          ))}
        </ul>
      )}
      {!embedded && (
        <footer className="border-t border-line px-3 py-2 text-2xs text-muted">
          <Button variant="ghost" size="sm" onClick={onNew}>
            New chat
          </Button>
        </footer>
      )}
    </div>
  );
}
