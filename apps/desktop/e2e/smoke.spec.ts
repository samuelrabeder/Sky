import { expect, test } from "@playwright/test";

test("lab renders the first surface", async ({ page }) => {
  await page.goto("/lab.html");
  await expect(page.getByRole("heading", { name: "Sky UI lab" })).toBeVisible();
});
