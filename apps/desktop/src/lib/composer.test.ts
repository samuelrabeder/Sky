import { describe, expect, it } from "vitest";
import {
  NO_ATTACHMENTS,
  startEditing,
  startEditingAttachments,
  stopEditing,
  stopEditingAttachments,
  type DraftFile,
  type DraftImage,
} from "./composer";

describe("composer draft while editing", () => {
  it("keeps the draft apart and restores it afterwards", () => {
    const editing = startEditing({ text: "half-written idea", stash: null }, "Original question");
    expect(editing).toEqual({ text: "Original question", stash: "half-written idea" });
    expect(editing.text).not.toContain("half-written");
    expect(stopEditing(editing)).toEqual({ text: "half-written idea", stash: null });
  });
  it("restores an empty draft as empty", () => {
    expect(stopEditing(startEditing({ text: "", stash: null }, "Q"))).toEqual({ text: "", stash: null });
  });
  it("editing again keeps the first draft, not the edited text", () => {
    const first = startEditing({ text: "draft", stash: null }, "Q1");
    const second = startEditing({ ...first, text: "Q1 changed" }, "Q2");
    expect(stopEditing(second).text).toBe("draft");
  });
  it("stopping without editing changes nothing", () => {
    const state = { text: "typed", stash: null };
    expect(stopEditing(state)).toBe(state);
  });
});

describe("attachments while editing (ADR 0007)", () => {
  const file = (id: string): DraftFile => ({ id, name: `${id}.txt`, text: "x", size: 1 });
  const image = (id: string): DraftImage => ({ id, name: `${id}.png`, mimeType: "image/png", data: "QQ==" });

  it("swaps in the edited message's attachments and brings the draft's back", () => {
    const draft = { files: [file("d")], images: [image("di")], stash: null };
    const editing = startEditingAttachments(draft, { files: [file("e")], images: [] });
    expect(editing.files.map((f) => f.id)).toEqual(["e"]);
    expect(editing.images).toEqual([]);
    const back = stopEditingAttachments(editing);
    expect(back.files.map((f) => f.id)).toEqual(["d"]);
    expect(back.images.map((i) => i.id)).toEqual(["di"]);
    expect(back.stash).toBeNull();
  });

  it("editing again keeps the first draft", () => {
    const first = startEditingAttachments({ ...NO_ATTACHMENTS, files: [file("d")] }, { files: [file("e1")], images: [] });
    const second = startEditingAttachments(first, { files: [file("e2")], images: [] });
    expect(stopEditingAttachments(second).files.map((f) => f.id)).toEqual(["d"]);
  });

  it("stopping without editing changes nothing", () => {
    expect(stopEditingAttachments(NO_ATTACHMENTS)).toBe(NO_ATTACHMENTS);
  });
});
