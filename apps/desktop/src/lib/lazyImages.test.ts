import { describe, expect, it } from "vitest";
import type { Turn } from "./conversation";
import { lacksImageData, turnsLackingImages, withImageData } from "./lazyImages";
import { treeReducer } from "./tree";

const user = (id: string, images: { mimeType: string; data: string; thumb?: string }[]): Turn => ({
  id,
  role: "user",
  parentId: null,
  content: "look",
  status: "done",
  attachments: { shown: "look", files: [], images: images.map((i, n) => ({ name: `Image ${n + 1}`, ...i })) },
});

const reply: Turn = { id: "r", role: "assistant", parentId: "u", content: "ok", status: "done" };

describe("lazy image bytes", () => {
  it("finds turns whose images still need their bytes", () => {
    const waiting = user("u", [
      { mimeType: "image/png", data: "", thumb: "data:image/png;base64,AA" },
      { mimeType: "image/png", data: "QUJD" },
    ]);
    const ready = user("v", [{ mimeType: "image/png", data: "QUJD" }]);
    expect(lacksImageData(waiting)).toBe(true);
    expect(lacksImageData(ready)).toBe(false);
    expect(lacksImageData(reply)).toBe(false);
    expect(turnsLackingImages([ready, waiting, reply])).toEqual(["u"]);
  });

  it("fills in the loaded bytes and keeps what was there", () => {
    const turn = user("u", [
      { mimeType: "image/png", data: "", thumb: "data:image/png;base64,AA" },
      { mimeType: "image/jpeg", data: "T0xE" },
    ]);
    const next = withImageData(turn, [
      { mimeType: "image/png", data: "TkVX" },
      { mimeType: "image/jpeg", data: "T0xE" },
    ]);
    expect(next.attachments?.images.map((i) => i.data)).toEqual(["TkVX", "T0xE"]);
    expect(next.attachments?.images[0]?.thumb).toBe("data:image/png;base64,AA");
    expect(lacksImageData(next)).toBe(false);
  });

  it("never mixes up pictures: a different count or type changes nothing", () => {
    const turn = user("u", [{ mimeType: "image/png", data: "" }]);
    expect(withImageData(turn, [])).toBe(turn);
    expect(withImageData(turn, [{ mimeType: "image/jpeg", data: "QUJD" }])).toBe(turn);
    expect(withImageData(turn, [{ mimeType: "image/png", data: "" }])).toBe(turn);
    expect(
      withImageData(turn, [
        { mimeType: "image/png", data: "QUJD" },
        { mimeType: "image/png", data: "QUJD" },
      ]),
    ).toBe(turn);
  });

  it("is a tree action on one turn", () => {
    const tree = { turns: [user("u", [{ mimeType: "image/png", data: "" }]), reply], leafId: "r" };
    const next = treeReducer(tree, { type: "images", id: "u", images: [{ mimeType: "image/png", data: "QUJD" }] });
    expect(next.turns[0]?.attachments?.images[0]?.data).toBe("QUJD");
    expect(next.turns[1]).toBe(reply);
    expect(next.leafId).toBe("r");
    expect(treeReducer(tree, { type: "images", id: "missing", images: [] })).toBe(tree);
  });
});
