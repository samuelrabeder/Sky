import { useEffect, useRef, useState, type ReactNode } from "react";
import { Markdown } from "../components/Markdown";
import { Badge, Banner, IconArrowUp, IconButton, IconCopy, IconPaperclip, IconRefresh, IconStop, Tooltip, cx } from "../ui";
import type { ChatMessageVM } from "./types";

/** The status dot used next to the product name: colour plus a text alternative. */
export function StatusDot({ state, label }: { state: "available" | "unavailable" | "checking"; label: string }) {
  const color = { available: "bg-ok", unavailable: "bg-danger", checking: "bg-subtle" }[state];
  return <span role="img" aria-label={label} title={label} className={cx("size-2 shrink-0 rounded-full", color)} />;
}

export function MessageView({
  message,
  onCopy,
  onRegenerate,
  canAct = true,
}: {
  message: ChatMessageVM;
  onCopy?: (text: string) => void;
  onRegenerate?: () => void;
  canAct?: boolean;
}) {
  if (message.role === "user") {
    return (
      <article aria-label="Your message" className="sky-pop flex max-w-[85%] flex-col items-end gap-1 self-end">
        <div className="selectable rounded-2xl rounded-br-md bg-ink px-3 py-2 text-sm leading-relaxed break-words whitespace-pre-wrap text-ink-fg">
          {message.content}
        </div>
      </article>
    );
  }
  const streaming = message.status === "streaming";
  return (
    <article aria-label="Sky's reply" className="sky-pop flex min-w-0 flex-col gap-1">
      {message.remote && (
        <span className="flex items-center gap-1.5 text-2xs text-muted">
          <Badge tone="warn" title={`Sent to ${message.remote}`}>
            Cloud
          </Badge>
          {message.remote}
        </span>
      )}
      <div className="selectable min-w-0 text-sm leading-relaxed break-words">
        {message.content === "" && streaming ? <span className="text-muted">Thinking…</span> : <Markdown content={message.content} />}
        {streaming && message.content !== "" && <span aria-hidden="true" className="sky-breathe ml-0.5 inline-block h-3.5 w-0.5 translate-y-0.5 animate-pulse bg-current" />}
      </div>
      {message.status === "stopped" && <span className="text-2xs text-muted">Stopped</span>}
      {message.status === "error" && message.error && <Banner tone="danger">{message.error}</Banner>}
      <div className="-ml-1.5 flex items-center gap-0.5">
        <Tooltip text="Copy reply">
          <IconButton
            label="Copy reply"
            size="sm"
            disabled={!canAct || streaming || message.content === ""}
            onClick={() => {
              onCopy?.(message.content);
            }}
          >
            <IconCopy width={14} height={14} />
          </IconButton>
        </Tooltip>
        {onRegenerate && (
          <Tooltip text="Regenerate reply">
            <IconButton label="Regenerate reply" size="sm" disabled={!canAct || streaming} onClick={onRegenerate}>
              <IconRefresh width={14} height={14} />
            </IconButton>
          </Tooltip>
        )}
        {message.status === "done" && message.tokensPerSecond !== undefined && (
          <span className="ml-1 text-2xs text-muted">{message.tokensPerSecond.toFixed(1)} tok/s</span>
        )}
      </div>
    </article>
  );
}

export function MessageLog({ messages, busy, empty, onCopy, onRegenerate }: { messages: ChatMessageVM[]; busy: boolean; empty: ReactNode; onCopy?: (t: string) => void; onRegenerate?: () => void }) {
  const scroller = useRef<HTMLDivElement>(null);
  const last = messages[messages.length - 1];
  useEffect(() => {
    const el = scroller.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, [messages.length, last?.content]);
  return (
    <div ref={scroller} role="log" aria-label="Conversation" aria-live={busy ? "off" : "polite"} aria-busy={busy} className="min-h-0 flex-1 overflow-y-auto px-4 py-3">
      {messages.length === 0 ? (
        empty
      ) : (
        <div className="mx-auto flex max-w-3xl flex-col gap-4">
          {messages.map((m) => (
            <MessageView key={m.id} message={m} onCopy={onCopy} onRegenerate={m.id === last?.id ? onRegenerate : undefined} />
          ))}
        </div>
      )}
    </div>
  );
}

/** Input row. Enter sends, Shift+Enter inserts a line break, IME composition is respected. */
export function ComposerBar({
  busy,
  disabled,
  placeholder = "Message Sky…",
  onSend,
  onStop,
  onAttach,
  hint,
}: {
  busy: boolean;
  disabled?: boolean;
  placeholder?: string;
  onSend: (text: string) => void;
  onStop: () => void;
  onAttach?: () => void;
  hint?: ReactNode;
}) {
  const [text, setText] = useState("");
  const area = useRef<HTMLTextAreaElement>(null);
  useEffect(() => {
    const el = area.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, 160)}px`;
  }, [text]);
  const can = !disabled && !busy && text.trim() !== "";
  const send = () => {
    if (!can) return;
    onSend(text.trim());
    setText("");
  };
  return (
    <div className="shrink-0 px-3 pb-3">
      {hint && <div className="mb-1.5">{hint}</div>}
      <div className="flex items-end gap-1.5 rounded-2xl border border-control bg-surface px-2 py-1.5 transition-colors focus-within:border-accent focus-within:ring-2 focus-within:ring-accent/30">
        {onAttach && (
          <IconButton label="Attach file" size="sm" onClick={onAttach} disabled={disabled || busy} className="mb-px">
            <IconPaperclip />
          </IconButton>
        )}
        <textarea
          ref={area}
          rows={1}
          aria-label="Message"
          value={text}
          disabled={disabled}
          placeholder={placeholder}
          onChange={(e) => {
            setText(e.target.value);
          }}
          onKeyDown={(e) => {
            if (e.key !== "Enter" || e.shiftKey || e.nativeEvent.isComposing) return;
            e.preventDefault();
            send();
          }}
          className="selectable max-h-40 min-h-7 flex-1 resize-none bg-transparent px-1 py-1 text-sm leading-relaxed outline-none! placeholder:text-subtle"
        />
        {busy ? (
          <button type="button" aria-label="Stop" title="Stop" onClick={onStop} className="mb-px grid size-7 shrink-0 place-items-center rounded-full bg-ink text-ink-fg hover:opacity-80">
            <IconStop width={14} height={14} />
          </button>
        ) : (
          <button
            type="button"
            aria-label="Send (Enter)"
            title="Send (Enter)"
            disabled={!can}
            onClick={send}
            className="mb-px grid size-7 shrink-0 place-items-center rounded-full bg-ink text-ink-fg transition-opacity hover:opacity-80 disabled:opacity-25"
          >
            <IconArrowUp width={14} height={14} />
          </button>
        )}
      </div>
    </div>
  );
}

/** A titled group of settings rows. */
export function Section({ title, description, children }: { title: string; description?: string; children: ReactNode }) {
  return (
    <section className="flex flex-col gap-3 border-b border-line py-4 last:border-b-0">
      <header>
        <h3 className="text-sm font-semibold">{title}</h3>
        {description && <p className="text-xs text-muted">{description}</p>}
      </header>
      {children}
    </section>
  );
}

/** Marks a surface whose data comes from fixtures because its backend is not built yet. */
export function PreviewNote({ children }: { children: ReactNode }) {
  return (
    <p role="note" className="rounded-md border border-dashed border-control px-2.5 py-1.5 text-2xs text-muted">
      <strong className="font-semibold text-fg">Design preview.</strong> {children}
    </p>
  );
}
