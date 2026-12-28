import { useCallback, useEffect, useId, useRef, useState } from "react";
import { useLang, useT } from "../i18n";
import { api, errorMessage, isTauri } from "../lib/api";
import type { AccountBalance, ModelUsage, ProviderEntry, RateLimits, UsageLimit, UsageReport } from "../lib/types";
import { limitOf, parseTokenLimit, PERIODS, sum, uncountedOf, type Period } from "../lib/usageView";
import { dangerButton, inputClass, primaryButton, secondaryButton } from "./AddProviderForm";
import { OwnLimit, ServiceLimits } from "./UsageParts";

const muted = "text-[11px] text-muted";
const heading = "text-[12px] font-semibold";
const alert = "selectable text-[12px] break-words text-danger";

/** Tokens counted on this device, the user's monthly limits, and what the services report. */
export function UsageSection({ providers }: { providers: ProviderEntry[] }) {
  const t = useT().usage;
  const [report, setReport] = useState<UsageReport | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const reload = useCallback(
    () =>
      api
        .usageReport()
        .then((r) => {
          setReport(r);
          setError(null);
        })
        .catch((err: unknown) => {
          setError(errorMessage(err));
        }),
    [],
  );
  useEffect(() => {
    if (isTauri()) void reload();
  }, [reload]);

  const nameOf = (id: string) => providers.find((p) => p.id === id)?.name ?? id;
  const remote = providers.filter((p) => p.kind === "remote");

  return (
    <div className="flex flex-col gap-5">
      {error && (
        <p role="alert" className={alert}>
          {error}
        </p>
      )}
      <p role="status" className={notice ? "text-[12px]" : "sr-only"}>
        {notice}
      </p>
      {!report && !error && (
        <p role="status" className={muted}>
          {t.loading}
        </p>
      )}
      {report && (
        <>
          <Models report={report} nameOf={nameOf} />
          <section aria-label={t.ownLimits} className="flex flex-col gap-2">
            <h3 className={heading}>{t.ownLimits}</h3>
            <p className={muted}>{t.limitsHint}</p>
            {providers.map((p) => (
              <LimitForm
                // The saved limit fills the field again after a change.
                key={`${p.id}:${limitOf(report, p.id)?.monthlyTokens ?? ""}`}
                provider={p}
                limit={limitOf(report, p.id)}
                uncounted={uncountedOf(report, p.id)}
                onSaved={async (text) => {
                  await reload();
                  setNotice(text);
                }}
              />
            ))}
          </section>
        </>
      )}
      <section aria-label={t.services} className="flex flex-col gap-3">
        <h3 className={heading}>{t.services}</h3>
        <p className={muted}>{remote.length === 0 ? t.noServices : t.servicesHint}</p>
        {remote.map((p) => (
          <Service key={p.id} provider={p} />
        ))}
      </section>
      {report && (
        <Clear
          empty={report.month.length === 0 && report.week.length === 0 && report.days.length === 0}
          onCleared={async () => {
            await reload();
            setNotice(t.cleared);
          }}
        />
      )}
    </div>
  );
}

