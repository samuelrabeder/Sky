import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState, type KeyboardEvent } from "react";
import { errorMessage } from "../lib/api";
import { trapFocusIndex } from "../lib/focus";
import {
  deleteAllNotice,
  displayTitle,
  groupConversations,
  SEARCH_DEBOUNCE_MS,
  SEARCH_MAX_CHARS,
  searchQuery,
  snippetParts,
  TITLE_LIMIT,
} from "../lib/history";
import type { ConversationSummary, DeleteAllReport, ExportFormat, SearchHit } from "../lib/types";
import { actionButton } from "./CopyButton";
import { Close, MoreHorizontal, Pin, Plus, Sidebar } from "./icons";

/** An open chat that exists only in memory (temporary, or not saved). */
export interface MemoryChat {
  key: string;
  title: string;
  temporary: boolean;
  streaming: boolean;
}

interface Props {
  /** Null while the list is read for the first time. */
  conversations: ConversationSummary[] | null;
  /** Reading the list failed. */
  listError: string | null;
  /** Chats are not being saved (store read-only or unavailable). */
  storeError: string | null;
  /** The stored conversation that is shown, if any. */
  currentConversationId: string | null;
  /** Conversations with a reply running right now. */
  streaming: ReadonlySet<string>;
  memoryChats: readonly MemoryChat[];
  onClose: () => void;
  onOpen: (conversationId: string) => void;
  onOpenSession: (key: string) => void;
  /** Discards a chat that exists in memory only (never a running one). */
  onDiscardSession: (key: string) => void;
  onNewChat: (temporary: boolean) => void;
  onRename: (id: string, title: string) => Promise<void>;
  onPin: (id: string, pinned: boolean) => Promise<void>;
  onDelete: (id: string) => Promise<void>;
  /** Deletes every saved chat and Sky's own copies of the database (R-15). */
  onDeleteAll: () => Promise<DeleteAllReport>;
  /** Resolves with the saved path, or null when the save dialog was cancelled. */
  onExport: (id: string, format: ExportFormat) => Promise<string | null>;
  onSearch: (query: string) => Promise<SearchHit[]>;
  onRetry: () => void;
  /**
   * Docked as a side rail in a wide window (Sky v6 layout): part of the page instead of a modal
   * slide-over. It takes no focus when it appears, keeps no focus trap and has no scrim; Escape
   * only leaves an open rename or delete confirmation, and `onClose` collapses the rail.
   */
  docked?: boolean;
}

type RowMode = "actions" | "rename" | "delete";

const FOCUSABLE = 'button:not([disabled]), input:not([disabled]), [tabindex]:not([tabindex="-1"])';
const rowButton =
  "min-w-0 flex-1 truncate rounded-md px-2 py-1.5 text-left text-[12px] hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none";
const smallButton =
  "rounded-full border border-line px-2.5 py-0.5 text-[11px] hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none disabled:opacity-40";

/**
 * Chat history (chapter 07 part 3): a slide-over from the left inside the compact window. A modal
 * dialog: focus stays inside, Escape closes it (an open rename or delete confirmation first). In a
 * wide window it is docked as the side rail instead (`docked`).
 */
