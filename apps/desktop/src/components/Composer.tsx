import { memo, useEffect, useMemo, useRef, useState } from "react";
import type { Outgoing } from "../lib/sessions";
import { useT } from "../i18n";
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
import { useDictation } from "../hooks/useDictation";
import { canAutoSend, insertDictation } from "../lib/voice";
import { ContextMeter } from "./ContextMeter";
import { ArrowUp, Close, Folder, Microphone, Paperclip, Pause, Play, Square, Wrench } from "./icons";

/** What a sent message carries besides its typed text. */
interface Props {
  disabled: boolean;
  busy: boolean;
  placeholder: string;
  /** Returns false when the message was not accepted; the text then stays in the composer. */
  onSend: (message: Outgoing) => boolean;
  onStop: () => void;
  /** Queues the message while a reply runs. Returns false when it was not accepted. */
  onQueue: (message: Outgoing) => boolean;
  /** A queued message taken back for editing; a new `id` puts it into the draft. */
  restore?: { id: string; message: Outgoing } | null;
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
  /** Whether the draft holds text, after every change (typing, sending, editing); for the Sky Dot. */
  onDraftChange?: (hasText: boolean) => void;
  /** Model vision capability: false blocks images, null is unknown (allowed with a label). */
  vision: boolean | null;
  /** "Images are sent to <host> as they are" for non-local providers; null for local ones. */
  imageWarning: string | null;
  /** Estimated tokens of the request without the draft (system prompt, summary, history). */
  baseTokens: number;
  contextWindow: number | null;
  /** While a reply streams: the display pause (ADR 0007). Null hides the button. */
  pause: { paused: boolean; onToggle: () => void } | null;
  /**
   * Voice input. Null (or `enabled: false`) hides the microphone. `autoSend` is the setting and
   * `localModel` says the selected model runs on this computer; both must hold for a dictation to
   * be sent without a click (see `canAutoSend`).
   */
  voice?: { enabled: boolean; autoSend: boolean; localModel: boolean } | null;
  /** Tools in this chat (ADR 0014). Null hides the switch; `supported` false means the model cannot use them. */
  tools?: { on: boolean; supported: boolean; onToggle: () => void } | null;
  /** Opens the choice of a task folder (ADR 0023). Null hides the button. */
  folder?: { open: boolean; onToggle: () => void } | null;
}

const chip =
  "inline-flex items-center gap-1 rounded-full border border-line bg-sunken py-0.5 pr-1 pl-2 text-[11px]";
const focusRing = "focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none";

