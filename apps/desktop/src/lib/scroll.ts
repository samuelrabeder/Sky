/** Distance from the bottom, in CSS pixels, within which a log keeps following new output. */
export const NEAR_BOTTOM_PX = 48;

export interface ScrollMetrics {
  scrollHeight: number;
  scrollTop: number;
  clientHeight: number;
}

/** True when the viewport is at, or within `threshold` pixels of, the end of the content. */
export function isNearBottom(
  { scrollHeight, scrollTop, clientHeight }: ScrollMetrics,
  threshold: number = NEAR_BOTTOM_PX,
): boolean {
  return scrollHeight - scrollTop - clientHeight <= threshold;
}
