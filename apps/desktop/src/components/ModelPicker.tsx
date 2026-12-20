import { useEffect, useId, useRef, useState } from "react";
import { groupByKind, switchNeedsConfirmation } from "../lib/providers";
import { shouldApplyRadio } from "../lib/radio";
import type { ModelInfo, ProviderEntry, ProviderStatus } from "../lib/types";
import { endpointHost, insecureTransportMessage } from "../lib/providerForm";
import { CapabilityBadges, InsecureTransportWarning, ProviderBadge } from "./Badges";
import { ChevronDown } from "./icons";

interface Props {
  providers: ProviderEntry[];
  providerId: string;
  /** `clearConversation` is true once the user confirmed a switch that starts a new chat. */
  onProviderChange: (id: string, clearConversation: boolean) => void;
  status: ProviderStatus | null;
  models: ModelInfo[];
  model: string;
  onModelChange: (id: string) => void;
  /** True while a reply is being generated: the choice must not change under it. */
  disabled: boolean;
  /** Turns in the conversation; switching away from them needs confirmation (see the rule). */
  turnCount: number;
}

/**
 * Combined provider + model control. Radio groups give arrow-key navigation and screen reader
 * semantics for free. Choosing a provider loads its models; it never changes by itself.
 */
export function ModelPicker({
  providers,
  providerId,
  onProviderChange,
  status,
  models,
  model,
  onModelChange,
  disabled,
  turnCount,
}: Props) {
  const [open, setOpen] = useState(false);
  const [pendingSwitch, setPendingSwitch] = useState<string | null>(null);
  // A running request freezes the choice: close the panel for good, it must not reappear after.
  if (disabled && (open || pendingSwitch !== null)) {
    setOpen(false);
    setPendingSwitch(null);
  }
  const root = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  const panelId = useId();
  const provider = providers.find((p) => p.id === providerId);
  const current = models.find((m) => m.id === model);
  const groups = groupByKind(providers);

  const pendingProvider = providers.find((p) => p.id === pendingSwitch) ?? null;
  const cancelSwitch = useRef<HTMLButtonElement>(null);

  const close = (restoreFocus: boolean) => {
    setOpen(false);
    setPendingSwitch(null);
    if (restoreFocus) trigger.current?.focus();
  };

  useEffect(() => {
    if (!open) return;
    const checked = panel.current?.querySelector<HTMLInputElement>("input[type=radio]:checked");
    (checked ?? panel.current?.querySelector<HTMLInputElement>("input"))?.focus();
    const onPointerDown = (e: PointerEvent) => {
      if (e.target instanceof Node && !root.current?.contains(e.target)) {
        setOpen(false);
        setPendingSwitch(null);
      }
    };
    // Esc while focus is elsewhere (e.g. the composer) closes the panel
    // instead of reaching the window-level handler that hides Sky.
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented) return;
      if (e.target instanceof Node && root.current?.contains(e.target)) return;
      e.preventDefault();
      setOpen(false);
      setPendingSwitch(null);
    };
    document.addEventListener("pointerdown", onPointerDown);
    document.addEventListener("keydown", onKeyDown, true);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      document.removeEventListener("keydown", onKeyDown, true);
    };
  }, [open]);

  // Ask before a switch that would hand earlier messages to another kind of provider.
  const choose = (id: string) => {
    const target = providers.find((p) => p.id === id);
    if (!target || id === providerId) return;
    if (switchNeedsConfirmation(turnCount, provider?.kind, target.kind)) setPendingSwitch(id);
    else onProviderChange(id, false);
  };

  const confirmSwitch = () => {
    if (pendingSwitch === null) return;
    const id = pendingSwitch;
    setPendingSwitch(null);
    onProviderChange(id, true);
  };

  useEffect(() => {
    if (pendingSwitch !== null) cancelSwitch.current?.focus();
  }, [pendingSwitch]);

  const label = provider
    ? `${provider.name} · ${current?.displayName ?? (models.length === 0 ? "no models" : "choose a model")}`
    : "Choose a model";

  return (
    <div
      ref={root}
      className="ml-1 min-w-0"
      onKeyDown={(e) => {
        if (!open) return;
        if (e.key === "Escape") {
          e.preventDefault(); // handled here, so the window does not hide
          // Esc first cancels a pending switch, then closes the panel.
          if (pendingSwitch !== null) setPendingSwitch(null);
          else close(true);
        } else if (e.key === "Enter" && e.target instanceof HTMLInputElement) {
          e.preventDefault();
          close(true);
        }
      }}
    >
      <button
        ref={trigger}
        type="button"
        aria-haspopup="dialog"
        aria-expanded={open}
        aria-controls={open ? panelId : undefined}
        aria-label={`Provider and model: ${label}${provider?.kind === "remote" ? ", remote provider" : ""}`}
        disabled={disabled}
        onClick={() => setOpen((v) => !v)}
        className="flex max-w-full min-w-0 items-center gap-1.5 rounded-md px-1.5 py-1 text-[12px] text-neutral-600 hover:bg-black/5 focus-visible:ring-2 focus-visible:ring-accent/50 focus-visible:outline-none disabled:opacity-50 dark:text-neutral-300 dark:hover:bg-white/10"
      >
        {provider && <ProviderBadge provider={provider} />}
        <span className="truncate">{label}</span>
        <ChevronDown width={12} height={12} className="shrink-0" />
      </button>
      {open && (
        <div
          ref={panel}
          id={panelId}
          role="dialog"
          aria-label="Choose provider and model"
          className="absolute top-full right-3 left-3 z-20 mt-1 flex max-h-[min(24rem,70vh)] flex-col gap-3 overflow-y-auto rounded-xl border border-black/10 bg-white p-3 text-[12px] shadow-lg dark:border-white/15 dark:bg-neutral-800"
        >
          <fieldset className="flex flex-col gap-2">
            <legend className="mb-1 font-semibold">Provider</legend>
            {providers.length === 0 && <p className="text-neutral-600 dark:text-neutral-400">No providers found.</p>}
            <ProviderGroup title="Local" providers={groups.local} providerId={providerId} onChoose={choose} />
            <ProviderGroup title="Remote" providers={groups.remote} providerId={providerId} onChoose={choose} />
            {provider?.insecureTransport && <InsecureTransportWarning host={endpointHost(provider.endpoint)} />}
            {pendingProvider && (
              <div
                role="alertdialog"
                aria-label={`Switch to ${pendingProvider.name}`}
                className="flex flex-col gap-2 rounded-lg bg-amber-50 p-2 text-amber-900 dark:bg-amber-400/10 dark:text-amber-200"
              >
                <p>Switching to {pendingProvider.name} starts a new chat. Earlier messages stay on this device.</p>
                <div className="flex justify-end gap-2">
                  <button
                    ref={cancelSwitch}
                    type="button"
                    onClick={() => setPendingSwitch(null)}
                    className="rounded-full border border-black/10 px-3 py-1 hover:bg-black/5 focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none dark:border-white/15 dark:hover:bg-white/10"
                  >
                    Cancel
                  </button>
                  <button
                    type="button"
                    onClick={confirmSwitch}
                    className="rounded-full bg-neutral-900 px-3 py-1 text-white hover:opacity-80 focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none dark:bg-white dark:text-neutral-900"
                  >
                    Switch
                  </button>
                </div>
              </div>
            )}
          </fieldset>
          <fieldset className="flex flex-col gap-1">
            <legend className="mb-1 font-semibold">Model</legend>
            <ModelList
              status={status}
              models={models}
              model={model}
              onChange={onModelChange}
              onPicked={() => close(true)}
            />
          </fieldset>
        </div>
      )}
    </div>
  );
}

