import { expect, test } from "@playwright/test";
import { callsOf, composer, hanging, openReady, providerError, replies, send, setScenario, stream } from "./harness";

// The chat window tells the Sky Dot (V6-3) what it is doing through `dot_set_state` and mirrors
// the same state in a status line for screen readers.

async function dotStates(page: Parameters<typeof callsOf>[0]): Promise<string[]> {
  return (await callsOf(page, "dot_set_state")).map((c) => (c.args as { state: string }).state);
}

/** The states in order, with repeats folded (React may re-send one after a re-render). */
function folded(states: string[]): string[] {
  return states.filter((s, i) => s !== states[i - 1]);
}

test("a streamed reply moves the Dot through typing, thinking and writing back to idle", async ({ page }) => {
  await openReady(page, { chat: stream(["Hello", " there", "!"], 120) });
  await expect.poll(() => dotStates(page)).toContain("idle");
  await send(page, "Hi");
  await expect(replies(page).last()).toContainText("Hello there!");
  await expect.poll(async () => (await dotStates(page)).at(-1)).toBe("idle");
  const seen = folded(await dotStates(page));
  expect(seen).toEqual(["idle", "typing", "thinking", "writing", "idle"]);
});

test("the status line names the state for screen readers, without echoing typing", async ({ page }) => {
  await openReady(page, { chat: hanging(["Partial"], 20) });
  const status = page.getByRole("status").filter({ hasText: /^Sky is / });
  await expect(status).toHaveText("Sky is ready");
  await composer(page).fill("Hi");
  await expect(status).toHaveText("Sky is ready");
  await composer(page).press("Enter");
  await expect(status).toHaveText("Sky is writing");
  await page.getByRole("button", { name: "Pause showing the reply" }).click();
  await expect(status).toHaveText("Sky is paused");
  expect(await dotStates(page)).toContain("paused");
});

test("a failed request shows the error state for a few seconds, then idle", async ({ page }) => {
  await openReady(page, { chat: [{ delay: 10, error: providerError("interrupted", "The connection was interrupted.") }] });
  await send(page, "Hi");
  await expect.poll(async () => (await dotStates(page)).at(-1)).toBe("error");
  await expect.poll(async () => (await dotStates(page)).at(-1), { timeout: 8000 }).toBe("idle");
  // Typing again after the failure is the next state, not a second error.
  await setScenario(page, { chat: stream(["ok"]) });
  await composer(page).fill("again");
  await expect.poll(async () => (await dotStates(page)).at(-1)).toBe("typing");
  expect(folded(await dotStates(page)).filter((s) => s === "error")).toHaveLength(1);
});
