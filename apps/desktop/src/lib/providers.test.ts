import { describe, expect, it } from "vitest";
import {
  capabilityBadges,
  formatContextWindow,
  groupByKind,
  newlyReachable,
  normalizeEndpoint,
  resolveModelId,
  providerBadge,
  resolveProviderId,
  resolveStartupProviderId,
  conversationMustClear,
  startupDefaultUsable,
  switchAllowed,
  switchNeedsConfirmation,
} from "./providers";
import type { DiscoveredProvider, ModelCapabilities, ModelInfo, ProviderEntry } from "./types";
import { catalogs } from "../i18n/catalog";

const t = catalogs.en.providers;

const entry = (id: string, kind: "local" | "remote", extra: Partial<ProviderEntry> = {}): ProviderEntry => ({
  id,
  name: id,
  kind,
  endpoint: `http://${id}`,
  preset: "custom",
  requiresApiKey: false,
  hasApiKey: false,
  removable: true,
  canManageModels: false,
  endpointLocked: false,
  insecureTransport: false,
  ...extra,
});

const unknownCaps: ModelCapabilities = {
  streaming: true,
  vision: null,
  audioInput: null,
  toolCalling: null,
  structuredOutput: null,
  reasoning: null,
  contextWindow: null,
  maxOutputTokens: null,
};

const model = (id: string, capabilities = unknownCaps): ModelInfo => ({
  id,
  displayName: id,
  sizeBytes: null,
  family: null,
  parameterSize: null,
  quantization: null,
  capabilities,
});

describe("groupByKind", () => {
  it("separates local from cloud and keeps the order", () => {
    const groups = groupByKind([entry("a", "remote"), entry("b", "local"), entry("c", "remote"), entry("d", "local")]);
    expect(groups.local.map((p) => p.id)).toEqual(["b", "d"]);
    expect(groups.remote.map((p) => p.id)).toEqual(["a", "c"]);
  });
  it("handles empty input", () => {
    expect(groupByKind([])).toEqual({ local: [], remote: [] });
  });
});

describe("resolveProviderId", () => {
  const list = [entry("openai", "remote"), entry("lm", "local"), entry("ollama", "local")];
  it("keeps an existing preferred provider, even a remote one", () => {
    expect(resolveProviderId(list, "openai")).toBe("openai");
  });
  it("falls back to ollama, then any local provider, never a remote one", () => {
    expect(resolveProviderId(list, "gone")).toBe("ollama");
    expect(resolveProviderId(list.slice(0, 2), null)).toBe("lm");
    expect(resolveProviderId([entry("openai", "remote")], null)).toBeNull();
  });
  it("returns null without providers", () => expect(resolveProviderId([], "ollama")).toBeNull());
});

describe("resolveStartupProviderId", () => {
  const list = [entry("openai", "remote"), entry("lm", "local"), entry("ollama", "local")];
  it("restores a remembered local provider", () => {
    expect(resolveStartupProviderId(list, "lm")).toBe("lm");
  });
  it("does not restore a remembered remote provider", () => {
    expect(resolveStartupProviderId(list, "openai")).toBe("ollama");
    expect(resolveStartupProviderId([entry("openai", "remote"), entry("lm", "local")], "openai")).toBe("lm");
  });
  it("falls back to ollama when nothing is remembered or it is gone", () => {
    expect(resolveStartupProviderId(list, null)).toBe("ollama");
    expect(resolveStartupProviderId(list, "gone")).toBe("ollama");
  });
  it("selects nothing when no local provider exists", () => {
    expect(resolveStartupProviderId([entry("openai", "remote")], "openai")).toBeNull();
    expect(resolveStartupProviderId([], null)).toBeNull();
  });
  it("does not treat a remote provider named ollama as the built-in one", () => {
    expect(resolveStartupProviderId([entry("ollama", "remote"), entry("lm", "local")], null)).toBe("lm");
  });
});

