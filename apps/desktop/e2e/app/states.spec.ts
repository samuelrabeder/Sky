import { expect, test } from "@playwright/test";
import { callsOf, composer, openApp, openReady, providerError, replies, send, setScenario, stream } from "./harness";

test.use({ viewport: { width: 420, height: 560 } });

test("Ollama not running at startup: explained, with Retry that recovers", async ({ page }) => {
  await openApp(page, { status: { ollama: { state: "unavailable", reason: "connection refused" } } });
  await expect(page.getByText("Ollama is not running")).toBeVisible();
  await expect(page.getByText("connection refused")).toBeVisible();
  await expect(page.getByText("http://127.0.0.1:11434")).toBeVisible();
  await expect(composer(page)).toBeDisabled();
  await expect(composer(page)).toHaveAttribute("placeholder", "Waiting for a model…");
  await expect(page.getByRole("img", { name: "connection refused" })).toBeVisible();

  await setScenario(page, { status: {} });
  await page.getByRole("button", { name: "Retry" }).click();
  await expect(composer(page)).toBeEnabled();
  await expect(page.getByText("Ask anything")).toBeVisible();
});

test("no models: says so and keeps the composer disabled", async ({ page }) => {
  await openApp(page, { models: { ollama: [] } });
  await expect(page.getByText("No models available")).toBeVisible();
  await expect(page.getByText("ollama pull llama3.2")).toBeVisible();
  await expect(composer(page)).toBeDisabled();
  await expect(page.getByRole("button", { name: "Provider and model: Ollama · no models" })).toBeVisible();
});

test("no provider configured: points to Settings", async ({ page }) => {
  await openApp(page, { providers: [] });
  await expect(page.getByText("No provider selected — open Settings")).toBeVisible();
  await page.getByRole("button", { name: "Open Settings" }).click();
  await expect(page.getByRole("tab", { name: "Providers" })).toHaveAttribute("aria-selected", "true");
});

test("provider goes away during a chat: banner with Retry, then recovers", async ({ page }) => {
  await openReady(page, { chat: stream(["First answer"]) });
  await send(page, "Hi");
  await expect(replies(page).last()).toContainText("First answer");

  await setScenario(page, {
    status: { ollama: { state: "unavailable", reason: "connection refused" } },
    chat: [{ delay: 10, error: providerError("unreachable", "Could not reach Ollama.") }],
  });
  await send(page, "Again");
  await expect(replies(page).last().getByRole("alert")).toHaveText("Could not reach Ollama.");
  const banner = page.getByRole("alert").filter({ hasText: "Ollama is unavailable" });
  await expect(banner).toBeVisible();
  await expect(banner).toContainText("connection refused");
  await expect(banner).toContainText("Sky does not switch to another provider on its own.");
  await expect(composer(page)).toBeDisabled();

  await setScenario(page, { status: {}, chat: stream(["Back again"]) });
  await banner.getByRole("button", { name: "Retry" }).click();
  await expect(banner).toHaveCount(0);
  await expect(composer(page)).toBeEnabled();
  await send(page, "Third");
  await expect(replies(page).last()).toContainText("Back again");
});

test("offline flip: the backend fails every call, then recovers", async ({ page }) => {
  const down = providerError("unreachable", "Network is unreachable.");
  await openApp(page, { failures: { list_providers: down } });
  await expect(page.getByText("Something went wrong")).toBeVisible();
  await expect(page.getByText("Network is unreachable.")).toBeVisible();
  await expect(composer(page)).toBeDisabled();

  await setScenario(page, { failures: {} });
  await page.getByRole("button", { name: "Retry" }).click();
  await expect(composer(page)).toBeEnabled();

  // Down again in the middle of a chat: the turn fails and the banner shows the load error.
  await setScenario(page, {
    failures: { list_providers: down },
    chat: [{ delay: 10, error: providerError("unreachable", "Could not reach Ollama.") }],
  });
  await send(page, "Hi");
  await expect(replies(page).last().getByRole("alert")).toHaveText("Could not reach Ollama.");
  const banner = page.getByRole("alert").filter({ hasText: "Network is unreachable." });
  await expect(banner).toBeVisible();
  await expect(composer(page)).toBeDisabled();

  await setScenario(page, { failures: {}, chat: stream(["Online"]) });
  await banner.getByRole("button", { name: "Retry" }).click();
  await expect(composer(page)).toBeEnabled();
  await send(page, "Hello again");
  await expect(replies(page).last()).toContainText("Online");
});

test("settings that cannot be loaded are reported and defaults are used", async ({ page }) => {
  await openApp(page, { failures: { get_settings: providerError("settingFailed", "database is locked") } });
  await expect(page.getByText(/Settings could not be loaded \(defaults are used\)/)).toBeVisible();
  await expect(composer(page)).toBeEnabled();
});

test("startup warnings from the backend are shown", async ({ page }) => {
  await openApp(page, {
    appInfo: { version: "0.1.0", shortcut: "", shortcutRegistered: false, warnings: ["SKY_OLLAMA_URL is not a valid URL"] },
  });
  await expect(page.getByText("SKY_OLLAMA_URL is not a valid URL")).toBeVisible();
  await expect(page.getByText("Global shortcut unavailable — use the tray icon to show or hide Sky.")).toBeVisible();
});

test("the welcome card appears on first run and is dismissed for good", async ({ page }) => {
  await openApp(page, {
    settings: {
      theme: "system",
      language: "system",
      hotkey: "CommandOrControl+Shift+Space",
      autostart: false,
      alwaysOnTop: false,
      defaultChatModel: null,
      firstRunCompleted: false,
      systemPrompt: "",
      autoCompress: true,
      tools: { enabled: false },
      resources: { profile: "balanced", ramBudgetMib: null, vramBudgetMib: null, idleUnloadSecs: null },
      voice: { enabled: false, pttHotkey: "Control+Space", autoSend: false, language: "auto" },
    },
  });
  await expect(page.getByRole("heading", { name: /Welcome/i })).toBeVisible();
  await expect(composer(page)).toBeEnabled();
  await send(page, "Hi");
  await expect(replies(page).last()).toContainText("Hello from the fake backend.");
  await expect.poll(async () => (await callsOf(page, "update_settings")).map((c) => c.args)).toContainEqual({
    patch: { firstRunCompleted: true },
  });
  await page.getByRole("button", { name: "New chat" }).click();
  await expect(page.getByRole("heading", { name: /Welcome/i })).toHaveCount(0);
});

test("the system prompt is sent first", async ({ page }) => {
  await openReady(page, {
    settings: {
      theme: "system",
      language: "system",
      hotkey: "CommandOrControl+Shift+Space",
      autostart: false,
      alwaysOnTop: false,
      defaultChatModel: null,
      firstRunCompleted: true,
      systemPrompt: "Be brief.",
      autoCompress: true,
      tools: { enabled: false },
      resources: { profile: "balanced", ramBudgetMib: null, vramBudgetMib: null, idleUnloadSecs: null },
      voice: { enabled: false, pttHotkey: "Control+Space", autoSend: false, language: "auto" },
    },
  });
  await send(page, "Hi");
  await expect(replies(page).last()).toContainText("Hello from the fake backend.");
  const [chat] = await callsOf(page, "chat");
  expect((chat?.args as { request: { messages: unknown[] } }).request.messages).toEqual([
    { role: "system", content: "Be brief." },
    { role: "user", content: "Hi" },
  ]);
});
