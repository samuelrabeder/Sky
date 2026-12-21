import { useT } from "../i18n";
import { contextMeter, type MeterLevel } from "../lib/usage";

const TEXT: Record<MeterLevel, string> = {
  ok: "text-muted",
  warn: "text-warn",
  danger: "text-danger",
};
const BAR: Record<MeterLevel, string> = {
  ok: "bg-muted",
  warn: "bg-warn",
  danger: "bg-danger",
};

/**
 * The estimated size of the next request against the model's context window (ADR 0007).
 * An estimate, never exact: the label starts with "≈".
 */
export function ContextMeter({ estimate, contextWindow }: { estimate: number; contextWindow: number | null }) {
  const t = useT().chat.meter;
  const meter = contextMeter(estimate, contextWindow);
  const percent = meter.ratio === null ? null : Math.round(meter.ratio * 100);
  return (
    <div className="flex min-w-0 items-center gap-2 px-2 pb-1 text-[11px] whitespace-nowrap">
      <span
        {...(percent !== null && {
          role: "meter",
          "aria-label": t.label,
          "aria-valuemin": 0,
          "aria-valuemax": 100,
          "aria-valuenow": percent,
          "aria-valuetext": t.valueText(meter.label, percent),
        })}
        className="inline-flex min-w-0 items-center gap-2"
      >
        <span className={`truncate tabular-nums ${TEXT[meter.level]}`} title={t.title}>
          {t.shown(meter.label)}
        </span>
        {percent !== null && (
          <span aria-hidden="true" className="h-1 w-16 min-w-4 shrink overflow-hidden rounded-full bg-sunken">
            <span className={`block h-full ${BAR[meter.level]}`} style={{ width: `${percent}%` }} />
          </span>
        )}
      </span>
      {/* Always present, so a change to "Filling up" or "Almost full" is announced. */}
      <span role="status" aria-live="polite" className={TEXT[meter.level]}>
        {meter.level === "danger" ? t.almostFull : meter.level === "warn" ? t.fillingUp : ""}
      </span>
    </div>
  );
}
