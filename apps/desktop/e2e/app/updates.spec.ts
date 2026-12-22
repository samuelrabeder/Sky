import { expect, test, type Page } from "@playwright/test";
import type { UpdateStatus } from "../../src/lib/updates";
import { openReady, setScenario } from "./harness";

// Settings > Updates against scripted update commands. The real updater is covered by the
// end-to-end steps in docs/DISTRIBUTION.md.

const STATUS: UpdateStatus = {
  currentVersion: "0.1.0",
  runningChannel: "stable",
  channel: "stable",
  autoCheck: false,
  source: "appImage",
  policy: { kind: "inApp" },
  canCheck: true,
  unavailableReason: null,
  launch: { kind: "normal" },
  // A check from an earlier run: its time is known, its result is not.
  lastCheckAt: 1_700_000_000,
  available: null,
  rollbackTarget: null,
  progress: { phase: "idle", downloaded: 0, total: null },
  history: [],
  warnings: [],
};

const upToDate = (page: Page) => page.getByText(/is up to date/);
const checkNow = (page: Page) => page.getByRole("button", { name: "Check now" });

test.beforeEach(async ({ page }) => {
  await page.setViewportSize({ width: 420, height: 560 });
  await openReady(page, { updates: STATUS });
  await page.getByRole("button", { name: "Settings" }).click();
  await page.getByRole("tab", { name: "Updates" }).click();
  await expect(checkNow(page)).toBeEnabled();
});

test("\"up to date\" appears only after a check in this view", async ({ page }) => {
  await expect(page.getByText("installed as AppImage")).toBeVisible();
  await expect(upToDate(page)).toHaveCount(0);
  await checkNow(page).click();
  await expect(upToDate(page)).toHaveText("Sky is up to date on the stable channel.");
});

test("\"up to date\" is not claimed for a channel that was not checked", async ({ page }) => {
  await checkNow(page).click();
  await expect(upToDate(page)).toBeVisible();
  await page.getByLabel("Release channel").selectOption("beta");
  await expect(page.getByLabel("Release channel")).toHaveValue("beta");
  await expect(checkNow(page)).toBeEnabled();
  await expect(upToDate(page)).toHaveCount(0);
  await checkNow(page).click();
  await expect(upToDate(page)).toHaveText("Sky is up to date on the beta channel.");
});

test("a failed check withdraws \"up to date\" and shows the error", async ({ page }) => {
  await checkNow(page).click();
  await expect(upToDate(page)).toBeVisible();
  await setScenario(page, { failOnce: { update_check: { code: "unreachable", message: "The update server did not answer." } } });
  await checkNow(page).click();
  await expect(page.getByText("The update server did not answer.")).toBeVisible();
  await expect(upToDate(page)).toHaveCount(0);
});
