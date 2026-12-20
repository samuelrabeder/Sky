import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import {
  AgentActivity,
  ChatHistory,
  CompactWindow,
  DownloadManager,
  ExpandedChat,
  HardwareMonitor,
  KeyboardShortcuts,
  MemoryManagement,
  ModelLibrary,
  ModelSelector,
  Onboarding,
  PermissionDialog,
  ProviderSettings,
  ScreenShare,
  Settings,
  UpdateManager,
  VoiceMode,
  type AgentStepVM,
  type ChatPhase,
  type MemoryVM,
  type SettingsState,
  type UpdateState,
} from "../screens";
import type { ChatMessageVM, DownloadVM, ModelVM, ProviderVM } from "../screens/types";
import { HUGE_CODE, LONG_LINE, LONG_REPLY, conversation, conversations, downloads as downloadFixture, models as modelFixture, providers as providerFixture, reply } from "./fixtures";

export type Params = URLSearchParams;

export interface Surface {
  id: string;
  title: string;
  group: "Chat" | "Models" | "Assistant" | "System";
  /** "mirrors": the app has this feature today. "preview": design only, backend not built. */
  status: "mirrors" | "preview";
  chapter?: string;
  variants: string[];
  render: (variant: string, params: Params) => ReactNode;
}

function useChat(initial: ChatMessageVM[], initialPhase: ChatPhase) {
  const [messages, setMessages] = useState(initial);
  const [phase, setPhase] = useState<ChatPhase>(initialPhase);
  const timer = useRef(0);
  useEffect(() => () => {
    window.clearInterval(timer.current);
  }, []);
  const stream = useCallback((id: string) => {
    let n = 0;
    window.clearInterval(timer.current);
    timer.current = window.setInterval(() => {
      n += 6;
      setMessages((ms) => ms.map((m) => (m.id === id ? { ...m, content: reply.slice(0, n) } : m)));
      if (n >= reply.length) {
        window.clearInterval(timer.current);
        setMessages((ms) => ms.map((m) => (m.id === id ? { ...m, status: "done", tokensPerSecond: 31.5 } : m)));
        setPhase("ready");
      }
    }, 40);
  }, []);
  const send = useCallback(
    (text: string) => {
      const id = `a${String(Date.now())}`;
      setMessages((ms) => [...ms, { id: `u${id}`, role: "user", content: text }, { id, role: "assistant", content: "", status: "streaming" }]);
      setPhase("streaming");
      stream(id);
    },
    [stream],
  );
  const stop = useCallback(() => {
    window.clearInterval(timer.current);
    setMessages((ms) => ms.map((m) => (m.status === "streaming" ? { ...m, status: "stopped" } : m)));
    setPhase("ready");
  }, []);
  const clear = useCallback(() => {
    window.clearInterval(timer.current);
    setMessages([]);
    setPhase("ready");
  }, []);
  return { messages, phase, send, stop, clear };
}

function chatInitial(variant: string): { messages: ChatMessageVM[]; phase: ChatPhase } {
  switch (variant) {
    case "empty":
      return { messages: [], phase: "ready" };
    case "streaming":
      return { messages: [{ id: "u", role: "user", content: "Tell me more." }, { id: "a", role: "assistant", content: "Streaming a partial answer", status: "streaming" }], phase: "streaming" };
    case "thinking":
      return { messages: [{ id: "u", role: "user", content: "Tell me more." }, { id: "a", role: "assistant", content: "", status: "streaming" }], phase: "streaming" };
    case "offline":
      return { messages: conversation, phase: "offline" };
    case "no-model":
      return { messages: [], phase: "no-model" };
    case "loading":
      return { messages: [], phase: "loading" };
    case "error":
      return { messages: [{ id: "u", role: "user", content: "Hello" }, { id: "a", role: "assistant", content: "", status: "error", error: "The model could not be found. Pull it with `ollama pull llama-small`." }], phase: "ready" };
    case "long-message":
      return { messages: [{ id: "u", role: "user", content: `${LONG_LINE}\n${"Another very long paragraph. ".repeat(40)}` }, { id: "a", role: "assistant", content: `${LONG_LINE}\n\n${"Long reply sentence. ".repeat(80)}`, status: "done" }], phase: "ready" };
    case "huge-code":
      return { messages: [{ id: "u", role: "user", content: "Show a big file" }, { id: "a", role: "assistant", content: `Here it is:\n\n${HUGE_CODE}\n\nDone.`, status: "done" }], phase: "ready" };
    case "remote":
      return { messages: [{ id: "u", role: "user", content: "Hi" }, { id: "a", role: "assistant", content: "Hello from a hosted model.", status: "done", remote: "OpenAI" }], phase: "ready" };
    default:
      return { messages: conversation, phase: "ready" };
  }
}

