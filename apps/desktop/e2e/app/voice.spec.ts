import { expect, test, type Page } from "@playwright/test";
import type { AppSettings } from "../../src/lib/types";
import { defaultScenario } from "../../src/lab/harness/backend";
import { callsOf, chatCalls, composer, openReady, replies, setScenario, stream } from "./harness";

const BASE: AppSettings = {
  theme: "system",
  language: "en",
  hotkey: "CommandOrControl+Shift+Space",
  autostart: false,
  alwaysOnTop: false,
  defaultChatModel: null,
  firstRunCompleted: true,
  systemPrompt: "",
  autoCompress: true,
  tools: { enabled: false },
  resources: { profile: "balanced", ramBudgetMib: null, vramBudgetMib: null, idleUnloadSecs: null },
  voice: { enabled: true, pttHotkey: "Control+Space", autoSend: false, language: "auto" },
};
const withVoice = (patch: Partial<AppSettings["voice"]>): AppSettings => ({
  ...BASE,
  voice: { ...BASE.voice, ...patch },
});

/** Sends a `voice.*` event as the backend does. */
async function voiceEvent(page: Page, name: string, payload: object): Promise<void> {
  await page.evaluate(
    ([topic, body]) => {
      const mock = window.__skyMock;
      if (!mock) throw new Error("fake backend missing");
      return mock.emitSky(topic, body);
    },
    [`voice.${name}`, payload] as const,
  );
}

/** A whole recording as the backend reports it, ending in `text`. */
async function dictate(page: Page, text: string): Promise<void> {
  await voiceEvent(page, "state", { kind: "state", state: "listening" });
  await voiceEvent(page, "level", { kind: "level", db: -30 });
  await voiceEvent(page, "partial", { kind: "partial", text });
  await voiceEvent(page, "state", { kind: "state", state: "transcribing" });
  await voiceEvent(page, "transcript", { kind: "transcript", text });
  await voiceEvent(page, "state", { kind: "state", state: "idle" });
}

const mic = (page: Page) => page.getByRole("button", { name: /^(Dictate|Finish dictation)$/ });

test("there is no microphone while voice input is off", async ({ page }) => {
  await openReady(page, { settings: withVoice({ enabled: false }) });
  await expect(mic(page)).toHaveCount(0);
});

test("a click on the microphone asks the backend to toggle the recording", async ({ page }) => {
  await openReady(page, { settings: withVoice({}) });
  await mic(page).click();
  expect(await callsOf(page, "voice_toggle")).toHaveLength(1);
  await voiceEvent(page, "state", { kind: "state", state: "listening" });
  await expect(page.getByRole("button", { name: "Finish dictation" })).toHaveAttribute("aria-pressed", "true");
  await expect(page.getByText(/Listening/)).toBeVisible();
  await page.getByRole("button", { name: "Finish dictation" }).click();
  expect(await callsOf(page, "voice_toggle")).toHaveLength(2);
});

test("dictated text is added after the draft and never replaces it", async ({ page }) => {
  await openReady(page, { settings: withVoice({}) });
  await composer(page).fill("Dear Anna,");
  await dictate(page, "thank you for the file");
  await expect(composer(page)).toHaveValue("Dear Anna, thank you for the file");
  expect(await chatCalls(page)).toHaveLength(0);
});

test("text typed while recording is kept", async ({ page }) => {
  await openReady(page, { settings: withVoice({}) });
  await voiceEvent(page, "state", { kind: "state", state: "listening" });
  await composer(page).fill("typed meanwhile");
  await voiceEvent(page, "transcript", { kind: "transcript", text: "and spoken" });
  await expect(composer(page)).toHaveValue("typed meanwhile and spoken");
});

test("live text and a notice for a recording with no speech", async ({ page }) => {
  await openReady(page, { settings: withVoice({}) });
  await voiceEvent(page, "state", { kind: "state", state: "listening" });
  await voiceEvent(page, "partial", { kind: "partial", text: "guten ta" });
  await expect(page.getByText("guten ta")).toBeVisible();
  await voiceEvent(page, "noSpeech", { kind: "noSpeech" });
  await voiceEvent(page, "state", { kind: "state", state: "idle" });
  await expect(page.getByRole("alert").filter({ hasText: "Nothing was heard" })).toBeVisible();
  await expect(composer(page)).toHaveValue("");
  await page.getByRole("button", { name: "Dismiss" }).click();
  await expect(page.getByText("Nothing was heard")).toHaveCount(0);
});

