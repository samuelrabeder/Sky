import { expect, test } from "@playwright/test";
import {
  chatCalls,
  callsOf,
  composer,
  conversation,
  hanging,
  OPENAI,
  model,
  openReady,
  providerError,
  replies,
  send,
  setScenario,
  stream,
  trackPageErrors,
  userMessages,
} from "./harness";

test.use({ viewport: { width: 420, height: 560 } });

test("a sent message streams back as Markdown", async ({ page }) => {
  const errors = trackPageErrors(page);
  await openReady(page, {
    chat: stream(["# Title\n\n", "Some **bold** text", " and `code`.\n\n", "- one\n", "- two\n"], 40, 50),
  });
  await send(page, "Hello Sky");

  await expect(userMessages(page)).toHaveText(/Hello Sky/);
  await expect(composer(page)).toHaveValue("");
  // While the reply streams the log is busy and the Stop button replaces Send.
  await expect(conversation(page)).toHaveAttribute("aria-busy", "true");
  await expect(page.getByRole("button", { name: "Stop" })).toBeVisible();

  const reply = replies(page).last();
  await expect(reply.getByRole("heading", { level: 1, name: "Title" })).toBeVisible();
  await expect(reply.locator("strong")).toHaveText("bold");
  await expect(reply.locator("code")).toHaveText("code");
  await expect(reply.getByRole("listitem")).toHaveText(["one", "two"]);
  await expect(conversation(page)).toHaveAttribute("aria-busy", "false");
  await expect(page.getByRole("button", { name: "Send (Enter)" })).toBeVisible();
  // 50 completion tokens in 1000 ms of evaluation.
  await expect(reply.getByText("50.0 tok/s")).toBeVisible();
  await expect(page.getByRole("status").filter({ hasText: "Response complete." })).toHaveCount(1);

  const [call] = await chatCalls(page);
  expect(call?.providerId).toBe("ollama");
  expect(call?.request).toEqual({ model: "test-model:3b", messages: [{ role: "user", content: "Hello Sky" }] });
  expect(errors).toEqual([]);
});