export function HistoryPanel(props: Props) {
  const { conversations, listError, storeError, onClose, onNewChat, onRetry, docked = false } = props;
  const panel = useRef<HTMLElement>(null);
  const searchInput = useRef<HTMLInputElement>(null);
  const newChatButton = useRef<HTMLButtonElement>(null);
  const titleId = useId();
  const [input, setInput] = useState("");
  const [results, setResults] = useState<{ query: string; hits: SearchHit[] } | { query: string; error: string } | null>(
    null,
  );
  const [row, setRow] = useState<{ id: string; mode: RowMode } | null>(null);
  const [notice, setNotice] = useState<{ text: string; error: boolean } | null>(null);
  const query = searchQuery(input);

  // Focus starts in the search box; when searching is off (the store is unusable) on "New chat".
  // The docked rail is part of the page and does not take focus when it appears.
  const dockedAtMount = useRef(docked);
  useLayoutEffect(() => {
    if (dockedAtMount.current) return;
    const search = searchInput.current;
    if (search && !search.disabled) search.focus();
    else newChatButton.current?.focus();
  }, []);

  // Debounced search; an answer to an older query is dropped.
  const onSearch = props.onSearch;
  useEffect(() => {
    if (query === null) return;
    let stale = false;
    const timer = setTimeout(() => {
      onSearch(query)
        .then((hits) => {
          if (!stale) setResults({ query, hits });
        })
        .catch((err: unknown) => {
          if (!stale) setResults({ query, error: errorMessage(err) });
        });
    }, SEARCH_DEBOUNCE_MS);
    return () => {
      stale = true;
      clearTimeout(timer);
    };
  }, [query, onSearch]);

  const onKeyDown = useCallback(
    (e: KeyboardEvent<HTMLElement>) => {
      if (e.key === "Escape") {
        // eslint-disable-next-line @typescript-eslint/no-deprecated -- keyCode 229: IME composition in WebKit
        if (e.defaultPrevented || e.nativeEvent.isComposing || e.keyCode === 229) return;
        // Docked, Escape with nothing open in the rail is the window's (it hides Sky).
        if (docked && !row) return;
        e.preventDefault();
        if (row && row.mode !== "actions") setRow({ id: row.id, mode: "actions" });
        else if (row) setRow(null);
        else onClose();
        return;
      }
      if (docked || e.key !== "Tab" || !panel.current) return;
      const items = [...panel.current.querySelectorAll<HTMLElement>(FOCUSABLE)];
      const target = trapFocusIndex(items.length, items.indexOf(document.activeElement as HTMLElement), e.shiftKey);
      if (target === null) return;
      e.preventDefault();
      items[target]?.focus();
    },
    [row, onClose, docked],
  );

  /** Runs a row action and reports its failure in the panel. */
  const act = useCallback(async (work: () => Promise<string | null>) => {
    setNotice(null);
    try {
      const done = await work();
      if (done) setNotice({ text: done, error: false });
      return true;
    } catch (err) {
      setNotice({ text: errorMessage(err), error: true });
      return false;
    }
  }, []);

  const focusSearch = useCallback(() => {
    const search = searchInput.current;
    if (search && !search.disabled) search.focus();
    else newChatButton.current?.focus();
  }, []);
  const groups = conversations ? groupConversations(conversations) : null;
  const searching = query !== null;
  const shownResults = results && results.query === query ? results : null;

  const body = (
    <>
        <div className={`flex items-center gap-2 px-3 ${docked ? "h-14 shrink-0" : "pt-2.5 pb-1.5"}`}>
          <h2 id={titleId} className="flex-1 text-[13px] font-semibold tracking-tight">
            {docked ? <span className="text-[17px] tracking-[-0.03em]">Sky</span> : "Chats"}
            {docked && <span className="sr-only"> chats</span>}
          </h2>
          <button
            type="button"
            aria-label={docked ? "Hide chats" : "Close chats"}
            title={docked ? "Hide chats" : "Close (Esc)"}
            onClick={onClose}
            className="grid size-8 place-items-center rounded-full text-muted hover:bg-hover hover:text-fg focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none"
          >
            {docked ? <Sidebar /> : <Close />}
          </button>
        </div>
        <div className="flex flex-wrap gap-1.5 px-3 pb-2">
          <button
            ref={newChatButton}
            type="button"
            className={`${smallButton} inline-flex items-center gap-1`}
            onClick={() => onNewChat(false)}
          >
            <Plus width={12} height={12} />
            New chat
          </button>
          <button
            type="button"
            className={smallButton}
            title="Not saved: discarded when you leave it"
            onClick={() => onNewChat(true)}
          >
            New temporary chat
          </button>
        </div>
        <div className="px-3 pb-2">
          <input
            ref={searchInput}
            type="search"
            value={input}
            maxLength={SEARCH_MAX_CHARS}
            onChange={(e) => setInput(e.target.value)}
            placeholder="Search chats"
            aria-label="Search chats"
            disabled={storeError !== null}
            className="w-full rounded-md border border-line bg-surface px-2.5 py-1.5 text-[12px] focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none disabled:opacity-50"
          />
        </div>
        {(storeError || listError) && (
          <div role="alert" className="selectable mx-3 mb-2 flex flex-col items-start gap-1 text-[11px] text-warn">
            <p className="break-words">
              {storeError
                ? `Chats are not being saved: ${storeError} New chats are kept in memory only until Sky closes.`
                : `Saved chats could not be listed: ${listError ?? ""}`}
            </p>
            <button type="button" className={smallButton} onClick={onRetry}>
              Try again
            </button>
          </div>
        )}
        {notice && (
          <p
            role={notice.error ? "alert" : "status"}
            className={`selectable mx-3 mb-2 break-words text-[11px] ${
              notice.error ? "text-danger" : "text-muted"
            }`}
          >
            {notice.text}
          </p>
        )}
        {/* Announces how many chats a search found (the list itself is not a live region). */}
        <p role="status" aria-live="polite" className="sr-only">
          {searching && shownResults ? resultCountText(shownResults) : ""}
        </p>
        <div className="min-h-0 flex-1 overflow-y-auto px-1.5 pb-3">
          {searching ? (
            <SearchResults
              results={shownResults}
              currentConversationId={props.currentConversationId}
              onOpen={props.onOpen}
            />
          ) : (
            <>
              {props.memoryChats.length > 0 && (
                <Section title="Not saved">
                  {props.memoryChats.map((chat) => (
                    <MemoryRow
                      key={chat.key}
                      chat={chat}
                      row={row}
                      setRow={setRow}
                      focusSearch={focusSearch}
                      onOpen={props.onOpenSession}
                      onDiscard={props.onDiscardSession}
                    />
                  ))}
                </Section>
              )}
              {groups === null && storeError === null && listError === null && (
                <p role="status" className="px-2 py-1 text-[12px] text-muted">
                  Loading chats…
                </p>
              )}
              {groups && groups.pinned.length > 0 && (
                <Section title="Pinned">
                  {groups.pinned.map((c) => (
                    <Row key={c.id} conversation={c} row={row} setRow={setRow} act={act} focusSearch={focusSearch} {...props} />
                  ))}
                </Section>
              )}
              {groups && groups.recent.length > 0 && (
                <Section title={groups.pinned.length > 0 ? "Recent" : "Saved chats"}>
                  {groups.recent.map((c) => (
                    <Row key={c.id} conversation={c} row={row} setRow={setRow} act={act} focusSearch={focusSearch} {...props} />
                  ))}
                </Section>
              )}
              {groups && groups.pinned.length + groups.recent.length === 0 && (
                <p className="px-2 py-1 text-[12px] text-muted">No saved chats yet.</p>
              )}
            </>
          )}
        </div>
        {!searching && storeError === null && conversations !== null && conversations.length > 0 && (
          <DeleteAll
            count={conversations.length}
            running={props.streaming.size > 0}
            onConfirm={async () => {
              setNotice(null);
              try {
                setNotice(deleteAllNotice(await props.onDeleteAll()));
                setRow(null);
                focusSearch();
              } catch (err) {
                setNotice({ text: errorMessage(err), error: true });
              }
            }}
          />
        )}
    </>
  );

  if (docked) {
    return (
      <aside
        ref={panel}
        id="sky-history"
        aria-labelledby={titleId}
        onKeyDown={onKeyDown}
        className="flex w-64 shrink-0 flex-col border-r border-line bg-rail"
      >
        {body}
      </aside>
    );
  }
  return (
    <div className="absolute inset-x-0 top-14 bottom-0 z-30 flex">
      <div
        ref={(el) => {
          panel.current = el;
        }}
        id="sky-history"
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        onKeyDown={onKeyDown}
        className="animate-slide-in flex w-[min(20rem,88%)] flex-col border-r border-line bg-rail shadow-pop"
      >
        {body}
      </div>
      {/* The dimmed rest of the window closes the panel on click (keyboard users have Esc). */}
      <div aria-hidden="true" className="flex-1 bg-scrim" onClick={onClose} />
    </div>
  );
}

