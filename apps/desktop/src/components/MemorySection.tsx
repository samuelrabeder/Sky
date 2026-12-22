import { useCallback, useEffect, useId, useRef, useState } from "react";
import { useT } from "../i18n";
import { api, errorMessage, isTauri } from "../lib/api";
import {
  ADDABLE_KINDS,
  MEMORY_PAGE,
  type MemoryConflict,
  type MemoryEntry,
  type MemoryOverview,
  type MemoryPatch,
  type MemorySaveResult,
} from "../lib/memory";
import { humanizeKind } from "../lib/notices";
import { Field, dangerButton, inputClass, primaryButton, secondaryButton } from "./AddProviderForm";

type Text = ReturnType<typeof useT>["memory"];
type Kind = (typeof ADDABLE_KINDS)[number];

const muted = "text-[11px] text-muted";
const heading = "text-[12px] font-semibold outline-none";
const SEARCH_DELAY_MS = 200;

function sensitiveQuestion(kinds: readonly string[], t: Text): string {
  return t.sensitiveQuestion([...new Set(kinds.map((k) => t.sensitiveKinds[k] ?? humanizeKind(k)))].join(", "));
}

const readState = () => Promise.all([api.memoryOverview(), api.memoryConflicts()]);

/** Chapter 08: memory on or off, what is saved, and getting rid of it. */
export function MemorySection() {
  const { memory: t } = useT();
  const [overview, setOverview] = useState<MemoryOverview | null>(null);
  const [entries, setEntries] = useState<MemoryEntry[] | null>(null);
  const [conflicts, setConflicts] = useState<MemoryConflict[]>([]);
  const [query, setQuery] = useState("");
  const [hasMore, setHasMore] = useState(false);
  const [pending, setPending] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const listHeading = useRef<HTMLHeadingElement>(null);
  const listId = useId();
  /** Only the newest list request may fill the list (typing starts several). */
  const listSeq = useRef(0);
  /** Rows shown, so a reload after a change keeps the pages that were opened. */
  const shown = useRef(MEMORY_PAGE);

  const loadList = useCallback(async (text: string, count: number) => {
    const seq = ++listSeq.current;
    const rows: MemoryEntry[] = [];
    let full = true;
    while (full && rows.length < count) {
      const page = await api.memoryList(text, rows.length, MEMORY_PAGE);
      if (seq !== listSeq.current) return;
      rows.push(...page);
      full = page.length === MEMORY_PAGE;
      // A search answers with its best matches only; there are no further pages.
      if (text.trim() !== "") full = false;
    }
    shown.current = Math.max(MEMORY_PAGE, rows.length);
    setEntries(rows);
    setHasMore(full);
  }, []);

  const applyState = ([nextOverview, nextConflicts]: [MemoryOverview, MemoryConflict[]]) => {
    setOverview(nextOverview);
    setConflicts(nextConflicts);
  };

  useEffect(() => {
    if (!isTauri()) return;
    readState()
      .then(applyState)
      .catch((err: unknown) => {
        setError(errorMessage(err));
      });
  }, []);

  useEffect(() => {
    if (!isTauri()) return;
    const timer = setTimeout(
      () => {
        loadList(query, MEMORY_PAGE).catch((err: unknown) => {
          setError(errorMessage(err));
        });
      },
      query === "" ? 0 : SEARCH_DELAY_MS,
    );
    return () => {
      clearTimeout(timer);
    };
  }, [query, loadList]);

  /** Runs one change, then reads everything again. False when it failed (the error is shown). */
  const change = async (action: () => Promise<string | null>): Promise<boolean> => {
    setPending(true);
    setError(null);
    setNotice(null);
    try {
      setNotice(await action());
      return true;
    } catch (err: unknown) {
      setError(errorMessage(err));
      return false;
    } finally {
      // After a failure too: the list may be out of date (a memory deleted elsewhere).
      await Promise.all([readState().then(applyState), loadList(query, shown.current)]).catch((err: unknown) => {
        setError(errorMessage(err));
      });
      setPending(false);
    }
  };

  /** Saves through `call`; hands a question about secrets back to the form instead of an error. */
  const save = async (call: () => Promise<MemorySaveResult>): Promise<MemorySaveResult | null> => {
    const box: { result: MemorySaveResult | null } = { result: null };
    await change(async () => {
      const result = await call();
      box.result = result;
      if (result.result === "saved") return t.saved;
      return result.result === "duplicate" ? t.duplicate : null;
    });
    return box.result;
  };

  if (!isTauri()) return <p className="text-[12px] text-muted">{t.desktopOnly}</p>;
  if (!overview) {
    return error ? (
      <p role="alert" className="selectable text-[12px] break-words text-danger">
        {error}
      </p>
    ) : (
      <p className="text-[12px] text-muted">{t.loading}</p>
    );
  }

  const configure = (patch: { enabled?: boolean; allowRemote?: boolean }) => {
    void change(async () => {
      await api.memoryConfigure(patch);
      return null;
    });
  };

  return (
    <div className="flex flex-col gap-4" aria-busy={pending}>
      <fieldset className="flex flex-col gap-1.5">
        <legend className="mb-1 text-[12px] font-semibold">{t.section}</legend>
        <Toggle
          label={t.enable}
          hint={t.enableHint}
          checked={overview.enabled}
          disabled={pending}
          onChange={(enabled) => {
            configure({ enabled });
          }}
        />
        {overview.enabled && (
          <Toggle
            label={t.allowRemote}
            hint={t.allowRemoteHint}
            checked={overview.allowRemote}
            disabled={pending}
            onChange={(allowRemote) => {
              configure({ allowRemote });
            }}
          />
        )}
      </fieldset>

      {(overview.problem !== null || overview.notices.length > 0) && (
        <div role="status" className="selectable flex flex-col gap-1 text-[12px] break-words text-warn">
          {[...(overview.problem !== null ? [overview.problem] : []), ...overview.notices].map((line) => (
            <p key={line}>{line}</p>
          ))}
        </div>
      )}

      {/* Always in the page, so screen readers announce what appears in it. */}
      <p role="status" className="selectable text-[12px] break-words text-muted empty:hidden">
        {notice}
      </p>
      {error && (
        <p role="alert" className="selectable text-[12px] break-words text-danger">
          {error}
        </p>
      )}

      {overview.enabled ? (
        <AddMemory
          pending={pending}
          onAdd={(kind, content, confirm) => save(() => api.memoryAdd(kind, content, confirm))}
        />
      ) : (
        overview.total > 0 && <p className={muted}>{t.off}</p>
      )}

      {conflicts.length > 0 && overview.enabled && (
        <section aria-label={t.conflictSection} className="flex flex-col gap-1.5">
          <h2 className={heading}>{t.conflictSection}</h2>
          <p className={muted}>{t.conflictHint}</p>
          <ul className="flex flex-col divide-y divide-line">
            {conflicts.map((c) => (
              <li key={c.id} className="flex flex-col items-start gap-1.5 py-2 text-[12px]">
                {([["keepFirst", c.first], ["keepSecond", c.second]] as const).map(([resolution, entry]) => (
                  <div key={resolution} className="flex w-full items-start gap-2">
                    <span className="selectable min-w-0 flex-1 break-words">{entry.content}</span>
                    <button
                      type="button"
                      className={secondaryButton}
                      aria-label={t.keepThisFor(entry.title)}
                      disabled={pending}
                      onClick={() => {
                        void change(async () => {
                          await api.memoryResolveConflict(c.id, resolution);
                          return t.saved;
                        }).then(() => listHeading.current?.focus());
                      }}
                    >
                      {t.keepThis}
                    </button>
                  </div>
                ))}
                <button
                  type="button"
                  className={secondaryButton}
                  disabled={pending}
                  onClick={() => {
                    void change(async () => {
                      await api.memoryResolveConflict(c.id, "keepBoth");
                      return t.saved;
                    }).then(() => listHeading.current?.focus());
                  }}
                >
                  {t.keepBoth}
                </button>
              </li>
            ))}
          </ul>
        </section>
      )}

      <section aria-labelledby={listId} className="flex flex-col gap-1.5">
        <h2 id={listId} ref={listHeading} tabIndex={-1} className={heading}>
          {t.listSection}
        </h2>
        {overview.total === 0 ? (
          <p className={muted}>{t.empty}</p>
        ) : (
          <>
            <p className={muted}>{t.count(overview.total)}</p>
            <input
              type="search"
              className={inputClass}
              aria-label={t.search}
              placeholder={t.search}
              value={query}
              onChange={(e) => {
                setQuery(e.target.value);
              }}
            />
            {entries?.length === 0 && query.trim() !== "" && <p className={muted}>{t.noMatch}</p>}
            <ul className="flex flex-col divide-y divide-line">
              {(entries ?? []).map((entry) => (
                <MemoryRow
                  key={entry.id}
                  entry={entry}
                  editable={overview.enabled}
                  pending={pending}
                  onSave={(patch) => save(() => api.memoryUpdate(entry.id, patch))}
                  onForget={async () => {
                    const done = await change(async () => {
                      await api.memoryDelete(entry.id);
                      return t.forgotten;
                    });
                    // The row is gone and its buttons with it.
                    if (done) listHeading.current?.focus();
                  }}
                />
              ))}
            </ul>
            {hasMore && (
              <div>
                <button
                  type="button"
                  className={secondaryButton}
                  disabled={pending}
                  onClick={() => {
                    loadList(query, shown.current + MEMORY_PAGE).catch((err: unknown) => {
                      setError(errorMessage(err));
                    });
                  }}
                >
                  {t.more}
                </button>
              </div>
            )}
          </>
        )}
      </section>

      {overview.total + overview.backups > 0 && (
        <section aria-label={t.dataSection} className="flex flex-col gap-1.5">
          <h2 className={heading}>{t.dataSection}</h2>
          <p className={muted}>{t.dataHint(overview.backups)}</p>
          <DataActions
            pending={pending}
            onExport={() =>
              change(async () => {
                const path = await api.memoryExport();
                return path === null ? null : t.exported(path);
              })
            }
            onDeleteAll={async () => {
              setQuery("");
              await change(async () => {
                const report = await api.memoryDeleteAll();
                if (report.residue !== null) throw new Error(t.residue(report.residue));
                return t.deletedAll(report.deleted);
              });
              listHeading.current?.focus();
            }}
          />
        </section>
      )}
    </div>
  );
}

