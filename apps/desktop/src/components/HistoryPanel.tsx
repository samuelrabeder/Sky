import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState, type KeyboardEvent } from "react";
import { useT, type Catalog } from "../i18n";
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
import { chatsOf, matchingProjects } from "../lib/projects";
import type {
  ConversationSummary,
  DeleteAllReport,
  ExportFormat,
  Project,
  ProjectInput,
  SearchHit,
} from "../lib/types";
import { actionButton } from "./CopyButton";
import { ChevronRight, Close, Folder, MoreHorizontal, Pin, Plus, Sidebar } from "./icons";
import { ProjectForm } from "./ProjectForm";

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
  /** `oldVersions`: also what Sky kept to undo file changes of tasks. */
  onDeleteAll: (oldVersions: boolean) => Promise<DeleteAllReport>;
  /** Tasks whose file changes can still be undone. */
  changedTasks: number;
  /** Resolves with the saved path, or null when the save dialog was cancelled. */
  onExport: (id: string, format: ExportFormat) => Promise<string | null>;
  onSearch: (query: string) => Promise<SearchHit[]>;
  onRetry: () => void;
  /** Null while the list is read for the first time (or when reading it failed: `projectsError`). */
  projects: readonly Project[] | null;
  projectsError: string | null;
  onNewChatIn: (projectId: string) => void;
  onMove: (id: string, projectId: string | null) => Promise<void>;
  onCreateProject: (input: ProjectInput) => Promise<Project>;
  onUpdateProject: (id: string, input: ProjectInput) => Promise<void>;
  onDeleteProject: (id: string) => Promise<void>;
  /** Null when the folder dialog was cancelled. */
  onPickFolder: () => Promise<string | null>;
  /**
   * Docked as a side rail in a wide window (Sky v6 layout): part of the page instead of a modal
   * slide-over. It takes no focus when it appears, keeps no focus trap and has no scrim; Escape
   * only leaves an open rename or delete confirmation, and `onClose` collapses the rail.
   */
  docked?: boolean;
}

type RowMode = "actions" | "rename" | "move" | "delete";

