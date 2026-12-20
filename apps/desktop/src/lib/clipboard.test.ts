import { describe, expect, it } from "vitest";
import { copyButtonName, copyButtonText, copyText, pasteTakesFiles } from "./clipboard";

describe("copyText", () => {
  it("reports success only after the clipboard accepted the text", async () => {
    const written: string[] = [];
    const result = await copyText("hello", { writeText: (t) => (written.push(t), Promise.resolve()) });
    expect(result).toEqual({ ok: true });
    expect(written).toEqual(["hello"]);
  });
  it("reports a rejected write instead of faking success", async () => {
    const result = await copyText("x", { writeText: () => Promise.reject(new Error("denied")) });
    expect(result).toEqual({ ok: false, reason: "denied" });
  });
  it("reports a rejection that carries no message", async () => {
    const result = await copyText("x", { writeText: () => Promise.reject(new Error("")) });
    expect(result).toEqual({ ok: false, reason: "The clipboard refused the text." });
  });
  it("reports a synchronously throwing clipboard", async () => {
    const result = await copyText("x", {
      writeText: () => {
        throw new Error("boom");
      },
    });
    expect(result).toEqual({ ok: false, reason: "boom" });
  });
  it("reports a missing clipboard", async () => {
    expect((await copyText("x", undefined)).ok).toBe(false);
    expect((await copyText("x", {} as never)).ok).toBe(false);
  });
});

describe("copy button name", () => {
  it("always contains the visible text (label in name)", () => {
    for (const state of ["idle", "copied", "failed"] as const) {
      for (const label of ["Copy reply", "Copy ts code", "Copy code"]) {
        expect(copyButtonName(state, label)).toContain(copyButtonText(state));
      }
    }
  });
  it("follows the state and keeps what is copied", () => {
    expect(copyButtonName("idle", "Copy ts code")).toBe("Copy ts code");
    expect(copyButtonName("copied", "Copy ts code")).toBe("Copied: ts code");
    expect(copyButtonName("failed", "Copy reply")).toBe("Copy failed: reply");
  });
});

describe("pasteTakesFiles", () => {
  const paste = (files: number, text: string) => ({ files: { length: files }, getData: (f: string) => (f === "text/plain" ? text : "") });
  it("lets text pastes through, even when a picture of the text comes along", () => {
    expect(pasteTakesFiles(paste(0, "hello"))).toBe(false);
    expect(pasteTakesFiles(paste(1, "hello"))).toBe(false);
  });
  it("takes a paste that has only files", () => {
    expect(pasteTakesFiles(paste(1, ""))).toBe(true);
    expect(pasteTakesFiles(paste(0, ""))).toBe(false);
    expect(pasteTakesFiles(null)).toBe(false);
  });
});
