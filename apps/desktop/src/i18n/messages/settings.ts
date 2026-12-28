/**
 * UI strings: settings (V6-2). Conventions in docs/design/I18N.md: German uses "du", whole sentences
 * per key, functions for counts and inserted values.
 *
 * Covers the settings panel frame, Settings › General (theme, language, shortcut, startup, long
 * chats, system prompt, default model, reset) and the shortcut recorder.
 */
export const en = {
  title: "Settings",
  back: "Back to chat",
  backTitle: "Back to chat (Esc)",
  sectionsLabel: "Settings sections",
  sections: {
    general: "General",
    providers: "Providers",
    models: "Models",
    resources: "Resources",
    usage: "Usage",
    voice: "Voice",
    memory: "Memory",
    tools: "Tools",
    permissions: "Permissions",
    updates: "Updates",
  },
  unavailable: (error: string | null) =>
    error ? `Settings are not available: ${error}` : "Settings are not available.",

  theme: "Theme",
  themes: { system: "System", light: "Light", dark: "Dark" },
  themeHint: "System follows the operating system and changes with it.",
  language: "Language",
  languageSystem: "System",
  languageHint: "System uses the language of the operating system if Sky has it, and English otherwise.",

  shortcut: "Global shortcut",
  shortcutHint:
    "Shows or hides Sky from any app. It needs Ctrl, Cmd, Alt or Super plus a letter, digit, function or arrow key.",
  windowAndStartup: "Window and startup",
  autostart: "Start Sky when I sign in",
  alwaysOnTop: "Keep Sky above other windows",
  longChats: "Long chats",
  autoCompress: "Summarise earlier messages when the context fills up",
  autoCompressHint:
    "Sky asks the same model to summarise the oldest messages before sending. The summary request is a normal chat request: with a cloud provider it goes there too. Off: the oldest messages are left out instead.",

  resetLabel: "Reset settings",
  resetConfirm:
    "Reset theme, shortcut, startup, window, system prompt and default model settings to their defaults? Providers, API keys and installed models are not changed.",
  cancel: "Cancel",
  reset: "Reset",
  resetToDefaults: "Reset to defaults",

  systemPrompt: "System prompt",
  systemPromptHelp:
    "Instructions Sky sends first with every request, to whichever provider you have selected (including cloud providers). Leave it empty to send none.",
  systemPromptNotSaved: (problem: string) => `${problem} It is not saved while this is the case.`,
  systemPromptCount: (length: number, max: number, dirty: boolean) =>
    `${length} / ${max} characters${dirty ? " · not saved" : ""}`,
  systemPromptTooLong: (length: number, max: number) =>
    `The system prompt is too long: ${length} of ${max} characters allowed.`,
  systemPromptControl: (codePoint: string) =>
    `The system prompt contains a control character (U+${codePoint}). Only line breaks and tabs are allowed.`,
  save: "Save",

  defaultModel: "Default chat model",
  defaultModelHint:
    "Sky starts with this model selected. Without one it picks a local provider and the model you used last.",
  defaultModelMissing: (modelId: string) =>
    `The saved default (${modelId}) belongs to a provider that no longer exists, so Sky ignores it.`,
  clearIt: "Clear it",
  provider: "Provider",
  automatic: "Automatic",
  local: "Local",
  cloudAndNetwork: "Cloud and network",
  model: "Model",
  notAvailable: (modelId: string) => `${modelId} (not available)`,
  loadingModels: "Loading models…",
  chooseModel: "Choose a model",
  loadModelsFrom: (provider: string) => `Load models from ${provider}`,
  retry: "Retry",
  noModels: "This provider lists no models.",
  defaultRemote: (provider: string, host: string | null) =>
    `With this default, Sky starts with ${provider} selected, and messages you send go to ${host ?? "the address you configured"}. You are choosing this explicitly.`,

  hotkey: {
    current: (shortcut: string) => `Current shortcut: ${shortcut}`,
    recordHint: (shortcut: string) =>
      `Press the new shortcut. Esc cancels. The current shortcut (${shortcut}) is global: pressing it while recording shows or hides Sky instead of recording it.`,
    finalKey: "Now press the final key.",
    saving: "Saving…",
    pressKeys: "Press keys…",
    change: "Change shortcut",
    unregistered: (shortcut: string) =>
      `The system did not accept the saved shortcut (${shortcut}); another app may use it. No global shortcut is active until you pick another one.`,
    differs: (active: string) =>
      `The shortcut in use right now is ${active}, not the saved one. Save a shortcut again or restart Sky to apply the saved one.`,
    failed: (error: string, previous: string) => `${error} The previous shortcut (${previous}) is still active.`,
    escapeCancels: "Escape cancels recording.",
    unsupportedKey: "That key is not supported. Use a letter, digit, function key, arrow, Space or Enter.",
    needsModifier: "Add Ctrl/Cmd, Alt or Super: a shortcut without one would trigger while you type.",
  },
};

