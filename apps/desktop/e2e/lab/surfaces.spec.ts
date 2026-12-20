import { axeViolations, expect, openLab, test } from "./helpers";

// Every surface x variant x theme: renders without errors, has no horizontal overflow in its
// frame and has no axe violations. The list is read from the lab itself so a new surface is
// covered without editing this file.
const surfaces: { id: string; variants: string[] }[] = [
  { id: "compact", variants: ["conversation", "empty", "thinking", "streaming", "offline", "no-model", "loading", "error", "long-message", "huge-code", "remote"] },
  { id: "expanded", variants: ["conversation", "empty", "streaming"] },
  { id: "history", variants: ["list", "empty"] },
  { id: "selector", variants: ["default"] },
  { id: "providers", variants: ["default"] },
  { id: "library", variants: ["list", "empty"] },
  { id: "downloads", variants: ["mixed", "empty"] },
  { id: "voice", variants: ["idle", "listening", "denied"] },
  { id: "screen", variants: ["choose", "sharing"] },
  { id: "agent", variants: ["running", "stopped"] },
  { id: "permission", variants: ["medium", "high", "low"] },
  { id: "memory", variants: ["list", "empty"] },
  { id: "settings", variants: ["default"] },
  { id: "shortcuts", variants: ["default"] },
  { id: "hardware", variants: ["normal", "high", "no-gpu"] },
  { id: "onboarding", variants: ["detected", "none"] },
  { id: "updates", variants: ["idle", "available", "downloading", "ready", "error"] },
];

test("the spec list matches the lab's surface list", async ({ page }) => {
  await page.goto("/lab.html");
  const links = await page.getByRole("navigation", { name: "Surfaces" }).getByRole("link").count();
  expect(links).toBe(surfaces.length);
});

for (const s of surfaces) {
  for (const variant of s.variants) {
    for (const theme of ["light", "dark"] as const) {
      test(`${s.id}/${variant} (${theme}): renders, fits its frame, passes axe`, async ({ page, problems }) => {
        const frame = await openLab(page, s.id, { variant, theme });
        await expect(frame).toBeVisible();
        expect(await frame.evaluate((el) => el.scrollWidth - el.clientWidth), "horizontal overflow of the frame").toBeLessThanOrEqual(0);
        expect(await axeViolations(page)).toEqual([]);
        expect(problems).toEqual([]);
      });
    }
  }
}