/** "Delete all chats…" with an inline confirmation at the foot of the panel. */
function DeleteAll({ count, running, onConfirm }: { count: number; running: boolean; onConfirm: () => Promise<void> }) {
  const [confirming, setConfirming] = useState(false);
  const [busy, setBusy] = useState(false);
  const textId = useId();
  if (!confirming) {
    return (
      <div className="border-t border-line px-3 py-2">
        <button
          type="button"
          className={`${smallButton} text-danger`}
          disabled={running}
          title={running ? "Stop the running replies first" : undefined}
          onClick={() => setConfirming(true)}
        >
          Delete all chats…
        </button>
      </div>
    );
  }
  return (
    <div role="group" aria-labelledby={textId} className="flex flex-col gap-1.5 border-t border-line px-3 py-2">
      <p id={textId} className="text-[11px] text-muted">
        Delete all {count === 1 ? "1 saved chat" : `${count} saved chats`}? This cannot be undone. Sky also cleans its own
        backup copies of the database, so restoring an earlier version after an update does not bring them back.
      </p>
      <div className="flex gap-1.5">
        <button
          type="button"
          // The confirmation replaces the button that opened it, so focus moves here.
          autoFocus
          className={`${smallButton} border-danger/40 text-danger`}
          disabled={busy || running}
          onClick={() => {
            setBusy(true);
            void onConfirm().finally(() => {
              setBusy(false);
              setConfirming(false);
            });
          }}
        >
          {busy ? "Deleting…" : "Delete all"}
        </button>
        <button type="button" className={smallButton} disabled={busy} onClick={() => setConfirming(false)}>
          Cancel
        </button>
      </div>
    </div>
  );
}

