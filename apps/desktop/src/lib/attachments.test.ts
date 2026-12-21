import { describe, expect, it } from "vitest";
import { catalogs } from "../i18n/catalog";
import {
  bytesToBase64,
  classifyFile,
  composeMessage,
  decodeText,
  displayName,
  extensionForLanguage,
  extensionOf,
  fenceFor,
  formatBytes,
  formatTextFile,
  imageDataUrl,
  imageDimensions,
  imageProblem,
  IMAGE_OMITTED,
  MAX_IMAGE_BYTES,
  MAX_IMAGES,
  MAX_REQUEST_IMAGE_CHARS,
  MAX_REQUEST_TEXT_BYTES,
  MAX_TEXT_BYTES,
  sniffImageType,
  textProblem,
  utf8Length,
  withoutImages,
  suggestedFileName,
  withFinalNewline,
} from "./attachments";

const en = catalogs.en.chat.attachments;
const de = catalogs.de.chat.attachments;

describe("classifyFile", () => {
  it("accepts the four image types up to 10 MiB", () => {
    for (const type of ["image/png", "image/jpeg", "image/webp", "image/gif"]) {
      expect(classifyFile({ name: "a", type, size: 10 }, en)).toEqual({ kind: "image", mimeType: type });
    }
    expect(classifyFile({ name: "a.png", type: "image/png", size: MAX_IMAGE_BYTES }, en).kind).toBe("image");
    const big = classifyFile({ name: "a.png", type: "image/png", size: MAX_IMAGE_BYTES + 1 }, en);
    expect(big).toMatchObject({ kind: "rejected" });
    expect(big.kind === "rejected" && big.reason).toContain("10 MiB");
  });

  it("refuses other image types such as SVG and BMP", () => {
    for (const type of ["image/svg+xml", "image/bmp", "image/tiff"]) {
      expect(classifyFile({ name: "x", type, size: 5 }, en).kind).toBe("rejected");
    }
  });

  it("accepts text by MIME type or, without one, by extension, up to 512 KiB", () => {
    expect(classifyFile({ name: "a.txt", type: "text/plain", size: 5 }, en).kind).toBe("text");
    expect(classifyFile({ name: "a.json", type: "application/json", size: 5 }, en).kind).toBe("text");
    expect(classifyFile({ name: "main.rs", type: "", size: 5 }, en).kind).toBe("text");
    expect(classifyFile({ name: "run.sh", type: "application/octet-stream", size: 5 }, en).kind).toBe("text");
    expect(classifyFile({ name: "a.txt", type: "text/plain", size: MAX_TEXT_BYTES }, en).kind).toBe("text");
    const big = classifyFile({ name: "a.txt", type: "text/plain", size: MAX_TEXT_BYTES + 1 }, en);
    expect(big.kind === "rejected" && big.reason).toContain("512 KiB");
  });

  it("refuses everything else with a reason that names the file", () => {
    for (const [name, type] of [
      ["a.pdf", "application/pdf"],
      ["a.zip", "application/zip"],
      ["a.exe", "application/x-msdownload"],
      ["noext", ""],
      ["a.mp3", "audio/mpeg"],
    ] as const) {
      const verdict = classifyFile({ name, type, size: 5 }, en);
      expect(verdict.kind).toBe("rejected");
      expect(verdict.kind === "rejected" && verdict.reason).toContain(name);
    }
  });

  it("refuses empty files", () => {
    expect(classifyFile({ name: "a.txt", type: "text/plain", size: 0 }, en).kind).toBe("rejected");
    expect(classifyFile({ name: "a.png", type: "image/png", size: 0 }, en).kind).toBe("rejected");
  });

  it("ignores a MIME parameter and case", () => {
    expect(classifyFile({ name: "a", type: "Text/Plain; charset=utf-8", size: 3 }, en).kind).toBe("text");
    expect(classifyFile({ name: "a", type: "IMAGE/PNG", size: 3 }, en).kind).toBe("image");
  });
});

