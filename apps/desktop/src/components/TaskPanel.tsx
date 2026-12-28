import { useId, useState } from "react";
import { useLang, useT } from "../i18n";
import { folderName, LEVELS, newRecipient, undoSummary } from "../lib/folders";
import type { FolderTask, TaskLevel, UndoneFile } from "../lib/types";
import { Folder } from "./icons";

const focus = "focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none";
const pill = `min-h-6 shrink-0 rounded-full border border-control px-2.5 py-0.5 hover:bg-hover disabled:opacity-40 ${focus}`;
const quiet = `min-h-6 shrink-0 rounded-full px-2 py-0.5 text-muted hover:bg-hover hover:text-fg disabled:opacity-40 ${focus}`;
const box = "mx-3 mb-2 flex shrink-0 flex-col gap-1.5 rounded-lg border border-line bg-sunken px-3 py-2 text-[11px]";

interface SetupProps {
  /** Who gets what is read; null when it stays on this computer. */
  recipient: string | null;
  earlier: readonly FolderTask[];
  pending: boolean;
  error: string | null;
  onPick: () => void;
  onCancel: () => void;
  onShow: (id: string) => void;
}

/** Before a folder is picked: what that allows and who receives what is read. */
export function TaskSetup({ recipient, earlier, pending, error, onPick, onCancel, onShow }: SetupProps) {
  const t = useT().folders;
  const lang = useLang();
  return (
    <section aria-label={t.title} className={box}>
      <p>{t.startHint}</p>
      <p className={recipient === null ? "text-muted" : "text-warn"}>{recipient === null ? t.staysHere : t.goesTo(recipient)}</p>
      <div className="flex flex-wrap gap-2">
        <button type="button" autoFocus onClick={onPick} disabled={pending} className={pill}>
          {t.pick}
        </button>
        <button type="button" onClick={onCancel} className={quiet}>
          {t.cancel}
        </button>
      </div>
      <Problem text={error} />
      {earlier.length > 0 && (
        <>
          <h3 className="mt-1 font-medium">{t.earlier}</h3>
          <ul className="flex max-h-28 flex-col overflow-y-auto">
            {earlier.map((task) => {
              const name = folderName(task.folder);
              const date = new Date(task.startedAt).toLocaleString(lang, { dateStyle: "medium", timeStyle: "short" });
              return (
                <li key={task.id} className="flex items-center gap-2">
                  <span className="min-w-0 flex-1 truncate" title={task.folder}>
                    {name}
                    <span className="ml-1.5 text-muted">
                      {date} · {t.changes(task.changes.length)}
                    </span>
                  </span>
                  <button type="button" className={quiet} aria-label={t.showNamed(name, date)} onClick={() => onShow(task.id)}>
                    {t.show}
                  </button>
                </li>
              );
            })}
          </ul>
        </>
      )}
    </section>
  );
}

interface Props {
  task: FolderTask;
  /** Who gets what is read with the provider and model selected now. */
  recipient: string | null;
  /** Why the model cannot work here although the folder is open. */
  blocked: "noTools" | "toolsOff" | null;
  /** A reply is running: its files are not taken back under it. */
  busy: boolean;
  pending: boolean;
  error: string | null;
  onLevel: (level: TaskLevel) => void;
  onAllowRecipient: () => void;
  onClose: () => void;
  onUndo: (path?: string) => Promise<UndoneFile[] | null>;
  onForget: () => void;
  onHide: () => void;
}

