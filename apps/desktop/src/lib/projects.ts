import type { ConversationSummary, Project } from "./types";

/** Pure helpers for projects: named groups of chats with their own instructions and folder. */

/** The store refuses longer names. */
export const PROJECT_NAME_MAX = 80;

/** Sorted by name, the way the store lists them. */
export function sortProjects(list: readonly Project[]): Project[] {
  return [...list].sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: "base" }) || (a.id < b.id ? -1 : 1));
}

/** Projects whose name contains every word of a search, in any order. */
export function matchingProjects(list: readonly Project[], query: string): Project[] {
  const words = query.toLocaleLowerCase().split(/\s+/).filter((w) => w !== "");
  if (words.length === 0) return [];
  return list.filter((p) => {
    const name = p.name.toLocaleLowerCase();
    return words.every((w) => name.includes(w));
  });
}

/** The chats of one project, newest first. */
export function chatsOf(list: readonly ConversationSummary[], projectId: string): ConversationSummary[] {
  return list.filter((c) => c.projectId === projectId).sort((a, b) => b.updatedAt - a.updatedAt);
}

/** What the model is told about the folder. The path itself grants no access. */
export function folderLine(folder: string): string {
  return `The user keeps the files of this project in this folder: ${folder}`;
}

/**
 * The system prompt of a chat: the general one, then the project's instructions, then its folder.
 * The folder is only named while tools are offered: without them the model could not use it, and
 * the path would leave the computer for nothing.
 */
export function chatSystemPrompt(general: string, project: Project | null, withTools: boolean): string {
  const parts = [general.trim()];
  if (project) {
    parts.push(project.instructions.trim());
    if (withTools && project.folder !== null) parts.push(folderLine(project.folder));
  }
  return parts.filter((p) => p !== "").join("\n\n");
}
