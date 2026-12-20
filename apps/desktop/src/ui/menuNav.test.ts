import { describe, expect, it } from "vitest";
import { firstEnabled, lastEnabled, nextEnabled, typeahead, typeaheadBuffer } from "./menuNav";

const items = [{ label: "Copy" }, { label: "Cut", disabled: true }, { label: "Paste" }, { label: "Page setup" }, { label: "Delete" }];

describe("menu navigation", () => {
  it("moves forward and wraps, skipping disabled items", () => {
    expect(nextEnabled(items, 0, 1)).toBe(2);
    expect(nextEnabled(items, 4, 1)).toBe(0);
  });
  it("moves backward and wraps", () => {
    expect(nextEnabled(items, 2, -1)).toBe(0);
    expect(nextEnabled(items, 0, -1)).toBe(4);
  });
  it("starts from nothing focused", () => {
    expect(nextEnabled(items, -1, 1)).toBe(0);
    expect(firstEnabled(items)).toBe(0);
    expect(lastEnabled(items)).toBe(4);
  });
  it("returns -1 for empty or fully disabled lists", () => {
    expect(nextEnabled([], 0, 1)).toBe(-1);
    expect(firstEnabled([{ label: "a", disabled: true }])).toBe(-1);
  });
  it("type-ahead finds the next match, case-insensitively, skipping disabled", () => {
    expect(typeahead(items, 0, "c")).toBe(0); // wraps around to the start item itself
    expect(typeahead(items, 0, "cu")).toBe(-1); // "Cut" is disabled
    expect(typeahead(items, 0, "PA")).toBe(2);
    expect(typeahead(items, 2, "pa")).toBe(3);
    expect(typeahead(items, 0, "")).toBe(-1);
  });
  it("buffer: repeated letter cycles, longer words refine in place", () => {
    expect(typeaheadBuffer(items, 2, "p")).toBe(3);
    expect(typeaheadBuffer(items, 2, "pp")).toBe(3);
    expect(typeaheadBuffer(items, 2, "pas")).toBe(2);
    expect(typeaheadBuffer(items, 2, "pag")).toBe(3);
  });
});
