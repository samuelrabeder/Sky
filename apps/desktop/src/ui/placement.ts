export interface Box {
  left: number;
  top: number;
  width: number;
  height: number;
}

export type Side = "bottom" | "top";

export interface Placement {
  left: number;
  top: number;
  side: Side;
  /** The popup was shrunk to fit the viewport; the caller should let its content scroll. */
  maxHeight: number;
}

const MARGIN = 8;
const GAP = 6;

/**
 * Places a popup next to its trigger without leaving the viewport: below by default, above when
 * there is not enough room below and more room above, shifted horizontally to stay inside.
 * `align: "end"` aligns right edges (menus opened from a button at the right of a window).
 * The result is in viewport coordinates (for `position: fixed`).
 */
export function placePopup(
  trigger: Box,
  popup: { width: number; height: number },
  viewport: { width: number; height: number },
  align: "start" | "end" = "start",
): Placement {
  const spaceBelow = viewport.height - (trigger.top + trigger.height) - GAP - MARGIN;
  const spaceAbove = trigger.top - GAP - MARGIN;
  const side: Side = popup.height <= spaceBelow || spaceBelow >= spaceAbove ? "bottom" : "top";
  const room = side === "bottom" ? spaceBelow : spaceAbove;
  const height = Math.min(popup.height, Math.max(room, 0));

  const width = Math.min(popup.width, viewport.width - 2 * MARGIN);
  let left = align === "end" ? trigger.left + trigger.width - width : trigger.left;
  left = Math.max(MARGIN, Math.min(left, viewport.width - width - MARGIN));

  const top = side === "bottom" ? trigger.top + trigger.height + GAP : trigger.top - GAP - height;
  return { left, top: Math.max(MARGIN, top), side, maxHeight: Math.max(room, 0) };
}

/** Same as {@link placePopup} for a point (context menu at the pointer). */
export function placeAtPoint(
  point: { x: number; y: number },
  popup: { width: number; height: number },
  viewport: { width: number; height: number },
): { left: number; top: number; maxHeight: number } {
  const width = Math.min(popup.width, viewport.width - 2 * MARGIN);
  const left = Math.max(MARGIN, Math.min(point.x, viewport.width - width - MARGIN));
  const room = viewport.height - 2 * MARGIN;
  const height = Math.min(popup.height, room);
  const top = Math.max(MARGIN, Math.min(point.y, viewport.height - height - MARGIN));
  return { left, top, maxHeight: room };
}
