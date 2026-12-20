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

export const PROFILES: readonly {
  value: ResourceProfile;
  label: string;
  hint: string;
}[] = [
  {
    value: "eco",
    label: "Eco",
    hint: "One model, short context, unloads after 2 minutes idle.",
  },
  {
    value: "balanced",
    label: "Balanced",
    hint: "Half of the RAM, 16k context, unloads after 10 minutes idle.",
  },
  {
    value: "performance",
    label: "Performance",
    hint: "Most of the machine, up to 64k context, keeps models longer.",
  },
  {
    value: "custom",
    label: "Custom",
    hint: "Your own budgets; everything else as in Balanced.",
  },
];

export const CATEGORY_LABELS: Record<ResourceCategory, string> = {
  backend: "Sky (app)",
  webView: "Window (WebView)",
  inference: "Language models",
  speechToText: "Speech recognition",
  textToSpeech: "Speech output",
  visionOcr: "Vision / OCR",
  embeddings: "Embeddings",
};

const MIB = 1024 * 1024;

/** 512 -> "512 MiB", 12288 -> "12 GiB". Binary units, as budgets are set in MiB. */
export function formatMib(mib: number): string {
  if (!Number.isFinite(mib) || mib < 0) return "–";
  if (mib < 1024) return `${Math.round(mib)} MiB`;
  const gib = mib / 1024;
  return `${gib >= 10 ? gib.toFixed(0) : gib.toFixed(1).replace(/\.0$/, "")} GiB`;
}

export function formatBytesBinary(bytes: number): string {
  return formatMib(bytes / MIB);
}

/** Usage rows for the panel: categories that hold memory, largest first. */
export function usageRows(
  snapshot: ResourceSnapshot,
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
      label: CATEGORY_LABELS[category],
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
 * Parses a budget field. Empty means "as in Balanced" (null). Returns the value or the problem.
 */
export function parseBudget(
  text: string,
  label: string,
): { value: number | null } | { error: string } {
  const t = text.trim();
  if (t === "") return { value: null };
  if (!/^\d+$/.test(t))
    return { error: `${label} must be a whole number of MiB.` };
  const n = Number(t);
  if (n < MIN_BUDGET_MIB || n > MAX_BUDGET_MIB) {
    return {
      error: `${label} must be between ${MIN_BUDGET_MIB} and ${MAX_BUDGET_MIB} MiB.`,
    };
  }
  return { value: n };
}

/** Parses the idle timeout in minutes. Empty: as in Balanced; 0: never unload for idleness. */
export function parseIdleMinutes(
  text: string,
): { value: number | null } | { error: string } {
  const t = text.trim();
  if (t === "") return { value: null };
  if (!/^\d+$/.test(t))
    return { error: "Idle time must be a whole number of minutes." };
  const secs = Number(t) * 60;
  if (secs > MAX_IDLE_UNLOAD_SECS)
    return { error: "Idle time can be at most one week (10080 minutes)." };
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

export function describeFit(plan: ModelPlan): string {
  switch (plan.fit) {
    case "gpu":
      return "Runs fully on the GPU.";
    case "partial":
      return "Runs partly on the GPU and partly on the CPU.";
    case "cpu":
      return "Runs on the CPU.";
    case "tooLarge":
      return "Too large for the current budgets.";
  }
}

export function describeNotice(notice: PlanNotice): string {
  switch (notice.kind) {
    case "contextReduced":
      return `Context limited to ${notice.granted.toLocaleString("en")} of ${notice.requested.toLocaleString("en")} tokens to fit the budget.`;
    case "partialOffload":
      return `About ${notice.gpuPercent}% of the model fits on the GPU; replies are slower.`;
    case "cpuOnly":
      return "No GPU budget is available, so replies come from the CPU and are slower.";
    case "tooLarge":
      return `Needs about ${formatMib(notice.neededMib)}, the budget is ${formatMib(notice.budgetMib)}. Choose a smaller model or a larger profile.`;
    case "kvQuantisationWouldHelp":
      return `With a Q8 KV cache (OLLAMA_KV_CACHE_TYPE=q8_0 on the server) the context could grow to ${notice.contextWithQ8.toLocaleString("en")} tokens.`;
    case "ramUnknown":
      return "Installed RAM is unknown; the plan assumes 8 GiB.";
  }
}