const ollama: ProviderVM = { id: "ollama", name: "Ollama", kind: "local", endpoint: "http://127.0.0.1:11434", status: "available" };

function ChatStory({ variant, expanded }: { variant: string; expanded?: boolean }) {
  const init = chatInitial(variant);
  const chat = useChat(init.messages, init.phase);
  const [providerId, setProviderId] = useState(variant === "remote" ? "openai" : "ollama");
  const [model, setModel] = useState(variant === "remote" ? "gpt-sample" : "llama-small");
  const [active, setActive] = useState("c1");
  const base = {
    messages: chat.messages,
    phase: chat.phase,
    provider: providerFixture.find((p) => p.id === providerId) ?? ollama,
    providers: providerFixture,
    model,
    models: modelFixture,
    onSend: chat.send,
    onStop: chat.stop,
    onRegenerate: () => {
      const last = chat.messages.filter((m) => m.role === "user").pop();
      if (last) chat.send(last.content);
    },
    onNewChat: chat.clear,
    onModelChange: setModel,
    onProviderChange: setProviderId,
    onOpenSettings: () => undefined,
    onHide: () => undefined,
    shortcut: "Ctrl+Shift+Space",
  };
  return expanded ? <ExpandedChat {...base} conversations={conversations} activeId={active} onSelect={setActive} /> : <CompactWindow {...base} />;
}

function SelectorStory() {
  const [providerId, setProviderId] = useState("ollama");
  const [model, setModel] = useState("llama-small");
  return (
    <div className="sky-root h-full p-3">
      <ModelSelector providers={providerFixture} providerId={providerId} models={modelFixture} value={model} onChange={setModel} onProviderChange={setProviderId} />
    </div>
  );
}

function ProvidersStory() {
  const [ps, setPs] = useState<ProviderVM[]>(providerFixture);
  return (
    <ProviderSettings
      providers={ps}
      onSaveKey={(id) => { setPs((p) => p.map((x) => (x.id === id ? { ...x, hasKey: true } : x))); }}
      onRemoveKey={(id) => { setPs((p) => p.map((x) => (x.id === id ? { ...x, hasKey: false } : x))); }}
      onAdd={(name, endpoint) => { setPs((p) => [...p, { id: name, name, kind: "remote", endpoint, status: "checking" }]); }}
      onRetry={(id) => { setPs((p) => p.map((x) => (x.id === id ? { ...x, status: "available" } : x))); }}
    />
  );
}

function LibraryStory({ empty }: { empty: boolean }) {
  const [ms, setMs] = useState<ModelVM[]>(empty ? [] : modelFixture);
  return (
    <ModelLibrary
      models={ms}
      providers={providerFixture}
      onDownload={(id) => { setMs((m) => m.map((x) => (x.id === id ? { ...x, installed: true } : x))); }}
      onDelete={(id) => { setMs((m) => m.map((x) => (x.id === id ? { ...x, installed: false } : x))); }}
    />
  );
}

function DownloadsStory({ empty }: { empty: boolean }) {
  const [ds, setDs] = useState<DownloadVM[]>(empty ? [] : downloadFixture);
  const set = (id: string, patch: Partial<DownloadVM>) => { setDs((d) => d.map((x) => (x.id === id ? { ...x, ...patch } : x))); };
  return (
    <DownloadManager
      downloads={ds}
      onPause={(id) => { set(id, { state: "paused" }); }}
      onResume={(id) => { set(id, { state: "downloading", speed: "30 MB/s", eta: "…" }); }}
      onCancel={(id) => { setDs((d) => d.filter((x) => x.id !== id)); }}
      onRetry={(id) => { set(id, { state: "downloading", speed: "30 MB/s", eta: "…" }); }}
      onClear={() => { setDs((d) => d.filter((x) => x.state !== "done")); }}
    />
  );
}

function HistoryStory({ empty }: { empty: boolean }) {
  const [active, setActive] = useState("c1");
  const [list, setList] = useState(empty ? [] : conversations);
  return (
    <ChatHistory
      conversations={list}
      activeId={active}
      onSelect={setActive}
      onNew={() => { setActive(""); }}
      onAction={(a, id) => {
        if (a === "delete") setList((l) => l.filter((c) => c.id !== id));
        if (a === "pin") setList((l) => l.map((c) => (c.id === id ? { ...c, pinned: !c.pinned } : c)));
      }}
    />
  );
}

const memoryFixture: MemoryVM[] = [
  { id: "m1", text: "Prefers answers in German.", created: "Today", source: "you" },
  { id: "m2", text: "Works on a Rust project called Sky.", created: "Yesterday", source: "conversation" },
];

