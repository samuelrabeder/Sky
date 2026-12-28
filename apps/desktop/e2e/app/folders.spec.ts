import { expect, test, type Page } from "@playwright/test";
import type { AppSettings, ChatEvent, FolderTask } from "../../src/lib/types";
import {
  callsOf,
  chatCalls,
  composer,
  horizontalOverflow,
  model,
  openApp,
  openReady,
  providerError,
  replies,
  send,
  trackPageErrors,
  userMessages,
  violations,
  type ChatStep,
  type Scenario,
} from "./harness";

// A chat that works in a folder (ADR 0023): picking it, the level, undo, and messages that join a
// running reply.

test.use({ viewport: { width: 420, height: 640 } });

const settings: AppSettings = {
  theme: "system",
  language: "system",
  hotkey: "CommandOrControl+Shift+Space",
  autostart: false,
  alwaysOnTop: false,
  defaultChatModel: null,
  firstRunCompleted: true,
  systemPrompt: "",
  autoCompress: true,
  tools: { enabled: true },
  resources: { profile: "balanced", ramBudgetMib: null, vramBudgetMib: null, idleUnloadSecs: null },
  voice: { enabled: false, pttHotkey: "Control+Space", autoSend: false, language: "auto" },
};
const m = model("tool-model");
const base: Partial<Scenario> = {
  settings,
  models: { ollama: [{ ...m, capabilities: { ...m.capabilities, toolCalling: true } }] },
  pickedTaskFolder: "/home/user/projects/site",
};
const earlier: FolderTask = {
  id: "old",
  folder: "/home/user/projects/shop",
  open: false,
  startedAt: 1_700_000_000_000,
  changes: [
    { path: "index.html", created: false },
    { path: "css/new.css", created: true },
    { path: "touched.md", created: false },
  ],
  level: null,
  recipient: null,
};

const panel = (page: Page) => page.getByRole("region", { name: "Task folder" });
const start = (page: Page) => page.getByRole("button", { name: "Work in a folder" });
const waiting = (page: Page) => page.getByRole("region", { name: "Queued messages" });
const level = (page: Page, name: string) => panel(page).getByRole("radio", { name, exact: true });
const pickFolder = async (page: Page) => {
  await start(page).click();
  await panel(page).getByRole("button", { name: "Choose folder…" }).click();
  await expect(level(page, "Ask")).toBeChecked();
};
const change = (page: Page, patch: Partial<FolderTask>) =>
  page.evaluate((p) => {
    Object.assign(window.__skyMock?.scenario.folders[0] ?? {}, p);
  }, patch);
const asked = async (page: Page) =>
  (await chatCalls(page)).filter((c) => c.request.think !== false).map((c) => c.request.messages.at(-1)?.content);
const event = (e: ChatEvent, delay = 10): ChatStep => ({ delay, event: e });
const step = (status: "running" | "done", delay = 10) =>
  event({ type: "toolStep", id: 1, tool: "write_file", target: "index.html", status }, delay);
const done = event({ type: "done", finishReason: "stop", usage: null });

test("the folder is picked in the system dialog and given to the chat", async ({ page }) => {
  const errors = trackPageErrors(page);
  await openReady(page, base);
  await start(page).click();
  await expect(panel(page)).toContainText("What it reads stays on this computer.");
  await expect(panel(page).getByRole("button", { name: "Choose folder…" })).toBeFocused();
  await panel(page).getByRole("button", { name: "Choose folder…" }).click();
  await expect(panel(page)).toContainText("site");
  await expect(start(page)).toHaveCount(0);
  await expect(composer(page)).toBeFocused();
  await send(page, "Tidy up");
  await expect(replies(page)).toHaveCount(1);
  expect((await chatCalls(page))[0]?.options).toMatchObject({ tools: true, folder: "t1" });
  expect(errors).toEqual([]);
});

test("a cancelled dialog opens nothing", async ({ page }) => {
  await openReady(page, { ...base, pickedTaskFolder: null });
  await start(page).click();
  await panel(page).getByRole("button", { name: "Choose folder…" }).click();
  await expect(panel(page).getByRole("button", { name: "Choose folder…" })).toBeEnabled();
  await panel(page).getByRole("button", { name: "Cancel" }).click();
  await expect(panel(page)).toHaveCount(0);
  await send(page, "Hi");
  await expect(replies(page)).toHaveCount(1);
  expect((await chatCalls(page))[0]?.options).not.toHaveProperty("folder");
});