/** "3 chats found" for the live region of a search. */
export function resultCountText(results: { hits: readonly unknown[] } | { error: string }): string {
  if ("error" in results) return "Search failed.";
  const n = results.hits.length;
  return n === 0 ? "No matching chats." : n === 1 ? "1 result." : `${n} results.`;
}

/** A chat that exists in memory only: open it, or discard it (with a confirmation) when idle. */
function MemoryRow({
  chat,
  row,
  setRow,
  focusSearch,
  onOpen,
  onDiscard,
}: {
  chat: MemoryChat;
  row: { id: string; mode: RowMode } | null;
  setRow: (row: { id: string; mode: RowMode } | null) => void;
  focusSearch: () => void;
  onOpen: (key: string) => void;
  onDiscard: (key: string) => void;
}) {
  const rowId = `memory:${chat.key}`;
  const confirming = row?.id === rowId && row.mode === "delete";
  const discardButton = useRef<HTMLButtonElement>(null);
  const confirmButton = useRef<HTMLButtonElement>(null);
  const title = displayTitle(chat.title);
  useEffect(() => {
    if (confirming) confirmButton.current?.focus();
  }, [confirming]);
  return (
    <li className="flex flex-col">
      <div className="flex items-center">
        <button type="button" className={rowButton} onClick={() => onOpen(chat.key)}>
          <RowTitle title={chat.title} streaming={chat.streaming} />
          <span className="ml-1 text-[10px] text-muted">
            {chat.temporary ? "Temporary" : "Not saved"}
          </span>
        </button>
        {!chat.streaming && (
          <button
            ref={discardButton}
            type="button"
            className={`${actionButton} shrink-0`}
            aria-label={`Discard ${title}`}
            aria-expanded={confirming}
            onClick={() => setRow(confirming ? null : { id: rowId, mode: "delete" })}
          >
            Discard
          </button>
        )}
      </div>
      {confirming && !chat.streaming && (
        <div
          role="group"
          aria-label="Confirm discard"
          className="flex flex-col gap-1 px-2 pb-1.5 text-[11px]"
          onKeyDown={(e) => {
            // eslint-disable-next-line @typescript-eslint/no-deprecated -- keyCode 229: IME composition in WebKit
            if (e.key !== "Escape" || e.nativeEvent.isComposing || e.keyCode === 229) return;
            // Handled here (the panel skips handled keys): back to the Discard button.
            e.preventDefault();
            setRow(null);
            discardButton.current?.focus();
          }}
        >
          <p className="break-words">Discard “{title}”? It was never saved and cannot be brought back.</p>
          <div className="flex gap-1">
            <button
              ref={confirmButton}
              type="button"
              className={`${smallButton} border-danger/40 text-danger`}
              onClick={() => {
                setRow(null);
                onDiscard(chat.key);
                focusSearch();
              }}
            >
              Discard
            </button>
            <button
              type="button"
              className={smallButton}
              onClick={() => {
                setRow(null);
                discardButton.current?.focus();
              }}
            >
              Cancel
            </button>
          </div>
        </div>
      )}
    </li>
  );
}

