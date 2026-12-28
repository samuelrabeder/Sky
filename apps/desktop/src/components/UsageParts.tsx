import { useLang, useT } from "../i18n";
import { formatTimestamp } from "../lib/format";
import type { RateLimits, UsageLimit } from "../lib/types";
import { formatTokens, type MeterLevel } from "../lib/usage";
import { rateShare, shareOf, type Share } from "../lib/usageView";

// Pieces shared by the usage panel in the title bar and Settings, Usage.

const muted = "text-[11px] text-muted";

const BAR: Record<MeterLevel, string> = { ok: "bg-accent", warn: "bg-warn", danger: "bg-danger" };

function Bar({ share, label, text }: { share: Share; label: string; text: string }) {
  return (
    <span
      role="meter"
      aria-label={label}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={share.percent}
      aria-valuetext={text}
      className="block h-1.5 w-full overflow-hidden rounded-full bg-sunken"
    >
      <span className={`block h-full rounded-full ${BAR[share.level]}`} style={{ width: `${share.ratio * 100}%` }} />
    </span>
  );
}

/** The user's own limit for one provider, with what it does not include. */
export function OwnLimit({ limit, name, uncounted }: { limit: UsageLimit; name: string; uncounted: number }) {
  const t = useT().usage;
  const lang = useLang();
  const share = shareOf(limit.usedTokens, limit.monthlyTokens);
  const value = t.ownLimitValue(formatTokens(limit.usedTokens), formatTokens(limit.monthlyTokens), share.percent);
  const resets = new Date(limit.resetsAt).toLocaleDateString(lang, { day: "numeric", month: "long" });
  return (
    <div className="flex flex-col gap-1">
      <div className="flex flex-wrap items-baseline justify-between gap-x-3">
        <span className="min-w-0 truncate font-medium">{name}</span>
        <span className="tabular-nums">{value}</span>
      </div>
      <Bar share={share} label={name} text={value} />
      <p className={muted}>{t.resets(resets)}</p>
      {uncounted > 0 && <p className="text-[11px] text-warn">{t.uncounted(uncounted)}</p>}
    </div>
  );
}

/** Rate limits as the service named them; `now` decides whether a reset has already happened. */
export function ServiceLimits({ limits, now }: { limits: RateLimits | null; now: number }) {
  const t = useT().usage;
  const lang = useLang();
  if (limits === null || limits.limits.length === 0) return <p className={muted}>{t.serviceNone}</p>;
  const clock = (ms: number) =>
    new Date(ms).toDateString() === new Date(now).toDateString()
      ? new Date(ms).toLocaleTimeString(lang, { timeStyle: "short" })
      : (formatTimestamp(new Date(ms).toISOString(), lang) ?? "");
  return (
    <div className="flex flex-col gap-2">
      {limits.limits.map((l) => {
        const rate = rateShare(l);
        const value = rate
          ? t.serviceLimitValue(formatTokens(rate.used), formatTokens(rate.limit), rate.share.percent)
          : l.remaining !== null
            ? t.serviceRemaining(formatTokens(l.remaining))
            : l.limit !== null
              ? t.serviceMaximum(formatTokens(l.limit))
              : t.serviceUnknown;
        return (
          <div key={l.name} className="flex flex-col gap-1">
            <div className="flex flex-wrap items-baseline justify-between gap-x-3">
              <span className="min-w-0 break-words">{l.name}</span>
              <span className="tabular-nums">
                {value}
                {l.resetsAt !== null && l.resetsAt > now && (
                  <span className="text-muted"> · {t.serviceResets(clock(l.resetsAt))}</span>
                )}
              </span>
            </div>
            {rate && <Bar share={rate.share} label={l.name} text={value} />}
          </div>
        );
      })}
      <p className={muted}>{t.serviceObserved(clock(limits.observedAt))}</p>
    </div>
  );
}
