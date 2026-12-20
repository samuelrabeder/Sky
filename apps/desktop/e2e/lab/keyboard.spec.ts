import { axeViolations, expect, openLab, test } from "./helpers";

test("sanity: the axe check really catches a nameless button and low contrast", async ({ page }) => {
  await openLab(page, "compact", { variant: "empty" });
  await page.evaluate(() => {
    const frame = document.querySelector('[data-testid="frame"]');
    const bad = document.createElement("button");
    bad.className = "x";
    frame?.appendChild(bad);
    const low = document.createElement("p");
    low.textContent = "pale text";
    low.style.cssText = "color:#bbb;background:#fff;padding:4px";
    frame?.firstElementChild?.prepend(low);
  });
  const v = (await axeViolations(page)).join("\n");
  expect(v).toContain("button-name");
  expect(v).toContain("color-contrast");
});

test.describe("composer", () => {
  test("Enter sends, Shift+Enter inserts a line break, empty text is not sent", async ({ page }) => {
    await openLab(page, "compact", { variant: "empty" });
    const box = page.getByRole("textbox", { name: "Message" });
    await box.focus();
    await page.keyboard.press("Enter");
    await expect(page.getByRole("article")).toHaveCount(0);
    await page.keyboard.type("line one");
    await page.keyboard.press("Shift+Enter");
    await page.keyboard.type("line two");
    await expect(box).toHaveValue("line one\nline two");
    await page.keyboard.press("Enter");
    await expect(page.getByRole("article", { name: "Your message" })).toHaveText("line one\nline two");
    await expect(box).toHaveValue("");
  });

  test("Stop ends the stream and shows Stopped; the send button is back", async ({ page }) => {
    await openLab(page, "compact", { variant: "empty" });
    await page.getByRole("textbox", { name: "Message" }).fill("hello");
    await page.keyboard.press("Enter");
    const stop = page.getByRole("button", { name: "Stop" });
    await expect(stop).toBeVisible();
    await stop.click();
    await expect(page.getByText("Stopped")).toBeVisible();
    await expect(page.getByRole("button", { name: "Send (Enter)" })).toBeDisabled();
  });

  test("a finished reply shows its speed and can be regenerated", async ({ page }) => {
    await openLab(page, "compact", { variant: "empty" });
    await page.getByRole("textbox", { name: "Message" }).fill("hi");
    await page.keyboard.press("Enter");
    await expect(page.getByText("31.5 tok/s")).toBeVisible({ timeout: 10_000 });
    await page.getByRole("button", { name: "Regenerate reply" }).click();
    await expect(page.getByRole("button", { name: "Stop" })).toBeVisible();
  });

  test("while offline the composer is disabled and the reason is shown", async ({ page }) => {
    await openLab(page, "compact", { variant: "offline" });
    await expect(page.getByRole("textbox", { name: "Message" })).toBeDisabled();
    await expect(page.getByRole("status").filter({ hasText: "is not running" })).toBeVisible();
  });
});

test.describe("model selector", () => {
  test("opens, filters, moves with arrows and picks with Enter; Esc restores focus", async ({ page }) => {
    await openLab(page, "selector");
    const trigger = page.getByRole("button", { name: /llama-small/ });
    await trigger.click();
    const search = page.getByRole("combobox", { name: "Search models" });
    await expect(search).toBeFocused();
    const options = page.getByRole("listbox").getByRole("option");
    await expect(options).toHaveCount(4); // installed models only
    await search.fill("vis");
    await expect(options).toHaveCount(1);
    await search.fill("");
    await page.keyboard.press("ArrowDown");
    await expect(search).toHaveAttribute("aria-activedescendant", /vision-7b/);
    await page.keyboard.press("Enter");
    await expect(page.getByRole("button", { name: /vision-7b/ })).toBeVisible();
    await page.getByRole("button", { name: /vision-7b/ }).click();
    await page.keyboard.press("Escape");
    await expect(page.getByRole("listbox")).toHaveCount(0);
    await expect(page.getByRole("button", { name: /vision-7b/ })).toBeFocused();
  });

  test("a cloud model is marked and picking it switches the provider", async ({ page }) => {
    await openLab(page, "selector");
    await page.getByRole("button", { name: /llama-small/ }).click();
    const cloud = page.getByRole("option", { name: /gpt-sample/ });
    await expect(cloud.getByRole("img", { name: "Cloud" })).toBeVisible();
    await cloud.click();
    await expect(page.getByRole("button", { name: /gpt-sample/ })).toContainText("Cloud");
  });

  test("no match is explained", async ({ page }) => {
    await openLab(page, "selector");
    await page.getByRole("button", { name: /llama-small/ }).click();
    await page.getByRole("combobox", { name: "Search models" }).fill("zzz");
    await expect(page.getByText("No model matches “zzz”.")).toBeVisible();
  });
});