describe("switchAllowed (V6-8)", () => {
  const ok = { state: "available", version: null } as const;
  const rejected = { state: "unavailable", reason: "the API key was rejected" } as const;
  it("always allows a local provider", () => {
    expect(switchAllowed({ kind: "local" }, null)).toBe(true);
    expect(switchAllowed({ kind: "local" }, rejected)).toBe(true);
  });
  it("allows a remote provider only after a successful status check", () => {
    expect(switchAllowed({ kind: "remote" }, ok)).toBe(true);
    expect(switchAllowed({ kind: "remote" }, rejected)).toBe(false);
    expect(switchAllowed({ kind: "remote" }, null)).toBe(false);
  });
});

describe("switchNeedsConfirmation", () => {
  it("never asks for an empty conversation", () => {
    expect(switchNeedsConfirmation(0, "local", "remote")).toBe(false);
  });
  it("keeps history for local to local", () => {
    expect(switchNeedsConfirmation(2, "local", "local")).toBe(false);
  });
  it("asks before switching to a remote provider, from anywhere", () => {
    expect(switchNeedsConfirmation(2, "local", "remote")).toBe(true);
    expect(switchNeedsConfirmation(2, "remote", "remote")).toBe(true);
    expect(switchNeedsConfirmation(2, undefined, "remote")).toBe(true);
  });
  it("asks when the kind changes, including remote to local", () => {
    expect(switchNeedsConfirmation(2, "remote", "local")).toBe(true);
    expect(switchNeedsConfirmation(2, null, "local")).toBe(true);
  });
});

describe("providerBadge", () => {
  it.each(["openai", "anthropic", "gemini", "openrouter", "deepseek", "mistral"])("calls %s Cloud", (preset) => {
    expect(providerBadge({ kind: "remote", preset, endpoint: "https://api.example.com/v1" }, t)?.label).toBe("Cloud");
  });
  it.each(["ollama", "lmStudio", "custom"])("calls a remote %s Network", (preset) => {
    expect(providerBadge({ kind: "remote", preset, endpoint: "http://192.168.1.5:11434" }, t)?.label).toBe("Network");
  });
  it("shows nothing for local providers", () => {
    expect(providerBadge({ kind: "local", preset: "ollama", endpoint: "http://127.0.0.1:11434" }, t)).toBeNull();
  });
  it("names the host in the title", () => {
    expect(providerBadge({ kind: "remote", preset: "openai", endpoint: "https://api.openai.com/v1" }, t)?.title).toContain(
      "api.openai.com",
    );
    expect(providerBadge({ kind: "remote", preset: "custom", endpoint: "http://nas.lan:8080" }, t)?.title).toContain(
      "nas.lan:8080",
    );
  });
  it("gives the label and title in the catalogue's language, English by default", () => {
    const remote = { kind: "remote" as const, preset: "custom", endpoint: "http://nas.lan:8080" };
    expect(providerBadge(remote, t)).toEqual({ label: "Network", text: "Network", title: "Messages are sent to nas.lan:8080" });
    expect(providerBadge(remote)).toEqual(providerBadge(remote, t));
    expect(providerBadge(remote, catalogs.de.providers)).toEqual({
      label: "Network",
      text: "Netzwerk",
      title: "Nachrichten werden an nas.lan:8080 gesendet",
    });
  });
});

describe("resolveStartupProviderId with a default chat model", () => {
  const list = [entry("ollama", "local"), entry("lm", "local"), entry("openai", "remote")];
  it("prefers the default model's provider over the remembered one", () => {
    expect(resolveStartupProviderId(list, "ollama", { providerId: "lm", modelId: "m" })).toBe("lm");
  });
  it("uses a hosted default provider because the user chose it in Settings", () => {
    expect(resolveStartupProviderId(list, null, { providerId: "openai", modelId: "m" })).toBe("openai");
  });
  it("ignores a default whose provider no longer exists and falls back to the local rule", () => {
    expect(resolveStartupProviderId(list, "lm", { providerId: "gone", modelId: "m" })).toBe("lm");
    expect(resolveStartupProviderId(list, "openai", { providerId: "gone", modelId: "m" })).toBe("ollama");
  });
  it("behaves as before without a default", () => {
    expect(resolveStartupProviderId(list, "openai", null)).toBe("ollama");
  });
});

