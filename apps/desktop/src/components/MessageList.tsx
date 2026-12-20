import { Fragment, memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef } from "react";
import { imageDataUrl } from "../lib/attachments";
import type { Summary } from "../lib/compress";
import type { Turn, TurnImage } from "../lib/conversation";
import { redactionNotice } from "../lib/notices";
import type { BranchInfo } from "../lib/tree";
import { isNearBottom } from "../lib/scroll";
import { usageLine } from "../lib/usage";
import { RemoteBadge } from "./Badges";
import { actionButton, CopyButton } from "./CopyButton";
import { Markdown } from "./Markdown";

interface Props {
  turns: Turn[];
  /** A reply is streaming: copy, regenerate and edit are disabled. */
  busy: boolean;
  /** A model is selected and available, so a reply can be generated again. */
  canRegenerate: boolean;
  /** The user message currently being edited (it is replaced when the edit is sent), if any. */
  editingId: string | null;
  onRegenerate: () => void;
  onEdit: () => void;
  onNewChat: () => void;
  /** The stored summary of earlier turns, shown after the last turn it covers. */
  summary: Pick<Summary, "text" | "afterTurnId"> | null;
  /** The reply is waiting for a summary of earlier messages (automatic compression). */
  summarising: boolean;
  /** Turns of the shown branch that have other versions (edits, regenerated replies). */
  branches?: ReadonlyMap<string, BranchInfo>;
  /** Shows another version of a turn (by the id of that version). */
  onSelectBranch?: (turnId: string) => void;
}

export function MessageList({
  turns,
  busy,
  canRegenerate,
  editingId,
  onRegenerate,
  onEdit,
  onNewChat,
  summary,
  summarising,
  branches,
  onSelectBranch,
}: Props) {
  const scroller = useRef<HTMLDivElement>(null);
  const following = useRef(true);
  const frame = useRef(0);
  const last = turns[turns.length - 1];
  const streaming = last?.status === "streaming";
  const lastUserId = [...turns].reverse().find((t) => t.role === "user")?.id;

  const onScroll = useCallback(() => {
    const el = scroller.current;
    if (el) following.current = isNearBottom(el);
  }, []);

  const scrollToEnd = useCallback(() => {
    if (frame.current) return; // one scroll per animation frame, however many deltas arrive
    frame.current = requestAnimationFrame(() => {
      frame.current = 0;
      const el = scroller.current;
      if (el && following.current) el.scrollTop = el.scrollHeight;
    });
  }, []);

  // A new turn means the user just sent something: jump to it even if they had scrolled up.
  useLayoutEffect(() => {
    following.current = true;
  }, [turns.length]);

  useEffect(() => {
    if (following.current) scrollToEnd();
  }, [turns.length, last?.content, last?.reasoning, last?.status, scrollToEnd]);

  useEffect(
    () => () => {
      cancelAnimationFrame(frame.current);
      frame.current = 0;
    },
    [],
  );

  return (
    <>
      <div
        ref={scroller}
        onScroll={onScroll}
        className="flex-1 overflow-y-auto px-4 py-3"
        role="log"
        aria-label="Conversation"
        // Streaming rewrites the last message dozens of times a second; announce only when done.
        aria-live={streaming ? "off" : "polite"}
        aria-busy={streaming}
      >
        <div className="flex flex-col gap-3">
          {turns.map((t) => (
            <Fragment key={t.id}>
              <Message
                turn={t}
                busy={busy}
                isLast={t === last}
                isLastUser={t.id === lastUserId}
                canRegenerate={canRegenerate}
                editingId={editingId}
                summarising={summarising && t === last}
                onRegenerate={onRegenerate}
                onEdit={onEdit}
                onNewChat={onNewChat}
                branch={branches?.get(t.id) ?? null}
                onSelectBranch={onSelectBranch}
              />
              {summary && summary.afterTurnId === t.id && <SummaryItem text={summary.text} />}
            </Fragment>
          ))}
        </div>
      </div>
      <div role="status" aria-live="polite" className="sr-only">
        {last?.role === "assistant" && <span key={last.id}>{announcement(last)}</span>}
      </div>
    </>
  );
}

function announcement(turn: Turn): string {
  switch (turn.status) {
    case "done":
      return "Response complete.";
    case "cancelled":
      return "Response stopped.";
    case "interrupted":
      return "Response interrupted.";
    case "error":
    case "streaming":
      return ""; // errors are announced by their own role="alert"
  }
}

interface MessageProps {
  turn: Turn;
  busy: boolean;
  isLast: boolean;
  isLastUser: boolean;
  canRegenerate: boolean;
  editingId: string | null;
  summarising: boolean;
  onRegenerate: () => void;
  onEdit: () => void;
  onNewChat: () => void;
  branch: BranchInfo | null;
  onSelectBranch: ((turnId: string) => void) | undefined;
}

