import { expect, test, type Page } from "@playwright/test";
import type { ModelUsage, UsageReport } from "../../src/lib/types";
import { callsOf, model, OPENAI, openApp, openReady, providerError, send, setScenario, stream, type Scenario } from "./harness";
import { OLLAMA } from "../../src/lab/harness/backend";

// Token counts, the user's monthly limits and what a service reports about its own.

const used = (providerId: string, modelId: string, promptTokens: number, patch: Partial<ModelUsage> = {}): ModelUsage => ({
  providerId,
  modelId,
  requests: 4,
  uncounted: 0,
  promptTokens,
  completionTokens: 1000,
  cachedTokens: 0,
  reasoningTokens: 0,
  costMicros: null,
  ...patch,
});

const report = (): UsageReport => ({
  today: [used("ollama", "test-model:3b", 2000)],
  week: [used("ollama", "test-model:3b", 9000), used("openai", "big-model", 40_000)],
  month: [
    used("openai", "big-model", 400_000, { uncounted: 2, cachedTokens: 1200, costMicros: 1_250_000 }),
    used("ollama", "test-model:3b", 74_000),
  ],
  days: [],
  // 1 January 2027, 12:00 UTC: the same day in every time zone the tests run in.
  limits: [{ providerId: "ollama", monthlyTokens: 100_000, usedTokens: 75_000, resetsAt: 1_798_804_800_000 }],
});

const init = (): Partial<Scenario> => ({
  providers: [OLLAMA, OPENAI],
  usage: report(),
  accounts: {
    openai: [{ currency: "USD", remaining: 7.5, limit: 10, usedToday: null, usedThisWeek: null, usedThisMonth: 2.5 }],
  },
});

const ring = (page: Page) => page.getByRole("button", { name: /^Usage/ });
const panel = (page: Page) => page.getByRole("dialog", { name: "Usage" });
const openSettings = async (page: Page) => {
  await page.getByRole("button", { name: "Settings" }).click();
  await page.getByRole("tab", { name: "Usage" }).click();
};

test("the ring shows the share of the limit and its panel the tokens per model", async ({ page }) => {
  await openReady(page, init());
  await expect(ring(page)).toHaveAccessibleName("Usage: 75% of your monthly limit for Ollama");
  await ring(page).click();
  await expect(panel(page)).toContainText("75k of 100k tokens, 75%");
  await expect(panel(page)).toContainText("Starts again on January 1");
  const rows = panel(page).getByRole("row");
  await expect(rows).toHaveCount(3);
  await expect(rows.nth(1)).toContainText("big-model");
  await expect(rows.nth(2).getByRole("cell")).toHaveText(["3k", "10k", "75k"]);

  await page.keyboard.press("Escape");
  await expect(panel(page)).toHaveCount(0);
  await expect(ring(page)).toBeFocused();
  // Looking at the numbers asks no service.
  expect(await callsOf(page, "provider_account")).toEqual([]);
});

test("the counts are read again after a reply", async ({ page }) => {
  await openReady(page, { ...init(), chat: stream(["hi"]) });
  await expect(ring(page)).toHaveAccessibleName(/75%/);
  const usage = report();
  usage.limits = usage.limits.map((l) => ({ ...l, usedTokens: 99_999 }));
  await setScenario(page, { usage });
  await send(page, "Hello");
  await expect(ring(page)).toHaveAccessibleName(/99%/);
});

test("a remote provider's own limits are shown as it named them", async ({ page }) => {
  await openReady(page, {
    ...init(),
    models: { ollama: [model("test-model:3b")], openai: [model("big-model")] },
    rateLimits: {
      openai: {
        observedAt: Date.now(),
        limits: [
          { name: "requests", limit: 50, remaining: 40, resetsAt: Date.now() + 60_000 },
          { name: "tokens", limit: null, remaining: 900, resetsAt: null },
        ],
      },
    },
  });
  await page.getByRole("button", { name: /^Provider and model/ }).click();
  await page.getByRole("radio", { name: /OpenAI/ }).click();
  await page.keyboard.press("Escape");
  await ring(page).click();
  const limits = panel(page).getByRole("region", { name: "Limits of OpenAI" });
  await expect(limits).toContainText("10 of 50, 20% · new from");
  await expect(limits).toContainText("900 left");
  await expect(limits.getByRole("meter")).toHaveCount(1);
});

