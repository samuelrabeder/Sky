import { describe, expect, it } from "vitest";
import { errorCode, formatError } from "./errors";

describe("formatError", () => {
  it("passes strings through", () => expect(formatError("boom")).toBe("boom"));
  it("uses the message of a provider error", () => {
    expect(formatError({ code: "auth", message: "bad key" })).toBe("bad key");
  });
  it("adds the retry delay for rate limits", () => {
    expect(formatError({ code: "rateLimited", message: "slow down", retryAfterMs: 1500 })).toBe(
      "slow down Retry in 2 s.",
    );
  });
  it("does not repeat a retry hint the message already carries", () => {
    const message = "rate limited, retry after 3 s";
    expect(formatError({ code: "rateLimited", message, retryAfterMs: 3000 })).toBe(message);
  });
  it("ignores a missing or zero delay", () => {
    expect(formatError({ code: "rateLimited", message: "slow down" })).toBe("slow down");
    expect(formatError({ code: "rateLimited", message: "slow down", retryAfterMs: 0 })).toBe("slow down");
  });
  it("explains the settings error codes", () => {
    expect(formatError({ code: "invalidSetting", message: "shortcut is already taken" })).toBe(
      "That setting is not valid: shortcut is already taken",
    );
    expect(formatError({ code: "settingFailed", message: "autostart: access denied" })).toBe(
      "The setting could not be applied: autostart: access denied",
    );
    expect(formatError({ code: "unsupported", message: "no model manager" })).toBe(
      "Not supported by this provider: no model manager",
    );
  });
  it("has a clear text when a settings error carries no message", () => {
    expect(formatError({ code: "invalidSetting", message: " " })).toBe(
      "That setting is not valid. The previous value was kept.",
    );
    expect(formatError({ code: "unsupported", message: "" })).toBe(
      "This provider does not support model management.",
    );
  });
  it("explains a failed file save (ioError)", () => {
    expect(formatError({ code: "ioError", message: "could not save the file: permission denied" })).toBe(
      "The file could not be saved: could not save the file: permission denied",
    );
    expect(formatError({ code: "ioError", message: "" })).toBe("The file could not be saved.");
  });
  it("falls back for unknown shapes", () => {
    expect(formatError(null)).toBe("Unexpected error");
    expect(formatError({ code: 1 })).toBe("Unexpected error");
  });
});

describe("errorCode", () => {
  it("reads the code of a provider error", () => {
    expect(errorCode({ code: "contextLength", message: "too long" })).toBe("contextLength");
  });
  it("is undefined for strings, other values and non-string codes", () => {
    expect(errorCode("boom")).toBeUndefined();
    expect(errorCode(null)).toBeUndefined();
    expect(errorCode({ message: "x" })).toBeUndefined();
    expect(errorCode({ code: 7 })).toBeUndefined();
  });
});
