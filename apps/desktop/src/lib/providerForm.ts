import type { AddProviderArgs, ProviderEntry, ProviderKind, ProviderPreset, UpdateProviderArgs } from "./types";

/** State of the "Add provider" form. `apiKey` lives only while the form is open. */
export interface AddForm {
  name: string;
  baseUrl: string;
  apiKey: string;
  consent: boolean;
}

/**
 * Applies a field change. Consent is tied to the endpoint it was given for, so it is reset
 * whenever the base URL changes.
 */
export function updateForm(form: AddForm, change: Partial<AddForm>): AddForm {
  const next = { ...form, ...change };
  if (change.baseUrl !== undefined && change.baseUrl !== form.baseUrl) next.consent = false;
  return next;
}

/** Fresh form values for a preset: the base URL is prefilled with the preset's default. */
export function formDefaults(preset: ProviderPreset): AddForm {
  return { name: "", baseUrl: preset.defaultBaseUrl ?? "", apiKey: "", consent: false };
}

/** Parses an http(s) URL; null for anything else. */
export function parseBaseUrl(raw: string): URL | null {
  try {
    const url = new URL(raw.trim());
    return url.protocol === "http:" || url.protocol === "https:" ? url : null;
  } catch {
    return null;
  }
}

export function isLoopbackHost(hostname: string): boolean {
  const host = hostname.toLowerCase().replace(/^\[|\]$/g, "");
  return host === "localhost" || host === "::1" || /^127(\.\d{1,3}){3}$/.test(host);
}

/** Host (with port) messages would be sent to, or null if the URL is not usable. */
export function endpointHost(raw: string): string | null {
  return parseBaseUrl(raw)?.host ?? null;
}

/**
 * Whether adding needs an explicit confirmation: every hosted preset, and any endpoint that is
 * not on this machine (an unparseable custom URL counts as not local).
 */
export function needsConsent(preset: Pick<ProviderPreset, "kind">, baseUrl: string): boolean {
  if (preset.kind === "remote") return true;
  const url = parseBaseUrl(baseUrl);
  return !url || !isLoopbackHost(url.hostname);
}

/** True when the URL is plain http to a host that is not on this machine (traffic is unencrypted). */
export function isInsecureHttp(baseUrl: string): boolean {
  const url = parseBaseUrl(baseUrl);
  return url !== null && url.protocol === "http:" && !isLoopbackHost(url.hostname);
}

/** The warning shown next to a provider whose traffic is not encrypted. */
export function insecureTransportMessage(host: string | null): string {
  return `Not encrypted: traffic to ${host ?? "this address"} is sent over plain HTTP`;
}

/** True when an API key would travel over plain http to another machine. */
export function keyOverInsecureHttp(baseUrl: string, apiKey: string): boolean {
  if (apiKey.trim() === "") return false;
  return isInsecureHttp(baseUrl);
}

export const INSECURE_KEY_MESSAGE = "API keys are only sent over https to other machines.";

export function consentText(host: string | null, clearsChat = false): string {
  const base = `Messages you send with this provider are sent to ${host ?? "the address you entered"}. Sky never switches to it automatically.`;
  // Editing a provider the open chat already uses must not send that history to a new host.
  return clearsChat ? `${base} If you are chatting with it now, the current chat is cleared when you save.` : base;
}

export interface FormValidation {
  /** Field-level problems, shown next to the form. Empty when the form is valid. */
  errors: string[];
  consentRequired: boolean;
  /** Whether the Add button may be enabled (valid input and consent given where required). */
  canSubmit: boolean;
}

export function validateAddForm(preset: ProviderPreset, form: AddForm): FormValidation {
  const errors: string[] = [];
  const url = form.baseUrl.trim();
  if (url === "") {
    errors.push(preset.defaultBaseUrl === null ? "Base URL is required." : "Base URL must not be empty.");
  } else {
    const parsed = parseBaseUrl(url);
    if (!parsed) errors.push("Base URL must start with http:// or https://.");
    else if (parsed.username || parsed.password) {
      errors.push("Do not put credentials in the URL; use the API key field.");
    }
  }
  if (preset.requiresApiKey && form.apiKey.trim() === "") errors.push("An API key is required.");
  if (keyOverInsecureHttp(url, form.apiKey)) errors.push(INSECURE_KEY_MESSAGE);
  const consentRequired = needsConsent(preset, url);
  const valid = errors.length === 0;
  return { errors, consentRequired, canSubmit: valid && (!consentRequired || form.consent) };
}

