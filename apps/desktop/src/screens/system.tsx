import { useEffect, useRef, useState } from "react";
import {
  Badge,
  Banner,
  Button,
  IconBolt,
  IconChip,
  IconCheck,
  IconDownload,
  IconKeyboard,
  IconMoon,
  IconRefresh,
  IconShield,
  IconSun,
  Kbd,
  Progress,
  SelectField,
  Switch,
  TabPanel,
  Tabs,
  TextField,
  cx,
} from "../ui";
import { PreviewNote, Section } from "./parts";

export type ThemeChoice = "system" | "light" | "dark";

export interface SettingsState {
  theme: ThemeChoice;
  autostart: boolean;
  alwaysOnTop: boolean;
  hotkey: string;
  telemetry: false;
  systemPrompt: string;
}

/** Settings with vertical tabs on wide windows; the same tabs run horizontally when narrow. */
export function Settings({ value, onChange, onReset }: { value: SettingsState; onChange: (patch: Partial<SettingsState>) => void; onReset: () => void }) {
  const [tab, setTab] = useState("general");
  const [wide, setWide] = useState(true);
  const root = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const el = root.current;
    if (!el) return;
    const ro = new ResizeObserver(([entry]) => {
      if (entry) setWide(entry.contentRect.width >= 560);
    });
    ro.observe(el);
    return () => {
      ro.disconnect();
    };
  }, []);
  const tabs = [
    { id: "general", label: "General" },
    { id: "chat", label: "Chat" },
    { id: "privacy", label: "Privacy" },
  ];
  return (
    <div ref={root} className={cx("sky-root flex h-full min-h-0", wide ? "flex-row" : "flex-col")}>
      <nav aria-label="Settings sections" className={cx("shrink-0 p-2", wide ? "w-44 border-r border-line" : "overflow-x-auto border-b border-line")}>
        <Tabs listId="settings" tabs={tabs} value={tab} onChange={setTab} label="Settings sections" orientation={wide ? "vertical" : "horizontal"} />
      </nav>
      <div className="min-h-0 min-w-0 flex-1 overflow-y-auto px-5">
        <TabPanel listId="settings" id={tab}>
          {tab === "general" && (
            <>
              <Section title="Appearance">
                <ThemeChoiceGroup value={value.theme} onChange={(theme) => { onChange({ theme }); }} />
              </Section>
              <Section title="Window">
                <Switch checked={value.alwaysOnTop} onChange={(alwaysOnTop) => { onChange({ alwaysOnTop }); }} label="Keep Sky above other windows" />
                <Switch checked={value.autostart} onChange={(autostart) => { onChange({ autostart }); }} label="Start Sky when you sign in" description="Sky starts hidden in the tray." />
              </Section>
              <Section title="Shortcut" description="Shows or hides Sky from anywhere.">
                <ShortcutRecorder value={value.hotkey} onChange={(hotkey) => { onChange({ hotkey }); }} />
              </Section>
              <div className="py-4">
                <Button variant="ghost" onClick={onReset}>
                  Reset to defaults
                </Button>
              </div>
            </>
          )}
          {tab === "chat" && (
            <Section title="System prompt" description="Added to the start of every conversation.">
              <TextField label="System prompt" hideLabel value={value.systemPrompt} onChange={(e) => { onChange({ systemPrompt: e.target.value }); }} placeholder="Be concise." />
            </Section>
          )}
          {tab === "privacy" && (
            <Section title="Privacy">
              <Banner tone="ok" title="No telemetry">Sky sends nothing about how you use it. There is no switch for this because there is nothing to switch on.</Banner>
              <p className="text-xs text-muted">Messages leave this computer only when you pick a Cloud provider, and every such message is marked.</p>
            </Section>
          )}
        </TabPanel>
      </div>
    </div>
  );
}

function ThemeChoiceGroup({ value, onChange }: { value: ThemeChoice; onChange: (t: ThemeChoice) => void }) {
  const options: { id: ThemeChoice; label: string; icon: React.ReactNode }[] = [
    { id: "system", label: "System", icon: <IconChip width={14} height={14} /> },
    { id: "light", label: "Light", icon: <IconSun width={14} height={14} /> },
    { id: "dark", label: "Dark", icon: <IconMoon width={14} height={14} /> },
  ];
  return (
    <div role="radiogroup" aria-label="Theme" className="flex gap-2">
      {options.map((o) => (
        <label key={o.id} className={cx("flex flex-1 cursor-pointer items-center justify-center gap-1.5 rounded-md border px-3 py-2 text-sm has-focus-visible:outline-2 has-focus-visible:outline-offset-2 has-focus-visible:outline-accent", value === o.id ? "border-accent bg-accent-soft font-medium" : "border-control hover:bg-sunken")}>
          <input type="radio" name="theme" value={o.id} checked={value === o.id} onChange={() => { onChange(o.id); }} className="sr-only" />
          {o.icon}
          {o.label}
        </label>
      ))}
    </div>
  );
}

