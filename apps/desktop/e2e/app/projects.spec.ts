import { expect, test } from "@playwright/test";
import type { SeedConversation } from "../../src/lab/harness/store";
import { callsOf, chatCalls, composer, openReady, providerError, send, setScenario, stream } from "./harness";

// Projects against the fake store: creating one, chatting in it with its instructions, moving and
// searching chats, and deleting it without losing chats.

const chat = (id: string, title: string, projectId?: string): SeedConversation => ({
  id,
  title,
  ...(projectId !== undefined && { projectId }),
  messages: [
    { id: `${id}-u`, parentId: null, role: "user", content: "Hi", status: "complete" },
    { id: `${id}-a`, parentId: `${id}-u`, role: "assistant", content: "Hello", status: "complete" },
  ],
});
const garden = { id: "p1", name: "Garden", instructions: "Answer as a gardener.", folder: "/home/me/garden" };
const rail = "#sky-history";

test("a new project sends its instructions with the chats started in it", async ({ page }) => {
  await openReady(page, {
    store: { conversations: [], pickedFolder: "/home/me/plants" },
    chat: stream(["Water them."]),
  });
  const list = page.locator(rail);
  await list.getByRole("button", { name: "New project" }).click();
  await expect(list.getByLabel("Name")).toBeFocused();
  await expect(list.getByRole("button", { name: "Save" })).toBeDisabled();
  await list.getByLabel("Name").fill("Plants");
  await list.getByLabel("Instructions").fill("Answer in one sentence.");
  await list.getByRole("button", { name: "Choose folder…" }).click();
  await expect(list.getByText("/home/me/plants")).toBeVisible();
  await list.getByRole("button", { name: "Save" }).click();

  await expect(list.getByText("No chats yet.")).toBeVisible();
  await list.getByRole("button", { name: "New chat in Plants" }).click();
  await expect(page.getByText("Project: Plants")).toBeVisible();
  await expect(composer(page)).toBeFocused();
  await send(page, "My tomatoes?");
  await expect.poll(async () => (await chatCalls(page)).length).toBeGreaterThan(0); // a title request may follow
  // Tools are off, so the folder is not named.
  expect((await chatCalls(page))[0]?.request.messages[0]).toEqual({ role: "system", content: "Answer in one sentence." });
  const [created] = await callsOf(page, "create_conversation");
  expect(created?.args).toMatchObject({ projectId: expect.stringMatching(/^p/) });
  await expect(list.getByRole("list", { name: "Plants" }).getByRole("listitem")).toHaveCount(1);

  // The general "New chat" leaves the project.
  await list.getByRole("button", { name: "New chat", exact: true }).first().click();
  await expect(page.getByText("Project: Plants")).toBeHidden();
});

test("a failed save keeps the form and its text", async ({ page }) => {
  await openReady(page, {
    store: { conversations: [] },
    failOnce: { create_project: providerError("invalidRequest", "disk busy") },
  });
  const list = page.locator(rail);
  await list.getByRole("button", { name: "New project" }).click();
  await list.getByLabel("Name").fill("Plants");
  await list.getByLabel("Name").press("Enter");
  await expect(list.getByRole("alert")).toContainText("disk busy");
  await expect(list.getByLabel("Name")).toHaveValue("Plants");
  await list.getByRole("button", { name: "Save" }).click();
  await expect(list.getByRole("button", { name: "New chat in Plants" })).toBeVisible();
});

