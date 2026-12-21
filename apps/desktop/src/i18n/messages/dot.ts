/**
 * UI strings: the Sky Dot (V6-3). Conventions in docs/design/I18N.md. `state` names what the Dot
 * shows, for its accessible name and the status line mirrored in the chat window.
 */
export const en = {
  label: (state: string) => `Sky: ${state}. Click to open the chat.`,
  status: (state: string) => `Sky is ${state}`,
  state: {
    idle: "ready",
    armed: "ready to listen",
    listening: "listening",
    typing: "reading along",
    thinking: "thinking",
    working: "working",
    writing: "writing",
    speaking: "speaking",
    paused: "paused",
    error: "showing an error",
  },
};

export const de: typeof en = {
  label: (state) => `Sky: ${state}. Klicken öffnet den Chat.`,
  status: (state) => `Sky: ${state}`,
  state: {
    idle: "bereit",
    armed: "bereit zum Zuhören",
    listening: "hört zu",
    typing: "liest mit",
    thinking: "denkt nach",
    working: "arbeitet",
    writing: "schreibt",
    speaking: "spricht",
    paused: "pausiert",
    error: "Fehler",
  },
};
