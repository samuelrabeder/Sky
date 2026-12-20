import { useEffect, useMemo, useState } from "react";
import { applyTheme } from "../lib/theme";
import { cx } from "../ui";
import { buildHash, FRAMES, parseRoute, type FrameId, type Route, type Theme } from "./route";
import { surfaces } from "./stories";

const GROUPS = ["Chat", "Models", "Assistant", "System"] as const;

function useRoute(): Route {
  const [hash, setHash] = useState(window.location.hash);
  useEffect(() => {
    const on = () => { setHash(window.location.hash); };
    window.addEventListener("hashchange", on);
    return () => { window.removeEventListener("hashchange", on); };
  }, []);
  return useMemo(() => parseRoute(hash, surfaces[0]?.id ?? "compact"), [hash]);
}

/**
 * The UI lab: every isolated surface in a window-sized frame, with theme, frame size and zoom
 * switches. It runs on fixture data and never talks to the backend (`npm run lab`). Everything
 * is addressable by URL hash, which is what the Playwright tests use.
 */
export function Lab() {
  const route = useRoute();
  const surface = surfaces.find((s) => s.id === route.surface) ?? surfaces[0];
  const variant = route.variant && surface?.variants.includes(route.variant) ? route.variant : surface?.variants[0] ?? "";
  const frame: FrameId = route.frame ?? (surface?.id === "expanded" ? "expanded" : "compact");

  useEffect(() => {
    applyTheme(document.documentElement, route.theme);
  }, [route.theme]);

  if (!surface) return null;
  const go = (patch: Partial<Route>) => {
    window.location.assign(buildHash({ surface: surface.id, variant, theme: route.theme, frame: route.frame, scale: route.scale, ...patch }));
  };
  const size = FRAMES[frame];

  return (
    <div className="sky-root flex h-screen min-h-0 text-fg">
      <nav aria-label="Surfaces" className="w-56 shrink-0 overflow-y-auto border-r border-line p-3">
        <h1 className="mb-3 text-base font-semibold">Sky UI lab</h1>
        {GROUPS.map((g) => (
          <div key={g} className="mb-3">
            <h2 className="mb-1 px-2 text-2xs font-semibold tracking-wide text-muted uppercase">{g}</h2>
            <ul>
              {surfaces.filter((s) => s.group === g).map((s) => (
                <li key={s.id}>
                  <a
                    href={buildHash({ surface: s.id, variant: null, theme: route.theme, frame: null, scale: route.scale })}
                    aria-current={s.id === surface.id ? "page" : undefined}
                    className={cx("flex items-center justify-between rounded-md px-2 py-1 text-sm hover:bg-sunken", s.id === surface.id && "bg-sunken font-medium")}
                  >
                    {s.title}
                    {s.status === "preview" && <span className="text-2xs text-muted" title={`Design preview. Backend: chapter ${s.chapter ?? "?"}`}>preview</span>}
                  </a>
                </li>
              ))}
            </ul>
          </div>
        ))}
      </nav>
      <main className="flex min-w-0 flex-1 flex-col">
        <div role="toolbar" aria-label="Lab controls" className="flex flex-wrap items-center gap-x-4 gap-y-2 border-b border-line px-4 py-2 text-xs">
          <Control label="Variant" value={variant} options={surface.variants.map((v) => [v, v])} onChange={(v) => { go({ variant: v }); }} />
          <Control label="Theme" value={route.theme} options={[["system", "System"], ["light", "Light"], ["dark", "Dark"]]} onChange={(v) => { go({ theme: v as Theme }); }} />
          <Control label="Frame" value={frame} options={Object.entries(FRAMES).map(([k, f]) => [k, f.label])} onChange={(v) => { go({ frame: v as FrameId }); }} />
          <Control label="Zoom" value={String(route.scale)} options={[["1", "100 %"], ["1.25", "125 %"], ["1.5", "150 %"], ["2", "200 %"]]} onChange={(v) => { go({ scale: Number(v) }); }} />
          <p className="ml-auto text-muted">
            {surface.status === "preview" ? `Design preview — backend planned in chapter ${surface.chapter ?? "?"}. ` : "Mirrors a feature the app has today. "}
            Fixture data; nothing is sent.
          </p>
        </div>
        <div className="min-h-0 flex-1 overflow-auto bg-sunken p-6">
          <div
            data-testid="frame"
            aria-label={`${surface.title}, ${size.label}`}
            role="group"
            style={{ width: size.w, height: size.h, zoom: route.scale }}
            className="mx-auto overflow-hidden rounded-xl border border-line bg-canvas shadow-pop"
          >
            {surface.render(variant, route.params)}
          </div>
        </div>
      </main>
    </div>
  );
}

function Control({ label, value, options, onChange }: { label: string; value: string; options: (readonly [string, string])[]; onChange: (v: string) => void }) {
  return (
    <label className="flex items-center gap-1.5">
      <span className="text-muted">{label}</span>
      <select value={value} onChange={(e) => { onChange(e.target.value); }} className="h-7 rounded-md border border-control bg-surface px-1.5">
        {options.map(([v, l]) => (
          <option key={v} value={v}>{l}</option>
        ))}
      </select>
    </label>
  );
}
