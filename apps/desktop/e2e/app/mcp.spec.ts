import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";
import type { McpServer } from "../../src/lib/types";
import { callsOf, horizontalOverflow, openApp, openReady, providerError, setScenario } from "./harness";

// Settings, Tools: servers that bring more tools. The start question itself is a dialog of the system.

const files = (patch: Partial<McpServer> = {}): McpServer => ({
  id: "mcp.files",
  name: "Files",
  command: "npx",
  args: ["-y", "files-server", "/home/me/My Folder"],
  cwd: "/home/me",
  envNames: ["TOKEN"],
  running: false,
  error: null,
  tools: [],
  ...patch,
});
const tools = [{ name: "read_text", description: "Reads a text file" }];

const openTools = async (page: Page) => {
  await page.getByRole("button", { name: "Settings" }).click();
  await page.getByRole("tab", { name: "Tools" }).click();
};

test("a server is started after the system's question, shows its tools and is stopped", async ({ page }) => {
  await openReady(page, { mcp: [files()], mcpTools: tools });
  await openTools(page);
  const row = page.getByRole("listitem", { name: "Files" });
  await expect(row).toContainText('npx -y files-server "/home/me/My Folder"');
  await expect(row).toContainText("TOKEN");
  await expect(row).toContainText("Stopped");

  await row.getByRole("button", { name: "Start Files" }).click();
  await expect(page.getByText("Files is running.")).toBeVisible();
  await row.getByText("1 tool").click();
  await expect(row.getByText("Reads a text file")).toBeVisible();

  await row.getByRole("button", { name: "Stop Files" }).click();
  await expect(page.getByText("Files was stopped.")).toBeVisible();
  await expect(row).toContainText("Stopped");
});

test("a no in the system's question and a failed start are told apart", async ({ page }) => {
  await openReady(page, { mcp: [files()], mcpStart: false });
  await openTools(page);
  const start = page.getByRole("button", { name: "Start Files" });
  await start.click();
  await expect(page.getByText("Files was not started.")).toBeVisible();
  await expect(page.getByRole("listitem", { name: "Files" }).getByRole("alert")).toHaveCount(0);

  await setScenario(page, { failures: { mcp_start: providerError("unreachable", "npx: not found") } });
  await start.click();
  await expect(page.getByRole("listitem", { name: "Files" }).getByRole("alert")).toContainText("npx: not found");
  await expect(start).toBeEnabled();
});

test("a start that takes long can be stopped", async ({ page }) => {
  await openReady(page, { mcp: [files()], mcpStart: "hang" });
  await openTools(page);
  const row = page.getByRole("listitem", { name: "Files" });
  await row.getByRole("button", { name: "Start Files" }).click();
  await expect(row).toContainText("The first start can take over a minute");
  await expect(row.getByRole("button", { name: "Remove Files" })).toBeDisabled();
  await row.getByRole("button", { name: "Stop Files" }).click();
  await expect(row.getByRole("button", { name: "Start Files" })).toBeEnabled();
  await expect(row).toContainText("Stopped");
  await expect(row.getByRole("alert")).toHaveCount(0);
});

test("removing asks first", async ({ page }) => {
  await openReady(page, { mcp: [files()] });
  await openTools(page);
  const remove = page.getByRole("button", { name: "Remove Files" });
  await remove.click();
  const question = page.getByRole("alertdialog", { name: "Remove Files" });
  await expect(question.getByRole("button", { name: "Cancel" })).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(remove).toBeFocused();
  expect(await callsOf(page, "mcp_remove")).toHaveLength(0);

  await remove.click();
  await question.getByRole("button", { name: "Remove" }).click();
  await expect(page.getByText("No server is connected.")).toBeVisible();
  await expect(page.getByText("Files was removed.")).toBeVisible();
});

test("a pasted configuration fills the form; nothing starts by itself", async ({ page }) => {
  await openReady(page, { store: { conversations: [], pickedFolder: "/home/me/work" } });
  await openTools(page);
  await page.getByRole("button", { name: "Add server" }).click();
  const form = page.getByRole("form", { name: "Add server" });
  await expect(form.getByLabel("Name", { exact: true })).toBeFocused();

  await form.getByText("Fill in from JSON").click();
  const json = form.getByLabel("Configuration from the server's instructions");
  await json.fill('{"mcpServers": {"web": {"url": "https://example.com"}}}');
  await form.getByRole("button", { name: "Fill in the form" }).click();
  await expect(form.getByRole("alert")).toContainText("only start servers on this computer");
  await json.fill('{"mcpServers": {"notes": {"command": "uvx", "args": ["notes-server", "a b"], "env": {"KEY": "secret-value"}}}}');
  await form.getByRole("button", { name: "Fill in the form" }).click();
  await expect(json).toHaveValue("");
  await expect(form.getByLabel("Command (program without arguments)")).toHaveValue("uvx");
  await expect(form.getByLabel("Value of variable 1")).toHaveAttribute("type", "password");
  await form.getByRole("button", { name: "Choose folder…" }).click();
  await expect(form.getByText("/home/me/work")).toBeVisible();

  await form.getByRole("button", { name: "Add", exact: true }).click();
  await expect(page.getByText("notes was added. It is not running yet.")).toBeVisible();
  expect((await callsOf(page, "mcp_add")).map((c) => c.args)).toEqual([
    { server: { name: "notes", command: "uvx", args: ["notes-server", "a b"], cwd: "/home/me/work", env: { KEY: "secret-value" } } },
  ]);
  expect(await callsOf(page, "mcp_start")).toHaveLength(0);
  await expect(page.getByText("secret-value")).toHaveCount(0);
});

test("a missing command is named and a refused server keeps the form", async ({ page }) => {
  await openReady(page, { failures: { mcp_add: providerError("config", "credential store is locked") } });
  await openTools(page);
  await page.getByRole("button", { name: "Add server" }).click();
  const form = page.getByRole("form", { name: "Add server" });
  await form.getByLabel("Name", { exact: true }).fill("a");
  await form.getByRole("button", { name: "Add", exact: true }).click();
  await expect(form.getByRole("alert")).toHaveText("Enter the command that starts the server.");
  await form.getByLabel("Command (program without arguments)").fill("b");
  await form.getByRole("button", { name: "Add", exact: true }).click();
  await expect(form.getByRole("alert")).toContainText("credential store is locked");
  await expect(form.getByLabel("Name", { exact: true })).toHaveValue("a");
});

test.describe("in German", () => {
  test.use({ locale: "de-DE", viewport: { width: 420, height: 560 } });
  test("the page fits a narrow window and has no accessibility findings", async ({ page }) => {
    await openApp(page, { mcp: [files({ running: true, tools })] });
    await page.getByRole("button", { name: "Einstellungen" }).click();
    await page.getByRole("tab", { name: "Werkzeuge" }).click();
    await page.getByRole("button", { name: "Server hinzufügen" }).click();
    await page.getByRole("button", { name: "Variable hinzufügen" }).click();
    await page.getByRole("listitem", { name: "Files" }).getByText("1 Werkzeug").click();
    expect(await horizontalOverflow(page)).toEqual([]);
    const axePage = page as unknown as ConstructorParameters<typeof AxeBuilder>[0]["page"];
    expect((await new AxeBuilder({ page: axePage }).analyze()).violations).toEqual([]);
    if (process.env.SHOT) for (const [i, name] of ["Verbundene Werkzeug-Server", "Variable hinzufügen"].entries()) {
      await page.getByText(name).last().scrollIntoViewIfNeeded();
      await page.screenshot({ path: `${process.env.SHOT}/mcp-420-${i}.png` });
    }
  });
});