const FOCUSABLE =
  'button:not([disabled]), input:not([disabled]), textarea:not([disabled]), select:not([disabled]), [tabindex]:not([tabindex="-1"])';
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
  const { history: t, projects: tp } = useT();
  const { projects, projectsError } = props;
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
  // The project form takes the place of the list: a project's id, or "new".
  const [form, setForm] = useState<string | null>(null);
  // Projects the user opened or closed; the others follow the chat that is shown.
  const [toggled, setToggled] = useState<Readonly<Record<string, boolean>>>({});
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
        if (docked && !row && form === null) return;
        e.preventDefault();
        if (form !== null) {
          setForm(null);
          newChatButton.current?.focus();
        } else if (row && row.mode !== "actions") setRow({ id: row.id, mode: "actions" });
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
    [row, form, onClose, docked],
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
  const groups = conversations ? groupConversations(conversations, projects ?? []) : null;
  const searching = query !== null;
  const shownResults = results && results.query === query ? results : null;
  const foundProjects = query === null ? [] : matchingProjects(projects ?? [], query);
  const edited = form === null ? null : (projects?.find((p) => p.id === form) ?? null);
  const currentProject = conversations?.find((c) => c.id === props.currentConversationId)?.projectId ?? null;
  const isOpen = (id: string) => toggled[id] ?? id === currentProject;
  const closeForm = () => {
    setForm(null);
    newChatButton.current?.focus();
  };

  const body = (
    <>
        <div className={`flex items-center gap-2 px-3 ${docked ? "h-14 shrink-0" : "pt-2.5 pb-1.5"}`}>
          <h2 id={titleId} className="flex-1 text-[13px] font-semibold tracking-tight">
            {docked ? <span className="text-[17px] tracking-[-0.03em]">Sky</span> : t.chats}
            {docked && <span className="sr-only">{t.railHeadingSuffix}</span>}
          </h2>
          <button
            type="button"
            aria-label={docked ? t.hideChats : t.closeChats}
            title={docked ? t.hideChats : t.closeEsc}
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
            {t.newChat}
          </button>
          <button
            type="button"
            className={smallButton}
            title={t.temporaryHint}
            onClick={() => onNewChat(true)}
          >
            {t.newTemporaryChat}
          </button>
          {projects !== null && storeError === null && (
            <button
              type="button"
              className={smallButton}
              onClick={() => {
                setInput("");
                setRow(null);
                setNotice(null);
                setForm("new");
              }}
            >
              {tp.create}
            </button>
          )}
        </div>
        <div className="px-3 pb-2">
          <input
            ref={searchInput}
            type="search"
            value={input}
            maxLength={SEARCH_MAX_CHARS}
            onChange={(e) => {
              setInput(e.target.value);
              setForm(null);
            }}
            placeholder={t.search}
            aria-label={t.search}
            disabled={storeError !== null}
            className="w-full rounded-md border border-line bg-surface px-2.5 py-1.5 text-[12px] focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none disabled:opacity-50"
          />
        </div>
        {(storeError || listError) && (
          <div role="alert" className="selectable mx-3 mb-2 flex flex-col items-start gap-1 text-[11px] text-warn">
            <p className="break-words">
              {storeError ? t.notSaving(storeError) : t.listFailed(listError ?? "")}
            </p>
            <button type="button" className={smallButton} onClick={onRetry}>
              {t.tryAgain}
            </button>
          </div>
        )}
        {projectsError !== null && storeError === null && listError === null && (
          <div role="alert" className="selectable mx-3 mb-2 flex flex-col items-start gap-1 text-[11px] text-warn">
            <p className="break-words">{tp.listFailed(projectsError)}</p>
            <button type="button" className={smallButton} onClick={onRetry}>
              {t.tryAgain}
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
          {searching && shownResults ? resultCountText(shownResults, t) : ""}
        </p>
        <div className="min-h-0 flex-1 overflow-y-auto px-1.5 pb-3">
          {form !== null ? (
            <ProjectForm
              key={form}
              project={edited}
              onCancel={closeForm}
              onPickFolder={props.onPickFolder}
              onSave={async (project) => {
                setNotice(null);
                if (edited) await props.onUpdateProject(edited.id, project);
                else {
                  const created = await props.onCreateProject(project);
                  setToggled((open) => ({ ...open, [created.id]: true }));
                }
                closeForm();
              }}
              onDelete={async () => {
                if (!edited) return;
                await props.onDeleteProject(edited.id);
                setNotice({ text: tp.deleted, error: false });
                closeForm();
              }}
            />
          ) : searching ? (
            <>
              {foundProjects.length > 0 && (
                <Section title={tp.found}>
                  {foundProjects.map((p) => (
                    <li key={p.id}>
                      <button
                        type="button"
                        className={`${rowButton} w-full`}
                        onClick={() => {
                          setInput("");
                          setToggled((open) => ({ ...open, [p.id]: true }));
                          focusSearch();
                        }}
                      >
                        <Folder width={12} height={12} className="mr-1.5 inline-block align-[-2px]" />
                        {p.name}
                      </button>
                    </li>
                  ))}
                </Section>
              )}
              <SearchResults
                results={shownResults}
                currentConversationId={props.currentConversationId}
                onOpen={props.onOpen}
                projectName={(id) => {
                  const project = conversations?.find((c) => c.id === id)?.projectId;
                  return project ? (projects?.find((p) => p.id === project)?.name ?? null) : null;
                }}
              />
            </>
          ) : (
            <>
              {props.memoryChats.length > 0 && (
                <Section title={t.notSaved}>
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
                  {t.loading}
                </p>
              )}
              {groups && groups.pinned.length > 0 && (
                <Section title={t.pinned}>
                  {groups.pinned.map((c) => (
                    <Row key={c.id} conversation={c} row={row} setRow={setRow} act={act} focusSearch={focusSearch} {...props} />
                  ))}
                </Section>
              )}
              {groups && projects && projects.length > 0 && (
                <Section title={tp.title}>
                  {projects.map((p) => (
                    <ProjectRow
                      key={p.id}
                      project={p}
                      open={isOpen(p.id)}
                      onToggle={() => setToggled((open) => ({ ...open, [p.id]: !isOpen(p.id) }))}
                      onEdit={() => {
                        setRow(null);
                        setNotice(null);
                        setForm(p.id);
                      }}
                      onNewChat={() => props.onNewChatIn(p.id)}
                      count={chatsOf(conversations ?? [], p.id).length}
                    >
                      {chatsOf(conversations ?? [], p.id).map((c) => (
                        <Row key={c.id} conversation={c} row={row} setRow={setRow} act={act} focusSearch={focusSearch} {...props} />
                      ))}
                    </ProjectRow>
                  ))}
                </Section>
              )}
              {groups && groups.recent.length > 0 && (
                <Section title={groups.pinned.length > 0 || (projects?.length ?? 0) > 0 ? t.recent : t.saved}>
                  {groups.recent.map((c) => (
                    <Row key={c.id} conversation={c} row={row} setRow={setRow} act={act} focusSearch={focusSearch} {...props} />
                  ))}
                </Section>
              )}
              {conversations?.length === 0 && (
                <p className="px-2 py-1 text-[12px] text-muted">{t.empty}</p>
              )}
            </>
          )}
        </div>
        {!searching && form === null && storeError === null && conversations !== null && conversations.length > 0 && (
          <DeleteAll
            count={conversations.length}
            running={props.streaming.size > 0}
            changedTasks={props.changedTasks}
            onConfirm={async (oldVersions) => {
              setNotice(null);
              try {
                setNotice(deleteAllNotice(await props.onDeleteAll(oldVersions), t));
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
function DeleteAll({
  count,
  running,
  changedTasks,
  onConfirm,
}: {
  count: number;
  running: boolean;
  changedTasks: number;
  onConfirm: (oldVersions: boolean) => Promise<void>;
}) {
  const t = useT().history;
  const [oldVersions, setOldVersions] = useState(false);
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
          title={running ? t.stopRunningFirst : undefined}
          onClick={() => setConfirming(true)}
        >
          {t.deleteAllChats}
        </button>
      </div>
    );
  }
  return (
    <div role="group" aria-labelledby={textId} className="flex flex-col gap-1.5 border-t border-line px-3 py-2">
      <p id={textId} className="text-[11px] text-muted">
        {t.deleteAllQuestion(count)}
      </p>
      {changedTasks > 0 && (
        <label className="flex items-start gap-1.5 text-[11px]">
          <input
            type="checkbox"
            className="mt-0.5 accent-accent"
            checked={oldVersions}
            disabled={busy}
            onChange={(e) => setOldVersions(e.target.checked)}
          />
          <span>{t.deleteOldVersions(changedTasks)}</span>
        </label>
      )}
      <div className="flex gap-1.5">
        <button
          type="button"
          // The confirmation replaces the button that opened it, so focus moves here.
          autoFocus
          className={`${smallButton} border-danger/40 text-danger`}
          disabled={busy || running}
          onClick={() => {
            setBusy(true);
            void onConfirm(changedTasks > 0 && oldVersions).finally(() => {
              setBusy(false);
              setConfirming(false);
            });
          }}
        >
          {busy ? t.deleting : t.deleteAll}
        </button>
        <button type="button" className={smallButton} disabled={busy} onClick={() => setConfirming(false)}>
          {t.cancel}
        </button>
      </div>
    </div>
  );
}

/** "3 chats found" for the live region of a search. */
export function resultCountText(results: { hits: readonly unknown[] } | { error: string }, t: Catalog["history"]): string {
  if ("error" in results) return t.searchFailed;
  const n = results.hits.length;
  return n === 0 ? t.noMatches : t.results(n);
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
  const t = useT().history;
  const rowId = `memory:${chat.key}`;
  const confirming = row?.id === rowId && row.mode === "delete";
  const discardButton = useRef<HTMLButtonElement>(null);
  const confirmButton = useRef<HTMLButtonElement>(null);
  const title = displayTitle(chat.title, t);
  useEffect(() => {
    if (confirming) confirmButton.current?.focus();
  }, [confirming]);
  return (
    <li className="flex flex-col">
      <div className="flex items-center">
        <button type="button" className={rowButton} onClick={() => onOpen(chat.key)}>
          <RowTitle title={chat.title} streaming={chat.streaming} />
          <span className="ml-1 text-[10px] text-muted">
            {chat.temporary ? t.temporary : t.notSaved}
          </span>
        </button>
        {!chat.streaming && (
          <button
            ref={discardButton}
            type="button"
            className={`${actionButton} shrink-0`}
            aria-label={t.discardNamed(title)}
            aria-expanded={confirming}
            onClick={() => setRow(confirming ? null : { id: rowId, mode: "delete" })}
          >
            {t.discard}
          </button>
        )}
      </div>
      {confirming && !chat.streaming && (
        <div
          role="group"
          aria-label={t.confirmDiscard}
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
          <p className="break-words">{t.discardQuestion(title)}</p>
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
              {t.discard}
            </button>
            <button
              type="button"
              className={smallButton}
              onClick={() => {
                setRow(null);
                discardButton.current?.focus();
              }}
            >
              {t.cancel}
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

/** A project in the list: opens to show its chats; starts a chat in it; opens its settings. */
function ProjectRow({
  project,
  open,
  count,
  onToggle,
  onNewChat,
  onEdit,
  children,
}: {
  project: Project;
  open: boolean;
  count: number;
  onToggle: () => void;
  onNewChat: () => void;
  onEdit: () => void;
  children: React.ReactNode;
}) {
  const t = useT().projects;
  const listId = useId();
  const iconButton =
    "grid size-7 shrink-0 place-items-center rounded-md text-muted hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none";
  return (
    <li className="flex flex-col">
      <div className="flex items-center">
        <button
          type="button"
          aria-expanded={open}
          aria-controls={open ? listId : undefined}
          title={project.name}
          onClick={onToggle}
          className={`${rowButton} flex items-center gap-1.5`}
        >
          <ChevronRight width={12} height={12} className={`shrink-0 text-muted ${open ? "rotate-90" : ""}`} />
          <span className="truncate">{project.name}</span>
          <span className="ml-auto shrink-0 text-[10px] text-muted">
            <span aria-hidden="true">{count}</span>
            <span className="sr-only">{t.chatCount(count)}</span>
          </span>
        </button>
        <button type="button" aria-label={t.newChatIn(project.name)} title={t.newChatIn(project.name)} onClick={onNewChat} className={iconButton}>
          <Plus width={14} height={14} />
        </button>
        <button type="button" aria-label={t.settingsFor(project.name)} title={t.settingsFor(project.name)} onClick={onEdit} className={iconButton}>
          <MoreHorizontal />
        </button>
      </div>
      {open && (
        <div id={listId} className="ml-3 border-l border-line pl-1.5">
          {count === 0 ? (
            <p className="px-2 py-1 text-[11px] text-muted">{t.empty}</p>
          ) : (
            <ul aria-label={project.name} className="flex flex-col">
              {children}
            </ul>
          )}
        </div>
      )}
    </li>
  );
}

function RowTitle({ title, streaming }: { title: string; streaming: boolean }) {
  const t = useT().history;
  return (
    <>
      {streaming && (
        <span aria-hidden="true" className="mr-1.5 inline-block size-1.5 rounded-full bg-accent align-middle motion-safe:animate-pulse" />
      )}
      {displayTitle(title, t)}
      {streaming && <span className="sr-only">{t.replying}</span>}
    </>
  );
}

export function SearchResults({
  results,
  currentConversationId,
  onOpen,
  projectName,
}: {
  results: { hits: SearchHit[] } | { error: string } | null;
  currentConversationId: string | null;
  onOpen: (id: string) => void;
  /** The project of a chat, shown under its title. */
  projectName?: (conversationId: string) => string | null;
}) {
  const t = useT().history;
  if (results === null) {
    return (
      <p role="status" className="px-2 py-1 text-[12px] text-muted">
        {t.searching}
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
        {t.noMatches}
      </p>
    );
  }
  return (
    <ul aria-label={t.searchResults} className="flex flex-col">
      {results.hits.map((hit, i) => (
        <li key={`${hit.conversationId}-${hit.messageId ?? "title"}-${i}`}>
          <button
            type="button"
            aria-current={hit.conversationId === currentConversationId ? "true" : undefined}
            onClick={() => onOpen(hit.conversationId)}
            className="flex w-full flex-col items-start gap-0.5 rounded-md px-2 py-1.5 text-left hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none"
          >
            <span className="w-full truncate text-[12px] font-medium">{displayTitle(hit.title, t)}</span>
            {projectName?.(hit.conversationId) && (
              <span className="w-full truncate text-[10px] text-muted">{projectName(hit.conversationId)}</span>
            )}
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

function Row({ conversation: c, row, setRow, act, focusSearch, currentConversationId, streaming, onOpen, onRename, onPin, onDelete, onExport, projects, onMove }: RowProps) {
  const { history: t, projects: tp } = useT();
  const mode = row?.id === c.id ? row.mode : null;
  const running = streaming.has(c.id);
  const title = displayTitle(c.title, t);
  const moreButton = useRef<HTMLButtonElement>(null);
  const renameInput = useRef<HTMLInputElement>(null);
  const confirmButton = useRef<HTMLButtonElement>(null);
  const [draft, setDraft] = useState(c.title);
  const moveSelect = useRef<HTMLSelectElement>(null);
  const [target, setTarget] = useState(c.projectId ?? "");

  useEffect(() => {
    if (mode === "rename") {
      renameInput.current?.focus();
      renameInput.current?.select();
    } else if (mode === "move") {
      moveSelect.current?.focus();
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
          aria-label={t.actionsFor(title)}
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
        <div role="group" aria-label={t.actionsFor(title)} className="flex flex-wrap gap-0.5 px-1.5 pb-1">
          <button type="button" className={actionButton} onClick={() => {
            setDraft(c.title);
            setRow({ id: c.id, mode: "rename" });
          }}>
            {t.rename}
          </button>
          <button
            type="button"
            className={actionButton}
            onClick={() => void act(async () => {
              await onPin(c.id, !c.pinned);
              return null;
            })}
          >
            {c.pinned ? t.unpin : t.pin}
          </button>
          {projects && projects.length > 0 && (
            <button
              type="button"
              className={actionButton}
              onClick={() => {
                setTarget(c.projectId ?? "");
                setRow({ id: c.id, mode: "move" });
              }}
            >
              {tp.move}
            </button>
          )}
          <button
            type="button"
            className={actionButton}
            onClick={() => void act(async () => {
              const path = await onExport(c.id, "markdown");
              return path ? t.exportedTo(path) : null;
            })}
          >
            {t.exportMarkdown}
          </button>
          <button
            type="button"
            className={actionButton}
            onClick={() => void act(async () => {
              const path = await onExport(c.id, "json");
              return path ? t.exportedTo(path) : null;
            })}
          >
            {t.exportJson}
          </button>
          <button
            type="button"
            className={`${actionButton} text-danger`}
            disabled={running}
            title={running ? t.stopReplyFirst : undefined}
            onClick={() => setRow({ id: c.id, mode: "delete" })}
          >
            {t.delete}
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
            aria-label={t.chatTitle}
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
            {t.save}
          </button>
          <button type="button" className={smallButton} onClick={back}>
            {t.cancel}
          </button>
        </form>
      )}
      {mode === "move" && (
        <form
          className="flex flex-wrap items-center gap-1 px-1.5 pb-1"
          onSubmit={(e) => {
            e.preventDefault();
            const project = target === "" ? null : (projects?.find((p) => p.id === target) ?? null);
            if ((project?.id ?? null) === c.projectId) {
              back();
              return;
            }
            void act(async () => {
              await onMove(c.id, project?.id ?? null);
              return project ? tp.movedTo(project.name) : tp.movedOut;
            }).then((ok) => {
              if (ok) {
                setRow(null);
                // The row is in another group now: its button is gone.
                focusSearch();
              }
            });
          }}
        >
          <select
            ref={moveSelect}
            value={target}
            aria-label={tp.moveTarget}
            onChange={(e) => setTarget(e.target.value)}
            className="w-full min-w-0 rounded-md border border-line bg-surface px-2 py-1 text-[12px] focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none"
          >
            <option value="">{tp.none}</option>
            {projects?.map((p) => (
              <option key={p.id} value={p.id}>
                {p.name}
              </option>
            ))}
          </select>
          <button type="submit" className={smallButton}>
            {tp.moveNow}
          </button>
          <button type="button" className={smallButton} onClick={back}>
            {t.cancel}
          </button>
        </form>
      )}
      {mode === "delete" && (
        <div role="group" aria-label={t.confirmDelete} className="flex flex-col gap-1 px-2 pb-1.5 text-[11px]">
          <p className="break-words">{t.deleteQuestion(title)}</p>
          <div className="flex gap-1">
            <button
              ref={confirmButton}
              type="button"
              className={`${smallButton} border-danger/40 text-danger`}
              onClick={() => void act(async () => {
                await onDelete(c.id);
                return t.deleted;
              }).then((ok) => {
                if (ok) {
                  setRow(null);
                  focusSearch();
                }
              })}
            >
              {t.delete}
            </button>
            <button type="button" className={smallButton} onClick={back}>
              {t.cancel}
            </button>
          </div>
        </div>
      )}
    </li>
  );
}
