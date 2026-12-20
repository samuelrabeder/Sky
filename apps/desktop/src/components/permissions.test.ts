import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { PendingPrompt } from "../lib/permissions";
import { PermissionPrompt } from "./PermissionPrompt";

const base: PendingPrompt = {
  id: 7,
  capability: "input.keyboard",
  scope: "app:editor",
  risk: "high",
  source: "automation",
  tainted: false,
  summary: "Type the greeting into the editor",
  choices: ["allowOnce", "allowSession", "allowAlways", "deny", "denyAlways"],
  pinned: false,
  requestedAtMs: Date.now(),
  timeoutSecs: 60,
};

const render = (prompt: PendingPrompt, queued = 0) =>
  renderToStaticMarkup(
    createElement(PermissionPrompt, {
      prompt,
      queued,
      onAnswer: () => Promise.resolve(),
    }),
  );

describe("PermissionPrompt", () => {
  it("is an alert dialog that names the action, scope and risk", () => {
    const html = render(base);
    expect(html).toContain('role="alertdialog"');
    expect(html).toContain('aria-modal="true"');
    expect(html).toContain("Type");
    expect(html).toContain("App: editor");
    expect(html).toContain("High risk");
    expect(html).toContain("Type the greeting into the editor");
  });

  it("offers the five answers with Deny first", () => {
    const html = render(base);
    const order = ["Deny", "Always deny", "Allow once", "Allow for this session", "Always allow"].map((label) =>
      html.indexOf(`>${label}</button>`),
    );
    expect(order.every((i) => i >= 0)).toBe(true);
    expect([...order].sort((a, b) => a - b)).toEqual(order);
  });

  it("shows only once/deny for critical actions and says why", () => {
    const html = render({
      ...base,
      capability: "shell.execute",
      risk: "critical",
      choices: ["allowOnce", "deny", "denyAlways"],
    });
    expect(html).toContain("Critical");
    expect(html).toContain("confirmed every time");
    expect(html).not.toContain("Always allow");
    expect(html).not.toContain("Allow for this session");
  });

  it("warns when untrusted content influenced the request", () => {
    expect(render(base)).not.toContain("influenced this request");
    expect(render({ ...base, tainted: true })).toContain("influenced this request");
  });

  it("renders hostile summaries as text, never as markup", () => {
    const html = render({
      ...base,
      summary: '<img src=x onerror="alert(1)"><script>x()</script>',
    });
    expect(html).not.toContain("<img");
    expect(html).not.toContain("<script");
    expect(html).toContain("&lt;script&gt;");
  });

  it("mentions queued questions", () => {
    expect(render(base, 2)).toContain("2 more waiting");
  });
});
