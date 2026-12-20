import { useEffect, useId, useRef, useState } from "react";
import type { usePull } from "../hooks/usePull";
import { api, errorMessage } from "../lib/api";
import { neighborAfterRemoval } from "../lib/focus";
import { formatBytes, formatTimestamp } from "../lib/format";
import { isImeKey } from "../lib/ime";
import { describeOtherPull, pullAnnouncement, pullPercent, pullTotals, validateModelName } from "../lib/pull";
import type { ModelDetails, ModelInfo, ProviderEntry } from "../lib/types";
import { dangerButton, Field, inputClass, primaryButton, secondaryButton } from "./AddProviderForm";
import { CapabilityBadges } from "./Badges";
import { ModelPlanView } from "./ResourcesSection";

interface Props {
  providers: ProviderEntry[];
  /** The provider selected in the model picker; preferred when it can manage models. */
  currentProviderId: string;
  pull: ReturnType<typeof usePull>;
  /** Re-reads providers and models in the app after the installed models changed. */
  onChanged: () => Promise<void>;
}

type Listing =
  | { providerId: string; models: ModelInfo[]; error: null }
  | { providerId: string; models: null; error: string };

type DetailsState =
  | { modelId: string; status: "loading" }
  | { modelId: string; status: "ready"; details: ModelDetails }
  | { modelId: string; status: "error"; message: string };

/** Installed models of providers that can manage them (Ollama): details, pull and delete. */
export function ModelsSection({ providers, currentProviderId, pull, onChanged }: Props) {
  const managers = providers.filter((p) => p.canManageModels);
  const [chosen, setChosen] = useState<string>(currentProviderId);
  const active = managers.find((p) => p.id === chosen) ?? managers.find((p) => p.id === currentProviderId) ?? managers[0];
  const activeId = active?.id ?? null;
  const [listing, setListing] = useState<Listing | null>(null);
  const [reloadTick, setReloadTick] = useState(0);
  const providerField = useId();

  // A pull that ended changes the installed models: read the list again.
  const pullEnded = pull.state && pull.state.phase !== "running" ? pull.state.requestId : "";

  useEffect(() => {
    if (activeId === null) return;
    let cancelled = false;
    api
      .listModels(activeId)
      .then((models) => {
        if (!cancelled) setListing({ providerId: activeId, models, error: null });
      })
      .catch((err: unknown) => {
        if (!cancelled) setListing({ providerId: activeId, models: null, error: errorMessage(err) });
      });
    return () => {
      cancelled = true;
    };
  }, [activeId, reloadTick, pullEnded]);

  if (!active) {
    return (
      <p className="text-[12px] text-neutral-600 dark:text-neutral-400">
        None of your providers can manage models. Ollama can: add it in the Providers section to pull and delete models
        here.
      </p>
    );
  }

  const current = listing?.providerId === active.id ? listing : null;

  return (
    <div className="flex flex-col gap-4">
      {managers.length > 1 && (
        <Field id={providerField} label="Provider">
          <select
            id={providerField}
            value={active.id}
            onChange={(e) => setChosen(e.target.value)}
            className={inputClass}
          >
            {managers.map((p) => (
              <option key={p.id} value={p.id}>
                {p.name}
              </option>
            ))}
          </select>
        </Field>
      )}
      <PullPanel provider={active} providers={providers} pull={pull} />
      <InstalledModels
        key={active.id}
        provider={active}
        listing={current}
        onReload={() => setReloadTick((t) => t + 1)}
        onChanged={onChanged}
      />
    </div>
  );
}

