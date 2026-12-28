import { useEffect, useId, useRef, useState } from "react";
import { useDismiss } from "../hooks/useDismiss";
import { useT } from "../i18n";
import { api, errorMessage, isTauri } from "../lib/api";
import type { ProviderEntry, RateLimits, UsageReport } from "../lib/types";
import { formatTokens, type MeterLevel } from "../lib/usage";
import { limitOf, modelRows, PERIODS, shareOf, uncountedOf } from "../lib/usageView";
import { OwnLimit, ServiceLimits } from "./UsageParts";

interface Props {
  providers: ProviderEntry[];
  providerId: string;
  /** A reply is running; when it ends, the counts are read again. */
  busy: boolean;
  /** Settings are open: limits can change there. */
  settingsOpen: boolean;
  onSeeAll: () => void;
}

/** Models listed in the panel; Settings has all of them. */
const MODELS_SHOWN = 5;
/** The backend saves the counts of a reply just after its end. */
const SETTLE_MS = 400;

const RING: Record<MeterLevel, string> = { ok: "text-accent", warn: "text-warn", danger: "text-danger" };
const RADIUS = 8;
const LENGTH = 2 * Math.PI * RADIUS;

interface Loaded {
  report: UsageReport;
  /** Of the provider in `providerId`; null when it named none. */
  limits: RateLimits | null;
  providerId: string;
  at: number;
}

async function load(providerId: string): Promise<Loaded> {
  // Neither call sends anything to a service.
  const [report, limits] = await Promise.all([
    api.usageReport(),
    providerId === "" ? null : api.providerLimits(providerId),
  ]);
  return { report, limits, providerId, at: Date.now() };
}