describe("resolveModelId with a preferred model", () => {
  const models = [model("a"), model("b"), model("c")];
  it("keeps the current model first, then the preferred one, then the remembered one", () => {
    expect(resolveModelId(models, "a", "c", "b")).toBe("a");
    expect(resolveModelId(models, null, "c", "b")).toBe("b");
    expect(resolveModelId(models, "zzz", "c", "b")).toBe("b");
  });
  it("skips a preferred model that is not listed", () => {
    expect(resolveModelId(models, null, "c", "gone")).toBe("c");
    expect(resolveModelId(models, null, null, "gone")).toBe("a");
  });
});

describe("resolveModelId", () => {
  const models = [model("a"), model("b"), model("c")];
  it("keeps the current model, then the remembered one, then the first", () => {
    expect(resolveModelId(models, "b", "c")).toBe("b");
    expect(resolveModelId(models, "zzz", "c")).toBe("c");
    expect(resolveModelId(models, null, null)).toBe("a");
  });
  it("is empty without models", () => expect(resolveModelId([], "a", "b")).toBe(""));
});

describe("formatContextWindow", () => {
  it.each([
    [131072, "128k"],
    [128000, "128k"],
    [8192, "8k"],
    [32768, "32k"],
    [200000, "200k"],
    [1048576, "1M"],
    [1000000, "1M"],
    [2000000, "2M"],
    [512, "512"],
    [999999, "1M"],
  ])("formats %i as %s", (n, text) => expect(formatContextWindow(n)).toBe(text));
  it.each([null, undefined, 0, -5, Number.NaN, Number.POSITIVE_INFINITY])("returns null for %s", (n) =>
    expect(formatContextWindow(n)).toBeNull(),
  );
});

describe("capabilityBadges", () => {
  it("shows nothing for unknown capabilities", () => {
    expect(capabilityBadges(unknownCaps, t)).toEqual([]);
    expect(capabilityBadges(undefined, t)).toEqual([]);
    expect(capabilityBadges(null, t)).toEqual([]);
  });
  it("shows nothing for known-false capabilities", () => {
    expect(capabilityBadges({ ...unknownCaps, vision: false, toolCalling: false, reasoning: false }, t)).toEqual([]);
  });
  it("shows only what is known to be true, with the context window", () => {
    const badges = capabilityBadges({ ...unknownCaps, vision: true, toolCalling: null, reasoning: true, contextWindow: 131072 }, t);
    expect(badges.map((b) => b.key)).toEqual(["vision", "reasoning", "context"]);
    expect(badges.map((b) => b.label)).toEqual(["Vision", "Reasoning", "128k"]);
  });
  it("tolerates a partial capabilities object", () => {
    expect(capabilityBadges({ toolCalling: true }, t).map((b) => b.label)).toEqual(["Tools"]);
  });
  it("titles the context badge with the token count", () => {
    expect(capabilityBadges({ contextWindow: 8192 }, t)).toEqual([
      { key: "context", label: "8k", title: "Context window: 8k tokens" },
    ]);
    expect(capabilityBadges({ contextWindow: 8192 }, catalogs.de.providers)[0]?.title).toBe("Kontextfenster: 8k Tokens");
  });
});

