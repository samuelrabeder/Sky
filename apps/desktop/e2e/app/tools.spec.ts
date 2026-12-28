import { expect, test, type Page } from "@playwright/test";
import type { FileChange } from "../../src/lib/diff";
import type { PendingPrompt, PromptEvent } from "../../src/lib/permissions";
import type { AppSettings, ToolStep } from "../../src/lib/types";
import {
  callsOf,
  chatCalls,
  composer,
  horizontalOverflow,
  model,
  openReady,
  replies,
  send,
  stream,
  trackPageErrors,
  type ChatStep,
  type Scenario,
} from "./harness";

test.use({ viewport: { width: 420, height: 560 } });

const settings = (enabled: boolean): AppSettings => ({
  theme: "system",
  language: "system",
  hotkey: "CommandOrControl+Shift+Space",
  autostart: false,
  alwaysOnTop: false,
  defaultChatModel: null,
  firstRunCompleted: true,
  systemPrompt: "",
  autoCompress: true,
  tools: { enabled },
  resources: { profile: "balanced", ramBudgetMib: null, vramBudgetMib: null, idleUnloadSecs: null },
  voice: { enabled: false, pttHotkey: "Control+Space", autoSend: false, language: "auto" },
});

function withTools(toolCalling: boolean | null, patch: Partial<Scenario> = {}): Partial<Scenario> {
  const m = model("tool-model");
  return { settings: settings(true), models: { ollama: [{ ...m, capabilities: { ...m.capabilities, toolCalling } }] }, ...patch };
}

const PATH = "/home/user/Documents/a-rather-long-folder-name/notes.txt";
const step = (status: ToolStep["status"], extra: Partial<ToolStep> = {}): ChatStep => ({
  delay: 10,
  event: { type: "toolStep", id: 1, tool: "read_file", target: PATH, status, ...extra },
});
const toggle = (page: Page) => page.getByRole("button", { name: "Tools" });

const question = (patch: Partial<PendingPrompt> = {}): PromptEvent => ({
  type: "prompt",
  prompt: {
    id: 5,
    capability: "file.read",
    scope: `path:${PATH}`,
    risk: "medium",
    source: "tool:read_file",
    tainted: false,
    summary: "Read the text of this file.",
    choices: ["allowOnce", "allowSession", "allowAlways", "deny", "denyAlways"],
    pinned: false,
    recipient: null,
    change: null,
    requestedAtMs: Date.now(),
    timeoutSecs: 60,
    ...patch,
  },
});

async function permission(page: Page, event: PromptEvent): Promise<void> {
  await page.evaluate((e) => {
    window.__skyMock?.permission(e);
  }, event);
}

test("tools are off and hidden unless the setting is on", async ({ page }) => {
  await openReady(page);
  await expect(toggle(page)).toHaveCount(0);
  await send(page, "Hi");
  await expect(replies(page)).toHaveCount(1);
  expect((await chatCalls(page))[0]?.options).toMatchObject({ tools: false, tainted: false });
});

test("a reply shows its steps, and what was read taints the next request", async ({ page }) => {
  const errors = trackPageErrors(page);
  await openReady(page, withTools(true, { chat: [step("waiting"), step("running"), step("done"), ...stream(["It says hello."])] }));
  await expect(toggle(page)).toHaveAttribute("aria-pressed", "true");
  await send(page, "Read my notes");
  const reply = replies(page).last();
  await expect(reply).toContainText("It says hello.");
  const steps = reply.getByRole("list", { name: "Tools used" }).getByRole("listitem");
  await expect(steps).toHaveCount(1);
  await expect(steps.first()).toContainText("Read a file");
  await expect(steps.first()).toContainText(PATH);
  expect(await horizontalOverflow(page)).toEqual([]);

  await send(page, "And now?");
  await expect(replies(page)).toHaveCount(2);
  const calls = await chatCalls(page);
  expect(calls.map((c) => c.options)).toMatchObject([
    { tools: true, tainted: false },
    { tools: true, tainted: true },
  ]);
  // Neither the steps nor their results are sent by the window.
  expect(JSON.stringify(calls[1]?.request)).not.toContain(PATH);
  expect(errors).toEqual([]);
});

test("the switch turns tools off for the chat; an unsure model starts with them off", async ({ page }) => {
  await openReady(page, withTools(null));
  await expect(toggle(page)).toHaveAttribute("aria-pressed", "false");
  await toggle(page).click();
  await expect(toggle(page)).toHaveAttribute("aria-pressed", "true");
  await send(page, "Hi");
  await expect(replies(page).last()).toContainText("Hello from the fake backend.");
  await toggle(page).click();
  await send(page, "Hi again");
  await expect(replies(page)).toHaveCount(2);
  expect((await chatCalls(page)).map((c) => c.options.tools)).toEqual([true, false]);
});