function PullPanel({
  provider,
  providers,
  pull,
}: {
  provider: ProviderEntry;
  providers: ProviderEntry[];
  pull: ReturnType<typeof usePull>;
}) {
  const [name, setName] = useState("");
  const nameId = useId();
  const hintId = useId();
  const state = pull.state;
  const running = state?.phase === "running";
  const here = state !== null && state.providerId === provider.id;
  const otherName = state && !here ? (providers.find((p) => p.id === state.providerId)?.name ?? state.providerId) : "";
  const problem = validateModelName(name);
  const showProblem = name.trim() !== "" && problem !== null;
  const input = useRef<HTMLInputElement>(null);
  const cancelButton = useRef<HTMLButtonElement>(null);
  const dismissButton = useRef<HTMLButtonElement>(null);
  // Set when this panel started the download: only then focus moves to "Cancel download".
  const focusCancel = useRef(false);
  const wasRunning = useRef(running);

  // The name is cleared when its download completed (not on start: a failed or cancelled
  // download keeps it, ready for a retry). Adjusting state during render avoids an extra pass.
  const [clearedFor, setClearedFor] = useState<string | null>(null);
  if (state && here && state.phase === "completed" && state.requestId !== clearedFor) {
    setClearedFor(state.requestId);
    if (name.trim() === state.model) setName("");
  }

  useEffect(() => {
    if (running && focusCancel.current) {
      focusCancel.current = false;
      cancelButton.current?.focus();
    }
  }, [running]);

  // When the download ends while the focused "Cancel download" disappears, focus must not fall to <body>.
  useEffect(() => {
    if (wasRunning.current && !running) {
      const active = document.activeElement;
      if (active === null || active === document.body) (dismissButton.current ?? input.current)?.focus();
    }
    wasRunning.current = running;
  }, [running]);

  const submit = () => {
    if (running || problem !== null) return;
    focusCancel.current = true;
    pull.start(provider.id, name.trim());
  };

  const percent = state && here ? pullPercent(state.progress) : null;
  const totals = state && here ? pullTotals(state.progress) : null;

  return (
    <section aria-label="Get a model" className="flex flex-col gap-2">
      <h2 className="text-[12px] font-semibold">Get a model</h2>
      <form
        className="flex flex-col gap-2"
        onSubmit={(e) => {
          e.preventDefault();
          submit();
        }}
      >
        <Field id={nameId} label="Model name">
          <input
            id={nameId}
            ref={input}
            type="text"
            value={name}
            spellCheck={false}
            autoComplete="off"
            placeholder="name or name:tag"
            readOnly={running}
            aria-disabled={running || undefined}
            aria-describedby={hintId}
            aria-invalid={showProblem}
            onChange={(e) => {
              if (!running) setName(e.target.value);
            }}
            onKeyDown={(e) => {
              // The Enter that confirms an IME candidate must not submit the form.
              if (e.key === "Enter" && isImeKey(e.nativeEvent)) e.preventDefault();
            }}
            className={`${inputClass} selectable aria-disabled:opacity-50`}
          />
        </Field>
        <p id={hintId} className="text-[11px] text-neutral-600 dark:text-neutral-400">
          Downloads the model with {provider.name}, which fetches it from its own model library over the network.
          {showProblem && <span className="block text-rose-700 dark:text-rose-300">{problem}</span>}
        </p>
        <div>
          <button type="submit" disabled={running || name.trim() === "" || problem !== null} className={primaryButton}>
            Download
          </button>
        </div>
      </form>

      {state && !here && (
        <div className="flex flex-col gap-1.5 rounded-lg border border-black/10 p-2 dark:border-white/15">
          <p role="status" className="selectable text-[12px] break-words">
            {describeOtherPull(state.phase, state.model, otherName)}
          </p>
          {!running && (
            <div>
              <button type="button" onClick={pull.dismiss} className={secondaryButton}>
                Dismiss
              </button>
            </div>
          )}
        </div>
      )}
      {state && here && (
        <div className="flex flex-col gap-1.5 rounded-lg border border-black/10 p-2 dark:border-white/15">
          <p className="selectable text-[12px] font-medium break-all">{state.model}</p>
          {running && (
            <>
              <div
                role="progressbar"
                aria-label={`Downloading ${state.model}`}
                aria-valuemin={0}
                aria-valuemax={100}
                aria-valuenow={percent ?? undefined}
                aria-valuetext={percent === null ? state.progress.status : `${percent} percent`}
                className="h-1.5 w-full overflow-hidden rounded-full bg-black/10 dark:bg-white/15"
              >
                <div
                  className={`h-full rounded-full bg-accent transition-[width] ${percent === null ? "w-1/3 animate-pulse" : ""}`}
                  style={percent === null ? undefined : { width: `${percent}%` }}
                />
              </div>
              <p className="selectable text-[11px] break-words text-neutral-600 dark:text-neutral-400">
                {state.progress.status}
                {percent !== null && ` · ${percent}%`}
                {totals && ` · ${formatBytes(totals.completed) ?? ""} / ${formatBytes(totals.total) ?? ""}`}
              </p>
              <div>
                <button ref={cancelButton} type="button" onClick={pull.cancel} className={secondaryButton}>
                  Cancel download
                </button>
              </div>
            </>
          )}
          {state.phase === "completed" && (
            <p className="text-[12px] text-emerald-700 dark:text-emerald-300">Downloaded {state.model}.</p>
          )}
          {state.phase === "cancelled" && <p className="text-[12px]">Download cancelled.</p>}
          {state.phase === "failed" && (
            <p role="alert" className="selectable text-[12px] break-words text-rose-700 dark:text-rose-300">
              {state.error ?? "The download failed."}
            </p>
          )}
          {!running && (
            <div>
              <button
                ref={dismissButton}
                type="button"
                onClick={() => {
                  pull.dismiss();
                  input.current?.focus();
                }}
                className={secondaryButton}
              >
                Dismiss
              </button>
            </div>
          )}
          {/* Announced politely; changes only when the status changes or progress passes a 10 % step. */}
          <div role="status" aria-live="polite" className="sr-only">
            {running
              ? pullAnnouncement(state.progress)
              : state.phase === "completed"
                ? `Downloaded ${state.model}`
                : state.phase === "cancelled"
                  ? "Download cancelled"
                  : `Download failed. ${state.error ?? ""}`}
          </div>
        </div>
      )}
    </section>
  );
}