function MemoryStory({ empty }: { empty: boolean }) {
  const [on, setOn] = useState(true);
  const [ms, setMs] = useState(empty ? [] : memoryFixture);
  return <MemoryManagement enabled={on} onEnabledChange={setOn} memories={ms} onDelete={(id) => { setMs((m) => m.filter((x) => x.id !== id)); }} onClearAll={() => { setMs([]); }} />;
}

function VoiceStory({ variant }: { variant: string }) {
  const [state, setState] = useState<"idle" | "listening" | "thinking" | "speaking">(variant === "listening" ? "listening" : "idle");
  return <VoiceMode state={state} level={0.6} transcript={state === "listening" ? "Remind me to…" : ""} micAllowed={variant !== "denied"} onToggleListening={() => { setState((s) => (s === "listening" ? "idle" : "listening")); }} onClose={() => undefined} />;
}

function ScreenStory({ variant }: { variant: string }) {
  const [sharing, setSharing] = useState(variant === "sharing");
  const [selected, setSelected] = useState("d1");
  const [redact, setRedact] = useState(true);
  return (
    <ScreenShare
      displays={[{ id: "d1", name: "Built-in display", size: "2560 × 1600", primary: true }, { id: "d2", name: "DELL U2723QE", size: "3840 × 2160" }]}
      sharing={sharing}
      selected={selected}
      onSelect={setSelected}
      onStart={() => { setSharing(true); }}
      onStop={() => { setSharing(false); }}
      redactPasswords={redact}
      onRedactChange={setRedact}
    />
  );
}

const steps: AgentStepVM[] = [
  { id: "s1", title: "Read the open document", detail: "screen.read · Notes", state: "done" },
  { id: "s2", title: "Copy the table", detail: "keyboard.shortcut · Ctrl+C", state: "done" },
  { id: "s3", title: "Open the spreadsheet app", detail: "app.launch · Calc", state: "waiting" },
  { id: "s4", title: "Paste and sum column B", state: "pending" },
];

function AgentStory({ variant }: { variant: string }) {
  const [stopped, setStopped] = useState(variant === "stopped");
  return <AgentActivity goal="Sum the table in my notes" steps={stopped ? steps.map((s) => (s.state === "waiting" || s.state === "pending" ? { ...s, state: "blocked" as const } : s)) : steps} stopped={stopped} onStopAll={() => { setStopped(true); }} />;
}

function PermissionStory({ variant }: { variant: string }) {
  const [open, setOpen] = useState(true);
  const [last, setLast] = useState<string | null>(null);
  const risk = variant === "high" ? "high" : variant === "low" ? "low" : "medium";
  const close = (r: string) => () => { setLast(r); setOpen(false); };
  return (
    <div className="sky-root grid h-full place-items-center p-4">
      <div className="text-center">
        <button type="button" className="rounded-md border border-control px-3 py-1.5 text-sm" onClick={() => { setOpen(true); }}>
          Ask again
        </button>
        <p role="status" className="mt-2 text-xs text-muted">{last ? `Last answer: ${last}` : "Waiting for an answer"}</p>
      </div>
      <PermissionDialog
        open={open}
        request={{ action: risk === "high" ? "Delete files" : "Open an application", detail: risk === "high" ? "Sky wants to delete 3 files from your Documents folder." : "Sky wants to open Calculator to finish the task.", target: risk === "high" ? "~/Documents/old/*.tmp" : "/usr/bin/gnome-calculator", risk, source: "the current task" }}
        onAllowOnce={close("allow once")}
        onAllowAlways={close("allow always")}
        onDeny={close("deny")}
      />
    </div>
  );
}

function SettingsStory() {
  const [s, setS] = useState<SettingsState>({ theme: "system", autostart: false, alwaysOnTop: true, hotkey: "Ctrl+Shift+Space", telemetry: false, systemPrompt: "" });
  return <Settings value={s} onChange={(p) => { setS((x) => ({ ...x, ...p })); }} onReset={() => { setS({ theme: "system", autostart: false, alwaysOnTop: true, hotkey: "Ctrl+Shift+Space", telemetry: false, systemPrompt: "" }); }} />;
}

function UpdateStory({ variant }: { variant: string }) {
  const initial: UpdateState =
    variant === "available" ? { kind: "available", version: "0.2.0", notes: ["Faster startup", "Fixes a crash when the model list is empty"] }
    : variant === "downloading" ? { kind: "downloading", version: "0.2.0", progress: 0.4 }
    : variant === "ready" ? { kind: "ready", version: "0.2.0" }
    : variant === "error" ? { kind: "error", message: "The update server could not be reached." }
    : { kind: "idle", lastChecked: "today" };
  const [state, setState] = useState<UpdateState>(initial);
  return <UpdateManager current="0.1.0" state={state} onCheck={() => { setState({ kind: "idle", lastChecked: "just now" }); }} onDownload={() => { setState({ kind: "ready", version: "0.2.0" }); }} onRestart={() => undefined} />;
}