/** Pure: turns a keydown into an accelerator string, or null while only modifiers are held. */
export function acceleratorFromEvent(e: { key: string; ctrlKey: boolean; metaKey: boolean; altKey: boolean; shiftKey: boolean }): string | null {
  if (["Control", "Meta", "Alt", "Shift"].includes(e.key)) return null;
  const parts: string[] = [];
  if (e.ctrlKey) parts.push("Ctrl");
  if (e.metaKey) parts.push("Cmd");
  if (e.altKey) parts.push("Alt");
  if (e.shiftKey) parts.push("Shift");
  if (parts.length === 0) return null; // a global shortcut without a modifier would steal normal typing
  parts.push(e.key === " " ? "Space" : e.key.length === 1 ? e.key.toUpperCase() : e.key);
  return parts.join("+");
}

/** Click to record, press the combination, Esc cancels. The current value is always visible. */
export function ShortcutRecorder({ value, onChange }: { value: string; onChange: (v: string) => void }) {
  const [recording, setRecording] = useState(false);
  const [hint, setHint] = useState<string | null>(null);
  return (
    <div className="flex flex-col gap-1.5">
      <div className="flex items-center gap-2">
        <button
          type="button"
          aria-label={recording ? "Press the new shortcut, or Escape to cancel" : `Shortcut ${value}. Activate to change.`}
          aria-pressed={recording}
          onClick={() => {
            setRecording((r) => !r);
            setHint(null);
          }}
          onBlur={() => {
            setRecording(false);
          }}
          onKeyDown={(e) => {
            if (!recording) return;
            e.preventDefault();
            if (e.key === "Escape") {
              setRecording(false);
              return;
            }
            const acc = acceleratorFromEvent(e);
            if (acc === null) {
              if (!["Control", "Meta", "Alt", "Shift"].includes(e.key)) setHint("Add Ctrl, Alt, Shift or Cmd so normal typing keeps working.");
              return;
            }
            onChange(acc);
            setRecording(false);
          }}
          className={cx("min-h-8 rounded-md border px-3 text-sm", recording ? "border-accent bg-accent-soft" : "border-control bg-surface hover:bg-sunken")}
        >
          {recording ? "Press keys…" : value.split("+").map((k, i) => <span key={i}>{i > 0 && <span aria-hidden="true"> + </span>}<Kbd>{k}</Kbd></span>)}
        </button>
      </div>
      <p role="status" className="min-h-4 text-2xs text-muted">
        {hint}
      </p>
    </div>
  );
}

export interface ShortcutVM {
  id: string;
  label: string;
  keys: string[];
  scope: "Global" | "Window" | "Chat";
}

export function KeyboardShortcuts({ shortcuts }: { shortcuts: ShortcutVM[] }) {
  const scopes = ["Global", "Window", "Chat"] as const;
  return (
    <div className="sky-root h-full overflow-y-auto px-4 py-3">
      <h2 className="mb-2 flex items-center gap-2 text-base font-semibold">
        <IconKeyboard className="text-muted" /> Keyboard shortcuts
      </h2>
      {scopes.map((scope) => {
        const rows = shortcuts.filter((s) => s.scope === scope);
        if (rows.length === 0) return null;
        return (
          <section key={scope} aria-label={scope} className="mb-4">
            <h3 className="mb-1 text-2xs font-semibold tracking-wide text-muted uppercase">{scope}</h3>
            <dl className="divide-y divide-line rounded-lg border border-line">
              {rows.map((s) => (
                <div key={s.id} className="flex items-center justify-between gap-3 px-3 py-2">
                  <dt className="text-sm">{s.label}</dt>
                  <dd className="flex shrink-0 items-center gap-1">
                    {s.keys.map((k) => (
                      <Kbd key={k}>{k}</Kbd>
                    ))}
                  </dd>
                </div>
              ))}
            </dl>
          </section>
        );
      })}
    </div>
  );
}

