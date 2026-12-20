/** Notes above the composer: dropped context and requests that could not be sent. */
export function ComposerNotices({ contextNote, sendError }: { contextNote: string | null; sendError: string | null }) {
  if (!contextNote && !sendError) return null;
  return (
    <div className="selectable shrink-0 px-4 pb-2 text-[11px] leading-relaxed">
      {sendError && (
        <p role="alert" className="break-words text-rose-700 dark:text-rose-400">
          {sendError}
        </p>
      )}
      {contextNote && (
        <p role="status" className="break-words text-amber-800 dark:text-amber-300">
          {contextNote}
        </p>
      )}
    </div>
  );
}

const bannerButton =
  "rounded-full border border-black/15 px-2.5 py-0.5 hover:bg-black/5 focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none dark:border-white/20 dark:hover:bg-white/10";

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
  return (
    <div
      role="status"
      className="selectable mx-4 mb-2 flex shrink-0 flex-col gap-1.5 rounded-lg border border-amber-700/25 bg-amber-50 px-3 py-2 text-[11px] text-amber-900 dark:border-amber-300/25 dark:bg-amber-500/10 dark:text-amber-200"
    >
      <p className="break-words">{text}</p>
      <div className="flex flex-wrap gap-1.5">
        <button type="button" className={bannerButton} onClick={onContinue}>
          Continue with {providerName}
        </button>
        <button type="button" className={bannerButton} onClick={onNewChat}>
          Start new chat
        </button>
      </div>
    </div>
  );
}
