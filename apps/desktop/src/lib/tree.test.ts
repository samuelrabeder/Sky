import { describe, expect, it } from "vitest";
import { historyEntries } from "./conversation";
import {
  activePath,
  branchInfo,
  deepestLatest,
  EMPTY_TREE,
  initialLeaf,
  pathStructure,
  pathTurns,
  treeReducer,
  type Tree,
} from "./tree";

const send = (tree: Tree, parentId: string | null, userId: string, assistantId: string, content = userId): Tree =>
  treeReducer(tree, { type: "send", parentId, userId, assistantId, content });

const finish = (tree: Tree, id: string, text: string): Tree =>
  treeReducer(treeReducer(tree, { type: "event", id, event: { type: "delta", content: text } }), { type: "finish", id });

/** u1 → a1; then u1 edited as u1b → a1b. */
function edited(): Tree {
  let t = send(EMPTY_TREE, null, "u1", "a1");
  t = finish(t, "a1", "first");
  t = send(t, null, "u1b", "a1b", "edited");
  return finish(t, "a1b", "second");
}

describe("treeReducer", () => {
  it("adds a question and a streaming reply under the parent and makes the reply the leaf", () => {
    const t = send(EMPTY_TREE, null, "u1", "a1");
    expect(t.leafId).toBe("a1");
    expect(t.turns.map((x) => [x.id, x.parentId, x.status])).toEqual([
      ["u1", null, "done"],
      ["a1", "u1", "streaming"],
    ]);
  });

  it("ignores a send under an unknown parent", () => {
    const t = send(EMPTY_TREE, null, "u1", "a1");
    expect(send(t, "nope", "u2", "a2")).toBe(t);
  });

  it("keeps the earlier version when a message is edited (siblings)", () => {
    const t = edited();
    expect(t.turns).toHaveLength(4);
    expect(activePath(t).map((x) => x.id)).toEqual(["u1b", "a1b"]);
  });

  it("adds a regenerated reply as a sibling of the earlier one", () => {
    let t = finish(send(EMPTY_TREE, null, "u1", "a1"), "a1", "one");
    t = treeReducer(t, { type: "regenerate", parentId: "u1", assistantId: "a2" });
    expect(t.leafId).toBe("a2");
    expect(t.turns.find((x) => x.id === "a2")?.parentId).toBe("u1");
    expect(t.turns.find((x) => x.id === "a1")?.content).toBe("one");
  });

  it("regenerates only under a user turn", () => {
    const t = finish(send(EMPTY_TREE, null, "u1", "a1"), "a1", "one");
    expect(treeReducer(t, { type: "regenerate", parentId: "a1", assistantId: "x" })).toBe(t);
  });

  it("selects known leaves only", () => {
    const t = edited();
    expect(treeReducer(t, { type: "select", leafId: "a1" }).leafId).toBe("a1");
    expect(treeReducer(t, { type: "select", leafId: "zzz" })).toBe(t);
  });

  it("updates turns on any branch by id", () => {
    let t = send(EMPTY_TREE, null, "u1", "a1");
    t = send(t, null, "u2", "a2");
    t = treeReducer(t, { type: "event", id: "a1", event: { type: "delta", content: "bg" } });
    expect(t.turns.find((x) => x.id === "a1")?.content).toBe("bg");
    expect(t.leafId).toBe("a2");
  });
});

describe("active path", () => {
  it("sends only the active branch to the model", () => {
    const t = edited();
    const history = historyEntries(activePath(t)).map((e) => e.message.content);
    expect(history).toEqual(["edited", "second"]);
    const other = treeReducer(t, { type: "select", leafId: "a1" });
    expect(historyEntries(activePath(other)).map((e) => e.message.content)).toEqual(["u1", "first"]);
  });

  it("stops at a broken parent link and never loops", () => {
    const loop: Tree = {
      turns: [
        { id: "a", role: "user", parentId: "b", content: "", status: "done" },
        { id: "b", role: "assistant", parentId: "a", content: "", status: "done" },
      ],
      leafId: "b",
    };
    expect(activePath(loop).map((x) => x.id)).toEqual(["a", "b"]);
    expect(activePath({ turns: [], leafId: "x" })).toEqual([]);
  });
});

describe("path structure", () => {
  it("reuses the path of the same shape while a reply streams, with its current content", () => {
    let t = send(EMPTY_TREE, null, "u1", "a1");
    t = finish(t, "a1", "first");
    t = send(t, null, "u1b", "a1b", "edited");
    const structure = pathStructure(t);
    expect(structure.branches.get("u1b")).toMatchObject({ position: 2, count: 2 });
    const grown = treeReducer(t, { type: "event", id: "a1b", event: { type: "delta", content: "so" } });
    const turns = pathTurns(grown, structure);
    expect(turns.map((x) => x.id)).toEqual(["u1b", "a1b"]);
    expect(turns[1]?.content).toBe("so");
    expect(turns).toEqual(activePath(grown));
  });

  it("falls back to the tree for another shape", () => {
    const t = edited();
    const structure = pathStructure(t);
    const other = treeReducer(t, { type: "select", leafId: "a1" });
    expect(pathTurns(other, structure).map((x) => x.id)).toEqual(["u1", "a1"]);
    expect(pathTurns(EMPTY_TREE, structure)).toEqual([]);
  });
});

describe("branch switching", () => {
  it("reports position and neighbours of turns with siblings", () => {
    const t = edited();
    const info = branchInfo(t, activePath(t));
    expect(info.get("u1b")).toEqual({ position: 2, count: 2, previousId: "u1", nextId: null });
    expect(info.has("a1b")).toBe(false);
  });

  it("follows the newest child down to a leaf", () => {
    let t = finish(send(EMPTY_TREE, null, "u1", "a1"), "a1", "one");
    t = finish(send(t, "a1", "u2", "a2"), "a2", "two");
    t = finish(send(t, "a1", "u3", "a3"), "a3", "three");
    expect(deepestLatest(t, "u1")).toBe("a3");
    expect(deepestLatest(t, "u2")).toBe("a2");
  });

  it("restores the stored leaf, or the newest branch when it is missing", () => {
    const t = edited();
    expect(initialLeaf(t.turns, "a1")).toBe("a1");
    expect(initialLeaf(t.turns, "gone")).toBe("a1b");
    expect(initialLeaf([], null)).toBeNull();
  });
});
