import { useEffect, useId, useState } from "react";
import { api, errorMessage, isTauri } from "../lib/api";
import { onSkyEvent } from "../lib/events";
import {
  describeFit,
  describeNotice,
  formatBytesBinary,
  formatMib,
  parseBudget,
  parseIdleMinutes,
  PROFILES,
  ramPressure,
  usageRows,
  withProfile,
} from "../lib/resources";
import type {
  AppSettings,
  ModelPlan,
  Pressure,
  ResourceSnapshot,
  ResourceStatus,
  SettingsPatch,
} from "../lib/types";
import {
  Field,
  inputClass,
  primaryButton,
  secondaryButton,
} from "./AddProviderForm";

interface Props {
  settings: AppSettings | null;
  settingsError: string | null;
  onSave: (patch: SettingsPatch) => Promise<AppSettings>;
}

/** Payloads of `resources.*` events (`ResourceEvent` in `sky-resources`). */
type ResourceEventPayload =
  | ({ type: "snapshot" } & ResourceSnapshot)
  | { type: "warning"; pressure: Pressure; message: string }
  | { type: "unloaded"; reporter: string; component: string; reason: string }
  | {
      type: "unloadFailed";
      reporter: string;
      component: string;
      error: string;
    };

const muted = "text-[11px] text-neutral-600 dark:text-neutral-400";

