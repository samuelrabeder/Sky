import type { Catalog } from "../i18n/catalog";
import type {
  ModelPlan,
  PlanNotice,
  Pressure,
  ResourceCategory,
  ResourceProfile,
  ResourceSnapshot,
  ResourceSettings,
} from "./types";

/** Bounds of a custom budget in MiB; the backend enforces them too (`sky-store`). */
export const MIN_BUDGET_MIB = 256;
export const MAX_BUDGET_MIB = 4 * 1024 * 1024;
/** Longest idle timeout: one week. */
export const MAX_IDLE_UNLOAD_SECS = 7 * 24 * 60 * 60;

type ResourcesText = Catalog["resources"];

/** The profiles in the order they are offered; names and hints are in `t.resources.profiles`. */
export const PROFILES: readonly ResourceProfile[] = ["eco", "balanced", "performance", "custom"];

const MIB = 1024 * 1024;

/**
 * 512 -> "512 MiB", 12288 -> "12 GiB". Binary units, as budgets are set in MiB. With a `locale`
 * the number uses that language's decimal separator ("1,5 GiB" in German).
 */
export function formatMib(mib: number, locale?: string): string {
  if (!Number.isFinite(mib) || mib < 0) return "–";
  if (mib < 1024) return `${Math.round(mib)} MiB`;
  const gib = mib / 1024;
  const text = gib >= 10 ? gib.toFixed(0) : gib.toFixed(1).replace(/\.0$/, "");
  return `${locale === undefined ? text : Number(text).toLocaleString(locale, { useGrouping: false })} GiB`;
}

export function formatBytesBinary(bytes: number, locale?: string): string {
  return formatMib(bytes / MIB, locale);
}

/** Name of an unloaded component. Models go by their own name, Sky's speech recognition by its label. */
export function componentName(component: string, t: ResourcesText): string {
  return component === "speech" ? t.categories.speechToText : component;
}

/** Usage rows for the panel: categories that hold memory, largest first. */
export function usageRows(
  snapshot: ResourceSnapshot,
  t: ResourcesText,
): {
  category: ResourceCategory;
  label: string;
  ramBytes: number;
  vramBytes: number;
}[] {
  return (
    Object.entries(snapshot.byCategory) as [
      ResourceCategory,
      { ramBytes: number; vramBytes: number },
    ][]
  )
    .filter(([, u]) => u.ramBytes > 0 || u.vramBytes > 0)
    .map(([category, u]) => ({
      category,
      label: t.categories[category],
      ...u,
    }))
    .sort((a, b) => b.ramBytes + b.vramBytes - (a.ramBytes + a.vramBytes));
}

/** RAM pressure as the governor computes it (`SystemMemory::ram_pressure`), or null if unknown. */
export function ramPressure(
  system: ResourceSnapshot["system"],
): Pressure | null {
  const { ramTotal: total, ramAvailable: available } = system;
  if (available === null || total === 0) return null;
  if (available < total / 20 || available < 512 * MIB) return "critical";
  if (available < total / 10 || available < 1536 * MIB) return "elevated";
  return "normal";
}

/**
 * Parses a budget field. Empty means "as in Balanced" (null). Returns the value or the problem;
 * `label` names the field in the problem.
 */
export function parseBudget(
  text: string,
  label: string,
  t: ResourcesText,
): { value: number | null } | { error: string } {
  const value = text.trim();
  if (value === "") return { value: null };
  if (!/^\d+$/.test(value)) return { error: t.budgetNotWhole(label) };
  const n = Number(value);
  if (n < MIN_BUDGET_MIB || n > MAX_BUDGET_MIB) {
    return { error: t.budgetRange(label, MIN_BUDGET_MIB, MAX_BUDGET_MIB) };
  }
  return { value: n };
}

/** Parses the idle timeout in minutes. Empty: as in Balanced; 0: never unload for idleness. */
export function parseIdleMinutes(
  text: string,
  t: ResourcesText,
): { value: number | null } | { error: string } {
  const value = text.trim();
  if (value === "") return { value: null };
  if (!/^\d+$/.test(value)) return { error: t.idleNotWhole };
  const secs = Number(value) * 60;
  if (secs > MAX_IDLE_UNLOAD_SECS) return { error: t.idleTooLong };
  return { value: secs };
}

/** Settings for a profile change: budgets are kept for Custom and cleared otherwise. */
export function withProfile(
  current: ResourceSettings,
  profile: ResourceProfile,
): ResourceSettings {
  return profile === "custom"
    ? { ...current, profile }
    : {
        profile,
        ramBudgetMib: null,
        vramBudgetMib: null,
        idleUnloadSecs: null,
      };
}

export function describeFit(plan: ModelPlan, t: ResourcesText): string {
  return t.fit[plan.fit];
}

/** `locale` formats the sizes in a "too large" notice (see `formatMib`). */
export function describeNotice(notice: PlanNotice, t: ResourcesText, locale?: string): string {
  switch (notice.kind) {
    case "contextReduced":
      return t.notice.contextReduced(notice.granted, notice.requested);
    case "partialOffload":
      return t.notice.partialOffload(notice.gpuPercent);
    case "cpuOnly":
      return t.notice.cpuOnly;
    case "tooLarge":
      return t.notice.tooLarge(formatMib(notice.neededMib, locale), formatMib(notice.budgetMib, locale));
    case "kvQuantisationWouldHelp":
      return t.notice.kvQuantisation(notice.contextWithQ8);
    case "ramUnknown":
      return t.notice.ramUnknown;
  }
}