function Section({ title, children }: { title: string; children: React.ReactNode }) {
  const id = useId();
  return (
    <section aria-labelledby={id} className="mt-1">
      <h3 id={id} className="px-2 pt-2 pb-1 text-[11px] font-medium text-muted">
        {title}
      </h3>
      <ul className="flex flex-col">{children}</ul>
    </section>
  );
}

function RowTitle({ title, streaming }: { title: string; streaming: boolean }) {
  return (
    <>
      {streaming && (
        <span aria-hidden="true" className="mr-1.5 inline-block size-1.5 rounded-full bg-accent align-middle motion-safe:animate-pulse" />
      )}
      {displayTitle(title)}
      {streaming && <span className="sr-only"> (replying)</span>}
    </>
  );
}

export function SearchResults({
  results,
  currentConversationId,
  onOpen,
}: {
  results: { hits: SearchHit[] } | { error: string } | null;
  currentConversationId: string | null;
  onOpen: (id: string) => void;
}) {
  if (results === null) {
    return (
      <p role="status" className="px-2 py-1 text-[12px] text-muted">
        Searching…
      </p>
    );
  }
  if ("error" in results) {
    return (
      <p role="alert" className="selectable px-2 py-1 text-[12px] text-danger">
        {results.error}
      </p>
    );
  }
  if (results.hits.length === 0) {
    return (
      <p role="status" className="px-2 py-1 text-[12px] text-muted">
        No matching chats.
      </p>
    );
  }
  return (
    <ul aria-label="Search results" className="flex flex-col">
      {results.hits.map((hit, i) => (
        <li key={`${hit.conversationId}-${hit.messageId ?? "title"}-${i}`}>
          <button
            type="button"
            aria-current={hit.conversationId === currentConversationId ? "true" : undefined}
            onClick={() => onOpen(hit.conversationId)}
            className="flex w-full flex-col items-start gap-0.5 rounded-md px-2 py-1.5 text-left hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none"
          >
            <span className="w-full truncate text-[12px] font-medium">{displayTitle(hit.title)}</span>
            {hit.snippet !== "" && (
              <span className="line-clamp-2 text-[11px] text-muted">
                {/* Text nodes only: the snippet is never parsed as HTML. */}
                {snippetParts(hit.snippet).map((part, j) =>
                  part.mark ? (
                    <mark key={j} className="rounded-sm bg-warn-soft px-0.5 text-inherit">
                      {part.text}
                    </mark>
                  ) : (
                    <span key={j}>{part.text}</span>
                  ),
                )}
              </span>
            )}
          </button>
        </li>
      ))}
    </ul>
  );
}

interface RowProps extends Props {
  conversation: ConversationSummary;
  row: { id: string; mode: RowMode } | null;
  setRow: (row: { id: string; mode: RowMode } | null) => void;
  act: (work: () => Promise<string | null>) => Promise<boolean>;
  /** Where focus goes when the row it was in is deleted. */
  focusSearch: () => void;
}