describe("decodeText", () => {
  const enc = (s: string) => new TextEncoder().encode(s);
  it("decodes UTF-8 and drops a byte order mark", () => {
    expect(decodeText(enc("héllo ✓"), "a.txt", en)).toEqual({ ok: true, text: "héllo ✓" });
    expect(decodeText(new Uint8Array([0xef, 0xbb, 0xbf, 0x68, 0x69]), "a.txt", en)).toEqual({ ok: true, text: "hi" });
  });
  it("rejects NUL bytes, invalid UTF-8 and oversized input", () => {
    const nul = decodeText(new Uint8Array([0x61, 0x00, 0x62]), "bin.dat", en);
    expect(nul.ok).toBe(false);
    expect(!nul.ok && nul.reason).toContain("binary");
    expect(decodeText(new Uint8Array([0xff, 0xfe, 0x41]), "a.txt", en).ok).toBe(false);
    expect(decodeText(new Uint8Array(MAX_TEXT_BYTES + 1).fill(97), "big.txt", en).ok).toBe(false);
    expect(decodeText(new Uint8Array(MAX_TEXT_BYTES).fill(97), "ok.txt", en).ok).toBe(true);
  });
});

describe("sniffImageType", () => {
  it("recognises the four formats by their first bytes", () => {
    expect(sniffImageType(new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]))).toBe("image/png");
    expect(sniffImageType(new Uint8Array([0xff, 0xd8, 0xff, 0xe0]))).toBe("image/jpeg");
    expect(sniffImageType(new TextEncoder().encode("GIF89a...."))).toBe("image/gif");
    expect(sniffImageType(new TextEncoder().encode("GIF87a...."))).toBe("image/gif");
    expect(sniffImageType(new TextEncoder().encode("RIFF\0\0\0\0WEBPVP8 "))).toBe("image/webp");
  });
  it("returns null for anything else", () => {
    expect(sniffImageType(new TextEncoder().encode("<svg xmlns='http://www.w3.org/2000/svg'/>"))).toBeNull();
    expect(sniffImageType(new TextEncoder().encode("RIFF\0\0\0\0WAVEfmt "))).toBeNull();
    expect(sniffImageType(new Uint8Array([]))).toBeNull();
  });
});

describe("base64 and data URLs", () => {
  it("encodes bytes", () => {
    expect(bytesToBase64(new TextEncoder().encode("Hello"))).toBe("SGVsbG8=");
    expect(bytesToBase64(new Uint8Array([]))).toBe("");
  });
  it("handles inputs larger than one chunk", () => {
    const bytes = new Uint8Array(100_000).map((_, i) => i % 251);
    const decoded = Uint8Array.from(atob(bytesToBase64(bytes)), (c) => c.charCodeAt(0));
    expect(decoded).toEqual(bytes);
  });
  it("builds a data: URL (never blob:)", () => {
    expect(imageDataUrl({ mimeType: "image/png", data: "QUJD" })).toBe("data:image/png;base64,QUJD");
  });
});

describe("names", () => {
  it("displayName removes paths, control and bidi characters and backticks, and cuts long names", () => {
    expect(displayName("C:\\Users\\me\\notes.txt")).toBe("notes.txt");
    expect(displayName("/tmp/a/b.md")).toBe("b.md");
    expect(displayName("a\nb\u202e.txt`")).toBe("ab.txt");
    expect(displayName("")).toBe("file");
    expect(Array.from(displayName("x".repeat(500))).length).toBe(120);
  });
  it("extensionOf", () => {
    expect(extensionOf("a.TXT")).toBe("txt");
    expect(extensionOf("archive.tar.gz")).toBe("gz");
    expect(extensionOf(".bashrc")).toBe("");
    expect(extensionOf("noext")).toBe("");
    expect(extensionOf("trailing.")).toBe("");
  });
  it("formatBytes", () => {
    expect(formatBytes(1, en)).toBe("1 byte");
    expect(formatBytes(512, en)).toBe("512 bytes");
    expect(formatBytes(2048, en)).toBe("2 KiB");
    expect(formatBytes(10 * 1024 * 1024, en)).toBe("10 MiB");
    expect(formatBytes(1.5 * 1024 * 1024, en)).toBe("1.5 MiB");
    expect(formatBytes(1, de)).toBe("1 Byte");
    expect(formatBytes(512, de)).toBe("512 Byte");
    expect(classifyFile({ name: "a.txt", type: "text/plain", size: 0 }, de)).toEqual({ kind: "rejected", reason: "a.txt: Die Datei ist leer." });
  });
});