/** Arguments for `add_provider`. Empty optional fields and an unchanged default URL are omitted. */
export function buildAddRequest(preset: ProviderPreset, form: AddForm): AddProviderArgs {
  // Consent is only ever true after the user ticked the box; the backend refuses remote otherwise.
  const args: AddProviderArgs = { preset: preset.preset, confirmRemote: form.consent };
  const name = form.name.trim();
  if (name) args.name = name;
  const url = form.baseUrl.trim();
  if (url && url !== preset.defaultBaseUrl) args.baseUrl = url;
  const key = form.apiKey.trim();
  if (key) args.apiKey = key;
  return args;
}

/** State of the "Edit provider" form. */
export interface EditForm {
  name: string;
  baseUrl: string;
  consent: boolean;
}

export function editDefaults(provider: Pick<ProviderEntry, "name" | "endpoint">): EditForm {
  return { name: provider.name, baseUrl: provider.endpoint, consent: false };
}

/** Like `updateForm`: consent belongs to one endpoint and is reset when the URL changes. */
export function updateEditForm(form: EditForm, change: Partial<EditForm>): EditForm {
  const next = { ...form, ...change };
  if (change.baseUrl !== undefined && change.baseUrl !== form.baseUrl) next.consent = false;
  return next;
}

function comparableUrl(url: string): string {
  return url.trim().toLowerCase().replace(/\/+$/, "");
}

export function sameEndpoint(a: string, b: string): boolean {
  return comparableUrl(a) === comparableUrl(b);
}

export interface EditValidation extends FormValidation {
  nameChanged: boolean;
  urlChanged: boolean;
}

/**
 * Validates an edit. Consent is needed (as when adding) only when the endpoint changes and the
 * result is not on this machine: the preset is hosted, or the new host is not loopback. Merely
 * renaming never needs it. `presetKind` is the kind of the provider's preset (a local preset
 * pointed at another machine becomes remote).
 */
export function validateEditForm(
  provider: Pick<ProviderEntry, "name" | "endpoint" | "hasApiKey">,
  presetKind: ProviderKind,
  form: EditForm,
): EditValidation {
  const errors: string[] = [];
  const url = form.baseUrl.trim();
  const name = form.name.trim();
  if (name === "") errors.push("Name must not be empty.");
  if (url === "") {
    errors.push("Base URL must not be empty.");
  } else {
    const parsed = parseBaseUrl(url);
    if (!parsed) errors.push("Base URL must start with http:// or https://.");
    else if (parsed.username || parsed.password) {
      errors.push("Do not put credentials in the URL; use the API key field.");
    }
  }
  if (provider.hasApiKey && keyOverInsecureHttp(url, "key")) errors.push(INSECURE_KEY_MESSAGE);
  const nameChanged = name !== provider.name;
  const urlChanged = !sameEndpoint(url, provider.endpoint);
  const consentRequired = urlChanged && needsConsent({ kind: presetKind }, url);
  const changed = nameChanged || urlChanged;
  return {
    errors,
    consentRequired,
    nameChanged,
    urlChanged,
    canSubmit: changed && errors.length === 0 && (!consentRequired || form.consent),
  };
}

/** Arguments for `update_provider`: only fields that changed; consent only after the box was ticked. */
export function buildUpdateRequest(
  provider: Pick<ProviderEntry, "id" | "name" | "endpoint">,
  form: EditForm,
): UpdateProviderArgs {
  const args: UpdateProviderArgs = { providerId: provider.id, confirmRemote: form.consent };
  const name = form.name.trim();
  if (name !== provider.name) args.name = name;
  const url = form.baseUrl.trim();
  if (!sameEndpoint(url, provider.endpoint)) args.baseUrl = url;
  return args;
}
