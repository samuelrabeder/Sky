import type { Catalog } from "../i18n/catalog";
import type { Turn } from "./conversation";
import type { ChatMessage } from "./types";

/**
 * Automatic chat titles (chapter 07 part 3). After the first completed reply the same provider and
 * model are asked for a short title; the answer is cleaned up here. When that fails or returns
 * nothing usable, the first line of the first user message is the title.
 */

/** Upper bound for the title request's output (the contract allows at most 24). */
export const TITLE_MAX_TOKENS = 24;
/** Longest title Sky sets by itself (user titles may be longer, up to the store's 200). */
export const TITLE_MAX_CHARS = 60;
/** How much of the question and the reply goes into the title request. */
const EXCERPT_CHARS = 1500;
/** A title request that takes longer than this is cancelled and the fallback is used. */
export const TITLE_TIMEOUT_MS = 30_000;

export const TITLE_INSTRUCTION =
  "Write a 3-6 word title for this conversation. Reply with the title only: no quotes, no punctuation at the end, no Markdown.";

function excerpt(text: string): string {
  const trimmed = text.trim();
  return trimmed.length <= EXCERPT_CHARS ? trimmed : `${trimmed.slice(0, EXCERPT_CHARS)}…`;
}

/** The typed text of a user turn (without inlined files), or its whole content. */
function typedText(turn: Turn): string {
  return turn.attachments ? turn.attachments.shown : turn.content;
}

/** The messages of the title request: the instruction, then the first exchange as one excerpt. */
export function titleMessages(question: Turn, reply: Turn): ChatMessage[] {
  const asked = excerpt(typedText(question)) || "(attachments only)";
  return [
    { role: "system", content: TITLE_INSTRUCTION },
    {
      role: "user",
      content: `Conversation:\n\nUser: ${asked}\n\nAssistant: ${excerpt(reply.content)}\n\nTitle:`,
    },
  ];
}

/**
 * The exchange a title is made from: the first completed reply on the shown branch and the user
 * message it answers (normally the first exchange of the chat). Null when there is none yet.
 */
export function titleExchange(path: readonly Turn[]): { question: Turn; reply: Turn } | null {
  for (let i = 1; i < path.length; i++) {
    const reply = path[i];
    const question = path[i - 1];
    if (
      reply?.role === "assistant" &&
      reply.status === "done" &&
      reply.content.trim() !== "" &&
      question?.role === "user" &&
      reply.parentId === question.id
    ) {
      return { question, reply };
    }
  }
  return null;
}

/** Cuts at a word boundary when one is close to the limit. */
function clip(text: string, max = TITLE_MAX_CHARS): string {
  const chars = Array.from(text);
  if (chars.length <= max) return text;
  const cut = chars.slice(0, max).join("");
  const space = cut.lastIndexOf(" ");
  return (space >= max / 2 ? cut.slice(0, space) : cut).trimEnd();
}

/**
 * One plain line of at most 60 characters: control characters, Markdown markers, quotes and a
 * leading "Title:" are removed. Returns "" when nothing readable is left.
 */
export function sanitiseTitle(raw: string): string {
  // Reasoning some models still put inline, then the first non-empty line only.
  const withoutThink = raw.replace(/<think>[\s\S]*?(<\/think>|$)/gi, " ");
  const line =
    withoutThink
      .split(/\r?\n/)
      .map((l) => l.trim())
      .find((l) => l !== "") ?? "";
  const cleaned = line
    // eslint-disable-next-line no-control-regex -- control characters are exactly what is removed
    .replace(/[\u0000-\u001f\u007f-\u009f\u200b-\u200f\u2028-\u202e\u2060-\u2064\u2066-\u2069\ufeff]/g, "")
    .replace(/^\s*(#{1,6}\s+|[-*+>]\s+|\d+[.)]\s+)/, "")
    .replace(/^title\s*:\s*/i, "")
    .replace(/[*_`~#]/g, "")
    .replace(/["“”„«»]/g, "")
    .replace(/\s+/g, " ")
    .trim()
    // Single quotes only at the ends: an apostrophe inside a word stays.
    .replace(/^['‘’]+|['‘’]+$/g, "")
    .replace(/[.:;,!-]+$/, "")
    .trim();
  return clip(cleaned);
}

/**
 * The title used when the model gives none: the first non-empty line of the first question; for a
 * message with only attachments the first file name, or "Image".
 */
export function fallbackTitle(question: Turn | undefined, t: Pick<Catalog["history"], "newChat" | "image">): string {
  if (!question) return t.newChat;
  const line = typedText(question)
    .split(/\r?\n/)
    .map((l) => l.trim())
    .find((l) => l !== "");
  const fromText = line ? sanitiseTitle(line) : "";
  if (fromText !== "") return fromText;
  const file = question.attachments?.files[0]?.name;
  if (file) return clip(file);
  return question.attachments?.images.length ? t.image : t.newChat;
}