function Toggle(props: {
  label: string;
  hint: string;
  checked: boolean;
  disabled: boolean;
  onChange: (checked: boolean) => void;
}) {
  return (
    <label className="flex cursor-pointer items-start gap-1.5 text-[12px]">
      <input
        type="checkbox"
        checked={props.checked}
        // Not `disabled`: that would drop the keyboard focus while the change is saved.
        aria-disabled={props.disabled || undefined}
        onChange={(e) => {
          if (!props.disabled) props.onChange(e.target.checked);
        }}
        className="mt-0.5 size-3 accent-accent"
      />
      <span>
        {props.label}
        <span className={`block ${muted}`}>{props.hint}</span>
      </span>
    </label>
  );
}

/** Asks before text that looks like a secret is stored. */
function SensitiveQuestion(props: {
  kinds: readonly string[];
  pending: boolean;
  onConfirm: () => void;
  onCancel: () => void;
}) {
  const { memory: t } = useT();
  const id = useId();
  return (
    <div role="group" aria-labelledby={id} className="flex flex-col gap-1.5">
      <p id={id} className="text-[12px] break-words text-warn">
        {sensitiveQuestion(props.kinds, t)}
      </p>
      <div className="flex flex-wrap gap-1.5">
        {/* The question replaces the button that asked for it, so focus moves to the safe answer. */}
        <button type="button" autoFocus className={secondaryButton} disabled={props.pending} onClick={props.onCancel}>
          {t.cancel}
        </button>
        <button type="button" className={dangerButton} disabled={props.pending} onClick={props.onConfirm}>
          {t.saveAnyway}
        </button>
      </div>
    </div>
  );
}