function OnboardingStory({ variant }: { variant: string }) {
  const [hotkey, setHotkey] = useState("Ctrl+Shift+Space");
  return <Onboarding detected={variant === "none" ? null : { provider: "Ollama", models: ["llama-small", "vision-7b"] }} hotkey={hotkey} onHotkeyChange={setHotkey} onFinish={() => undefined} onSkip={() => undefined} />;
}

export const surfaces: Surface[] = [
  { id: "compact", title: "Compact window", group: "Chat", status: "mirrors", variants: ["conversation", "empty", "thinking", "streaming", "offline", "no-model", "loading", "error", "long-message", "huge-code", "remote"], render: (v) => <ChatStory key={v} variant={v} /> },
  { id: "expanded", title: "Expanded chat", group: "Chat", status: "preview", chapter: "07 part 3", variants: ["conversation", "empty", "streaming"], render: (v) => <ChatStory key={v} variant={v} expanded /> },
  { id: "history", title: "Chat history", group: "Chat", status: "preview", chapter: "07 part 3", variants: ["list", "empty"], render: (v) => <HistoryStory key={v} empty={v === "empty"} /> },
  { id: "selector", title: "Model selector", group: "Models", status: "mirrors", variants: ["default"], render: () => <SelectorStory /> },
  { id: "providers", title: "Provider settings", group: "Models", status: "mirrors", variants: ["default"], render: () => <ProvidersStory /> },
  { id: "library", title: "Model library", group: "Models", status: "mirrors", variants: ["list", "empty"], render: (v) => <LibraryStory key={v} empty={v === "empty"} /> },
  { id: "downloads", title: "Download manager", group: "Models", status: "preview", chapter: "06 follow-up", variants: ["mixed", "empty"], render: (v) => <DownloadsStory key={v} empty={v === "empty"} /> },
  { id: "voice", title: "Voice mode", group: "Assistant", status: "preview", chapter: "09", variants: ["idle", "listening", "denied"], render: (v) => <VoiceStory key={v} variant={v} /> },
  { id: "screen", title: "Screen sharing", group: "Assistant", status: "preview", chapter: "10", variants: ["choose", "sharing"], render: (v) => <ScreenStory key={v} variant={v} /> },
  { id: "agent", title: "Agent activity", group: "Assistant", status: "preview", chapter: "13", variants: ["running", "stopped"], render: (v) => <AgentStory key={v} variant={v} /> },
  { id: "permission", title: "Permission dialog", group: "Assistant", status: "preview", chapter: "11", variants: ["medium", "high", "low"], render: (v) => <PermissionStory key={v} variant={v} /> },
  { id: "memory", title: "Memory management", group: "Assistant", status: "preview", chapter: "08", variants: ["list", "empty"], render: (v) => <MemoryStory key={v} empty={v === "empty"} /> },
  { id: "settings", title: "Settings", group: "System", status: "mirrors", variants: ["default"], render: () => <SettingsStory /> },
  { id: "shortcuts", title: "Keyboard shortcuts", group: "System", status: "preview", chapter: "03 follow-up", variants: ["default"], render: () => <KeyboardShortcuts shortcuts={[
    { id: "toggle", label: "Show or hide Sky", keys: ["Ctrl", "Shift", "Space"], scope: "Global" },
    { id: "hide", label: "Hide the window", keys: ["Esc"], scope: "Window" },
    { id: "send", label: "Send message", keys: ["Enter"], scope: "Chat" },
    { id: "nl", label: "New line", keys: ["Shift", "Enter"], scope: "Chat" },
  ]} /> },
  { id: "hardware", title: "Hardware monitor", group: "System", status: "preview", chapter: "14", variants: ["normal", "high", "no-gpu"], render: (v) => <HardwareMonitor data={{ cpuPercent: v === "high" ? 94 : 23, ramUsedGb: v === "high" ? 14.9 : 8.2, ramTotalGb: 16, gpu: v === "no-gpu" ? undefined : { name: "Sample GPU", vramUsedGb: v === "high" ? 7.0 : 3.1, vramTotalGb: 8 }, sky: { ramMb: 148, cpuPercent: 0.4 } }} /> },
  { id: "onboarding", title: "Onboarding", group: "System", status: "mirrors", variants: ["detected", "none"], render: (v) => <OnboardingStory key={v} variant={v} /> },
  { id: "updates", title: "Update manager", group: "System", status: "preview", chapter: "19", variants: ["idle", "available", "downloading", "ready", "error"], render: (v) => <UpdateStory key={v} variant={v} /> },
];

export { LONG_REPLY };
