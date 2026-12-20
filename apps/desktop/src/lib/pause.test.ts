import { describe, expect, it } from "vitest";
import { createPauseGate } from "./pause";

describe("createPauseGate", () => {
  it("delivers immediately while not paused", () => {
    const got: number[][] = [];
    const gate = createPauseGate<number>((items) => got.push(items));
    gate.push([1, 2]);
    expect(got).toEqual([[1, 2]]);
    expect(gate.held).toBe(0);
  });

  it("holds items while paused and delivers them in order on resume", () => {
    const got: number[][] = [];
    const gate = createPauseGate<number>((items) => got.push(items));
    gate.push([1]);
    gate.pause();
    expect(gate.paused).toBe(true);
    gate.push([2, 3]);
    gate.push([4]);
    expect(got).toEqual([[1]]);
    expect(gate.held).toBe(3);
    gate.resume();
    expect(got).toEqual([[1], [2, 3, 4]]);
    expect(gate.paused).toBe(false);
    expect(gate.held).toBe(0);
    gate.push([5]);
    expect(got[got.length - 1]).toEqual([5]);
  });

  it("resume with nothing held delivers nothing; empty pushes are ignored", () => {
    const got: number[][] = [];
    const gate = createPauseGate<number>((items) => got.push(items));
    gate.pause();
    gate.push([]);
    gate.resume();
    expect(got).toEqual([]);
  });

  it("can pause and resume repeatedly", () => {
    const got: string[][] = [];
    const gate = createPauseGate<string>((items) => got.push(items));
    gate.pause();
    gate.push(["a"]);
    gate.resume();
    gate.pause();
    gate.push(["b"]);
    gate.resume();
    expect(got).toEqual([["a"], ["b"]]);
  });
});
