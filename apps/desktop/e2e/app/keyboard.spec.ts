import { expect, test, type Page } from "@playwright/test";
import { callsOf, chatCalls, composer, hanging, openReady, providerError, replies, send, stream } from "./harness";

test.use({ viewport: { width: 420, height: 560 } });

/** A short description of the focused element, for comparing tab orders. */
async function focused(page: Page): Promise<string> {
  return page.evaluate(() => {
    const el = document.activeElement;
    if (!el || el === document.body) return "body";
    const name = el.getAttribute("aria-label") ?? el.textContent.trim();
    return `${el.tagName.toLowerCase()}:${name}`;
  });
}

/** Leaves nothing focused, so the next Tab starts at the top of the document. */
async function blurAll(page: Page): Promise<void> {
  await page.evaluate(() => {
    if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
  });
}

test("Enter sends, Shift+Enter adds a line break", async ({ page }) => {
  await openReady(page, { chat: stream(["ok"]) });
  await composer(page).click();
  await page.keyboard.type("line one");
  await page.keyboard.press("Shift+Enter");
  await page.keyboard.type("line two");
  await expect(composer(page)).toHaveValue("line one\nline two");
  expect(await chatCalls(page)).toHaveLength(0);
  await page.keyboard.press("Enter");
  await expect(replies(page).last()).toContainText("ok");
  expect((await chatCalls(page))[0]?.request.messages).toEqual([{ role: "user", content: "line one\nline two" }]);
});

test("Enter on blank text sends nothing", async ({ page }) => {
  await openReady(page);
  await composer(page).fill("   ");
  await composer(page).press("Enter");
  await expect(page.getByRole("button", { name: "Send (Enter)" })).toBeDisabled();
  expect(await chatCalls(page)).toHaveLength(0);
});

test("Esc in the chat view hides the window", async ({ page }) => {
  await openReady(page);
  await composer(page).press("Escape");
  await expect.poll(async () => (await callsOf(page, "plugin:window|hide")).length).toBe(1);
});

test("Tab moves through the title bar, the reply actions and the composer in order", async ({ page }) => {
  await openReady(page, { chat: stream(["Answer"]) });
  await send(page, "Hi");
  await expect(replies(page).last().getByRole("button", { name: "Copy reply" })).toBeEnabled();
  await composer(page).fill("draft");
  await blurAll(page);
  const order: string[] = [];
  for (let i = 0; i < 12; i++) {
    await page.keyboard.press("Tab");
    order.push(await focused(page));
  }
  expect(order).toEqual([
    "button:Chats",
    "button:Provider and model: Ollama · test-model:3b",
    "button:Usage",
    "button:Settings",
    "button:New chat",
    "button:Hide (Esc)",
    "button:Edit last message",
    "button:Copy reply",
    "button:Regenerate reply",
    // The V6 composer card: the message first, its actions in the row below.
    "textarea:Message",
    "button:Attach files",
    "button:Send (Enter)",
  ]);
});

test("every control in the tab order shows a visible focus ring", async ({ page }) => {
  await openReady(page, { chat: stream(["Answer\n\n```\ncode\n```"]) });
  await send(page, "Hi");
  await expect(replies(page).last().getByRole("button", { name: "Copy reply" })).toBeEnabled();
  await composer(page).fill("draft");
  await blurAll(page);
  const missing: string[] = [];
  for (let i = 0; i < 12; i++) {
    await page.keyboard.press("Tab");
    const result = await page.evaluate(() => {
      const el = document.activeElement as HTMLElement | null;
      if (!el || el === document.body) return null;
      const own = getComputedStyle(el);
      // The composer shows focus on its wrapper (focus-within).
      const wrapper = el.tagName === "TEXTAREA" ? el.parentElement : null;
      const ring = (s: CSSStyleDeclaration) => s.boxShadow !== "none" || (s.outlineStyle !== "none" && s.outlineWidth !== "0px");
      const visible = ring(own) || (wrapper ? ring(getComputedStyle(wrapper)) : false);
      return { name: el.getAttribute("aria-label") ?? el.tagName, visible };
    });
    if (result && !result.visible) missing.push(result.name);
  }
  expect(missing).toEqual([]);
});

test("after Stop the keyboard focus stays in the composer area", async ({ page }) => {
  await openReady(page, { chat: hanging(["Partial"]) });
  await send(page, "Hi");
  await expect(replies(page).last()).toContainText("Partial");
  // A keyboard user reaches Stop with Tab from the composer and presses Enter.
  await composer(page).focus();
  // Attach, then Pause (chapter 07 part 2) sit between the message and Stop.
  await page.keyboard.press("Tab");
  expect(await focused(page)).toBe("button:Attach files");
  await page.keyboard.press("Tab");
  expect(await focused(page)).toBe("button:Pause showing the reply");
  await page.keyboard.press("Tab");
  expect(await focused(page)).toBe("button:Stop");
  await page.keyboard.press("Enter");
  await expect(replies(page).last().getByText("Stopped", { exact: true })).toBeVisible();
  // The Stop button is replaced by Send; focus must not be dropped to <body>.
  expect(await focused(page)).not.toBe("body");
});