/** ADR 0021: memory profile, custom budgets, current usage and the detected hardware. */
export function ResourcesSection({ settings, settingsError, onSave }: Props) {
  const [status, setStatus] = useState<ResourceStatus | null>(null);
  const [statusError, setStatusError] = useState<string | null>(null);
  const [warning, setWarning] = useState<string | null>(null);
  const [lastUnload, setLastUnload] = useState<string | null>(null);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const profileName = useId();

  // The status after every settings change: budgets follow the profile.
  const resources = settings?.resources;
  useEffect(() => {
    let cancelled = false;
    api
      .resourceStatus()
      .then((s) => {
        if (!cancelled) {
          setStatus(s);
          setStatusError(null);
        }
      })
      .catch((err: unknown) => {
        if (!cancelled) setStatusError(errorMessage(err));
      });
    return () => {
      cancelled = true;
    };
  }, [resources]);

  useEffect(() => {
    if (!isTauri()) return;
    return onSkyEvent<ResourceEventPayload>("resources", ({ payload }) => {
      switch (payload.type) {
        case "snapshot": {
          const snapshot: ResourceSnapshot = {
            byCategory: payload.byCategory,
            total: payload.total,
            components: payload.components,
            system: payload.system,
          };
          setStatus((s) => (s ? { ...s, snapshot } : s));
          // A warning stays only while memory is still short.
          if ((ramPressure(snapshot.system) ?? "normal") === "normal") setWarning(null);
          break;
        }
        case "warning":
          setWarning(payload.message);
          break;
        case "unloaded":
          setLastUnload(`Unloaded ${payload.component} (${payload.reason}).`);
          break;
        case "unloadFailed":
          setLastUnload(
            `Could not unload ${payload.component}: ${payload.error}`,
          );
          break;
      }
    });
  }, []);

  if (!settings) {
    return (
      <p
        role="alert"
        className="selectable text-[12px] break-words text-rose-700 dark:text-rose-300"
      >
        Settings are not available{settingsError ? `: ${settingsError}` : "."}
      </p>
    );
  }
  const current = settings.resources;

  const save = async (patch: SettingsPatch) => {
    setPending(true);
    setError(null);
    try {
      await onSave(patch);
    } catch (err: unknown) {
      setError(errorMessage(err));
    } finally {
      setPending(false);
    }
  };

  const snapshot = status?.snapshot ?? null;
  const pressure = snapshot ? ramPressure(snapshot.system) : null;

  return (
    <div className="flex flex-col gap-4">
      <fieldset className="flex flex-col gap-1.5" aria-busy={pending}>
        <legend className="mb-1 text-[12px] font-semibold">
          Resource profile
        </legend>
        {PROFILES.map((p) => (
          <label
            key={p.value}
            className="flex cursor-pointer items-start gap-1.5 text-[12px]"
          >
            <input
              type="radio"
              name={profileName}
              value={p.value}
              checked={current.profile === p.value}
              aria-disabled={pending || undefined}
              onChange={() => {
                if (!pending)
                  void save({ resources: withProfile(current, p.value) });
              }}
              className="mt-0.5 size-3 accent-accent"
            />
            <span>
              {p.label}
              <span className={`block ${muted}`}>{p.hint}</span>
            </span>
          </label>
        ))}
        <p className={muted}>
          These are guidelines, not hard caps: Sky shortens the context or
          unloads idle models to stay inside them and tells you when it does.
        </p>
      </fieldset>

      {current.profile === "custom" && (
        <CustomBudgets
          key={JSON.stringify(current)}
          settings={settings}
          pending={pending}
          onSave={save}
        />
      )}

      {error && (
        <p
          role="alert"
          className="selectable text-[12px] break-words text-rose-700 dark:text-rose-300"
        >
          {error}
        </p>
      )}

      <section aria-label="Active limits" className="flex flex-col gap-1">
        <h3 className="text-[12px] font-semibold">Active limits</h3>
        {status ? (
          <dl className="selectable grid grid-cols-[auto_1fr] gap-x-2 gap-y-0.5 text-[11px] text-neutral-600 dark:text-neutral-400">
            <dt>RAM budget</dt>
            <dd>
              {formatMib(status.limits.ramBudgetMib)}
              {status.limits.ramAssumed
                ? " (installed RAM unknown, 8 GiB assumed)"
                : ""}
            </dd>
            <dt>GPU budget</dt>
            <dd>
              {status.limits.vramBudgetMib > 0
                ? formatMib(status.limits.vramBudgetMib)
                : "No usable GPU"}
            </dd>
            <dt>Models loaded at once</dt>
            <dd>{status.limits.maxLoadedModels}</dd>
            <dt>Longest context</dt>
            <dd>{status.limits.contextCap.toLocaleString("en")} tokens</dd>
            <dt>Unload when idle</dt>
            <dd>
              {status.limits.idleUnloadSecs === null
                ? "Never (only when memory is needed)"
                : `After ${Math.round(status.limits.idleUnloadSecs / 60)} min`}
            </dd>
          </dl>
        ) : (
          <p className={muted} role={statusError ? "alert" : "status"}>
            {statusError ?? "Reading the limits…"}
          </p>
        )}
      </section>

      <section aria-label="Memory use" className="flex flex-col gap-1">
        <h3 className="text-[12px] font-semibold">Memory use</h3>
        {warning && (
          <p
            role="alert"
            className="text-[12px] text-amber-800 dark:text-amber-300"
          >
            {warning}
          </p>
        )}
        {snapshot ? (
          <>
            <table className="selectable w-full text-left text-[11px] text-neutral-600 dark:text-neutral-400">
              <caption className="sr-only">Memory use by part of Sky</caption>
              <thead>
                <tr>
                  <th className="font-medium">Part</th>
                  <th className="text-right font-medium">RAM</th>
                  <th className="text-right font-medium">GPU</th>
                </tr>
              </thead>
              <tbody>
                {usageRows(snapshot).map((r) => (
                  <tr key={r.category}>
                    <td>{r.label}</td>
                    <td className="text-right tabular-nums">
                      {formatBytesBinary(r.ramBytes)}
                    </td>
                    <td className="text-right tabular-nums">
                      {r.vramBytes > 0 ? formatBytesBinary(r.vramBytes) : "–"}
                    </td>
                  </tr>
                ))}
                <tr className="font-medium text-neutral-900 dark:text-neutral-100">
                  <td>Total</td>
                  <td className="text-right tabular-nums">
                    {formatBytesBinary(snapshot.total.ramBytes)}
                  </td>
                  <td className="text-right tabular-nums">
                    {snapshot.total.vramBytes > 0
                      ? formatBytesBinary(snapshot.total.vramBytes)
                      : "–"}
                  </td>
                </tr>
              </tbody>
            </table>
            {snapshot.system.ramAvailable !== null && (
              <p className={muted}>
                System: {formatBytesBinary(snapshot.system.ramAvailable)} of{" "}
                {formatBytesBinary(snapshot.system.ramTotal)} RAM free
                {pressure && pressure !== "normal"
                  ? ` (${pressure === "critical" ? "very low" : "low"})`
                  : ""}
                .
              </p>
            )}
            {snapshot.components.some((c) => c.category === "inference") && (
              <ul
                aria-label="Loaded models"
                className={`flex flex-col gap-0.5 ${muted}`}
              >
                {snapshot.components
                  .filter((c) => c.category === "inference")
                  .map((c) => (
                    <li key={`${c.reporter}/${c.id}`}>
                      {c.id}:{" "}
                      {formatBytesBinary(c.usage.ramBytes + c.usage.vramBytes)}
                      {c.inUse ? " (answering)" : ""}
                      {c.unloadable ? "" : " (loaded by another program)"}
                    </li>
                  ))}
              </ul>
            )}
            <p role="status" className={muted}>
              {lastUnload}
            </p>
          </>
        ) : (
          <p className={muted} role="status">
            Measuring…
          </p>
        )}
      </section>

      <section aria-label="Hardware" className="flex flex-col gap-1">
        <h3 className="text-[12px] font-semibold">Hardware</h3>
        {status?.hardware ? (
          <dl className="selectable grid grid-cols-[auto_1fr] gap-x-2 gap-y-0.5 text-[11px] text-neutral-600 dark:text-neutral-400">
            <dt>System</dt>
            <dd>
              {status.hardware.os} ({status.hardware.arch})
            </dd>
            <dt>CPU</dt>
            <dd className="break-words">
              {status.hardware.cpuModel || "Unknown"},{" "}
              {status.hardware.logicalCores} threads
            </dd>
            <dt>RAM</dt>
            <dd>
              {status.hardware.ramTotalMib > 0
                ? formatMib(status.hardware.ramTotalMib)
                : "Unknown"}
            </dd>
            <dt>GPU</dt>
            <dd className="break-words">
              {status.hardware.gpus.length === 0
                ? "None detected"
                : status.hardware.gpus
                    .map(
                      (g) =>
                        `${g.name}${g.vramTotalMib !== null ? `, ${formatMib(g.vramTotalMib)}` : ""}${g.unifiedMemory ? " (shared memory)" : ""}`,
                    )
                    .join("; ")}
            </dd>
          </dl>
        ) : (
          <p className={muted} role="status">
            Detecting…
          </p>
        )}
      </section>
    </div>
  );
}

