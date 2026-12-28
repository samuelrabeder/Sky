import { useEffect, useId, useState } from "react";
import { useLang, useT } from "../i18n";
import { api, errorMessage, isTauri } from "../lib/api";
import { onSkyEvent } from "../lib/events";
import {
  componentName,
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

const muted = "text-[11px] text-muted";

/** The last unload reported by a component; worded at render time so it follows the language. */
type UnloadReport =
  | { kind: "unloaded"; component: string; reason: string }
  | { kind: "failed"; component: string; error: string };

/** ADR 0021: memory profile, custom budgets, current usage and the detected hardware. */
export function ResourcesSection({ settings, settingsError, onSave }: Props) {
  const text = useT();
  const t = text.resources;
  const lang = useLang();
  const [status, setStatus] = useState<ResourceStatus | null>(null);
  const [statusError, setStatusError] = useState<string | null>(null);
  const [warning, setWarning] = useState<string | null>(null);
  const [lastUnload, setLastUnload] = useState<UnloadReport | null>(null);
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
          setLastUnload({ kind: "unloaded", component: payload.component, reason: payload.reason });
          break;
        case "unloadFailed":
          setLastUnload({ kind: "failed", component: payload.component, error: payload.error });
          break;
      }
    });
  }, []);

  if (!settings) {
    return (
      <p
        role="alert"
        className="selectable text-[12px] break-words text-danger"
      >
        {text.settings.unavailable(settingsError)}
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
          {t.profile}
        </legend>
        {PROFILES.map((p) => (
          <label
            key={p}
            className="flex cursor-pointer items-start gap-1.5 text-[12px]"
          >
            <input
              type="radio"
              name={profileName}
              value={p}
              checked={current.profile === p}
              aria-disabled={pending || undefined}
              onChange={() => {
                if (!pending)
                  void save({ resources: withProfile(current, p) });
              }}
              className="mt-0.5 size-3 accent-accent"
            />
            <span>
              {t.profiles[p].label}
              <span className={`block ${muted}`}>{t.profiles[p].hint}</span>
            </span>
          </label>
        ))}
        <p className={muted}>{t.profileHint}</p>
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
          className="selectable text-[12px] break-words text-danger"
        >
          {error}
        </p>
      )}

      <section aria-label={t.activeLimits} className="flex flex-col gap-1">
        <h3 className="text-[12px] font-semibold">{t.activeLimits}</h3>
        {status ? (
          <dl className="selectable grid grid-cols-[auto_1fr] gap-x-2 gap-y-0.5 text-[11px] text-muted">
            <dt>{t.ramBudget}</dt>
            <dd>{t.ramBudgetValue(formatMib(status.limits.ramBudgetMib, lang), status.limits.ramAssumed)}</dd>
            <dt>{t.gpuBudget}</dt>
            <dd>
              {status.limits.vramBudgetMib > 0
                ? formatMib(status.limits.vramBudgetMib, lang)
                : t.noGpu}
            </dd>
            <dt>{t.maxLoaded}</dt>
            <dd>{status.limits.maxLoadedModels}</dd>
            <dt>{t.longestContext}</dt>
            <dd>{t.tokens(status.limits.contextCap)}</dd>
            <dt>{t.idleUnload}</dt>
            <dd>
              {status.limits.idleUnloadSecs === null
                ? t.idleNever
                : t.idleAfter(Math.round(status.limits.idleUnloadSecs / 60))}
            </dd>
          </dl>
        ) : (
          <p className={muted} role={statusError ? "alert" : "status"}>
            {statusError ?? t.readingLimits}
          </p>
        )}
      </section>

      <section aria-label={t.memoryUse} className="flex flex-col gap-1">
        <h3 className="text-[12px] font-semibold">{t.memoryUse}</h3>
        {warning && (
          <p
            role="alert"
            className="text-[12px] text-warn"
          >
            {warning}
          </p>
        )}
        {snapshot ? (
          <>
            <table className="selectable w-full text-left text-[11px] text-muted">
              <caption className="sr-only">{t.memoryCaption}</caption>
              <thead>
                <tr>
                  <th className="font-medium">{t.part}</th>
                  <th className="text-right font-medium">{t.ram}</th>
                  <th className="text-right font-medium">{t.gpu}</th>
                </tr>
              </thead>
              <tbody>
                {usageRows(snapshot, t).map((r) => (
                  <tr key={r.category}>
                    <td>{r.label}</td>
                    <td className="text-right tabular-nums">
                      {formatBytesBinary(r.ramBytes, lang)}
                    </td>
                    <td className="text-right tabular-nums">
                      {r.vramBytes > 0 ? formatBytesBinary(r.vramBytes, lang) : "–"}
                    </td>
                  </tr>
                ))}
                <tr className="font-medium text-fg">
                  <td>{t.total}</td>
                  <td className="text-right tabular-nums">
                    {formatBytesBinary(snapshot.total.ramBytes, lang)}
                  </td>
                  <td className="text-right tabular-nums">
                    {snapshot.total.vramBytes > 0
                      ? formatBytesBinary(snapshot.total.vramBytes, lang)
                      : "–"}
                  </td>
                </tr>
              </tbody>
            </table>
            {snapshot.system.ramAvailable !== null && (
              <p className={muted}>
                {t.systemFree(
                  formatBytesBinary(snapshot.system.ramAvailable, lang),
                  formatBytesBinary(snapshot.system.ramTotal, lang),
                  pressure === "critical" ? "veryLow" : pressure === "elevated" ? "low" : null,
                )}
              </p>
            )}
            {snapshot.components.some((c) => c.category === "inference") && (
              <ul
                aria-label={t.loadedModels}
                className={`flex flex-col gap-0.5 ${muted}`}
              >
                {snapshot.components
                  .filter((c) => c.category === "inference")
                  .map((c) => (
                    <li key={`${c.reporter}/${c.id}`}>
                      {t.loadedModel(
                        c.id,
                        formatBytesBinary(c.usage.ramBytes + c.usage.vramBytes, lang),
                        c.inUse,
                        !c.unloadable,
                      )}
                    </li>
                  ))}
              </ul>
            )}
            <p role="status" className={muted}>
              {lastUnload === null
                ? null
                : lastUnload.kind === "unloaded"
                  ? t.unloaded(componentName(lastUnload.component, t), lastUnload.reason)
                  : t.unloadFailed(componentName(lastUnload.component, t), lastUnload.error)}
            </p>
          </>
        ) : (
          <p className={muted} role="status">
            {t.measuring}
          </p>
        )}
      </section>

      <section aria-label={t.hardware} className="flex flex-col gap-1">
        <h3 className="text-[12px] font-semibold">{t.hardware}</h3>
        {status?.hardware ? (
          <dl className="selectable grid grid-cols-[auto_1fr] gap-x-2 gap-y-0.5 text-[11px] text-muted">
            <dt>{t.system}</dt>
            <dd>
              {status.hardware.os} ({status.hardware.arch})
            </dd>
            <dt>{t.cpu}</dt>
            <dd className="break-words">
              {t.cpuValue(status.hardware.cpuModel, status.hardware.logicalCores)}
            </dd>
            <dt>{t.ram}</dt>
            <dd>
              {status.hardware.ramTotalMib > 0
                ? formatMib(status.hardware.ramTotalMib, lang)
                : t.unknown}
            </dd>
            <dt>{t.gpu}</dt>
            <dd className="break-words">
              {status.hardware.gpus.length === 0
                ? t.noGpuDetected
                : status.hardware.gpus
                    .map((g) =>
                      t.gpuValue(g.name, g.vramTotalMib !== null ? formatMib(g.vramTotalMib, lang) : null, g.unifiedMemory),
                    )
                    .join("; ")}
            </dd>
          </dl>
        ) : (
          <p className={muted} role="status">
            {t.detecting}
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
  const t = useT().resources;
  const r = settings.resources;
  const [ram, setRam] = useState(r.ramBudgetMib?.toString() ?? "");
  const [vram, setVram] = useState(r.vramBudgetMib?.toString() ?? "");
  const [idle, setIdle] = useState(
    r.idleUnloadSecs === null ? "" : String(Math.round(r.idleUnloadSecs / 60)),
  );
  const [problem, setProblem] = useState<string | null>(null);
  const id = useId();

  const submit = () => {
    const ramV = parseBudget(ram, t.ramBudget, t);
    const vramV = parseBudget(vram, t.gpuBudget, t);
    const idleV = parseIdleMinutes(idle, t);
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
      aria-label={t.customBudgets}
    >
      <Field id={`${id}-ram`} label={t.ramBudgetMib}>
        <input
          id={`${id}-ram`}
          inputMode="numeric"
          className={inputClass}
          value={ram}
          placeholder={t.asInBalanced}
          onChange={(e) => setRam(e.target.value)}
        />
      </Field>
      <Field id={`${id}-vram`} label={t.gpuBudgetMib}>
        <input
          id={`${id}-vram`}
          inputMode="numeric"
          className={inputClass}
          value={vram}
          placeholder={t.asInBalanced}
          onChange={(e) => setVram(e.target.value)}
        />
      </Field>
      <Field
        id={`${id}-idle`}
        label={t.idleMinutes}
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
          className="text-[12px] text-danger"
        >
          {problem}
        </p>
      )}
      <div className="flex justify-end">
        <button type="submit" className={primaryButton} disabled={pending}>
          {t.saveBudgets}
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
  const t = useT().resources;
  const lang = useLang();
  const [plan, setPlan] = useState<ModelPlan | null | undefined>(undefined);
  const [error, setError] = useState<string | null>(null);
  const [unloading, setUnloading] = useState(false);
  // "released" is worded at render time; any other text is a backend error shown as received.
  const [unloadResult, setUnloadResult] = useState<{ released: true } | { error: string } | null>(null);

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

  if (error) return <p className={muted}>{t.noPlan(error)}</p>;
  if (plan === undefined) return null;
  if (plan === null) return null;

  const unload = () => {
    setUnloading(true);
    api
      .unloadModel(providerId, modelId)
      .then(() => setUnloadResult({ released: true }))
      .catch((err: unknown) => setUnloadResult({ error: errorMessage(err) }))
      .finally(() => setUnloading(false));
  };

  return (
    <div className="flex flex-col gap-1 text-[11px]" role="group" aria-label={t.planLabel}>
      <p className="font-medium">
        {t.planSummary(describeFit(plan, t), plan.context, formatMib(plan.estimatedMib, lang), plan.heuristic)}
      </p>
      {plan.notices.length > 0 && (
        <ul className={`flex list-disc flex-col gap-0.5 pl-4 ${muted}`}>
          {plan.notices.map((n, i) => (
            <li key={i}>{describeNotice(n, t, lang)}</li>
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
          {t.unload}
        </button>
        <span role="status" className={muted}>
          {unloadResult === null ? null : "released" in unloadResult ? t.released : unloadResult.error}
        </span>
      </div>
    </div>
  );
}