export function Composer({
  disabled,
  busy,
  placeholder,
  onSend,
  onStop,
  onQueue,
  restore = null,
  editing,
  onCancelEdit,
  focusNonce,
  focusOnMount = false,
  onInput,
  onDraftChange,
  vision,
  imageWarning,
  baseTokens,
  contextWindow,
  pause,
  voice = null,
  tools = null,
  folder = null,
}: Props) {
  const { chat, voice: v, tools: tt, queue: tq, folders: tf } = useT();
  const t = chat.composer;
  const [state, setState] = useState<ComposerText>({ text: "", stash: null });
  const [attached, setAttached] = useState<ComposerAttachments>(NO_ATTACHMENTS);
  const [notes, setNotes] = useState<string[]>([]);
  const [dragging, setDragging] = useState(false);
  const text = state.text;
  const hasText = text.trim() !== "";
  useEffect(() => {
    onDraftChange?.(hasText);
  }, [hasText, onDraftChange]);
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

  const [seenRestore, setSeenRestore] = useState(restore?.id ?? null);
  if (restore && restore.id !== seenRestore) {
    setSeenRestore(restore.id);
    const { typed, files, images } = restore.message;
    setState((prev) => ({ ...prev, text: prev.text.trim() === "" ? typed : `${prev.text}\n\n${typed}` }));
    setAttached((prev) => ({ ...prev, files: [...prev.files, ...files], images: [...prev.images, ...images] }));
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

  // Dictation: the text goes into the draft after what is there, never over it. It is sent
  // directly only in the case `canAutoSend` allows. The latest state is read through a ref
  // because the transcript arrives as an event, long after the render that started the recording.
  const live = useRef({ text, files: attached.files.length, images: attached.images.length });
  useEffect(() => {
    live.current = { text, files: attached.files.length, images: attached.images.length };
  });
  const emptyAtStart = useRef(true);
  const dictationEnabled = voice?.enabled === true;
  const dictation = useDictation({
    enabled: dictationEnabled,
    onStart: () => {
      const l = live.current;
      emptyAtStart.current = l.text.trim() === "" && l.files + l.images === 0;
    },
    onTranscript: (spoken) => {
      const l = live.current;
      const allowed = canAutoSend({
        enabled: voice?.autoSend === true,
        draftEmptyAtStart: emptyAtStart.current,
        draftEmptyNow: l.text.trim() === "",
        hasAttachments: l.files + l.images > 0,
        localModel: voice?.localModel === true,
        canSend: !disabledRef.current && !busyRef.current,
        editing: editIdRef.current !== null,
      });
      if (allowed && onSendRef.current({ typed: spoken.trim(), files: [], images: [] })) return;
      setState((prev) => ({ ...prev, text: insertDictation(prev.text, spoken) }));
      area.current?.focus();
    },
  });
  const busyRef = useRef(busy);
  const editIdRef = useRef(editId);
  const onSendRef = useRef(onSend);
  useEffect(() => {
    busyRef.current = busy;
    editIdRef.current = editId;
    onSendRef.current = onSend;
  });
  const dictating = dictation.view.state !== "idle";
  // Esc throws a running recording away. Capture phase, and only while recording, so the other Esc
  // handlers (cancel an edit, close a panel) keep working the rest of the time.
  const dictationState = dictation.view.state;
  const cancelDictation = dictation.cancel;
  useEffect(() => {
    if (dictationState !== "listening") return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.stopPropagation();
      cancelDictation();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [dictationState, cancelDictation]);
  const addFiles = async (picked: File[]) => {
    if (picked.length === 0) return;
    if (disabledRef.current) {
      setNotes([t.attachWhenReady]);
      return;
    }
    const result = await readAttachments(picked, countsRef.current, chat.attachments, browserImageTools);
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
        overflow.push(chat.attachments.tooManyFiles(f.name, MAX_TEXT_FILES));
      }
      for (const i of result.images.slice(images.length)) {
        overflow.push(chat.attachments.tooManyImages(i.name, MAX_IMAGES));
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
  const canQueue = !disabled && busy && editing === null && !blockedByVision && hasContent;
  const submit = () => {
    if (!canSend && !canQueue) return;
    const message = { typed: text.trim(), files: attached.files, images: attached.images };
    const sent = busy ? onQueue(message) : onSend(message);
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
    <div className="relative shrink-0 px-3 pb-2.5">
      {dragging && (
        <div
          aria-hidden="true"
          className="pointer-events-none fixed inset-0 z-50 grid place-items-center bg-neutral-900/60 text-[14px] font-semibold text-white"
        >
          <span className="rounded-2xl border-2 border-dashed border-white/70 px-6 py-4">
            {t.dropFiles}
          </span>
        </div>
      )}
      <ContextMeter estimate={baseTokens + draftTokens} contextWindow={contextWindow} />
      {editing && (
        <div
          role="group"
          aria-label={t.editing}
          className="mb-1.5 flex items-center justify-between gap-2 rounded-lg bg-warn-soft px-3 py-1 text-[11px] text-warn"
        >
          <span>{t.editingHint}</span>
          <button
            type="button"
            onClick={onCancelEdit}
            className={`shrink-0 rounded-full border border-warn/30 px-2.5 py-0.5 hover:bg-warn/10 ${focusRing}`}
          >
            {t.cancel}
          </button>
        </div>
      )}
      {pause?.paused && (
        <p role="status" className="mb-1.5 px-1 text-[11px] text-warn">
          {t.paused}
        </p>
      )}
      {notes.length > 0 && (
        <div role="alert" className="selectable mb-1.5 flex items-start justify-between gap-2 rounded-lg bg-danger-soft px-3 py-1 text-[11px] text-danger">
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
            className={`shrink-0 rounded-full px-2 py-0.5 hover:bg-danger/10 ${focusRing}`}
          >
            {t.dismiss}
          </button>
        </div>
      )}
      {/* The V6 composer card: the message on top, its actions in a row below. */}
      <div className="flex flex-col gap-1 rounded-card border border-line bg-surface px-2 pt-2 pb-1.5 shadow-card focus-within:border-control focus-within:ring-2 focus-within:ring-accent/40">
        {(hasFiles || hasImages) && (
          <ul aria-label={t.attachments} className="flex flex-wrap items-center gap-1.5">
            {attached.images.map((image) => (
              <li key={image.id} className="relative">
                <Thumb image={image} />
                <button
                  type="button"
                  aria-label={t.removeImage(image.name)}
                  title={t.remove}
                  onClick={() => {
                    setAttached((prev) => ({ ...prev, images: prev.images.filter((i) => i.id !== image.id) }));
                  }}
                  className={`absolute -top-1.5 -right-1.5 grid size-5 place-items-center rounded-full bg-ink text-ink-fg ${focusRing}`}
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
                <span className="text-muted">{formatBytes(file.size, chat.attachments)}</span>
                <button
                  type="button"
                  aria-label={t.removeFile(file.name)}
                  title={t.remove}
                  onClick={() => {
                    setAttached((prev) => ({ ...prev, files: prev.files.filter((f) => f.id !== file.id) }));
                  }}
                  className={`grid size-4 place-items-center rounded-full hover:bg-hover ${focusRing}`}
                >
                  <Close width={10} height={10} />
                </button>
              </li>
            ))}
          </ul>
        )}
        <textarea
          ref={area}
          rows={1}
          aria-label={t.message}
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
          className="selectable max-h-40 w-full resize-none bg-transparent px-2 py-0.5 text-[15px] leading-6 outline-none placeholder:text-subtle"
        />
        <div className="flex items-center gap-1.5">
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
            label={t.attachFiles}
            subtle
            disabled={disabled}
            onClick={() => picker.current?.click()}
          >
            <Paperclip width={17} height={17} />
          </RoundButton>
          {dictationEnabled && (
            <RoundButton
              label={dictation.view.state === "listening" ? v.finish : v.dictate}
              subtle
              pressed={dictation.view.state === "listening"}
              disabled={disabled || dictation.view.state === "transcribing"}
              onClick={dictation.toggle}
            >
              <Microphone width={17} height={17} />
            </RoundButton>
          )}
          {tools && (
            <RoundButton
              label={tt.toggle}
              title={!tools.supported ? tt.unsupported : tools.on ? tt.toggleOn : tt.toggleOff}
              subtle
              pressed={tools.on}
              disabled={disabled || busy || !tools.supported}
              onClick={tools.onToggle}
            >
              <Wrench width={17} height={17} />
            </RoundButton>
          )}
          {folder && (
            <RoundButton label={tf.start} subtle pressed={folder.open} disabled={disabled || busy} onClick={folder.onToggle}>
              <Folder width={17} height={17} />
            </RoundButton>
          )}
          <div className="flex-1" />
          {busy ? (
            <>
              {pause && (
                <RoundButton label={t.pause} subtle pressed={pause.paused} onClick={pause.onToggle}>
                  {pause.paused ? <Play width={14} height={14} /> : <Pause width={14} height={14} />}
                </RoundButton>
              )}
              <RoundButton label={t.stop} onClick={onStop}>
                <Square width={14} height={14} />
              </RoundButton>
              {hasContent && (
                <RoundButton label={tq.add} onClick={submit} disabled={!canQueue}>
                  <ArrowUp width={17} height={17} />
                </RoundButton>
              )}
            </>
          ) : (
            <RoundButton label={t.send} onClick={submit} disabled={!canSend}>
              <ArrowUp width={17} height={17} />
            </RoundButton>
          )}
        </div>
      </div>
      <div className="selectable px-1 pt-1 text-[11px] leading-relaxed empty:hidden">
        {dictating && (
          <div role="status" className="flex items-center gap-2 text-muted">
            <span
              aria-hidden="true"
              className="h-1.5 w-16 shrink-0 overflow-hidden rounded-full bg-black/10 dark:bg-white/15"
            >
              <span
                className="block h-full rounded-full bg-accent transition-[width] duration-100"
                style={{ width: `${Math.round(dictation.view.level * 100)}%` }}
              />
            </span>
            <span className="min-w-0 truncate">
              {dictation.view.state === "transcribing"
                ? v.transcribing
                : dictation.view.partial !== ""
                  ? dictation.view.partial
                  : v.listening}
            </span>
          </div>
        )}
        {dictation.view.notice !== null && !dictating && (
          <p role="alert" className="flex items-start justify-between gap-2 text-danger">
            <span>
              {dictation.view.notice.kind === "error" ? dictation.view.notice.message : v.notices[dictation.view.notice.kind]}
            </span>
            <button
              type="button"
              onClick={dictation.dismissNotice}
              className={`shrink-0 rounded-full px-2 py-0.5 hover:bg-danger/10 ${focusRing}`}
            >
              {v.dismiss}
            </button>
          </p>
        )}
        {blockedByVision && (
          <p role="alert" className="text-danger">
            {t.noVision(attached.images.length)}
          </p>
        )}
        {hasImages && vision === null && (
          <p role="status" className="text-warn">
            {t.maybeNoVision}
          </p>
        )}
        {hasImages && imageWarning && (
          <p role="status" className="text-warn">
            {imageWarning}
          </p>
        )}
        {needsText && !blockedByVision && (
          <p role="status" className="text-muted">
            {t.needsText(attached.images.length, MAX_IMAGES)}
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
      className="size-14 rounded-lg border border-line object-cover"
    />
  );
});

function RoundButton(props: {
  label: string;
  /** Tooltip when it says more than the label. */
  title?: string;
  onClick: () => void;
  disabled?: boolean;
  /** A toggle button: its state, announced as pressed or not. */
  pressed?: boolean;
  /** Secondary action: outlined instead of filled. */
  subtle?: boolean;
  children: React.ReactNode;
}) {
  const look = props.subtle
    ? props.pressed
      ? "bg-hover text-fg"
      : "text-muted hover:bg-hover hover:text-fg"
    : "bg-ink text-ink-fg hover:opacity-85";
  return (
    <button
      type="button"
      title={props.title ?? props.label}
      aria-label={props.label}
      onClick={props.onClick}
      disabled={props.disabled}
      {...(props.pressed !== undefined && { "aria-pressed": props.pressed })}
      className={`grid size-8 shrink-0 place-items-center rounded-full transition-[opacity,background-color] focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:ring-offset-2 focus-visible:ring-offset-surface focus-visible:outline-none disabled:opacity-25 ${look}`}
    >
      {props.children}
    </button>
  );
}
