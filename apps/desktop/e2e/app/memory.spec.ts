import { expect, test, type Page } from "@playwright/test";
import type { MemorySeed } from "../../src/lab/harness/memory";
import { OPENAI, callsOf, chatCalls, model, openReady, providerError, replies, send, setScenario, stream } from "./harness";

// Settings › Memory (chapter 08) and the note under a reply, against the fake backend.

const SEED: MemorySeed = {
  enabled: true,
  entries: [
    { content: "The build server is called Atlas", useCount: 3 },
    { content: "Answer in German", kind: "preference", pinned: true },
  ],
};

async function openMemory(page: Page, memory: MemorySeed = {}): Promise<void> {
  await openReady(page, { memory });
  await page.getByRole("button", { name: "Settings" }).click();
  await page.getByRole("tab", { name: "Memory" }).click();
  await expect(page.getByRole("checkbox", { name: /Use memory in chats/ })).toBeVisible();
}
const rows = (page: Page) => page.getByRole("region", { name: "Saved memories" }).getByRole("listitem");
const text = (page: Page) => page.getByRole("textbox", { name: "What should Sky remember?" });
const remember = (page: Page) => page.getByRole("button", { name: "Remember", exact: true });

test("memory is off in a new install and offers nothing to fill in", async ({ page }) => {
  await openMemory(page);
  await expect(page.getByRole("checkbox", { name: /Use memory in chats/ })).not.toBeChecked();
  await expect(text(page)).toHaveCount(0);
  await expect(page.getByRole("checkbox", { name: /cloud services/ })).toHaveCount(0);
  await expect(page.getByText("Nothing is saved yet.")).toBeVisible();
});

test("turning it on leaves sending to cloud services off, as its own choice", async ({ page }) => {
  await openMemory(page);
  await page.getByRole("checkbox", { name: /Use memory in chats/ }).check();
  const cloud = page.getByRole("checkbox", { name: /cloud services/ });
  await expect(cloud).not.toBeChecked();
  expect((await callsOf(page, "memory_configure")).map((c) => c.args)).toEqual([{ enabled: true }]);
  await cloud.check();
  await expect(cloud).toBeChecked();
  expect((await callsOf(page, "memory_configure"))[1]?.args).toEqual({ allowRemote: true });
});

test("add, find, edit and forget a memory", async ({ page }) => {
  await openMemory(page, SEED);
  await text(page).fill("I drink tea");
  await remember(page).click();
  await expect(page.getByText("Saved.", { exact: true })).toBeVisible();
  await expect(text(page)).toHaveValue("");
  await expect(text(page)).toBeFocused();
  await expect(rows(page)).toHaveCount(3);

  await page.getByRole("searchbox", { name: "Search memories" }).fill("tea");
  await expect(rows(page)).toHaveCount(1);
  await page.getByRole("button", { name: "Edit: I drink tea" }).click();
  await page.getByRole("textbox", { name: "Memory text" }).fill("I drink green tea");
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(rows(page)).toContainText("I drink green tea");
  await expect(page.getByRole("button", { name: "Edit: I drink green tea" })).toBeFocused();

  await page.getByRole("button", { name: "Forget: I drink green tea" }).click();
  await expect(page.getByRole("button", { name: "Cancel" })).toBeFocused();
  expect(await callsOf(page, "memory_delete")).toHaveLength(0);
  await page.getByRole("button", { name: "Forget", exact: true }).click();
  await expect(page.getByText("No memory matches.")).toBeVisible();
  await expect(page.getByRole("heading", { name: "Saved memories" })).toBeFocused();
  await page.getByRole("searchbox", { name: "Search memories" }).fill("");
  await expect(rows(page)).toHaveCount(2);
});

test("text that looks like a secret is stored only after a confirmation", async ({ page }) => {
  await openMemory(page, SEED);
  await text(page).fill("Wifi password: tulip");
  await remember(page).click();
  await expect(page.getByText(/sensitive data \(password\)/)).toBeVisible();
  await expect(rows(page)).toHaveCount(2);
  await page.getByRole("button", { name: "Cancel" }).click();
  await expect(text(page)).toHaveValue("Wifi password: tulip");
  await remember(page).click();
  await page.getByRole("button", { name: "Save anyway" }).click();
  await expect(rows(page)).toHaveCount(3);
  expect((await callsOf(page, "memory_add")).map((c) => (c.args as { confirmSensitive: boolean }).confirmSensitive)).toEqual([
    false,
    false,
    true,
  ]);
});

test("a failed save keeps the text and says why", async ({ page }) => {
  await openMemory(page, SEED);
  await setScenario(page, { failOnce: { memory_add: providerError("ioError", "disk full") } });
  await text(page).fill("I drink tea");
  await remember(page).click();
  await expect(page.getByRole("tabpanel").getByRole("alert")).toContainText("disk full");
  await expect(text(page)).toHaveValue("I drink tea");
});

test("contradictions are shown and settled", async ({ page }) => {
  await openMemory(page, {
    enabled: true,
    entries: [{ content: "The standup is at 11" }, { content: "The standup is at 10" }],
    conflicts: [[1, 0]],
  });
  await page.getByRole("button", { name: "Keep this one: The standup is at 11" }).click();
  await expect(page.getByRole("region", { name: "Contradictions" })).toHaveCount(0);
  await expect(rows(page)).toHaveCount(1);
  await expect(rows(page)).toContainText("at 11");
});

