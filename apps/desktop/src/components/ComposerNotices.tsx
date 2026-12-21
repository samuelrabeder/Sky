import { useT } from "../i18n";

/** Notes above the composer: dropped context and requests that could not be sent. */
export function ComposerNotices({ contextNote, sendError }: { contextNote: string | null; sendError: string | null }) {
  if (!contextNote && !sendError) return null;
  return (
    <div className="selectable shrink-0 px-4 pb-2 text-[11px] leading-relaxed">
      {sendError && (
        <p role="alert" className="break-words text-danger">
          {sendError}
        </p>
      )}
      {contextNote && (
        <p role="status" className="break-words text-warn">
          {contextNote}
        </p>
      )}
    </div>
  );
}

const bannerButton =
  "rounded-full border border-control px-2.5 py-0.5 hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none";

/**
 * "This chat was held with X (host). Continue there?" above the composer (H1/H2): shown when a
 * stored chat's provider is not selected by itself, or when sending to the selected one is refused.
 * Continuing approves that provider at that host for this app run; nothing is sent until the user
 * sends a message.
 */
export function HeldBanner({
  text,
  providerName,
  onContinue,
  onNewChat,
}: {
  text: string;
  providerName: string;
  onContinue: () => void;
  onNewChat: () => void;
}) {
  const t = useT().chat.held;
  return (
    <div
      role="status"
      className="selectable mx-4 mb-2 flex shrink-0 flex-col gap-1.5 rounded-lg border border-warn/25 bg-warn-soft px-3 py-2 text-[11px] text-warn"
    >
      <p className="break-words">{text}</p>
      <div className="flex flex-wrap gap-1.5">
        <button type="button" className={bannerButton} onClick={onContinue}>
          {t.continueWith(providerName)}
        </button>
        <button type="button" className={bannerButton} onClick={onNewChat}>
          {t.startNewChat}
        </button>
      </div>
    </div>
  );
}