/** "‹ 2/3 ›": switches between the versions of a message (edits, regenerated replies). */
function BranchSwitcher({
  branch,
  busy,
  noun,
  onSelect,
}: {
  branch: BranchInfo;
  busy: boolean;
  noun: string;
  onSelect: ((turnId: string) => void) | undefined;
}) {
  const go = (id: string | null) => {
    if (id !== null) onSelect?.(id);
  };
  const button =
    "grid h-5 min-w-5 place-items-center rounded px-1 text-[12px] leading-none text-neutral-600 hover:bg-black/5 hover:text-neutral-900 focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none disabled:opacity-40 dark:text-neutral-400 dark:hover:bg-white/10 dark:hover:text-white";
  const why = busy ? "Wait for the reply to finish" : null;
  return (
    <span role="group" aria-label={`${noun} versions`} className="inline-flex items-center gap-0.5">
      <button
        type="button"
        className={button}
        aria-label={`Previous version of this ${noun.toLowerCase()}`}
        title={why ?? "Previous version"}
        disabled={busy || branch.previousId === null}
        onClick={() => go(branch.previousId)}
      >
        <span aria-hidden="true">‹</span>
      </button>
      <span className="text-[11px] tabular-nums text-neutral-600 dark:text-neutral-400" aria-live="polite">
        <span className="sr-only">Version </span>
        {branch.position}
        <span aria-hidden="true">/</span>
        <span className="sr-only"> of </span>
        {branch.count}
      </span>
      <button
        type="button"
        className={button}
        aria-label={`Next version of this ${noun.toLowerCase()}`}
        title={why ?? "Next version"}
        disabled={busy || branch.nextId === null}
        onClick={() => go(branch.nextId)}
      >
        <span aria-hidden="true">›</span>
      </button>
    </span>
  );
}

/** The collapsible note that older messages were replaced by a summary in requests. */
function SummaryItem({ text }: { text: string }) {
  return (
    <details className="group self-stretch rounded-lg border border-black/10 px-3 py-1.5 text-[12px] dark:border-white/15">
      <summary className="inline-flex cursor-pointer list-none items-center gap-1 rounded text-[11px] text-neutral-600 hover:text-neutral-900 focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none dark:text-neutral-400 dark:hover:text-neutral-100">
        <span aria-hidden="true" className="transition-transform group-open:rotate-90">
          ›
        </span>
        Earlier messages were summarised
      </summary>
      <div
        tabIndex={0}
        role="region"
        aria-label="Summary of earlier messages"
        className="selectable mt-1 max-h-48 overflow-y-auto whitespace-pre-wrap break-words text-[12px] leading-relaxed text-neutral-700 focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none dark:text-neutral-300"
      >
        {text}
      </div>
      <p className="mt-1 text-[11px] text-neutral-600 dark:text-neutral-400">
        The messages above stay here. For the next requests the model gets this summary instead of them.
      </p>
    </details>
  );
}

const Thumbnail = memo(function Thumbnail({ image }: { image: TurnImage }) {
  // The preview made at attach time when there is one; the full image is encoded once otherwise.
  const url = useMemo(() => image.thumb ?? imageDataUrl(image), [image]);
  return (
    <img
      src={url}
      alt={image.name}
      title={image.name}
      className="size-16 rounded-lg border border-white/20 object-cover dark:border-black/20"
    />
  );
});

