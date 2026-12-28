import type {
  Conversation,
  ConversationSummary,
  DeleteAllReport,
  MessagePatch,
  NewMessage,
  Project,
  ProjectInput,
  ProviderError,
  StoredImage,
  StoredMessage,
} from "../../lib/types";

// An in-memory stand-in for the stored-conversation commands (src-tauri/src/features/conversations),
// enabled per scenario. Like the Rust store, `get_conversation` leaves out the bytes of images that
// have a thumbnail and `get_message_images` returns them (ADR 0013). Test entry point only.

/** A stored message as seeded by a test: images always carry their bytes here. */
export type SeedMessage = Omit<StoredMessage, "conversationId" | "images" | "createdAt" | "updatedAt"> & {
  images?: { mimeType: string; data: string; thumb?: string }[];
};

export interface SeedConversation {
  id: string;
  title: string;
  messages: SeedMessage[];
  activeLeafId?: string | null;
  providerId?: string | null;
  model?: string | null;
  pinned?: boolean;
  projectId?: string;
  updatedAt?: number;
}

/** What a scenario holds: plain data, so it can be preset before the page loads. */
export interface StoreSeed {
  conversations: SeedConversation[];
  projects?: (ProjectInput & { id: string })[];
  /** What the folder dialog answers. */
  pickedFolder?: string | null;
}

interface Row {
  summary: ConversationSummary;
  systemPrompt: string | null;
  contextSummary: unknown;
  activeLeafId: string | null;
  messages: StoredMessage[];
}

/** Base64 length of `n` bytes is about 4/3 of it; the fake only needs a plausible size. */
const bytesOf = (base64: string) => Math.floor((base64.length * 3) / 4);

export class FakeStore {
  private rows = new Map<string, Row>();
  private projects = new Map<string, Project>();
  private pickedFolder: string | null;
  private clock = 1_700_000_000_000;

  constructor(seed: StoreSeed) {
    this.pickedFolder = seed.pickedFolder ?? null;
    for (const p of seed.projects ?? []) this.projects.set(p.id, { ...p, createdAt: this.clock, updatedAt: this.clock });
    for (const c of seed.conversations) {
      const at = c.updatedAt ?? this.tick();
      const messages = c.messages.map(({ images, ...m }): StoredMessage => ({
        ...m,
        conversationId: c.id,
        ...(images && { images: images.map((i): StoredImage => ({ ...i, bytes: bytesOf(i.data) })) }),
        createdAt: at,
        updatedAt: at,
      }));
      this.rows.set(c.id, {
        summary: {
          id: c.id,
          title: c.title,
          titleSource: "user",
          providerId: c.providerId ?? null,
          model: c.model ?? null,
          pinned: c.pinned ?? false,
          projectId: c.projectId ?? null,
          messageCount: messages.length,
          createdAt: at,
          updatedAt: at,
        },
        systemPrompt: null,
        contextSummary: null,
        activeLeafId: c.activeLeafId ?? messages[messages.length - 1]?.id ?? null,
        messages,
      });
    }
  }

