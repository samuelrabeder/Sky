import { useEffect, useId, useRef, useState } from "react";
import { useT } from "../i18n";
import { errorMessage } from "../lib/api";
import { PROJECT_NAME_MAX } from "../lib/projects";
import { SYSTEM_PROMPT_MAX, systemPromptLength, validateSystemPrompt } from "../lib/settings";
import type { Project, ProjectInput } from "../lib/types";

const field =
  "w-full rounded-md border border-line bg-surface px-2.5 py-1.5 text-[12px] focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none";
const button =
  "rounded-full border border-line px-2.5 py-0.5 text-[11px] hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none disabled:opacity-40";

interface Props {
  /** Null creates a new project. */
  project: Project | null;
  /** Rejects when it could not be saved; the form then stays open with the text. */
  onSave: (input: ProjectInput) => Promise<void>;
  onDelete: () => Promise<void>;
  /** Null when the folder dialog was cancelled. */
  onPickFolder: () => Promise<string | null>;
  onCancel: () => void;
}

/** Name, instructions and folder of a project, shown in place of the chat list. */
export function ProjectForm({ project, onSave, onDelete, onPickFolder, onCancel }: Props) {
  const { projects: t, settings } = useT();
  const id = useId();
  const nameInput = useRef<HTMLInputElement>(null);
  const deleteButton = useRef<HTMLButtonElement>(null);
  const [name, setName] = useState(project?.name ?? "");
  const [instructions, setInstructions] = useState(project?.instructions ?? "");
  const [folder, setFolder] = useState(project?.folder ?? null);
  const [confirming, setConfirming] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const problem = validateSystemPrompt(instructions, settings);

  useEffect(() => {
    nameInput.current?.focus();
  }, []);

  /** Runs one action at a time and shows why it failed. */
  const run = (work: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    void work()
      .catch((err: unknown) => {
        setError(errorMessage(err));
      })
      .finally(() => {
        setBusy(false);
      });
  };

  return (
    <form
      aria-labelledby={`${id}-title`}
      className="flex flex-col gap-3 px-1.5 pt-1"
      onSubmit={(e) => {
        e.preventDefault();
        if (busy || name.trim() === "" || problem !== null) return;
        run(() => onSave({ name: name.trim(), instructions: instructions.trim(), folder }));
      }}
    >
      <h3 id={`${id}-title`} className="text-[12px] font-semibold">
        {project ? t.formEdit : t.formNew}
      </h3>
      <div className="flex flex-col gap-1">
        <label htmlFor={`${id}-name`} className="text-[11px] font-medium">
          {t.name}
        </label>
        <input
          ref={nameInput}
          id={`${id}-name`}
          value={name}
          required
          maxLength={PROJECT_NAME_MAX}
          onChange={(e) => setName(e.target.value)}
          className={field}
        />
      </div>
      <div className="flex flex-col gap-1">
        <label htmlFor={`${id}-instructions`} className="text-[11px] font-medium">
          {t.instructions}
        </label>
        <textarea
          id={`${id}-instructions`}
          rows={6}
          value={instructions}
          aria-describedby={`${id}-instructions-help ${id}-instructions-count`}
          aria-invalid={problem !== null || undefined}
          onChange={(e) => setInstructions(e.target.value)}
          className={`${field} selectable resize-y`}
        />
        <p id={`${id}-instructions-help`} className="text-[11px] text-muted">
          {t.instructionsHelp}
        </p>
        <p id={`${id}-instructions-count`} className={`text-[11px] ${problem ? "text-danger" : "text-muted"}`}>
          {problem ?? t.instructionsCount(systemPromptLength(instructions), SYSTEM_PROMPT_MAX)}
        </p>
      </div>
      <div role="group" aria-labelledby={`${id}-folder`} className="flex flex-col gap-1">
        <span id={`${id}-folder`} className="text-[11px] font-medium">
          {t.folder}
        </span>
        <p className={`selectable text-[12px] break-all ${folder === null ? "text-muted" : ""}`}>{folder ?? t.noFolder}</p>
        <div className="flex flex-wrap gap-1.5">
          <button
            type="button"
            className={button}
            disabled={busy}
            onClick={() => run(async () => {
              const picked = await onPickFolder();
              if (picked !== null) setFolder(picked);
            })}
          >
            {t.chooseFolder}
          </button>
          {folder !== null && (
            <button type="button" className={button} disabled={busy} onClick={() => setFolder(null)}>
              {t.removeFolder}
            </button>
          )}
        </div>
        <p className="text-[11px] text-muted">{t.folderHelp}</p>
      </div>
      {error !== null && (
        <p role="alert" className="selectable text-[11px] break-words text-danger">
          {error}
        </p>
      )}
      <div className="flex flex-wrap gap-1.5">
        <button type="submit" className={`${button} font-medium`} disabled={busy || name.trim() === "" || problem !== null}>
          {t.save}
        </button>
        <button type="button" className={button} disabled={busy} onClick={onCancel}>
          {t.cancel}
        </button>
      </div>
      {project &&
        (confirming ? (
          <div role="group" aria-label={t.confirmDelete} className="flex flex-col gap-1.5 border-t border-line pt-2">
            <p className="text-[11px] break-words text-muted">{t.deleteQuestion(project.name)}</p>
            <div className="flex flex-wrap gap-1.5">
              <button
                type="button"
                // The confirmation replaces the button that opened it, so focus moves here.
                autoFocus
                className={`${button} border-danger/40 text-danger`}
                disabled={busy}
                onClick={() => run(onDelete)}
              >
                {t.deleteNow}
              </button>
              <button
                type="button"
                className={button}
                disabled={busy}
                onClick={() => {
                  setConfirming(false);
                  // The button comes back with the next render.
                  setTimeout(() => deleteButton.current?.focus(), 0);
                }}
              >
                {t.cancel}
              </button>
            </div>
          </div>
        ) : (
          <div className="border-t border-line pt-2">
            <button
              ref={deleteButton}
              type="button"
              className={`${button} text-danger`}
              disabled={busy}
              onClick={() => setConfirming(true)}
            >
              {t.delete}
            </button>
          </div>
        ))}
    </form>
  );
}
