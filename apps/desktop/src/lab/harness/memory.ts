import type {
  MemoryConflict,
  MemoryDeleteAllReport,
  MemoryEntry,
  MemoryKind,
  MemoryOverview,
  MemoryPatch,
  MemorySaveResult,
} from "../../lib/memory";
import type { ProviderError } from "../../lib/types";

// The memory commands of the fake backend (see backend.ts), with the rules the UI depends on: off
// by default, adding and editing need memory to be on, secrets need a confirmation.

export interface MemorySeed {
  enabled?: boolean;
  allowRemote?: boolean;
  /** Newest first. */
  entries?: { content: string; kind?: MemoryKind; pinned?: boolean; useCount?: number }[];
  /** Pairs of indexes into `entries`. */
  conflicts?: [number, number][];
  backups?: number;
  problem?: string;
  /** What `memory_export` answers; null is a cancelled dialog. */
  exportPath?: string | null;
  /** What could not be deleted by `memory_delete_all`. */
  residue?: string;
}

const invalid = (message: string): ProviderError => ({ code: "invalidRequest", message });

export class FakeMemory {
  private enabled: boolean;
  private allowRemote: boolean;
  private entries: MemoryEntry[];
  private open: { id: number; first: string; second: string }[];
  private backups: number;
  private nextId = 0;

  constructor(private readonly seed: MemorySeed) {
    this.enabled = seed.enabled ?? false;
    this.allowRemote = seed.allowRemote ?? false;
    this.backups = seed.backups ?? 0;
    this.entries = (seed.entries ?? []).map((e) => ({
      ...this.entry(e.kind ?? "longTerm", e.content),
      pinned: e.pinned ?? false,
      useCount: e.useCount ?? 0,
    }));
    this.open = (seed.conflicts ?? []).map(([a, b], id) => ({
      id,
      first: this.entries[a]?.id ?? "",
      second: this.entries[b]?.id ?? "",
    }));
  }

  private entry(kind: MemoryKind, content: string): MemoryEntry {
    const now = Date.now();
    return {
      id: `memory-${String(this.nextId++)}`,
      kind,
      title: content.slice(0, 60),
      content,
      origin: "user",
      pinned: kind === "preference",
      createdAt: now,
      updatedAt: now,
      useCount: 0,
      expiresAt: null,
    };
  }

  private overview(): MemoryOverview {
    return {
      enabled: this.enabled,
      allowRemote: this.allowRemote,
      total: this.entries.length,
      conflicts: this.open.length,
      backups: this.backups,
      problem: this.seed.problem ?? null,
      notices: [],
    };
  }

  private remove(id: string): void {
    this.entries = this.entries.filter((e) => e.id !== id);
    this.open = this.open.filter((c) => c.first !== id && c.second !== id);
  }

  private find(id: unknown): MemoryEntry {
    const found = this.entries.find((e) => e.id === id);
    // eslint-disable-next-line @typescript-eslint/only-throw-error -- mirrors the real IPC rejection
    if (!found) throw { code: "notFound", message: "this memory no longer exists" };
    return found;
  }

  private needOn(): void {
    // eslint-disable-next-line @typescript-eslint/only-throw-error -- mirrors the real IPC rejection
    if (!this.enabled) throw invalid("memory is turned off");
  }

  private sensitive(content: unknown, confirmed: unknown): MemorySaveResult | null {
    return typeof content === "string" && /password:/i.test(content) && confirmed !== true
      ? { result: "sensitive", kinds: ["password"] }
      : null;
  }

  /** The answer to a memory command, or undefined when `cmd` is not one. */
  handle(cmd: string, args: Record<string, unknown>): unknown {
    switch (cmd) {
      case "memory_overview":
        return this.overview();
      case "memory_configure":
        if (typeof args.enabled === "boolean") this.enabled = args.enabled;
        if (typeof args.allowRemote === "boolean") this.allowRemote = args.allowRemote;
        return this.overview();
      case "memory_list": {
        const query = String(args.query).trim().toLowerCase();
        const limit = Number(args.limit);
        if (query !== "") return this.entries.filter((e) => e.content.toLowerCase().includes(query)).slice(0, limit);
        return this.entries.slice(Number(args.offset), Number(args.offset) + limit);
      }
      case "memory_add": {
        this.needOn();
        const content = String(args.content);
        const existing = this.entries.find((e) => e.content === content);
        if (existing) return { result: "duplicate", entry: existing } satisfies MemorySaveResult;
        const question = this.sensitive(content, args.confirmSensitive);
        if (question) return question;
        const entry = this.entry(args.kind as MemoryKind, content);
        this.entries = [entry, ...this.entries];
        return { result: "saved", entry } satisfies MemorySaveResult;
      }
      case "memory_update": {
        this.needOn();
        const patch = args.patch as MemoryPatch;
        const question = this.sensitive(patch.content, patch.confirmSensitive);
        if (question) return question;
        const current = this.find(args.id);
        const entry: MemoryEntry = {
          ...current,
          ...(patch.content !== undefined && { content: patch.content, title: patch.content.slice(0, 60) }),
          ...(patch.pinned !== undefined && { pinned: patch.pinned }),
        };
        this.entries = this.entries.map((e) => (e.id === entry.id ? entry : e));
        return { result: "saved", entry } satisfies MemorySaveResult;
      }
      case "memory_delete":
        this.remove(this.find(args.id).id);
        return null;
      case "memory_conflicts":
        return this.open.map(
          (c): MemoryConflict => ({ id: c.id, first: this.find(c.first), second: this.find(c.second) }),
        );
      case "memory_resolve_conflict": {
        const conflict = this.open.find((c) => c.id === args.id);
        if (conflict && args.resolution === "keepFirst") this.remove(conflict.second);
        if (conflict && args.resolution === "keepSecond") this.remove(conflict.first);
        this.open = this.open.filter((c) => c.id !== args.id);
        return null;
      }
      case "memory_delete_all": {
        const report: MemoryDeleteAllReport = {
          deleted: this.entries.length,
          copiesDeleted: this.backups,
          residue: this.seed.residue ?? null,
        };
        this.entries = [];
        this.open = [];
        this.backups = 0;
        return report;
      }
      case "memory_export":
        return this.seed.exportPath ?? null;
      default:
        return undefined;
    }
  }
}
