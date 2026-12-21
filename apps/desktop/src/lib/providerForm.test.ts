import { describe, expect, it } from "vitest";
import {
  buildAddRequest,
  buildUpdateRequest,
  consentText,
  insecureTransportMessage,
  isInsecureHttp,
  editDefaults,
  updateEditForm,
  validateEditForm,
  endpointHost,
  formDefaults,
  INSECURE_KEY_MESSAGE,
  isLoopbackHost,
  keyOverInsecureHttp,
  updateForm,
  needsConsent,
  validateAddForm,
} from "./providerForm";
import type { ProviderPreset } from "./types";
import { catalogs } from "../i18n/catalog";

const t = catalogs.en.providers;

const openai: ProviderPreset = {
  preset: "openai",
  name: "OpenAI",
  kind: "remote",
  defaultBaseUrl: "https://api.openai.com/v1",
  requiresApiKey: true,
};
const lmStudio: ProviderPreset = {
  preset: "lmStudio",
  name: "LM Studio",
  kind: "local",
  defaultBaseUrl: "http://127.0.0.1:1234/v1",
  requiresApiKey: false,
};
const custom: ProviderPreset = {
  preset: "custom",
  name: "Custom endpoint",
  kind: "local",
  defaultBaseUrl: null,
  requiresApiKey: false,
};

describe("formDefaults", () => {
  it("prefills the default base URL and starts without key or consent", () => {
    expect(formDefaults(openai)).toEqual({
      name: "",
      baseUrl: "https://api.openai.com/v1",
      apiKey: "",
      consent: false,
    });
  });
  it("leaves the URL empty for custom", () => expect(formDefaults(custom).baseUrl).toBe(""));
});

describe("isLoopbackHost", () => {
  it.each(["localhost", "LOCALHOST", "127.0.0.1", "127.1.2.3", "::1", "[::1]"])("%s is loopback", (h) =>
    expect(isLoopbackHost(h)).toBe(true),
  );
  it.each(["localhost.evil.com", "192.168.1.5", "example.com", "127.0.0.1.example.com", "10.0.0.1"])(
    "%s is not loopback",
    (h) => expect(isLoopbackHost(h)).toBe(false),
  );
});

describe("needsConsent", () => {
  it("is required for every hosted preset", () => expect(needsConsent(openai, openai.defaultBaseUrl ?? "")).toBe(true));
  it("is not required for a local preset on this machine", () =>
    expect(needsConsent(lmStudio, "http://127.0.0.1:1234/v1")).toBe(false));
  it("is required when a local preset or custom endpoint points elsewhere", () => {
    expect(needsConsent(lmStudio, "http://192.168.1.20:1234/v1")).toBe(true);
    expect(needsConsent(custom, "https://llm.example.com/v1")).toBe(true);
  });
  it("is not required for a custom loopback endpoint", () =>
    expect(needsConsent(custom, "http://localhost:9000/v1")).toBe(false));
  it("is required while a custom URL is empty or invalid", () => {
    expect(needsConsent(custom, "")).toBe(true);
    expect(needsConsent(custom, "not a url")).toBe(true);
  });
});

describe("consentText", () => {
  it("names the host", () => {
    expect(consentText("api.openai.com", false, t)).toBe(
      "Messages you send with this provider are sent to api.openai.com. Sky never switches to it automatically.",
    );
  });
  it("has a fallback without a host", () => expect(consentText(null, false, t)).toContain("the address you entered"));
  it("mentions that the current chat is cleared only when asked", () => {
    expect(consentText("h", false, t)).not.toContain("cleared");
    expect(consentText("h", true, t)).toContain("the current chat is cleared");
  });
  it("is worded in the catalogue's language", () => {
    expect(consentText(null, true, catalogs.de.providers)).toContain("die eingegebene Adresse");
    expect(insecureTransportMessage(null)).toBe(insecureTransportMessage(null, t)); // English by default
  });
});

describe("endpointHost", () => {
  it("returns host and port", () => expect(endpointHost("https://api.openai.com/v1")).toBe("api.openai.com"));
  it("returns null for non-http URLs", () => {
    expect(endpointHost("ftp://x")).toBeNull();
    expect(endpointHost("nope")).toBeNull();
  });
});