/** The ring next to the model picker: how much of the own monthly limit is used, and a summary. */
export function UsageMenu({ providers, providerId, busy, settingsOpen, onSeeAll }: Props) {
  const t = useT().usage;
  const [open, setOpen] = useState(false);
  const [data, setData] = useState<Loaded | null>(null);
  const [error, setError] = useState<string | null>(null);
  const root = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  const panelId = useId();
  useDismiss(open, root, () => setOpen(false));

  useEffect(() => {
    if (!isTauri() || busy) return;
    let stale = false;
    const timer = setTimeout(
      () => {
        load(providerId)
          .then((d) => {
            if (stale) return;
            setData(d);
            setError(null);
          })
          .catch((err: unknown) => {
            if (!stale) setError(errorMessage(err));
          });
      },
      open ? 0 : SETTLE_MS,
    );
    return () => {
      stale = true;
      clearTimeout(timer);
    };
  }, [providerId, busy, settingsOpen, open]);

  useEffect(() => {
    if (open) panel.current?.focus();
  }, [open]);

  const nameOf = (id: string) => providers.find((p) => p.id === id)?.name ?? id;
  const report = data?.report ?? null;
  const own = limitOf(report, providerId);
  const share = own ? shareOf(own.usedTokens, own.monthlyTokens) : null;
  const rows = report ? modelRows(report) : [];
  const label = share ? t.buttonLimit(nameOf(providerId), share.percent) : t.button;
  const remote = providers.find((p) => p.id === providerId)?.kind === "remote";

  return (
    <div
      ref={root}
      className="contents"
      onKeyDown={(e) => {
        if (!open || e.key !== "Escape") return;
        e.preventDefault(); // handled here, so the window does not hide
        setOpen(false);
        trigger.current?.focus();
      }}
    >
      {/* At a high zoom in a small window there is no room for the ring: this box shrinks last, and
          the ring goes as soon as it does. The panel stays outside, it is placed by the title bar. */}
      <span className="@container w-8 min-w-0 shrink">
        <button
          ref={trigger}
          type="button"
          title={label}
          aria-label={label}
          aria-haspopup="dialog"
          aria-expanded={open}
          aria-controls={open ? panelId : undefined}
          onClick={() => setOpen((v) => !v)}
          className="hidden size-8 place-items-center rounded-full text-muted hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent/50 focus-visible:outline-none aria-expanded:bg-hover @min-[31px]:grid"
        >
          <svg width={18} height={18} viewBox="0 0 20 20" fill="none" strokeWidth={2.5} aria-hidden="true">
            <circle cx="10" cy="10" r={RADIUS} stroke="currentColor" opacity={0.35} />
            {share && share.ratio > 0 && (
              <circle
                cx="10"
                cy="10"
                r={RADIUS}
                className={RING[share.level]}
                stroke="currentColor"
                strokeLinecap="round"
                strokeDasharray={`${share.ratio * LENGTH} ${LENGTH}`}
                transform="rotate(-90 10 10)"
              />
            )}
          </svg>
        </button>
      </span>
      {open && (
        <div
          ref={panel}
          id={panelId}
          role="dialog"
          aria-label={t.title}
          tabIndex={-1}
          className="absolute top-full right-3 left-3 z-20 mt-1 flex max-h-[min(28rem,70vh)] max-w-[26rem] flex-col gap-4 overflow-y-auto rounded-2xl border border-line bg-surface p-4 text-[12px] shadow-pop outline-none"
        >
          {error && (
            <p role="alert" className="selectable break-words text-danger">
              {error}
            </p>
          )}
          {!report && !error && <p role="status">{t.loading}</p>}
          {report && report.limits.length > 0 && (
            <section aria-label={t.ownLimits} className="flex flex-col gap-3">
              <h2 className="font-semibold">{t.ownLimits}</h2>
              {report.limits.map((l) => (
                <OwnLimit
                  key={l.providerId}
                  limit={l}
                  name={nameOf(l.providerId)}
                  uncounted={uncountedOf(report, l.providerId)}
                />
              ))}
            </section>
          )}
          {data && remote && data.providerId === providerId && (
            <section aria-label={t.serviceLimits(nameOf(providerId))} className="flex flex-col gap-2">
              <h2 className="font-semibold">{t.serviceLimits(nameOf(providerId))}</h2>
              <ServiceLimits limits={data.limits} now={data.at} />
            </section>
          )}
          {report && (
            <section aria-label={t.byModel} className="flex flex-col gap-2">
              {rows.length === 0 ? (
                <p className="text-muted">{t.empty}</p>
              ) : (
                <table className="w-full table-fixed text-left">
                  <thead className="text-[11px] text-muted">
                    <tr>
                      <th scope="col" className="w-1/2 pb-1 text-[12px] font-semibold text-fg">
                        {t.byModel}
                      </th>
                      {PERIODS.map((p) => (
                        <th key={p} scope="col" className="pb-1 text-right font-medium">
                          {t.periods[p]}
                        </th>
                      ))}
                    </tr>
                  </thead>
                  <tbody>
                    {rows.slice(0, MODELS_SHOWN).map((r) => (
                      <tr key={`${r.providerId}\n${r.modelId}`}>
                        <th scope="row" className="py-1 pr-2 font-normal">
                          <span className="block truncate" title={r.modelId}>
                            {r.modelId}
                          </span>
                          <span className="block truncate text-[11px] text-muted">{nameOf(r.providerId)}</span>
                        </th>
                        {PERIODS.map((p) => (
                          <td key={p} className="py-1 text-right tabular-nums">
                            {formatTokens(r[p])}
                          </td>
                        ))}
                      </tr>
                    ))}
                  </tbody>
                </table>
              )}
            </section>
          )}
          <button
            type="button"
            disabled={busy}
            title={busy ? t.seeAllBusy : undefined}
            onClick={() => {
              setOpen(false);
              onSeeAll();
            }}
            className="self-end rounded-full border border-line px-3 py-1 hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none disabled:opacity-40"
          >
            {t.seeAll}
          </button>
        </div>
      )}
    </div>
  );
}
