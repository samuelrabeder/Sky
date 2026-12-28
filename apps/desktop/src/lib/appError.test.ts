import { describe, expect, it } from "vitest";
import { APP_ERROR_CODES, isAppError, isAppErrorCode } from "./appError";
import { formatError } from "./errors";

describe("AppError", () => {
  it("lists the backend codes", () => {
    expect(APP_ERROR_CODES).toEqual([
      "invalidRequest",
      "invalidSetting",
      "settingFailed",
      "ioError",
      "notFound",
      "storeReadOnly",
      "serverFailed",
    ]);
  });

  it("recognises its own codes only", () => {
    for (const code of APP_ERROR_CODES) expect(isAppErrorCode(code)).toBe(true);
    for (const code of ["rateLimited", "unreachable", "", 3, null, undefined]) {
      expect(isAppErrorCode(code)).toBe(false);
    }
  });

  it("recognises the wire shape", () => {
    expect(isAppError({ code: "ioError", message: "file error: disk full" })).toBe(true);
    expect(isAppError({ code: "ioError" })).toBe(false);
    expect(isAppError({ code: "auth", message: "no" })).toBe(false);
    expect(isAppError("ioError")).toBe(false);
    expect(isAppError(null)).toBe(false);
  });

  it("is formatted like the provider errors it replaced", () => {
    expect(formatError({ code: "ioError", message: "file error: disk full" })).toBe(
      "The file could not be saved: file error: disk full",
    );
    expect(formatError({ code: "invalidRequest", message: "invalid request: a file dialog is already open" })).toBe(
      "invalid request: a file dialog is already open",
    );
  });

  it("explains the conversation store codes", () => {
    expect(isAppError({ code: "storeReadOnly", message: "attempt to write a readonly database" })).toBe(true);
    expect(formatError({ code: "storeReadOnly", message: "attempt to write a readonly database" })).toBe(
      "Chats cannot be saved right now: attempt to write a readonly database",
    );
    expect(formatError({ code: "storeReadOnly", message: "" })).toBe(
      "Chats cannot be saved right now: the chat store is read-only.",
    );
    expect(formatError({ code: "notFound", message: "conversation abc" })).toBe("Not found: conversation abc");
    expect(formatError({ code: "notFound", message: " " })).toBe("That chat no longer exists.");
  });
});
