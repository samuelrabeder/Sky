import { useCallback, useEffect, useId, useRef, useState } from "react";
import { useLang, useT } from "../i18n";
import { api, errorMessage, isTauri } from "../lib/api";
import { emptyServer, MAX_NAME, MAX_VARIABLES, readConfig, toServer, type ServerForm } from "../lib/mcp";
import type { AppSettings, McpServer, NewMcpServer, SettingsPatch } from "../lib/types";
import { dangerButton, Field, inputClass, primaryButton, secondaryButton } from "./AddProviderForm";
import { Toggle } from "./GeneralSection";

interface Props {
  settings: AppSettings | null;
  settingsError: string | null;
  onSave: (patch: SettingsPatch) => Promise<AppSettings>;
}

const muted = "text-[11px] text-muted";
const alert = "selectable text-[12px] break-words text-danger";

/** Whether the model may use tools, and the servers that bring more of them. */
export function ToolsSection({ settings, settingsError, onSave }: Props) {
  const { tools: text, settings: settingsText } = useT();
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);

  if (!settings) {
    return (
      <p role="alert" className={alert}>
        {settingsText.unavailable(settingsError)}
      </p>
    );
  }
  const save = async (enabled: boolean) => {
    setPending(true);
    setError(null);
    try {
      await onSave({ tools: { enabled } });
    } catch (err: unknown) {
      setError(errorMessage(err));
    } finally {
      setPending(false);
    }
  };
  return (
    <div className="flex flex-col gap-5">
      <fieldset className="flex flex-col gap-1.5" aria-busy={pending}>
        <legend className="mb-1 text-[12px] font-semibold">{text.settings.legend}</legend>
        <Toggle
          label={text.settings.enable}
          checked={settings.tools.enabled}
          disabled={pending}
          onChange={(enabled) => void save(enabled)}
        />
        <p className={muted}>{text.settings.hint}</p>
        {error && (
          <p role="alert" className={alert}>
            {error}
          </p>
        )}
      </fieldset>
      <Servers toolsOn={settings.tools.enabled} />
    </div>
  );
}

