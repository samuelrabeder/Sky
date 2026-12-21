import { describe, expect, it } from "vitest";
import { catalogs } from "../i18n/catalog";
import { MAX_IMAGE_BYTES, MAX_TEXT_BYTES } from "./attachments";
import { MAX_TEXT_FILES, readAttachments, type PickedFile } from "./readFiles";

const file = (name: string, type: string, bytes: Uint8Array | string, size?: number): PickedFile => {
  const data = typeof bytes === "string" ? new TextEncoder().encode(bytes) : bytes;
  return {
    name,
    type,
    size: size ?? data.byteLength,
    arrayBuffer: () => Promise.resolve(data.buffer.slice(data.byteOffset, data.byteOffset + data.byteLength) as ArrayBuffer),
  };
};
const png = () => new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 1, 2, 3]);
const none = { files: 0, images: 0 };
const en = catalogs.en.chat.attachments;

describe("readAttachments", () => {
  it("reads a text file", async () => {
    const result = await readAttachments([file("notes.txt", "text/plain", "héllo")], none, en);
    expect(result.notes).toEqual([]);
    expect(result.files).toHaveLength(1);
    expect(result.files[0]).toMatchObject({ name: "notes.txt", text: "héllo", size: 6 });
  });

  it("reads an image as base64 with the sniffed type", async () => {
    const result = await readAttachments([file("pic.png", "image/png", png())], none, en);
    expect(result.images).toHaveLength(1);
    expect(result.images[0]).toMatchObject({ name: "pic.png", mimeType: "image/png" });
    expect(atob(result.images[0]?.data ?? "").length).toBe(11);
  });

  it("does not trust the declared type: a text file called .png is refused", async () => {
    const result = await readAttachments([file("fake.png", "image/png", "<svg onload=alert(1)>")], none, en);
    expect(result.images).toEqual([]);
    expect(result.notes[0]).toContain("not a PNG, JPEG, WebP or GIF");
  });

  it("refuses binary 'text', invalid UTF-8 and unsupported types, with one note each", async () => {
    const result = await readAttachments(
      [
        file("a.txt", "text/plain", new Uint8Array([0x61, 0, 0x62])),
        file("b.txt", "text/plain", new Uint8Array([0xff, 0xfe])),
        file("c.pdf", "application/pdf", "%PDF"),
      ],
      none, en,
    );
    expect(result.files).toEqual([]);
    expect(result.notes).toHaveLength(3);
    expect(result.notes[0]).toContain("binary");
    expect(result.notes[1]).toContain("UTF-8");
    expect(result.notes[2]).toContain("c.pdf");
  });

  it("checks sizes before reading", async () => {
    let read = false;
    const big: PickedFile = {
      name: "big.txt",
      type: "text/plain",
      size: MAX_TEXT_BYTES + 1,
      arrayBuffer: () => {
        read = true;
        return Promise.resolve(new ArrayBuffer(0));
      },
    };
    const bigImage = file("big.png", "image/png", png(), MAX_IMAGE_BYTES + 1);
    const result = await readAttachments([big, bigImage], none, en);
    expect(read).toBe(false);
    expect(result.notes).toHaveLength(2);
  });

  it("allows at most four images per message, counting those already attached", async () => {
    const picked = Array.from({ length: 3 }, (_, i) => file(`p${i}.png`, "image/png", png()));
    const result = await readAttachments(picked, { files: 0, images: 2 }, en);
    expect(result.images).toHaveLength(2);
    expect(result.notes).toEqual(["p2.png: a message can have at most 4 images."]);
  });

  it("allows a limited number of text files", async () => {
    const picked = Array.from({ length: MAX_TEXT_FILES + 1 }, (_, i) => file(`f${i}.txt`, "text/plain", "x"));
    const result = await readAttachments(picked, none, en);
    expect(result.files).toHaveLength(MAX_TEXT_FILES);
    expect(result.notes).toHaveLength(1);
  });

  it("reports an unreadable file and keeps the others", async () => {
    const broken: PickedFile = {
      name: "gone.txt",
      type: "text/plain",
      size: 3,
      arrayBuffer: () => Promise.reject(new Error("denied")),
    };
    const result = await readAttachments([broken, file("ok.txt", "text/plain", "ok")], none, en);
    expect(result.files.map((f) => f.name)).toEqual(["ok.txt"]);
    expect(result.notes).toEqual(["gone.txt: the file could not be read."]);
  });

  it("gives every item its own id", async () => {
    const result = await readAttachments(
      [file("a.txt", "text/plain", "a"), file("b.txt", "text/plain", "b"), file("c.png", "image/png", png())],
      none, en,
    );
    const ids = [...result.files, ...result.images].map((i) => i.id);
    expect(new Set(ids).size).toBe(3);
  });

  it("sniffs files without a useful type: an image without an extension is read as an image", async () => {
    const result = await readAttachments(
      [file("clipboard", "", png()), file("download.bin", "application/octet-stream", png())],
      none, en,
    );
    expect(result.notes).toEqual([]);
    expect(result.images.map((i) => i.mimeType)).toEqual(["image/png", "image/png"]);
  });

  it("still refuses untyped files that are neither images nor known text", async () => {
    const result = await readAttachments([file("blob", "", "hello")], none, en);
    expect(result.images).toEqual([]);
    expect(result.notes[0]).toContain("cannot be attached");
  });

  it("refuses images wider or taller than 8000 pixels (from the header)", async () => {
    const result = await readAttachments(
      [file("wide.png", "image/png", pngOfSize(8001, 10)), file("ok.png", "image/png", pngOfSize(8000, 8000))],
      none, en,
    );
    expect(result.images.map((i) => i.name)).toEqual(["ok.png"]);
    expect(result.notes).toEqual(["wide.png: the image is 8001 × 10 pixels; the limit is 8000 pixels per side."]);
  });

  it("asks the decoder for the size when the header cannot be read, and keeps a thumbnail", async () => {
    const result = await readAttachments([file("a.png", "image/png", png()), file("b.png", "image/png", png())], none, en, {
      decodeSize: () => Promise.resolve({ width: 10, height: 9000 }),
    });
    expect(result.images).toEqual([]);
    expect(result.notes).toHaveLength(2);

    const thumbs = await readAttachments([file("c.png", "image/png", png())], none, en, {
      thumbnail: () => Promise.resolve("data:image/png;base64,VGh1bWI="),
    });
    expect(thumbs.images[0]?.thumb).toBe("data:image/png;base64,VGh1bWI=");
    // Without the browser tools (tests, old WebViews) there is no thumbnail and no size check.
    const plain = await readAttachments([file("d.png", "image/png", png())], none, en);
    expect(plain.images[0]?.thumb).toBeUndefined();
  });
});

function pngOfSize(width: number, height: number): Uint8Array {
  const bytes = new Uint8Array(33);
  bytes.set([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, 0x49, 0x48, 0x44, 0x52]);
  new DataView(bytes.buffer).setUint32(16, width);
  new DataView(bytes.buffer).setUint32(20, height);
  return bytes;
}
