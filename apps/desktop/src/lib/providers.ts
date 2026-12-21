import type {
  DiscoveredProvider,
  ModelCapabilities,
  ModelInfo,
  ModelRef,
  ProviderEntry,
  ProviderInfo,
  ProviderKind,
  ProviderPreset,
  ProviderStatus,
} from "./types";
import { catalogs, type Catalog } from "../i18n/catalog";
import { endpointHost } from "./providerForm";

export interface ProviderGroups<T extends { kind: "local" | "remote" }> {
  local: T[];
  remote: T[];
}

/** Splits providers or presets into Local and Cloud, keeping the order the backend gave. */
export function groupByKind<T extends { kind: "local" | "remote" }>(items: readonly T[]): ProviderGroups<T> {
  return {
    local: items.filter((p) => p.kind === "local"),
    remote: items.filter((p) => p.kind === "remote"),
  };
}

function localFallback(providers: readonly ProviderInfo[]): string | null {
  const ollama = providers.find((p) => p.id === "ollama");
  if (ollama?.kind === "local") return ollama.id;
  return providers.find((p) => p.kind === "local")?.id ?? null;
}

/**
 * The provider to keep after a refresh: the current one if it still exists (even a remote one the
 * user chose), else Ollama, else the first local provider, else none. The fallback is local-only:
 * Sky never moves to a remote provider by itself. An existing but unreachable provider stays.
 */
export function resolveProviderId(
  providers: readonly ProviderInfo[],
  preferred: string | null,
): string | null {
  if (preferred && providers.some((p) => p.id === preferred)) return preferred;
  return localFallback(providers);
}

/**
 * The provider to select at startup:
 * 1. the provider of the default chat model from Settings, if it still exists (even a remote one:
 *    the user picked it explicitly there) and `skipDefault` is not set;
 * 2. the remembered one, only if it is local (a remembered remote provider is never restored, so
 *    nothing is sent off this machine without a fresh choice);
 * 3. Ollama, else the first local provider, else none.
 */
export function resolveStartupProviderId(
  providers: readonly ProviderInfo[],
  remembered: string | null,
  defaultChatModel: ModelRef | null = null,
  /** True when the default chat model was tried and rejected (see `startupDefaultUsable`). */
  skipDefault = false,
): string | null {
  if (!skipDefault && defaultChatModel && providers.some((p) => p.id === defaultChatModel.providerId)) {
    return defaultChatModel.providerId;
  }
  const found = remembered ? providers.find((p) => p.id === remembered) : undefined;
  if (found?.kind === "local") return found.id;
  return localFallback(providers);
}

/**
 * Whether the default chat model may decide the startup provider once that provider was queried.
 * A local provider always may (an unreachable local server stays selected, so the user sees why).
 * A remote one only if it is available and still lists the saved model: otherwise Sky must not
 * start on a hosted provider the user can no longer be sure about, and falls back to the local-only
 * rule. `models` is null when listing failed or the provider is unavailable.
 */
export function startupDefaultUsable(
  provider: Pick<ProviderInfo, "kind"> | undefined,
  ref: ModelRef,
  status: ProviderStatus | null,
  models: readonly ModelInfo[] | null,
): boolean {
  if (!provider) return false;
  if (provider.kind === "local") return true;
  return status?.state === "available" && models !== null && models.some((m) => m.id === ref.modelId);
}

/**
 * Whether the selection may change to `target` now (V6-8). A local provider always may. A remote
 * one only after it answered a status check with the saved credentials ("available"), so Sky never
 * switches to a hosted provider whose key is missing or rejected. There is no fallback in either
 * direction: when this is false the current provider stays selected.
 */
export function switchAllowed(target: Pick<ProviderInfo, "kind">, status: ProviderStatus | null): boolean {
  if (target.kind === "local") return true;
  return status?.state === "available";
}

/**
 * Whether the conversation must be cleared because the selected provider now sends messages to a
 * different kind of place than the one the earlier turns were produced for: it became remote, or
 * it stayed remote but its host changed. Earlier history is never sent to such a host.
 */
export function conversationMustClear(
  turnCount: number,
  before: Pick<ProviderInfo, "kind" | "endpoint"> | undefined,
  after: Pick<ProviderInfo, "kind" | "endpoint"> | undefined,
): boolean {
  if (turnCount === 0 || !before || !after || after.kind !== "remote") return false;
  if (before.kind !== "remote") return true;
  return (endpointHost(before.endpoint) ?? before.endpoint) !== (endpointHost(after.endpoint) ?? after.endpoint);
}

/**
 * Whether switching providers needs the user's confirmation (and then starts a new chat): earlier
 * messages exist and the target is remote or of a different kind than the current provider.
 * Local to local keeps the history.
 */
export function switchNeedsConfirmation(
  turnCount: number,
  from: ProviderKind | null | undefined,
  to: ProviderKind,
): boolean {
  return turnCount > 0 && (to === "remote" || from !== to);
}

