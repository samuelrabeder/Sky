// View models for the isolated screens. They are deliberately independent of the IPC types in
// lib/types.ts: the screens are presentational, and an adapter maps real data onto them when a
// screen is wired into the app.

export interface ChatMessageVM {
  id: string;
  role: "user" | "assistant";
  content: string;
  status?: "done" | "streaming" | "stopped" | "error";
  error?: string;
  /** Provider name when the message went to a remote service. */
  remote?: string;
  tokensPerSecond?: number;
}

export interface ProviderVM {
  id: string;
  name: string;
  kind: "local" | "remote";
  endpoint: string;
  status: "available" | "unavailable" | "checking";
  hasKey?: boolean;
}

export interface ModelVM {
  id: string;
  name: string;
  providerId: string;
  size?: string;
  params?: string;
  context?: string;
  /** What the server reported; absent means "not reported", never "no". */
  vision?: boolean;
  reasoning?: boolean;
  tools?: boolean;
  installed: boolean;
}

export interface ConversationVM {
  id: string;
  title: string;
  updated: string;
  preview: string;
  pinned?: boolean;
  model: string;
}

export interface DownloadVM {
  id: string;
  model: string;
  /** 0..1, null = size unknown */
  progress: number | null;
  state: "downloading" | "paused" | "queued" | "failed" | "done";
  speed?: string;
  eta?: string;
  error?: string;
}
