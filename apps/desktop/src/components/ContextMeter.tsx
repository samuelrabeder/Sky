import { contextMeter, type MeterLevel } from "../lib/usage";

const TEXT: Record<MeterLevel, string> = {
  ok: "text-neutral-600 dark:text-neutral-400",
  warn: "text-amber-800 dark:text-amber-300",
  danger: "text-rose-700 dark:text-rose-400",
};
const BAR: Record<MeterLevel, string> = {
  ok: "bg-neutral-500 dark:bg-neutral-400",
  warn: "bg-amber-600 dark:bg-amber-400",
  danger: "bg-rose-600 dark:bg-rose-400",
};

/**
 * The estimated size of the next request against the model's context window (ADR 0007).
 * An estimate, never exact: the label starts with "≈".
 */
export function ContextMeter({ estimate, contextWindow }: { estimate: number; contextWindow: number | null }) {
  const meter = contextMeter(estimate, contextWindow);
  const percent = meter.ratio === null ? null : Math.round(meter.ratio * 100);
  return (
    <div className="flex items-center gap-2 px-1 pb-1 text-[11px]">
      <span
        {...(percent !== null && {
          role: "meter",
          "aria-label": "Context window use",
          "aria-valuemin": 0,
          "aria-valuemax": 100,
          "aria-valuenow": percent,
          "aria-valuetext": `Context ${meter.label} tokens, about ${percent} percent of the window (estimate)`,
        })}
        className="inline-flex items-center gap-2"
      >
        <span className={`tabular-nums ${TEXT[meter.level]}`} title="Estimated tokens of the next request / context window of the model">
          Context {meter.label}
        </span>
        {percent !== null && (
          <span aria-hidden="true" className="h-1 w-16 overflow-hidden rounded-full bg-black/10 dark:bg-white/15">
            <span className={`block h-full ${BAR[meter.level]}`} style={{ width: `${percent}%` }} />
          </span>
        )}
      </span>
      {/* Always present, so a change to "Filling up" or "Almost full" is announced. */}
      <span role="status" aria-live="polite" className={TEXT[meter.level]}>
        {meter.level === "danger" ? "Almost full" : meter.level === "warn" ? "Filling up" : ""}
      </span>
    </div>
  );
}
