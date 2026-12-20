import { describe, expect, it } from "vitest";
import { placeAtPoint, placePopup } from "./placement";

const vp = { width: 400, height: 600 };

describe("placePopup", () => {
  it("opens below the trigger when there is room", () => {
    const p = placePopup({ left: 20, top: 40, width: 100, height: 30 }, { width: 160, height: 200 }, vp);
    expect(p).toMatchObject({ side: "bottom", left: 20, top: 76 });
  });
  it("flips above near the bottom edge", () => {
    const p = placePopup({ left: 20, top: 560, width: 100, height: 30 }, { width: 160, height: 200 }, vp);
    expect(p.side).toBe("top");
    expect(p.top).toBe(560 - 6 - 200);
  });
  it("stays on the larger side and shrinks when neither side fits", () => {
    const p = placePopup({ left: 0, top: 250, width: 50, height: 30 }, { width: 100, height: 900 }, vp);
    expect(p.maxHeight).toBeLessThan(900);
    expect(p.top).toBeGreaterThanOrEqual(8);
  });
  it("keeps the popup inside the viewport horizontally", () => {
    const right = placePopup({ left: 380, top: 10, width: 16, height: 16 }, { width: 160, height: 100 }, vp);
    expect(right.left + 160).toBeLessThanOrEqual(400 - 8);
    const left = placePopup({ left: -50, top: 10, width: 16, height: 16 }, { width: 160, height: 100 }, vp);
    expect(left.left).toBe(8);
  });
  it("aligns right edges with align=end", () => {
    const p = placePopup({ left: 300, top: 10, width: 60, height: 30 }, { width: 160, height: 100 }, vp, "end");
    expect(p.left).toBe(200);
  });
  it("narrower viewport than the popup: fits with margins", () => {
    const p = placePopup({ left: 0, top: 0, width: 10, height: 10 }, { width: 500, height: 50 }, { width: 320, height: 400 });
    expect(p.left).toBe(8);
  });
});

describe("placeAtPoint", () => {
  it("clamps to the viewport", () => {
    const p = placeAtPoint({ x: 390, y: 590 }, { width: 160, height: 120 }, vp);
    expect(p.left).toBe(400 - 160 - 8);
    expect(p.top).toBe(600 - 120 - 8);
  });
  it("uses the pointer position when it fits", () => {
    expect(placeAtPoint({ x: 50, y: 60 }, { width: 100, height: 100 }, vp)).toMatchObject({ left: 50, top: 60 });
  });
});
