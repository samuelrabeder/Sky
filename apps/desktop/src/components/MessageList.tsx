import { Fragment, memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef } from "react";
import { useT, type Catalog } from "../i18n";
import { imageDataUrl } from "../lib/attachments";
import type { Summary } from "../lib/compress";
import type { SteeredMessage, Turn, TurnImage } from "../lib/conversation";
import type { ToolStep } from "../lib/types";
import { redactionNotice } from "../lib/notices";
import type { BranchInfo } from "../lib/tree";
import { openStep, stepNote, toolLabel } from "../lib/tools";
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
  /** Opens the usage settings, where the monthly limits are. */
  onOpenUsage: () => void;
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
  onOpenUsage,
  summary,
  summarising,
  branches,
  onSelectBranch,
}: Props) {
  const t = useT().chat.messages;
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
  }, [turns.length, last?.content, last?.reasoning, last?.steps, last?.steered, last?.status, scrollToEnd]);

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
        className="flex-1 overflow-y-auto px-4 py-4"
        role="log"
        aria-label={t.conversation}
        // Streaming rewrites the last message dozens of times a second; announce only when done.
        aria-live={streaming ? "off" : "polite"}
        aria-busy={streaming}
      >
        <div className="mx-auto flex w-full max-w-[45rem] flex-col gap-4">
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
                onOpenUsage={onOpenUsage}
                branch={branches?.get(t.id) ?? null}
                onSelectBranch={onSelectBranch}
              />
              {summary && summary.afterTurnId === t.id && <SummaryItem text={summary.text} />}
            </Fragment>
          ))}
        </div>
      </div>
      <div role="status" aria-live="polite" className="sr-only">
        {last?.role === "assistant" && <span key={last.id}>{announcement(last, t)}</span>}
      </div>
    </>
  );
}