describe("fenced text files", () => {
  it("uses a fence longer than any backtick run in the text", () => {
    expect(fenceFor("plain")).toBe("```");
    expect(fenceFor("a ``` b")).toBe("````");
    expect(fenceFor("`````x")).toBe("``````");
  });
  it("heads the block with the file name and keeps the content intact", () => {
    expect(formatTextFile({ name: "notes.md", text: "# Hi\n" })).toBe("File: notes.md\n```md\n# Hi\n```");
    expect(formatTextFile({ name: "a.txt", text: "no newline" })).toBe("File: a.txt\n```txt\nno newline\n```");
  });
  it("cannot be closed early by content that contains fences", () => {
    const out = formatTextFile({ name: "x.md", text: "```js\nalert(1)\n```\n" });
    expect(out.startsWith("File: x.md\n````md\n")).toBe(true);
    expect(out.endsWith("\n````")).toBe(true);
  });
  it("cleans the name and ignores odd extensions for the fence language", () => {
    expect(formatTextFile({ name: "evil`name\n.txt", text: "x" })).toBe("File: evilname.txt\n```txt\nx\n```");
    expect(formatTextFile({ name: "a.verylongextension", text: "x" })).toContain("\n```\nx\n```");
  });
  it("composeMessage joins typed text and files with blank lines", () => {
    expect(composeMessage("  Explain this  ", [{ name: "a.py", text: "print(1)" }])).toBe(
      "Explain this\n\nFile: a.py\n```py\nprint(1)\n```",
    );
    expect(composeMessage("", [{ name: "a.py", text: "x" }])).toBe("File: a.py\n```py\nx\n```");
    expect(composeMessage("only text", [])).toBe("only text");
  });
});

describe("language to file name", () => {
  it("maps common languages to extensions, case-insensitively", () => {
    expect(extensionForLanguage("python")).toBe("py");
    expect(extensionForLanguage("TypeScript")).toBe("ts");
    expect(extensionForLanguage("rust")).toBe("rs");
    expect(extensionForLanguage("c++")).toBe("cpp");
    expect(extensionForLanguage("bash")).toBe("sh");
    expect(extensionForLanguage("json")).toBe("json");
  });
  it("falls back to txt for unknown or missing languages", () => {
    expect(extensionForLanguage("klingon")).toBe("txt");
    expect(extensionForLanguage(null)).toBe("txt");
    expect(extensionForLanguage("constructor")).toBe("txt"); // not an inherited object property
    expect(extensionForLanguage("__proto__")).toBe("txt");
  });
  it("suggests a snippet name", () => {
    expect(suggestedFileName("py")).toBe("snippet.py");
    expect(suggestedFileName(null)).toBe("snippet.txt");
    expect(suggestedFileName("dockerfile")).toBe("Dockerfile");
  });
});

describe("imageProblem", () => {
  const image = (chars: number) => ({ mimeType: "image/png", data: "A".repeat(chars) });
  it("is null for a normal request", () => {
    expect(imageProblem([{ images: [image(10)] }, {}], en)).toBeNull();
    expect(imageProblem([], en)).toBeNull();
  });
  it("refuses more than four images in one message", () => {
    expect(imageProblem([{ images: Array.from({ length: MAX_IMAGES + 1 }, () => image(1)) }], en)).toContain("at most 4");
  });
  it("refuses a request whose images are too large together", () => {
    const half = Math.ceil(MAX_REQUEST_IMAGE_CHARS / 2) + 1;
    expect(imageProblem([{ images: [image(half)] }, { images: [image(half)] }], en)).toContain("too large");
  });
});

describe("classifyFile with sniffed bytes", () => {
  const pngHead = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
  it("treats an untyped or octet-stream file with image bytes as that image", () => {
    expect(classifyFile({ name: "x", type: "", size: 10 }, en, pngHead)).toEqual({ kind: "image", mimeType: "image/png" });
    expect(classifyFile({ name: "x.bin", type: "application/octet-stream", size: 10 }, en, pngHead)).toEqual({
      kind: "image",
      mimeType: "image/png",
    });
  });
  it("does not let bytes override a declared type", () => {
    expect(classifyFile({ name: "x.txt", type: "text/plain", size: 10 }, en, pngHead)).toEqual({ kind: "text" });
  });
});

