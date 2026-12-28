import type { ProviderError, ProviderErrorCode } from "./types";

/**
 * Error codes of the non-provider IPC commands (settings, files, conversations, request
 * bookkeeping). Mirror of `AppError::CODES` in `src-tauri/src/error.rs`, in the same order; a Rust
 * test keeps them in sync. The wire format is the provider error's `{ code, message }`, and a
 * command that fails because of a provider passes that `ProviderError` through unchanged. The first
 * four codes were provider error codes before; the codes after them exist only here.
 */
export const APP_ERROR_CODES = [
  "invalidRequest",
  "invalidSetting",
  "settingFailed",
  "ioError",
  // Chapter 07 part 3 (conversation store)
  "notFound",
  "storeReadOnly",
  // Connected tool servers
  "serverFailed",
] as const;

export type AppErrorCode = (typeof APP_ERROR_CODES)[number];

/** Every code an IPC command can reject with. */
export type IpcErrorCode = AppErrorCode | ProviderErrorCode;

export interface AppError {
  code: AppErrorCode;
  message: string;
}

/** Anything an IPC command rejects with. */
export type IpcError = AppError | ProviderError;

const APP_CODES: ReadonlySet<string> = new Set(APP_ERROR_CODES);

export function isAppErrorCode(code: unknown): code is AppErrorCode {
  return typeof code === "string" && APP_CODES.has(code);
}

/** Whether `err` is an `AppError` (a non-provider code with a message). */
export function isAppError(err: unknown): err is AppError {
  if (typeof err !== "object" || err === null) return false;
  const { code, message } = err as Record<string, unknown>;
  return isAppErrorCode(code) && typeof message === "string";
}