test("with memory off, saved memories can be deleted and exported but not changed", async ({ page }) => {
  await openMemory(page, { ...SEED, enabled: false, exportPath: "/home/me/sky-memory.json" });
  await expect(page.getByText(/Memory is off/)).toBeVisible();
  await expect(page.getByRole("button", { name: /^Edit:/ })).toHaveCount(0);
  await page.getByRole("button", { name: "Export…" }).click();
  await expect(page.getByText("Exported to /home/me/sky-memory.json")).toBeVisible();
  await page.getByRole("button", { name: "Forget: Answer in German" }).click();
  await page.getByRole("button", { name: "Forget", exact: true }).click();
  await expect(rows(page)).toHaveCount(1);
});

test("deleting everything asks first and names the backups", async ({ page }) => {
  await openMemory(page, { ...SEED, backups: 2 });
  await expect(page.getByText(/There are 2 backups/)).toBeVisible();
  await page.getByRole("button", { name: "Delete everything…" }).click();
  await expect(page.getByRole("button", { name: "Cancel" })).toBeFocused();
  expect(await callsOf(page, "memory_delete_all")).toHaveLength(0);
  await page.getByRole("button", { name: "Delete everything", exact: true }).click();
  await expect(page.getByText("2 memories were deleted.")).toBeVisible();
  await expect(page.getByText("Nothing is saved yet.")).toBeVisible();
});

test("copies that could not be deleted are reported, not hidden", async ({ page }) => {
  await openMemory(page, { ...SEED, backups: 1, residue: "1 memory backups" });
  await page.getByRole("button", { name: "Delete everything…" }).click();
  await page.getByRole("button", { name: "Delete everything", exact: true }).click();
  await expect(page.getByRole("tabpanel").getByRole("alert")).toContainText("may still hold memories: 1 memory backups");
});

test("long lists load page by page", async ({ page }) => {
  await openMemory(page, { enabled: true, entries: Array.from({ length: 60 }, (_, i) => ({ content: `Fact ${String(i)}` })) });
  await expect(rows(page)).toHaveCount(50);
  await page.getByRole("button", { name: "Show more" }).click();
  await expect(rows(page)).toHaveCount(60);
  await expect(page.getByRole("button", { name: "Show more" })).toHaveCount(0);
});

test("a chat request says how much room memories have, and the reply how many were used", async ({ page }) => {
  await openReady(page, {
    chatQueue: [[{ event: { type: "memoryUsed", count: 2 } }, ...stream(["Atlas"])]],
  });
  await send(page, "What is the build server?");
  await expect(replies(page)).toContainText("2 memories were used");
  // The test model's window (32768) leaves more than memories may take.
  expect((await chatCalls(page))[0]?.options.memoryTokens).toBe(800);
});

test("temporary chats and title requests never ask for memory", async ({ page }) => {
  await openReady(page, { store: { conversations: [] } });
  await send(page, "Hello");
  await expect.poll(async () => (await chatCalls(page)).length).toBe(2);
  const [chat, title] = await chatCalls(page);
  expect(chat?.options.memoryTokens).toBe(800);
  expect(title?.options).not.toHaveProperty("memoryTokens");

  await page.getByRole("button", { name: "New temporary chat" }).click();
  await send(page, "Hello");
  await expect.poll(async () => (await chatCalls(page)).length).toBe(3);
  expect((await chatCalls(page))[2]?.options).not.toHaveProperty("memoryTokens");
});

test("the decision about cloud providers is left to the backend", async ({ page }) => {
  await openReady(page, {
    providers: [OPENAI],
    models: { openai: [model("gpt-test")] },
    settings: {
      theme: "system",
      language: "system",
      hotkey: "CommandOrControl+Shift+Space",
      autostart: false,
      alwaysOnTop: false,
      defaultChatModel: { providerId: "openai", modelId: "gpt-test" },
      firstRunCompleted: true,
      systemPrompt: "",
      autoCompress: true,
      tools: { enabled: false },
      resources: { profile: "balanced", ramBudgetMib: null, vramBudgetMib: null, idleUnloadSecs: null },
      voice: { enabled: false, pttHotkey: "Control+Space", autoSend: false, language: "auto" },
    },
  });
  await send(page, "Hello");
  await expect(replies(page)).toHaveCount(1);
  // Same call as for a local model: `memory_configure` and the provider decide in Rust.
  expect((await chatCalls(page))[0]?.options.memoryTokens).toBe(800);
});

for (const [locale, tab] of [["en-GB", "Memory"], ["de-DE", "Gedächtnis"]] as const) {
  test.describe(locale, () => {
    test.use({ locale });
    test(`fits a narrow window (${tab})`, async ({ page }) => {
      await page.setViewportSize({ width: 320, height: 480 });
      await openReady(page, { memory: { ...SEED, backups: 2, conflicts: [[0, 1]] } }).catch(() => undefined);
      await page.getByRole("button", { name: locale === "de-DE" ? "Einstellungen" : "Settings", exact: true }).click();
      await page.getByRole("tab", { name: tab }).click();
      await expect(page.getByRole("listitem").first()).toBeVisible();
      expect(await page.getByRole("tabpanel").evaluate((el) => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(0);
    });
  });
}
