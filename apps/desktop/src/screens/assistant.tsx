import { useEffect, useState } from "react";
import {
  Badge,
  Banner,
  Button,
  EmptyState,
  IconAlert,
  IconBolt,
  IconBrain,
  IconCheck,
  IconClose,
  IconCursor,
  IconEye,
  IconMic,
  IconMicOff,
  IconMonitor,
  IconSearch,
  IconShield,
  IconStop,
  IconTrash,
  Kbd,
  Modal,
  Switch,
  TextField,
  cx,
} from "../ui";
import { PreviewNote } from "./parts";

/** Voice mode: push-to-talk or hands-free. The level meter is a pure view of a 0..1 value. */
export function VoiceMode({
  state,
  level,
  transcript,
  onToggleListening,
  onClose,
  micAllowed,
}: {
  state: "idle" | "listening" | "thinking" | "speaking";
  /** Input level 0..1. */
  level: number;
  transcript: string;
  onToggleListening: () => void;
  onClose: () => void;
  micAllowed: boolean;
}) {
  const label = { idle: "Tap to talk", listening: "Listening…", thinking: "Thinking…", speaking: "Speaking…" }[state];
  const bars = 21;
  return (
    <div className="sky-root flex h-full flex-col items-center justify-between gap-4 px-6 py-5">
      <div className="flex w-full justify-between">
        <PreviewNote>Voice input arrives with chapter 09. Nothing is recorded here.</PreviewNote>
      </div>
      <div className="flex flex-col items-center gap-6">
        <div aria-hidden="true" className="flex h-16 items-center gap-1">
          {Array.from({ length: bars }, (_, i) => {
            const centre = 1 - Math.abs(i - (bars - 1) / 2) / ((bars - 1) / 2);
            const h = state === "listening" ? 6 + level * centre * 58 : state === "idle" ? 6 : 6 + centre * 14;
            return <span key={i} style={{ height: h }} className={cx("w-1 rounded-full transition-[height] duration-100", state === "idle" ? "bg-line" : "bg-accent")} />;
          })}
        </div>
        <p role="status" aria-live="polite" className="text-base font-medium">
          {micAllowed ? label : "Microphone access is off"}
        </p>
        {!micAllowed && (
          <Banner tone="warn" title="Sky cannot hear you">
            Allow microphone access for Sky in your system settings, then try again.
          </Banner>
        )}
        <div role="log" aria-label="Transcript" className="selectable min-h-12 max-w-sm text-center text-sm text-muted">
          {transcript}
        </div>
      </div>
      <div className="flex items-center gap-3">
        <button
          type="button"
          aria-pressed={state === "listening"}
          aria-label={state === "listening" ? "Stop listening" : "Start listening"}
          disabled={!micAllowed}
          onClick={onToggleListening}
          className={cx(
            "grid size-14 place-items-center rounded-full transition-colors disabled:opacity-40",
            state === "listening" ? "bg-accent text-accent-fg" : "bg-ink text-ink-fg hover:opacity-85",
          )}
        >
          {micAllowed ? <IconMic width={22} height={22} /> : <IconMicOff width={22} height={22} />}
        </button>
        <Button onClick={onClose}>Back to chat</Button>
      </div>
      <p className="text-2xs text-muted">
        Hold <Kbd>Space</Kbd> to talk, release to send.
      </p>
    </div>
  );
}

export interface DisplayVM {
  id: string;
  name: string;
  size: string;
  primary?: boolean;
}

/**
 * Screen sharing: the user picks what the model may see. While active, a persistent indicator
 * and a one-click stop are always shown; sharing never starts without an explicit choice.
 */
export function ScreenShare({
  displays,
  sharing,
  selected,
  onSelect,
  onStart,
  onStop,
  redactPasswords,
  onRedactChange,
}: {
  displays: DisplayVM[];
  sharing: boolean;
  selected: string;
  onSelect: (id: string) => void;
  onStart: () => void;
  onStop: () => void;
  redactPasswords: boolean;
  onRedactChange: (v: boolean) => void;
}) {
  return (
    <div className="sky-root flex h-full flex-col gap-4 overflow-y-auto p-4">
      <PreviewNote>Screen capture arrives with chapter 10. The preview below is a placeholder frame, not a capture.</PreviewNote>
      {sharing && (
        <div role="status" className="flex items-center gap-2 rounded-lg bg-danger-soft px-3 py-2 text-sm">
          <span aria-hidden="true" className="size-2 animate-pulse rounded-full bg-danger" />
          <span className="flex-1 font-medium">Sky can see {displays.find((d) => d.id === selected)?.name}</span>
          <Button size="sm" variant="danger" onClick={onStop}>
            <IconStop width={12} height={12} /> Stop sharing
          </Button>
        </div>
      )}
      <fieldset disabled={sharing} className="flex flex-col gap-2">
        <legend className="mb-1 text-sm font-semibold">What can Sky see?</legend>
        {displays.map((d) => (
          <label key={d.id} className={cx("flex cursor-pointer items-center gap-3 rounded-lg border p-3 has-focus-visible:outline-2 has-focus-visible:outline-offset-2 has-focus-visible:outline-accent", selected === d.id ? "border-accent bg-accent-soft" : "border-line hover:bg-sunken", sharing && "opacity-60")}>
            <input type="radio" name="display" value={d.id} checked={selected === d.id} onChange={() => { onSelect(d.id); }} className="sr-only" />
            <IconMonitor className="shrink-0 text-muted" />
            <span className="min-w-0 flex-1">
              <span className="block truncate text-sm font-medium">{d.name}</span>
              <span className="block text-2xs text-muted">
                {d.size}
                {d.primary ? " · primary" : ""}
              </span>
            </span>
            {selected === d.id && <IconCheck className="text-accent" aria-label="Selected" role="img" />}
          </label>
        ))}
      </fieldset>
      <Switch checked={redactPasswords} onChange={onRedactChange} label="Hide password fields" description="Fields that look like passwords are blanked before the model sees the frame." disabled={sharing} />
      <div className="flex justify-end">
        {!sharing && (
          <Button variant="primary" onClick={onStart}>
            <IconEye width={14} height={14} /> Start sharing
          </Button>
        )}
      </div>
    </div>
  );
}

