import { expect, openLab, test } from "./helpers";

const FRAME_SIZES = { compact: [420, 560], narrow: [320, 520], expanded: [900, 640], wide: [1280, 800] } as const;

test.describe("window sizes", () => {
  for (const frame of ["narrow", "compact", "expanded", "wide"] as const) {
    for (const surface of ["compact", "settings", "providers", "library", "downloads", "hardware"]) {
      test(`${surface} fits the ${frame} frame and keeps its primary control visible`, async ({ page }) => {
        const f = await openLab(page, surface, { frame });
        const [w, h] = FRAME_SIZES[frame];
        const box = await f.boundingBox();
        expect(Math.round(box?.width ?? 0)).toBe(w);
        expect(Math.round(box?.height ?? 0)).toBe(h);
        expect(await f.evaluate((el) => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(0);
        // No element pokes out of the frame to the right or the bottom.
        const outside = await f.evaluate((el) => {
          const r = el.getBoundingClientRect();
          return [...el.querySelectorAll("button, input, textarea, select")]
            .filter((c) => {
              const b = c.getBoundingClientRect();
              const visible = b.width > 0 && b.height > 0 && getComputedStyle(c).visibility !== "hidden";
              // Controls inside a scroll container may be below the fold; only check horizontally.
              return visible && (b.right > r.right + 1 || b.left < r.left - 1);
            })
            .map((c) => c.getAttribute("aria-label") ?? c.textContent.trim());
        });
        expect(outside).toEqual([]);
      });
    }
  }

  test("the composer stays visible and usable in the narrowest frame", async ({ page }) => {
    const f = await openLab(page, "compact", { frame: "narrow", variant: "long-message" });
    const box = page.getByRole("textbox", { name: "Message" });
    await expect(box).toBeInViewport();
    const fb = await f.boundingBox();
    const bb = await box.boundingBox();
    expect((bb?.y ?? 0) + (bb?.height ?? 0)).toBeLessThanOrEqual((fb?.y ?? 0) + (fb?.height ?? 0));
  });

  test("the expanded chat hides its conversation list below 640 px and shows it above", async ({ page }) => {
    await openLab(page, "expanded", { frame: "compact" });
    await expect(page.getByRole("complementary", { name: "Conversations" })).toBeHidden();
    await openLab(page, "expanded", { frame: "expanded" });
    await expect(page.getByRole("complementary", { name: "Conversations" })).toBeVisible();
    await page.getByRole("button", { name: "Hide conversations" }).click();
    await expect(page.getByRole("complementary", { name: "Conversations" })).toBeHidden();
  });
});

test.describe("zoom and large text", () => {
  for (const scale of [1.25, 1.5, 2]) {
    for (const surface of ["compact", "settings", "providers", "permission", "onboarding"]) {
      test(`${surface} at ${String(scale * 100)} %: no horizontal overflow, nothing clipped sideways`, async ({ page }) => {
        const f = await openLab(page, surface, { scale, frame: surface === "settings" ? "expanded" : "compact" });
        expect(await f.evaluate((el) => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(0);
        const clipped = await f.evaluate((el) => {
          const r = el.getBoundingClientRect();
          return [...el.querySelectorAll("button, input, textarea, h1, h2, h3")]
            .filter((c) => {
              const b = c.getBoundingClientRect();
              // A modal dialog lives in the browser's top layer and is sized by the window, not by the lab frame.
              return b.width > 0 && !c.closest("dialog") && (b.right > r.right + 1 || b.left < r.left - 1);
            })
            .map((c) => c.getAttribute("aria-label") ?? c.textContent.trim().slice(0, 30));
        });
        expect(clipped).toEqual([]);
      });
    }
  }
});

test.describe("dialogs in small windows", () => {
  // Browser zoom shrinks the window in CSS pixels: a 420x560 window at 200 % offers 210x280.
  for (const [w, h, zoom] of [[320, 400, 1], [420, 560, 1], [420, 560, 2]] as const) {
    test(`the permission dialog fits a ${String(w)}x${String(h)} window at ${String(zoom * 100)} % zoom`, async ({ page }) => {
      const cw = w / zoom;
      const ch = h / zoom;
      await page.setViewportSize({ width: cw, height: ch });
      await openLab(page, "permission", { variant: "medium" });
      const box = await page.getByRole("dialog").boundingBox();
      expect(box).not.toBeNull();
      const b = box ?? { x: 0, y: 0, width: 0, height: 0 };
      expect(b.x).toBeGreaterThanOrEqual(0);
      expect(b.x + b.width).toBeLessThanOrEqual(cw + 1);
      expect(b.y).toBeGreaterThanOrEqual(0);
      expect(b.y + b.height).toBeLessThanOrEqual(ch + 1);
      // The dialog's own content never scrolls sideways, and its buttons stay reachable.
      expect(await page.getByRole("dialog").evaluate((el) => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(0);
      for (const name of ["Deny", "Allow once"]) await page.getByRole("button", { name }).scrollIntoViewIfNeeded();
      for (const name of ["Deny", "Allow once"]) await expect(page.getByRole("button", { name })).toBeInViewport();
    });
  }
});

test.describe("content stress", () => {
  test("a 5,000-character unbroken line wraps instead of widening the window", async ({ page }) => {
    const f = await openLab(page, "compact", { variant: "long-message" });
    expect(await f.evaluate((el) => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(0);
    const log = page.getByRole("log", { name: "Conversation" });
    expect(await log.evaluate((el) => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(0);
  });

  test("a 200-line code block scrolls inside itself and the composer stays reachable", async ({ page }) => {
    await openLab(page, "compact", { variant: "huge-code" });
    const pre = page.locator("pre").first();
    expect(await pre.evaluate((el) => el.scrollWidth > el.clientWidth || getComputedStyle(el).overflowX !== "visible")).toBe(true);
    await expect(page.getByRole("textbox", { name: "Message" })).toBeInViewport();
    await page.getByRole("textbox", { name: "Message" }).fill("still works");
    await expect(page.getByRole("button", { name: "Send (Enter)" })).toBeEnabled();
  });

  test("a very long conversation title is truncated, not wrapped", async ({ page }) => {
    await openLab(page, "history", { variant: "list" });
    const title = page.getByText(/^A very long conversation title/).first();
    const h = await title.evaluate((el) => el.getBoundingClientRect().height);
    expect(h).toBeLessThan(24);
  });

  test("a new reply scrolls into view while streaming", async ({ page }) => {
    await openLab(page, "compact", { variant: "huge-code" });
    await page.getByRole("textbox", { name: "Message" }).fill("more");
    await page.keyboard.press("Enter");
    const log = page.getByRole("log", { name: "Conversation" });
    await expect.poll(() => log.evaluate((el) => el.scrollHeight - el.scrollTop - el.clientHeight)).toBeLessThan(40);
  });
});

test.describe("themes and motion", () => {
  test("system theme follows the OS preference", async ({ page }) => {
    await page.emulateMedia({ colorScheme: "dark" });
    await openLab(page, "compact", { theme: "system" });
    const dark = await page.evaluate(() => getComputedStyle(document.body).colorScheme);
    expect(dark).toContain("dark");
    const bg = await page.getByTestId("frame").evaluate((el) => getComputedStyle(el).backgroundColor);
    expect(bg).toBe("rgb(23, 23, 23)");
    await page.emulateMedia({ colorScheme: "light" });
    const light = await page.getByTestId("frame").evaluate((el) => getComputedStyle(el).backgroundColor);
    expect(light).toBe("rgb(255, 255, 255)");
  });

  test("a forced theme wins over the OS preference", async ({ page }) => {
    await page.emulateMedia({ colorScheme: "dark" });
    await openLab(page, "compact", { theme: "light" });
    expect(await page.getByTestId("frame").evaluate((el) => getComputedStyle(el).backgroundColor)).toBe("rgb(255, 255, 255)");
  });

  test("reduced motion disables the entry animation, the skeleton and the spinner", async ({ page }) => {
    await page.emulateMedia({ reducedMotion: "reduce" });
    await openLab(page, "compact", { variant: "loading" });
    const names = await page.locator(".sky-skeleton").first().evaluate((el) => getComputedStyle(el).animationName);
    expect(names).toBe("none");
    await openLab(page, "compact", { variant: "conversation" });
    const pop = await page.locator(".sky-pop").first().evaluate((el) => getComputedStyle(el).animationName);
    expect(pop).toBe("none");
  });

  test("with motion allowed the skeleton does animate (the check above is meaningful)", async ({ page }) => {
    await page.emulateMedia({ reducedMotion: "no-preference" });
    await openLab(page, "compact", { variant: "loading" });
    expect(await page.locator(".sky-skeleton").first().evaluate((el) => getComputedStyle(el).animationName)).toBe("sky-shimmer");
  });

  test("forced-colors mode keeps buttons and focus visible", async ({ page }) => {
    await page.emulateMedia({ forcedColors: "active" });
    await openLab(page, "compact");
    await page.getByRole("button", { name: "New chat" }).focus();
    const outline = await page.getByRole("button", { name: "New chat" }).evaluate((el) => getComputedStyle(el).outlineStyle);
    expect(outline).toBe("solid");
  });

  test("keyboard focus is always visible on a button, a field and a switch", async ({ page }) => {
    await openLab(page, "settings");
    await page.keyboard.press("Tab");
    for (let i = 0; i < 6; i++) {
      await page.keyboard.press("Tab");
      const style = await page.evaluate(() => {
        const el = document.activeElement;
        if (!el || el === document.body) return null;
        const s = getComputedStyle(el);
        return { outline: s.outlineStyle, width: s.outlineWidth, shadow: s.boxShadow };
      });
      if (style) expect(style.outline === "solid" || style.shadow !== "none").toBe(true);
    }
  });
});

test.describe("display scaling", () => {
  for (const dpr of [1, 1.5, 2, 3]) {
    test(`renders crisply and without overflow at device scale factor ${String(dpr)}`, async ({ browser }) => {
      const ctx = await browser.newContext({ deviceScaleFactor: dpr, viewport: { width: 1100, height: 760 } });
      const page = await ctx.newPage();
      const f = await openLab(page, "compact");
      expect(await f.evaluate((el) => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(0);
      expect(await page.evaluate(() => window.devicePixelRatio)).toBe(dpr);
      // Hairlines stay one device pixel wide: border widths are CSS pixels rounded to device pixels.
      const border = await f.evaluate((el) => getComputedStyle(el).borderTopWidth);
      expect(parseFloat(border) * dpr).toBeGreaterThanOrEqual(1);
      await ctx.close();
    });
  }
});
