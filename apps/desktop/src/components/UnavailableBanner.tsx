import { Refresh } from "./icons";

interface Props {
  /** Name of the selected provider; Sky never falls back to another one. */
  providerName: string | null;
  reason: string;
  warnings: string[];
  onRetry: () => void;
}

/** Shown above the composer when a conversation exists but the model can no longer be reached. */
export function UnavailableBanner({ providerName, reason, warnings, onRetry }: Props) {
  return (
    <div
      role="alert"
      className="mx-3 mb-2 flex shrink-0 items-start gap-3 rounded-xl border border-rose-700/20 bg-rose-50 px-3 py-2 text-[12px] leading-relaxed text-rose-800 dark:border-rose-400/25 dark:bg-rose-950/40 dark:text-rose-200"
    >
      <div className="selectable min-w-0 flex-1">
        <p className="font-medium">{providerName ? `${providerName} is unavailable` : "Model unavailable"}</p>
        <p className="break-words">{reason}</p>
        <p className="opacity-90">Sky does not switch to another provider on its own.</p>
        {warnings.map((w) => (
          <p key={w} className="break-words opacity-90">
            {w}
          </p>
        ))}
      </div>
      <button
        type="button"
        onClick={onRetry}
        className="inline-flex shrink-0 items-center gap-1.5 rounded-full border border-current/30 px-2.5 py-1 hover:bg-rose-700/10 focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none dark:hover:bg-white/10"
      >
        <Refresh width={12} height={12} /> Retry
      </button>
    </div>
  );
}
