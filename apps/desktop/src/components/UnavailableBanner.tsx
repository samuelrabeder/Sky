import { useT } from "../i18n";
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
  const t = useT().chat.unavailable;
  return (
    <div
      role="alert"
      className="mx-3 mb-2 flex shrink-0 items-start gap-3 rounded-xl border border-danger/25 bg-danger-soft px-3 py-2 text-[12px] leading-relaxed text-danger"
    >
      <div className="selectable min-w-0 flex-1">
        <p className="font-medium">{providerName ? t.named(providerName) : t.model}</p>
        <p className="break-words">{reason}</p>
        <p className="opacity-90">{t.noSwitch}</p>
        {warnings.map((w) => (
          <p key={w} className="break-words opacity-90">
            {w}
          </p>
        ))}
      </div>
      <button
        type="button"
        onClick={onRetry}
        className="inline-flex shrink-0 items-center gap-1.5 rounded-full border border-current/30 px-2.5 py-1 hover:bg-danger/10 focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none"
      >
        <Refresh width={12} height={12} /> {t.retry}
      </button>
    </div>
  );
}