function InstalledModels(props: {
  provider: ProviderEntry;
  listing: Listing | null;
  onReload: () => void;
  onChanged: () => Promise<void>;
}) {
  const { provider, listing } = props;
  const [details, setDetails] = useState<DetailsState | null>(null);
  const [confirming, setConfirming] = useState<string | null>(null);
  const [deleting, setDeleting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const cancelDelete = useRef<HTMLButtonElement>(null);
  const deleteButtons = useRef(new Map<string, HTMLButtonElement>());
  const detailButtons = useRef(new Map<string, HTMLButtonElement>());
  const refreshButton = useRef<HTMLButtonElement>(null);
  // After a delete, focus goes to this model's Details button (or "Refresh list" when none is left)
  // once the list without the deleted model has been read.
  const focusAfter = useRef<{ removed: string; next: string | null } | null>(null);

  useEffect(() => {
    if (confirming !== null) cancelDelete.current?.focus();
  }, [confirming]);

  useEffect(() => {
    const target = focusAfter.current;
    if (!target || !listing) return;
    if (listing.models?.some((m) => m.id === target.removed)) return; // still the old list
    focusAfter.current = null;
    (target.next ? detailButtons.current.get(target.next) : null)?.focus();
    if (!target.next || !detailButtons.current.has(target.next)) refreshButton.current?.focus();
  }, [listing]);

  const toggleDetails = (modelId: string) => {
    if (details?.modelId === modelId) {
      setDetails(null);
      return;
    }
    setDetails({ modelId, status: "loading" });
    api
      .modelDetails(provider.id, modelId)
      .then((d) => setDetails((cur) => (cur?.modelId === modelId ? { modelId, status: "ready", details: d } : cur)))
      .catch((err: unknown) =>
        setDetails((cur) => (cur?.modelId === modelId ? { modelId, status: "error", message: errorMessage(err) } : cur)),
      );
  };

  const closeConfirm = (modelId: string) => {
    setConfirming(null);
    deleteButtons.current.get(modelId)?.focus();
  };

  const remove = (modelId: string) => {
    setDeleting(true);
    setError(null);
    setNotice(null);
    api
      .deleteModel(provider.id, modelId)
      .then(async () => {
        focusAfter.current = {
          removed: modelId,
          next: neighborAfterRemoval(listing?.models?.map((m) => m.id) ?? [], modelId),
        };
        setConfirming(null);
        setDetails((cur) => (cur?.modelId === modelId ? null : cur));
        setNotice(`Deleted ${modelId}.`);
        props.onReload();
        await props.onChanged();
      })
      .catch((err: unknown) => setError(errorMessage(err)))
      .finally(() => setDeleting(false));
  };

  return (
    <section aria-label="Installed models" className="flex flex-col gap-2">
      <div className="flex items-center gap-2">
        <h2 className="flex-1 text-[12px] font-semibold">Installed models</h2>
        <button ref={refreshButton} type="button" onClick={props.onReload} className={secondaryButton}>
          Refresh list
        </button>
      </div>
      {listing === null && (
        <p role="status" className="text-[12px] text-neutral-600 dark:text-neutral-400">
          Loading models…
        </p>
      )}
      {listing?.error && (
        <p role="alert" className="selectable text-[12px] break-words text-rose-700 dark:text-rose-300">
          Could not list the models of {provider.name}: {listing.error}
        </p>
      )}
      {listing?.models?.length === 0 && (
        <p className="text-[12px] text-neutral-600 dark:text-neutral-400">No models installed yet.</p>
      )}
      {listing?.models && listing.models.length > 0 && (
        <ul aria-label={`Models of ${provider.name}`} className="flex flex-col gap-2">
          {listing.models.map((m) => {
            const open = details?.modelId === m.id;
            const traits = [m.parameterSize, m.quantization].filter(Boolean).join(" · ");
            return (
              <li
                key={m.id}
                aria-label={m.displayName}
                onKeyDown={(e) => {
                  if (e.key === "Escape" && !e.defaultPrevented && !isImeKey(e.nativeEvent) && (confirming === m.id || open)) {
                    e.preventDefault(); // close the confirmation or details first; a second Esc leaves Settings
                    if (confirming === m.id) closeConfirm(m.id);
                    else setDetails(null);
                  }
                }}
                className="flex flex-col gap-2 rounded-xl border border-black/10 p-3 dark:border-white/15"
              >
                <div className="flex items-center gap-2">
                  <span className="selectable min-w-0 flex-1 truncate text-[13px] font-medium" title={m.id}>
                    {m.displayName}
                  </span>
                  {m.sizeBytes !== null && (
                    <span className="shrink-0 text-[11px] text-neutral-600 dark:text-neutral-400">
                      {formatBytes(m.sizeBytes)}
                    </span>
                  )}
                </div>
                {traits && <p className="text-[11px] text-neutral-600 dark:text-neutral-400">{traits}</p>}
                <CapabilityBadges capabilities={m.capabilities} />
                {open && <DetailsView state={details} />}
                {open && details.status === "ready" && <ModelPlanView providerId={provider.id} modelId={m.id} />}
                {confirming === m.id ? (
                  <div role="alertdialog" aria-label={`Delete ${m.displayName}`} className="flex flex-col gap-2 text-[12px]">
                    <p>
                      Delete {m.displayName}
                      {m.sizeBytes !== null ? ` (${formatBytes(m.sizeBytes) ?? ""})` : ""} from {provider.name}? You would
                      need to download it again to use it.
                    </p>
                    <div className="flex justify-end gap-2">
                      <button
                        ref={cancelDelete}
                        type="button"
                        aria-disabled={deleting || undefined}
                        onClick={() => {
                          if (!deleting) closeConfirm(m.id);
                        }}
                        className={`${secondaryButton} aria-disabled:opacity-40`}
                      >
                        Cancel
                      </button>
                      <button
                        type="button"
                        aria-disabled={deleting || undefined}
                        onClick={() => {
                          if (!deleting) remove(m.id);
                        }}
                        className={`${dangerButton} aria-disabled:opacity-40`}
                      >
                        {deleting ? "Deleting…" : "Delete"}
                      </button>
                    </div>
                  </div>
                ) : (
                  <div className="flex flex-wrap gap-2">
                    <button
                      ref={(el) => {
                        if (el) detailButtons.current.set(m.id, el);
                        else detailButtons.current.delete(m.id);
                      }}
                      type="button"
                      aria-expanded={open}
                      aria-label={`${open ? "Hide" : "Show"} details of ${m.displayName}`}
                      onClick={() => toggleDetails(m.id)}
                      className={secondaryButton}
                    >
                      {open ? "Hide details" : "Details"}
                    </button>
                    <button
                      ref={(el) => {
                        if (el) deleteButtons.current.set(m.id, el);
                        else deleteButtons.current.delete(m.id);
                      }}
                      type="button"
                      disabled={deleting}
                      aria-label={`Delete ${m.displayName}`}
                      onClick={() => {
                        setError(null);
                        setNotice(null);
                        setConfirming(m.id);
                      }}
                      className={secondaryButton}
                    >
                      Delete
                    </button>
                  </div>
                )}
              </li>
            );
          })}
        </ul>
      )}
      <div aria-live="polite" className="empty:hidden">
        {notice && <p className="text-[12px] text-emerald-700 dark:text-emerald-300">{notice}</p>}
      </div>
      {error && (
        <p role="alert" className="selectable text-[12px] break-words text-rose-700 dark:text-rose-300">
          {error}
        </p>
      )}
    </section>
  );
}

function DetailsView({ state }: { state: DetailsState | null }) {
  if (!state) return null;
  if (state.status === "loading") {
    return (
      <p role="status" className="text-[12px] text-neutral-600 dark:text-neutral-400">
        Loading details…
      </p>
    );
  }
  if (state.status === "error") {
    return (
      <p role="alert" className="selectable text-[12px] break-words text-rose-700 dark:text-rose-300">
        {state.message}
      </p>
    );
  }
  const d = state.details;
  const rows: [string, string | null][] = [
    ["Family", d.family],
    ["Families", d.families.length > 0 ? d.families.join(", ") : null],
    ["Parameters", d.parameterSize],
    ["Quantization", d.quantization],
    ["Format", d.format],
    ["Size", formatBytes(d.sizeBytes)],
    ["Modified", formatTimestamp(d.modifiedAt)],
  ];
  return (
    <div className="flex flex-col gap-2">
      <dl className="selectable grid grid-cols-[auto_1fr] gap-x-2 gap-y-0.5 text-[11px] text-neutral-600 dark:text-neutral-400">
        {rows.map(([label, value]) =>
          value ? (
            <div key={label} className="contents">
              <dt>{label}</dt>
              <dd className="break-words">{value}</dd>
            </div>
          ) : null,
        )}
      </dl>
      <CapabilityBadges capabilities={d.capabilities} />
      {d.license && (
        <details className="text-[11px]">
          <summary className="cursor-pointer focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none">
            Licence
          </summary>
          <pre className="selectable mt-1 max-h-40 overflow-y-auto font-sans break-words whitespace-pre-wrap text-neutral-600 dark:text-neutral-400">
            {d.license}
          </pre>
        </details>
      )}
    </div>
  );
}
