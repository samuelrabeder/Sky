export const FRAMES = {
  compact: { w: 420, h: 560, label: "Compact 420×560" },
  narrow: { w: 320, h: 520, label: "Narrow 320×520" },
  expanded: { w: 900, h: 640, label: "Expanded 900×640" },
  wide: { w: 1280, h: 800, label: "Wide 1280×800" },
} as const;
export type FrameId = keyof typeof FRAMES;
export type Theme = "system" | "light" | "dark";

export interface Route {
  surface: string;
  variant: string | null;
  theme: Theme;
  frame: FrameId | null;
  /** CSS zoom factor emulating browser zoom / large text; 1 = off. */
  scale: number;
  params: URLSearchParams;
}

/** Parses `#/<surface>?variant=x&theme=dark&frame=compact&scale=1.5`. Unknown values fall back to defaults. */
export function parseRoute(hash: string, defaultSurface: string): Route {
  const [path = "", query = ""] = hash.replace(/^#/, "").split("?");
  const params = new URLSearchParams(query);
  const theme = params.get("theme");
  const frame = params.get("frame");
  const scale = Number(params.get("scale") ?? "1");
  return {
    surface: path.replace(/^\//, "") || defaultSurface,
    variant: params.get("variant"),
    theme: theme === "light" || theme === "dark" ? theme : "system",
    frame: frame && frame in FRAMES ? (frame as FrameId) : null,
    scale: Number.isFinite(scale) && scale >= 0.5 && scale <= 3 ? scale : 1,
    params,
  };
}

export function buildHash(r: Pick<Route, "surface" | "variant" | "theme" | "frame" | "scale">): string {
  const q = new URLSearchParams();
  if (r.variant) q.set("variant", r.variant);
  if (r.theme !== "system") q.set("theme", r.theme);
  if (r.frame) q.set("frame", r.frame);
  if (r.scale !== 1) q.set("scale", String(r.scale));
  const s = q.toString();
  return `#/${r.surface}${s ? `?${s}` : ""}`;
}