/** Presets whose servers are hosted by a third party. */
const HOSTED_PRESETS: ReadonlySet<string> = new Set([
  "openai",
  "anthropic",
  "gemini",
  "openrouter",
  "deepseek",
  "mistral",
]);

export interface ProviderBadge {
  /** Stable kind, stored with replies; translate it with `t.providers.badge[label]`. */
  label: "Cloud" | "Network";
  /** The label in the language of `t`. */
  text: string;
  /** Tooltip: where messages go. */
  title: string;
}

/**
 * "Cloud" for hosted presets, "Network" for any other remote provider (LAN Ollama, LM Studio,
 * custom), nothing for local ones. The title names the host. Texts are English unless `t` is given.
 */
export function providerBadge(
  provider: Pick<ProviderInfo, "kind" | "endpoint"> & { preset?: string },
  t: Catalog["providers"] = catalogs.en.providers,
): ProviderBadge | null {
  if (provider.kind !== "remote") return null;
  const host = endpointHost(provider.endpoint) ?? provider.endpoint;
  const cloud = provider.preset !== undefined && HOSTED_PRESETS.has(provider.preset);
  const label = cloud ? "Cloud" : "Network";
  return { label, text: t.badge[label], title: t.sentTo(host) };
}

/**
 * Keeps the current model, then the default chat model from Settings (`preferred`, only for the
 * provider it names), then the remembered one, then the first listed; "" if none. A preferred
 * model that no longer exists is skipped.
 */
export function resolveModelId(
  models: readonly ModelInfo[],
  current: string | null,
  remembered: string | null,
  preferred: string | null = null,
): string {
  for (const candidate of [current, preferred, remembered]) {
    if (candidate && models.some((m) => m.id === candidate)) return candidate;
  }
  return models[0]?.id ?? "";
}

/**
 * 131072 -> "128k", 128000 -> "128k", 1048576 -> "1M", 512 -> "512". Round decimal values win
 * over powers of two. Null for unusable values.
 */
export function formatContextWindow(tokens: number | null | undefined): string | null {
  if (tokens === null || tokens === undefined || !Number.isFinite(tokens) || tokens <= 0) return null;
  const n = Math.round(tokens);
  if (n < 1000) return String(n);
  if (n >= 999_500) {
    const millions = n % 1_000_000 !== 0 && n % 1_048_576 === 0 ? n / 1_048_576 : n / 1_000_000;
    return `${trimDecimal(millions)}M`;
  }
  const thousands = n % 1000 !== 0 && n % 1024 === 0 ? n / 1024 : n / 1000;
  return `${trimDecimal(thousands)}k`;
}

function trimDecimal(value: number): string {
  return String(Math.round(value * 10) / 10);
}

export interface CapabilityBadge {
  key: "vision" | "audio" | "tools" | "reasoning" | "context";
  label: string;
  title: string;
}

/**
 * Badges for what a model is known to do. Unknown (`null`) and `false` produce nothing, so a
 * missing badge never claims the model lacks the feature. Missing capabilities (a backend that
 * does not report them yet) are treated as all unknown. Texts are English unless `t` is given.
 */
export function capabilityBadges(
  caps: Partial<ModelCapabilities> | null | undefined,
  t: Catalog["providers"] = catalogs.en.providers,
): CapabilityBadge[] {
  if (!caps) return [];
  const c = t.capability;
  const badges: CapabilityBadge[] = [];
  if (caps.vision === true) badges.push({ key: "vision", label: c.vision, title: c.visionTitle });
  if (caps.audioInput === true) badges.push({ key: "audio", label: c.audio, title: c.audioTitle });
  if (caps.toolCalling === true) badges.push({ key: "tools", label: c.tools, title: c.toolsTitle });
  if (caps.reasoning === true) {
    badges.push({ key: "reasoning", label: c.reasoning, title: c.reasoningTitle });
  }
  const context = formatContextWindow(caps.contextWindow);
  if (context) {
    badges.push({ key: "context", label: context, title: c.contextTitle(context) });
  }
  return badges;
}

/** Lowercased, without trailing slashes, so endpoints compare regardless of formatting. */
export function normalizeEndpoint(url: string): string {
  return url.trim().toLowerCase().replace(/\/+$/, "");
}

/** Reachable local servers that are not configured yet (same preset at the same endpoint). */
export function newlyReachable(
  discovered: readonly DiscoveredProvider[],
  configured: readonly ProviderEntry[],
): DiscoveredProvider[] {
  return discovered.filter(
    (d) =>
      d.reachable &&
      !configured.some(
        (c) => c.preset === d.preset && normalizeEndpoint(c.endpoint) === normalizeEndpoint(d.baseUrl),
      ),
  );
}

export function presetName(presets: readonly ProviderPreset[], preset: string): string {
  return presets.find((p) => p.preset === preset)?.name ?? preset;
}
