/** Composer text plus the draft set aside while a sent message is being edited. */
export interface ComposerText {
  text: string;
  /** The draft that was in the composer when editing started; null when not editing. */
  stash: string | null;
}

/** Starts editing: the current draft is kept apart and never merged into the edited text. */
export function startEditing(state: ComposerText, editedText: string): ComposerText {
  return { text: editedText, stash: state.stash ?? state.text };
}

/** Ends editing (cancelled, sent or no longer possible): the draft comes back. */
export function stopEditing(state: ComposerText): ComposerText {
  return state.stash === null ? state : { text: state.stash, stash: null };
}

/** A text file waiting in the composer; `id` identifies it for removal. */
export interface DraftFile {
  id: string;
  name: string;
  text: string;
  /** Size in bytes (UTF-8), for display. */
  size: number;
}

/** An image waiting in the composer (base64 without prefix). */
export interface DraftImage {
  id: string;
  name: string;
  mimeType: string;
  data: string;
  /** A small preview (`data:` URL) made when the image was attached; the full image is used without it. */
  thumb?: string;
}

/** Attachments of the draft, plus the ones set aside while a sent message is being edited. */
export interface ComposerAttachments {
  files: DraftFile[];
  images: DraftImage[];
  stash: { files: DraftFile[]; images: DraftImage[] } | null;
}

export const NO_ATTACHMENTS: ComposerAttachments = { files: [], images: [], stash: null };

/** Editing a sent message: its attachments replace the draft's; the draft's are kept apart. */
export function startEditingAttachments(
  state: ComposerAttachments,
  edited: { files: DraftFile[]; images: DraftImage[] },
): ComposerAttachments {
  return {
    files: edited.files,
    images: edited.images,
    stash: state.stash ?? { files: state.files, images: state.images },
  };
}

/** Ends editing: the draft's attachments come back. */
export function stopEditingAttachments(state: ComposerAttachments): ComposerAttachments {
  return state.stash === null ? state : { files: state.stash.files, images: state.stash.images, stash: null };
}