test("a cloud provider is named before the dialog, and a new one is agreed to again", async ({ page }) => {
  const caps = { ...m.capabilities, toolCalling: true };
  const cloud = (id: string, name: string, host: string) => ({
    id,
    name,
    kind: "remote" as const,
    endpoint: `https://${host}/v1`,
    preset: "openai" as const,
    requiresApiKey: true,
    hasApiKey: true,
    removable: true,
    canManageModels: false,
    endpointLocked: false,
    insecureTransport: false,
  });
  await openApp(page, { ...base, settings: { ...settings, defaultChatModel: { providerId: "one", modelId: "tool-model" } }, providers: [cloud("one", "One", "api.one.test")], models: { one: [{ ...m, capabilities: caps }] } });
  await start(page).click();
  await expect(panel(page)).toContainText("What it reads is sent to One (api.one.test).");
  await panel(page).getByRole("button", { name: "Choose folder…" }).click();
  await expect(panel(page).getByRole("button", { name: "Send without asking" })).toHaveCount(0);
  // As if the provider had been switched: what was agreed names someone else.
  await change(page, { recipient: "Two (api.two.test)" });
  await send(page, "Go");
  await expect(panel(page)).toContainText("You now use One (api.one.test).");
  await panel(page).getByRole("button", { name: "Send without asking" }).click();
  await expect(panel(page).getByRole("button", { name: "Send without asking" })).toHaveCount(0);
});

test("the level changes by a click only, and is asked for again after permissions were taken back", async ({ page }) => {
  await openReady(page, base);
  await pickFolder(page);
  await level(page, "Accept edits").check();
  await expect(panel(page)).toContainText("Changes in the folder are made without asking.");
  await level(page, "Plan").check();
  await expect(panel(page)).toContainText("It cannot change anything.");
  expect((await callsOf(page, "folder_grant")).map((c) => (c.args as { level: string }).level)).toEqual(["acceptEdits", "plan"]);
  await change(page, { level: null });
  await send(page, "Go");
  await expect(panel(page)).toContainText("The permissions for this folder were taken back.");
  await expect(panel(page).getByRole("radio", { checked: true })).toHaveCount(0);
  await level(page, "Ask").check();
  await expect(level(page, "Ask")).toBeChecked();
});

test("the emergency stop closes the folder in the window too", async ({ page }) => {
  await openReady(page, base);
  await pickFolder(page);
  await change(page, { open: false, level: null, changes: [{ path: "a.txt", created: false }] });
  await page.evaluate(() => window.__skyMock?.permission({ type: "stopped", stopped: true }));
  await expect(panel(page)).toContainText("This folder is closed.");
  await send(page, "Go on");
  await expect(replies(page)).toHaveCount(1);
  expect((await chatCalls(page))[0]?.options).not.toHaveProperty("folder");
});

test("changed files show while the reply runs and are undone one by one or together", async ({ page }) => {
  await openReady(page, { ...base, chat: [step("running"), step("done"), { hang: true }] });
  await pickFolder(page);
  await expect(panel(page)).toContainText("No changed files");
  await change(page, { changes: earlier.changes });
  await send(page, "Build it");
  await panel(page).getByText("3 changed files").click();
  // Not under a running reply.
  await expect(panel(page).getByRole("button", { name: "Undo all" })).toBeDisabled();
  await page.getByRole("button", { name: "Stop" }).click();
  await panel(page).getByRole("button", { name: "Undo the change of index.html" }).click();
  await expect(panel(page)).toContainText("1 file is back as it was.");
  await panel(page).getByRole("button", { name: "Undo all" }).click();
  await expect(panel(page)).toContainText("Put 2 files back");
  await expect(panel(page).getByRole("button", { name: "Cancel" })).toBeFocused();
  await panel(page).getByRole("button", { name: "Undo all" }).click();
  await expect(panel(page)).toContainText("Left alone, because it was changed after Sky: touched.md");
  await expect(panel(page)).toContainText("1 changed file");
  expect((await callsOf(page, "folder_undo")).map((c) => (c.args as { path: string | null }).path)).toEqual(["index.html", null]);
});

test("closing ends the task, and earlier tasks can be shown and forgotten", async ({ page }) => {
  await openReady(page, { ...base, folders: [earlier] });
  await start(page).click();
  await panel(page).getByRole("button", { name: /^Show the changes in shop from/ }).click();
  await expect(panel(page)).toContainText("This folder is closed.");
  await expect(panel(page)).toContainText("css/new.css");
  await panel(page).getByRole("button", { name: "Delete old versions" }).click();
  await panel(page).getByRole("button", { name: "Delete old versions" }).click();
  await expect(panel(page)).toHaveCount(0);
  await pickFolder(page);
  await panel(page).getByRole("button", { name: "Close folder" }).click();
  await expect(panel(page)).toHaveCount(0);
  expect(await callsOf(page, "folder_close")).toHaveLength(1);
  await expect(start(page)).toBeVisible();
});

