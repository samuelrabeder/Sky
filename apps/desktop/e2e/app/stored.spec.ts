import { expect, test } from "@playwright/test";
import type { SeedConversation } from "../../src/lab/harness/store";
import { callsOf, chatCalls, composer, openReady, providerError, send, stream, userMessages } from "./harness";

// Saved chats against the fake store (src/lab/harness/store.ts): reopening a chat with images
// (their bytes are loaded after the chat opens, ADR 0013) and deleting all chats.

const PNG = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";
const THUMB = `data:image/png;base64,${PNG}`;

const withImage: SeedConversation = {
  id: "c-image",
  title: "Picture chat",
  providerId: "ollama",
  model: "test-model:3b",
  messages: [
    {
      id: "u1",
      parentId: null,
      role: "user",
      content: "What is this?",
      status: "complete",
      images: [{ mimeType: "image/png", data: PNG, thumb: THUMB }],
    },
    { id: "a1", parentId: "u1", role: "assistant", content: "A dot.", status: "complete" },
  ],
};

const plain = (id: string, title: string): SeedConversation => ({
  id,
  title,
  messages: [
    { id: `${id}-u`, parentId: null, role: "user", content: "Hi", status: "complete" },
    { id: `${id}-a`, parentId: `${id}-u`, role: "assistant", content: "Hello", status: "complete" },
  ],
});

test("a reopened chat shows the thumbnail, loads the image bytes and sends them again", async ({ page }) => {
  await openReady(page, { store: { conversations: [withImage] }, chat: stream(["Still a dot."]) });
  await page.getByRole("button", { name: "Picture chat", exact: true }).click();
  await expect(userMessages(page).first()).toContainText("What is this?");
  await expect(userMessages(page).first().getByRole("img", { name: "Image 1" })).toHaveAttribute("src", THUMB);
  await expect.poll(async () => (await callsOf(page, "get_message_images")).length).toBe(1);
  expect((await callsOf(page, "get_message_images"))[0]?.args).toEqual({ messageId: "u1" });

  await send(page, "And now?");
  await expect.poll(async () => (await chatCalls(page)).length).toBe(1);
  const [first] = (await chatCalls(page))[0]?.request.messages ?? [];
  expect(first?.images).toEqual([{ mimeType: "image/png", data: PNG }]);
});

test("if the image bytes cannot be loaded, sending says so and tries again", async ({ page }) => {
  await openReady(page, {
    store: { conversations: [withImage] },
    failOnce: { get_message_images: providerError("invalidRequest", "disk busy") },
    chat: stream(["ok"]),
  });
  await page.getByRole("button", { name: "Picture chat", exact: true }).click();
  await expect(page.getByText("The images of earlier messages could not be loaded: disk busy")).toBeVisible();
  await composer(page).fill("Again");
  await composer(page).press("Enter");
  // The first attempt only starts loading again; the draft stays.
  await expect(page.getByText("The images of earlier messages are still loading. Try again in a moment.")).toBeVisible();
  await expect(composer(page)).toHaveValue("Again");
  await expect.poll(async () => (await callsOf(page, "get_message_images")).length).toBe(2);
  await composer(page).press("Enter");
  await expect.poll(async () => (await chatCalls(page)).length).toBe(1);
  expect((await chatCalls(page))[0]?.request.messages[0]?.images).toEqual([{ mimeType: "image/png", data: PNG }]);
});

test("Delete all chats asks first, then empties the list", async ({ page }) => {
  await openReady(page, { store: { conversations: [plain("c1", "First chat"), plain("c2", "Second chat")] } });
  await expect(page.getByRole("button", { name: "Second chat", exact: true })).toBeVisible();
  await page.getByRole("button", { name: "Delete all chats…" }).click();
  const confirm = page.getByRole("group", { name: /^Delete all 2 saved chats\? This cannot be undone/ });
  await expect(confirm).toBeVisible();
  await confirm.getByRole("button", { name: "Cancel" }).click();
  await expect(page.getByRole("button", { name: "First chat", exact: true })).toBeVisible();
  expect(await callsOf(page, "delete_all_conversations")).toHaveLength(0);

  await page.getByRole("button", { name: "Delete all chats…" }).click();
  await page.getByRole("group", { name: /^Delete all 2 saved chats\?/ }).getByRole("button", { name: "Delete all" }).click();
  await expect(page.getByText("No saved chats yet.")).toBeVisible();
  await expect(page.getByRole("button", { name: "First chat", exact: true })).toHaveCount(0);
  expect(await callsOf(page, "delete_all_conversations")).toHaveLength(1);
});