function Row({ conversation: c, row, setRow, act, focusSearch, currentConversationId, streaming, onOpen, onRename, onPin, onDelete, onExport }: RowProps) {
  const mode = row?.id === c.id ? row.mode : null;
  const running = streaming.has(c.id);
  const title = displayTitle(c.title);
  const moreButton = useRef<HTMLButtonElement>(null);
  const renameInput = useRef<HTMLInputElement>(null);
  const confirmButton = useRef<HTMLButtonElement>(null);
  const [draft, setDraft] = useState(c.title);

  useEffect(() => {
    if (mode === "rename") {
      renameInput.current?.focus();
      renameInput.current?.select();
    } else if (mode === "delete") {
      confirmButton.current?.focus();
    }
  }, [mode]);

  const back = () => {
    setRow({ id: c.id, mode: "actions" });
    moreButton.current?.focus();
  };

  return (
    <li className="flex flex-col">
      <div className="flex items-center">
        <button
          type="button"
          className={`${rowButton} ${c.id === currentConversationId ? "bg-sunken font-medium" : ""}`}
          aria-current={c.id === currentConversationId ? "true" : undefined}
          title={title}
          onClick={() => onOpen(c.id)}
        >
          {c.pinned && <Pin width={11} height={11} className="mr-1 inline-block align-[-1px]" aria-hidden="true" />}
          <RowTitle title={c.title} streaming={running} />
        </button>
        <button
          ref={moreButton}
          type="button"
          aria-label={`Actions for ${title}`}
          aria-expanded={mode !== null}
          onClick={() => {
            setRow(mode === null ? { id: c.id, mode: "actions" } : null);
          }}
          className="grid size-7 shrink-0 place-items-center rounded-md text-muted hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none"
        >
          <MoreHorizontal />
        </button>
      </div>
      {mode === "actions" && (
        <div role="group" aria-label={`Actions for ${title}`} className="flex flex-wrap gap-0.5 px-1.5 pb-1">
          <button type="button" className={actionButton} onClick={() => {
            setDraft(c.title);
            setRow({ id: c.id, mode: "rename" });
          }}>
            Rename
          </button>
          <button
            type="button"
            className={actionButton}
            onClick={() => void act(async () => {
              await onPin(c.id, !c.pinned);
              return null;
            })}
          >
            {c.pinned ? "Unpin" : "Pin"}
          </button>
          <button
            type="button"
            className={actionButton}
            onClick={() => void act(async () => {
              const path = await onExport(c.id, "markdown");
              return path ? `Exported to ${path}` : null;
            })}
          >
            Export Markdown
          </button>
          <button
            type="button"
            className={actionButton}
            onClick={() => void act(async () => {
              const path = await onExport(c.id, "json");
              return path ? `Exported to ${path}` : null;
            })}
          >
            Export JSON
          </button>
          <button
            type="button"
            className={`${actionButton} text-danger`}
            disabled={running}
            title={running ? "Stop the reply first" : undefined}
            onClick={() => setRow({ id: c.id, mode: "delete" })}
          >
            Delete
          </button>
        </div>
      )}
      {mode === "rename" && (
        <form
          className="flex items-center gap-1 px-1.5 pb-1"
          onSubmit={(e) => {
            e.preventDefault();
            const next = draft.trim();
            if (next === "" || next === c.title) {
              back();
              return;
            }
            void act(async () => {
              await onRename(c.id, next);
              return null;
            }).then((ok) => {
              if (ok) {
                setRow(null);
                moreButton.current?.focus();
              }
            });
          }}
        >
          <input
            ref={renameInput}
            value={draft}
            maxLength={TITLE_LIMIT}
            aria-label="Chat title"
            onChange={(e) => setDraft(e.target.value)}
            onKeyDown={(e) => {
              // eslint-disable-next-line @typescript-eslint/no-deprecated -- keyCode 229: IME composition in WebKit
              if (e.key === "Escape" && !e.nativeEvent.isComposing && e.keyCode !== 229) {
                e.preventDefault();
                back();
              }
            }}
            className="min-w-0 flex-1 rounded-md border border-line bg-surface px-2 py-1 text-[12px] focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none"
          />
          <button type="submit" className={smallButton}>
            Save
          </button>
          <button type="button" className={smallButton} onClick={back}>
            Cancel
          </button>
        </form>
      )}
      {mode === "delete" && (
        <div role="group" aria-label="Confirm delete" className="flex flex-col gap-1 px-2 pb-1.5 text-[11px]">
          <p className="break-words">Delete “{title}”? This cannot be undone.</p>
          <div className="flex gap-1">
            <button
              ref={confirmButton}
              type="button"
              className={`${smallButton} border-danger/40 text-danger`}
              onClick={() => void act(async () => {
                await onDelete(c.id);
                return "Chat deleted.";
              }).then((ok) => {
                if (ok) {
                  setRow(null);
                  focusSearch();
                }
              })}
            >
              Delete
            </button>
            <button type="button" className={smallButton} onClick={back}>
              Cancel
            </button>
          </div>
        </div>
      )}
    </li>
  );
}
