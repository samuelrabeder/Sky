import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";
import { OPENAI, model, openApp, openReady, providerError, replies, send, stream } from "./harness";

test.use({ viewport: { width: 420, height: 560 } });

const REPLY = [
  "## Result\n\nSome **bold** text, `inline code` and a [link](https://example.invalid).\n\n",
  "| A | B |\n|---|---|\n| 1 | 2 |\n\n```ts\nconst x = 1;\n```\n\n- [x] done\n- [ ] open\n",
];

async function violations(page: Page): Promise<string[]> {
  // Animations finish first so colours are measured in their final state.
  await page.waitForTimeout(250);
  // @axe-core/playwright is typed against its own playwright-core copy, whose Page type lags
  // behind @playwright/test's; at runtime it is the same object.
  const axePage = page as unknown as ConstructorParameters<typeof AxeBuilder>[0]["page"];
  const results = await new AxeBuilder({ page: axePage }).withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"]).analyze();
  // Guard against a vacuous pass: axe must have checked something.
  if (results.passes.length === 0) throw new Error("axe checked nothing");
  return results.violations.flatMap((v) => v.nodes.map((n) => `${v.id}: ${n.target.join(" ")} — ${n.failureSummary?.split("\n")[1]?.trim() ?? ""}`));
}

for (const scheme of ["light", "dark"] as const) {
  test.describe(scheme, () => {
    test.beforeEach(async ({ page }) => {
      await page.emulateMedia({ colorScheme: scheme });
    });

    test("axe: chat with a reply, an error and the composer", async ({ page }) => {
      await openReady(page, {
        chatQueue: [stream(REPLY), [{ error: providerError("contextLength", "The conversation is too long.") }]],
      });
      await send(page, "Hello");
      await expect(replies(page).last().getByRole("button", { name: "Copy reply" })).toBeEnabled();
      await send(page, "More");
      await expect(page.getByRole("button", { name: "Start a new chat" })).toBeVisible();
      expect(await violations(page)).toEqual([]);
    });

    test("axe: empty state and unavailable provider", async ({ page }) => {
      await openApp(page, { status: { ollama: { state: "unavailable", reason: "connection refused" } } });
      await expect(page.getByText("Ollama is not running")).toBeVisible();
      expect(await violations(page)).toEqual([]);
    });

    test("axe: settings, every section", async ({ page }) => {
      await openReady(page, {
        memory: { enabled: true, backups: 1, entries: [{ content: "A" }, { content: "B" }], conflicts: [[0, 1]] },
      });
      await page.getByRole("button", { name: "Settings" }).click();
      for (const name of ["General", "Providers", "Models", "Usage", "Voice", "Memory", "Tools"]) {
        await page.getByRole("tab", { name }).click();
        await expect(page.getByRole("tab", { name })).toHaveAttribute("aria-selected", "true");
        await page.waitForLoadState("networkidle");
        expect(await violations(page), name).toEqual([]);
      }
    });

    test("axe: model picker open with a remote provider", async ({ page }) => {
      await openReady(page, {
        providers: [
          {
            id: "ollama",
            name: "Ollama",
            kind: "local",
            endpoint: "http://127.0.0.1:11434",
            preset: "ollama",
            requiresApiKey: false,
            hasApiKey: false,
            removable: false,
            canManageModels: true,
            endpointLocked: false,
            insecureTransport: false,
          },
          OPENAI,
        ],
        models: {
          ollama: [
            model("local-model", { parameterSize: "3B", capabilities: { ...model("x").capabilities, toolCalling: true, vision: true } }),
            model("other-model"),
          ],
          openai: [model("gpt-test")],
        },
      });
      await page.getByRole("button", { name: /^Provider and model:/ }).click();
      await expect(page.getByRole("dialog", { name: "Choose provider and model" })).toBeVisible();
      expect(await violations(page)).toEqual([]);
    });
  });
}