export const de: typeof en = {
  title: "Einstellungen",
  back: "Zurück zum Chat",
  backTitle: "Zurück zum Chat (Esc)",
  sectionsLabel: "Bereiche der Einstellungen",
  sections: {
    general: "Allgemein",
    providers: "Anbieter",
    models: "Modelle",
    resources: "Ressourcen",
    usage: "Nutzung",
    voice: "Sprache",
    memory: "Gedächtnis",
    tools: "Werkzeuge",
    permissions: "Berechtigungen",
    updates: "Updates",
  },
  unavailable: (error: string | null) =>
    error ? `Die Einstellungen sind nicht verfügbar: ${error}` : "Die Einstellungen sind nicht verfügbar.",

  theme: "Erscheinungsbild",
  themes: { system: "System", light: "Hell", dark: "Dunkel" },
  themeHint: "System folgt dem Betriebssystem und wechselt mit ihm.",
  language: "Sprache",
  languageSystem: "System",
  languageHint: "System verwendet die Sprache des Betriebssystems, wenn Sky sie kennt, sonst Englisch.",

  shortcut: "Globales Tastenkürzel",
  shortcutHint:
    "Blendet Sky aus jeder App ein oder aus. Nötig sind Ctrl, Cmd, Alt oder Super plus ein Buchstabe, eine Ziffer, eine Funktions- oder Pfeiltaste.",
  windowAndStartup: "Fenster und Start",
  autostart: "Sky beim Anmelden starten",
  alwaysOnTop: "Sky über anderen Fenstern halten",
  longChats: "Lange Chats",
  autoCompress: "Frühere Nachrichten zusammenfassen, wenn der Kontext voll wird",
  autoCompressHint:
    "Sky bittet vor dem Senden dasselbe Modell, die ältesten Nachrichten zusammenzufassen. Die Zusammenfassung ist eine normale Chat-Anfrage: Bei einem Cloud-Anbieter geht sie also auch dorthin. Ausgeschaltet: Die ältesten Nachrichten werden stattdessen weggelassen.",

  resetLabel: "Einstellungen zurücksetzen",
  resetConfirm:
    "Erscheinungsbild, Tastenkürzel, Start, Fenster, System-Prompt und Standardmodell auf die Standardwerte zurücksetzen? Anbieter, API-Schlüssel und installierte Modelle bleiben unverändert.",
  cancel: "Abbrechen",
  reset: "Zurücksetzen",
  resetToDefaults: "Auf Standardwerte zurücksetzen",

  systemPrompt: "System-Prompt",
  systemPromptHelp:
    "Anweisungen, die Sky bei jeder Anfrage zuerst sendet, an den gerade gewählten Anbieter (auch an Cloud-Anbieter). Lass das Feld leer, um keine zu senden.",
  systemPromptNotSaved: (problem: string) => `${problem} Solange das so ist, wird er nicht gespeichert.`,
  systemPromptCount: (length: number, max: number, dirty: boolean) =>
    `${length.toLocaleString("de")} / ${max.toLocaleString("de")} Zeichen${dirty ? " · nicht gespeichert" : ""}`,
  systemPromptTooLong: (length: number, max: number) =>
    `Der System-Prompt ist zu lang: ${length.toLocaleString("de")} von ${max.toLocaleString("de")} erlaubten Zeichen.`,
  systemPromptControl: (codePoint: string) =>
    `Der System-Prompt enthält ein Steuerzeichen (U+${codePoint}). Erlaubt sind nur Zeilenumbrüche und Tabs.`,
  save: "Speichern",

  defaultModel: "Standardmodell für Chats",
  defaultModelHint:
    "Sky startet mit diesem Modell. Ohne Auswahl nimmt Sky einen lokalen Anbieter und das zuletzt benutzte Modell.",
  defaultModelMissing: (modelId: string) =>
    `Das gespeicherte Standardmodell (${modelId}) gehört zu einem Anbieter, den es nicht mehr gibt. Sky ignoriert es deshalb.`,
  clearIt: "Entfernen",
  provider: "Anbieter",
  automatic: "Automatisch",
  local: "Lokal",
  cloudAndNetwork: "Cloud und Netzwerk",
  model: "Modell",
  notAvailable: (modelId: string) => `${modelId} (nicht verfügbar)`,
  loadingModels: "Modelle werden geladen …",
  chooseModel: "Modell wählen",
  loadModelsFrom: (provider: string) => `Modelle von ${provider} laden`,
  retry: "Erneut versuchen",
  noModels: "Dieser Anbieter listet keine Modelle.",
  defaultRemote: (provider: string, host: string | null) =>
    `Mit dieser Einstellung startet Sky mit ${provider}, und deine Nachrichten gehen an ${host ?? "die eingetragene Adresse"}. Das wählst du hier ausdrücklich.`,

  hotkey: {
    current: (shortcut: string) => `Aktuelles Tastenkürzel: ${shortcut}`,
    recordHint: (shortcut: string) =>
      `Drück das neue Tastenkürzel. Esc bricht ab. Das aktuelle Tastenkürzel (${shortcut}) ist global: Drückst du es während der Aufnahme, blendet es Sky ein oder aus, statt aufgenommen zu werden.`,
    finalKey: "Drück jetzt die letzte Taste.",
    saving: "Wird gespeichert …",
    pressKeys: "Tasten drücken …",
    change: "Tastenkürzel ändern",
    unregistered: (shortcut: string) =>
      `Das System hat das gespeicherte Tastenkürzel (${shortcut}) nicht angenommen; vielleicht nutzt es eine andere App. Bis du ein anderes wählst, ist kein globales Tastenkürzel aktiv.`,
    differs: (active: string) =>
      `Gerade ist ${active} aktiv, nicht das gespeicherte Tastenkürzel. Speichere erneut ein Tastenkürzel oder starte Sky neu, um das gespeicherte zu verwenden.`,
    failed: (error: string, previous: string) => `${error} Das bisherige Tastenkürzel (${previous}) bleibt aktiv.`,
    escapeCancels: "Esc bricht die Aufnahme ab.",
    unsupportedKey:
      "Diese Taste wird nicht unterstützt. Nimm einen Buchstaben, eine Ziffer, eine Funktionstaste, eine Pfeiltaste, Space oder Enter.",
    needsModifier:
      "Nimm Ctrl/Cmd, Alt oder Super dazu: Ein Tastenkürzel ohne diese Tasten würde beim Tippen auslösen.",
  },
};
