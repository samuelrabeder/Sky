import type { ChatMessageVM, ConversationVM, DownloadVM, ModelVM, ProviderVM } from "../screens/types";

// Fixture data for the UI lab and the tests. Everything here is invented; none of it comes from
// a provider.

export const providers: ProviderVM[] = [
  { id: "ollama", name: "Ollama", kind: "local", endpoint: "http://127.0.0.1:11434", status: "available" },
  { id: "lmstudio", name: "LM Studio", kind: "local", endpoint: "http://127.0.0.1:1234/v1", status: "unavailable" },
  { id: "openai", name: "OpenAI", kind: "remote", endpoint: "https://api.openai.com/v1", status: "available", hasKey: true },
  { id: "mistral", name: "Mistral", kind: "remote", endpoint: "https://api.mistral.ai/v1", status: "checking", hasKey: false },
];

export const models: ModelVM[] = [
  { id: "llama-small", name: "llama-small", providerId: "ollama", size: "2.0 GB", params: "3B", context: "128K", tools: true, installed: true },
  { id: "vision-7b", name: "vision-7b", providerId: "ollama", size: "4.7 GB", params: "7B", context: "32K", vision: true, installed: true },
  { id: "reasoner-14b", name: "reasoner-14b", providerId: "ollama", size: "9.0 GB", params: "14B", context: "64K", reasoning: true, installed: true },
  { id: "tiny-1b", name: "tiny-1b", providerId: "ollama", size: "0.8 GB", params: "1B", context: "8K", installed: false },
  { id: "big-70b", name: "big-70b", providerId: "ollama", size: "40 GB", params: "70B", context: "128K", reasoning: true, tools: true, installed: false },
  { id: "gpt-sample", name: "gpt-sample", providerId: "openai", context: "128K", vision: true, installed: true },
];

export const LONG_REPLY = `Here is a longer answer with **formatting**.

1. First point, with \`inline code\`.
2. Second point.

| Name | Value |
|---|---:|
| alpha | 1 |
| beta | 22 |

\`\`\`ts
export function add(a: number, b: number): number {
  return a + b;
}
\`\`\`
`;

export const LONG_LINE = "x".repeat(400);

export const HUGE_CODE = `\`\`\`text\n${Array.from({ length: 200 }, (_, i) => `line ${String(i + 1)}: ${"abcdefghij".repeat(12)}`).join("\n")}\n\`\`\``;

export const conversation: ChatMessageVM[] = [
  { id: "1", role: "user", content: "How do I add two numbers in TypeScript?" },
  { id: "2", role: "assistant", content: LONG_REPLY, status: "done", tokensPerSecond: 42.3 },
];

export const conversations: ConversationVM[] = [
  { id: "c1", title: "Adding numbers in TypeScript", updated: "Today", preview: "How do I add two numbers", model: "llama-small", pinned: true },
  { id: "c2", title: "Plan for the weekend trip", updated: "Yesterday", preview: "Suggest a route that avoids", model: "llama-small" },
  { id: "c3", title: "Explain the borrow checker", updated: "Mon", preview: "Why does this not compile", model: "reasoner-14b" },
  { id: "c4", title: "A very long conversation title that must be truncated instead of wrapping into the preview line below it", updated: "Last week", preview: "Short preview", model: "vision-7b" },
];

export const downloads: DownloadVM[] = [
  { id: "d1", model: "big-70b", progress: 0.42, state: "downloading", speed: "38 MB/s", eta: "9 min left" },
  { id: "d2", model: "tiny-1b", progress: 0.1, state: "paused" },
  { id: "d3", model: "vision-7b", progress: null, state: "queued" },
  { id: "d4", model: "llama-small", progress: 0.77, state: "failed", error: "The connection was interrupted. Check your network and retry." },
  { id: "d5", model: "reasoner-14b", progress: 1, state: "done" },
];

export const reply = "This is a fixture reply used by the lab to show streaming, the Stop button and the final state. ".repeat(3);
