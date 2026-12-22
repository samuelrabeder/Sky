import { describe, expect, it } from "vitest";
import { memoryRoom } from "./memory";
import { parseStoredUsage } from "./persist";

describe("memoryRoom", () => {
  it("is what the plan leaves, up to the cap", () => {
    expect(memoryRoom({ estimate: 100, budget: 5000 })).toBe(800);
    expect(memoryRoom({ estimate: 100.5, budget: 400 })).toBe(299);
    expect(memoryRoom({ estimate: 400, budget: 400 })).toBe(0);
  });
  it("is the cap when the model's window is unknown", () => {
    expect(memoryRoom({ estimate: 90_000, budget: null })).toBe(800);
  });
});

it("reads the number of used memories back, but nothing malformed", () => {
  expect(parseStoredUsage({ memoryUsed: 2 })).toEqual({ memoryUsed: 2 });
  for (const memoryUsed of [0, -1, "2", null]) expect(parseStoredUsage({ memoryUsed })).toEqual({});
});