function AddMemory(props: {
  pending: boolean;
  onAdd: (kind: Kind, content: string, confirmSensitive: boolean) => Promise<MemorySaveResult | null>;
}) {
  const { memory: t } = useT();
  const [kind, setKind] = useState<Kind>("longTerm");
  const [content, setContent] = useState("");
  const [sensitive, setSensitive] = useState<string[] | null>(null);
  const field = useRef<HTMLTextAreaElement>(null);
  const textId = useId();
  const hintId = useId();
  const kindId = useId();

  const submit = async (confirm: boolean) => {
    if (props.pending || content.trim() === "") return;
    const result = await props.onAdd(kind, content.trim(), confirm);
    if (result === null) return; // failed: the text stays for another try
    if (result.result === "sensitive") {
      setSensitive(result.kinds);
      return;
    }
    setSensitive(null);
    if (result.result === "saved") setContent("");
    field.current?.focus();
  };

  return (
    <form
      aria-label={t.addSection}
      className="flex flex-col gap-2"
      onSubmit={(e) => {
        e.preventDefault();
        void submit(false);
      }}
    >
      <h2 className={heading}>{t.addSection}</h2>
      <Field id={textId} label={t.text}>
        <textarea
          id={textId}
          ref={field}
          rows={2}
          className={inputClass}
          aria-describedby={hintId}
          value={content}
          onChange={(e) => {
            setContent(e.target.value);
            setSensitive(null);
          }}
        />
      </Field>
      <p id={hintId} className={muted}>
        {t.textHint}
      </p>
      <Field id={kindId} label={t.kind}>
        <select
          id={kindId}
          className={inputClass}
          value={kind}
          onChange={(e) => {
            setKind(e.target.value as Kind);
          }}
        >
          {ADDABLE_KINDS.map((k) => (
            <option key={k} value={k}>
              {t.kinds[k]}
            </option>
          ))}
        </select>
      </Field>
      <p className={muted}>{t.kindHints[kind]}</p>
      {sensitive ? (
        <SensitiveQuestion
          kinds={sensitive}
          pending={props.pending}
          onConfirm={() => void submit(true)}
          onCancel={() => {
            setSensitive(null);
            field.current?.focus();
          }}
        />
      ) : (
        <div>
          <button type="submit" className={primaryButton} disabled={props.pending || content.trim() === ""}>
            {props.pending ? t.saving : t.add}
          </button>
        </div>
      )}
    </form>
  );
}