describe("validateAddForm consent gating", () => {
  const form = { ...formDefaults(openai), apiKey: "sk-test" };
  it("blocks Add until the consent box is ticked for a remote preset", () => {
    const v = validateAddForm(openai, form, t);
    expect(v).toMatchObject({ errors: [], consentRequired: true, canSubmit: false });
    expect(validateAddForm(openai, { ...form, consent: true }, t).canSubmit).toBe(true);
  });
  it("does not need consent for a local preset", () => {
    expect(validateAddForm(lmStudio, formDefaults(lmStudio), t)).toMatchObject({
      consentRequired: false,
      canSubmit: true,
    });
  });
  it("a ticked box never overrides invalid input", () => {
    const v = validateAddForm(openai, { ...form, consent: true, apiKey: "  " }, t);
    expect(v.canSubmit).toBe(false);
    expect(v.errors).toContain("An API key is required.");
  });
  it("requires a URL for custom and rejects non-http URLs and embedded credentials", () => {
    expect(validateAddForm(custom, formDefaults(custom), t)).toMatchObject({ canSubmit: false });
    expect(validateAddForm(custom, { ...formDefaults(custom), baseUrl: "ftp://x", consent: true }, t).canSubmit).toBe(false);
    const withCreds = validateAddForm(custom, { ...formDefaults(custom), baseUrl: "http://u:p@localhost:1/v1" }, t);
    expect(withCreds.canSubmit).toBe(false);
  });
  it("accepts a custom loopback endpoint without consent and without a key", () => {
    expect(validateAddForm(custom, { ...formDefaults(custom), baseUrl: "http://localhost:9000/v1" }, t).canSubmit).toBe(true);
  });
});

describe("buildAddRequest", () => {
  it("sends only what differs from the defaults", () => {
    expect(buildAddRequest(openai, { ...formDefaults(openai), apiKey: " sk-test " })).toEqual({
      preset: "openai",
      apiKey: "sk-test",
      confirmRemote: false,
    });
  });
  it("includes name and a changed URL", () => {
    expect(
      buildAddRequest(lmStudio, { name: " Desk ", baseUrl: "http://127.0.0.1:4321/v1 ", apiKey: "", consent: false }),
    ).toEqual({ preset: "lmStudio", name: "Desk", baseUrl: "http://127.0.0.1:4321/v1", confirmRemote: false });
  });
  it("always sends the URL for custom", () => {
    expect(buildAddRequest(custom, { ...formDefaults(custom), baseUrl: "http://localhost:9000/v1" }).baseUrl).toBe(
      "http://localhost:9000/v1",
    );
  });
});

describe("confirmRemote", () => {
  it("is false until the user consents, then true", () => {
    const form = { ...formDefaults(openai), apiKey: "sk" };
    expect(buildAddRequest(openai, form).confirmRemote).toBe(false);
    expect(buildAddRequest(openai, { ...form, consent: true }).confirmRemote).toBe(true);
  });
});

describe("updateForm", () => {
  const consented = { ...formDefaults(custom), baseUrl: "https://a.example/v1", consent: true };
  it("resets consent when the base URL changes", () => {
    expect(updateForm(consented, { baseUrl: "https://b.example/v1" }).consent).toBe(false);
  });
  it("keeps consent for other fields and for an unchanged URL", () => {
    expect(updateForm(consented, { name: "x" }).consent).toBe(true);
    expect(updateForm(consented, { baseUrl: "https://a.example/v1" }).consent).toBe(true);
  });
  it("lets the checkbox itself be changed together with nothing else", () => {
    expect(updateForm({ ...consented, consent: false }, { consent: true }).consent).toBe(true);
  });
});

describe("API key over http", () => {
  it("is flagged for plain http to another machine", () => {
    expect(keyOverInsecureHttp("http://192.168.1.5:8080/v1", "sk")).toBe(true);
    expect(keyOverInsecureHttp("http://example.com/v1", "sk")).toBe(true);
  });
  it("is fine for https, loopback http, or no key", () => {
    expect(keyOverInsecureHttp("https://example.com/v1", "sk")).toBe(false);
    expect(keyOverInsecureHttp("http://localhost:1234/v1", "sk")).toBe(false);
    expect(keyOverInsecureHttp("http://127.0.0.1:1234/v1", "sk")).toBe(false);
    expect(keyOverInsecureHttp("http://[::1]:1234/v1", "sk")).toBe(false);
    expect(keyOverInsecureHttp("http://example.com/v1", "  ")).toBe(false);
  });
  it("blocks the form with a clear message", () => {
    const form = { name: "", baseUrl: "http://nas.lan/v1", apiKey: "sk", consent: true };
    const result = validateAddForm(custom, form, t);
    expect(result.errors).toContain(INSECURE_KEY_MESSAGE);
    expect(result.canSubmit).toBe(false);
    expect(validateAddForm(custom, { ...form, apiKey: "" }, t).canSubmit).toBe(true);
  });
});