export interface AgentStepVM {
  id: string;
  title: string;
  detail?: string;
  state: "done" | "running" | "pending" | "failed" | "waiting" | "blocked";
}

const stepTone = { done: "ok", running: "accent", pending: "neutral", failed: "danger", waiting: "warn", blocked: "danger" } as const;
const stepText = { done: "Done", running: "Running", pending: "Pending", failed: "Failed", waiting: "Needs your approval", blocked: "Blocked" } as const;

/** What the agent is doing, step by step, with an always-visible emergency stop. */
export function AgentActivity({ goal, steps, onStopAll, stopped }: { goal: string; steps: AgentStepVM[]; onStopAll: () => void; stopped: boolean }) {
  const running = steps.some((s) => s.state === "running" || s.state === "waiting");
  return (
    <div className="sky-root flex h-full min-h-0 flex-col">
      <header className="flex items-start gap-3 border-b border-line px-4 py-3">
        <div className="min-w-0 flex-1">
          <p className="text-2xs tracking-wide text-muted uppercase">Task</p>
          <h2 className="text-base font-semibold break-words">{goal}</h2>
        </div>
        <Button variant="danger" size="sm" disabled={!running || stopped} onClick={onStopAll} aria-keyshortcuts="Control+Shift+Escape">
          <IconStop width={12} height={12} /> Stop all
        </Button>
      </header>
      <div className="px-4 pt-3">
        <PreviewNote>The agent engine arrives with chapter 13. These steps are sample data.</PreviewNote>
      </div>
      {stopped && (
        <div className="px-4 pt-3">
          <Banner tone="danger" title="Stopped">Every pending action was cancelled. Nothing further will run.</Banner>
        </div>
      )}
      <ol aria-label="Steps" className="min-h-0 flex-1 overflow-y-auto px-4 py-3">
        {steps.map((s, i) => (
          <li key={s.id} className="relative flex gap-3 pb-4 last:pb-0">
            {i < steps.length - 1 && <span aria-hidden="true" className="absolute top-6 bottom-0 left-2.5 w-px bg-line" />}
            <span className={cx("z-10 grid size-5 shrink-0 place-items-center rounded-full text-2xs", s.state === "done" ? "bg-ok text-canvas" : s.state === "failed" || s.state === "blocked" ? "bg-danger text-canvas" : s.state === "running" ? "bg-accent text-accent-fg" : s.state === "waiting" ? "bg-warn text-canvas" : "border border-control bg-surface text-muted")}>
              {s.state === "done" ? <IconCheck width={12} height={12} /> : s.state === "failed" || s.state === "blocked" ? <IconClose width={12} height={12} /> : s.state === "waiting" ? <IconAlert width={12} height={12} /> : i + 1}
            </span>
            <div className="min-w-0 flex-1">
              <p className="flex flex-wrap items-center gap-2 text-sm font-medium">
                {s.title} <Badge tone={stepTone[s.state]}>{stepText[s.state]}</Badge>
              </p>
              {s.detail && <p className="selectable font-mono text-2xs break-words text-muted">{s.detail}</p>}
            </div>
          </li>
        ))}
      </ol>
    </div>
  );
}

export type RiskLevel = "low" | "medium" | "high";

export interface PermissionRequestVM {
  action: string;
  /** What exactly will happen, in plain words. */
  detail: string;
  target: string;
  risk: RiskLevel;
  /** Where the request originates, so injected requests are recognisable. */
  source: string;
}

const riskText = { low: "Low risk", medium: "Medium risk", high: "High risk" } as const;
const riskTone = { low: "ok", medium: "warn", high: "danger" } as const;