function ProviderGroup(props: {
  title: string;
  providers: ProviderEntry[];
  providerId: string;
  onChoose: (id: string) => void;
}) {
  const headingId = useId();
  // The key that led to the next click: arrows only move focus, they must not select.
  const lastKey = useRef<string | null>(null);
  if (props.providers.length === 0) return null;
  return (
    <div role="group" aria-labelledby={headingId} className="flex flex-col gap-0.5">
      <p id={headingId} className="text-[10px] font-semibold tracking-wide text-neutral-600 uppercase dark:text-neutral-400">
        {props.title}
      </p>
      {props.providers.map((p) => (
        <label
          key={p.id}
          className="flex cursor-pointer items-center gap-2 rounded-md px-2 py-1 hover:bg-black/5 has-[:checked]:bg-accent/10 has-[:focus-visible]:ring-2 has-[:focus-visible]:ring-accent/60 dark:hover:bg-white/10"
        >
          <input
            type="radio"
            name="provider"
            value={p.id}
            checked={p.id === props.providerId}
            // Selection happens on click (mouse, Space) or Enter, never on arrow-key focus moves.
            onChange={() => undefined}
            onKeyDown={(e) => {
              lastKey.current = e.key;
              if (e.key === "Enter") {
                e.preventDefault();
                e.stopPropagation(); // Enter chooses here; it must not close the panel
                props.onChoose(p.id);
              }
            }}
            onKeyUp={() => {
              lastKey.current = null;
            }}
            onClick={() => {
              const key = lastKey.current;
              lastKey.current = null;
              if (shouldApplyRadio(key)) props.onChoose(p.id);
            }}
            className="size-3 accent-accent focus:outline-none"
          />
          <span className="min-w-0 flex-1 truncate">{p.name}</span>
          {p.insecureTransport && (
            <span
              title={insecureTransportMessage(endpointHost(p.endpoint))}
              className="shrink-0 rounded-full bg-amber-100 px-1.5 py-px text-[10px] leading-4 font-medium text-amber-900 dark:bg-amber-400/20 dark:text-amber-200"
            >
              HTTP
            </span>
          )}
          <ProviderBadge provider={p} />
        </label>
      ))}
    </div>
  );
}

