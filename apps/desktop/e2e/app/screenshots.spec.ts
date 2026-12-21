import { mkdirSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { expect, test, type Page } from "@playwright/test";
import { OPENAI, model, openApp, openReady, providerError, replies, send, stream } from "./harness";

// Real screenshots of the unmodified App against the fake backend, for docs/assets/qa/.
// Opt-in, because they overwrite tracked files: SKY_QA_SCREENSHOTS=1 npx playwright test e2e/app/screenshots.spec.ts
const OUT = fileURLToPath(new URL("../../../../docs/assets/qa/", import.meta.url));

test.skip(!process.env.SKY_QA_SCREENSHOTS, "set SKY_QA_SCREENSHOTS=1 to refresh docs/assets/qa");
test.use({ viewport: { width: 420, height: 560 }, deviceScaleFactor: 2 });

const REPLY = [
  "Here is a small helper:\n\n",
  "```ts\nexport function clamp(n: number, lo: number, hi: number): number {\n  return Math.min(hi, Math.max(lo, n));\n}\n```\n\n",
  "It **never** returns a value outside `[lo, hi]`.\n\n| Input | Result |\n|---|---:|\n| -1 | 0 |\n| 5 | 5 |\n| 12 | 10 |\n",
];

const PROVIDERS = [
  {
    id: "ollama",
    name: "Ollama",
    kind: "local" as const,
    endpoint: "http://127.0.0.1:11434",
    preset: "ollama" as const,
    requiresApiKey: false,
    hasApiKey: false,
    removable: false,
    canManageModels: true,
    endpointLocked: false,
    insecureTransport: false,
  },
  OPENAI,
];

async function shoot(page: Page, name: string): Promise<void> {
  mkdirSync(OUT, { recursive: true });
  await page.waitForTimeout(300); // entry animations end
  await page.screenshot({ path: `${OUT}${name}.png` });
}

for (const scheme of ["light", "dark"] as const) {
  test(`wide window screenshots (${scheme})`, async ({ page }) => {
    // Sky v6 layout in a full-size window: chat list docked as a rail, a centred reading column.
    await page.setViewportSize({ width: 1280, height: 800 });
    await page.emulateMedia({ colorScheme: scheme });
    await openReady(page, { providers: PROVIDERS, chat: stream(REPLY, 30, 120) });
    await shoot(page, `app-wide-empty-${scheme}`);
    await send(page, "Write a clamp function in TypeScript");
    await expect(replies(page).last().getByRole("button", { name: "Copy reply" })).toBeEnabled();
    await page.locator("main, body").first().click({ position: { x: 700, y: 120 } });
    await shoot(page, `app-wide-chat-${scheme}`);
    await page.getByRole("button", { name: "Settings" }).click();
    await expect(page.getByRole("dialog", { name: "Settings" })).toBeVisible();
    await shoot(page, `app-wide-settings-${scheme}`);
  });
}

for (const scheme of ["light", "dark"] as const) {
  test(`screenshots (${scheme})`, async ({ page }) => {
    await page.emulateMedia({ colorScheme: scheme });
    await openReady(page, {
      providers: PROVIDERS,
      models: {
        ollama: [
          model("llama-small:3b", { parameterSize: "3B", capabilities: { ...model("x").capabilities, toolCalling: true, contextWindow: 131072 } }),
          model("vision:7b", { parameterSize: "7B", capabilities: { ...model("x").capabilities, vision: true } }),
        ],
        openai: [model("gpt-test")],
      },
      chat: stream(REPLY, 30, 120),
    });
    await shoot(page, `app-empty-${scheme}`);

    await send(page, "Write a clamp function in TypeScript");
    await expect(replies(page).last().getByRole("button", { name: "Copy reply" })).toBeEnabled();
    await page.locator("body").click({ position: { x: 5, y: 300 } });
    await shoot(page, `app-chat-streamed-${scheme}`);

    await page.getByRole("button", { name: /^Provider and model:/ }).click();
    await expect(page.getByRole("dialog", { name: "Choose provider and model" })).toBeVisible();
    await shoot(page, `app-picker-open-${scheme}`);
    await page.keyboard.press("Escape");

    await page.getByRole("button", { name: "Settings" }).click();
    await expect(page.getByRole("heading", { name: "Settings", level: 1 })).toBeVisible();
    await shoot(page, `app-settings-general-${scheme}`);
  });

  test(`error screenshots (${scheme})`, async ({ page }) => {
    await page.emulateMedia({ colorScheme: scheme });
    await openApp(page, { status: { ollama: { state: "unavailable", reason: "error sending request: connection refused" } } });
    await expect(page.getByText("Ollama is not running")).toBeVisible();
    await shoot(page, `app-ollama-not-running-${scheme}`);

    // A fresh load with a working provider (the later init script wins).
    await openReady(page, {
      chatQueue: [
        stream(["The first answer."]),
        [
          { delay: 10, event: { type: "delta", content: "Half an answer" } },
          { delay: 30, error: providerError("contextLength", "The conversation is longer than this model's context window.") },
        ],
      ],
    });
    await send(page, "First question");
    await expect(replies(page).last()).toContainText("The first answer.");
    await send(page, "Second question");
    await expect(page.getByRole("button", { name: "Start a new chat" })).toBeVisible();
    await page.locator("body").click({ position: { x: 5, y: 300 } });
    await shoot(page, `app-error-context-length-${scheme}`);
  });
}