test("a limit is checked, saved, shown and removed in the settings", async ({ page }) => {
  await openReady(page, init());
  await openSettings(page);
  const field = page.getByRole("textbox", { name: "Monthly token limit for OpenAI" });
  const form = page.getByRole("form", { name: "Monthly token limit for OpenAI" });
  await field.fill("lots");
  await field.press("Enter");
  await expect(form.getByRole("alert")).toContainText("Enter a whole number of tokens");
  expect(await callsOf(page, "set_usage_limit")).toEqual([]);

  await field.fill("1.5M");
  await page.getByRole("button", { name: "Save the limit for OpenAI" }).click();
  await expect(page.getByText("The limit for OpenAI was saved.")).toBeVisible();
  await expect(form).toContainText("401k of 1.5M tokens, 27%");
  // What the limit cannot know is said next to it.
  await expect(form).toContainText("2 requests without token counts are not included");
  await expect(field).toHaveValue("1500000");

  await page.getByRole("button", { name: "Remove the limit for OpenAI" }).click();
  await expect(form.getByRole("meter")).toHaveCount(0);
  expect((await callsOf(page, "set_usage_limit")).map((c) => c.args)).toEqual([
    { providerId: "openai", monthlyTokens: 1_500_000 },
    { providerId: "openai", monthlyTokens: null },
  ]);
});

test("settings list every model, ask for credit only on click, and delete the counts after a question", async ({ page }) => {
  await openReady(page, init());
  await openSettings(page);
  const models = page.getByRole("region", { name: "Tokens by model" });
  await expect(models.getByRole("row").nth(1)).toContainText("400,000");
  await expect(models).toContainText("1,200 from cache · 2 without counts · cost 1.25 (as reported)");
  await models.getByRole("radio", { name: "Today" }).check({ force: true });
  await expect(models.getByRole("row")).toHaveCount(2);

  expect(await callsOf(page, "provider_account")).toEqual([]);
  await page.getByRole("button", { name: "Check credit at OpenAI" }).click();
  await expect(page.getByRole("group", { name: "OpenAI" })).toContainText("7.50 USD left · limit 10.00 USD · 2.50 USD this month");

  await page.getByRole("button", { name: "Delete counts" }).click();
  await expect(page.getByRole("button", { name: "Cancel" })).toBeFocused();
  expect(await callsOf(page, "clear_usage")).toEqual([]);
  await page.getByRole("alertdialog").getByRole("button", { name: "Delete counts" }).click();
  await expect(page.getByText("The counts were deleted.")).toBeVisible();
  await expect(models).toContainText("Nothing counted yet.");
});

test("a used-up limit is explained in the chat and leads to the setting", async ({ page }) => {
  await openReady(page, { ...init(), chat: [{ error: providerError("monthlyLimit", "raw text") }] });
  await send(page, "Hello");
  const alert = page.getByRole("article").getByRole("alert");
  await expect(alert).toContainText("Your monthly limit for this provider is used up");
  await expect(alert).not.toContainText("raw text");
  await alert.getByRole("button", { name: "Change the limit" }).click();
  await expect(page.getByRole("tab", { name: "Usage" })).toHaveAttribute("aria-selected", "true");
});

for (const locale of ["en-US", "de-DE"]) {
  test.describe(locale, () => {
    test.use({ locale, viewport: { width: 420, height: 560 } });
    test("panel and settings fit a narrow window", async ({ page }) => {
      await openApp(page, init());
      await page.getByRole("button", { name: /^(Usage|Nutzung):/ }).click();
      const dialog = page.getByRole("dialog", { name: /Usage|Nutzung/ });
      await expect(dialog.getByRole("table")).toBeVisible();
      const overflow = (selector: string) =>
        page.locator(selector).evaluate((el) => el.scrollWidth - el.clientWidth);
      expect(await overflow("[role=dialog]")).toBeLessThanOrEqual(0);
      await dialog.getByRole("button", { name: /See all|Alles anzeigen/ }).click();
      await expect(page.getByRole("radiogroup", { name: /Period|Zeitraum/ })).toBeVisible();
      expect(await overflow("[role=tabpanel]")).toBeLessThanOrEqual(0);
    });
  });
}
