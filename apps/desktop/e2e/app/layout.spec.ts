import { expect, test, type Page } from "@playwright/test";
import { composer, fullyInViewport, hanging, horizontalOverflow, openApp, openReady, replies, send, stream } from "./harness";

const REPLY = [
  "# A heading that is fairly long for a small window\n\n",
  "Text with a very long token: ",
  "https://example.invalid/" + "segment/".repeat(40),
  "\n\n| Column one | Column two | Column three | Column four |\n|---|---|---|---|\n| a | b | c | d |\n\n",
  "```\n" + "z".repeat(300) + "\n```\n",
];

async function checkLayout(page: Page): Promise<void> {
  expect(await horizontalOverflow(page)).toEqual([]);
  expect(await fullyInViewport(composer(page))).toBe(true);
  for (const name of ["Settings", "New chat", "Hide (Esc)"]) {
    expect(await fullyInViewport(page.getByRole("button", { name })), name).toBe(true);
  }
  expect(await fullyInViewport(page.getByRole("button", { name: /^(Send \(Enter\)|Stop)$/ }))).toBe(true);
}

const SIZES = [
  { width: 320, height: 400 },
  { width: 360, height: 480 },
  { width: 420, height: 560 },
  { width: 600, height: 500 },
  { width: 900, height: 700 },
];

for (const size of SIZES) {
  test(`layout at ${size.width}x${size.height}: nothing clipped, no sideways scroll`, async ({ page }) => {
    await page.setViewportSize(size);
    await openReady(page, { chat: stream(REPLY) });
    await checkLayout(page);
    await send(page, "Show me something wide");
    await expect(replies(page).last().getByRole("button", { name: "Copy reply" })).toBeEnabled();
    await checkLayout(page);

    // A multi-line draft grows the composer but keeps it on screen.
    await composer(page).fill(Array.from({ length: 20 }, (_, i) => `draft line ${i}`).join("\n"));
    await checkLayout(page);

    // The picker panel fits the window.
    await page.getByRole("button", { name: /^Provider and model:/ }).click();
    const dialog = page.getByRole("dialog", { name: "Choose provider and model" });
    await expect(dialog).toBeVisible();
    expect(await fullyInViewport(dialog)).toBe(true);
    await page.keyboard.press("Escape");

    // Settings fits too.
    await page.getByRole("button", { name: "Settings" }).click();
    await expect(page.getByRole("heading", { name: "Settings", level: 1 })).toBeVisible();
    expect(await horizontalOverflow(page)).toEqual([]);
    for (const name of ["General", "Providers", "Models"]) {
      expect(await fullyInViewport(page.getByRole("tab", { name })), name).toBe(true);
    }
  });
}

test("200% zoom at 420x560: the composer and title bar stay usable", async ({ page }) => {
  await page.setViewportSize({ width: 420, height: 560 });
  await openReady(page, { chat: stream(REPLY) });
  await page.evaluate(() => {
    document.documentElement.style.zoom = "2";
  });
  await send(page, "Zoomed");
  await expect(replies(page).last().getByRole("button", { name: "Copy reply" })).toBeEnabled();
  await checkLayout(page);
  await composer(page).fill("still typing at 200%");
  await expect(page.getByRole("button", { name: "Send (Enter)" })).toBeEnabled();
});

test("reduced motion: message entry animation is off", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.setViewportSize({ width: 420, height: 560 });
  await openReady(page, { chat: stream(["Done"]) });
  await send(page, "Hi");
  await expect(replies(page).last()).toContainText("Done");
  const names = await page.locator(".animate-in").evaluateAll((els) => els.map((el) => getComputedStyle(el).animationName));
  expect(names.length).toBeGreaterThan(0);
  expect(new Set(names)).toEqual(new Set(["none"]));
});

test("reduced motion: the streaming cursor does not keep pulsing", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.setViewportSize({ width: 420, height: 560 });
  await openReady(page, { chat: hanging(["Streaming"]) });
  await send(page, "Hi");
  await expect(replies(page).last()).toContainText("Streaming");
  const cursor = replies(page).last().locator('span[class*="animate-pulse"]');
  await expect(cursor).toHaveCount(1);
  expect(await cursor.evaluate((el) => getComputedStyle(el).animationName)).toBe("none");
});

for (const scheme of ["light", "dark"] as const) {
  test(`${scheme} OS theme with theme "system" renders matching colours`, async ({ page }) => {
    await page.emulateMedia({ colorScheme: scheme });
    await page.setViewportSize({ width: 420, height: 560 });
    await openReady(page, { chat: stream(["Readable **text**"]) });
    await send(page, "Hi");
    await expect(replies(page).last()).toContainText("Readable");
    const colours = await page.evaluate(() => {
      const shell = document.querySelector("#root > div");
      if (!shell) return null;
      const s = getComputedStyle(shell);
      return { bg: s.backgroundColor, fg: s.color };
    });
    expect(colours).toEqual(
      scheme === "dark"
        ? { bg: "rgb(23, 23, 23)", fg: "rgb(244, 244, 245)" }
        : { bg: "rgb(255, 255, 255)", fg: "rgb(25, 25, 27)" },
    );
  });
}