function Models({ report, nameOf }: { report: UsageReport; nameOf: (id: string) => string }) {
  const t = useT().usage;
  const lang = useLang();
  const [period, setPeriod] = useState<Period>("month");
  const radio = useId();
  const n = (value: number) => value.toLocaleString(lang);
  const rows = report[period];
  const total = sum(rows);

  const notes = (u: ModelUsage) =>
    [
      nameOf(u.providerId),
      u.cachedTokens > 0 && t.cached(n(u.cachedTokens)),
      u.reasoningTokens > 0 && t.reasoning(n(u.reasoningTokens)),
      u.uncounted > 0 && t.withoutCounts(u.uncounted),
      u.costMicros !== null && t.cost((u.costMicros / 1_000_000).toLocaleString(lang, { maximumFractionDigits: 4 })),
    ]
      .filter(Boolean)
      .join(" · ");

  return (
    <section aria-label={t.byModel} className="flex flex-col gap-2">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h3 className={heading}>{t.byModel}</h3>
        <div role="radiogroup" aria-label={t.period} className="flex rounded-full bg-sunken p-0.5 text-[12px]">
          {PERIODS.map((p) => (
            <label
              key={p}
              className="cursor-pointer rounded-full px-3 py-0.5 text-muted has-[:checked]:bg-surface has-[:checked]:text-fg has-[:focus-visible]:ring-2 has-[:focus-visible]:ring-accent/60"
            >
              <input
                type="radio"
                name={radio}
                checked={p === period}
                onChange={() => setPeriod(p)}
                className="sr-only"
              />
              {t.periods[p]}
            </label>
          ))}
        </div>
      </div>
      {rows.length === 0 ? (
        <p className={muted}>{report.days.length === 0 ? t.empty : t.nothingInPeriod}</p>
      ) : (
        <table className="selectable w-full text-left text-[12px]">
          <thead className="text-[11px] text-muted">
            <tr>
              <th scope="col" className="pb-1 font-medium">
                {t.model}
              </th>
              {[t.requests, t.input, t.output].map((h) => (
                <th key={h} scope="col" className="pb-1 pl-3 text-right font-medium">
                  {h}
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {rows.map((u) => (
              <tr key={`${u.providerId}\n${u.modelId}`} className="border-t border-line align-top">
                <th scope="row" className="py-1.5 font-normal">
                  <span className="block break-all">{u.modelId}</span>
                  <span className={`block ${muted}`}>{notes(u)}</span>
                </th>
                <td className="py-1.5 pl-3 text-right tabular-nums">{n(u.requests)}</td>
                <td className="py-1.5 pl-3 text-right tabular-nums">{n(u.promptTokens)}</td>
                <td className="py-1.5 pl-3 text-right tabular-nums">{n(u.completionTokens)}</td>
              </tr>
            ))}
          </tbody>
          {rows.length > 1 && (
            <tfoot>
              <tr className="border-t border-line font-medium">
                <th scope="row" className="py-1.5 font-medium">
                  {t.total}
                </th>
                <td className="py-1.5 pl-3 text-right tabular-nums">{n(total.requests)}</td>
                <td className="py-1.5 pl-3 text-right tabular-nums">{n(total.promptTokens)}</td>
                <td className="py-1.5 pl-3 text-right tabular-nums">{n(total.completionTokens)}</td>
              </tr>
            </tfoot>
          )}
        </table>
      )}
      {total.uncounted > 0 && (
        <p className={muted}>
          {t.uncounted(total.uncounted)}. {t.uncountedHint}
        </p>
      )}
    </section>
  );
}

function LimitForm({
  provider,
  limit,
  uncounted,
  onSaved,
}: {
  provider: ProviderEntry;
  limit: UsageLimit | null;
  uncounted: number;
  onSaved: (notice: string) => Promise<void>;
}) {
  const t = useT().usage;
  const [text, setText] = useState(limit ? String(limit.monthlyTokens) : "");
  const [problem, setProblem] = useState<string | null>(null);
  const [pending, setPending] = useState(false);
  const id = useId();

  const save = async (tokens: number | null) => {
    setPending(true);
    setProblem(null);
    try {
      await api.setUsageLimit(provider.id, tokens);
      await onSaved(tokens === null ? t.removed(provider.name) : t.saved(provider.name));
    } catch (err: unknown) {
      setProblem(errorMessage(err));
    } finally {
      setPending(false);
    }
  };

  return (
    <form
      aria-label={t.limitFor(provider.name)}
      onSubmit={(e) => {
        e.preventDefault();
        if (pending) return;
        if (text.trim() === "") {
          if (limit) void save(null);
          return;
        }
        const tokens = parseTokenLimit(text);
        if (tokens === null) setProblem(t.limitInvalid);
        else void save(tokens);
      }}
      className="flex flex-col gap-2 rounded-xl border border-line p-3 text-[12px]"
    >
      {limit ? (
        <OwnLimit limit={limit} name={provider.name} uncounted={uncounted} />
      ) : (
        <span className="font-medium">{provider.name}</span>
      )}
      <div className="flex flex-wrap items-center gap-2">
        <input
          aria-label={t.limitFor(provider.name)}
          aria-invalid={problem !== null}
          aria-describedby={problem ? `${id}-problem` : undefined}
          inputMode="text"
          value={text}
          placeholder={t.limitPlaceholder}
          onChange={(e) => setText(e.target.value)}
          className={`${inputClass} min-w-0 flex-1`}
        />
        <button
          type="submit"
          aria-label={t.saveFor(provider.name)}
          disabled={pending || (text.trim() === "" && !limit)}
          className={primaryButton}
        >
          {t.save}
        </button>
        {limit && (
          <button
            type="button"
            aria-label={t.removeFor(provider.name)}
            disabled={pending}
            onClick={() => void save(null)}
            className={secondaryButton}
          >
            {t.remove}
          </button>
        )}
      </div>
      {problem && (
        <p id={`${id}-problem`} role="alert" className={alert}>
          {problem}
        </p>
      )}
    </form>
  );
}

type Credit =
  | { state: "idle" | "asking" }
  | { state: "failed"; error: string }
  | { state: "known"; balances: AccountBalance[] | null };

function Service({ provider }: { provider: ProviderEntry }) {
  const t = useT().usage;
  const lang = useLang();
  const [limits, setLimits] = useState<{ value: RateLimits | null; at: number } | null>(null);
  const [credit, setCredit] = useState<Credit>({ state: "idle" });

  const readLimits = useCallback(
    () =>
      api
        .providerLimits(provider.id)
        .then((value) => {
          setLimits({ value, at: Date.now() });
        })
        .catch(() => undefined),
    [provider.id],
  );
  useEffect(() => {
    if (isTauri()) void readLimits();
  }, [readLimits]);

  const ask = async () => {
    setCredit({ state: "asking" });
    try {
      setCredit({ state: "known", balances: await api.providerAccount(provider.id) });
    } catch (err: unknown) {
      setCredit({ state: "failed", error: errorMessage(err) });
    }
    // The answer can carry newer rate limits.
    await readLimits();
  };

  const describe = (b: AccountBalance) => {
    const amount = (value: number) =>
      `${value.toLocaleString(lang, { minimumFractionDigits: 2, maximumFractionDigits: 4 })} ${b.currency}`;
    const parts = [
      b.remaining !== null && t.creditRemaining(amount(b.remaining)),
      b.limit !== null && t.creditLimit(amount(b.limit)),
      b.usedToday !== null && t.creditToday(amount(b.usedToday)),
      b.usedThisWeek !== null && t.creditWeek(amount(b.usedThisWeek)),
      b.usedThisMonth !== null && t.creditMonth(amount(b.usedThisMonth)),
    ].filter(Boolean);
    return parts.length === 0 ? t.creditUnknown : parts.join(" · ");
  };

  return (
    <div role="group" aria-label={provider.name} className="flex flex-col gap-2 rounded-xl border border-line p-3 text-[12px]">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <span className="font-medium">{provider.name}</span>
        <button
          type="button"
          aria-label={t.checkCreditFor(provider.name)}
          disabled={credit.state === "asking"}
          onClick={() => void ask()}
          className={secondaryButton}
        >
          {credit.state === "asking" ? t.checking : t.checkCredit}
        </button>
      </div>
      <div role="status" className="selectable empty:hidden">
        {credit.state === "known" &&
          (credit.balances === null ? (
            <p>{t.noCredit}</p>
          ) : credit.balances.length === 0 ? (
            <p>{t.creditUnknown}</p>
          ) : (
            credit.balances.map((b) => <p key={b.currency}>{describe(b)}</p>)
          ))}
      </div>
      {credit.state === "failed" && (
        <p role="alert" className={alert}>
          {credit.error}
        </p>
      )}
      {limits && <ServiceLimits limits={limits.value} now={limits.at} />}
    </div>
  );
}

function Clear({ empty, onCleared }: { empty: boolean; onCleared: () => Promise<void> }) {
  const t = useT().usage;
  const [asking, setAsking] = useState(false);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const cancel = useRef<HTMLButtonElement>(null);
  const start = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    if (asking) cancel.current?.focus();
  }, [asking]);

  const clear = async () => {
    setPending(true);
    setError(null);
    try {
      await api.clearUsage();
      setAsking(false);
      await onCleared();
    } catch (err: unknown) {
      setError(errorMessage(err));
    } finally {
      setPending(false);
    }
  };

  return (
    <section aria-label={t.clearTitle} className="flex flex-col items-start gap-2">
      <h3 className={heading}>{t.clearTitle}</h3>
      <p className={muted}>{t.clearHint}</p>
      {asking ? (
        <div role="alertdialog" aria-label={t.clearTitle} className="flex flex-wrap items-center gap-2 text-[12px]">
          <p>{t.clearConfirm}</p>
          <button
            ref={cancel}
            type="button"
            disabled={pending}
            onClick={() => {
              setAsking(false);
              // The start button is back after this render.
              requestAnimationFrame(() => start.current?.focus());
            }}
            className={secondaryButton}
          >
            {t.cancel}
          </button>
          <button type="button" disabled={pending} onClick={() => void clear()} className={dangerButton}>
            {t.clear}
          </button>
        </div>
      ) : (
        <button ref={start} type="button" disabled={empty} onClick={() => setAsking(true)} className={secondaryButton}>
          {t.clear}
        </button>
      )}
      {error && (
        <p role="alert" className={alert}>
          {error}
        </p>
      )}
    </section>
  );
}
