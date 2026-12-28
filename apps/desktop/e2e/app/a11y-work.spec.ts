import { expect, test, type Locator, type Page } from "@playwright/test";
import type { PendingPrompt } from "../../src/lib/permissions";
import { OLLAMA } from "../../src/lab/harness/backend";
import { callsOf, horizontalOverflow, OPENAI, openApp, stream, violations, type Scenario } from "./harness";

// Projects, queue, usage and permission questions in the smallest window, in German because its
// words are longer: axe, nothing cut off sideways, and use by keyboard alone.

test.use({ viewport: { width: 420, height: 560 }, locale: "de-DE" });

const usage: Scenario["usage"] = {
  today: [],
  week: [],
  month: [
    {
      providerId: "openai",
      modelId: "ein-modell-mit-einem-sehr-langen-namen-20261224-vorschau",
      requests: 1234,
      uncounted: 2,
      promptTokens: 12_345_678,
      completionTokens: 1_234_567,
      cachedTokens: 1_000_000,
      reasoningTokens: 200_000,
      costMicros: 123_456_789,
    },
  ],
  days: [],
  limits: [{ providerId: "openai", monthlyTokens: 14_000_000, usedTokens: 13_580_245, resetsAt: 1_798_804_800_000 }],
};
const init = (): Partial<Scenario> => ({
  providers: [OLLAMA, OPENAI],
  usage,
  store: {
    conversations: [{ id: "c1", title: "Tomaten", projectId: "p1", messages: [] }],
    projects: [{ id: "p1", name: "Ein Projekt mit einem ziemlich langen Namen", instructions: "Antworte kurz.", folder: "/home/ich/Dokumente/garten" }],
  },
});

const prompt = (patch: Partial<PendingPrompt>): PendingPrompt => ({
  id: 5,
  capability: "file.read",
  scope: "path:/home/ich/Dokumente/ein-ordner-mit-langem-namen/notizen.txt",
  risk: "medium",
  source: "tool:read_file",
  tainted: true,
  summary: "",
  choices: ["allowOnce", "allowSession", "allowAlways", "deny", "denyAlways"],
  pinned: false,
  recipient: "OpenAI (api.openai.com)",
  change: null,
  requestedAtMs: Date.now(),
  timeoutSecs: 60,
  ...patch,
});
const ask = (page: Page, patch: Partial<PendingPrompt> = {}) =>
  page.evaluate((p) => window.__skyMock?.permission({ type: "prompt", prompt: p }), prompt(patch));

/** Presses Tab until `target` has the focus. */
async function tabTo(page: Page, target: Locator): Promise<void> {
  for (let i = 0; i < 40; i++) {
    if (await target.evaluate((el) => el === document.activeElement)) return;
    await page.keyboard.press("Tab");
  }
  throw new Error("Tab does not reach the control");
}

const check = async (page: Page, what: string) => {
  expect(await violations(page), what).toEqual([]);
  expect(await horizontalOverflow(page), what).toEqual([]);
  if (process.env.SHOT) await page.screenshot({ path: `${process.env.SHOT}/${what}-${test.info().title.split(":")[0]}.png` });
};

for (const scheme of ["light", "dark"] as const) {
  test(`${scheme}: projects, queue, usage and questions`, async ({ page }) => {
    await page.emulateMedia({ colorScheme: scheme });
    await openApp(page, { ...init(), chat: stream(Array.from({ length: 200 }, () => "Wort "), 100) });

    await page.getByRole("button", { name: "Chats", exact: true }).click();
    const list = page.locator("#sky-history");
    await expect(list.getByText("Ein Projekt mit").first()).toBeVisible();
    await check(page, "projects");
    await list.getByRole("button", { name: /bearbeiten$/ }).click();
    await expect(list.getByLabel("Name")).toBeVisible();
    await check(page, "project-form");
    await page.keyboard.press("Escape");
    await page.keyboard.press("Escape");

    await page.getByRole("button", { name: /^Nutzung/ }).click();
    await expect(page.getByRole("dialog", { name: "Nutzung" })).toBeVisible();
    await check(page, "usage-panel");
    await page.keyboard.press("Escape");

    await page.getByRole("textbox", { name: "Nachricht" }).fill("Eins");
    await page.keyboard.press("Enter");
    await page.getByRole("textbox", { name: "Nachricht" }).fill("Eine zweite Nachricht, die etwas länger ist als eine Zeile in diesem Fenster");
    await page.keyboard.press("Enter");
    await expect(page.getByRole("region", { name: "Nachrichten in der Warteschlange" })).toBeVisible();
    await check(page, "queue");

    await ask(page);
    await expect(page.getByRole("alertdialog")).toBeVisible();
    await check(page, "question");
  });
}

test("a project, the queue and a question work with the keyboard alone", async ({ page }) => {
  await openApp(page, { ...init(), chat: stream(Array.from({ length: 200 }, () => "Wort "), 100) });
  const list = page.locator("#sky-history");
  await tabTo(page, page.getByRole("button", { name: "Chats", exact: true }));
  await page.keyboard.press("Enter");
  await tabTo(page, list.getByRole("button", { name: "Neues Projekt" }));
  await page.keyboard.press("Enter");
  await expect(list.getByLabel("Name")).toBeFocused();
  await page.keyboard.type("Balkon");
  await tabTo(page, list.getByRole("button", { name: "Speichern" }));
  await page.keyboard.press("Enter");
  await tabTo(page, list.getByRole("button", { name: "Neuer Chat in Balkon" }));
  await page.keyboard.press("Enter");

  const message = page.getByRole("textbox", { name: "Nachricht" });
  await expect(message).toBeFocused();
  for (const text of ["Eins", "Zwei", "Drei"]) {
    await page.keyboard.type(text);
    await page.keyboard.press("Enter");
  }
  const queue = page.getByRole("region", { name: "Nachrichten in der Warteschlange" });
  await expect(queue.getByRole("listitem")).toHaveCount(2);
  await tabTo(page, queue.getByRole("button", { name: /entfernen/ }).first());
  await page.keyboard.press("Enter");
  await expect(queue.getByRole("listitem")).toHaveCount(1);
  // The keyboard must not fall back to the top of the page.
  expect(await page.evaluate(() => document.activeElement !== document.body)).toBe(true);

  await message.focus();
  await ask(page);
  const question = page.getByRole("alertdialog");
  await expect(question.getByRole("button", { name: "Ablehnen", exact: true })).toBeFocused();
  await tabTo(page, question.getByRole("button", { name: "Einmal erlauben" }));
  await page.waitForTimeout(600);
  await page.keyboard.press("Enter");
  await expect(question).toHaveCount(0);
  expect((await callsOf(page, "resolve_permission_prompt")).length).toBe(1);
  await expect(message).toBeFocused();
});
