import type { IpcErrorCode } from "./appError";
import type { ProviderError, ProviderErrorCode } from "./types";

/** Leading words for codes whose backend message alone would not say what went wrong. */
const CODE_PREFIX: Partial<Record<IpcErrorCode, string>> = {
  invalidSetting: "That setting is not valid",
  settingFailed: "The setting could not be applied",
  unsupported: "Not supported by this provider",
  ioError: "The file could not be saved",
  notFound: "Not found",
  storeReadOnly: "Chats cannot be saved right now",
};

const CODE_FALLBACK: Partial<Record<IpcErrorCode, string>> = {
  invalidSetting: "That setting is not valid. The previous value was kept.",
  settingFailed: "The setting could not be applied. The previous value was kept.",
  unsupported: "This provider does not support model management.",
  ioError: "The file could not be saved.",
  notFound: "That chat no longer exists.",
  storeReadOnly: "Chats cannot be saved right now: the chat store is read-only.",
};

/** Turns anything thrown by an IPC call into a message for the user. */
export function formatError(err: unknown): string {
  if (typeof err === "string") return err;
  if (err && typeof err === "object" && "message" in err) {
    const { message, code, retryAfterMs } = err as Partial<Record<keyof ProviderError, unknown>>;
    if (typeof message === "string") {
      const known = typeof code === "string" ? (code as IpcErrorCode) : undefined;
      const prefix = known ? CODE_PREFIX[known] : undefined;
      if (prefix) {
        const text = message.trim();
        return text === "" ? (CODE_FALLBACK[known as IpcErrorCode] ?? prefix) : `${prefix}: ${text}`;
      }
      if (
        code === "rateLimited" &&
        typeof retryAfterMs === "number" &&
        retryAfterMs > 0 &&
        !/retry/i.test(message)
      ) {
        return `${message} Retry in ${Math.ceil(retryAfterMs / 1000)} s.`;
      }
      return message;
    }
  }
  return "Unexpected error";
}

/**
 * The stable provider error code of a thrown IPC error, if it carries one. App-only codes
 * (`notFound`, `storeReadOnly`) are reported by `ipcErrorCode`.
 */
export function errorCode(err: unknown): ProviderErrorCode | undefined {
  if (err && typeof err === "object" && "code" in err) {
    const { code } = err;
    if (typeof code === "string") return code as ProviderErrorCode;
  }
  return undefined;
}

/** The code of a thrown IPC error, provider or app code alike. */
export function ipcErrorCode(err: unknown): IpcErrorCode | undefined {
  if (err && typeof err === "object" && "code" in err) {
    const { code } = err;
    if (typeof code === "string") return code as IpcErrorCode;
  }
  return undefined;
}
