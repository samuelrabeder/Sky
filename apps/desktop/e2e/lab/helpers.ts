import AxeBuilder from "@axe-core/playwright";
import { expect, test as base, type Page } from "@playwright/test";

export interface LabOptions {
  variant?: string;
  theme?: "light" | "dark" | "system";
  frame?: "compact" | "narrow" | "expanded" | "wide";
  scale?: number;
}

/** Console errors and uncaught exceptions collected for the current test. */
export const test = base.extend<{ problems: string[] }>({
  problems: async ({ page }, provide) => {
    const problems: string[] = [];
    page.on("console", (m) => {
      if (m.type() === "error") problems.push(`console: ${m.text()}`);
    });
    page.on("pageerror", (e) => problems.push(`pageerror: ${e.message}`));
    await provide(problems);
    expect(problems, "no console errors or exceptions").toEqual([]);
  },
});

export { expect };

export async function openLab(page: Page, surface: string, o: LabOptions = {}) {
  const q = new URLSearchParams();
  if (o.variant) q.set("variant", o.variant);
  if (o.theme && o.theme !== "system") q.set("theme", o.theme);
  if (o.frame) q.set("frame", o.frame);
  if (o.scale && o.scale !== 1) q.set("scale", String(o.scale));
  await page.goto(`/lab.html#/${surface}${q.size ? `?${q.toString()}` : ""}`);
  // Hash-only navigations reuse the document; make sure the new route is rendered.
  await page.reload();
  await expect(page.getByTestId("frame")).toBeVisible();
  return page.getByTestId("frame");
}

/**
 * Runs axe on the stage (the frame and anything portalled to <body>, such as menus and dialogs),
 * not on the lab's own chrome. WCAG 2.0/2.1 A and AA plus 2.2 AA.
 */
export async function axeViolations(page: Page) {
  // @axe-core/playwright ships its own playwright-core, so its Page type differs from ours.
  const axePage = page as unknown as ConstructorParameters<typeof AxeBuilder>[0]["page"];
  const results = await new AxeBuilder({ page: axePage })
    .include('[data-testid="frame"]')
    .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
    .analyze();
  return results.violations.map((v) => `${v.id}: ${v.help} (${v.nodes.map((n) => n.target.join(" ")).join(" | ")})`);
}

/** Horizontal overflow of an element that should never scroll sideways. */
export async function overflowX(page: Page, selector: string): Promise<number> {
  return page.locator(selector).first().evaluate((el) => el.scrollWidth - el.clientWidth);
}