test("Esc discards a running recording", async ({ page }) => {
  await openReady(page, { settings: withVoice({}) });
  await voiceEvent(page, "state", { kind: "state", state: "listening" });
  await expect(page.getByRole("button", { name: "Finish dictation" })).toBeVisible();
  // The key listener is attached by an effect after the render that shows the button.
  await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
  await page.keyboard.press("Escape");
  await expect.poll(async () => (await callsOf(page, "voice_cancel")).length).toBe(1);
  // Not recording any more: Esc does nothing for voice.
  await voiceEvent(page, "state", { kind: "state", state: "idle" });
  await expect(page.getByRole("button", { name: "Dictate" })).toHaveAttribute("aria-pressed", "false");
  await page.keyboard.press("Escape");
  expect(await callsOf(page, "voice_cancel")).toHaveLength(1);
});

test("a failed start shows the reason", async ({ page }) => {
  await openReady(page, { settings: withVoice({}) });
  await setScenario(page, {
    failures: { voice_toggle: { code: "invalidRequest", message: "No microphone could be opened." } },
  });
  await mic(page).click();
  await expect(page.getByRole("alert").filter({ hasText: "No microphone could be opened." })).toBeVisible();
});

test.describe("auto-send", () => {
  test("is off by default: the text waits in the draft", async ({ page }) => {
    await openReady(page, { settings: withVoice({ autoSend: false }) });
    await dictate(page, "what time is it");
    await expect(composer(page)).toHaveValue("what time is it");
    expect(await chatCalls(page)).toHaveLength(0);
  });

  test("sends an empty draft to a local model", async ({ page }) => {
    await openReady(page, { settings: withVoice({ autoSend: true }), chat: stream(["It is noon."]) });
    await dictate(page, "what time is it");
    await expect(replies(page).last()).toContainText("It is noon.");
    expect((await chatCalls(page))[0]?.request.messages).toEqual([{ role: "user", content: "what time is it" }]);
    await expect(composer(page)).toHaveValue("");
  });

  test("does not send when there was a draft", async ({ page }) => {
    await openReady(page, { settings: withVoice({ autoSend: true }) });
    await composer(page).fill("Summarise this:");
    await dictate(page, "the minutes of Monday");
    await expect(composer(page)).toHaveValue("Summarise this: the minutes of Monday");
    expect(await chatCalls(page)).toHaveLength(0);
  });

  test("does not send when the user typed while speaking", async ({ page }) => {
    await openReady(page, { settings: withVoice({ autoSend: true }) });
    await voiceEvent(page, "state", { kind: "state", state: "listening" });
    await composer(page).fill("wait");
    await voiceEvent(page, "transcript", { kind: "transcript", text: "go on" });
    await expect(composer(page)).toHaveValue("wait go on");
    expect(await chatCalls(page)).toHaveLength(0);
  });
});

