/**
 * UI strings: titleBar (V6-2). Conventions in docs/design/I18N.md: German uses "du", whole sentences
 * per key, functions for counts and inserted values.
 */
export const en = {
  chats: "Chats",
  chatsReplying: "Chats (a chat is replying)",
  closeChats: "Close chats (Esc)",
  settings: "Settings",
  closeSettings: "Close settings (Esc)",
  newChat: "New chat",
  hide: "Hide (Esc)",
  /** Stands in for the provider's name while none is selected. */
  provider: "provider",
  checking: (provider: string) => `Checking ${provider}…`,
  /** The provider and model picker in the title bar. */
  picker: {
    trigger: (label: string, remote: boolean) => `Provider and model: ${label}${remote ? ", remote provider" : ""}`,
    noModels: "no models",
    chooseModel: "choose a model",
    chooseAModel: "Choose a model",
    dialog: "Choose provider and model",
    provider: "Provider",
    noProviders: "No providers found.",
    local: "Local",
    remote: "Remote",
    switchTo: (provider: string) => `Switch to ${provider}`,
    switching: (provider: string) => `Switching to ${provider} starts a new chat. Earlier messages stay on this device.`,
    cancel: "Cancel",
    switch: "Switch",
    model: "Model",
    /** Marks a provider reached over plain HTTP. */
    http: "HTTP",
    loadingModels: "Loading models…",
    unavailable: (reason: string) => `Provider unavailable: ${reason}`,
    noModelsListed: "This provider lists no models.",
  },
};

export const de: typeof en = {
  chats: "Chats",
  chatsReplying: "Chats (ein Chat antwortet)",
  closeChats: "Chats schließen (Esc)",
  settings: "Einstellungen",
  closeSettings: "Einstellungen schließen (Esc)",
  newChat: "Neuer Chat",
  hide: "Ausblenden (Esc)",
  provider: "Anbieter",
  checking: (provider) => `${provider} wird geprüft …`,
  picker: {
    trigger: (label, remote) => `Anbieter und Modell: ${label}${remote ? ", entfernter Anbieter" : ""}`,
    noModels: "keine Modelle",
    chooseModel: "Modell wählen",
    chooseAModel: "Modell wählen",
    dialog: "Anbieter und Modell wählen",
    provider: "Anbieter",
    noProviders: "Keine Anbieter gefunden.",
    local: "Lokal",
    remote: "Entfernt",
    switchTo: (provider) => `Zu ${provider} wechseln`,
    switching: (provider) =>
      `Der Wechsel zu ${provider} startet einen neuen Chat. Frühere Nachrichten bleiben auf diesem Gerät.`,
    cancel: "Abbrechen",
    switch: "Wechseln",
    model: "Modell",
    http: "HTTP",
    loadingModels: "Modelle werden geladen …",
    unavailable: (reason) => `Anbieter nicht verfügbar: ${reason}`,
    noModelsListed: "Dieser Anbieter listet keine Modelle.",
  },
};
