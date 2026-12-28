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
  recipient: null,
  change: null,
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

  it("does not speak of windows when a connected server's tool asks", () => {
    const html = render({
      ...base,
      capability: "app.control",
      scope: "app:integration:mcp.files/read_file",
      source: "tool:mcp_files_read_file",
      summary: 'Files wants to run its tool "read_file".',
    });
    expect(html).toContain("Use a connected tool");
    expect(html).toContain("Tool “read_file” of the server “files”");
    expect(html).toContain("Files wants to run its tool");
    expect(html).not.toContain("windows");
  });

  it("names a tool, its question and who receives the content", () => {
    const html = render({
      ...base,
      capability: "file.read",
      scope: "path:/home/u/notes",
      source: "tool:list_folder",
      summary: "List the names of the files in this folder.",
      choices: ["allowOnce", "deny", "denyAlways"],
      recipient: "OpenAI (api.openai.com)",
    });
    expect(html).toContain("Permission request from List a folder");
    expect(html).toContain("The model wants to see the names of the files in this folder.");
    expect(html).toContain("is sent to OpenAI (api.openai.com)");
    expect(html).not.toContain("every file and folder inside");
  });

  it("asks to read when a write tool has no change to show", () => {
    const edit = { ...base, source: "tool:edit_file", scope: "path:/home/u/p/a.txt" };
    expect(render({ ...edit, capability: "file.read" })).toContain("wants to read the text of this file");
    const change = { kind: "modify", added: 1, removed: 0, hunks: [], truncated: false, lineEndings: false } as const;
    expect(render({ ...edit, capability: "file.write", change: { ...change, hunks: [] } })).toContain(
      "wants to change this file in the task folder",
    );
  });

  it("says that a remembered folder covers what is inside", () => {
    const html = render({ ...base, capability: "file.read", scope: "path:/home/u", source: "tool:list_folder" });
    expect(html).toContain("every file and folder inside");
    expect(html).not.toContain("is sent to");
  });

  it("shows the question of an unknown tool as the backend wrote it", () => {
    const html = render({ ...base, source: "tool:other", summary: "Do something else." });
    expect(html).toContain("Permission request from other");
    expect(html).toContain("Do something else.");
  });

  it("mentions queued questions", () => {
    expect(render(base, 2)).toContain("2 more waiting");
  });
});