const Message = memo(function Message(props: MessageProps) {
  const {
    turn,
    busy,
    isLast,
    isLastUser,
    canRegenerate,
    editingId,
    summarising,
    onRegenerate,
    onEdit,
    onNewChat,
    branch,
    onSelectBranch,
  } = props;
  if (turn.role === "user") {
    return (
      <article aria-label="Your message" className="animate-in flex flex-col items-end gap-0.5 self-end max-w-[85%]">
        <div
          className={`selectable whitespace-pre-wrap break-words rounded-2xl rounded-br-md bg-neutral-900 px-3 py-2 text-[13px] leading-relaxed text-white dark:bg-white dark:text-neutral-900 ${
            turn.id === editingId ? "ring-2 ring-amber-500" : ""
          }`}
        >
          {turn.attachments && (
            <ul aria-label="Attachments" className="mb-1 flex flex-wrap items-start gap-1.5 empty:hidden">
              {turn.attachments.images.map((image, i) => (
                <li key={i}>
                  <Thumbnail image={image} />
                </li>
              ))}
              {turn.attachments.files.map((file, i) => (
                <li
                  key={i}
                  className="max-w-[14rem] truncate rounded-full border border-white/30 px-2 py-0.5 text-[11px] dark:border-black/30"
                  title={file.name}
                >
                  {file.name}
                </li>
              ))}
            </ul>
          )}
          {turn.attachments ? turn.attachments.shown : turn.content}
        </div>
        {turn.id === editingId && <Meta>Being edited</Meta>}
        {(branch || (isLastUser && editingId === null)) && (
          <div className="flex items-center gap-1">
            {branch && <BranchSwitcher branch={branch} busy={busy || editingId !== null} noun="Message" onSelect={onSelectBranch} />}
            {isLastUser && editingId === null && (
              <button
                type="button"
                aria-label="Edit last message"
                title={busy ? "Wait for the reply to finish" : "Edit last message"}
                disabled={busy}
                onClick={onEdit}
                className={actionButton}
              >
                Edit
              </button>
            )}
          </div>
        )}
      </article>
    );
  }
  const waiting = turn.status === "streaming" && turn.content === "";
  const streaming = turn.status === "streaming";
  const usage =
    turn.status === "done"
      ? usageLine({
          ...(turn.promptTokens !== undefined && { promptTokens: turn.promptTokens }),
          ...(turn.completionTokens !== undefined && { completionTokens: turn.completionTokens }),
          ...(turn.tokensPerSecond !== undefined && { tokensPerSecond: turn.tokensPerSecond }),
        })
      : null;
  return (
    <article aria-label="Sky's reply" className="animate-in flex flex-col gap-1">
      {turn.provider?.remote && (
        <span className="flex items-center gap-1.5">
          <RemoteBadge label={turn.provider.badge ?? "Network"} title={`Sent to ${turn.provider.name}`} />
          <Meta>{turn.provider.name}</Meta>
        </span>
      )}
      {turn.redacted && <Meta>{redactionNotice(turn.redacted.count, turn.redacted.kinds)}</Meta>}
      {turn.reasoning && (
        <details className="group text-[12px]">
          <summary className="inline-flex cursor-pointer list-none items-center gap-1 rounded text-[11px] text-neutral-600 hover:text-neutral-900 focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none dark:text-neutral-400 dark:hover:text-neutral-100">
            <span aria-hidden="true" className="transition-transform group-open:rotate-90">
              ›
            </span>
            Reasoning
          </summary>
          <div
            tabIndex={0}
            role="region"
            aria-label="Reasoning text"
            className="selectable mt-1 max-h-48 overflow-y-auto whitespace-pre-wrap break-words border-l-2 border-black/15 pl-3 text-[12px] leading-relaxed text-neutral-600 focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none dark:border-white/20 dark:text-neutral-400"
          >
            {turn.reasoning}
          </div>
        </details>
      )}
      <div className="selectable break-words text-[13px] leading-relaxed">
        {waiting ? (
          <span className="text-neutral-600 dark:text-neutral-400">
            {summarising ? "Summarising earlier messages…" : "Thinking…"}
          </span>
        ) : (
          <Markdown content={turn.content} streaming={streaming} />
        )}
        {streaming && !waiting && (
          <span
            aria-hidden="true"
            className="ml-0.5 inline-block h-3.5 w-[2px] translate-y-0.5 bg-current motion-safe:animate-pulse"
          />
        )}
      </div>
      {turn.status === "cancelled" && <Meta>Stopped</Meta>}
      {turn.status === "interrupted" && <Meta>Interrupted — Sky closed before this reply finished</Meta>}
      {turn.status === "error" && (
        <div role="alert" className="selectable flex flex-col items-start gap-1 text-[12px] text-rose-700 dark:text-rose-400">
          <p>{turn.error}</p>
          {turn.errorCode === "contextLength" && (
            <button
              type="button"
              onClick={onNewChat}
              className="rounded-full border border-rose-700/40 px-3 py-0.5 hover:bg-rose-700/10 focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none dark:border-rose-400/40 dark:hover:bg-rose-400/10"
            >
              Start a new chat
            </button>
          )}
        </div>
      )}
      <div className="flex flex-wrap items-center gap-1">
        {branch && <BranchSwitcher branch={branch} busy={busy || editingId !== null} noun="Reply" onSelect={onSelectBranch} />}
        <CopyButton text={turn.content} label="Copy reply" disabled={busy || turn.content === ""} />
        {isLast && (
          <button
            type="button"
            aria-label="Regenerate reply"
            title={busy ? "Wait for the reply to finish" : "Regenerate reply"}
            disabled={busy || !canRegenerate}
            onClick={onRegenerate}
            className={actionButton}
          >
            Regenerate
          </button>
        )}
        {usage !== null && <Meta>{usage}</Meta>}
      </div>
    </article>
  );
});

/** A muted note under a message; nothing at all when there is no text (no empty element). */
function Meta({ children }: { children: React.ReactNode }) {
  if (children === null || children === undefined || children === false || children === "") return null;
  return <span className="text-[11px] text-neutral-600 dark:text-neutral-400">{children}</span>;
}