function MemoryRow(props: {
  entry: MemoryEntry;
  editable: boolean;
  pending: boolean;
  onSave: (patch: MemoryPatch) => Promise<MemorySaveResult | null>;
  onForget: () => Promise<void>;
}) {
  const { memory: t } = useT();
  const { entry, pending } = props;
  const [mode, setMode] = useState<"view" | "edit" | "forget">("view");
  const [draft, setDraft] = useState("");
  const [sensitive, setSensitive] = useState<string[] | null>(null);
  const editButton = useRef<HTMLButtonElement>(null);
  const forgetButton = useRef<HTMLButtonElement>(null);
  const questionId = useId();

  /** Back to the plain row, with focus on the button that opened the form. */
  const close = (button: React.RefObject<HTMLButtonElement | null>) => {
    setMode("view");
    setSensitive(null);
    requestAnimationFrame(() => button.current?.focus());
  };
  const submit = async (confirm: boolean) => {
    const text = draft.trim();
    if (pending || text === "") return;
    if (text === entry.content) {
      close(editButton);
      return;
    }
    const result = await props.onSave({ content: text, ...(confirm && { confirmSensitive: true }) });
    if (result?.result === "sensitive") setSensitive(result.kinds);
    else if (result) close(editButton);
  };

  if (mode === "edit" && props.editable) {
    return (
      <li className="py-2">
        <form
          className="flex flex-col gap-1.5"
          onSubmit={(e) => {
            e.preventDefault();
            void submit(false);
          }}
        >
          <textarea
            autoFocus
            rows={3}
            className={inputClass}
            aria-label={t.editLabel}
            value={draft}
            onChange={(e) => {
              setDraft(e.target.value);
              setSensitive(null);
            }}
          />
          {sensitive ? (
            <SensitiveQuestion
              kinds={sensitive}
              pending={pending}
              onConfirm={() => void submit(true)}
              onCancel={() => {
                close(editButton);
              }}
            />
          ) : (
            <div className="flex flex-wrap gap-1.5">
              <button type="submit" className={primaryButton} disabled={pending || draft.trim() === ""}>
                {t.save}
              </button>
              <button
                type="button"
                className={secondaryButton}
                disabled={pending}
                onClick={() => {
                  close(editButton);
                }}
              >
                {t.cancel}
              </button>
            </div>
          )}
        </form>
      </li>
    );
  }

  return (
    <li className="flex flex-col gap-1.5 py-2 text-[12px]">
      <p className="selectable break-words whitespace-pre-wrap">{entry.content}</p>
      <p className={muted}>
        {[t.kinds[entry.kind], ...(entry.useCount > 0 ? [t.used(entry.useCount)] : [])].join(" · ")}
      </p>
      {mode === "forget" ? (
        // Keyed apart: React would otherwise turn "Edit" into "Cancel" in place, without focusing it.
        <div key="forget" role="group" aria-labelledby={questionId} className="flex flex-wrap items-center gap-1.5">
          <p id={questionId}>{t.forgetQuestion}</p>
          <button
            type="button"
            autoFocus
            className={secondaryButton}
            disabled={pending}
            onClick={() => {
              close(forgetButton);
            }}
          >
            {t.cancel}
          </button>
          <button type="button" className={dangerButton} disabled={pending} onClick={() => void props.onForget()}>
            {t.forget}
          </button>
        </div>
      ) : (
        <div key="actions" className="flex flex-wrap items-center gap-x-3 gap-y-1.5">
          <label className="flex cursor-pointer items-center gap-1.5">
            <input
              type="checkbox"
              checked={entry.pinned}
              disabled={!props.editable}
              aria-disabled={pending || undefined}
              aria-label={t.alwaysFor(entry.title)}
              onChange={(e) => {
                if (!pending) void props.onSave({ pinned: e.target.checked });
              }}
              className="size-3 accent-accent"
            />
            {t.always}
          </label>
          {props.editable && (
            <button
              type="button"
              ref={editButton}
              className={secondaryButton}
              aria-label={t.editFor(entry.title)}
              disabled={pending}
              onClick={() => {
                setDraft(entry.content);
                setMode("edit");
              }}
            >
              {t.edit}
            </button>
          )}
          <button
            type="button"
            ref={forgetButton}
            className={secondaryButton}
            aria-label={t.forgetFor(entry.title)}
            disabled={pending}
            onClick={() => {
              setMode("forget");
            }}
          >
            {t.forget}
          </button>
        </div>
      )}
    </li>
  );
}