describe("imageDimensions", () => {
  const view = (bytes: Uint8Array) => new DataView(bytes.buffer);
  it("reads PNG, GIF, JPEG and WebP headers", () => {
    const png = new Uint8Array(24);
    view(png).setUint32(16, 640);
    view(png).setUint32(20, 480);
    expect(imageDimensions(png, "image/png")).toEqual({ width: 640, height: 480 });

    const gif = new Uint8Array([0x47, 0x49, 0x46, 0x38, 0x39, 0x61, 0x40, 0x01, 0xf0, 0x00]);
    expect(imageDimensions(gif, "image/gif")).toEqual({ width: 320, height: 240 });

    // SOI, an APP0 segment of 16 bytes, then SOF0 with height 100 and width 200.
    const jpeg = new Uint8Array([
      0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10, ...new Array<number>(14).fill(0),
      0xff, 0xc0, 0x00, 0x11, 0x08, 0x00, 0x64, 0x00, 0xc8, 0x03,
    ]);
    expect(imageDimensions(jpeg, "image/jpeg")).toEqual({ width: 200, height: 100 });

    const webp = new Uint8Array(30);
    webp.set([0x56, 0x50, 0x38, 0x58], 12); // "VP8X"
    webp.set([0x3f, 0x1f, 0x00], 24); // width - 1 = 7999
    webp.set([0x0f, 0x00, 0x00], 27); // height - 1 = 15
    expect(imageDimensions(webp, "image/webp")).toEqual({ width: 8000, height: 16 });
  });
  it("returns null for short or broken headers", () => {
    expect(imageDimensions(new Uint8Array(10), "image/png")).toBeNull();
    expect(imageDimensions(new Uint8Array([0xff, 0xd8, 0x00, 0x00]), "image/jpeg")).toBeNull();
    expect(imageDimensions(new Uint8Array(30), "image/webp")).toBeNull();
  });
});

describe("withFinalNewline", () => {
  it("ends saved code with exactly one added newline", () => {
    expect(withFinalNewline("x = 1")).toBe("x = 1\n");
    expect(withFinalNewline("x = 1\n")).toBe("x = 1\n");
    expect(withFinalNewline("")).toBe("");
  });
});

describe("request text limit", () => {
  it("counts UTF-8 bytes without encoding", () => {
    for (const text of ["", "abc", "é", "€", "😀", "a\u00e9\u20ac\ud83d\ude00", "\ud800x"]) {
      expect(utf8Length(text), text).toBe(new TextEncoder().encode(text).length);
    }
  });
  it("refuses a request whose text is over the limit, counting all messages", () => {
    expect(textProblem([{ content: "abc" }], en, 3)).toBeNull();
    expect(textProblem([{ content: "ab" }, { content: "€" }], en, 4)).toMatch(/too large to send/);
    expect(textProblem([{ content: "x".repeat(MAX_REQUEST_TEXT_BYTES) }], en)).toBeNull();
    expect(textProblem([{ content: "x".repeat(MAX_REQUEST_TEXT_BYTES) }, { content: "y" }], en)).toMatch(/over 4 MiB/);
  });
});

describe("withoutImages", () => {
  const image = { mimeType: "image/png", data: "AAAA" };
  it("replaces each image with a marker and counts them", () => {
    const { messages, omitted } = withoutImages([
      { role: "user" as const, content: "look", images: [image, image] },
      { role: "assistant" as const, content: "a cat" },
      { role: "user" as const, content: "", images: [image] },
    ]);
    expect(omitted).toBe(3);
    expect(messages[0]).toEqual({ role: "user", content: `look\n\n${IMAGE_OMITTED} ${IMAGE_OMITTED}` });
    expect(messages[1]).toEqual({ role: "assistant", content: "a cat" });
    expect(messages[2]).toEqual({ role: "user", content: IMAGE_OMITTED });
    expect(IMAGE_OMITTED).toBe("[image omitted: model has no vision]");
  });
  it("changes nothing without images", () => {
    const input = [{ role: "user" as const, content: "hi" }];
    expect(withoutImages(input)).toEqual({ messages: input, omitted: 0 });
  });
});