function CustomBudgets({
  settings,
  pending,
  onSave,
}: {
  settings: AppSettings;
  pending: boolean;
  onSave: (patch: SettingsPatch) => Promise<void>;
}) {
  const r = settings.resources;
  const [ram, setRam] = useState(r.ramBudgetMib?.toString() ?? "");
  const [vram, setVram] = useState(r.vramBudgetMib?.toString() ?? "");
  const [idle, setIdle] = useState(
    r.idleUnloadSecs === null ? "" : String(Math.round(r.idleUnloadSecs / 60)),
  );
  const [problem, setProblem] = useState<string | null>(null);
  const id = useId();

  const submit = () => {
    const ramV = parseBudget(ram, "RAM budget");
    const vramV = parseBudget(vram, "GPU budget");
    const idleV = parseIdleMinutes(idle);
    for (const v of [ramV, vramV, idleV]) {
      if ("error" in v) {
        setProblem(v.error);
        return;
      }
    }
    setProblem(null);
    if ("value" in ramV && "value" in vramV && "value" in idleV) {
      void onSave({
        resources: {
          profile: "custom",
          ramBudgetMib: ramV.value,
          vramBudgetMib: vramV.value,
          idleUnloadSecs: idleV.value,
        },
      });
    }
  };

  return (
    <form
      onSubmit={(e) => {
        e.preventDefault();
        submit();
      }}
      className="flex flex-col gap-2"
      aria-label="Custom budgets"
    >
      <Field id={`${id}-ram`} label="RAM budget (MiB)">
        <input
          id={`${id}-ram`}
          inputMode="numeric"
          className={inputClass}
          value={ram}
          placeholder="As in Balanced"
          onChange={(e) => setRam(e.target.value)}
        />
      </Field>
      <Field id={`${id}-vram`} label="GPU budget (MiB)">
        <input
          id={`${id}-vram`}
          inputMode="numeric"
          className={inputClass}
          value={vram}
          placeholder="As in Balanced"
          onChange={(e) => setVram(e.target.value)}
        />
      </Field>
      <Field
        id={`${id}-idle`}
        label="Unload idle models after (minutes, 0 = never)"
      >
        <input
          id={`${id}-idle`}
          inputMode="numeric"
          className={inputClass}
          value={idle}
          placeholder="10"
          onChange={(e) => setIdle(e.target.value)}
        />
      </Field>
      {problem && (
        <p
          role="alert"
          className="text-[12px] text-rose-700 dark:text-rose-300"
        >
          {problem}
        </p>
      )}
      <div className="flex justify-end">
        <button type="submit" className={primaryButton} disabled={pending}>
          Save budgets
        </button>
      </div>
    </form>
  );
}