function DataActions(props: { pending: boolean; onExport: () => Promise<unknown>; onDeleteAll: () => Promise<void> }) {
  const { memory: t } = useT();
  const [confirming, setConfirming] = useState(false);
  const opener = useRef<HTMLButtonElement>(null);
  const exporter = useRef<HTMLButtonElement>(null);
  const questionId = useId();
  if (!confirming) {
    return (
      <div className="flex flex-wrap gap-1.5">
        <button
          type="button"
          ref={exporter}
          className={secondaryButton}
          disabled={props.pending}
          onClick={() => {
            void props.onExport().then(() => requestAnimationFrame(() => exporter.current?.focus()));
          }}
        >
          {t.export}
        </button>
        <button
          type="button"
          ref={opener}
          className={`${secondaryButton} text-danger`}
          disabled={props.pending}
          onClick={() => {
            setConfirming(true);
          }}
        >
          {t.deleteAll}
        </button>
      </div>
    );
  }
  return (
    <div role="group" aria-labelledby={questionId} className="flex flex-col gap-1.5">
      <p id={questionId} className="text-[12px]">
        {t.deleteAllQuestion}
      </p>
      <div className="flex flex-wrap gap-1.5">
        <button
          type="button"
          autoFocus
          className={secondaryButton}
          disabled={props.pending}
          onClick={() => {
            setConfirming(false);
            requestAnimationFrame(() => opener.current?.focus());
          }}
        >
          {t.cancel}
        </button>
        <button
          type="button"
          className={dangerButton}
          disabled={props.pending}
          onClick={() => {
            void props.onDeleteAll().finally(() => {
              setConfirming(false);
            });
          }}
        >
          {props.pending ? t.deleting : t.deleteAllConfirm}
        </button>
      </div>
    </div>
  );
}
