/**
 * UI strings: chat (V6-2). Conventions in docs/design/I18N.md: German uses "du", whole sentences
 * per key, functions for counts and inserted values.
 *
 * Functions that take a `ReactNode` return the sentence as parts, so a value can be shown as code
 * or as a key without splitting the sentence into separately translated fragments.
 */
import type { ReactNode } from "react";

export const en = {
  /** Texts of the app shell (App.tsx). */
  app: {
    notInShell: "Sky must run inside its desktop shell (npm run tauri dev).",
    providerMoved: (name: string | null, host: string | null) =>
      `${name ?? "The provider"} now sends messages to ${host ?? "another address"}, so a new chat was started.`,
    defaultModelUnavailable:
      "Your default chat model is not available, so Sky started with a local provider. It never switches to a cloud provider by itself.",
    sentWithoutSummary: "The conversation was sent without a summary.",
    summaryEmpty: "The model returned no summary of the earlier messages.",
    summaryTooBig: "The summary did not make the request small enough.",
    summaryFailed: (error: string) => `Earlier messages could not be summarised (${error}).`,
    imageWarning: (host: string) => `Images are sent to ${host} as they are (they are not redacted).`,
    settingsLoadFailed: (error: string) => `Settings could not be loaded (defaults are used): ${error}`,
    noModelsListed: "No models are listed by this provider.",
    temporaryNotSaved: "Temporary — not saved",
    openingChat: "Opening chat…",
    openFailed: (error: string) => `This chat could not be opened: ${error}`,
    imagesLoading: "The images of earlier messages are still loading. Try again in a moment.",
    imagesLoadFailed: (error: string) => `The images of earlier messages could not be loaded: ${error}`,
    imagesMismatch: "the stored images do not match the message",
    tryAgain: "Try again",
    startNewChat: "Start a new chat",
    placeholder: "Message Sky…",
    placeholderTemporary: "Message Sky… (temporary chat)",
    placeholderRemote: (provider: string) => `Message Sky… (sent to ${provider})`,
    waitingForModel: "Waiting for a model…",
    /** V6-8: a remote provider did not answer a status check with its saved key. */
    switchRefused: (name: string, reason: string) =>
      `Sky stays with the current provider: ${name} is not available (${reason}).`,
    noAnswer: "no answer",
  },
  /** "Press <key> anywhere to show or hide Sky." (empty state and welcome). */
  pressShortcut: (key: ReactNode): ReactNode[] => ["Press ", key, " anywhere to show or hide Sky."],
  composer: {
    attachWhenReady: "Files can be attached once a model is ready.",
    dropFiles: "Drop files to attach them",
    editing: "Editing last message",
    editingHint: "Editing last message. Sending it replaces that message and the reply after it. Esc cancels.",
    cancel: "Cancel",
    paused: "Paused — the model is still writing. The text appears when you resume.",
    dismiss: "Dismiss",
    attachments: "Attachments",
    removeImage: (name: string) => `Remove image ${name}`,
    removeFile: (name: string) => `Remove file ${name}`,
    remove: "Remove",
    message: "Message",
    attachFiles: "Attach files",
    pause: "Pause showing the reply",
    stop: "Stop",
    send: "Send (Enter)",
    noVision: (images: number) =>
      `This model does not accept images. Remove the ${images === 1 ? "image" : "images"} or choose another model.`,
    maybeNoVision: "This model may not accept images.",
    needsText: (images: number, max: number) =>
      `Add a message to send with the ${images === 1 ? "image" : "images"} (at most ${max} per message).`,
  },
  /** Reasons a file is refused, and request size limits (lib/attachments, lib/readFiles). */
  attachments: {
    bytes: (n: number) => (n === 1 ? "1 byte" : `${n} bytes`),
    imageType: (name: string) => `${name}: only PNG, JPEG, WebP and GIF images can be attached.`,
    imageTooBig: (name: string, size: string, limit: string) => `${name}: the image is ${size}; the limit is ${limit}.`,
    empty: (name: string) => `${name}: the file is empty.`,
    unsupportedType: (name: string) =>
      `${name}: this file type cannot be attached. Use a text file or a PNG, JPEG, WebP or GIF image.`,
    textTooBig: (name: string, size: string, limit: string) =>
      `${name}: the file is ${size}; the limit for text files is ${limit}.`,
    largerThan: (name: string, limit: string) => `${name}: the file is larger than ${limit}.`,
    binary: (name: string) => `${name}: this looks like a binary file, not text.`,
    notUtf8: (name: string) => `${name}: the file is not valid UTF-8 text.`,
    tooManyImages: (name: string, max: number) => `${name}: a message can have at most ${max} images.`,
    tooManyFiles: (name: string, max: number) => `${name}: a message can have at most ${max} text files.`,
    mergedTooManyImages: (max: number) =>
      `A message can have at most ${max} images. Earlier unanswered messages were merged into this one; remove some images.`,
    imagesTooLarge:
      "The images in this conversation are too large to send in one request. Start a new chat or remove images by editing the message.",
    pixelsTooBig: (name: string, width: number, height: number, max: number) =>
      `${name}: the image is ${width} × ${height} pixels; the limit is ${max} pixels per side.`,
    requestTooLarge: (limit: string) =>
      `This request is too large to send: its text is over ${limit}. Shorten the message or remove attached files.`,
    unreadable: (name: string) => `${name}: the file could not be read.`,
    notImage: (name: string) => `${name}: the content is not a PNG, JPEG, WebP or GIF image.`,
    imageTooLarge: (name: string) => `${name}: the image is too large.`,
  },
  meter: {
    label: "Context window use",
    valueText: (label: string, percent: number) =>
      `Context ${label} tokens, about ${percent} percent of the window (estimate)`,
    title: "Estimated tokens of the next request / context window of the model",
    shown: (label: string) => `Context ${label}`,
    almostFull: "Almost full",
    fillingUp: "Filling up",
  },
  usage: {
    prompt: (n: number) => `${n} prompt`,
    completion: (n: number) => `${n} completion`,
  },
  copy: {
    copy: "Copy",
    copied: "Copied",
    failed: "Copy failed",
    /** Accessible name after copying: "Copied: reply". */
    named: (state: string, what: string) => `${state}: ${what}`,
    copiedStatus: "Copied to the clipboard.",
    failedStatus: (reason: string) => `Copy failed. ${reason}`,
    unavailable: "The clipboard is not available in this window.",
    refused: "The clipboard refused the text.",
  },
  code: {
    code: "code",
    region: (language: string | null) => `${language ?? "code"} code`,
    copy: (language: string | null) => (language ? `Copy ${language} code` : "Copy code"),
    copyWhat: (language: string | null) => (language ? `${language} code` : "code"),
    save: "Save",
    saveAs: (language: string | null) => (language ? `Save ${language} code as a file` : "Save code as a file"),
    savedTo: (path: string) => `Saved to ${path}`,
    table: "Table",
    done: "Done",
    notDone: "Not done",
    image: (alt: string | null, url: string | null) =>
      `[image${alt ? `: ${alt}` : ""}${url ? ` (${url})` : ""}, not loaded]`,
  },
  messages: {
    conversation: "Conversation",
    responseComplete: "Response complete.",
    responseStopped: "Response stopped.",
    responseInterrupted: "Response interrupted.",
    waitForReply: "Wait for the reply to finish",
    messageVersions: "Message versions",
    replyVersions: "Reply versions",
    previousMessageVersion: "Previous version of this message",
    previousReplyVersion: "Previous version of this reply",
    nextMessageVersion: "Next version of this message",
    nextReplyVersion: "Next version of this reply",
    previousVersion: "Previous version",
    nextVersion: "Next version",
    /** Screen-reader text around "2/3": "Version 2 of 3". */
    versionPrefix: "Version ",
    versionOf: " of ",
    summarised: "Earlier messages were summarised",
    summaryRegion: "Summary of earlier messages",
    summaryNote: "The messages above stay here. For the next requests the model gets this summary instead of them.",
    yourMessage: "Your message",
    beingEdited: "Being edited",
    editLast: "Edit last message",
    edit: "Edit",
    skyReply: "Sky's reply",
    sentTo: (provider: string) => `Sent to ${provider}`,
    reasoning: "Reasoning",
    reasoningText: "Reasoning text",
    summarising: "Summarising earlier messages…",
    thinking: "Thinking…",
    stopped: "Stopped",
    interrupted: "Interrupted — Sky closed before this reply finished",
    copyReply: "Copy reply",
    copyReplyWhat: "reply",
    regenerateReply: "Regenerate reply",
    regenerate: "Regenerate",
  },
  empty: {
    askAnything: "Ask anything",
    somethingWrong: "Something went wrong",
    noProvider: "No provider selected — open Settings",
    noProviderBody: "Sky does not choose a cloud or network provider for you. Add or pick one in Settings.",
    connecting: "Connecting…",
    theProvider: "The provider",
    ollamaNotRunning: "Ollama is not running",
    notAvailable: (name: string) => `${name} is not available`,
    ollamaUnreachable: (endpoint: ReactNode): ReactNode[] => [
      "Sky could not reach Ollama at ",
      endpoint,
      ". Start Ollama, then retry.",
    ],
    cannotUse: (name: string, endpoint: ReactNode): ReactNode[] =>
      endpoint === null
        ? [`Sky could not use ${name}. Check the server or key in Settings, then retry. Sky will not switch to another provider.`]
        : [
            `Sky could not use ${name} at `,
            endpoint,
            ". Check the server or key in Settings, then retry. Sky will not switch to another provider.",
          ],
    noModels: "No models available",
    installModel: (command: ReactNode): ReactNode[] => ["Install one with ", command, ", then retry."],
    listsNoModels: (name: string | null) => `${name ?? "This provider"} lists no models. Load one in the server, then retry.`,
    noShortcut: "Global shortcut unavailable — use the tray icon to show or hide Sky.",
    openSettings: "Open Settings",
    retry: "Retry",
  },
  welcome: {
    title: "Welcome to Sky",
    intro:
      "Sky chats with models running on this computer. Nothing is sent anywhere unless you add a cloud provider and choose it yourself.",
    ollamaMissing: "Ollama is not set up yet. Install Ollama from ollama.com, then press “Detect local servers”.",
    checkingOllama: "Checking for Ollama…",
    ollamaRunning: (version: string | null) => `Ollama is running${version ? ` (version ${version})` : ""}.`,
    ollamaNotFound: (endpoint: ReactNode): ReactNode[] => [
      "Ollama was not found at ",
      endpoint,
      ". Install Ollama from ollama.com and start it, then press “Detect local servers”.",
    ],
    noneFound: "No new local servers found on their default ports.",
    found: "Found local servers:",
    addAt: (name: string, url: string) => `Add ${name} at ${url}`,
    adding: "Adding…",
    add: "Add",
    detecting: "Detecting…",
    detect: "Detect local servers",
    getModel: "Get a model",
    openSettings: "Open settings",
    done: "Done",
  },
  unavailable: {
    named: (provider: string) => `${provider} is unavailable`,
    model: "Model unavailable",
    noSwitch: "Sky does not switch to another provider on its own.",
    retry: "Retry",
  },
  held: {
    continueWith: (provider: string) => `Continue with ${provider}`,
    startNewChat: "Start new chat",
  },
  badges: {
    capabilities: "Capabilities",
    cloud: "Cloud",
    network: "Network",
  },
  /** Notes above the composer and on replies (lib/notices). */
  notices: {
    kinds: {
      privateKey: "private key",
      apiKey: "API key",
      cardNumber: "card number",
      password: "password",
    },
    /** `kinds` is the list of what was removed, or "" when unknown. */
    redacted: (count: number, kinds: string) =>
      `${count === 1 ? "1 value was" : `${count} values were`} removed before sending${kinds ? ` (${kinds})` : ""}`,
    memoryUsed: (count: number) => `${count === 1 ? "1 memory was" : `${count} memories were`} used`,
    contextDropped: (n: number) =>
      n === 1 ? "1 earlier message was not sent (context estimate)" : `${n} earlier messages were not sent (context estimate)`,
    tooLong: (overBy: number, budget: number) =>
      `This message is too long for the model's context window: about ${overBy} tokens over the estimated limit of ${budget}. Shorten the message or the system prompt (estimate, not exact).`,
    imagesOmitted: (n: number) =>
      n === 1
        ? "1 image from earlier messages was not sent: this model has no vision"
        : `${n} images from earlier messages were not sent: this model has no vision`,
    /** `reason` comes from the chat store (Rust) without its final full stop; "" when there is none. */
    unsaved: (reason: string) =>
      `${reason === "" ? "This chat could not be saved" : reason}. This chat is kept in memory only until Sky closes.`,
    providerGone: (target: string) =>
      `This chat was held with a provider that no longer exists. Start a new chat to send messages to ${target}.`,
    providerConflict: (held: string, target: string, heldName: string) =>
      `This chat was held with ${held}. Its messages are not sent to ${target} without your approval: continue with ${heldName}, or start a new chat.`,
    held: (held: string) => `This chat was held with ${held}. Continue there?`,
    heldSendsTo: (held: string, name: string, host: string) =>
      `This chat was held with ${held}. ${name} sends to ${host}. Continue there?`,
    heldNowSendsTo: (held: string, name: string, host: string) =>
      `This chat was held with ${held}. ${name} now sends to ${host}. Continue there?`,
  },
};

