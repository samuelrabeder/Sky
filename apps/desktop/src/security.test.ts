/**
 * Defensive checks over the frontend sources and the Tauri configuration. They fail when a change
 * weakens a security property on which the rest of the design relies (see docs/security/).
 */
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import { describe, expect, it } from "vitest";

const SRC = join(__dirname);
const TAURI = join(__dirname, "..", "src-tauri");

function sourceFiles(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) return sourceFiles(path);
    return /\.(ts|tsx)$/.test(name) && !/\.test\.tsx?$/.test(name) ? [path] : [];
  });
}

const files = sourceFiles(SRC).map((path) => ({
  path: relative(SRC, path),
  text: readFileSync(path, "utf8"),
}));

function offenders(pattern: RegExp, allow: string[] = []): string[] {
  return files.filter((f) => pattern.test(f.text) && !allow.includes(f.path)).map((f) => f.path);
}

describe("frontend sources", () => {
  it("never inject HTML", () => {
    expect(
      offenders(/dangerouslySetInnerHTML|\.innerHTML\s*=|\.outerHTML\s*=|insertAdjacentHTML|document\.write/),
    ).toEqual([]);
  });

  it("never evaluate strings as code", () => {
    expect(offenders(/\beval\s*\(|new Function\s*\(|setTimeout\s*\(\s*["'`]|setInterval\s*\(\s*["'`]/)).toEqual([]);
  });

  it("make no network requests of their own (Rust owns the network)", () => {
    expect(offenders(/\bfetch\s*\(|XMLHttpRequest|new WebSocket|new EventSource|navigator\.sendBeacon/)).toEqual([]);
  });

  it("do not open windows or post messages across origins", () => {
    expect(offenders(/window\.open\s*\(|\.postMessage\s*\(/)).toEqual([]);
  });

  it("keep secrets out of web storage", () => {
    const storage = files.filter((f) => /localStorage|sessionStorage|indexedDB/.test(f.text));
    for (const f of storage) {
      expect(f.text, f.path).not.toMatch(/(api_?key|apiKey|secret|token|password)[^\n]*(local|session)Storage/i);
      expect(f.text, f.path).not.toMatch(/(local|session)Storage[^\n]*(api_?key|apiKey|secret|password)/i);
    }
  });

  it("only use Tauri through invoke/Channel, the window API and listening to app events", () => {
    const imports = files.flatMap((f) =>
      [...f.text.matchAll(/from\s+["'](@tauri-apps\/[^"']+)["']/g)].map((m) => `${f.path}: ${m[1] ?? ""}`),
    );
    // The test harness (harness.html, never part of the production build) replaces IPC with mocks.
    const harnessMocks = "lab/harness/backend.ts: @tauri-apps/api/mocks";
    for (const line of imports.filter((l) => l !== harnessMocks)) {
      expect(line).toMatch(/@tauri-apps\/api\/(core|window|event)$/);
    }
    // The event API is for listening only: the window may not emit.
    for (const f of files) {
      expect(f.text, f.path).not.toMatch(/import\s*{[^}]*\bemit(To)?\b[^}]*}\s*from\s*["']@tauri-apps\/api\/event["']/);
    }
  });
});

describe("UI lab and test harness", () => {
  it("are never imported by the app itself", () => {
    const app = files.filter((f) => !f.path.startsWith("lab/") && !f.path.startsWith("lab\\"));
    expect(app.filter((f) => /from\s+["'][./]*\/?lab\//.test(f.text)).map((f) => f.path)).toEqual([]);
    expect(readFileSync(join(SRC, "..", "index.html"), "utf8")).not.toMatch(/lab\//);
  });
});

describe("Tauri configuration", () => {
  const conf = JSON.parse(readFileSync(join(TAURI, "tauri.conf.json"), "utf8")) as {
    app: {
      security: { csp: string; devCsp?: string };
      withGlobalTauri?: boolean;
    };
    plugins?: Record<string, unknown>;
  };
  const csp = conf.app.security.csp;
  const directives = Object.fromEntries(
    csp
      .split(";")
      .map((d) => d.trim().split(/\s+/))
      .filter((d) => d.length > 0 && d[0] !== "")
      .map(([name, ...values]) => [name, values]),
  ) as Record<string, string[] | undefined>;

  it("has a CSP without remote origins, eval or inline scripts", () => {
    expect(csp).not.toMatch(/unsafe-eval|wasm-unsafe-eval|https?:\/\/(?!ipc\.localhost)|\*|data:\s*;?\s*script/);
    expect(directives["script-src"] ?? directives["default-src"]).not.toContain("'unsafe-inline'");
    expect(directives["default-src"]).toEqual(["'self'"]);
    expect(directives["object-src"]).toEqual(["'none'"]);
    expect(directives["base-uri"]).toEqual(["'none'"]);
    expect(directives["frame-ancestors"]).toEqual(["'none'"]);
    expect(directives["form-action"]).toEqual(["'none'"]);
  });

  it("lets the webview reach only Tauri IPC", () => {
    expect(directives["connect-src"]).toEqual(["ipc:", "http://ipc.localhost"]);
  });

  it("does not expose the Tauri API as a global", () => {
    expect(conf.app.withGlobalTauri ?? false).toBe(false);
  });

  it("has no updater without a signing key and https endpoints", () => {
    const updater = conf.plugins?.updater as { pubkey?: string; endpoints?: string[] } | undefined;
    if (updater) {
      expect(updater.pubkey ?? "").not.toBe("");
      for (const e of updater.endpoints ?? []) expect(e).toMatch(/^https:\/\//);
    }
  });

  it("grants the window only Sky's feature sets, which add only reviewed core permissions", () => {
    const caps = JSON.parse(readFileSync(join(TAURI, "capabilities", "default.json"), "utf8")) as {
      windows: string[];
      permissions: (string | object)[];
      remote?: unknown;
    };
    expect(caps.windows).toEqual(["main"]);
    expect(caps.remote).toBeUndefined();
    const foreign = caps.permissions.filter((p) => typeof p !== "string" || !/^feature-[a-z_]+$/.test(p));
    expect(foreign).toEqual([]);
    // Each feature set holds its own commands plus the permissions its
    // manifest lists; only these may appear there. Adding one needs a review.
    const reviewed = [
      "core:window:allow-hide",
      "core:window:allow-start-dragging",
      "core:event:allow-listen",
      "core:event:allow-unlisten",
    ];
    const featureDir = join(TAURI, "src", "features");
    const extra = readdirSync(featureDir)
      .filter((name) => statSync(join(featureDir, name)).isDirectory())
      .flatMap((name) => {
        const manifest = readFileSync(join(featureDir, name, "manifest.rs"), "utf8");
        const list = /permissions:\s*\[([^\]]*)\]/.exec(manifest)?.[1] ?? "";
        return [...list.matchAll(/"([^"]+)"/g)].map((m) => m[1] ?? "");
      });
    expect(extra.filter((p) => !reviewed.includes(p))).toEqual([]);
  });

  it("grants the Dot window (V6-3) only its state, state events and the way back to the chat", () => {
    const caps = JSON.parse(readFileSync(join(TAURI, "capabilities", "dot.json"), "utf8")) as {
      windows: string[];
      permissions: (string | object)[];
      remote?: unknown;
      webviews?: unknown;
    };
    expect(caps.windows).toEqual(["dot"]);
    expect(caps.remote).toBeUndefined();
    expect(caps.webviews).toBeUndefined();
    // Not dot_set_state: only the chat window decides what the Dot shows.
    expect(caps.permissions).toEqual([
      "allow-dot-state",
      "allow-dot-activate",
      "core:event:allow-listen",
      "core:event:allow-unlisten",
    ]);
  });

  it("ships no other capability files", () => {
    expect(readdirSync(join(TAURI, "capabilities")).sort()).toEqual(["default.json", "dot.json"]);
  });
});