test("after Stop with text in the composer, focus returns to the composer", async ({ page }) => {
  await openReady(page, { chat: hanging(["Partial"]) });
  await send(page, "Hi");
  await composer(page).fill("next question");
  // Attach, then Pause (chapter 07 part 2) sit between the message and Stop.
  await page.keyboard.press("Tab");
  expect(await focused(page)).toBe("button:Attach files");
  await page.keyboard.press("Tab");
  expect(await focused(page)).toBe("button:Pause showing the reply");
  await page.keyboard.press("Tab");
  expect(await focused(page)).toBe("button:Stop");
  await page.keyboard.press("Enter");
  await expect(replies(page).last().getByText("Stopped", { exact: true })).toBeVisible();
  // Stop unmounts when the reply ends; the composer takes the focus back (APP-001 fix), so the
  // drafted text can be sent or edited straight away.
  expect(await focused(page)).toBe("textarea:Message");
});

test("after Start a new chat the keyboard focus is not lost", async ({ page }) => {
  await openReady(page, { chat: [{ error: providerError("contextLength", "Too long.") }] });
  await send(page, "Hi");
  const button = page.getByRole("button", { name: "Start a new chat" });
  await button.focus();
  await page.keyboard.press("Enter");
  await expect(page.getByText("Ask anything")).toBeVisible();
  expect(await focused(page)).not.toBe("body");
});

test("Settings opens and closes with the keyboard; Esc closes it without hiding", async ({ page }) => {
  await openReady(page);
  const gear = page.getByRole("button", { name: "Settings" });
  await gear.focus();
  await page.keyboard.press("Enter");
  await expect(page.getByRole("heading", { name: "Settings", level: 1 })).toBeFocused();
  await expect(gear).toHaveAttribute("aria-pressed", "true");
  await expect(page.getByRole("tab", { name: "General" })).toHaveAttribute("aria-selected", "true");

  // Arrow keys move between the sections.
  await page.getByRole("tab", { name: "General" }).focus();
  await page.keyboard.press("ArrowRight");
  await expect(page.getByRole("tab", { name: "Providers" })).toBeFocused();
  await expect(page.getByRole("tab", { name: "Providers" })).toHaveAttribute("aria-selected", "true");
  await page.keyboard.press("End");
  await expect(page.getByRole("tab", { name: "Updates" })).toHaveAttribute("aria-selected", "true");

  await page.keyboard.press("Escape");
  await expect(page.getByRole("heading", { name: "Settings", level: 1 })).toHaveCount(0);
  await expect(composer(page)).toBeFocused();
  expect(await callsOf(page, "plugin:window|hide")).toHaveLength(0);

  // Settings are a modal overlay (V6): the chat behind is inert, its own button closes them.
  await gear.click();
  await expect(page.getByRole("dialog", { name: "Settings" })).toBeVisible();
  expect(await gear.evaluate((el) => el.closest("[inert]") !== null)).toBe(true);
  await page.getByRole("button", { name: "Back to chat" }).click();
  await expect(page.getByRole("dialog", { name: "Settings" })).toHaveCount(0);
  await expect(composer(page)).toBeFocused();
});

test("the model picker opens, selects and closes with the keyboard", async ({ page }) => {
  await openReady(page, { chat: stream(["ok"]) });
  const trigger = page.getByRole("button", { name: /^Provider and model:/ });
  await trigger.focus();
  await page.keyboard.press("Enter");
  const dialog = page.getByRole("dialog", { name: "Choose provider and model" });
  await expect(dialog).toBeVisible();
  await expect(trigger).toHaveAttribute("aria-expanded", "true");
  // Focus starts on the checked radio (the provider).
  await expect(dialog.getByRole("radio", { name: "Ollama" })).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(dialog.getByRole("radio", { name: "test-model:3b" })).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await expect(dialog.getByRole("radio", { name: "other-model:7b" })).toBeChecked();
  await page.keyboard.press("Enter");
  await expect(dialog).toHaveCount(0);
  await expect(trigger).toBeFocused();
  await expect(trigger).toHaveAccessibleName("Provider and model: Ollama · other-model:7b");

  // Esc closes the open picker and does not hide the window.
  await page.keyboard.press("Enter");
  await expect(dialog).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);
  await expect(trigger).toBeFocused();
  expect(await callsOf(page, "plugin:window|hide")).toHaveLength(0);

  await send(page, "Hi");
  await expect(replies(page).last()).toContainText("ok");
  expect((await chatCalls(page))[0]?.request.model).toBe("other-model:7b");
});

test("the picker and Settings are locked while a reply streams; New chat is not", async ({ page }) => {
  await openReady(page, { chat: hanging(["..."]) });
  await send(page, "Hi");
  await expect(page.getByRole("button", { name: "Stop" })).toBeVisible();
  await expect(page.getByRole("button", { name: /^Provider and model:/ })).toBeDisabled();
  await expect(page.getByRole("button", { name: "Settings" })).toBeDisabled();
  // Parallel conversations (chapter 07 part 3): a new chat may start while this reply keeps streaming.
  await expect(page.getByRole("button", { name: "New chat" })).toBeEnabled();
  await expect(page.getByRole("button", { name: "Edit last message" })).toBeDisabled();
  await page.getByRole("button", { name: "Stop" }).click();
  await expect(page.getByRole("button", { name: "Settings" })).toBeEnabled();
});