test("Stop cancels the running request and marks the turn as stopped", async ({ page }) => {
  await openReady(page, { chat: hanging(["Partial ", "answer"]) });
  await send(page, "Tell me a long story");
  await expect(replies(page).last()).toContainText("Partial answer");

  await page.getByRole("button", { name: "Stop" }).click();
  await expect(replies(page).last().getByText("Stopped", { exact: true })).toBeVisible();
  const [chat] = await chatCalls(page);
  const cancels = await callsOf(page, "cancel_chat");
  expect(cancels.map((c) => c.args)).toEqual([{ requestId: chat?.requestId }]);
  // The partial text stays visible; the composer works again.
  await expect(replies(page).last()).toContainText("Partial answer");
  await expect(page.getByRole("button", { name: "Send (Enter)" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Settings" })).toBeEnabled();

  // The cancelled partial answer is not sent back; the question stays.
  await setScenario(page, { chat: stream(["Short answer"]) });
  await send(page, "Shorter please");
  await expect(replies(page).last()).toContainText("Short answer");
  const second = (await chatCalls(page))[1];
  expect(second?.request.messages).toEqual([{ role: "user", content: "Tell me a long story\n\nShorter please" }]);
});

test("Stop before the first token shows the turn as stopped", async ({ page }) => {
  await openReady(page, { chat: [{ hang: true }] });
  await send(page, "Hi");
  await expect(replies(page).last()).toContainText("Thinking…");
  await page.getByRole("button", { name: "Stop" }).click();
  await expect(replies(page).last().getByText("Stopped", { exact: true })).toBeVisible();
  await expect(replies(page).last().getByRole("button", { name: "Copy reply" })).toBeDisabled();
});

test("modelNotFound shows the backend message on the turn and re-checks the provider", async ({ page }) => {
  await openReady(page, { chat: [{ delay: 10, error: providerError("modelNotFound", "model 'test-model:3b' not found") }] });
  const before = (await callsOf(page, "list_providers")).length;
  await send(page, "Hi");
  await expect(replies(page).last().getByRole("alert")).toHaveText("model 'test-model:3b' not found");
  await expect(page.getByRole("button", { name: "Start a new chat" })).toHaveCount(0);
  // A failed request triggers a refresh of the provider state.
  await expect.poll(async () => (await callsOf(page, "list_providers")).length).toBeGreaterThan(before);
});

test("contextLength offers to start a new chat", async ({ page }) => {
  await openReady(page, { chat: [{ delay: 10, error: providerError("contextLength", "The conversation is too long for this model.") }] });
  await send(page, "Hi");
  await expect(replies(page).last().getByRole("alert")).toContainText("too long for this model");
  await page.getByRole("button", { name: "Start a new chat" }).click();
  await expect(conversation(page)).toHaveCount(0);
  await expect(page.getByText("Ask anything")).toBeVisible();
});

test("rateLimited with a retry hint tells the user how long to wait", async ({ page }) => {
  await openReady(page, { chat: [{ error: providerError("rateLimited", "Too many requests.", { retryAfterMs: 2500 }) }] });
  await send(page, "Hi");
  await expect(replies(page).last().getByRole("alert")).toHaveText("Too many requests. Retry in 3 s.");
});

test("an error in the middle of the stream keeps the partial text and shows the error", async ({ page }) => {
  await openReady(page, {
    chat: [
      { delay: 10, event: { type: "delta", content: "The first half" } },
      { delay: 50, error: providerError("interrupted", "The connection to the model was interrupted.") },
    ],
  });
  await send(page, "Hi");
  const reply = replies(page).last();
  await expect(reply.getByRole("alert")).toHaveText("The connection to the model was interrupted.");
  await expect(reply).toContainText("The first half");
  await expect(conversation(page)).toHaveAttribute("aria-busy", "false");
  await expect(page.getByRole("button", { name: "Send (Enter)" })).toBeVisible();
  // Regenerate is offered again and sends the same question.
  await setScenario(page, { chat: stream(["Second try"]) });
  await reply.getByRole("button", { name: "Regenerate reply" }).click();
  await expect(replies(page)).toHaveCount(1);
  await expect(replies(page).last()).toContainText("Second try");
  const calls = await chatCalls(page);
  expect(calls[1]?.request.messages).toEqual([{ role: "user", content: "Hi" }]);
});

test("Regenerate replaces the last reply and sends the same history", async ({ page }) => {
  await openReady(page, { chatQueue: [stream(["First answer"]), stream(["Other answer"])] });
  await send(page, "Question");
  await expect(replies(page).last()).toContainText("First answer");
  await replies(page).last().getByRole("button", { name: "Regenerate reply" }).click();
  await expect(replies(page).last()).toContainText("Other answer");
  await expect(replies(page)).toHaveCount(1);
  await expect(page.getByText("First answer")).toHaveCount(0);
  const calls = await chatCalls(page);
  expect(calls).toHaveLength(2);
  expect(calls[1]?.request.messages).toEqual(calls[0]?.request.messages);
  expect(calls[1]?.requestId).not.toBe(calls[0]?.requestId);
  // Focus goes back to the composer (the replaced reply's buttons are gone).
  await expect(composer(page)).toBeFocused();
});

test("Edit puts the last message into the composer and replaces it when sent", async ({ page }) => {
  await openReady(page, { chatQueue: [stream(["Answer one"]), stream(["Answer two"]), stream(["Answer three"])] });
  await send(page, "First question");
  await expect(replies(page).last()).toContainText("Answer one");
  await send(page, "Second questoin");
  await expect(replies(page).last()).toContainText("Answer two");

  await composer(page).fill("draft text");
  await page.getByRole("button", { name: "Edit last message" }).click();
  await expect(page.getByRole("group", { name: "Editing last message" })).toBeVisible();
  await expect(composer(page)).toHaveValue("Second questoin");
  await expect(composer(page)).toBeFocused();

  // Esc cancels the edit and brings the draft back; nothing was sent.
  await page.keyboard.press("Escape");
  await expect(page.getByRole("group", { name: "Editing last message" })).toHaveCount(0);
  await expect(composer(page)).toHaveValue("draft text");
  expect(await callsOf(page, "plugin:window|hide")).toHaveLength(0);

  await page.getByRole("button", { name: "Edit last message" }).click();
  await composer(page).fill("Second question");
  await composer(page).press("Enter");
  await expect(replies(page).last()).toContainText("Answer three");
  await expect(userMessages(page)).toHaveCount(2);
  await expect(page.getByText("Second questoin")).toHaveCount(0);
  await expect(page.getByText("Answer two")).toHaveCount(0);
  const calls = await chatCalls(page);
  expect(calls[2]?.request.messages).toEqual([
    { role: "user", content: "First question" },
    { role: "assistant", content: "Answer one" },
    { role: "user", content: "Second question" },
  ]);
  // The draft that was set aside comes back after the edit was sent.
  await expect(composer(page)).toHaveValue("draft text");
});

test("a remote provider is marked on the picker, the composer and each reply", async ({ page }) => {
  await openReady(page, {
    providers: [
      {
        id: "ollama",
        name: "Ollama",
        kind: "local",
        endpoint: "http://127.0.0.1:11434",
        preset: "ollama",
        requiresApiKey: false,
        hasApiKey: false,
        removable: false,
        canManageModels: true,
        endpointLocked: false,
        insecureTransport: false,
      },
      OPENAI,
    ],
    models: { ollama: [model("local-model")], openai: [model("gpt-test")] },
    settings: {
      theme: "system",
      language: "system",
      hotkey: "CommandOrControl+Shift+Space",
      autostart: false,
      alwaysOnTop: false,
      defaultChatModel: { providerId: "openai", modelId: "gpt-test" },
      firstRunCompleted: true,
      systemPrompt: "",
      autoCompress: true,
      tools: { enabled: false },
      resources: { profile: "balanced", ramBudgetMib: null, vramBudgetMib: null, idleUnloadSecs: null },
      voice: { enabled: false, pttHotkey: "Control+Space", autoSend: false, language: "auto" },
    },
    chat: [
      { delay: 10, event: { type: "redacted", count: 2, kinds: ["apiKey", "password"] } },
      ...stream(["Remote answer"]),
    ],
  });
  const trigger = page.getByRole("button", { name: /^Provider and model: OpenAI · gpt-test, remote provider$/ });
  await expect(trigger).toBeVisible();
  await expect(trigger.getByText("Cloud")).toBeVisible();
  await expect(composer(page)).toHaveAttribute("placeholder", "Message Sky… (sent to OpenAI)");

  await send(page, "my key is sk-test");
  const reply = replies(page).last();
  await expect(reply).toContainText("Remote answer");
  await expect(reply.getByText("Cloud", { exact: true })).toBeVisible();
  await expect(reply.getByText("OpenAI", { exact: true })).toBeVisible();
  await expect(reply.getByText("2 values were removed before sending (API key, password)")).toBeVisible();
  expect((await chatCalls(page))[0]?.providerId).toBe("openai");
});

test("Markdown in a reply cannot create links, images or scripts", async ({ page }) => {
  const requests: string[] = [];
  page.on("request", (r) => requests.push(r.url()));
  const dialogs: string[] = [];
  page.on("dialog", (d) => {
    dialogs.push(d.message());
    void d.dismiss();
  });
  const evil = [
    "<script>alert('x')</script>",
    '<img src="https://img.example.invalid/a.png" onerror="alert(1)">',
    '<a href="https://raw.example.invalid">raw link</a>',
    "[click me](javascript:alert(1))",
    "![tracking pixel](https://pixel.example.invalid/p.png)",
    "<https://auto.example.invalid/path>",
    "<iframe src=\"https://frame.example.invalid\"></iframe>",
  ].join("\n\n");
  await openReady(page, { chat: stream([evil]) });
  await send(page, "Show me");
  const reply = replies(page).last();
  await expect(reply.getByRole("button", { name: "Copy reply" })).toBeEnabled();

  for (const tag of ["a", "img", "script", "iframe"]) {
    await expect(conversation(page).locator(tag)).toHaveCount(0);
  }
  await expect(reply).toContainText("<script>alert('x')</script>");
  await expect(reply).toContainText("click me");
  await expect(reply).toContainText("(javascript:alert(1))");
  await expect(reply).toContainText("[image: tracking pixel (https://pixel.example.invalid/p.png), not loaded]");
  await expect(reply).toContainText("https://auto.example.invalid/path");
  expect(requests.filter((u) => u.includes("example.invalid"))).toEqual([]);
  expect(dialogs).toEqual([]);
});

test("a long reply with a 5,000-line code block stays usable", async ({ page, context }) => {
  await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  const lines = Array.from({ length: 5000 }, (_, i) => `line ${i + 1}: ${i === 42 ? "w".repeat(400) : "const x = 1;"}`);
  const code = lines.join("\n");
  const prose = "A long paragraph. ".repeat(200);
  await openReady(page, { chat: stream([`${prose}\n\n\`\`\`ts\n`, code.slice(0, 50_000), code.slice(50_000), "\n```\n\nEnd."], 30) });
  await send(page, "Give me a lot of code");
  const reply = replies(page).last();
  await expect(reply.getByText("End.")).toBeVisible({ timeout: 15_000 });

  const pre = reply.getByRole("region", { name: "ts code" });
  await expect(pre).toBeVisible();
  // The code block scrolls sideways itself; the conversation and the page do not.
  expect(await pre.evaluate((el) => el.scrollWidth > el.clientWidth)).toBe(true);
  expect(
    await page.evaluate(() => {
      const log = document.querySelector<HTMLElement>('[role="log"]');
      return log ? log.scrollWidth <= log.clientWidth + 1 : false;
    }),
  ).toBe(true);
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= document.documentElement.clientWidth)).toBe(true);

  // The composer stays on screen and usable.
  await expect(composer(page)).toBeInViewport({ ratio: 1 });
  await composer(page).fill("still works");
  await expect(page.getByRole("button", { name: "Send (Enter)" })).toBeEnabled();

  await reply.getByRole("button", { name: "Copy ts code" }).click();
  await expect(reply.getByRole("button", { name: "Copied: ts code" })).toBeVisible();
  const copied = await page.evaluate(() => navigator.clipboard.readText());
  expect(copied.split("\n")).toHaveLength(5000);
  expect(copied).toBe(code);
});

test("a very long message without spaces does not widen the conversation", async ({ page }) => {
  await openReady(page, { chat: stream(["y".repeat(3000)]) });
  await send(page, "x".repeat(3000));
  await expect(replies(page).last().getByRole("button", { name: "Copy reply" })).toBeEnabled();
  const widths = await page.evaluate(() => {
    const log = document.querySelector<HTMLElement>('[role="log"]');
    return { scroll: log?.scrollWidth ?? -1, client: log?.clientWidth ?? -1 };
  });
  expect(widths.scroll).toBeLessThanOrEqual(widths.client + 1);
  await expect(composer(page)).toBeInViewport({ ratio: 1 });
});

test("a message that cannot fit the context window is refused with a notice", async ({ page }) => {
  await openReady(page, { models: { ollama: [model("tiny", { capabilities: { ...model("x").capabilities, contextWindow: 256 } })] } });
  await send(page, "word ".repeat(2000));
  await expect(page.getByRole("alert")).toContainText("too long for the model's context window");
  expect(await chatCalls(page)).toHaveLength(0);
  // The text stays in the composer so it can be shortened.
  await expect(composer(page)).not.toHaveValue("");
});

test("Copy reply puts the reply's Markdown source on the clipboard", async ({ page, context }) => {
  await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  await openReady(page, { chat: stream(["Some **bold**", " text"]) });
  await send(page, "Hi");
  const reply = replies(page).last();
  await reply.getByRole("button", { name: "Copy reply" }).click();
  await expect(reply.getByRole("button", { name: "Copied: reply" })).toHaveText("Copied");
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe("Some **bold** text");
  // It goes back to "Copy" after a moment.
  await expect(reply.getByRole("button", { name: "Copy reply" })).toHaveText("Copy", { timeout: 3000 });
});

test("the conversation follows a streaming reply, and stops following when scrolled up", async ({ page }) => {
  const chunks = Array.from({ length: 40 }, (_, i) => `Paragraph ${i}.\n\n`);
  await openReady(page, { chatQueue: [stream(chunks, 20), hanging(chunks, 60)] });
  await send(page, "Long one");
  await expect(replies(page).last()).toContainText("Paragraph 39.");
  await expect(replies(page).last().getByRole("button", { name: "Copy reply" })).toBeEnabled();
  const atBottom = () =>
    page.evaluate(() => {
      const log = document.querySelector<HTMLElement>('[role="log"]');
      return log ? log.scrollHeight - log.scrollTop - log.clientHeight : -1;
    });
  await expect.poll(atBottom).toBeLessThan(2);

  await send(page, "Another");
  await expect(replies(page).last()).toContainText("Paragraph 4.");
  await conversation(page).evaluate((el) => {
    el.scrollTop = 0;
  });
  await expect(replies(page).last()).toContainText("Paragraph 20.", { timeout: 5000 });
  expect(await conversation(page).evaluate((el) => el.scrollTop)).toBeLessThan(5);
  await page.getByRole("button", { name: "Stop" }).click();
});

test("switching to a remote provider with a conversation asks first and starts a new chat", async ({ page }) => {
  await openReady(page, {
    providers: [
      {
        id: "ollama",
        name: "Ollama",
        kind: "local",
        endpoint: "http://127.0.0.1:11434",
        preset: "ollama",
        requiresApiKey: false,
        hasApiKey: false,
        removable: false,
        canManageModels: true,
        endpointLocked: false,
        insecureTransport: false,
      },
      OPENAI,
    ],
    models: { ollama: [model("local-model")], openai: [model("gpt-test")] },
  });
  await send(page, "Private question");
  await expect(replies(page).last()).toContainText("Hello from the fake backend.");

  await page.getByRole("button", { name: /^Provider and model:/ }).click();
  await page.getByRole("radio", { name: /OpenAI/ }).click();
  const confirm = page.getByRole("alertdialog", { name: "Switch to OpenAI" });
  await expect(confirm).toBeVisible();
  await expect(confirm.getByRole("button", { name: "Cancel" })).toBeFocused();
  // Esc cancels the pending switch only.
  await page.keyboard.press("Escape");
  await expect(confirm).toHaveCount(0);
  await expect(page.getByRole("dialog", { name: "Choose provider and model" })).toBeVisible();
  await expect(userMessages(page)).toHaveCount(1);

  await page.getByRole("radio", { name: /OpenAI/ }).click();
  await confirm.getByRole("button", { name: "Switch" }).click();
  await expect(userMessages(page)).toHaveCount(0);
  await expect(page.getByRole("button", { name: /^Provider and model: OpenAI · gpt-test, remote provider$/ })).toBeVisible();
  await send(page, "New question");
  await expect(replies(page).last()).toContainText("Hello from the fake backend.");
  const calls = await chatCalls(page);
  expect(calls[1]?.providerId).toBe("openai");
  expect(calls[1]?.request.messages).toEqual([{ role: "user", content: "New question" }]);
});

test("a remote provider is selected only after its key is accepted; nothing falls back to it (V6-8)", async ({ page }) => {
  await openReady(page, {
    providers: [
      {
        id: "ollama",
        name: "Ollama",
        kind: "local",
        endpoint: "http://127.0.0.1:11434",
        preset: "ollama",
        requiresApiKey: false,
        hasApiKey: false,
        removable: false,
        canManageModels: true,
        endpointLocked: false,
        insecureTransport: false,
      },
      OPENAI,
    ],
    models: { ollama: [model("local-model")], openai: [model("gpt-test")] },
    status: { openai: { state: "unavailable", reason: "the API key was rejected" } },
  });

  await page.getByRole("button", { name: /^Provider and model:/ }).click();
  await page.getByRole("radio", { name: /OpenAI/ }).click();
  await expect(page.getByText("Sky stays with the current provider: OpenAI is not available (the API key was rejected).")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("button", { name: /^Provider and model: Ollama · local-model/ })).toBeVisible();

  // The local provider keeps answering; no request goes to the rejected one.
  await send(page, "Still local?");
  await expect(replies(page).last()).toContainText("Hello from the fake backend.");
  expect((await chatCalls(page)).map((c) => c.providerId)).toEqual(["ollama"]);

  // Once the key works, the same pick switches.
  await setScenario(page, { status: {} });
  await page.getByRole("button", { name: /^Provider and model:/ }).click();
  await page.getByRole("radio", { name: /OpenAI/ }).click();
  const confirm = page.getByRole("alertdialog", { name: "Switch to OpenAI" });
  await confirm.getByRole("button", { name: "Switch" }).click();
  await expect(page.getByRole("button", { name: /^Provider and model: OpenAI · gpt-test, remote provider$/ })).toBeVisible();
});
