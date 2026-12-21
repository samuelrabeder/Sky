import { expect, test, type Page } from "@playwright/test";
import { composer, horizontalOverflow, openApp, openReady, stream } from "./harness";

// V6-2: German and English. The harness runs in Chromium; the WebKitGTK window is not covered here.

const germanComposer = (page: Page) => page.getByRole("textbox", { name: "Nachricht" });

async function germanChat(page: Page): Promise<void> {
  await expect(page.locator("html")).toHaveAttribute("lang", "de");
  await expect(germanComposer(page)).toBeEnabled();
  await expect(germanComposer(page)).toHaveAttribute("placeholder", /^Nachricht an Sky/);
  for (const name of ["Einstellungen", "Neuer Chat", "Ausblenden (Esc)", "Senden (Enter)"]) {
    await expect(page.getByRole("button", { name, exact: true })).toBeVisible();
  }
}

test.describe("system language German", () => {
  test.use({ locale: "de-DE" });

  for (const size of [
    { width: 320, height: 400 },
    { width: 420, height: 560 },
    { width: 1100, height: 720 },
  ]) {
    test(`renders German without overflow at ${size.width}x${size.height}`, async ({ page }) => {
      await page.setViewportSize(size);
      await openApp(page, { chat: stream(["Eine **Antwort**"]) });
      await germanChat(page);
      await germanComposer(page).fill("Hallo");
      await germanComposer(page).press("Enter");
      await expect(page.getByRole("article", { name: "Antwort von Sky" }).getByRole("button", { name: "Antwort kopieren" })).toBeEnabled();
      expect(await horizontalOverflow(page)).toEqual([]);

      // The Settings overlay in German: every section tab and the dialog fit.
      await page.getByRole("button", { name: "Einstellungen", exact: true }).click();
      const dialog = page.getByRole("dialog", { name: "Einstellungen" });
      await expect(dialog).toBeVisible();
      for (const tab of ["Allgemein", "Anbieter", "Modelle", "Ressourcen", "Berechtigungen", "Updates"]) {
        await page.getByRole("tab", { name: tab }).click();
        await expect(page.getByRole("tab", { name: tab })).toHaveAttribute("aria-selected", "true");
        expect(await page.getByRole("tabpanel").evaluate((el) => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(0);
      }
      expect(await horizontalOverflow(page)).toEqual([]);
    });
  }
});

test("switching the language in Settings applies at once and is saved", async ({ page }) => {
  await page.setViewportSize({ width: 420, height: 560 });
  await openReady(page);
  await expect(page.locator("html")).toHaveAttribute("lang", "en");
  await page.getByRole("button", { name: "Settings" }).click();
  await page.getByRole("radio", { name: "Deutsch" }).check();
  await expect(page.getByRole("heading", { name: "Einstellungen", level: 1 })).toBeVisible();
  await expect(page.locator("html")).toHaveAttribute("lang", "de");
  await expect(page.getByRole("tab", { name: "Allgemein" })).toBeVisible();
  await page.getByRole("button", { name: "Zurück zum Chat" }).click();
  await germanChat(page);
  // Mirrored for the next start, so the first paint is German too.
  expect(await page.evaluate(() => localStorage.getItem("sky.language"))).toBe("de");

  // Back to English.
  await page.getByRole("button", { name: "Einstellungen", exact: true }).click();
  await page.getByRole("radio", { name: "English" }).check();
  await expect(page.getByRole("heading", { name: "Settings", level: 1 })).toBeVisible();
  await page.getByRole("button", { name: "Back to chat" }).click();
  await expect(composer(page)).toHaveAttribute("placeholder", /^Message Sky/);
});
