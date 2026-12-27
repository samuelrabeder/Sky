import { describe, expect, it } from "vitest";
import { parseSpeechModelEvent, speechModelPercent, type SpeechModelStatus } from "./speechModel";

const STATUS: SpeechModelStatus = {
  state: "downloading",
  completed: 10,
  total: 100,
  problem: null,
  managed: true,
  credits: [],
};

describe("parseSpeechModelEvent", () => {
  it("accepts a status and ignores anything else", () => {
    expect(parseSpeechModelEvent({ payload: STATUS })).toEqual(STATUS);
    for (const payload of [null, "x", {}, { ...STATUS, state: "other" }, { ...STATUS, completed: "10" }, { ...STATUS, credits: null }]) {
      expect(parseSpeechModelEvent({ payload })).toBeUndefined();
    }
  });
});

describe("speechModelPercent", () => {
  it("rounds down and stays within bounds", () => {
    expect(speechModelPercent({ completed: 0, total: 672 })).toBe(0);
    expect(speechModelPercent({ completed: 671, total: 672 })).toBe(99);
    expect(speechModelPercent({ completed: 672, total: 672 })).toBe(100);
    expect(speechModelPercent({ completed: 5, total: 0 })).toBe(0);
  });
});