describe("editing a provider", () => {
  const ollama = { id: "ollama", name: "Ollama", endpoint: "http://127.0.0.1:11434", hasApiKey: false };
  const hosted = { id: "openai", name: "OpenAI", endpoint: "https://api.openai.com/v1", hasApiKey: true };

  it("starts from the current values with no consent", () => {
    expect(editDefaults(ollama)).toEqual({ name: "Ollama", baseUrl: "http://127.0.0.1:11434", consent: false });
  });

  it("cannot be submitted unchanged", () => {
    const v = validateEditForm(ollama, "local", editDefaults(ollama), t);
    expect(v.canSubmit).toBe(false);
    expect(v.errors).toEqual([]);
  });

  it("treats a trailing slash or case as the same endpoint", () => {
    const v = validateEditForm(ollama, "local", { ...editDefaults(ollama), baseUrl: "HTTP://127.0.0.1:11434/" }, t);
    expect(v.urlChanged).toBe(false);
    expect(v.canSubmit).toBe(false);
  });

  it("allows a rename without consent, even for a hosted provider", () => {
    const form = { ...editDefaults(hosted), name: "Work key" };
    const v = validateEditForm(hosted, "remote", form, t);
    expect(v).toMatchObject({ consentRequired: false, canSubmit: true, nameChanged: true });
    expect(buildUpdateRequest(hosted, form)).toEqual({ providerId: "openai", name: "Work key", confirmRemote: false });
  });

  it("allows another loopback endpoint of a local provider without consent", () => {
    const form = { ...editDefaults(ollama), baseUrl: "http://localhost:11500" };
    const v = validateEditForm(ollama, "local", form, t);
    expect(v.consentRequired).toBe(false);
    expect(v.canSubmit).toBe(true);
    expect(buildUpdateRequest(ollama, form)).toEqual({
      providerId: "ollama",
      baseUrl: "http://localhost:11500",
      confirmRemote: false,
    });
  });

  it("requires consent when a local provider is pointed at another machine", () => {
    const form = { ...editDefaults(ollama), baseUrl: "http://192.168.1.20:11434" };
    const v = validateEditForm(ollama, "local", form, t);
    expect(v.consentRequired).toBe(true);
    expect(v.canSubmit).toBe(false);
    const ok = updateEditForm(form, { consent: true });
    expect(validateEditForm(ollama, "local", ok, t).canSubmit).toBe(true);
    expect(buildUpdateRequest(ollama, ok)).toEqual({
      providerId: "ollama",
      baseUrl: "http://192.168.1.20:11434",
      confirmRemote: true,
    });
  });

  it("requires consent again for a hosted provider whose URL changes", () => {
    const form = { ...editDefaults(hosted), baseUrl: "https://proxy.example.com/v1" };
    expect(validateEditForm(hosted, "remote", form, t).consentRequired).toBe(true);
  });

  it("resets consent when the URL changes", () => {
    const moved = updateEditForm(editDefaults(ollama), { baseUrl: "http://10.0.0.5:11434" });
    const ticked = updateEditForm(moved, { consent: true });
    expect(ticked.consent).toBe(true);
    expect(updateEditForm(ticked, { baseUrl: "http://10.0.0.6:11434" }).consent).toBe(false);
    expect(updateEditForm(ticked, { name: "Other" }).consent).toBe(true);
  });

  it("reports invalid input", () => {
    const empty = validateEditForm(ollama, "local", { name: " ", baseUrl: "", consent: false }, t);
    expect(empty.errors).toEqual(["Name must not be empty.", "Base URL must not be empty."]);
    expect(empty.canSubmit).toBe(false);
    expect(validateEditForm(ollama, "local", { ...editDefaults(ollama), baseUrl: "ftp://x" }, t).errors).toEqual([
      "Base URL must start with http:// or https://.",
    ]);
    expect(
      validateEditForm(ollama, "local", { ...editDefaults(ollama), baseUrl: "http://u:p@127.0.0.1:1" }, t).errors,
    ).toEqual(["Do not put credentials in the URL; use the API key field."]);
  });

  it("refuses to send a stored key over plain http to another machine", () => {
    const form = { ...editDefaults(hosted), baseUrl: "http://example.com/v1", consent: true };
    expect(validateEditForm(hosted, "remote", form, t).errors).toContain(INSECURE_KEY_MESSAGE);
    expect(validateEditForm(ollama, "local", { ...editDefaults(ollama), baseUrl: "http://10.0.0.5:1" }, t).errors).toEqual([]);
  });
});

describe("plain http warning", () => {
  it("is true for http to another machine only", () => {
    expect(isInsecureHttp("http://192.168.1.20:11434")).toBe(true);
    expect(isInsecureHttp("http://example.com/v1")).toBe(true);
    expect(isInsecureHttp("https://example.com/v1")).toBe(false);
    expect(isInsecureHttp("http://localhost:11434")).toBe(false);
    expect(isInsecureHttp("http://127.0.0.1:8080")).toBe(false);
    expect(isInsecureHttp("http://[::1]:8080")).toBe(false);
    expect(isInsecureHttp("not a url")).toBe(false);
    expect(isInsecureHttp("")).toBe(false);
  });
  it("names the host in the message", () => {
    expect(insecureTransportMessage("10.0.0.5:8080", t)).toBe(
      "Not encrypted: traffic to 10.0.0.5:8080 is sent over plain HTTP",
    );
    expect(insecureTransportMessage(null, t)).toContain("this address");
  });
});
