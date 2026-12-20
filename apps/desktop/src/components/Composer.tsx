import { memo, useEffect, useMemo, useRef, useState } from "react";
import { composeMessage, formatBytes, imageDataUrl, MAX_IMAGES } from "../lib/attachments";
import {
  NO_ATTACHMENTS,
  startEditing,
  startEditingAttachments,
  stopEditing,
  stopEditingAttachments,
  type ComposerAttachments,
  type ComposerText,
  type DraftFile,
  type DraftImage,
} from "../lib/composer";
import { estimateTokens, IMAGE_TOKENS } from "../lib/context";
import { dragHasFiles } from "../lib/drop";
import { browserImageTools, MAX_TEXT_FILES, readAttachments } from "../lib/readFiles";
import { pasteTakesFiles } from "../lib/clipboard";
import { ContextMeter } from "./ContextMeter";
import { ArrowUp, Close, Paperclip, Pause, Play, Square } from "./icons";

/** What a sent message carries besides its typed text. */
export interface Outgoing {
  typed: string;
  files: DraftFile[];
  images: DraftImage[];
}

interface Props {
  disabled: boolean;
  busy: boolean;
  placeholder: string;
  /** Returns false when the message was not accepted; the text then stays in the composer. */
  onSend: (message: Outgoing) => boolean;
  onStop: () => void;
  /**
   * A sent message that is being edited. While set, the composer shows its text and attachments
   * and an "Editing last message" bar; the draft that was there before is set aside and comes back
   * when editing ends (cancelled, sent or no longer possible).
   */
  editing: { id: string; text: string; files: DraftFile[]; images: DraftImage[] } | null;
  onCancelEdit: () => void;
  /** A new value moves focus to the composer (e.g. after regenerating). */
  focusNonce: number;
  /**
   * Take focus when mounted (a composer made for another chat, see App's `key`). False at startup,
   * where the first render does not move focus.
   */
  focusOnMount?: boolean;
  /** The user typed in the composer. */
  onInput: () => void;
  /** Model vision capability: false blocks images, null is unknown (allowed with a label). */
  vision: boolean | null;
  /** "Images are sent to <host> as they are" for non-local providers; null for local ones. */
  imageWarning: string | null;
  /** Estimated tokens of the request without the draft (system prompt, summary, history). */
  baseTokens: number;
  contextWindow: number | null;
  /** While a reply streams: the display pause (ADR 0007). Null hides the button. */
  pause: { paused: boolean; onToggle: () => void } | null;
}

const chip =
  "inline-flex items-center gap-1 rounded-full border border-black/10 bg-black/5 py-0.5 pr-1 pl-2 text-[11px] dark:border-white/15 dark:bg-white/10";
const focusRing = "focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none";

