import type { Turn } from "./conversation";
import type { StoredImage } from "./types";

/**
 * Images of stored chats arrive without their bytes when a thumbnail stands in for them (ADR 0013):
 * `data` is then empty. The bytes are loaded per message (`get_message_images`) before the
 * message is sent again or edited.
 */

/** Whether the turn has an image whose bytes are not loaded yet. */
export function lacksImageData(turn: Turn): boolean {
  return (turn.attachments?.images ?? []).some((image) => image.data === "");
}

/** Ids of the turns in `path` that wait for image bytes, oldest first. */
export function turnsLackingImages(path: readonly Turn[]): string[] {
  return path.filter(lacksImageData).map((t) => t.id);
}

/**
 * The turn with the loaded bytes filled in. Returned unchanged when the loaded list does not match
 * the turn's images (count or type), so a mismatch never mixes up pictures.
 */
export function withImageData(turn: Turn, loaded: readonly Pick<StoredImage, "mimeType" | "data">[]): Turn {
  const images = turn.attachments?.images;
  if (!images || !turn.attachments || images.length !== loaded.length) return turn;
  if (images.some((image, i) => image.mimeType !== loaded[i]?.mimeType || !loaded[i].data)) return turn;
  return {
    ...turn,
    attachments: {
      ...turn.attachments,
      images: images.map((image, i) => (image.data === "" ? { ...image, data: loaded[i]?.data ?? "" } : image)),
    },
  };
}