function announcement(turn: Turn, t: Catalog["chat"]["messages"]): string {
  switch (turn.status) {
    case "done":
      return t.responseComplete;
    case "cancelled":
      return t.responseStopped;
    case "interrupted":
      return t.responseInterrupted;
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
  /** Opens the usage settings, where the monthly limits are. */
  onOpenUsage: () => void;
  branch: BranchInfo | null;
  onSelectBranch: ((turnId: string) => void) | undefined;
}

/** "‹ 2/3 ›": switches between the versions of a message (edits, regenerated replies). */
function BranchSwitcher({
  branch,
  busy,
  kind,
  onSelect,
}: {
  branch: BranchInfo;
  busy: boolean;
  kind: "message" | "reply";
  onSelect: ((turnId: string) => void) | undefined;
}) {
  const t = useT().chat.messages;
  const reply = kind === "reply";
  const go = (id: string | null) => {
    if (id !== null) onSelect?.(id);
  };
  const button =
    "grid h-5 min-w-5 place-items-center rounded px-1 text-[12px] leading-none text-muted hover:bg-hover hover:text-fg focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none disabled:opacity-40";
  const why = busy ? t.waitForReply : null;
  return (
    <span role="group" aria-label={reply ? t.replyVersions : t.messageVersions} className="inline-flex items-center gap-0.5">
      <button
        type="button"
        className={button}
        aria-label={reply ? t.previousReplyVersion : t.previousMessageVersion}
        title={why ?? t.previousVersion}
        disabled={busy || branch.previousId === null}
        onClick={() => go(branch.previousId)}
      >
        <span aria-hidden="true">‹</span>
      </button>
      <span className="text-[11px] tabular-nums text-muted" aria-live="polite">
        <span className="sr-only">{t.versionPrefix}</span>
        {branch.position}
        <span aria-hidden="true">/</span>
        <span className="sr-only">{t.versionOf}</span>
        {branch.count}
      </span>
      <button
        type="button"
        className={button}
        aria-label={reply ? t.nextReplyVersion : t.nextMessageVersion}
        title={why ?? t.nextVersion}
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
  const t = useT().chat.messages;
  return (
    <details className="group self-stretch rounded-lg border border-line px-3 py-1.5 text-[12px]">
      <summary className="inline-flex cursor-pointer list-none items-center gap-1 rounded text-[11px] text-muted hover:text-fg focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none">
        <span aria-hidden="true" className="transition-transform group-open:rotate-90">
          ›
        </span>
        {t.summarised}
      </summary>
      <div
        tabIndex={0}
        role="region"
        aria-label={t.summaryRegion}
        className="selectable mt-1 max-h-48 overflow-y-auto whitespace-pre-wrap break-words text-[12px] leading-relaxed text-muted focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none"
      >
        {text}
      </div>
      <p className="mt-1 text-[11px] text-muted">
        {t.summaryNote}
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
      className="size-16 rounded-lg border border-line object-cover"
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
    onOpenUsage,
    branch,
    onSelectBranch,
  } = props;
  const { chat, tools, usage: usageText } = useT();
  const t = chat.messages;
  if (turn.role === "user") {
    return (
      <article aria-label={t.yourMessage} className="animate-in flex flex-col items-end gap-0.5 self-end max-w-[85%]">
        <div
          className={`selectable whitespace-pre-wrap break-words rounded-[22px] bg-sunken px-4 py-2.5 text-[14px] leading-relaxed text-fg ${
            turn.id === editingId ? "ring-2 ring-accent" : ""
          }`}
        >
          {turn.attachments && (
            <ul aria-label={chat.composer.attachments} className="mb-1 flex flex-wrap items-start gap-1.5 empty:hidden">
              {turn.attachments.images.map((image, i) => (
                <li key={i}>
                  <Thumbnail image={image} />
                </li>
              ))}
              {turn.attachments.files.map((file, i) => (
                <li
                  key={i}
                  className="max-w-[14rem] truncate rounded-full border border-line bg-surface px-2 py-0.5 text-[11px]"
                  title={file.name}
                >
                  {file.name}
                </li>
              ))}
            </ul>
          )}
          {turn.attachments ? turn.attachments.shown : turn.content}
        </div>
        {turn.id === editingId && <Meta>{t.beingEdited}</Meta>}
        {(branch || (isLastUser && editingId === null)) && (
          <div className="flex items-center gap-1">
            {branch && <BranchSwitcher branch={branch} busy={busy || editingId !== null} kind="message" onSelect={onSelectBranch} />}
            {isLastUser && editingId === null && (
              <button
                type="button"
                aria-label={t.editLast}
                title={busy ? t.waitForReply : t.editLast}
                disabled={busy}
                onClick={onEdit}
                className={actionButton}
              >
                {t.edit}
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
        }, chat.usage)
      : null;
  return (
    <article aria-label={t.skyReply} className="animate-in flex flex-col gap-1">
      {turn.provider?.remote && (
        <span className="flex items-center gap-1.5">
          <RemoteBadge kind={turn.provider.badge ?? "Network"} title={t.sentTo(turn.provider.name)} />
          <Meta>{turn.provider.name}</Meta>
        </span>
      )}
      {turn.redacted && <Meta>{redactionNotice(turn.redacted.count, turn.redacted.kinds, chat.notices)}</Meta>}
      {turn.memoryUsed !== undefined && <Meta>{chat.notices.memoryUsed(turn.memoryUsed)}</Meta>}
      {turn.reasoning && (
        <details className="group text-[12px]">
          <summary className="inline-flex cursor-pointer list-none items-center gap-1 rounded text-[11px] text-muted hover:text-fg focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none">
            <span aria-hidden="true" className="transition-transform group-open:rotate-90">
              ›
            </span>
            {t.reasoning}
          </summary>
          <div
            tabIndex={0}
            role="region"
            aria-label={t.reasoningText}
            className="selectable mt-1 max-h-48 overflow-y-auto whitespace-pre-wrap break-words border-l-2 border-control pl-3 text-[12px] leading-relaxed text-muted focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none"
          >
            {turn.reasoning}
          </div>
        </details>
      )}
      {((turn.steps?.length ?? 0) > 0 || (turn.steered?.length ?? 0) > 0) && (
        <Steps steps={turn.steps ?? []} steered={turn.steered ?? []} />
      )}
      <div className="selectable break-words text-[14px] leading-relaxed">
        {waiting ? (
          // While a tool is busy its step says what is going on.
          openStep(turn.steps) === null && (
            <span className="text-muted">{summarising ? t.summarising : t.thinking}</span>
          )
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
      {turn.toolLimit && <Meta>{tools.limitReached}</Meta>}
      {turn.status === "cancelled" && <Meta>{t.stopped}</Meta>}
      {turn.status === "interrupted" && <Meta>{t.interrupted}</Meta>}
      {turn.status === "error" && (
        <div role="alert" className="selectable flex flex-col items-start gap-1 text-[12px] text-danger">
          <p>{turn.errorCode === "monthlyLimit" ? usageText.limitReached : turn.error}</p>
          {turn.errorCode === "monthlyLimit" && (
            <button
              type="button"
              onClick={onOpenUsage}
              disabled={busy}
              className="rounded-full border border-danger/40 px-3 py-0.5 hover:bg-danger/10 focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none disabled:opacity-40"
            >
              {usageText.changeLimit}
            </button>
          )}
          {turn.errorCode === "contextLength" && (
            <button
              type="button"
              onClick={onNewChat}
              className="rounded-full border border-danger/40 px-3 py-0.5 hover:bg-danger/10 focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none"
            >
              {chat.app.startNewChat}
            </button>
          )}
        </div>
      )}
      <div className="flex flex-wrap items-center gap-1">
        {branch && <BranchSwitcher branch={branch} busy={busy || editingId !== null} kind="reply" onSelect={onSelectBranch} />}
        <CopyButton text={turn.content} label={t.copyReply} what={t.copyReplyWhat} disabled={busy || turn.content === ""} />
        {isLast && (
          <button
            type="button"
            aria-label={t.regenerateReply}
            title={busy ? t.waitForReply : t.regenerateReply}
            disabled={busy || !canRegenerate}
            onClick={onRegenerate}
            className={actionButton}
          >
            {t.regenerate}
          </button>
        )}
        {usage !== null && <Meta>{usage}</Meta>}
      </div>
    </article>
  );
});

/** The tool calls of a reply: what was done, with what, and how it ended. */
function Steps({ steps, steered }: { steps: readonly ToolStep[]; steered: readonly SteeredMessage[] }) {
  const { tools: t, folders } = useT();
  // Only the newest steps are stored: what joined before the first of them comes first.
  const first = steps[0]?.id ?? Infinity;
  const added = (step: number | null) =>
    steered
      .filter((s) => (step === null ? s.afterStep < first : s.afterStep === step))
      .map((s) => (
        <li key={s.id} className="flex flex-wrap items-baseline gap-x-1.5">
          <span className="font-medium">{folders.steered}</span>
          <span className="selectable min-w-0 break-words whitespace-pre-wrap text-fg">{s.text}</span>
        </li>
      ));
  return (
    <ul aria-label={t.steps} className="flex flex-col gap-0.5 border-l-2 border-line pl-2.5 text-[12px] text-muted">
      {added(null)}
      {steps.map((step) => {
        const note = stepNote(step, t);
        const problem = step.status === "denied" || step.status === "failed";
        return (
          <Fragment key={step.id}>
          <li className="flex flex-wrap items-baseline gap-x-1.5">
            <span className="font-medium">{toolLabel(step.tool, t)}</span>
            {step.target !== "" && <span className="selectable min-w-0 break-all">{step.target}</span>}
            {note === null ? (
              <span className="sr-only">{t.done}</span>
            ) : (
              <span className={problem || step.status === "waiting" ? "text-warn" : undefined}>{note}</span>
            )}
          </li>
          {added(step.id)}
          </Fragment>
        );
      })}
    </ul>
  );
}

/** A muted note under a message; nothing at all when there is no text (no empty element). */
function Meta({ children }: { children: React.ReactNode }) {
  if (children === null || children === undefined || children === false || children === "") return null;
  return <span className="text-[11px] text-muted">{children}</span>;
}