/** The folder a chat works in: what the model may do there, and what it changed. */
export function TaskPanel(props: Props) {
  const { task, recipient, blocked, busy, pending, error } = props;
  const t = useT().folders;
  const levelName = useId();
  const [asking, setAsking] = useState<"undo" | "forget" | null>(null);
  const [undone, setUndone] = useState<UndoneFile[] | null>(null);
  const { changes, open, level } = task;
  const receiver = newRecipient(task, recipient);

  const undo = (path?: string) => {
    setAsking(null);
    setUndone(null);
    void props.onUndo(path).then(setUndone);
  };

  return (
    <section aria-label={t.title} className={box}>
      <div className="flex items-center gap-2">
        <Folder width={13} height={13} className="shrink-0 text-muted" />
        <span className="selectable min-w-0 flex-1 truncate text-[12px] font-medium" title={task.folder}>
          {folderName(task.folder)}
        </span>
        {open ? (
          <button type="button" className={quiet} disabled={pending} onClick={props.onClose}>
            {t.end}
          </button>
        ) : (
          <button type="button" className={quiet} onClick={props.onHide}>
            {t.hide}
          </button>
        )}
      </div>

      {open ? (
        <>
          <fieldset disabled={pending} className="flex flex-col gap-1">
            <legend className="sr-only">{t.level}</legend>
            <div className="flex flex-wrap gap-1">
              {LEVELS.map((l) => (
                <label
                  key={l}
                  className={`relative flex min-h-6 items-center rounded-full border px-2.5 py-0.5 has-focus-visible:ring-2 has-focus-visible:ring-accent/60 ${
                    level === l ? "border-fg font-medium" : "border-control text-muted hover:bg-hover hover:text-fg"
                  }`}
                >
                  <input
                    type="radio"
                    name={levelName}
                    className="absolute inset-0 m-0 cursor-pointer opacity-0"
                    checked={level === l}
                    onChange={() => props.onLevel(l)}
                  />
                  {t.levels[l]}
                </label>
              ))}
            </div>
          </fieldset>
          <p role="status" className={level === null ? "text-warn" : "text-muted"}>
            {level === null ? t.noLevel : t.levelHints[level]}
          </p>
        </>
      ) : (
        <p role="status" className="text-warn">
          {t.closed}
        </p>
      )}
      {open && blocked !== null && <p className="text-warn">{t[blocked]}</p>}
      {receiver !== null && (
        <div className="flex flex-wrap items-center gap-2">
          <p className="min-w-0 flex-1 basis-52 break-words text-warn">{t.recipientChanged(receiver)}</p>
          <button type="button" className={pill} disabled={pending} onClick={props.onAllowRecipient}>
            {t.allowRecipient}
          </button>
        </div>
      )}

      {changes.length === 0 ? (
        open && <p className="text-muted">{t.noChanges}</p>
      ) : (
        <details open={!open} className="group">
          <summary className={`cursor-pointer rounded font-medium ${focus}`}>{t.changes(changes.length)}</summary>
          <ul className="mt-1 flex max-h-32 flex-col overflow-y-auto">
            {changes.map(({ path, created }) => (
              <li key={path} className="flex items-center gap-2">
                <span className="selectable min-w-0 flex-1 break-all">
                  {path}
                  {created && <span className="ml-1.5 text-muted">{t.created}</span>}
                </span>
                <button
                  type="button"
                  className={quiet}
                  aria-label={created ? t.undoCreatedNamed(path) : t.undoNamed(path)}
                  title={busy ? t.undoBusy : undefined}
                  disabled={busy || pending}
                  onClick={() => undo(path)}
                >
                  {t.undo}
                </button>
              </li>
            ))}
          </ul>
          {asking === null ? (
            <div className="mt-1 flex flex-wrap gap-2">
              <button
                type="button"
                className={pill}
                title={busy ? t.undoBusy : undefined}
                disabled={busy || pending}
                onClick={() => setAsking("undo")}
              >
                {t.undoAll}
              </button>
              {!open && (
                <button type="button" className={quiet} disabled={pending} onClick={() => setAsking("forget")}>
                  {t.forget}
                </button>
              )}
            </div>
          ) : (
            <div role="group" aria-label={asking === "undo" ? t.undoAll : t.forget} className="mt-1 flex flex-wrap items-center gap-2">
              <p className="min-w-0 flex-1 basis-52">{asking === "undo" ? t.undoAllConfirm(changes.length) : t.forgetConfirm}</p>
              <button type="button" autoFocus className={quiet} onClick={() => setAsking(null)}>
                {t.cancel}
              </button>
              <button
                type="button"
                className={pill}
                disabled={busy || pending}
                onClick={() => {
                  if (asking === "undo") undo();
                  else props.onForget();
                }}
              >
                {asking === "undo" ? t.undoAll : t.forget}
              </button>
            </div>
          )}
        </details>
      )}
      <Undone files={busy ? null : undone} />
      <Problem text={error} />
    </section>
  );
}

function Undone({ files }: { files: UndoneFile[] | null }) {
  const t = useT().folders;
  const { restored, changed, failed } = undoSummary(files ?? []);
  return (
    <div role="status" className="selectable break-words empty:hidden">
      {restored.length > 0 && <p>{t.restored(restored.length)}</p>}
      {changed.length > 0 && <p className="text-warn">{t.changedSince(changed.join(", "))}</p>}
      {failed.length > 0 && <p className="text-danger">{t.undoFailed(failed.join(", "))}</p>}
    </div>
  );
}

function Problem({ text }: { text: string | null }) {
  if (text === null) return null;
  return (
    <p role="alert" className="selectable break-words text-danger">
      {text}
    </p>
  );
}
