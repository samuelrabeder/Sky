import type { ImageAttachment } from "./types";

/** Limits of ADR 0007. The backend checks them again. */
export const MAX_TEXT_BYTES = 512 * 1024;
export const MAX_IMAGE_BYTES = 10 * 1024 * 1024;
export const MAX_IMAGES = 4;
/** Longest file name kept for display and for the fenced block heading. */
export const MAX_NAME_CHARS = 120;

export const IMAGE_TYPES = ["image/png", "image/jpeg", "image/webp", "image/gif"] as const;
export type ImageType = (typeof IMAGE_TYPES)[number];

/** Extensions that are read as text when the browser gives no (or a generic) MIME type. */
const TEXT_EXTENSIONS = new Set([
  "txt", "md", "markdown", "json", "jsonl", "csv", "tsv", "log", "xml", "yaml", "yml", "toml", "ini", "cfg",
  "conf", "env", "html", "htm", "css", "scss", "js", "mjs", "cjs", "jsx", "ts", "tsx", "py", "rs", "go", "java",
  "kt", "c", "h", "cpp", "hpp", "cc", "cs", "rb", "php", "swift", "sh", "bash", "zsh", "fish", "ps1", "bat",
  "sql", "lua", "pl", "r", "dart", "scala", "vue", "svelte", "tex", "rst", "diff", "patch", "gradle", "lock",
]);

/** MIME types read as text besides everything under `text/`. */
const TEXT_MIME = new Set([
  "application/json",
  "application/xml",
  "application/x-yaml",
  "application/yaml",
  "application/toml",
  "application/javascript",
  "application/x-sh",
  "application/sql",
]);

/** The part of a name after its last dot, lower case; "" if there is none. */
export function extensionOf(name: string): string {
  const dot = name.lastIndexOf(".");
  return dot > 0 && dot < name.length - 1 ? name.slice(dot + 1).toLowerCase() : "";
}