/** How a local model would run under the active profile; shown in a model's details. */
export function ModelPlanView({
  providerId,
  modelId,
}: {
  providerId: string;
  modelId: string;
}) {
  const [plan, setPlan] = useState<ModelPlan | null | undefined>(undefined);
  const [error, setError] = useState<string | null>(null);
  const [unloading, setUnloading] = useState(false);
  const [unloadResult, setUnloadResult] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    api
      .modelPlan(providerId, modelId)
      .then((p) => {
        if (!cancelled) setPlan(p);
      })
      .catch((err: unknown) => {
        if (!cancelled) setError(errorMessage(err));
      });
    return () => {
      cancelled = true;
    };
  }, [providerId, modelId]);

  if (error) return <p className={muted}>No resource plan: {error}</p>;
  if (plan === undefined) return null;
  if (plan === null) return null;

  const unload = () => {
    setUnloading(true);
    api
      .unloadModel(providerId, modelId)
      .then(() =>
        setUnloadResult("Released from memory; it loads again on next use."),
      )
      .catch((err: unknown) => setUnloadResult(errorMessage(err)))
      .finally(() => setUnloading(false));
  };

  return (
    <div className="flex flex-col gap-1 text-[11px]" role="group" aria-label="Resource plan">
      <p className="font-medium">
        {describeFit(plan)} Context {plan.context.toLocaleString("en")} tokens,
        about {formatMib(plan.estimatedMib)}
        {plan.heuristic ? " (estimated from the size)" : ""}.
      </p>
      {plan.notices.length > 0 && (
        <ul className={`flex list-disc flex-col gap-0.5 pl-4 ${muted}`}>
          {plan.notices.map((n, i) => (
            <li key={i}>{describeNotice(n)}</li>
          ))}
        </ul>
      )}
      <div className="flex items-center gap-2">
        <button
          type="button"
          className={secondaryButton}
          disabled={unloading}
          onClick={unload}
        >
          Unload from memory
        </button>
        <span role="status" className={muted}>
          {unloadResult}
        </span>
      </div>
    </div>
  );
}