export function Composer({
  disabled,
  busy,
  placeholder,
  onSend,
  onStop,
  editing,
  onCancelEdit,
  focusNonce,
  focusOnMount = false,
  onInput,
  vision,
  imageWarning,
  baseTokens,
  contextWindow,
  pause,
}: Props) {
  const [state, setState] = useState<ComposerText>({ text: "", stash: null });
  const [attached, setAttached] = useState<ComposerAttachments>(NO_ATTACHMENTS);
  const [notes, setNotes] = useState<string[]>([]);
  const [dragging, setDragging] = useState(false);
  const text = state.text;
  const area = useRef<HTMLTextAreaElement>(null);
  const picker = useRef<HTMLInputElement>(null);
  const editId = editing?.id ?? null;
  const editText = editing?.text ?? "";
  const [seenEditId, setSeenEditId] = useState<string | null>(null);
  if (editId !== seenEditId) {
    setSeenEditId(editId);
    setState((prev) => (editId === null ? stopEditing(prev) : startEditing(prev, editText)));
    setAttached((prev) =>
      editing === null
        ? stopEditingAttachments(prev)
        : startEditingAttachments(prev, { files: editing.files, images: editing.images }),
    );
    setNotes([]);
  }

  // Focus the composer when editing starts or ends and on request, but not on first render
  // (unless it was made for a chat the user just switched to).
  const firstRun = useRef(true);
  const focusFirst = useRef(focusOnMount);
  useEffect(() => {
    if (firstRun.current) {
      firstRun.current = false;
      if (!focusFirst.current) return;
    }
    const el = area.current;
    if (!el) return;
    el.focus();
    el.setSelectionRange(el.value.length, el.value.length);
  }, [editId, focusNonce]);

  useEffect(() => {
    const el = area.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, 160)}px`;
  }, [text]);

  // A disabled textarea cannot take focus, so (re)focus whenever it becomes usable and
  // whenever the window is shown again.
  useEffect(() => {
    const focus = () => area.current?.focus();
    if (!disabled) focus();
    window.addEventListener("focus", focus);
    return () => window.removeEventListener("focus", focus);
  }, [disabled]);

  // When a reply ends, the Stop button unmounts; if it had focus, focus would fall to the page.
  const wasBusy = useRef(busy);
  useEffect(() => {
    const ended = wasBusy.current && !busy;
    wasBusy.current = busy;
    if (!ended || disabled) return;
    const active = document.activeElement;
    if (!active || active === document.body) area.current?.focus();
  }, [busy, disabled]);

  // Reads files from the picker, the clipboard or a drop; refused ones are explained in `notes`.
  const countsRef = useRef({ files: 0, images: 0 });
  useEffect(() => {
    countsRef.current = { files: attached.files.length, images: attached.images.length };
  }, [attached.files.length, attached.images.length]);
  const disabledRef = useRef(disabled);
  useEffect(() => {
    disabledRef.current = disabled;
  }, [disabled]);
  const addFiles = async (picked: File[]) => {
    if (picked.length === 0) return;
    if (disabledRef.current) {
      setNotes(["Files can be attached once a model is ready."]);
      return;
    }
    const result = await readAttachments(picked, countsRef.current, browserImageTools);
    countsRef.current = {
      files: countsRef.current.files + result.files.length,
      images: countsRef.current.images + result.images.length,
    };
    // Two reads can overlap (a paste during a drop): the limits are checked again against the
    // state the update actually applies to.
    const overflow: string[] = [];
    setAttached((prev) => {
      const files = result.files.slice(0, Math.max(0, MAX_TEXT_FILES - prev.files.length));
      const images = result.images.slice(0, Math.max(0, MAX_IMAGES - prev.images.length));
      for (const f of result.files.slice(files.length)) {
        overflow.push(`${f.name}: a message can have at most ${MAX_TEXT_FILES} text files.`);
      }
      for (const i of result.images.slice(images.length)) {
        overflow.push(`${i.name}: a message can have at most ${MAX_IMAGES} images.`);
      }
      return { ...prev, files: [...prev.files, ...files], images: [...prev.images, ...images] };
    });
    setNotes(() => [...result.notes, ...overflow]);
  };
  const addFilesRef = useRef(addFiles);
  useEffect(() => {
    addFilesRef.current = addFiles;
  });

  // Drag and drop onto the window, with an overlay while files are over it. The counter copes
  // with enter/leave events of child elements.
  useEffect(() => {
    let depth = 0;
    const onEnter = (e: DragEvent) => {
      if (!dragHasFiles(e.dataTransfer)) return;
      e.preventDefault();
      depth += 1;
      setDragging(true);
    };
    const onOver = (e: DragEvent) => {
      if (!dragHasFiles(e.dataTransfer)) return;
      e.preventDefault();
      if (e.dataTransfer) e.dataTransfer.dropEffect = "copy";
    };
    const onLeave = (e: DragEvent) => {
      if (!dragHasFiles(e.dataTransfer)) return;
      depth = Math.max(0, depth - 1);
      if (depth === 0) setDragging(false);
    };
    const onDrop = (e: DragEvent) => {
      if (!dragHasFiles(e.dataTransfer)) return;
      e.preventDefault();
      depth = 0;
      setDragging(false);
      void addFilesRef.current(Array.from(e.dataTransfer?.files ?? []));
    };
    window.addEventListener("dragenter", onEnter);
    window.addEventListener("dragover", onOver);
    window.addEventListener("dragleave", onLeave);
    window.addEventListener("drop", onDrop);
    return () => {
      window.removeEventListener("dragenter", onEnter);
      window.removeEventListener("dragover", onOver);
      window.removeEventListener("dragleave", onLeave);
      window.removeEventListener("drop", onDrop);
    };
  }, []);

  const hasImages = attached.images.length > 0;
  const hasFiles = attached.files.length > 0;
  const blockedByVision = hasImages && vision === false;
  const hasContent = text.trim() !== "" || hasFiles;
  const needsText = hasImages && !hasContent;
  const canSend = !disabled && !busy && !blockedByVision && hasContent;
  const submit = () => {
    if (!canSend) return;
    const sent = onSend({ typed: text.trim(), files: attached.files, images: attached.images });
    if (sent) {
      setState((prev) => ({ ...prev, text: "" }));
      setAttached((prev) => ({ ...prev, files: [], images: [] }));
      setNotes([]);
    }
  };

  const draftTokens =
    text.trim() === "" && !hasFiles && !hasImages
      ? 0
      : estimateTokens(composeMessage(text, attached.files)) + IMAGE_TOKENS * attached.images.length;

  return (
    <div className="relative shrink-0 p-3 pt-0">
      {dragging && (
        <div
          aria-hidden="true"
          className="pointer-events-none fixed inset-0 z-50 grid place-items-center bg-neutral-900/60 text-[14px] font-semibold text-white"
        >
          <span className="rounded-2xl border-2 border-dashed border-white/70 px-6 py-4">
            Drop files to attach them
          </span>
        </div>
      )}
      <ContextMeter estimate={baseTokens + draftTokens} contextWindow={contextWindow} />
      {editing && (
        <div
          role="group"
          aria-label="Editing last message"
          className="mb-1.5 flex items-center justify-between gap-2 rounded-lg bg-amber-50 px-3 py-1 text-[11px] text-amber-900 dark:bg-amber-400/10 dark:text-amber-200"
        >
          <span>
            Editing last message. Sending it replaces that message and the reply after it. Esc cancels.
          </span>
          <button
            type="button"
            onClick={onCancelEdit}
            className={`shrink-0 rounded-full border border-amber-900/30 px-2.5 py-0.5 hover:bg-amber-900/10 dark:border-amber-200/30 dark:hover:bg-amber-200/10 ${focusRing}`}
          >
            Cancel
          </button>
        </div>
      )}
      {pause?.paused && (
        <p role="status" className="mb-1.5 px-1 text-[11px] text-amber-800 dark:text-amber-300">
          Paused — the model is still writing. The text appears when you resume.
        </p>
      )}
      {notes.length > 0 && (
        <div role="alert" className="selectable mb-1.5 flex items-start justify-between gap-2 rounded-lg bg-rose-50 px-3 py-1 text-[11px] text-rose-800 dark:bg-rose-400/10 dark:text-rose-300">
          <ul className="min-w-0 break-words">
            {notes.map((n, i) => (
              <li key={i}>{n}</li>
            ))}
          </ul>
          <button
            type="button"
            onClick={() => {
              setNotes([]);
            }}
            className={`shrink-0 rounded-full px-2 py-0.5 hover:bg-rose-900/10 dark:hover:bg-rose-200/10 ${focusRing}`}
          >
            Dismiss
          </button>
        </div>
      )}
      <div className="flex flex-col gap-1.5 rounded-2xl border border-black/10 bg-white px-3 py-2 shadow-sm focus-within:border-accent focus-within:ring-2 focus-within:ring-accent/40 dark:border-white/10 dark:bg-neutral-800 dark:focus-within:border-accent">
        {(hasFiles || hasImages) && (
          <ul aria-label="Attachments" className="flex flex-wrap items-center gap-1.5">
            {attached.images.map((image) => (
              <li key={image.id} className="relative">
                <Thumb image={image} />
                <button
                  type="button"
                  aria-label={`Remove image ${image.name}`}
                  title="Remove"
                  onClick={() => {
                    setAttached((prev) => ({ ...prev, images: prev.images.filter((i) => i.id !== image.id) }));
                  }}
                  className={`absolute -top-1.5 -right-1.5 grid size-5 place-items-center rounded-full bg-neutral-900 text-white dark:bg-white dark:text-neutral-900 ${focusRing}`}
                >
                  <Close width={10} height={10} />
                </button>
              </li>
            ))}
            {attached.files.map((file) => (
              <li key={file.id} className={chip}>
                <span className="max-w-[12rem] truncate" title={file.name}>
                  {file.name}
                </span>
                <span className="text-neutral-600 dark:text-neutral-400">{formatBytes(file.size)}</span>
                <button
                  type="button"
                  aria-label={`Remove file ${file.name}`}
                  title="Remove"
                  onClick={() => {
                    setAttached((prev) => ({ ...prev, files: prev.files.filter((f) => f.id !== file.id) }));
                  }}
                  className={`grid size-4 place-items-center rounded-full hover:bg-black/10 dark:hover:bg-white/15 ${focusRing}`}
                >
                  <Close width={10} height={10} />
                </button>
              </li>
            ))}
          </ul>
        )}
        <div className="flex items-end gap-2">
          <input
            ref={picker}
            type="file"
            multiple
            tabIndex={-1}
            aria-hidden="true"
            className="hidden"
            onChange={(e) => {
              const chosen = Array.from(e.target.files ?? []);
              e.target.value = ""; // the same file can be chosen again
              void addFiles(chosen);
            }}
          />
          <RoundButton
            label="Attach files"
            subtle
            disabled={disabled}
            onClick={() => picker.current?.click()}
          >
            <Paperclip width={14} height={14} />
          </RoundButton>
          <textarea
            ref={area}
            rows={1}
            aria-label="Message"
            value={text}
            disabled={disabled}
            placeholder={placeholder}
            onChange={(e) => {
              const value = e.target.value;
              setState((prev) => ({ ...prev, text: value }));
              onInput();
            }}
            onPaste={(e) => {
              // Text wins: copying from some apps puts both text and a picture of it on the clipboard.
              if (!pasteTakesFiles(e.clipboardData)) return;
              e.preventDefault();
              void addFiles(Array.from(e.clipboardData.files));
            }}
            onKeyDown={(e) => {
              if (e.key !== "Enter" || e.shiftKey) return;
              // WebKit reports the Enter that confirms an IME candidate with keyCode 229 after
              // compositionend, when isComposing is already false.
              // eslint-disable-next-line @typescript-eslint/no-deprecated -- only signal available
              if (e.nativeEvent.isComposing || e.keyCode === 229) return;
              e.preventDefault();
              submit();
            }}
            className="selectable max-h-40 flex-1 resize-none bg-transparent py-1 text-[13px] leading-relaxed outline-none placeholder:text-neutral-600 dark:placeholder:text-neutral-400"
          />
          {busy ? (
            <>
              {pause && (
                <RoundButton label="Pause showing the reply" subtle pressed={pause.paused} onClick={pause.onToggle}>
                  {pause.paused ? <Play width={14} height={14} /> : <Pause width={14} height={14} />}
                </RoundButton>
              )}
              <RoundButton label="Stop" onClick={onStop}>
                <Square width={14} height={14} />
              </RoundButton>
            </>
          ) : (
            <RoundButton label="Send (Enter)" onClick={submit} disabled={!canSend}>
              <ArrowUp width={14} height={14} />
            </RoundButton>
          )}
        </div>
      </div>
      <div className="selectable px-1 pt-1 text-[11px] leading-relaxed empty:hidden">
        {blockedByVision && (
          <p role="alert" className="text-rose-700 dark:text-rose-400">
            This model does not accept images. Remove the {attached.images.length === 1 ? "image" : "images"} or
            choose another model.
          </p>
        )}
        {hasImages && vision === null && (
          <p role="status" className="text-amber-800 dark:text-amber-300">
            This model may not accept images.
          </p>
        )}
        {hasImages && imageWarning && (
          <p role="status" className="text-amber-800 dark:text-amber-300">
            {imageWarning}
          </p>
        )}
        {needsText && !blockedByVision && (
          <p role="status" className="text-neutral-600 dark:text-neutral-400">
            Add a message to send with the {attached.images.length === 1 ? "image" : "images"} (at most{" "}
            {MAX_IMAGES} per message).
          </p>
        )}
      </div>
    </div>
  );
}

/** An attached image in the composer: its small preview when one was made, else the image itself. */
const Thumb = memo(function Thumb({ image }: { image: DraftImage }) {
  // A data: URL: the Content-Security-Policy allows data: images only.
  const url = useMemo(() => image.thumb ?? imageDataUrl(image), [image]);
  return (
    <img
      src={url}
      alt={image.name}
      title={image.name}
      className="size-14 rounded-lg border border-black/10 object-cover dark:border-white/15"
    />
  );
});

function RoundButton(props: {
  label: string;
  onClick: () => void;
  disabled?: boolean;
  /** A toggle button: its state, announced as pressed or not. */
  pressed?: boolean;
  /** Secondary action: outlined instead of filled. */
  subtle?: boolean;
  children: React.ReactNode;
}) {
  const look = props.subtle
    ? "border border-black/15 text-neutral-700 dark:border-white/20 dark:text-neutral-200"
    : "bg-neutral-900 text-white dark:bg-white dark:text-neutral-900";
  return (
    <button
      type="button"
      title={props.label}
      aria-label={props.label}
      onClick={props.onClick}
      disabled={props.disabled}
      {...(props.pressed !== undefined && { "aria-pressed": props.pressed })}
      className={`mb-0.5 grid size-7 shrink-0 place-items-center rounded-full transition-opacity hover:opacity-80 focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:ring-offset-2 focus-visible:outline-none disabled:opacity-25 ${look}`}
    >
      {props.children}
    </button>
  );
}