test("a folder does not stay open for a temporary chat that is gone", async ({ page }) => {
  await openReady(page, base);
  await page.setViewportSize({ width: 1100, height: 700 });
  await page.getByRole("button", { name: "New temporary chat" }).click();
  await pickFolder(page);
  await send(page, "Hi");
  await expect(replies(page)).toHaveCount(1);
  expect(await callsOf(page, "folder_close")).toHaveLength(0);
  await page.getByRole("button", { name: "New chat", exact: true }).first().click();
  await expect.poll(async () => (await callsOf(page, "folder_close")).length).toBe(1);
});

test("a message joins the running reply and is not sent again", async ({ page }) => {
  await openReady(page, { ...base, chat: [step("running"), { hang: true }] });
  await send(page, "Build it");
  await send(page, "Use tabs");
  await waiting(page).getByRole("button", { name: "Add to the running reply: Use tabs" }).click();
  await expect(waiting(page)).toContainText("Added after the current step");
  await expect(waiting(page).getByRole("button", { name: "Remove queued message: Use tabs" })).toBeDisabled();
  const steer = (await callsOf(page, "steer_chat"))[0]?.args as { id: string; text: string };
  expect(steer.text).toBe("Use tabs");
  await page.evaluate((e) => window.__skyMock?.chatEvent(e), { type: "steered", id: steer.id, text: steer.text } satisfies ChatEvent);
  await expect(waiting(page)).toHaveCount(0);
  await expect(replies(page)).toContainText("You added");
  await expect(replies(page)).toContainText("Use tabs");
  await page.getByRole("button", { name: "Stop" }).click();
  await expect(userMessages(page)).toHaveCount(1);
  expect(await asked(page)).toEqual(["Build it"]);
});

for (const [name, end, held] of [
  ["complete", done, null],
  ["failed", { error: providerError("unreachable", "boom") }, "Waiting: the reply failed."],
  ["stopped", { hang: true }, "Waiting: the reply was stopped."],
] as const) {
  test(`a message the model never read goes out next: reply ${name}`, async ({ page }) => {
    await openReady(page, { ...base, chatQueue: [[step("running"), { ...end, delay: 1500 }]] });
    await send(page, "One");
    await send(page, "Two");
    await waiting(page).getByRole("button", { name: "Add to the running reply: Two" }).click();
    await expect(waiting(page)).toContainText("Added after the current step");
    if (name === "stopped") await page.getByRole("button", { name: "Stop" }).click();
    if (held !== null) {
      await expect(waiting(page)).toContainText(held);
      await expect(waiting(page)).not.toContainText("Added after the current step");
      await waiting(page).getByRole("button", { name: "Send now" }).click();
    }
    await expect.poll(async () => (await asked(page)).at(-1)).toMatch(/Two$/);
    await expect(waiting(page)).toHaveCount(0);
  });
}

test("without tools a waiting message cannot join", async ({ page }) => {
  await openReady(page, { chat: [{ hang: true }] });
  await send(page, "One");
  await send(page, "Two");
  await expect(waiting(page)).toContainText("Two");
  await expect(waiting(page).getByRole("button", { name: /^Add to/ })).toHaveCount(0);
});

for (const [language, scheme] of [
  ["en", "light"],
  ["de", "dark"],
] as const) {
  test(`the panel fits and is accessible: ${language}, ${scheme}`, async ({ page }) => {
    await page.emulateMedia({ colorScheme: scheme });
    await openApp(page, {
      ...base,
      settings: { ...settings, language },
      folders: [earlier],
      pickedTaskFolder: "/home/user/projects/a-rather-long-folder-name-without-any-space-in-it-at-all",
    });
    await page.getByRole("button", { name: language === "en" ? "Work in a folder" : "In einem Ordner arbeiten" }).click();
    expect(await violations(page)).toEqual([]);
    expect(await horizontalOverflow(page)).toEqual([]);
    await page.keyboard.press("Enter");
    const region = page.getByRole("region", { name: language === "en" ? "Task folder" : "Aufgabenordner" });
    await expect(region.getByRole("radio")).toHaveCount(3);
    await change(page, { changes: earlier.changes });
    await page.keyboard.type("x");
    await page.keyboard.press("Enter");
    await region.locator("summary").click();
    expect(await violations(page)).toEqual([]);
    expect(await horizontalOverflow(page)).toEqual([]);
  });
}