/**
 * Permission prompt for a sensitive action. It is blocking: no Esc, no click-away. "Deny" is the
 * default focus, and approving once is the primary choice; a standing approval is a separate,
 * visibly weaker control that high-risk actions do not offer at all.
 */
export function PermissionDialog({
  request,
  open,
  onAllowOnce,
  onAllowAlways,
  onDeny,
}: {
  request: PermissionRequestVM;
  open: boolean;
  onAllowOnce: () => void;
  onAllowAlways: () => void;
  onDeny: () => void;
}) {
  return (
    <Modal
      open={open}
      blocking
      onClose={onDeny}
      title={request.action}
      description={`Requested by ${request.source}`}
      width="sm"
      footer={
        <>
          {request.risk !== "high" && (
            <Button variant="ghost" onClick={onAllowAlways}>
              Always allow this
            </Button>
          )}
          <Button variant="secondary" onClick={onDeny} data-autofocus>
            Deny
          </Button>
          <Button variant="primary" onClick={onAllowOnce}>
            Allow once
          </Button>
        </>
      }
    >
      <div className="flex flex-col gap-3">
        <div className="flex items-center gap-2">
          <IconShield className="text-muted" />
          <Badge tone={riskTone[request.risk]}>{riskText[request.risk]}</Badge>
        </div>
        <p className="text-sm">{request.detail}</p>
        <p className="selectable rounded-md bg-sunken px-2.5 py-1.5 font-mono text-xs break-all">{request.target}</p>
        {request.risk === "high" && <p className="text-xs text-muted">Actions like this always ask. They cannot be allowed permanently.</p>}
      </div>
    </Modal>
  );
}

export interface MemoryVM {
  id: string;
  text: string;
  created: string;
  source: "you" | "conversation";
}

/** Everything Sky remembers, readable and deletable. Memory can be switched off as a whole. */
export function MemoryManagement({
  enabled,
  onEnabledChange,
  memories,
  onDelete,
  onClearAll,
}: {
  enabled: boolean;
  onEnabledChange: (v: boolean) => void;
  memories: MemoryVM[];
  onDelete: (id: string) => void;
  onClearAll: () => void;
}) {
  const [q, setQ] = useState("");
  const [confirm, setConfirm] = useState(false);
  const shown = memories.filter((m) => m.text.toLocaleLowerCase().includes(q.trim().toLocaleLowerCase()));
  return (
    <div className="sky-root flex h-full min-h-0 flex-col gap-3 p-4">
      <PreviewNote>Local memory arrives with chapter 08. The entries below are sample data.</PreviewNote>
      <Switch checked={enabled} onChange={onEnabledChange} label="Remember things across chats" description="Stored only on this computer. Never sent to a provider unless it is part of the message you send." />
      <TextField label="Search memories" hideLabel placeholder="Search memories" leading={<IconSearch width={14} height={14} />} value={q} onChange={(e) => { setQ(e.target.value); }} disabled={memories.length === 0} />
      {shown.length === 0 ? (
        <EmptyState title={memories.length === 0 ? "Nothing remembered" : "No matches"} icon={<IconBrain />}>
          {memories.length === 0 ? "When you ask Sky to remember something, it appears here." : `No memory contains “${q}”.`}
        </EmptyState>
      ) : (
        <ul aria-label="Memories" className="min-h-0 flex-1 divide-y divide-line overflow-y-auto rounded-lg border border-line">
          {shown.map((m) => (
            <li key={m.id} className="flex items-start gap-3 px-3 py-2.5">
              <div className="min-w-0 flex-1">
                <p className="selectable text-sm break-words">{m.text}</p>
                <p className="text-2xs text-muted">
                  {m.created} · {m.source === "you" ? "You asked" : "From a conversation"}
                </p>
              </div>
              <Button size="sm" variant="ghost" aria-label={`Delete memory: ${m.text.slice(0, 40)}`} onClick={() => { onDelete(m.id); }}>
                <IconTrash width={14} height={14} />
              </Button>
            </li>
          ))}
        </ul>
      )}
      <div className="flex justify-end">
        <Button variant="danger" size="sm" disabled={memories.length === 0} onClick={() => { setConfirm(true); }}>
          Delete all memories
        </Button>
      </div>
      <Modal
        open={confirm}
        onClose={() => { setConfirm(false); }}
        title="Delete all memories?"
        description="This cannot be undone."
        width="sm"
        footer={
          <>
            <Button onClick={() => { setConfirm(false); }}>Cancel</Button>
            <Button variant="danger" onClick={() => { onClearAll(); setConfirm(false); }}>
              Delete {memories.length}
            </Button>
          </>
        }
      />
    </div>
  );
}

/** Ticks once per `ms` while mounted; used by lab stories that animate fixture values. */
export function useTicker(ms: number, enabled = true): number {
  const [n, setN] = useState(0);
  useEffect(() => {
    if (!enabled) return;
    const t = window.setInterval(() => { setN((v) => v + 1); }, ms);
    return () => { window.clearInterval(t); };
  }, [ms, enabled]);
  return n;
}

export { IconBolt, IconCursor };
