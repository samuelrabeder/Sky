import { reducer, type Action, type Turn, type TurnAttachments, type TurnOrigin, type TurnProvider } from "./conversation";
import { withImageData } from "./lazyImages";
import type { StoredImage } from "./types";

/**
 * A conversation as a tree of turns (chapter 07 part 3). Editing a user message or regenerating a
 * reply adds a sibling (same parent) instead of replacing anything; `leafId` picks the branch that
 * is shown and sent to the model (the active path, from the root down to the leaf).
 */
export interface Tree {
  /** Every turn of every branch, in creation order. */
  turns: Turn[];
  /** The last turn of the active path; null for an empty conversation. */
  leafId: string | null;
}

export const EMPTY_TREE: Tree = { turns: [], leafId: null };

export type TreeAction =
  /** A user message under `parentId` (the leaf, or the parent of an edited message) and its reply. */
  | {
      type: "send";
      parentId: string | null;
      userId: string;
      assistantId: string;
      content: string;
      attachments?: TurnAttachments;
      provider?: TurnProvider;
      origin?: TurnOrigin;
    }
  /** A new reply to the user turn `parentId`, as a sibling of the earlier replies. */
  | { type: "regenerate"; parentId: string; assistantId: string; provider?: TurnProvider; origin?: TurnOrigin }
  /** Shows another branch. Unknown ids change nothing. */
  | { type: "select"; leafId: string }
  /** Replaces the whole tree (a conversation read from the store). */
  | { type: "load"; tree: Tree }
  /** Fills in the image bytes of a stored user turn, loaded after the tree (see `lazyImages`). */
  | { type: "images"; id: string; images: readonly Pick<StoredImage, "mimeType" | "data">[] }
  | Extract<Action, { type: "event" | "finish" | "cancelled" | "failed" }>;

const parentOf = (t: Turn): string | null => t.parentId ?? null;

export function treeReducer(tree: Tree, action: TreeAction): Tree {
  switch (action.type) {
    case "send": {
      if (action.parentId !== null && !tree.turns.some((t) => t.id === action.parentId)) return tree;
      const user: Turn = {
        id: action.userId,
        role: "user",
        parentId: action.parentId,
        content: action.content,
        status: "done",
        ...(action.attachments && { attachments: action.attachments }),
      };
      const reply: Turn = {
        id: action.assistantId,
        role: "assistant",
        parentId: action.userId,
        content: "",
        status: "streaming",
        ...(action.provider && { provider: action.provider }),
        ...(action.origin && { origin: action.origin }),
      };
      return { turns: [...tree.turns, user, reply], leafId: action.assistantId };
    }
    case "regenerate": {
      const parent = tree.turns.find((t) => t.id === action.parentId);
      if (parent?.role !== "user") return tree;
      const reply: Turn = {
        id: action.assistantId,
        role: "assistant",
        parentId: action.parentId,
        content: "",
        status: "streaming",
        ...(action.provider && { provider: action.provider }),
        ...(action.origin && { origin: action.origin }),
      };
      return { turns: [...tree.turns, reply], leafId: action.assistantId };
    }
    case "select":
      if (action.leafId === tree.leafId || !tree.turns.some((t) => t.id === action.leafId)) return tree;
      return { ...tree, leafId: action.leafId };
    case "load":
      return action.tree;
    case "images": {
      const index = tree.turns.findIndex((t) => t.id === action.id);
      const turn = tree.turns[index];
      if (!turn) return tree;
      const next = withImageData(turn, action.images);
      if (next === turn) return tree;
      const turns = [...tree.turns];
      turns[index] = next;
      return { ...tree, turns };
    }
    default: {
      // Updates of one turn: the flat reducer already does them by id, on any list.
      const turns = reducer(tree.turns, action);
      return turns === tree.turns ? tree : { ...tree, turns };
    }
  }
}

/** The children of every turn (key null: the first messages), each list in creation order. */
export function childrenIndex(turns: readonly Turn[]): Map<string | null, Turn[]> {
  const index = new Map<string | null, Turn[]>();
  for (const t of turns) {
    const key = parentOf(t);
    const list = index.get(key);
    if (list) list.push(t);
    else index.set(key, [t]);
  }
  return index;
}