function Servers({ toolsOn }: { toolsOn: boolean }) {
  const t = useT().mcp;
  const [servers, setServers] = useState<McpServer[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [adding, setAdding] = useState(false);
  const addButton = useRef<HTMLButtonElement>(null);
  const heading = useRef<HTMLHeadingElement>(null);

  const reload = useCallback(
    () =>
      api
        .mcpServers()
        .then((list) => {
          setServers(list);
          setError(null);
        })
        .catch((err: unknown) => {
          setError(errorMessage(err));
        }),
    [],
  );
  useEffect(() => {
    if (isTauri()) void reload();
  }, [reload]);

  return (
    <section aria-label={t.title} className="flex flex-col gap-2">
      <h2 ref={heading} tabIndex={-1} className="text-[12px] font-semibold outline-none">
        {t.title}
      </h2>
      <p className={muted}>{t.intro}</p>
      {!toolsOn && servers !== null && servers.length > 0 && <p className="text-[12px] text-warn">{t.toolsOff}</p>}
      {error && (
        <p role="alert" className={alert}>
          {error}
        </p>
      )}
      <p role="status" className={notice ? "text-[12px]" : "sr-only"}>
        {notice}
      </p>
      {servers === null
        ? !error && <p className={muted}>{t.loading}</p>
        : servers.length === 0 && <p className={muted}>{t.none}</p>}
      {servers !== null && servers.length > 0 && (
        <ul className="flex flex-col gap-2">
          {servers.map((s) => (
            <ServerRow
              key={s.id}
              server={s}
              onBegin={() => setNotice(null)}
              onChanged={async (text) => {
                setNotice(text);
                await reload();
              }}
              onRemoved={() => heading.current?.focus()}
            />
          ))}
        </ul>
      )}
      {adding ? (
        <AddServer
          onAdded={async (name) => {
            await reload();
            setAdding(false);
            setNotice(t.added(name));
            heading.current?.focus();
          }}
          onCancel={() => {
            setAdding(false);
            requestAnimationFrame(() => addButton.current?.focus());
          }}
        />
      ) : (
        <button
          ref={addButton}
          type="button"
          onClick={() => {
            setAdding(true);
            setNotice(null);
          }}
          className={`${primaryButton} self-start`}
        >
          {t.add}
        </button>
      )}
    </section>
  );
}

function ServerRow({
  server,
  onBegin,
  onChanged,
  onRemoved,
}: {
  server: McpServer;
  /** An action begins: what was said about the last one is over. */
  onBegin: () => void;
  onChanged: (notice: string | null) => Promise<void>;
  onRemoved: () => void;
}) {
  const t = useT().mcp;
  const german = useLang() === "de";
  const [state, setState] = useState<"idle" | "starting" | "busy" | "confirm">("idle");
  const [error, setError] = useState<string | null>(null);
  const cancel = useRef<HTMLButtonElement>(null);
  const removeButton = useRef<HTMLButtonElement>(null);
  const pending = state === "starting" || state === "busy";

  useEffect(() => {
    if (state === "confirm") cancel.current?.focus();
  }, [state]);

  const act = async (during: "starting" | "busy", work: () => Promise<string>) => {
    setState(during);
    setError(null);
    onBegin();
    try {
      await onChanged(await work());
    } catch (err: unknown) {
      setError(errorMessage(err));
      await onChanged(null);
    } finally {
      setState("idle");
    }
  };

  /** The running start then answers that nothing was started. */
  const cancelStart = async () => {
    setState("busy");
    try {
      await api.mcpStop(server.id);
      await onChanged(t.wasStopped(server.name));
    } catch (err: unknown) {
      setError(errorMessage(err));
    }
  };

  const problem = pending ? null : (error ?? server.error);
  return (
    <li aria-label={server.name} className="flex flex-col gap-2 rounded-xl border border-line p-3 text-[12px]">
      <div className="flex flex-wrap items-center gap-2">
        <span
          aria-hidden="true"
          className={`size-2 shrink-0 rounded-full ${server.running ? "bg-ok" : "bg-subtle"} ${
            state === "starting" ? "motion-safe:animate-pulse" : ""
          }`}
        />
        <span className="min-w-0 flex-1 truncate font-medium">
          {server.name}
          <span className="font-normal text-muted">
            {" · "}
            {state === "starting" ? t.starting : server.running ? t.running : t.stopped}
          </span>
        </span>
        {server.running || state === "starting" ? (
          <button
            type="button"
            aria-label={t.stopNamed(server.name)}
            disabled={state === "busy"}
            onClick={() =>
              void (state === "starting"
                ? cancelStart()
                : act("busy", async () => {
                    await api.mcpStop(server.id);
                    return t.wasStopped(server.name);
                  }))
            }
            className={secondaryButton}
          >
            {t.stop}
          </button>
        ) : (
          <button
            type="button"
            aria-label={t.startNamed(server.name)}
            disabled={pending}
            onClick={() =>
              void act("starting", async () =>
                (await api.mcpStart(server.id, german)) ? t.started(server.name) : t.notStarted(server.name),
              )
            }
            className={secondaryButton}
          >
            {t.start}
          </button>
        )}
        <button
          ref={removeButton}
          type="button"
          aria-label={t.removeNamed(server.name)}
          disabled={pending || state === "confirm"}
          onClick={() => setState("confirm")}
          className={secondaryButton}
        >
          {t.remove}
        </button>
      </div>
      {state === "starting" && <p role="status">{t.startingHint}</p>}
      {state === "confirm" && (
        <div role="alertdialog" aria-label={t.removeNamed(server.name)} className="flex flex-wrap items-center gap-2">
          <p>{t.removeConfirm(server.name)}</p>
          <button
            ref={cancel}
            type="button"
            onClick={() => {
              setState("idle");
              requestAnimationFrame(() => removeButton.current?.focus());
            }}
            className={secondaryButton}
          >
            {t.cancel}
          </button>
          <button
            type="button"
            onClick={() =>
              void act("busy", async () => {
                await api.mcpRemove(server.id);
                onRemoved();
                return t.removed(server.name);
              })
            }
            className={dangerButton}
          >
            {t.remove}
          </button>
        </div>
      )}
      {problem && (
        <p role="alert" className={alert}>
          {problem}
        </p>
      )}
      <dl className="selectable grid grid-cols-[auto_1fr] gap-x-2 gap-y-0.5 text-[11px] text-muted">
        <dt>{t.command}</dt>
        <dd className="font-mono break-all">{[server.command, ...server.args].map(quoted).join(" ")}</dd>
        {server.cwd !== null && (
          <>
            <dt>{t.folder}</dt>
            <dd className="font-mono break-all">{server.cwd}</dd>
          </>
        )}
        {server.envNames.length > 0 && (
          <>
            <dt>{t.variables}</dt>
            <dd className="font-mono break-all">{server.envNames.join(", ")}</dd>
          </>
        )}
      </dl>
      {server.running &&
        (server.tools.length === 0 ? (
          <p className={muted}>{t.noTools}</p>
        ) : (
          <details>
            <summary className="cursor-pointer text-muted hover:text-fg">{t.tools(server.tools.length)}</summary>
            <ul className="selectable mt-1.5 flex flex-col gap-1.5">
              {server.tools.map((tool) => (
                <li key={tool.name}>
                  <span className="font-mono break-all">{tool.name}</span>
                  {tool.description && <span className={`block break-words ${muted}`}>{tool.description}</span>}
                </li>
              ))}
            </ul>
            <p className={`mt-1.5 ${muted}`}>{t.fromServer}</p>
          </details>
        ))}
    </li>
  );
}

/** Marks where an argument with spaces begins and ends. */
const quoted = (part: string) => (/^[^\s"']+$/.test(part) ? part : JSON.stringify(part));

function AddServer({ onAdded, onCancel }: { onAdded: (name: string) => Promise<void>; onCancel: () => void }) {
  const t = useT().mcp;
  const [form, setForm] = useState<ServerForm>(emptyServer);
  const [config, setConfig] = useState("");
  const [configProblem, setConfigProblem] = useState<string | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [pending, setPending] = useState(false);
  const name = useRef<HTMLInputElement>(null);
  const id = useId();
  const set = (patch: Partial<ServerForm>) => setForm((f) => ({ ...f, ...patch }));

  useEffect(() => {
    name.current?.focus();
  }, []);

  const applyConfig = () => {
    const read = readConfig(config);
    if ("problem" in read) {
      setConfigProblem(t.config.problem[read.problem]);
      return;
    }
    setForm(read.form);
    // It may hold a key; it is in the form now.
    setConfig("");
    setConfigProblem(null);
    setProblem(null);
    name.current?.focus();
  };

  const add = async (server: NewMcpServer) => {
    setPending(true);
    setProblem(null);
    try {
      await api.mcpAdd(server);
      await onAdded(server.name);
    } catch (err: unknown) {
      setProblem(errorMessage(err));
      setPending(false);
    }
  };

  const pickFolder = async () => {
    try {
      const folder = await api.pickProjectFolder();
      if (folder !== null) set({ cwd: folder });
    } catch (err: unknown) {
      setProblem(errorMessage(err));
    }
  };

  return (
    <form
      aria-label={t.add}
      onSubmit={(e) => {
        e.preventDefault();
        if (pending) return;
        const result = toServer(form);
        if ("problem" in result) setProblem(t.problem[result.problem]);
        else void add(result.server);
      }}
      className="flex flex-col gap-3 rounded-xl border border-line p-3 text-[12px]"
    >
      <details>
        <summary className="cursor-pointer text-muted hover:text-fg">{t.config.summary}</summary>
        <div className="mt-2 flex flex-col items-start gap-2">
          <label htmlFor={`${id}-config`}>{t.config.label}</label>
          <textarea
            id={`${id}-config`}
            rows={5}
            spellCheck={false}
            value={config}
            onChange={(e) => setConfig(e.target.value)}
            className={`${inputClass} w-full font-mono`}
          />
          {configProblem && (
            <p role="alert" className={alert}>
              {configProblem}
            </p>
          )}
          <button type="button" disabled={config.trim() === ""} onClick={applyConfig} className={secondaryButton}>
            {t.config.apply}
          </button>
        </div>
      </details>
      <Field id={`${id}-name`} label={t.name}>
        <input
          ref={name}
          id={`${id}-name`}
          value={form.name}
          maxLength={MAX_NAME}
          onChange={(e) => set({ name: e.target.value })}
          className={inputClass}
        />
      </Field>
      <Field id={`${id}-command`} label={t.commandLabel}>
        <input
          id={`${id}-command`}
          value={form.command}
          spellCheck={false}
          autoComplete="off"
          onChange={(e) => set({ command: e.target.value })}
          className={`${inputClass} font-mono`}
        />
      </Field>
      <Field id={`${id}-args`} label={t.args}>
        <textarea
          id={`${id}-args`}
          rows={3}
          spellCheck={false}
          value={form.args}
          onChange={(e) => set({ args: e.target.value })}
          className={`${inputClass} font-mono`}
        />
      </Field>
      <div role="group" aria-label={t.folderLabel} className="flex flex-col items-start gap-1">
        <span className="font-medium">{t.folderLabel}</span>
        <span className="selectable break-all text-muted">{form.cwd ?? t.folderNone}</span>
        <div className="flex flex-wrap gap-2">
          <button type="button" onClick={() => void pickFolder()} className={secondaryButton}>
            {t.pickFolder}
          </button>
          {form.cwd !== null && (
            <button type="button" onClick={() => set({ cwd: null })} className={secondaryButton}>
              {t.clearFolder}
            </button>
          )}
        </div>
      </div>
      <fieldset className="flex flex-col items-start gap-2">
        <legend className="mb-1 font-medium">{t.variables}</legend>
        <p className={muted}>{t.variablesHint}</p>
        {form.env.map((row, i) => {
          const change = (patch: Partial<typeof row>) =>
            set({ env: form.env.map((r, j) => (j === i ? { ...r, ...patch } : r)) });
          return (
            <div key={i} className="flex w-full flex-wrap gap-2">
              <input
                aria-label={t.variable(i + 1)}
                placeholder={t.variableHint}
                value={row.name}
                spellCheck={false}
                autoComplete="off"
                onChange={(e) => change({ name: e.target.value })}
                className={`${inputClass} min-w-28 flex-1 font-mono`}
              />
              <input
                aria-label={t.value(i + 1)}
                placeholder={t.valueHint}
                type="password"
                autoComplete="off"
                value={row.value}
                onChange={(e) => change({ value: e.target.value })}
                className={`${inputClass} min-w-28 flex-1`}
              />
              <button
                type="button"
                aria-label={t.removeVariable(i + 1)}
                onClick={() => set({ env: form.env.filter((_, j) => j !== i) })}
                className={secondaryButton}
              >
                {t.remove}
              </button>
            </div>
          );
        })}
        {form.env.length < MAX_VARIABLES && (
          <button
            type="button"
            onClick={() => set({ env: [...form.env, { name: "", value: "" }] })}
            className={secondaryButton}
          >
            {t.addVariable}
          </button>
        )}
      </fieldset>
      {problem && (
        <p role="alert" className={alert}>
          {problem}
        </p>
      )}
      <div className="flex gap-2">
        <button type="submit" disabled={pending} className={primaryButton}>
          {t.save}
        </button>
        <button type="button" disabled={pending} onClick={onCancel} className={secondaryButton}>
          {t.cancel}
        </button>
      </div>
    </form>
  );
}
