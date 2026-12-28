import type { Catalog } from "../i18n/catalog";
import type { SteeredMessage, Turn } from "./conversation";
import type { ToolStep, ToolStepReason, ToolStepStatus } from "./types";

/**
 * Tool calls in a chat (ADR 0014): what the user sees of them, what is stored with a reply, and
 * whether a conversation holds content from outside. The results themselves never reach the window;
 * they stay between the backend and the model.
 */

const STATUSES: readonly ToolStepStatus[] = ["waiting", "running", "done", "denied", "failed"];
const REASONS: readonly ToolStepReason[] = [
  "refused",
  "blocked",
  "unanswered",
  "repeated",
  "stopped",
  "limit",
  "invalidCall",
  "timeout",
  "notFound",
  "protected",
  "outside",
  "planning",
  "unsupported",
  "failed",
];
/** Tools whose results are made by Sky itself, not read from somewhere. */
const TRUSTED_TOOLS: readonly string[] = ["current_time", "write_file", "edit_file"];

/** Tools that change files in the task folder. */
export const isWriteTool = (tool: string) => tool === "write_file" || tool === "edit_file";

/** Adds a step or replaces it when it is already known. Steps stay in the order they started. */
export function withStep(steps: readonly ToolStep[] | undefined, step: ToolStep): ToolStep[] {
  const list = steps ?? [];
  return list.some((s) => s.id === step.id) ? list.map((s) => (s.id === step.id ? step : s)) : [...list, step];
}

const isOpen = (step: ToolStep) => step.status === "waiting" || step.status === "running";

/** A reply that ended has no open steps: what was still going on was stopped with it. */
export function closeSteps(steps: readonly ToolStep[]): ToolStep[] {
  return steps.map((s) => (isOpen(s) ? { ...s, status: "failed", reason: "stopped" } : s));
}

/** What the newest step is doing, or null when no tool is busy. */
export function openStep(steps: readonly ToolStep[] | undefined): "waiting" | "running" | null {
  const last = steps?.[steps.length - 1];
  if (!last) return null;
  return last.status === "waiting" || last.status === "running" ? last.status : null;
}

/**
 * Whether these turns hold content that did not come from the user or the model: attached files
 * and images, and what a tool read. Permission questions are stricter then. A tool this version
 * does not know counts as reading.
 */
export function holdsOutsideContent(turns: readonly Turn[]): boolean {
  return turns.some(
    (t) =>
      (t.attachments !== undefined && t.attachments.files.length + t.attachments.images.length > 0) ||
      (t.steps ?? []).some(
        (s) => !TRUSTED_TOOLS.includes(s.tool) && s.status !== "denied" && !(s.status === "failed" && s.reason !== "stopped"),
      ),
  );
}

/**
 * Whether tools are offered to the model in a chat. They need the setting and a model that can call
 * tools. When the server does not say (null), the user has to turn them on in the chat.
 */
export function toolsOffered(setting: boolean, toolCalling: boolean | null, choice: boolean | null): boolean {
  if (!setting || toolCalling === false) return false;
  return choice ?? toolCalling === true;
}

/** Tools of servers the user connected have names the backend makes: `mcp_<server>_<tool>`. */
export const isConnectedTool = (tool: string) => tool.startsWith("mcp_");

/**
 * The question of a connected tool in the user's language. The backend sends one English sentence
 * (`ServerToolCall::plan` in `src-tauri/src/mcp.rs`); any other text is shown as it came.
 */
export function connectedQuestion(summary: string, t: Catalog["tools"]): string {
  const parts = /^(.+?) wants to run its tool "([^"]+)"\.(?: With ([^]+))?$/.exec(summary);
  if (!parts) return summary;
  const [, server = "", tool = "", detail] = parts;
  const question = t.connected.question(server, tool);
  return detail === undefined ? question : `${question} ${t.connected.detail(detail)}`;
}

/** Name of a tool; one this version does not know is shown as it is. */
export function toolLabel(tool: string, t: Catalog["tools"]): string {
  return (t.names as Partial<Record<string, string>>)[tool] ?? (isConnectedTool(tool) ? t.connected.name : tool);
}

/** What a step is doing or how it ended; null when it simply worked. */
export function stepNote(step: ToolStep, t: Catalog["tools"]): string | null {
  if (step.status === "done") return null;
  if (step.status === "waiting" || step.status === "running") return t[step.status];
  return t.reasons[step.reason ?? (step.status === "denied" ? "refused" : "failed")];
}

/** Who asks for a permission: a tool by its name, anything else as the backend wrote it. */
export function sourceLabel(source: string, t: Catalog["tools"]): string {
  return source.startsWith("tool:") ? toolLabel(source.slice("tool:".length), t) : source;
}

/** Most steps kept with a stored reply; more than one run can make. */
const MAX_STORED_STEPS = 50;
/** Longest stored target. With the step limit, and the messages that may join a reply, this stays below the store's 96 KiB. */
const MAX_STORED_TARGET = 120;

function shortTarget(target: string): string {
  const chars = Array.from(target);
  // The end of a path says more than its start.
  return chars.length <= MAX_STORED_TARGET ? target : `…${chars.slice(1 - MAX_STORED_TARGET).join("")}`;
}

/** The steps as they are stored with a reply. */
export function storableSteps(steps: readonly ToolStep[]): ToolStep[] {
  return steps.slice(-MAX_STORED_STEPS).map((s) => ({ ...s, target: shortTarget(s.target) }));
}

/** Reads stored steps back; malformed ones are dropped, and a step is never restored as open. */
export function parseSteps(raw: unknown): ToolStep[] {
  if (!Array.isArray(raw)) return [];
  const steps = raw.flatMap((item: unknown): ToolStep[] => {
    if (typeof item !== "object" || item === null) return [];
    const { id, tool, target, status, reason } = item as Record<string, unknown>;
    if (typeof id !== "number" || !Number.isInteger(id) || typeof tool !== "string" || tool === "") return [];
    const knownStatus = STATUSES.find((s) => s === status);
    if (!knownStatus) return [];
    const knownReason = REASONS.find((r) => r === reason);
    return [
      {
        id,
        tool,
        target: typeof target === "string" ? target : "",
        status: knownStatus,
        ...(knownReason && { reason: knownReason }),
      },
    ];
  });
  return closeSteps(steps);
}

/** Reads stored messages that joined a reply; malformed ones are dropped. */
export function parseSteered(raw: unknown): SteeredMessage[] {
  if (!Array.isArray(raw)) return [];
  return raw.flatMap((item: unknown): SteeredMessage[] => {
    if (typeof item !== "object" || item === null) return [];
    const { id, text, afterStep } = item as Record<string, unknown>;
    return typeof id === "string" && typeof text === "string" && typeof afterStep === "number" ? [{ id, text, afterStep }] : [];
  });
}