/** A file name for display: no path, no control or bidirectional characters, cut to 120 characters. */
export function displayName(name: string): string {
  // eslint-disable-next-line no-control-regex -- control characters are what is being removed
  const plain = name.replace(/[\u0000-\u001f\u007f-\u009f\u202a-\u202e\u2066-\u2069`]/g, "");
  const base = plain.split(/[\\/]/).pop()?.trim() ?? "";
  const chars = Array.from(base === "" ? "file" : base);
  return chars.length > MAX_NAME_CHARS ? `${chars.slice(0, MAX_NAME_CHARS - 1).join("")}…` : chars.join("");
}

export interface FileInfo {
  name: string;
  /** MIME type as the browser reports it; may be empty. */
  type: string;
  size: number;
}

export type Classification =
  | { kind: "image"; mimeType: ImageType }
  | { kind: "text" }
  | { kind: "rejected"; reason: string };

/** A MIME type that says nothing about the content (empty or `application/octet-stream`). */
export function isGenericType(type: string): boolean {
  const t = type.toLowerCase().split(";")[0]?.trim() ?? "";
  return t === "" || t === "application/octet-stream";
}

function isImageType(type: string): type is ImageType {
  return (IMAGE_TYPES as readonly string[]).includes(type);
}

export function formatBytes(bytes: number): string {
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(bytes % (1024 * 1024) === 0 ? 0 : 1)} MiB`;
  if (bytes >= 1024) return `${Math.round(bytes / 1024)} KiB`;
  return bytes === 1 ? "1 byte" : `${bytes} bytes`;
}

/**
 * Decides what a dropped, pasted or picked file is, from its type, name and size (content checks
 * come after reading). Only PNG, JPEG, WebP and GIF images and UTF-8 text files qualify. When the
 * type is empty or generic, `head` (the file's first bytes, if read) is sniffed for an image.
 */
export function classifyFile(file: FileInfo, head?: Uint8Array): Classification {
  const name = displayName(file.name);
  const declared = file.type.toLowerCase().split(";")[0]?.trim() ?? "";
  // No (or a generic) type: the first bytes, if given, can still show that it is an image.
  const sniffed = head && isGenericType(declared) ? sniffImageType(head) : null;
  const type = sniffed ?? declared;
  if (type.startsWith("image/")) {
    if (!isImageType(type)) {
      return { kind: "rejected", reason: `${name}: only PNG, JPEG, WebP and GIF images can be attached.` };
    }
    if (file.size > MAX_IMAGE_BYTES) {
      return { kind: "rejected", reason: `${name}: the image is ${formatBytes(file.size)}; the limit is ${formatBytes(MAX_IMAGE_BYTES)}.` };
    }
    if (file.size === 0) return { kind: "rejected", reason: `${name}: the file is empty.` };
    return { kind: "image", mimeType: type };
  }
  const looksText =
    type.startsWith("text/") || TEXT_MIME.has(type) || type.endsWith("+json") || type.endsWith("+xml") ||
    ((type === "" || type === "application/octet-stream") && TEXT_EXTENSIONS.has(extensionOf(name)));
  if (!looksText) {
    return {
      kind: "rejected",
      reason: `${name}: this file type cannot be attached. Use a text file or a PNG, JPEG, WebP or GIF image.`,
    };
  }
  if (file.size > MAX_TEXT_BYTES) {
    return { kind: "rejected", reason: `${name}: the file is ${formatBytes(file.size)}; the limit for text files is ${formatBytes(MAX_TEXT_BYTES)}.` };
  }
  if (file.size === 0) return { kind: "rejected", reason: `${name}: the file is empty.` };
  return { kind: "text" };
}

export type TextResult = { ok: true; text: string } | { ok: false; reason: string };

/** Decodes UTF-8 strictly (a byte order mark is dropped); a NUL byte or invalid UTF-8 is refused. */
export function decodeText(bytes: Uint8Array, name: string): TextResult {
  if (bytes.byteLength > MAX_TEXT_BYTES) {
    return { ok: false, reason: `${name}: the file is larger than ${formatBytes(MAX_TEXT_BYTES)}.` };
  }
  if (bytes.includes(0)) return { ok: false, reason: `${name}: this looks like a binary file, not text.` };
  try {
    const text = new TextDecoder("utf-8", { fatal: true, ignoreBOM: false }).decode(bytes);
    return { ok: true, text: text.charCodeAt(0) === 0xfeff ? text.slice(1) : text };
  } catch {
    return { ok: false, reason: `${name}: the file is not valid UTF-8 text.` };
  }
}

/** The image type from the first bytes, or null if they are none of the four allowed formats. */
export function sniffImageType(bytes: Uint8Array): ImageType | null {
  const at = (i: number) => bytes[i] ?? -1;
  if (at(0) === 0x89 && at(1) === 0x50 && at(2) === 0x4e && at(3) === 0x47 && at(4) === 0x0d && at(5) === 0x0a) {
    return "image/png";
  }
  if (at(0) === 0xff && at(1) === 0xd8 && at(2) === 0xff) return "image/jpeg";
  if (at(0) === 0x47 && at(1) === 0x49 && at(2) === 0x46 && at(3) === 0x38 && (at(4) === 0x37 || at(4) === 0x39)) {
    return "image/gif";
  }
  if (
    at(0) === 0x52 && at(1) === 0x49 && at(2) === 0x46 && at(3) === 0x46 &&
    at(8) === 0x57 && at(9) === 0x45 && at(10) === 0x42 && at(11) === 0x50
  ) {
    return "image/webp";
  }
  return null;
}

/** Base64 of bytes, in chunks so large images do not overflow the call stack. */
export function bytesToBase64(bytes: Uint8Array): string {
  const CHUNK = 0x8000;
  let binary = "";
  for (let i = 0; i < bytes.length; i += CHUNK) {
    binary += String.fromCharCode(...bytes.subarray(i, i + CHUNK));
  }
  return btoa(binary);
}

/** A `data:` URL for an image (the Content-Security-Policy allows `data:` images, not `blob:`). */
export function imageDataUrl(image: ImageAttachment): string {
  return `data:${image.mimeType};base64,${image.data}`;
}

/** Whether another image fits next to `current` ones. */
export function canAddImage(current: number): boolean {
  return current < MAX_IMAGES;
}

export function tooManyImagesNotice(name: string): string {
  return `${name}: a message can have at most ${MAX_IMAGES} images.`;
}

export interface TextFile {
  name: string;
  text: string;
}

/** A fence of backticks longer than any run of backticks inside `text`. */
export function fenceFor(text: string): string {
  let longest = 0;
  for (const run of text.match(/`+/g) ?? []) longest = Math.max(longest, run.length);
  return "`".repeat(Math.max(3, longest + 1));
}

/** One attached text file as it goes into the message: its name, then the content in a fenced block. */
export function formatTextFile(file: TextFile): string {
  const name = displayName(file.name);
  const ext = extensionOf(name);
  const fence = fenceFor(file.text);
  const body = file.text.endsWith("\n") ? file.text : `${file.text}\n`;
  return `File: ${name}\n${fence}${/^[a-z0-9]{1,10}$/.test(ext) ? ext : ""}\n${body}${fence}`;
}

/** The message text: what the user typed, then each attached file as a fenced block. */
export function composeMessage(typed: string, files: readonly TextFile[]): string {
  const parts = [typed.trim(), ...files.map(formatTextFile)].filter((p) => p !== "");
  return parts.join("\n\n");
}

/** File extension for the common language names of fenced code blocks. */
const LANGUAGE_EXTENSIONS: Record<string, string> = {
  ts: "ts", typescript: "ts", tsx: "tsx", js: "js", javascript: "js", jsx: "jsx", mjs: "mjs", node: "js",
  json: "json", jsonc: "json", yaml: "yaml", yml: "yaml", toml: "toml", ini: "ini", xml: "xml",
  html: "html", htm: "html", css: "css", scss: "scss", less: "less", md: "md", markdown: "md",
  py: "py", python: "py", rb: "rb", ruby: "rb", php: "php", go: "go", golang: "go", rs: "rs", rust: "rs",
  java: "java", kt: "kt", kotlin: "kt", swift: "swift", c: "c", h: "h", cpp: "cpp", "c++": "cpp", cc: "cpp",
  hpp: "hpp", cs: "cs", csharp: "cs", "c#": "cs", sh: "sh", bash: "sh", shell: "sh", zsh: "sh", fish: "fish",
  console: "sh", powershell: "ps1", ps1: "ps1", bat: "bat", sql: "sql", lua: "lua", perl: "pl", pl: "pl",
  r: "r", dart: "dart", scala: "scala", diff: "diff", patch: "patch", dockerfile: "Dockerfile",
  makefile: "mk", tex: "tex", latex: "tex", csv: "csv", txt: "txt", text: "txt", plaintext: "txt",
  graphql: "graphql", vue: "vue", svelte: "svelte", wasm: "wat", asm: "asm", nginx: "conf",
};

/** The extension for a code block's language; "txt" when unknown or missing. */
export function extensionForLanguage(language: string | null): string {
  if (!language) return "txt";
  const key = language.toLowerCase();
  return Object.hasOwn(LANGUAGE_EXTENSIONS, key) ? (LANGUAGE_EXTENSIONS[key] ?? "txt") : "txt";
}

/** Suggested file name for saving a code block, e.g. `snippet.py`. The backend cleans it again. */
export function suggestedFileName(language: string | null): string {
  const ext = extensionForLanguage(language);
  return ext === "Dockerfile" ? "Dockerfile" : `snippet.${ext}`;
}

/** Base64 size of all images in one request; below the backend's overall cap to leave room for text. */
export const MAX_REQUEST_IMAGE_CHARS = 40 * 1024 * 1024;

/** Why a request cannot be sent because of its images, or null. `messages` is what would be sent. */
export function imageProblem(messages: readonly { images?: readonly ImageAttachment[] }[]): string | null {
  let chars = 0;
  for (const m of messages) {
    const images = m.images ?? [];
    if (images.length > MAX_IMAGES) {
      return `A message can have at most ${MAX_IMAGES} images. Earlier unanswered messages were merged into this one; remove some images.`;
    }
    for (const image of images) chars += image.data.length;
  }
  if (chars > MAX_REQUEST_IMAGE_CHARS) {
    return "The images in this conversation are too large to send in one request. Start a new chat or remove images by editing the message.";
  }
  return null;
}

/** Saved text files end with a newline, as text files conventionally do. */
export function withFinalNewline(text: string): string {
  return text === "" || text.endsWith("\n") ? text : `${text}\n`;
}

/** Images wider or taller than this are refused (decoding them costs a lot of memory). */
export const MAX_IMAGE_SIDE = 8000;

/**
 * Width and height from an image's header (PNG, GIF, JPEG, WebP), without decoding it. Null when
 * the header is too short or not understood.
 */
export function imageDimensions(bytes: Uint8Array, type: ImageType): { width: number; height: number } | null {
  const len = bytes.length;
  const u8 = (i: number) => (i < len ? (bytes[i] ?? 0) : -1);
  const be16 = (i: number) => (i + 1 < len ? ((u8(i) << 8) | u8(i + 1)) : -1);
  const le16 = (i: number) => (i + 1 < len ? (u8(i) | (u8(i + 1) << 8)) : -1);
  const le24 = (i: number) => (i + 2 < len ? (u8(i) | (u8(i + 1) << 8) | (u8(i + 2) << 16)) : -1);
  const be32 = (i: number) => (i + 3 < len ? ((u8(i) << 24) | (u8(i + 1) << 16) | (u8(i + 2) << 8) | u8(i + 3)) >>> 0 : -1);
  const result = (width: number, height: number) => (width > 0 && height > 0 ? { width, height } : null);
  switch (type) {
    case "image/png":
      // Signature (8), IHDR length (4) and type (4), then width and height.
      return len >= 24 ? result(be32(16), be32(20)) : null;
    case "image/gif":
      return len >= 10 ? result(le16(6), le16(8)) : null;
    case "image/webp": {
      const chunk = String.fromCharCode(u8(12), u8(13), u8(14), u8(15));
      if (chunk === "VP8 " && len >= 30) return result(le16(26) & 0x3fff, le16(28) & 0x3fff);
      if (chunk === "VP8L" && len >= 25) {
        const b0 = u8(21), b1 = u8(22), b2 = u8(23), b3 = u8(24);
        return result(1 + (((b1 & 0x3f) << 8) | b0), 1 + (((b3 & 0x0f) << 10) | (b2 << 2) | ((b1 & 0xc0) >> 6)));
      }
      if (chunk === "VP8X" && len >= 30) return result(1 + le24(24), 1 + le24(27));
      return null;
    }
    case "image/jpeg": {
      let i = 2;
      while (i + 3 < len) {
        if (u8(i) !== 0xff) return null;
        const marker = u8(i + 1);
        if (marker === 0xff) {
          i += 1; // fill byte
          continue;
        }
        // Start of frame (except DHT, JPG and DAC, which share the range): height, then width.
        if (marker >= 0xc0 && marker <= 0xcf && marker !== 0xc4 && marker !== 0xc8 && marker !== 0xcc) {
          return i + 8 < len ? result(be16(i + 7), be16(i + 5)) : null;
        }
        if (marker === 0xd8 || marker === 0x01 || (marker >= 0xd0 && marker <= 0xd7)) {
          i += 2;
          continue;
        }
        if (marker === 0xd9 || marker === 0xda) return null; // end, or image data before any frame header
        const size = be16(i + 2);
        if (size < 2) return null;
        i += 2 + size;
      }
      return null;
    }
  }
}

/** Why an image is refused because of its size in pixels, or null. */
export function imageSizeProblem(name: string, size: { width: number; height: number } | null): string | null {
  if (!size || (size.width <= MAX_IMAGE_SIDE && size.height <= MAX_IMAGE_SIDE)) return null;
  return `${name}: the image is ${size.width} × ${size.height} pixels; the limit is ${MAX_IMAGE_SIDE} pixels per side.`;
}

/** Cap on the text of one request (all message contents, UTF-8), as the backend enforces it. */
export const MAX_REQUEST_TEXT_BYTES = 4 * 1024 * 1024;

/** The UTF-8 length of `text` in bytes, without encoding it. */
export function utf8Length(text: string): number {
  let bytes = 0;
  for (let i = 0; i < text.length; i++) {
    const c = text.charCodeAt(i);
    if (c < 0x80) bytes += 1;
    else if (c < 0x800) bytes += 2;
    else if (c >= 0xd800 && c <= 0xdbff && i + 1 < text.length) {
      const next = text.charCodeAt(i + 1);
      if (next >= 0xdc00 && next <= 0xdfff) {
        bytes += 4;
        i++;
      } else bytes += 3;
    } else bytes += 3;
  }
  return bytes;
}

/** Why a request cannot be sent because of the size of its text, or null. `messages` is what would be sent. */
export function textProblem(messages: readonly { content: string }[], limit = MAX_REQUEST_TEXT_BYTES): string | null {
  let bytes = 0;
  for (const m of messages) {
    bytes += utf8Length(m.content);
    if (bytes > limit) {
      return `This request is too large to send: its text is over ${formatBytes(limit)}. Shorten the message or remove attached files.`;
    }
  }
  return null;
}

/** Put in place of each image of an earlier message when the chosen model cannot see images. */
export const IMAGE_OMITTED = "[image omitted: model has no vision]";

/**
 * The messages without their images, for a model without vision: each image is replaced by the
 * `IMAGE_OMITTED` marker at the end of its message, so the model knows something was there.
 * `omitted` counts the images removed; the input is returned unchanged when there were none.
 */
export function withoutImages<M extends { content: string; images?: readonly ImageAttachment[] }>(
  messages: readonly M[],
): { messages: M[]; omitted: number } {
  let omitted = 0;
  const out = messages.map((m) => {
    const count = m.images?.length ?? 0;
    if (count === 0) return m;
    omitted += count;
    const markers = Array.from({ length: count }, () => IMAGE_OMITTED).join(" ");
    const copy: M = { ...m, content: m.content === "" ? markers : `${m.content}\n\n${markers}` };
    delete copy.images;
    return copy;
  });
  return { messages: omitted === 0 ? [...messages] : out, omitted };
}
