import type { ContextPlan } from "./context";

// Memory (chapter 08): mirrors src-tauri/src/memory.rs.

export type MemoryKind =
  | "shortTerm"
  | "longTerm"
  | "conversation"
  | "project"
  | "preference"
  | "application"
  | "temporary";

/** The kinds the user can choose when adding a memory. */
export const ADDABLE_KINDS = ["longTerm", "preference", "project", "temporary"] as const satisfies readonly MemoryKind[];

export interface MemoryOverview {
  enabled: boolean;
  /** Memories may be sent to services outside this computer. */
  allowRemote: boolean;
  total: number;
  conflicts: number;
  backups: number;
  /** Why memories are not kept after Sky closes, or cannot be changed. */
  problem: string | null;
  /** What went wrong while opening the database, e.g. that a backup was restored. */
  notices: string[];
}

export interface MemoryEntry {
  id: string;
  kind: MemoryKind;
  title: string;
  content: string;
  origin: "user" | "assistant" | "summary" | "import" | "system";
  /** Part of every request, whatever the message is about. */
  pinned: boolean;
  createdAt: number;
  updatedAt: number;
  useCount: number;
  expiresAt: number | null;
}

export interface MemoryConflict {
  id: number;
  first: MemoryEntry;
  second: MemoryEntry;
}

export type MemoryResolution = "keepBoth" | "keepFirst" | "keepSecond";

export type MemorySaveResult =
  | { result: "saved"; entry: MemoryEntry }
  /** Nothing was stored: the same thing is already remembered. */
  | { result: "duplicate"; entry: MemoryEntry }
  /** Nothing was stored: the text looks like it holds secrets. Ask, then repeat with `confirmSensitive`. */
  | { result: "sensitive"; kinds: string[] };

export interface MemoryPatch {
  content?: string;
  pinned?: boolean;
  confirmSensitive?: boolean;
}

export interface MemoryDeleteAllReport {
  deleted: number;
  copiesDeleted: number;
  /** Set when a copy could not be deleted: memories may remain there. */
  residue: string | null;
}

/** Memories shown per page. */
export const MEMORY_PAGE = 50;

/** Memories never take more than this from a request (`MAX_CONTEXT_TOKENS` in memory.rs). */
export const MAX_MEMORY_TOKENS = 800;

/** The tokens a planned request leaves for memories. */
export function memoryRoom(plan: Pick<Extract<ContextPlan, { ok: true }>, "estimate" | "budget">): number {
  if (plan.budget === null) return MAX_MEMORY_TOKENS;
  return Math.max(0, Math.min(MAX_MEMORY_TOKENS, Math.floor(plan.budget - plan.estimate)));
}