export interface HardwareVM {
  cpuPercent: number;
  ramUsedGb: number;
  ramTotalGb: number;
  gpu?: { name: string; vramUsedGb: number; vramTotalGb: number };
  sky: { ramMb: number; cpuPercent: number };
}

/** Resource meters. A meter turns warn at 75 % and danger at 90 %, and always shows the number. */
export function HardwareMonitor({ data }: { data: HardwareVM }) {
  return (
    <div className="sky-root flex h-full flex-col gap-4 overflow-y-auto p-4">
      <PreviewNote>Hardware monitoring arrives with chapter 14. Values are sample data.</PreviewNote>
      <Meter label="CPU" value={data.cpuPercent / 100} text={`${Math.round(data.cpuPercent)} %`} />
      <Meter label="Memory" value={data.ramUsedGb / data.ramTotalGb} text={`${data.ramUsedGb.toFixed(1)} of ${data.ramTotalGb} GB`} />
      {data.gpu ? (
        <Meter label={`GPU memory · ${data.gpu.name}`} value={data.gpu.vramUsedGb / data.gpu.vramTotalGb} text={`${data.gpu.vramUsedGb.toFixed(1)} of ${data.gpu.vramTotalGb} GB`} />
      ) : (
        <p className="text-xs text-muted">No GPU detected. Models run on the CPU.</p>
      )}
      <Section title="Sky itself">
        <dl className="grid grid-cols-2 gap-3 text-sm">
          <div>
            <dt className="text-2xs text-muted">Memory</dt>
            <dd className="font-medium tabular-nums">{data.sky.ramMb} MB</dd>
          </div>
          <div>
            <dt className="text-2xs text-muted">CPU</dt>
            <dd className="font-medium tabular-nums">{data.sky.cpuPercent.toFixed(1)} %</dd>
          </div>
        </dl>
      </Section>
    </div>
  );
}

export function meterTone(fraction: number): "accent" | "warn" | "danger" {
  return fraction >= 0.9 ? "danger" : fraction >= 0.75 ? "warn" : "accent";
}

function Meter({ label, value, text }: { label: string; value: number; text: string }) {
  const tone = meterTone(value);
  return (
    <div className="flex flex-col gap-1.5">
      <div className="flex items-baseline justify-between gap-2 text-sm">
        <span className="font-medium">{label}</span>
        <span className="flex items-center gap-1.5 tabular-nums text-muted">
          {tone !== "accent" && <Badge tone={tone === "warn" ? "warn" : "danger"}>{tone === "warn" ? "High" : "Critical"}</Badge>}
          {text}
        </span>
      </div>
      <Progress label={label} value={value} tone={tone} />
    </div>
  );
}

export type UpdateState =
  | { kind: "idle"; lastChecked: string }
  | { kind: "checking" }
  | { kind: "available"; version: string; notes: string[] }
  | { kind: "downloading"; version: string; progress: number }
  | { kind: "ready"; version: string }
  | { kind: "error"; message: string };

/** Update flow: check, download, restart. Nothing downloads or installs without a click. */
export function UpdateManager({ current, state, onCheck, onDownload, onRestart }: { current: string; state: UpdateState; onCheck: () => void; onDownload: () => void; onRestart: () => void }) {
  return (
    <div className="sky-root flex h-full flex-col gap-4 overflow-y-auto p-4">
      <PreviewNote>Automatic updates arrive with chapter 19; no update channel exists yet.</PreviewNote>
      <div>
        <h2 className="text-base font-semibold">Sky {current}</h2>
        <p role="status" className="text-xs text-muted">
          {state.kind === "idle" && `You are up to date. Last checked ${state.lastChecked}.`}
          {state.kind === "checking" && "Checking for updates…"}
          {state.kind === "available" && `Version ${state.version} is available.`}
          {state.kind === "downloading" && `Downloading ${state.version}…`}
          {state.kind === "ready" && `Version ${state.version} is ready to install.`}
          {state.kind === "error" && "Could not check for updates."}
        </p>
      </div>
      {state.kind === "available" && (
        <>
          <ul className="list-disc pl-5 text-sm">
            {state.notes.map((n) => (
              <li key={n}>{n}</li>
            ))}
          </ul>
          <div><Button variant="primary" onClick={onDownload}><IconDownload width={14} height={14} /> Download {state.version}</Button></div>
        </>
      )}
      {state.kind === "downloading" && <Progress label="Update download" value={state.progress} />}
      {state.kind === "ready" && (
        <div><Button variant="primary" onClick={onRestart}><IconRefresh width={14} height={14} /> Restart to update</Button></div>
      )}
      {state.kind === "error" && <Banner tone="danger" title="Update check failed">{state.message}</Banner>}
      {(state.kind === "idle" || state.kind === "error") && (
        <div><Button onClick={onCheck}>Check for updates</Button></div>
      )}
      {state.kind === "checking" && <Button loading disabled={false}>Checking</Button>}
    </div>
  );
}