test.describe("menus", () => {
  test("the item menu opens with the keyboard, wraps, type-ahead works and Esc returns focus", async ({ page }) => {
    await openLab(page, "history", { variant: "list" });
    const row = page.getByRole("button", { name: "More actions for Plan for the weekend trip" });
    await row.focus();
    await page.keyboard.press("ArrowDown");
    const menu = page.getByRole("menu", { name: "More actions for Plan for the weekend trip" });
    await expect(menu).toBeVisible();
    await expect(page.getByRole("menuitem", { name: "Rename" })).toBeFocused();
    await page.keyboard.press("ArrowUp"); // wraps to the last item
    await expect(page.getByRole("menuitem", { name: "Delete" })).toBeFocused();
    await page.keyboard.press("Home");
    await page.keyboard.press("e"); // type-ahead: "Export as Markdown"
    await expect(page.getByRole("menuitem", { name: "Export as Markdown" })).toBeFocused();
    await page.keyboard.press("Escape");
    await expect(menu).toHaveCount(0);
    await expect(row).toBeFocused();
  });

  test("a menu stays inside the viewport near the right edge and closes on outside click", async ({ page }) => {
    await page.setViewportSize({ width: 700, height: 500 });
    await openLab(page, "history", { variant: "list" });
    await page.getByRole("button", { name: "More actions for Adding numbers in TypeScript" }).click();
    const menu = page.getByRole("menu");
    const box = await menu.boundingBox();
    expect(box).not.toBeNull();
    expect((box?.x ?? 0) + (box?.width ?? 0)).toBeLessThanOrEqual(700);
    expect(box?.x ?? -1).toBeGreaterThanOrEqual(0);
    await page.mouse.click(5, 5);
    await expect(menu).toHaveCount(0);
  });

  test("the context menu opens with right click and with Shift+F10", async ({ page }) => {
    await openLab(page, "history", { variant: "list" });
    const region = page.getByRole("button", { name: /^Explain the borrow checker/ });
    await region.click({ button: "right" });
    await expect(page.getByRole("menu", { name: "Actions for Explain the borrow checker" })).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(region).toBeFocused();
    await page.keyboard.press("Shift+F10");
    await expect(page.getByRole("menu", { name: "Actions for Explain the borrow checker" })).toBeVisible();
  });

  test("deleting through the menu removes the conversation", async ({ page }) => {
    await openLab(page, "history", { variant: "list" });
    await page.getByRole("button", { name: /^Plan for the weekend trip/ }).click({ button: "right" });
    await page.getByRole("menuitem", { name: "Delete" }).click();
    await expect(page.getByText("Plan for the weekend trip")).toHaveCount(0);
  });
});

test.describe("dialogs", () => {
  test("a permission request is blocking: Deny has focus, Esc and a click outside do nothing", async ({ page }) => {
    await openLab(page, "permission", { variant: "high" });
    const dialog = page.getByRole("dialog");
    await expect(dialog).toBeVisible();
    await expect(dialog.getByRole("button", { name: "Deny" })).toBeFocused();
    await expect(dialog.getByRole("button", { name: "Always allow this" })).toHaveCount(0); // high risk
    await expect(dialog.getByRole("button", { name: "Close" })).toHaveCount(0);
    await page.keyboard.press("Escape");
    await expect(dialog).toBeVisible();
    await page.mouse.click(2, 2);
    await expect(dialog).toBeVisible();
    await dialog.getByRole("button", { name: "Deny" }).click();
    await expect(page.getByText("Last answer: deny")).toBeVisible();
    await expect(dialog).toHaveCount(0);
  });

  test("lower risk offers a standing approval, and focus is trapped inside the dialog", async ({ page }) => {
    await openLab(page, "permission", { variant: "medium" });
    const dialog = page.getByRole("dialog");
    await expect(dialog.getByRole("button", { name: "Always allow this" })).toBeVisible();
    // The page behind a modal dialog is inert. Chromium may move Tab to the browser UI, which
    // shows as <body>; focus must never land on the page content behind the dialog.
    for (let i = 0; i < 8; i++) {
      await page.keyboard.press("Tab");
      const where = await page.evaluate(() => {
        const a = document.activeElement;
        return a === document.body ? "body" : a?.closest("dialog") ? "dialog" : "page";
      });
      expect(where).not.toBe("page");
    }
  });

  test("a confirmation dialog closes with Esc and returns focus to its opener", async ({ page }) => {
    await openLab(page, "memory", { variant: "list" });
    const opener = page.getByRole("button", { name: "Delete all memories" });
    await opener.click();
    await expect(page.getByRole("dialog", { name: "Delete all memories?" })).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(page.getByRole("dialog")).toHaveCount(0);
    await expect(opener).toBeFocused();
  });

  test("consent is required before a remote provider is added", async ({ page }) => {
    await openLab(page, "providers");
    await page.getByLabel("Name").fill("Mine");
    await page.getByLabel("Address").fill("http://10.0.0.5:8080/v1");
    await expect(page.getByText("This address is not encrypted")).toBeVisible();
    await page.getByRole("button", { name: "Add provider" }).click();
    await expect(page.getByRole("dialog", { name: "Send messages to 10.0.0.5:8080?" })).toBeVisible();
    await page.getByRole("button", { name: "Cancel" }).click();
    await expect(page.getByText("Mine")).toHaveCount(0);
    await page.getByRole("button", { name: "Add provider" }).click();
    await page.getByRole("button", { name: "Allow and add" }).click();
    await expect(page.getByRole("listitem").filter({ hasText: "Mine" })).toBeVisible();
  });

  test("a malformed provider address is rejected inline", async ({ page }) => {
    await openLab(page, "providers");
    await page.getByLabel("Address").fill("not a url");
    await expect(page.getByRole("alert")).toContainText("full address");
    await page.getByLabel("Name").fill("x");
    await expect(page.getByRole("button", { name: "Add provider" })).toBeDisabled();
  });
});