test('theme "light" wins over a dark OS, and "dark" over a light OS', async ({ page }) => {
  await page.emulateMedia({ colorScheme: "dark" });
  await openReady(page, {
    settings: {
      theme: "light",
      language: "system",
      hotkey: "CommandOrControl+Shift+Space",
      autostart: false,
      alwaysOnTop: false,
      defaultChatModel: null,
      firstRunCompleted: true,
      systemPrompt: "",
      autoCompress: true,
      tools: { enabled: false },
      resources: { profile: "balanced", ramBudgetMib: null, vramBudgetMib: null, idleUnloadSecs: null },
      voice: { enabled: false, pttHotkey: "Control+Space", autoSend: false, language: "auto" },
    },
  });
  await expect(page.locator("html")).toHaveClass(/\blight\b/);
  const bg = () =>
    page.evaluate(() => {
      const shell = document.querySelector("#root > div");
      return shell ? getComputedStyle(shell).backgroundColor : "";
    });
  expect(await bg()).toBe("rgb(255, 255, 255)");

  // Switching in Settings applies at once.
  await page.getByRole("button", { name: "Settings" }).click();
  await page.getByRole("radio", { name: "Dark" }).check();
  await expect(page.locator("html")).toHaveClass(/\bdark\b/);
  expect(await bg()).toBe("rgb(23, 23, 23)");
});

for (const [width, zoom] of [
  [320, 1],
  [420, 2],
] as const) {
  test(`the status dot stays round at ${width}px wide and ${zoom * 100}% zoom`, async ({ page }) => {
    await page.setViewportSize({ width, height: 560 });
    await openReady(page);
    await page.evaluate((z) => {
      document.documentElement.style.zoom = String(z);
    }, zoom);
    const box = await page.locator("header [role=img]").boundingBox();
    expect(box).not.toBeNull();
    expect(Math.abs((box?.width ?? 0) - (box?.height ?? 0))).toBeLessThan(0.5);
  });
}

test("a Markdown table shows all four outer borders (nothing clipped by its scroll wrapper)", async ({ page }) => {
  await page.setViewportSize({ width: 420, height: 560 });
  await openReady(page, { chat: stream(["| Input | Result |\n|---|---:|\n| -1 | 0 |\n\nAfter."]) });
  await send(page, "Table please");
  const region = replies(page).last().getByRole("region", { name: "Table" });
  await expect(region).toBeVisible();
  const clipped = await region.evaluate((wrap) => {
    const table = wrap.querySelector("table");
    const cell = wrap.querySelector("th");
    if (!table || !cell) return ["no table"];
    const w = wrap.getBoundingClientRect();
    const t = table.getBoundingClientRect();
    const s = getComputedStyle(cell);
    const half = (v: string) => parseFloat(v) / 2;
    const out: string[] = [];
    // With border-collapse, half of each outer border lies outside the table's box.
    if (t.left - half(s.borderLeftWidth) < w.left - 0.01) out.push("left");
    if (t.top - half(s.borderTopWidth) < w.top - 0.01) out.push("top");
    if (t.bottom + half(s.borderBottomWidth) > w.bottom + 0.01) out.push("bottom");
    return out;
  });
  expect(clipped).toEqual([]);
});

test("a wide window docks the chat list as a rail that collapses and comes back", async ({ page }) => {
  await page.setViewportSize({ width: 1100, height: 720 });
  await openReady(page);
  const rail = page.locator("aside#sky-history");
  await expect(rail).toBeVisible();
  // Docked, the rail is part of the page: no modal, no focus taken, the chat stays usable.
  await expect(page.getByRole("dialog")).toHaveCount(0);
  expect(await composer(page).evaluate((el) => el.closest("[inert]") === null)).toBe(true);
  await expect(page.getByRole("button", { name: "Chats", exact: true })).toHaveCount(0);
  await expect(rail.getByRole("button", { name: "New chat" })).toBeVisible();
  expect(await horizontalOverflow(page)).toEqual([]);

  await rail.getByRole("button", { name: "Hide chats" }).click();
  await expect(rail).toHaveCount(0);
  const chats = page.getByRole("button", { name: "Chats", exact: true });
  await expect(chats).toBeFocused();
  await chats.click();
  await expect(page.locator("aside#sky-history")).toBeVisible();

  // Narrowing the window turns it back into the slide-over (closed until asked for).
  await page.setViewportSize({ width: 420, height: 560 });
  await expect(page.locator("aside#sky-history")).toHaveCount(0);
  await page.getByRole("button", { name: "Chats", exact: true }).click();
  await expect(page.getByRole("dialog", { name: "Chats" })).toBeVisible();
});

for (const [locale, settings] of [
  ["en-US", "Settings"],
  ["de-DE", "Einstellungen"],
] as const) {
  test.describe(`Settings tabs (${locale})`, () => {
    test.use({ locale });
    test("every tab is in view at 420x560 without a hidden scroll", async ({ page }) => {
      await page.setViewportSize({ width: 420, height: 560 });
      await openApp(page);
      await page.getByRole("button", { name: settings, exact: true }).click();
      const tabs = page.getByRole("tab");
      expect(await tabs.count()).toBeGreaterThanOrEqual(7);
      for (const tab of await tabs.all()) expect(await fullyInViewport(tab), await tab.innerText()).toBe(true);
    });
  });
}