const STEPS = ["Welcome", "Model", "Shortcut", "Privacy"] as const;

/**
 * First-run flow: four short steps, back always possible, skippable. It never installs or
 * connects anything on its own; the model step only shows what was detected.
 */
export function Onboarding({
  detected,
  hotkey,
  onHotkeyChange,
  onFinish,
  onSkip,
}: {
  detected: { provider: string; models: string[] } | null;
  hotkey: string;
  onHotkeyChange: (v: string) => void;
  onFinish: () => void;
  onSkip: () => void;
}) {
  const [step, setStep] = useState(0);
  const last = step === STEPS.length - 1;
  const heading = useRef<HTMLHeadingElement>(null);
  const first = useRef(true);
  useEffect(() => {
    if (first.current) {
      first.current = false;
      return;
    }
    heading.current?.focus();
  }, [step]);
  return (
    <div className="sky-root flex h-full flex-col px-6 py-5">
      <ol aria-label="Progress" className="mb-6 flex gap-1.5">
        {STEPS.map((s, i) => (
          <li key={s} aria-current={i === step ? "step" : undefined} className={cx("h-1 flex-1 rounded-full", i <= step ? "bg-accent" : "bg-line")}>
            <span className="sr-only">
              Step {i + 1} of {STEPS.length}: {s}
            </span>
          </li>
        ))}
      </ol>
      <div className="flex-1 overflow-y-auto">
        <h2 ref={heading} tabIndex={-1} className="mb-2 text-xl font-semibold outline-none">
          {step === 0 && "Meet Sky"}
          {step === 1 && "Pick a model"}
          {step === 2 && "Open Sky from anywhere"}
          {step === 3 && "Your data stays here"}
        </h2>
        {step === 0 && <p className="text-sm text-muted">A small assistant that lives in a corner of your screen. It works with models on your own computer, and with cloud services only if you add them.</p>}
        {step === 1 &&
          (detected ? (
            <div className="flex flex-col gap-2">
              <Banner tone="ok" title={`${detected.provider} is running`}>{detected.models.length} models found on this computer.</Banner>
              <ul className="flex flex-col gap-1 text-sm">
                {detected.models.map((m) => (
                  <li key={m} className="flex items-center gap-2"><IconCheck width={14} height={14} className="text-ok" /> {m}</li>
                ))}
              </ul>
            </div>
          ) : (
            <Banner tone="warn" title="No local model provider found">Install Ollama or LM Studio, or add a cloud provider later in Settings. You can skip this step.</Banner>
          ))}
        {step === 2 && (
          <div className="flex flex-col gap-2">
            <p className="text-sm text-muted">Press this shortcut anywhere to show or hide Sky.</p>
            <ShortcutRecorder value={hotkey} onChange={onHotkeyChange} />
          </div>
        )}
        {step === 3 && (
          <ul className="flex flex-col gap-2 text-sm">
            <li className="flex gap-2"><IconShield className="mt-0.5 shrink-0 text-ok" /> No account, no telemetry.</li>
            <li className="flex gap-2"><IconBolt className="mt-0.5 shrink-0 text-ok" /> Conversations stay on this computer.</li>
            <li className="flex gap-2"><IconShield className="mt-0.5 shrink-0 text-ok" /> API keys go to the system keychain, never to a file.</li>
          </ul>
        )}
      </div>
      <footer className="flex items-center justify-between gap-2 pt-4">
        <Button variant="ghost" onClick={onSkip}>Skip</Button>
        <div className="flex gap-2">
          {step > 0 && <Button onClick={() => { setStep(step - 1); }}>Back</Button>}
          <Button variant="primary" onClick={() => { if (last) onFinish(); else setStep(step + 1); }}>{last ? "Start chatting" : "Continue"}</Button>
        </div>
      </footer>
    </div>
  );
}

export { SelectField };