test.describe("settings, tabs and shortcuts", () => {
  test("tabs follow the arrow-key pattern and the panel changes", async ({ page }) => {
    await openLab(page, "settings", { frame: "expanded" });
    const general = page.getByRole("tab", { name: "General" });
    await general.focus();
    await page.keyboard.press("ArrowDown");
    await expect(page.getByRole("tab", { name: "Chat" })).toBeFocused();
    await expect(page.getByRole("tab", { name: "Chat" })).toHaveAttribute("aria-selected", "true");
    await expect(page.getByRole("heading", { name: "System prompt" })).toBeVisible();
    await page.keyboard.press("End");
    await expect(page.getByRole("tab", { name: "Privacy" })).toBeFocused();
    await page.keyboard.press("ArrowDown"); // wraps
    await expect(page.getByRole("tab", { name: "General" })).toBeFocused();
  });

  test("on a narrow window the tabs run horizontally", async ({ page }) => {
    await openLab(page, "settings", { frame: "narrow" });
    await expect(page.getByRole("tablist")).toHaveAttribute("aria-orientation", "horizontal");
    await page.getByRole("tab", { name: "General" }).focus();
    await page.keyboard.press("ArrowRight");
    await expect(page.getByRole("tab", { name: "Chat" })).toBeFocused();
  });

  test("switches toggle with Space and the theme radio group with arrow keys", async ({ page }) => {
    await openLab(page, "settings");
    const sw = page.getByRole("switch", { name: "Start Sky when you sign in" });
    await sw.focus();
    await expect(sw).toHaveAttribute("aria-checked", "false");
    await page.keyboard.press("Space");
    await expect(sw).toHaveAttribute("aria-checked", "true");
    await page.getByRole("radio", { name: "System" }).focus();
    await page.keyboard.press("ArrowRight");
    await expect(page.getByRole("radio", { name: "Light" })).toBeChecked();
  });

  test("the shortcut recorder needs a modifier, accepts a combination and Esc cancels", async ({ page }) => {
    await openLab(page, "settings");
    const rec = page.getByRole("button", { name: /Shortcut Ctrl\+Shift\+Space/ });
    await rec.click();
    await page.keyboard.press("k"); // no modifier: refused with an explanation
    await expect(page.getByText("Add Ctrl, Alt, Shift or Cmd")).toBeVisible();
    await page.keyboard.press("Control+Alt+K");
    await expect(page.getByRole("button", { name: /Shortcut Ctrl\+Alt\+K/ })).toBeVisible();
    await page.getByRole("button", { name: /Shortcut/ }).click();
    await page.keyboard.press("Escape");
    await expect(page.getByRole("button", { name: /Shortcut Ctrl\+Alt\+K/ })).toBeVisible();
  });

  test("Reset restores defaults", async ({ page }) => {
    await openLab(page, "settings");
    await page.getByRole("switch", { name: "Keep Sky above other windows" }).click();
    await page.getByRole("button", { name: "Reset to defaults" }).click();
    await expect(page.getByRole("switch", { name: "Keep Sky above other windows" })).toHaveAttribute("aria-checked", "true");
  });
});

test.describe("tooltips", () => {
  test("a tooltip appears on keyboard focus, describes the control and Esc hides it", async ({ page }) => {
    await openLab(page, "compact");
    const copy = page.getByRole("button", { name: "Copy reply" });
    await copy.focus();
    const tip = page.getByRole("tooltip");
    await expect(tip).toHaveText("Copy reply");
    await expect(copy).toHaveAttribute("aria-describedby", /.+/);
    await page.keyboard.press("Escape");
    await expect(tip).toHaveCount(0);
  });
});

