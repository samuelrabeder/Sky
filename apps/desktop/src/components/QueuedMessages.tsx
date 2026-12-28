import { useT } from "../i18n";
import type { QueueHold, QueuedMessage } from "../lib/sessions";

const button =
  "min-h-6 shrink-0 rounded-full px-2 py-0.5 text-muted hover:bg-hover hover:text-fg focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none disabled:opacity-40";

interface Props {
  queue: readonly QueuedMessage[];
  /** Why the queue waits for the user; null while it goes on by itself. */
  held: QueueHold | null;
  /** A reply is running: nothing can be sent now. */
  busy: boolean;
  /** The composer holds a draft that must not be overwritten. */
  hasDraft: boolean;
  onSendNow: () => void;
  /** Whether a message can join the running reply, and doing it. */
  canSteer: (message: QueuedMessage) => boolean;
  onSteer: (id: string) => void;
  onEdit: (id: string) => void;
  onRemove: (id: string) => void;
}

/** Messages that wait for the running reply, above the composer in the order they are sent. */
export function QueuedMessages({ queue, held, busy, hasDraft, canSteer, onSendNow, onSteer, onEdit, onRemove }: Props) {
  const { queue: t, folders: tf } = useT();
  if (queue.length === 0) return null;
  return (
    <section aria-label={t.title} className="mx-3 mb-2 shrink-0 rounded-lg border border-line bg-sunken px-3 py-2 text-[11px]">
      <div className="flex flex-wrap items-center gap-2">
        <p role="status" className={`min-w-0 flex-1 ${held === null ? "text-muted" : "text-warn"}`}>
          {held !== null ? t.held[held] : queue.every((q) => q.steering) ? null : t.next}
        </p>
        {held !== null && !busy && (
          <button
            type="button"
            onClick={onSendNow}
            className="shrink-0 rounded-full border border-control px-2.5 py-0.5 hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none"
          >
            {t.sendNow}
          </button>
        )}
      </div>
      <ol className="mt-1 flex max-h-32 flex-col overflow-y-auto">
        {queue.map((queued) => {
          const { id, message, steering = false } = queued;
          const attached = message.files.length + message.images.length;
          const label = message.typed === "" ? t.attachments(attached) : message.typed;
          return (
            <li key={id} className="flex items-center gap-1">
              <span className="selectable min-w-0 flex-1 truncate text-[12px]" title={message.typed}>
                {label}
                {attached > 0 && message.typed !== "" && <span className="ml-1.5 text-[11px] text-muted">{t.attachments(attached)}</span>}
              </span>
              {steering && <span className="shrink-0 text-muted">{tf.steering}</span>}
              {canSteer(queued) && (
                <button type="button" className={button} aria-label={tf.steerNamed(label)} onClick={() => onSteer(id)}>
                  {tf.steer}
                </button>
              )}
              <button
                type="button"
                className={button}
                aria-label={t.editNamed(label)}
                title={hasDraft ? t.editBlocked : undefined}
                disabled={hasDraft || steering}
                onClick={() => onEdit(id)}
              >
                {t.edit}
              </button>
              <button type="button" className={button} aria-label={t.removeNamed(label)} disabled={steering} onClick={() => onRemove(id)}>
                {t.remove}
              </button>
            </li>
          );
        })}
      </ol>
    </section>
  );
}