describe("newlyReachable", () => {
  const found: DiscoveredProvider[] = [
    { preset: "ollama", baseUrl: "http://127.0.0.1:11434", reachable: true },
    { preset: "lmStudio", baseUrl: "http://127.0.0.1:1234/v1", reachable: true },
    { preset: "llamaCpp", baseUrl: "http://127.0.0.1:8080/v1", reachable: false },
  ];
  it("offers reachable servers that are not configured", () => {
    const configured = [entry("ollama", "local", { preset: "ollama", endpoint: "http://127.0.0.1:11434/" })];
    expect(newlyReachable(found, configured).map((d) => d.preset)).toEqual(["lmStudio"]);
  });
  it("never offers unreachable servers", () => {
    expect(newlyReachable(found, []).map((d) => d.preset)).toEqual(["ollama", "lmStudio"]);
  });
  it("treats the same preset on another endpoint as not configured", () => {
    const configured = [entry("lm", "local", { preset: "lmStudio", endpoint: "http://10.0.0.5:1234/v1" })];
    expect(newlyReachable(found, configured).map((d) => d.preset)).toContain("lmStudio");
  });
});

describe("normalizeEndpoint", () => {
  it("ignores case and trailing slashes", () => {
    expect(normalizeEndpoint(" HTTP://Host:1/v1// ")).toBe("http://host:1/v1");
  });
});

describe("resolveStartupProviderId with a rejected default", () => {
  const list = [entry("ollama", "local"), entry("cloud", "remote")];
  const ref = { providerId: "cloud", modelId: "gpt" };
  it("uses the default's provider unless it was rejected", () => {
    expect(resolveStartupProviderId(list, null, ref)).toBe("cloud");
    expect(resolveStartupProviderId(list, null, ref, true)).toBe("ollama");
  });
  it("never falls back to a remembered remote provider", () => {
    expect(resolveStartupProviderId(list, "cloud", ref, true)).toBe("ollama");
    expect(resolveStartupProviderId([entry("cloud", "remote")], "cloud", ref, true)).toBeNull();
  });
});

describe("startupDefaultUsable", () => {
  const ref = { providerId: "cloud", modelId: "gpt" };
  const up = { state: "available", version: null } as const;
  it("accepts a hosted default only when available and the model is still listed", () => {
    expect(startupDefaultUsable({ kind: "remote" }, ref, up, [model("gpt")])).toBe(true);
    expect(startupDefaultUsable({ kind: "remote" }, ref, up, [model("other")])).toBe(false);
    expect(startupDefaultUsable({ kind: "remote" }, ref, up, null)).toBe(false);
    expect(startupDefaultUsable({ kind: "remote" }, ref, { state: "unavailable", reason: "x" }, null)).toBe(false);
    expect(startupDefaultUsable({ kind: "remote" }, ref, null, null)).toBe(false);
    expect(startupDefaultUsable(undefined, ref, up, [model("gpt")])).toBe(false);
  });
  it("keeps a local default even when unreachable or missing the model", () => {
    expect(startupDefaultUsable({ kind: "local" }, ref, null, null)).toBe(true);
    expect(startupDefaultUsable({ kind: "local" }, ref, up, [])).toBe(true);
  });
});

describe("conversationMustClear", () => {
  const local = { kind: "local", endpoint: "http://localhost:11434" } as const;
  const remote = { kind: "remote", endpoint: "https://api.example.com/v1" } as const;
  it("clears when a provider with history becomes remote", () => {
    expect(conversationMustClear(2, local, remote)).toBe(true);
  });
  it("does not clear an empty chat or a provider that stays local", () => {
    expect(conversationMustClear(0, local, remote)).toBe(false);
    expect(conversationMustClear(2, local, { ...local, endpoint: "http://127.0.0.1:1" })).toBe(false);
  });
  it("clears when a remote provider moves to another host, not on a rename of the path", () => {
    expect(conversationMustClear(1, remote, { ...remote, endpoint: "https://other.example.com/v1" })).toBe(true);
    expect(conversationMustClear(1, remote, { ...remote, endpoint: "https://api.example.com/v2" })).toBe(false);
  });
  it("never clears when moving to local or when a side is unknown", () => {
    expect(conversationMustClear(1, remote, local)).toBe(false);
    expect(conversationMustClear(1, undefined, remote)).toBe(false);
    expect(conversationMustClear(1, local, undefined)).toBe(false);
  });
});