test.describe("other surfaces", () => {
  test("downloads: pause, resume, cancel, retry and clear finished", async ({ page }) => {
    await openLab(page, "downloads");
    await page.getByRole("button", { name: "Pause big-70b" }).click();
    await expect(page.getByText("Paused at 42 %")).toBeVisible();
    await page.getByRole("button", { name: "Resume big-70b" }).click();
    await expect(page.getByText(/42 % · 30 MB\/s/)).toBeVisible();
    await expect(page.getByRole("alert")).toContainText("connection was interrupted");
    await page.getByRole("button", { name: "Retry" }).click();
    await expect(page.getByRole("alert")).toHaveCount(0);
    await page.getByRole("button", { name: "Cancel tiny-1b" }).click();
    await expect(page.getByText("tiny-1b")).toHaveCount(0);
    await page.getByRole("button", { name: "Clear finished" }).click();
    await expect(page.getByText("reasoner-14b")).toHaveCount(0);
    await expect(page.getByRole("button", { name: "Clear finished" })).toBeDisabled();
  });

  test("library: download an available model, delete after confirmation", async ({ page }) => {
    await openLab(page, "library");
    await page.getByRole("button", { name: "Delete vision-7b" }).click();
    await page.getByRole("button", { name: "Delete model" }).click();
    await expect(page.getByRole("listitem").filter({ hasText: "vision-7b" })).toHaveCount(0);
    await page.getByRole("button", { name: "available" }).click();
    await page.getByRole("button", { name: "Download vision-7b" }).click();
    await page.getByRole("button", { name: "installed" }).click();
    await expect(page.getByRole("listitem").filter({ hasText: "vision-7b" })).toBeVisible();
  });

  test("screen sharing: nothing starts without a click; stop is always reachable", async ({ page }) => {
    await openLab(page, "screen", { variant: "choose" });
    await expect(page.getByText("Sky can see")).toHaveCount(0);
    await page.getByRole("radio", { name: /DELL/ }).check({ force: true });
    await page.getByRole("button", { name: "Start sharing" }).click();
    await expect(page.getByRole("status").filter({ hasText: "Sky can see DELL" })).toBeVisible();
    await expect(page.getByRole("radio").first()).toBeDisabled();
    await page.getByRole("button", { name: "Stop sharing" }).click();
    await expect(page.getByText("Sky can see")).toHaveCount(0);
  });

  test("agent: Stop all cancels pending steps", async ({ page }) => {
    await openLab(page, "agent");
    await page.getByRole("button", { name: "Stop all" }).click();
    await expect(page.getByRole("alert")).toContainText("Every pending action was cancelled");
    await expect(page.getByRole("button", { name: "Stop all" })).toBeDisabled();
  });

  test("onboarding: moves focus to each step, Back works, Skip is always there", async ({ page }) => {
    await openLab(page, "onboarding");
    await expect(page.getByRole("heading", { name: "Meet Sky" })).toBeVisible();
    await page.getByRole("button", { name: "Continue" }).click();
    await expect(page.getByRole("heading", { name: "Pick a model" })).toBeFocused();
    await page.getByRole("button", { name: "Back" }).click();
    await expect(page.getByRole("heading", { name: "Meet Sky" })).toBeFocused();
    for (let i = 0; i < 3; i++) await page.getByRole("button", { name: "Continue" }).click();
    await expect(page.getByRole("button", { name: "Start chatting" })).toBeVisible();
    await expect(page.getByRole("button", { name: "Skip" })).toBeVisible();
  });

  test("updates: nothing downloads without a click", async ({ page }) => {
    await openLab(page, "updates", { variant: "available" });
    await expect(page.getByRole("progressbar")).toHaveCount(0);
    await page.getByRole("button", { name: /Download 0.2.0/ }).click();
    await expect(page.getByRole("button", { name: "Restart to update" })).toBeVisible();
  });

  test("hardware: warn and critical levels are labelled, not only coloured", async ({ page }) => {
    await openLab(page, "hardware", { variant: "high" });
    await expect(page.getByText("Critical").first()).toBeVisible();
    await expect(page.getByRole("progressbar", { name: "CPU" })).toHaveAttribute("aria-valuenow", "94");
  });

  test("voice: without microphone access the control is disabled and says why", async ({ page }) => {
    await openLab(page, "voice", { variant: "denied" });
    await expect(page.getByRole("button", { name: "Start listening" })).toBeDisabled();
    await expect(page.getByRole("alert").or(page.getByRole("status")).filter({ hasText: "Microphone access is off" })).toBeVisible();
  });
});
