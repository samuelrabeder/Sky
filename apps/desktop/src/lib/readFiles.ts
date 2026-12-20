import {
  bytesToBase64,
  canAddImage,
  classifyFile,
  decodeText,
  displayName,
  imageDimensions,
  imageSizeProblem,
  isGenericType,
  MAX_IMAGE_BYTES,
  MAX_IMAGES,
  sniffImageType,
  tooManyImagesNotice,
  type ImageType,
} from "./attachments";
import type { DraftFile, DraftImage } from "./composer";

/** At most this many text files go into one message. */
export const MAX_TEXT_FILES = 8;

export interface ReadResult {
  files: DraftFile[];
  images: DraftImage[];
  /** Why files were refused, one line each. */
  notes: string[];
}

/** The part of the `File` API used here (so tests can pass plain objects). */
export interface PickedFile {
  name: string;
  type: string;
  size: number;
  arrayBuffer: () => Promise<ArrayBuffer>;
}

let counter = 0;
/** A local id for list keys and removal; not random, not a secret. */
function nextId(): string {
  counter += 1;
  return `att-${counter}`;
}

/** Longest side of the composer's preview images, in pixels (56 CSS pixels at 2× scale). */
export const THUMB_SIZE = 112;

/** Image helpers that need a browser; tests pass their own or leave them out. */
export interface ImageTools {
  /** Width and height by decoding, for headers that `imageDimensions` cannot read. */
  decodeSize?: (bytes: Uint8Array, type: ImageType) => Promise<{ width: number; height: number } | null>;
  /** A small `data:` preview of the image, or null. */
  thumbnail?: (bytes: Uint8Array, type: ImageType) => Promise<string | null>;
}

function blobOf(bytes: Uint8Array, type: string): Blob {
  return new Blob([bytes.slice().buffer], { type });
}

/** The WebView's helpers: `createImageBitmap` and a canvas. Missing APIs (tests) give null. */
export const browserImageTools: ImageTools = {
  async decodeSize(bytes, type) {
    if (typeof createImageBitmap !== "function") return null;
    try {
      const bitmap = await createImageBitmap(blobOf(bytes, type));
      const size = { width: bitmap.width, height: bitmap.height };
      bitmap.close();
      return size;
    } catch {
      return null;
    }
  },
  async thumbnail(bytes, type) {
    if (typeof createImageBitmap !== "function" || typeof document === "undefined") return null;
    try {
      const bitmap = await createImageBitmap(blobOf(bytes, type));
      const scale = Math.min(1, THUMB_SIZE / Math.max(bitmap.width, bitmap.height));
      const canvas = document.createElement("canvas");
      canvas.width = Math.max(1, Math.round(bitmap.width * scale));
      canvas.height = Math.max(1, Math.round(bitmap.height * scale));
      const context = canvas.getContext("2d");
      if (!context) {
        bitmap.close();
        return null;
      }
      context.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
      bitmap.close();
      const url = type === "image/jpeg" ? canvas.toDataURL("image/jpeg", 0.85) : canvas.toDataURL("image/png");
      return url.startsWith("data:image/") ? url : null;
    } catch {
      return null;
    }
  },
};

/**
 * Reads files chosen, pasted or dropped by the user. Text files are decoded (UTF-8, no NUL),
 * images are checked by their first bytes (the declared type alone is not trusted) and by their
 * size in pixels, and encoded as base64. A file without a useful type is sniffed for an image.
 * Anything else is refused with a reason. `have` is what the composer holds already.
 */
export async function readAttachments(
  picked: readonly PickedFile[],
  have: { files: number; images: number },
  tools: ImageTools = {},
): Promise<ReadResult> {
  const out: ReadResult = { files: [], images: [], notes: [] };
  for (const file of picked) {
    const name = displayName(file.name);
    let bytes: Uint8Array | null = null;
    const read = async (): Promise<Uint8Array | null> => {
      try {
        return new Uint8Array(await file.arrayBuffer());
      } catch {
        out.notes.push(`${name}: the file could not be read.`);
        return null;
      }
    };
    // No useful type: look at the content first (it may be an image without an extension).
    if (isGenericType(file.type) && file.size > 0 && file.size <= MAX_IMAGE_BYTES) {
      bytes = await read();
      if (bytes === null) continue;
    }
    const verdict = classifyFile(file, bytes ?? undefined);
    if (verdict.kind === "rejected") {
      out.notes.push(verdict.reason);
      continue;
    }
    if (verdict.kind === "image") {
      if (!canAddImage(have.images + out.images.length)) {
        out.notes.push(tooManyImagesNotice(name));
        continue;
      }
    } else if (have.files + out.files.length >= MAX_TEXT_FILES) {
      out.notes.push(`${name}: a message can have at most ${MAX_TEXT_FILES} text files.`);
      continue;
    }
    bytes ??= await read();
    if (bytes === null) continue;
    if (verdict.kind === "image") {
      const sniffed = sniffImageType(bytes);
      if (sniffed === null) {
        out.notes.push(`${name}: the content is not a PNG, JPEG, WebP or GIF image.`);
        continue;
      }
      if (bytes.byteLength > MAX_IMAGE_BYTES) {
        out.notes.push(`${name}: the image is too large.`);
        continue;
      }
      const dimensions = imageDimensions(bytes, sniffed) ?? (await tools.decodeSize?.(bytes, sniffed)) ?? null;
      const tooBig = imageSizeProblem(name, dimensions);
      if (tooBig) {
        out.notes.push(tooBig);
        continue;
      }
      const thumb = (await tools.thumbnail?.(bytes, sniffed)) ?? null;
      out.images.push({
        id: nextId(),
        name,
        mimeType: sniffed,
        data: bytesToBase64(bytes),
        ...(thumb && { thumb }),
      });
      continue;
    }
    const text = decodeText(bytes, name);
    if (text.ok) out.files.push({ id: nextId(), name, text: text.text, size: bytes.byteLength });
    else out.notes.push(text.reason);
  }
  return out;
}

export { MAX_IMAGES };