test("a chat moves into a project and uses its instructions from then on", async ({ page }) => {
  await openReady(page, { store: { conversations: [chat("c1", "Tomatoes")], projects: [garden] }, chat: stream(["ok"]) });
  const list = page.locator(rail);
  await list.getByRole("button", { name: "Tomatoes", exact: true }).click();
  await list.getByRole("button", { name: "Actions for Tomatoes" }).click();
  await list.getByRole("button", { name: "Move to project" }).click();
  await expect(list.getByLabel("Project of this chat")).toBeFocused();
  await list.getByLabel("Project of this chat").selectOption("Garden");
  await list.getByRole("button", { name: "Move", exact: true }).click();
  await expect(list.getByText("Moved to Garden.")).toBeVisible();
  await expect(list.getByRole("list", { name: "Garden" }).getByRole("button", { name: "Tomatoes", exact: true })).toBeVisible();
  await expect(page.getByText("Project: Garden")).toBeVisible();
  await send(page, "And now?");
  await expect.poll(async () => (await chatCalls(page)).length).toBeGreaterThan(0); // a title request may follow
  expect((await chatCalls(page))[0]?.request.messages[0]?.content).toBe("Answer as a gardener.");
});

test("a search finds projects by name and shows a chat's project", async ({ page }) => {
  await openReady(page, { store: { conversations: [chat("c1", "Gardening", "p1"), chat("c2", "Taxes")], projects: [garden] } });
  const list = page.locator(rail);
  await expect(list.getByRole("button", { name: "Gardening", exact: true })).toBeHidden();
  await list.getByLabel("Search chats").fill("garden");
  await expect(list.getByRole("list", { name: "Search results" }).getByRole("button")).toHaveText("GardeningGarden");
  await list.getByRole("region", { name: "Matching projects" }).getByRole("button", { name: "Garden" }).click();
  await expect(list.getByLabel("Search chats")).toHaveValue("");
  await expect(list.getByRole("button", { name: "Gardening", exact: true })).toBeVisible();
});

test("deleting a project asks first and keeps its chats", async ({ page }) => {
  await openReady(page, { store: { conversations: [chat("c1", "Tomatoes", "p1")], projects: [garden] } });
  const list = page.locator(rail);
  await list.getByRole("button", { name: "Edit project Garden" }).click();
  await list.getByRole("button", { name: "Delete project…" }).click();
  expect(await callsOf(page, "delete_project")).toHaveLength(0);
  await list.getByRole("button", { name: "Delete project", exact: true }).click();
  await expect(list.getByText("Project deleted. Its chats are still there.")).toBeVisible();
  await expect(list.getByRole("button", { name: "Tomatoes", exact: true })).toBeVisible();
  await expect(list.getByRole("button", { name: "Edit project Garden" })).toHaveCount(0);
});

test("without the project's instructions nothing is sent", async ({ page }) => {
  await openReady(page, {
    store: { conversations: [chat("c1", "Tomatoes", "p1")], projects: [garden] },
    failures: { list_projects: providerError("ioError", "disk busy") },
    chat: stream(["ok"]),
  });
  const list = page.locator(rail);
  await expect(list.getByText(/Projects could not be listed/)).toBeVisible();
  await list.getByRole("button", { name: "Tomatoes", exact: true }).click();
  await send(page, "And now?");
  await expect(page.getByText(/the instructions of this chat's project could not be read/)).toBeVisible();
  expect(await chatCalls(page)).toHaveLength(0);
  // Reading them again works now, and the text is still there.
  await setScenario(page, { failures: {} });
  await list.getByRole("button", { name: "Try again" }).click();
  await expect(page.getByText("Project: Garden")).toBeVisible();
  await expect(composer(page)).toHaveValue("And now?");
  await composer(page).press("Enter");
  await expect.poll(async () => (await chatCalls(page)).length).toBeGreaterThan(0); // a title request may follow
});

test("Escape leaves the project form and gives focus back", async ({ page }) => {
  await openReady(page, { store: { conversations: [], projects: [garden] } });
  const list = page.locator(rail);
  await list.getByRole("button", { name: "Edit project Garden" }).click();
  await expect(list.getByLabel("Name")).toHaveValue("Garden");
  await page.keyboard.press("Escape");
  await expect(list.getByLabel("Name")).toBeHidden();
  await expect(list.getByRole("button", { name: "New chat", exact: true })).toBeFocused();
});
