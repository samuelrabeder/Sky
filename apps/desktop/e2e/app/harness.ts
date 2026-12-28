import AxeBuilder from "@axe-core/playwright";
import { expect, type Locator, type Page } from "@playwright/test";
import type { ChatStep, RecordedCall, Scenario } from "../../src/lab/harness/backend";
import type { ChatMessage, ModelInfo, ProviderEntry, ProviderError } from "../../src/lib/types";

// Helpers for the specs that drive the real App (harness.html) against the fake backend in
// src/lab/harness/backend.ts.

export type { ChatStep, Scenario };

/** Opens the app with a scenario that is in place before the first IPC call. */
export async function openApp(page: Page, init: Partial<Scenario> = {}): Promise<void> {
  await page.addInitScript((scenario) => {
    window.__skyMockInit = scenario;
  }, init);
  await page.goto("/harness.html");
}

/** Opens the app and waits until a message can be typed. */
export async function openReady(page: Page, init: Partial<Scenario> = {}): Promise<void> {
  await openApp(page, init);
  await expect(composer(page)).toBeEnabled();
  await expect(composer(page)).toHaveAttribute("placeholder", /^Message Sky/);
}

export const composer = (page: Page): Locator => page.getByRole("textbox", { name: "Message" });
export const conversation = (page: Page): Locator => page.getByRole("log", { name: "Conversation" });
export const replies = (page: Page): Locator => page.getByRole("article", { name: "Sky's reply" });
export const userMessages = (page: Page): Locator => page.getByRole("article", { name: "Your message" });

/** Types a message and presses Enter. */
export async function send(page: Page, text: string): Promise<void> {
  await composer(page).fill(text);
  await composer(page).press("Enter");
}

/** Changes the running scenario. */
export async function setScenario(page: Page, patch: Partial<Scenario>): Promise<void> {
  await page.evaluate((p) => {
    const mock = window.__skyMock;
    if (!mock) throw new Error("fake backend missing");
    mock.set(p);
  }, patch);
}

/** Calls the fake backend received for one command, in order. */
export async function callsOf(page: Page, cmd: string): Promise<RecordedCall[]> {
  return page.evaluate((c) => {
    const mock = window.__skyMock;
    if (!mock) throw new Error("fake backend missing");
    return mock.callsOf(c);
  }, cmd);
}

export interface RecordedChat {
  requestId: string;
  providerId: string;
  request: { model: string; messages: ChatMessage[]; think?: boolean };
  options: { tools: boolean; tainted: boolean; memoryTokens?: number };
}

/** The arguments of every `chat` call so far. */
export async function chatCalls(page: Page): Promise<RecordedChat[]> {
  return (await callsOf(page, "chat")).map((c) => c.args as RecordedChat);
}

/** A reply streamed in `chunks`, `delay` ms apart, followed by `done`. */
export function stream(chunks: string[], delay = 15, completionTokens: number | null = null): ChatStep[] {
  return [
    ...chunks.map((content): ChatStep => ({ delay, event: { type: "delta", content } })),
    {
      delay,
      event: {
        type: "done",
        finishReason: "stop",
        usage:
          completionTokens === null
            ? null
            : { promptTokens: 10, completionTokens, totalDurationMs: 2000, evalDurationMs: 1000 },
      },
    },
  ];
}

/** Some deltas, then nothing until the request is cancelled. */
export function hanging(chunks: string[], delay = 15): ChatStep[] {
  return [...chunks.map((content): ChatStep => ({ delay, event: { type: "delta", content } })), { hang: true }];
}

export function providerError(code: ProviderError["code"], message: string, extra: Partial<ProviderError> = {}): ProviderError {
  return { code, message, ...extra };
}

export const OPENAI: ProviderEntry = {
  id: "openai",
  name: "OpenAI",
  kind: "remote",
  endpoint: "https://api.openai.com/v1",
  preset: "openai",
  requiresApiKey: true,
  hasApiKey: true,
  removable: true,
  canManageModels: false,
  endpointLocked: false,
  insecureTransport: false,
};

export function model(id: string, patch: Partial<ModelInfo> = {}): ModelInfo {
  return {
    id,
    displayName: id,
    sizeBytes: null,
    family: null,
    parameterSize: null,
    quantization: null,
    capabilities: {
      streaming: true,
      vision: null,
      audioInput: null,
      toolCalling: null,
      structuredOutput: null,
      reasoning: null,
      contextWindow: null,
      maxOutputTokens: null,
    },
    ...patch,
  };
}

/** Collects uncaught page errors so a spec can assert there were none. */
export function trackPageErrors(page: Page): string[] {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  return errors;
}

/** Whether any element overflows the window horizontally, or the log scrolls sideways. */
export async function horizontalOverflow(page: Page): Promise<string[]> {
  return page.evaluate(() => {
    const problems: string[] = [];
    const width = document.documentElement.clientWidth;
    if (document.documentElement.scrollWidth > width) {
      problems.push(`document scrollWidth ${document.documentElement.scrollWidth} > ${width}`);
    }
    const log = document.querySelector<HTMLElement>('[role="log"]');
    if (log && log.scrollWidth > log.clientWidth + 1) {
      problems.push(`conversation scrolls sideways: ${log.scrollWidth} > ${log.clientWidth}`);
    }
    return problems;
  });
}

/** Whether `locator` lies completely inside the viewport (as laid out, in CSS pixels). */
export async function fullyInViewport(locator: Locator): Promise<boolean> {
  return locator.evaluate((el) => {
    const r = el.getBoundingClientRect();
    // Rects are in viewport pixels, CSS zoom included.
    const w = window.innerWidth;
    const h = window.innerHeight;
    return r.width > 0 && r.height > 0 && r.left >= -0.5 && r.top >= -0.5 && r.right <= w + 0.5 && r.bottom <= h + 0.5;
  });
}

/** What axe finds on the page (WCAG 2.2, levels A and AA). */
export async function violations(page: Page): Promise<string[]> {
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
