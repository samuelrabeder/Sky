import { expect, test, type Page } from "@playwright/test";
import { chatCalls, composer, model, openReady, providerError, replies, send, setScenario, stream, userMessages } from "./harness";

// Messages typed while a reply runs wait and are sent after it, in order.

const slow = stream(Array.from({ length: 12 }, () => "word "), 100);
const waiting = (page: Page) => page.getByRole("region", { name: "Queued messages" });
/** What the last user message of each request was; title requests are left out. */
const asked = async (page: Page) =>
  (await chatCalls(page)).filter((c) => c.request.think !== false).map((c) => c.request.messages[c.request.messages.length - 1]?.content);

test("queued messages are sent one after another when the reply is complete", async ({ page }) => {
  await openReady(page, { chat: slow });
  await send(page, "One");
  await expect(page.getByRole("button", { name: "Stop" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Queue message" })).toHaveCount(0);
  await send(page, "Two");
  await composer(page).fill("Three");
  await page.getByRole("button", { name: "Queue message" }).click();
  await expect(composer(page)).toHaveValue("");
  await expect(waiting(page).getByRole("listitem")).toHaveCount(2);
  await expect(waiting(page)).toContainText("Sent when the reply is complete.");
  expect(await asked(page)).toEqual(["One"]);
  await expect.poll(() => asked(page), { timeout: 10_000 }).toEqual(["One", "Two", "Three"]);
  await expect(waiting(page)).toHaveCount(0);
  await expect(userMessages(page)).toHaveCount(3);
});

test("after Stop the queue waits for the user", async ({ page }) => {
  await openReady(page, { chat: slow });
  await send(page, "One");
  await send(page, "Two");
  await expect(replies(page)).toContainText("word");
  await page.getByRole("button", { name: "Stop" }).click();
  await expect(waiting(page)).toContainText("Waiting: the reply was stopped.");
  await page.waitForTimeout(300);
  expect(await asked(page)).toEqual(["One"]);
  await waiting(page).getByRole("button", { name: "Send now" }).click();
  // A stopped reply is left out of the history, so both questions are asked together.
  await expect.poll(() => asked(page)).toEqual(["One", "One\n\nTwo"]);
  await expect(waiting(page)).toHaveCount(0);
});

test("after a failed reply the queue waits too", async ({ page }) => {
  await openReady(page, {
    chat: [...slow.slice(0, 6), { delay: 0, error: providerError("unreachable", "gone") }],
  });
  await send(page, "One");
  await send(page, "Two");
  await expect(waiting(page)).toContainText("Waiting: the reply failed.");
  expect(await asked(page)).toEqual(["One"]);
});

test("queued messages can be taken back for editing or removed", async ({ page }) => {
  await openReady(page, { chat: slow });
  await send(page, "One");
  await send(page, "Two");
  await send(page, "Three");
  await waiting(page).getByRole("button", { name: "Remove queued message: Two" }).click();
  await composer(page).fill("a draft");
  await expect(waiting(page).getByRole("button", { name: "Edit queued message: Three" })).toBeDisabled();
  await composer(page).fill("");
  await waiting(page).getByRole("button", { name: "Edit queued message: Three" }).click();
  await expect(composer(page)).toHaveValue("Three");
  await expect(composer(page)).toBeFocused();
  await expect(waiting(page)).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Stop" })).toBeHidden();
  expect(await asked(page)).toEqual(["One"]);
});

test("a queued message is not sent by itself to another model", async ({ page }) => {
  await openReady(page, { models: { ollama: [model("test-model:3b"), model("other-model:7b")] }, chat: slow });
  await send(page, "One");
  await send(page, "Two");
  // Another chat is opened and another model picked while the reply still runs.
  await page.getByRole("button", { name: "New chat", exact: true }).first().click();
  await page.getByRole("button", { name: /^Provider and model/ }).click();
  await page.getByRole("radio", { name: /other-model:7b/ }).click();
  await page.waitForTimeout(2000);
  expect(await asked(page)).toEqual(["One"]);
  await page.keyboard.press("Escape");
  await page.locator("#sky-history").getByRole("button", { name: /^(New chat|One|word)/ }).last().click();
  await expect(waiting(page)).toContainText(/another provider or model is selected now/);
});

test("the queue has a limit and says so", async ({ page }) => {
  await openReady(page, { chat: stream(Array.from({ length: 100 }, () => "word "), 100) });
  await send(page, "One");
  for (let i = 0; i < 10; i++) await send(page, `Q${String(i)}`);
  await send(page, "one too many");
  await expect(page.getByText("Up to 10 messages can wait.")).toBeVisible();
  await expect(composer(page)).toHaveValue("one too many");
  await setScenario(page, { chat: stream(["ok"]) });
});