/** The active path, oldest first. A broken parent link ends the path there (never loops). */
export function activePath(tree: Tree): Turn[] {
  if (tree.leafId === null) return [];
  const byId = new Map(tree.turns.map((t) => [t.id, t]));
  const path: Turn[] = [];
  const seen = new Set<string>();
  let id: string | null = tree.leafId;
  while (id !== null && !seen.has(id)) {
    const turn = byId.get(id);
    if (!turn) break;
    seen.add(id);
    path.push(turn);
    id = parentOf(turn);
  }
  return path.reverse();
}

/**
 * A key that changes only when the shape of the tree changes (a turn added, another branch shown,
 * a stored tree loaded), not when a streaming reply grows. Turns are only ever appended, so the
 * count, the leaf and the first and last ids describe the shape.
 */
export function treeShape(tree: Tree): string {
  const first = tree.turns[0]?.id ?? "";
  const last = tree.turns[tree.turns.length - 1]?.id ?? "";
  return `${tree.turns.length}\u0000${tree.leafId ?? ""}\u0000${first}\u0000${last}`;
}

/** Follows the newest child from `id` down to a turn without children (the contract's leaf rule). */
export function deepestLatest(tree: Tree, id: string, index = childrenIndex(tree.turns)): string {
  let current = id;
  const seen = new Set<string>([current]);
  for (;;) {
    const children = index.get(current);
    const newest = children?.[children.length - 1];
    if (!newest || seen.has(newest.id)) return current;
    seen.add(newest.id);
    current = newest.id;
  }
}

/** Where a turn stands among its siblings, for the "‹ 2/3 ›" switcher. */
export interface BranchInfo {
  /** 1-based position. */
  position: number;
  count: number;
  previousId: string | null;
  nextId: string | null;
}

/** Branch positions of the turns on `path` that have siblings (others are left out). */
export function branchInfo(tree: Tree, path: readonly Turn[]): Map<string, BranchInfo> {
  const index = childrenIndex(tree.turns);
  const info = new Map<string, BranchInfo>();
  for (const turn of path) {
    const siblings = (index.get(parentOf(turn)) ?? []).filter((t) => t.role === turn.role);
    if (siblings.length < 2) continue;
    const i = siblings.findIndex((t) => t.id === turn.id);
    if (i < 0) continue;
    info.set(turn.id, {
      position: i + 1,
      count: siblings.length,
      previousId: siblings[i - 1]?.id ?? null,
      nextId: siblings[i + 1]?.id ?? null,
    });
  }
  return info;
}

/**
 * The leaf to show when a stored conversation opens: the stored one if it exists, else the
 * deepest newest turn under the newest first message.
 */
export function initialLeaf(turns: readonly Turn[], stored: string | null): string | null {
  if (stored !== null && turns.some((t) => t.id === stored)) return stored;
  const roots = turns.filter((t) => parentOf(t) === null);
  const newestRoot = roots[roots.length - 1];
  return newestRoot ? deepestLatest({ turns: [...turns], leafId: null }, newestRoot.id) : null;
}

/**
 * The shape-dependent part of the shown branch: which turns it holds (as indices into
 * `tree.turns`) and the sibling positions. Both change only with `treeShape`, so a streaming reply
 * does not walk the tree on every frame; `pathTurns` reads the current turns through it.
 */
export interface PathStructure {
  shape: string;
  indices: number[];
  branches: Map<string, BranchInfo>;
}

export function pathStructure(tree: Tree): PathStructure {
  const path = activePath(tree);
  const position = new Map(tree.turns.map((t, i) => [t.id, i]));
  return {
    shape: treeShape(tree),
    indices: path.map((t) => position.get(t.id) ?? -1),
    branches: branchInfo(tree, path),
  };
}

/**
 * The turns of the active path with their current content. Falls back to walking the tree when
 * `structure` was made for another shape (turns are only appended and updated in place, so the
 * indices stay valid while the shape is the same).
 */
export function pathTurns(tree: Tree, structure: PathStructure): Turn[] {
  if (structure.shape !== treeShape(tree)) return activePath(tree);
  const turns: Turn[] = [];
  for (const i of structure.indices) {
    const turn = tree.turns[i];
    if (!turn) return activePath(tree);
    turns.push(turn);
  }
  return turns;
}