test("a model without tool support disables the switch", async ({ page }) => {
  await openReady(page, withTools(false));
  await expect(toggle(page)).toBeDisabled();
  await expect(toggle(page)).toHaveAttribute("title", "This model cannot use tools");
});

test("a permission question pauses the Dot, is answered, and gives the focus back", async ({ page }) => {
  await openReady(page, withTools(true, { chat: [step("waiting"), { hang: true }] }));
  await send(page, "Read my notes");
  await expect(replies(page).last()).toContainText("Waiting for your permission");
  await permission(page, question());
  const dialog = page.getByRole("alertdialog");
  await expect(dialog).toContainText("Permission request from Read a file");
  await expect(dialog).toContainText(PATH);
  await expect(dialog.getByRole("button", { name: "Deny", exact: true })).toBeFocused();
  const states = (await callsOf(page, "dot_set_state")).map((c) => (c.args as { state: string }).state);
  expect(states.at(-1)).toBe("paused");
  expect(await horizontalOverflow(page)).toEqual([]);

  await dialog.getByRole("button", { name: "Allow once" }).click();
  await expect(dialog).toHaveCount(0);
  await expect(composer(page)).toBeFocused();
  expect((await callsOf(page, "resolve_permission_prompt")).map((c) => c.args)).toEqual([{ promptId: 5, choice: "allowOnce" }]);

  await page.getByRole("button", { name: "Stop" }).click();
  await expect(replies(page).last().getByRole("list", { name: "Tools used" })).toContainText("Stopped");
});

test("a double click or a click on its way never allows the next question", async ({ page }) => {
  await openReady(page, withTools(true));
  const answers = async () => (await callsOf(page, "resolve_permission_prompt")).map((c) => c.args);
  const dialog = page.getByRole("alertdialog");
  const allow = dialog.getByRole("button", { name: "Allow once" });

  // Two questions are waiting: the second one takes the place of the first.
  await permission(page, question());
  await permission(page, question({ id: 6 }));
  await expect(allow).toBeEnabled();
  await allow.dblclick();
  await expect.poll(answers).toEqual([{ promptId: 5, choice: "allowOnce" }]);
  await expect(dialog).toHaveCount(1);
  await expect(allow).toBeEnabled();
  expect(await answers()).toHaveLength(1);

  // Late in a series of clicks: refused although the question has been there long enough.
  await allow.dispatchEvent("click", { detail: 2 });
  expect(await answers()).toHaveLength(1);
  await allow.click();
  await expect.poll(answers).toHaveLength(2);

  // A single click that arrives together with a new question. Denying works at once.
  await permission(page, question({ id: 7 }));
  await allow.dispatchEvent("click", { detail: 1 });
  expect(await answers()).toHaveLength(2);
  await page.keyboard.press("Escape");
  await expect.poll(answers).toHaveLength(3);
  expect((await answers()).at(-1)).toEqual({ promptId: 7, choice: "deny" });
});

test("the click that brings the window forward does not allow a question that waited there", async ({ page }) => {
  await openReady(page, withTools(true));
  await permission(page, question());
  const allow = page.getByRole("alertdialog").getByRole("button", { name: "Allow once" });
  await expect(allow).toBeEnabled();
  await page.evaluate(() => window.dispatchEvent(new Event("blur")));
  await expect(allow).toBeDisabled();
  await page.waitForTimeout(700);
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await allow.dispatchEvent("click", { detail: 1 });
  expect(await callsOf(page, "resolve_permission_prompt")).toHaveLength(0);
  await allow.click();
  await expect.poll(async () => (await callsOf(page, "resolve_permission_prompt")).length).toBe(1);
});

test("a permanent answer that could not be saved is reported", async ({ page }) => {
  await openReady(page, {
    ...withTools(true),
    failures: { resolve_permission_prompt: { code: "config", message: "the disk is full" } },
  });
  await permission(page, question());
  await page.getByRole("alertdialog").getByRole("button", { name: "Always allow" }).click();
  await expect(page.getByRole("alertdialog")).toHaveCount(0);
  const alert = page.getByRole("alert").filter({ hasText: "the disk is full" });
  await expect(alert).toBeVisible();
  await alert.getByRole("button", { name: "Close" }).click();
  await expect(alert).toHaveCount(0);
});

