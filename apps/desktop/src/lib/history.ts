import { ipcErrorCode } from "./errors";
import type { ConversationSummary, DeleteAllReport } from "./types";

/**
 * Pure helpers of the history panel (chapter 07 part 3): ordering, search input and the safe
 * rendering of search snippets.
 */

/** The store refuses longer queries. */
export const SEARCH_MAX_CHARS = 500;
/** Typing pauses this long before a search is made. */
export const SEARCH_DEBOUNCE_MS = 200;
/** How many conversations the panel reads (the store's maximum page). */
export const HISTORY_PAGE = 500;
/** The store refuses longer titles. */
export const TITLE_LIMIT = 200;

/** The query that is sent, or null when there is nothing to search for. */
export function searchQuery(input: string): string | null {
  const trimmed = input.trim();
  if (trimmed === "") return null;
  return Array.from(trimmed).slice(0, SEARCH_MAX_CHARS).join("");
}

/** Pinned chats first, then the rest; both newest first (the store's order, enforced again). */
export function groupConversations(list: readonly ConversationSummary[]): {
  pinned: ConversationSummary[];
  recent: ConversationSummary[];
} {
  const byUpdated = [...list].sort((a, b) => b.updatedAt - a.updatedAt);
  return { pinned: byUpdated.filter((c) => c.pinned), recent: byUpdated.filter((c) => !c.pinned) };
}

/** Replaces one summary in a list (after a rename or pin), keeping the order rules. */
export function replaceSummary(list: readonly ConversationSummary[], next: ConversationSummary): ConversationSummary[] {
  return list.map((c) => (c.id === next.id ? next : c));
}

export interface SnippetPart {
  text: string;
  /** Part of the match (rendered as `<mark>`). */
  mark: boolean;
}

const START = "\u0001";
const END = "\u0002";

/**
 * Splits a search snippet into plain and marked parts. The store wraps matches in U+0001 … U+0002;
 * a missing end marker ends the match at the end of the snippet, stray markers are dropped. The
 * parts are rendered as text nodes, never as HTML.
 */
export function snippetParts(snippet: string): SnippetPart[] {
  const parts: SnippetPart[] = [];
  let mark = false;
  let text = "";
  const push = () => {
    if (text === "") return;
    const last = parts[parts.length - 1];
    if (last && last.mark === mark) last.text += text;
    else parts.push({ text, mark });
    text = "";
  };
  for (const ch of snippet) {
    if (ch === START) {
      push();
      mark = true;
    } else if (ch === END) {
      push();
      mark = false;
    } else {
      text += ch;
    }
  }
  push();
  return parts;
}

/** A title for display: stored chats without one yet read "New chat". */
export function displayTitle(title: string): string {
  const trimmed = title.trim();
  return trimmed === "" ? "New chat" : trimmed;
}

/**
 * Whether a failed read of the chat list means the store cannot be used at all (M1): a read-only or
 * unusable database. Anything else (a refused argument, a transient IPC failure) is a list error
 * only and does not stop chats from being saved.
 */
export function storeWideError(err: unknown): boolean {
  const code = ipcErrorCode(err);
  return code === "storeReadOnly" || code === "ioError";
}

/** The panel's message after all chats were deleted. */
export function deleteAllNotice(report: DeleteAllReport): { text: string; error: boolean } {
  const chats = report.deleted === 1 ? "1 chat" : `${report.deleted} chats`;
  if (report.residue !== null) {
    return {
      text: `Deleted ${chats}, but some of Sky's backup copies could not be cleaned, so history may remain there (${report.residue}).`,
      error: true,
    };
  }
  const copies = report.copiesDeleted + report.snapshotsCleaned;
  return {
    text: copies > 0 ? `Deleted ${chats} and cleaned ${copies === 1 ? "1 backup copy" : `${copies} backup copies`}.` : `Deleted ${chats}.`,
    error: false,
  };
}