export const de: typeof en = {
  app: {
    notInShell: "Sky muss in seiner Desktop-Shell laufen (npm run tauri dev).",
    providerMoved: (name, host) =>
      `${name ?? "Der Anbieter"} sendet Nachrichten jetzt an ${host ?? "eine andere Adresse"}, deshalb wurde ein neuer Chat gestartet.`,
    defaultModelUnavailable:
      "Dein Standard-Chatmodell ist nicht verfügbar, deshalb hat Sky mit einem lokalen Anbieter gestartet. Sky wechselt nie von selbst zu einem Cloud-Anbieter.",
    sentWithoutSummary: "Die Unterhaltung wurde ohne Zusammenfassung gesendet.",
    summaryEmpty: "Das Modell hat keine Zusammenfassung der früheren Nachrichten geliefert.",
    summaryTooBig: "Auch mit der Zusammenfassung war die Anfrage nicht klein genug.",
    summaryFailed: (error) => `Frühere Nachrichten konnten nicht zusammengefasst werden (${error}).`,
    imageWarning: (host) => `Bilder werden unverändert an ${host} gesendet (sie werden nicht geschwärzt).`,
    settingsLoadFailed: (error) => `Die Einstellungen konnten nicht geladen werden (es gelten die Standardwerte): ${error}`,
    noModelsListed: "Dieser Anbieter listet keine Modelle.",
    temporaryNotSaved: "Temporär – nicht gespeichert",
    openingChat: "Chat wird geöffnet …",
    openFailed: (error) => `Dieser Chat konnte nicht geöffnet werden: ${error}`,
    imagesLoading: "Die Bilder früherer Nachrichten werden noch geladen. Versuch es gleich noch einmal.",
    imagesLoadFailed: (error) => `Die Bilder früherer Nachrichten konnten nicht geladen werden: ${error}`,
    imagesMismatch: "die gespeicherten Bilder passen nicht zur Nachricht",
    tryAgain: "Erneut versuchen",
    startNewChat: "Neuen Chat starten",
    placeholder: "Nachricht an Sky …",
    placeholderTemporary: "Nachricht an Sky … (temporärer Chat)",
    placeholderRemote: (provider) => `Nachricht an Sky … (wird an ${provider} gesendet)`,
    waitingForModel: "Warte auf ein Modell …",
    switchRefused: (name, reason) => `Sky bleibt beim aktuellen Anbieter: ${name} ist nicht verfügbar (${reason}).`,
    noAnswer: "keine Antwort",
  },
  pressShortcut: (key) => ["Drücke ", key, " an beliebiger Stelle, um Sky ein- oder auszublenden."],
  composer: {
    attachWhenReady: "Dateien kannst du anhängen, sobald ein Modell bereit ist.",
    dropFiles: "Dateien hier ablegen, um sie anzuhängen",
    editing: "Letzte Nachricht bearbeiten",
    editingHint:
      "Du bearbeitest die letzte Nachricht. Beim Senden ersetzt sie diese Nachricht und die Antwort darauf. Esc bricht ab.",
    cancel: "Abbrechen",
    paused: "Pausiert – das Modell schreibt weiter. Der Text erscheint, wenn du fortsetzt.",
    dismiss: "Schließen",
    attachments: "Anhänge",
    removeImage: (name) => `Bild ${name} entfernen`,
    removeFile: (name) => `Datei ${name} entfernen`,
    remove: "Entfernen",
    message: "Nachricht",
    attachFiles: "Dateien anhängen",
    pause: "Anzeige der Antwort pausieren",
    stop: "Stoppen",
    send: "Senden (Enter)",
    noVision: (images) =>
      `Dieses Modell akzeptiert keine Bilder. Entferne ${images === 1 ? "das Bild" : "die Bilder"} oder wähle ein anderes Modell.`,
    maybeNoVision: "Dieses Modell akzeptiert möglicherweise keine Bilder.",
    needsText: (images, max) =>
      `Schreib eine Nachricht, die mit ${images === 1 ? "dem Bild" : "den Bildern"} gesendet wird (höchstens ${max} pro Nachricht).`,
  },
  attachments: {
    bytes: (n) => `${n} Byte`,
    imageType: (name) => `${name}: Nur PNG-, JPEG-, WebP- und GIF-Bilder können angehängt werden.`,
    imageTooBig: (name, size, limit) => `${name}: Das Bild ist ${size} groß; die Grenze liegt bei ${limit}.`,
    empty: (name) => `${name}: Die Datei ist leer.`,
    unsupportedType: (name) =>
      `${name}: Dieser Dateityp kann nicht angehängt werden. Verwende eine Textdatei oder ein PNG-, JPEG-, WebP- oder GIF-Bild.`,
    textTooBig: (name, size, limit) => `${name}: Die Datei ist ${size} groß; die Grenze für Textdateien liegt bei ${limit}.`,
    largerThan: (name, limit) => `${name}: Die Datei ist größer als ${limit}.`,
    binary: (name) => `${name}: Das sieht nach einer Binärdatei aus, nicht nach Text.`,
    notUtf8: (name) => `${name}: Die Datei ist kein gültiger UTF-8-Text.`,
    tooManyImages: (name, max) => `${name}: Eine Nachricht kann höchstens ${max} Bilder enthalten.`,
    tooManyFiles: (name, max) => `${name}: Eine Nachricht kann höchstens ${max} Textdateien enthalten.`,
    mergedTooManyImages: (max) =>
      `Eine Nachricht kann höchstens ${max} Bilder enthalten. Frühere unbeantwortete Nachrichten wurden mit dieser zusammengeführt; entferne einige Bilder.`,
    imagesTooLarge:
      "Die Bilder in dieser Unterhaltung sind zu groß für eine Anfrage. Starte einen neuen Chat oder entferne Bilder, indem du die Nachricht bearbeitest.",
    pixelsTooBig: (name, width, height, max) =>
      `${name}: Das Bild hat ${width} × ${height} Pixel; die Grenze liegt bei ${max} Pixeln pro Seite.`,
    requestTooLarge: (limit) =>
      `Diese Anfrage ist zu groß zum Senden: Ihr Text ist größer als ${limit}. Kürze die Nachricht oder entferne angehängte Dateien.`,
    unreadable: (name) => `${name}: Die Datei konnte nicht gelesen werden.`,
    notImage: (name) => `${name}: Der Inhalt ist kein PNG-, JPEG-, WebP- oder GIF-Bild.`,
    imageTooLarge: (name) => `${name}: Das Bild ist zu groß.`,
  },
  meter: {
    label: "Nutzung des Kontextfensters",
    valueText: (label, percent) => `Kontext ${label} Tokens, etwa ${percent} Prozent des Fensters (Schätzung)`,
    title: "Geschätzte Tokens der nächsten Anfrage / Kontextfenster des Modells",
    shown: (label) => `Kontext ${label}`,
    almostFull: "Fast voll",
    fillingUp: "Füllt sich",
  },
  usage: {
    prompt: (n) => `${n} Prompt`,
    completion: (n) => `${n} Antwort`,
  },
  copy: {
    copy: "Kopieren",
    copied: "Kopiert",
    failed: "Kopieren fehlgeschlagen",
    named: (state, what) => `${state}: ${what}`,
    copiedStatus: "In die Zwischenablage kopiert.",
    failedStatus: (reason) => `Kopieren fehlgeschlagen. ${reason}`,
    unavailable: "Die Zwischenablage ist in diesem Fenster nicht verfügbar.",
    refused: "Die Zwischenablage hat den Text abgelehnt.",
  },
  code: {
    code: "Code",
    region: (language) => (language ? `${language}-Code` : "Code"),
    copy: (language) => (language ? `${language}-Code kopieren` : "Code kopieren"),
    copyWhat: (language) => (language ? `${language}-Code` : "Code"),
    save: "Speichern",
    saveAs: (language) => (language ? `${language}-Code als Datei speichern` : "Code als Datei speichern"),
    savedTo: (path) => `Gespeichert unter ${path}`,
    table: "Tabelle",
    done: "Erledigt",
    notDone: "Nicht erledigt",
    image: (alt, url) => `[Bild${alt ? `: ${alt}` : ""}${url ? ` (${url})` : ""}, nicht geladen]`,
  },
  messages: {
    conversation: "Unterhaltung",
    responseComplete: "Antwort vollständig.",
    responseStopped: "Antwort gestoppt.",
    responseInterrupted: "Antwort unterbrochen.",
    waitForReply: "Warte, bis die Antwort fertig ist",
    messageVersions: "Versionen der Nachricht",
    replyVersions: "Versionen der Antwort",
    previousMessageVersion: "Vorherige Version dieser Nachricht",
    previousReplyVersion: "Vorherige Version dieser Antwort",
    nextMessageVersion: "Nächste Version dieser Nachricht",
    nextReplyVersion: "Nächste Version dieser Antwort",
    previousVersion: "Vorherige Version",
    nextVersion: "Nächste Version",
    versionPrefix: "Version ",
    versionOf: " von ",
    summarised: "Frühere Nachrichten wurden zusammengefasst",
    summaryRegion: "Zusammenfassung früherer Nachrichten",
    summaryNote:
      "Die Nachrichten oben bleiben hier. Für die nächsten Anfragen bekommt das Modell statt ihrer diese Zusammenfassung.",
    yourMessage: "Deine Nachricht",
    beingEdited: "Wird bearbeitet",
    editLast: "Letzte Nachricht bearbeiten",
    edit: "Bearbeiten",
    skyReply: "Antwort von Sky",
    sentTo: (provider) => `An ${provider} gesendet`,
    reasoning: "Gedankengang",
    reasoningText: "Text des Gedankengangs",
    summarising: "Frühere Nachrichten werden zusammengefasst …",
    thinking: "Denkt nach …",
    stopped: "Gestoppt",
    interrupted: "Unterbrochen – Sky wurde beendet, bevor diese Antwort fertig war",
    copyReply: "Antwort kopieren",
    copyReplyWhat: "Antwort",
    regenerateReply: "Antwort neu generieren",
    regenerate: "Neu generieren",
  },
  empty: {
    askAnything: "Frag, was du willst",
    somethingWrong: "Etwas ist schiefgelaufen",
    noProvider: "Kein Anbieter ausgewählt – öffne die Einstellungen",
    noProviderBody:
      "Sky wählt keinen Cloud- oder Netzwerk-Anbieter für dich aus. Füge in den Einstellungen einen hinzu oder wähle einen aus.",
    connecting: "Verbinde …",
    theProvider: "Der Anbieter",
    ollamaNotRunning: "Ollama läuft nicht",
    notAvailable: (name) => `${name} ist nicht verfügbar`,
    ollamaUnreachable: (endpoint) => [
      "Sky konnte Ollama unter ",
      endpoint,
      " nicht erreichen. Starte Ollama und versuche es dann erneut.",
    ],
    cannotUse: (name, endpoint) =>
      endpoint === null
        ? [
            `Sky konnte ${name} nicht verwenden. Prüfe den Server oder Schlüssel in den Einstellungen und versuche es dann erneut. Sky wechselt nicht zu einem anderen Anbieter.`,
          ]
        : [
            `Sky konnte ${name} unter `,
            endpoint,
            " nicht verwenden. Prüfe den Server oder Schlüssel in den Einstellungen und versuche es dann erneut. Sky wechselt nicht zu einem anderen Anbieter.",
          ],
    noModels: "Keine Modelle verfügbar",
    installModel: (command) => ["Installiere eines mit ", command, " und versuche es dann erneut."],
    listsNoModels: (name) =>
      `${name ?? "Dieser Anbieter"} listet keine Modelle. Lade eines im Server und versuche es dann erneut.`,
    noShortcut: "Globales Tastenkürzel nicht verfügbar – blende Sky über das Tray-Symbol ein oder aus.",
    openSettings: "Einstellungen öffnen",
    retry: "Erneut versuchen",
  },
  welcome: {
    title: "Willkommen bei Sky",
    intro:
      "Sky chattet mit Modellen, die auf diesem Computer laufen. Nichts wird irgendwohin gesendet, außer du fügst einen Cloud-Anbieter hinzu und wählst ihn selbst aus.",
    ollamaMissing:
      "Ollama ist noch nicht eingerichtet. Installiere Ollama von ollama.com und drücke dann „Lokale Server suchen“.",
    checkingOllama: "Suche nach Ollama …",
    ollamaRunning: (version) => `Ollama läuft${version ? ` (Version ${version})` : ""}.`,
    ollamaNotFound: (endpoint) => [
      "Ollama wurde unter ",
      endpoint,
      " nicht gefunden. Installiere Ollama von ollama.com, starte es und drücke dann „Lokale Server suchen“.",
    ],
    noneFound: "Keine neuen lokalen Server auf ihren Standardports gefunden.",
    found: "Gefundene lokale Server:",
    addAt: (name, url) => `${name} unter ${url} hinzufügen`,
    adding: "Wird hinzugefügt …",
    add: "Hinzufügen",
    detecting: "Suche läuft …",
    detect: "Lokale Server suchen",
    getModel: "Modell holen",
    openSettings: "Einstellungen öffnen",
    done: "Fertig",
  },
  unavailable: {
    named: (provider) => `${provider} ist nicht verfügbar`,
    model: "Modell nicht verfügbar",
    noSwitch: "Sky wechselt nicht von selbst zu einem anderen Anbieter.",
    retry: "Erneut versuchen",
  },
  held: {
    continueWith: (provider) => `Mit ${provider} fortsetzen`,
    startNewChat: "Neuen Chat starten",
  },
  badges: {
    capabilities: "Fähigkeiten",
    cloud: "Cloud",
    network: "Netzwerk",
  },
  notices: {
    kinds: {
      privateKey: "privater Schlüssel",
      apiKey: "API-Schlüssel",
      cardNumber: "Kartennummer",
      password: "Passwort",
    },
    redacted: (count, kinds) =>
      `${count === 1 ? "1 Wert wurde" : `${count} Werte wurden`} vor dem Senden entfernt${kinds ? ` (${kinds})` : ""}`,
    memoryUsed: (count) => `${count === 1 ? "1 Erinnerung wurde" : `${count} Erinnerungen wurden`} verwendet`,
    contextDropped: (n) =>
      n === 1
        ? "1 frühere Nachricht wurde nicht gesendet (Kontextschätzung)"
        : `${n} frühere Nachrichten wurden nicht gesendet (Kontextschätzung)`,
    tooLong: (overBy, budget) =>
      `Diese Nachricht ist zu lang für das Kontextfenster des Modells: etwa ${overBy} Tokens über der geschätzten Grenze von ${budget}. Kürze die Nachricht oder den Systemprompt (Schätzung, nicht exakt).`,
    imagesOmitted: (n) =>
      n === 1
        ? "1 Bild aus früheren Nachrichten wurde nicht gesendet: Dieses Modell kann keine Bilder sehen"
        : `${n} Bilder aus früheren Nachrichten wurden nicht gesendet: Dieses Modell kann keine Bilder sehen`,
    unsaved: (reason) =>
      `${reason === "" ? "Dieser Chat konnte nicht gespeichert werden" : reason}. Dieser Chat bleibt nur im Arbeitsspeicher, bis Sky beendet wird.`,
    providerGone: (target) =>
      `Dieser Chat wurde mit einem Anbieter geführt, den es nicht mehr gibt. Starte einen neuen Chat, um Nachrichten an ${target} zu senden.`,
    providerConflict: (held, target, heldName) =>
      `Dieser Chat wurde mit ${held} geführt. Ohne deine Zustimmung werden seine Nachrichten nicht an ${target} gesendet: Setze ihn mit ${heldName} fort oder starte einen neuen Chat.`,
    held: (held) => `Dieser Chat wurde mit ${held} geführt. Dort fortsetzen?`,
    heldSendsTo: (held, name, host) => `Dieser Chat wurde mit ${held} geführt. ${name} sendet an ${host}. Dort fortsetzen?`,
    heldNowSendsTo: (held, name, host) =>
      `Dieser Chat wurde mit ${held} geführt. ${name} sendet jetzt an ${host}. Dort fortsetzen?`,
  },
};