test.describe("settings", () => {
  const openVoiceTab = async (page: Page) => {
    await page.getByRole("button", { name: "Settings" }).click();
    await page.getByRole("tab", { name: "Voice" }).click();
  };

  test("turning voice input on saves it", async ({ page }) => {
    await openReady(page, { settings: withVoice({ enabled: false }) });
    await openVoiceTab(page);
    await page.getByRole("checkbox", { name: /Dictate by voice/ }).check();
    await expect.poll(async () => (await callsOf(page, "update_settings")).length).toBe(1);
    const patch = (await callsOf(page, "update_settings"))[0]?.args as { patch: { voice: AppSettings["voice"] } };
    expect(patch.patch.voice).toEqual({ enabled: true, pttHotkey: "Control+Space", autoSend: false, language: "auto" });
  });

  test("missing models in a folder of the user are explained", async ({ page }) => {
    const { speechModel } = defaultScenario();
    await openReady(page, {
      settings: withVoice({}),
      speechModel: { ...speechModel, state: "missing", completed: 0, managed: false },
      voice: {
        available: true,
        modelsMissing: ["silero_vad.onnx"],
        loaded: false,
        state: "idle",
        hotkey: { accelerator: "Control+Space", registered: true, problem: null, warning: null, suggestion: null },
      },
    });
    await openVoiceTab(page);
    await expect(page.getByText(/voice models are not installed/)).toBeVisible();
    await expect(page.getByText(/silero_vad\.onnx/)).toBeVisible();
    await expect(page.getByRole("region", { name: "Speech model" })).toHaveCount(0);
  });

  test("the speech model is downloaded only on request, with its licences shown first", async ({ page }) => {
    const { speechModel } = defaultScenario();
    await openReady(page, {
      settings: withVoice({}),
      speechModel: { ...speechModel, state: "missing", completed: 0 },
    });
    await openVoiceTab(page);
    const card = page.getByRole("region", { name: "Speech model" });
    await expect(card.getByText(/Licence: CC BY 4\.0/)).toBeVisible();
    await expect(card.getByText(/Licence: MIT/)).toBeVisible();
    await expect(card.getByRole("button", { name: "Delete" })).toHaveCount(0);
    expect(await callsOf(page, "voice_model_install")).toHaveLength(0);

    await card.getByRole("button", { name: "Download (672 MB)" }).click();
    const stop = card.getByRole("button", { name: "Stop" });
    await expect(stop).toBeFocused();
    expect(await callsOf(page, "voice_model_install")).toHaveLength(1);
    expect(await callsOf(page, "voice_model_cancel")).toHaveLength(0);

    await voiceEvent(page, "model", { ...speechModel, state: "downloading", completed: 336_125_623 });
    await expect(card.getByRole("progressbar")).toHaveAttribute("aria-valuenow", "50");
    await voiceEvent(page, "model", speechModel);
    await expect(card.getByText("Installed (672 MB).")).toBeVisible();
    await expect(card.getByRole("button", { name: "Check files" })).toBeFocused();
  });

  test("a stopped or failed download can be continued", async ({ page }) => {
    const { speechModel } = defaultScenario();
    await openReady(page, {
      settings: withVoice({}),
      speechModel: { ...speechModel, state: "downloading", completed: 100_000_000 },
    });
    await openVoiceTab(page);
    const card = page.getByRole("region", { name: "Speech model" });
    await card.getByRole("button", { name: "Stop" }).click();
    await expect(card.getByText(/^100 MB are already here/)).toBeVisible();
    await expect(card.getByRole("button", { name: "Continue download" })).toBeVisible();
    await voiceEvent(page, "model", { ...speechModel, state: "missing", completed: 100_000_000, problem: "network" });
    await expect(card.getByRole("alert")).toContainText("could not be reached");
    await card.getByRole("button", { name: "Continue download" }).click();
    await expect(card.getByRole("alert")).toHaveCount(0);
  });

  test("the speech model is deleted after a second click", async ({ page }) => {
    await openReady(page, { settings: withVoice({ enabled: false }) });
    await openVoiceTab(page);
    const card = page.getByRole("region", { name: "Speech model" });
    await card.getByRole("button", { name: "Delete" }).click();
    await card.getByRole("button", { name: "Keep" }).click();
    expect(await callsOf(page, "voice_model_remove")).toHaveLength(0);
    await card.getByRole("button", { name: "Delete" }).click();
    await card.getByRole("button", { name: "Delete now" }).click();
    // Voice input is off and nothing is left: nothing to offer.
    await expect(card).toHaveCount(0);
    expect(await callsOf(page, "voice_model_remove")).toHaveLength(1);
  });

  test("a taken key is reported with a suggestion that can be used", async ({ page }) => {
    await openReady(page, {
      settings: withVoice({}),
      voice: {
        available: true,
        modelsMissing: [],
        loaded: false,
        state: "idle",
        hotkey: {
          accelerator: "Control+Space",
          registered: false,
          problem: "The system does not hand out this key.",
          warning: null,
          suggestion: "Control+Alt+Space",
        },
      },
    });
    await openVoiceTab(page);
    await expect(page.getByText(/is not active: The system does not hand out this key/)).toBeVisible();
    await page.getByRole("button", { name: /^Use .*instead$/ }).click();
    await expect.poll(async () => (await callsOf(page, "update_settings")).length).toBe(1);
    const patch = (await callsOf(page, "update_settings"))[0]?.args as { patch: { voice: AppSettings["voice"] } };
    expect(patch.patch.voice.pttHotkey).toBe("Control+Alt+Space");
  });

  test("a build without the recognizer says so", async ({ page }) => {
    await openReady(page, {
      settings: withVoice({}),
      voice: {
        available: false,
        modelsMissing: [],
        loaded: false,
        state: "idle",
        hotkey: { accelerator: "Control+Space", registered: true, problem: null, warning: null, suggestion: null },
      },
    });
    await openVoiceTab(page);
    await expect(page.getByText(/no speech recognizer/)).toBeVisible();
    await expect(page.getByRole("region", { name: "Speech model" })).toHaveCount(0);
  });

  test("a build without the recognizer has no voice tab while voice input is off", async ({ page }) => {
    const { voice } = defaultScenario();
    await openReady(page, { settings: withVoice({ enabled: false }), voice: { ...voice, available: false } });
    await page.getByRole("button", { name: "Settings" }).click();
    await expect(page.getByRole("tab", { name: "Resources" })).toBeVisible();
    await expect(page.getByRole("tab", { name: "Voice" })).toHaveCount(0);
  });
});