function ModelList(props: {
  status: ProviderStatus | null;
  models: ModelInfo[];
  model: string;
  onChange: (id: string) => void;
  onPicked: () => void;
}) {
  const { status, models } = props;
  if (status === null) {
    return <p role="status" className="text-neutral-600 dark:text-neutral-400">Loading models…</p>;
  }
  if (status.state === "unavailable") {
    return (
      <p role="status" className="break-words text-rose-700 dark:text-rose-300">
        Provider unavailable: {status.reason}
      </p>
    );
  }
  if (models.length === 0) {
    return <p role="status" className="text-neutral-600 dark:text-neutral-400">This provider lists no models.</p>;
  }
  return (
    <div className="flex flex-col gap-0.5">
      {models.map((m) => (
        <label
          key={m.id}
          className="flex cursor-pointer flex-col gap-1 rounded-md px-2 py-1 hover:bg-black/5 has-[:checked]:bg-accent/10 has-[:focus-visible]:ring-2 has-[:focus-visible]:ring-accent/60 dark:hover:bg-white/10"
        >
          <span className="flex items-center gap-2">
            <input
              type="radio"
              name="model"
              value={m.id}
              checked={m.id === props.model}
              onChange={() => props.onChange(m.id)}
              // A mouse click (detail > 0) completes the choice; arrow keys only move through the list.
              onClick={(e) => {
                if (e.detail > 0) props.onPicked();
              }}
              className="size-3 accent-accent focus:outline-none"
            />
            <span className="min-w-0 flex-1 truncate">{m.displayName}</span>
            {m.parameterSize && <span className="shrink-0 text-neutral-600 dark:text-neutral-400">{m.parameterSize}</span>}
          </span>
          <span className="pl-5 empty:hidden">
            <CapabilityBadges capabilities={m.capabilities} />
          </span>
        </label>
      ))}
    </div>
  );
}