test("a withdrawn question disappears, and a cloud recipient is named", async ({ page }) => {
  await openReady(page, withTools(true));
  await permission(page, question({ recipient: "OpenAI (api.openai.com)", choices: ["allowOnce", "deny", "denyAlways"] }));
  const dialog = page.getByRole("alertdialog");
  await expect(dialog).toContainText("sent to OpenAI (api.openai.com)");
  await permission(page, { type: "withdrawn", id: 5 });
  await expect(dialog).toHaveCount(0);
});

test("the setting is saved from Settings", async ({ page }) => {
  await openReady(page);
  await page.getByRole("button", { name: "Settings" }).click();
  await page.getByRole("tab", { name: "Tools" }).click();
  await page.getByRole("switch", { name: "Let the model use tools in chats" }).click();
  await expect.poll(async () => (await callsOf(page, "update_settings")).map((c) => c.args)).toEqual([{ patch: { tools: { enabled: true } } }]);
});

test.describe("a question about a file change", () => {
  const change: FileChange = {
    kind: "modify",
    added: 2,
    removed: 1,
    truncated: false,
    lineEndings: false,
    hunks: [
      {
        oldStart: 1,
        newStart: 1,
        lines: [
          { kind: "context", text: "# Notes", noNewline: false },
          { kind: "remove", text: "old <b>text</b>", noNewline: false },
          { kind: "add", text: "new text ‹U+202E›", noNewline: false },
        ],
      },
      { oldStart: 40, newStart: 40, lines: [{ kind: "add", text: "the end", noNewline: true }] },
    ],
  };
  const write = (patch: Partial<FileChange> = {}): PromptEvent =>
    question({
      capability: "file.write",
      risk: "high",
      source: "tool:write_file",
      summary: "",
      choices: ["allowOnce", "deny", "denyAlways"],
      change: { ...change, ...patch },
      timeoutSecs: 600,
    });

  test("shows the lines and is answered per file", async ({ page }) => {
    await openReady(page);
    await permission(page, write());
    const dialog = page.getByRole("alertdialog");
    await expect(dialog).toContainText("2 lines added, 1 line removed");
    const rows = dialog.getByRole("region", { name: "Changes in the file" }).getByRole("row");
    await expect(rows).toHaveCount(6); // the hidden header, 3 lines, the gap, 1 line
    await expect(rows.nth(2)).toContainText("removed: old <b>text</b>");
    await expect(rows.nth(3)).toContainText("‹U+202E›");
    await expect(rows.nth(5)).toContainText("no line break at the end");
    await expect(dialog.getByRole("button", { name: /remember|Always allow|session/ })).toHaveCount(0);
    await expect(dialog.getByRole("button", { name: "Reject" })).toBeFocused();

    const accept = dialog.getByRole("button", { name: "Write this file" });
    await expect(accept).toHaveAttribute("aria-disabled", "false");
    await accept.click();
    await expect(dialog).toHaveCount(0);
    expect((await callsOf(page, "resolve_permission_prompt")).map((c) => c.args)).toEqual([{ promptId: 5, choice: "allowOnce" }]);
  });

  test("keeps Tab inside and says when it does not show everything", async ({ page }) => {
    await openReady(page);
    await permission(page, write({ truncated: true, lineEndings: true }));
    const dialog = page.getByRole("alertdialog");
    await expect(dialog).toContainText("This is not everything");
    await expect(dialog).toContainText("line endings");
    for (let i = 0; i < 6; i++) {
      await page.keyboard.press("Tab");
      expect(await dialog.evaluate((d) => d.contains(document.activeElement))).toBe(true);
    }
    await page.keyboard.press("Escape");
    expect((await callsOf(page, "resolve_permission_prompt")).map((c) => c.args)).toEqual([{ promptId: 5, choice: "deny" }]);
  });

  test("a long change scrolls inside the question in a small window", async ({ page }) => {
    await page.setViewportSize({ width: 420, height: 560 });
    await openReady(page);
    const lines = Array.from({ length: 300 }, (_, i) => ({ kind: "add" as const, text: `line ${i} ${"x".repeat(80)}`, noNewline: false }));
    await permission(page, write({ kind: "create", added: 300, removed: 0, truncated: true, hunks: [{ oldStart: 1, newStart: 1, lines }] }));
    const dialog = page.getByRole("alertdialog");
    await expect(dialog.getByRole("button", { name: "Write without seeing everything" })).toBeInViewport({ ratio: 1 });
    const region = dialog.getByRole("region");
    await expect(region).toBeInViewport({ ratio: 1 });
    expect(await region.evaluate((r) => r.scrollHeight > r.clientHeight && r.scrollWidth <= r.clientWidth)).toBe(true);
  });
});
