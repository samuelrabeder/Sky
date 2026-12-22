import { describe, expect, it } from "vitest";
import {
  canAutoSend,
  IDLE_VIEW,
  insertDictation,
  levelFromDb,
  parseVoiceEvent,
  reduceDictation,
  type AutoSendContext,
  type DictationView,
  type VoiceEvent,
  voiceBlocker,
} from "./voice";

const payload = (p: unknown) => ({ payload: p });

describe("parseVoiceEvent", () => {
  it("accepts every event the backend sends", () => {
    expect(parseVoiceEvent(payload({ kind: "state", state: "listening" }))).toEqual({
      kind: "state",
      state: "listening",
    });
    expect(parseVoiceEvent(payload({ kind: "level", db: -31.5 }))).toEqual({ kind: "level", db: -31.5 });
    expect(parseVoiceEvent(payload({ kind: "partial", text: "hallo" }))).toEqual({ kind: "partial", text: "hallo" });
    expect(parseVoiceEvent(payload({ kind: "transcript", text: "hallo welt" }))).toEqual({
      kind: "transcript",
      text: "hallo welt",
    });
    expect(parseVoiceEvent(payload({ kind: "error", message: "x" }))).toEqual({ kind: "error", message: "x" });
    for (const kind of ["noSpeech", "timeout", "autoStopped"] as const) {
      expect(parseVoiceEvent(payload({ kind }))).toEqual({ kind });
    }
  });

  it("ignores anything malformed", () => {
    for (const bad of [
      null,
      undefined,
      "x",
      42,
      {},
      { kind: "nope" },
      { kind: "state", state: "recording" },
      { kind: "state" },
      { kind: "level", db: "loud" },
      { kind: "level", db: Number.NaN },
      { kind: "transcript" },
      { kind: "transcript", text: 5 },
      { kind: "error" },
    ]) {
      expect(parseVoiceEvent(payload(bad)), JSON.stringify(bad)).toBeUndefined();
    }
  });
});

describe("levelFromDb", () => {
  it("maps -60 dBFS to 0 and -10 dBFS to 1, clamped", () => {
    expect(levelFromDb(-60)).toBe(0);
    expect(levelFromDb(-35)).toBeCloseTo(0.5);
    expect(levelFromDb(-10)).toBe(1);
    expect(levelFromDb(0)).toBe(1);
    expect(levelFromDb(-120)).toBe(0);
    expect(levelFromDb(Number.NaN)).toBe(0);
    expect(levelFromDb(-Infinity)).toBe(0);
  });
});

describe("reduceDictation", () => {
  const run = (events: VoiceEvent[], from: DictationView = IDLE_VIEW) => events.reduce(reduceDictation, from);

  it("follows a recording from start to transcript", () => {
    const listening = run([
      { kind: "state", state: "listening" },
      { kind: "level", db: -35 },
      { kind: "partial", text: "guten" },
    ]);
    expect(listening).toMatchObject({ state: "listening", partial: "guten" });
    expect(listening.level).toBeCloseTo(0.5);

    const done = run(
      [
        { kind: "state", state: "transcribing" },
        { kind: "transcript", text: "guten tag" },
        { kind: "state", state: "idle" },
      ],
      listening,
    );
    expect(done).toEqual(IDLE_VIEW);
  });

  it("ignores levels and partials that arrive after the recording ended", () => {
    expect(run([{ kind: "level", db: -20 }])).toEqual(IDLE_VIEW);
    expect(run([{ kind: "partial", text: "late" }])).toEqual(IDLE_VIEW);
  });

  it("keeps a notice until the next recording starts", () => {
    const noticed = run([{ kind: "noSpeech" }, { kind: "state", state: "idle" }]);
    expect(noticed.notice).toEqual({ kind: "noSpeech" });
    expect(run([{ kind: "state", state: "listening" }], noticed).notice).toBeNull();
  });

  it("an error shows its message; the recording ends only when a state event says so", () => {
    const during = run([{ kind: "state", state: "listening" }, { kind: "error", message: "No microphone" }]);
    expect(during.state).toBe("listening");
    expect(during.notice).toEqual({ kind: "error", message: "No microphone" });
    expect(run([{ kind: "state", state: "idle" }], during)).toEqual({ state: "idle", level: 0, partial: "", notice: { kind: "error", message: "No microphone" } });
  });

  it("explains timeouts and auto-stops", () => {
    expect(run([{ kind: "timeout" }]).notice).toEqual({ kind: "timeout" });
    expect(run([{ kind: "autoStopped" }]).notice).toEqual({ kind: "autoStopped" });
  });
});

describe("insertDictation", () => {
  it("never replaces the draft", () => {
    expect(insertDictation("Dear Anna,", "thank you for the file")).toBe("Dear Anna, thank you for the file");
    expect(insertDictation("a", "b")).toBe("a b");
  });

  it("uses an empty draft as it is, and keeps a new line a new line", () => {
    expect(insertDictation("", "hello")).toBe("hello");
    expect(insertDictation("Notes:\n", "first point")).toBe("Notes:\nfirst point");
    expect(insertDictation("Notes: ", "first point")).toBe("Notes: first point");
  });

  it("trims the dictated text and ignores an empty one", () => {
    expect(insertDictation("x", "  y  ")).toBe("x y");
    expect(insertDictation("keep me", "   ")).toBe("keep me");
    expect(insertDictation("keep me", "")).toBe("keep me");
  });

  it("does not interpret the dictated text", () => {
    expect(insertDictation("", "send it; rm -rf /")).toBe("send it; rm -rf /");
  });
});

describe("canAutoSend", () => {
  const ok: AutoSendContext = {
    enabled: true,
    draftEmptyAtStart: true,
    draftEmptyNow: true,
    hasAttachments: false,
    localModel: true,
    canSend: true,
    editing: false,
  };

  it("allows exactly the documented case", () => {
    expect(canAutoSend(ok)).toBe(true);
  });

  it("is off unless the setting is on", () => {
    expect(canAutoSend({ ...ok, enabled: false })).toBe(false);
  });

  it("each other condition alone blocks it", () => {
    for (const blocked of [
      { draftEmptyAtStart: false },
      { draftEmptyNow: false },
      { hasAttachments: true },
      { localModel: false },
      { canSend: false },
      { editing: true },
    ] satisfies Partial<AutoSendContext>[]) {
      expect(canAutoSend({ ...ok, ...blocked }), JSON.stringify(blocked)).toBe(false);
    }
  });
});

describe("voiceBlocker", () => {
  it("is null when the recognizer and the models are there", () => {
    expect(voiceBlocker({ available: true, modelsMissing: [] })).toBeNull();
  });

  it("names a build without the recognizer first", () => {
    expect(voiceBlocker({ available: false, modelsMissing: ["silero_vad.onnx"] })).toEqual({ kind: "noRecognizer" });
  });

  it("lists up to three missing files and counts the rest", () => {
    expect(voiceBlocker({ available: true, modelsMissing: ["a.onnx", "b.onnx"] })).toEqual({
      kind: "modelsMissing",
      shown: "a.onnx, b.onnx",
      more: 0,
    });
    expect(voiceBlocker({ available: true, modelsMissing: ["a", "b", "c", "d", "e"] })).toEqual({
      kind: "modelsMissing",
      shown: "a, b, c",
      more: 2,
    });
  });
});