  /** Handles a conversation command; `undefined` when `cmd` is not one. */
  handle(cmd: string, args: Record<string, unknown>): unknown {
    switch (cmd) {
      case "list_conversations":
        return [...this.rows.values()]
          .map((r) => r.summary)
          .sort((a, b) => Number(b.pinned) - Number(a.pinned) || b.updatedAt - a.updatedAt)
          .slice(0, typeof args.limit === "number" ? args.limit : 50);
      case "create_conversation": {
        const id = `c${String(this.rows.size + 1)}-${String(this.tick())}`;
        const at = this.clock;
        const row: Row = {
          summary: {
            id,
            title: "",
            titleSource: "none",
            providerId: str(args.providerId),
            model: str(args.model),
            pinned: false,
            projectId: str(args.projectId),
            messageCount: 0,
            createdAt: at,
            updatedAt: at,
          },
          systemPrompt: str(args.systemPrompt),
          contextSummary: null,
          activeLeafId: null,
          messages: [],
        };
        this.rows.set(id, row);
        return row.summary;
      }
      case "get_conversation": {
        const row = this.row(args.id);
        const outline: Conversation = {
          summary: row.summary,
          systemPrompt: row.systemPrompt,
          contextSummary: row.contextSummary,
          activeLeafId: row.activeLeafId,
          messages: row.messages.map((m) =>
            m.images ? { ...m, images: m.images.map((i) => (i.thumb ? withoutData(i) : i)) } : m,
          ),
        };
        return structuredClone(outline);
      }
      case "get_message_images":
        return structuredClone(this.message(args.messageId).images ?? []);
      case "append_message": {
        const row = this.row(args.conversationId);
        const m = args.message as NewMessage;
        const at = this.tick();
        const stored: StoredMessage = {
          id: m.id ?? `m${String(at)}`,
          conversationId: row.summary.id,
          parentId: m.parentId,
          role: m.role,
          content: m.content,
          ...(m.reasoning !== undefined && { reasoning: m.reasoning }),
          ...(m.files && m.files.length > 0 && { files: m.files }),
          ...(m.images &&
            m.images.length > 0 && { images: m.images.map((i) => ({ ...i, bytes: bytesOf(i.data) })) }),
          status: m.status,
          ...(m.error !== undefined && { error: m.error }),
          createdAt: at,
          updatedAt: at,
        };
        row.messages.push(stored);
        row.activeLeafId = stored.id;
        row.summary = { ...row.summary, messageCount: row.messages.length, updatedAt: at };
        return structuredClone(stored);
      }
      case "update_message": {
        const message = this.message(args.id);
        Object.assign(message, args.patch as MessagePatch, { updatedAt: this.tick() });
        return structuredClone(message);
      }
      case "set_active_leaf":
        this.row(args.conversationId).activeLeafId = str(args.leafId);
        return null;
      case "rename_conversation":
      case "set_auto_title": {
        const row = this.row(args.id);
        row.summary = { ...row.summary, title: str(args.title) ?? "", titleSource: cmd === "rename_conversation" ? "user" : "auto" };
        return row.summary;
      }
      case "set_pinned": {
        const row = this.row(args.id);
        row.summary = { ...row.summary, pinned: args.pinned === true };
        return row.summary;
      }
      case "list_projects":
        return [...this.projects.values()].sort((a, b) => a.name.localeCompare(b.name));
      case "create_project": {
        const at = this.tick();
        const project: Project = { ...(args.project as ProjectInput), id: `p${String(at)}`, createdAt: at, updatedAt: at };
        this.projects.set(project.id, project);
        return project;
      }
      case "update_project": {
        const old = this.projects.get(String(args.id));
        if (!old) notFound("project");
        const project: Project = { ...old, ...(args.project as ProjectInput), updatedAt: this.tick() };
        this.projects.set(project.id, project);
        return project;
      }
      case "delete_project":
        if (!this.projects.delete(String(args.id))) notFound("project");
        for (const row of this.rows.values()) {
          if (row.summary.projectId === args.id) row.summary = { ...row.summary, projectId: null };
        }
        return null;
      case "set_conversation_project": {
        const row = this.row(args.id);
        row.summary = { ...row.summary, projectId: str(args.projectId) };
        return row.summary;
      }
      case "pick_project_folder":
        return this.pickedFolder;
      case "set_context_summary":
        this.row(args.id).contextSummary = args.summary ?? null;
        return null;
      case "update_conversation_model": {
        const row = this.row(args.id);
        row.summary = { ...row.summary, providerId: str(args.providerId), model: str(args.model) };
        return row.summary;
      }
      case "delete_conversation":
        this.row(args.id);
        this.rows.delete(String(args.id));
        return null;
      case "delete_all_conversations": {
        const report: DeleteAllReport = { deleted: this.rows.size, copiesDeleted: 0, snapshotsCleaned: 0, residue: null };
        this.rows.clear();
        return report;
      }
      case "search_conversations": {
        const query = String(args.query).toLowerCase();
        return [...this.rows.values()]
          .filter((r) => r.summary.title.toLowerCase().includes(query))
          .map((r) => ({
            conversationId: r.summary.id,
            title: r.summary.title,
            messageId: null,
            snippet: "",
            updatedAt: r.summary.updatedAt,
          }));
      }
      case "export_conversation":
        return null;
      default:
        return undefined;
    }
  }

  private tick(): number {
    this.clock += 1000;
    return this.clock;
  }

  private row(id: unknown): Row {
    const row = this.rows.get(String(id));
    if (!row) notFound("conversation");
    return row;
  }

  private message(id: unknown): StoredMessage {
    for (const row of this.rows.values()) {
      const found = row.messages.find((m) => m.id === id);
      if (found) return found;
    }
    notFound("message");
  }
}

function withoutData(image: StoredImage): StoredImage {
  return { mimeType: image.mimeType, bytes: image.bytes, ...(image.thumb !== undefined && { thumb: image.thumb }) };
}

const str = (value: unknown): string | null => (typeof value === "string" ? value : null);

function notFound(what: string): never {
  const error: ProviderError = { code: "invalidRequest", message: `${what} not found` };
  // eslint-disable-next-line @typescript-eslint/only-throw-error -- mirrors the real IPC rejection
  throw error;
}
