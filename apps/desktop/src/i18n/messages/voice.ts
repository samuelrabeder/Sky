/**
 * UI strings: voice input (V6-4). Conventions in docs/design/I18N.md: German uses "du", whole
 * sentences per key, functions for counts and inserted values.
 *
 * Covers Settings › Voice, the microphone button and live line in the message box, and the notices
 * after a dictation.
 */
export const en = {
  section: "Voice input",
  enable: "Dictate by voice",
  enableHint:
    "Adds a microphone to the message box and a key you hold to speak. Speech is recognised on this computer. The microphone is only open while you record, and the models leave memory after five minutes without use.",
  settingsUnavailable: (error: string | null) =>
    error ? `Settings are not available: ${error}` : "Settings are not available.",

  noRecognizer: "This build of Sky has no speech recognizer. Voice input needs a build with the voice feature.",
  modelsMissing: (shown: string, more: number) =>
    `The voice models are not installed (missing: ${shown}${more > 0 ? ` and ${String(more)} more` : ""}). Put them in the voice-models folder of Sky's data folder, or set SKY_VOICE_MODEL_DIR (see docs/VOICE.md, Fetching models).`,

  model: {
    section: "Speech model",
    missing: (size: string) =>
      `Voice input needs a speech model that is not part of Sky. It is downloaded once (${size}) and then works without the internet.`,
    installed: (size: string) => `Installed (${size}).`,
    partly: (done: string) => `${done} are already here; the download continues from there.`,
    credit: (name: string, author: string, licence: string) => `${name} by ${author}. Licence: ${licence}.`,
    download: (size: string) => `Download (${size})`,
    resume: "Continue download",
    stop: "Stop",
    check: "Check files",
    remove: "Delete",
    removeNow: "Delete now",
    keep: "Keep",
    downloading: "Downloading",
    checking: "Checking files",
    progressLabel: "Download of the speech model",
    announceProgress: (percent: number) => `Speech model: ${String(percent)} percent`,
    announceInstalled: "The speech model is installed.",
    problems: {
      network: "The download server could not be reached. What has arrived is kept; try again later.",
      checksum: "A downloaded file was not the expected one and was deleted. Try again.",
      diskFull: "There is not enough disk space for the speech model.",
      io: "The files could not be written. Check that Sky may write to its data folder.",
    },
  },

  keySection: "Push-to-talk key",
  keyHelp:
    "Hold the key and speak; release it to get the text. You can also click the microphone, speak, and click again.",
  keyUnusable: "This key cannot be used.",
  tryInstead: (shortcut: string) => ` Try ${shortcut}.`,
  keyInactive: (shortcut: string, problem: string) => `The key ${shortcut} is not active: ${problem}`,
  useInstead: (shortcut: string) => `Use ${shortcut} instead`,
  currentKey: (shortcut: string) => `Current push-to-talk key: ${shortcut}`,
  recordHint:
    "Press the new key combination. Esc cancels. While the current key is active, pressing it starts a recording instead of being recorded here.",
  keyFailed: (error: string, previous: string) => `${error} The previous key (${previous}) stays.`,

  afterSection: "After dictating",
  autoSend: "Send automatically",
  autoSendHint:
    "Only when the message box was empty, nothing is attached and the model runs on this computer. Otherwise the text is added to your draft, never over it.",
  language: "Language",
  languages: { auto: "Detect automatically", de: "German", en: "English" },

  dictate: "Dictate",
  finish: "Finish dictation",
  listening: "Listening… click the microphone to finish, Esc to discard.",
  transcribing: "Working out the text…",
  dismiss: "Dismiss",
  notices: {
    noSpeech: "Nothing was heard. Hold the key or click the microphone and speak.",
    timeout: "The text could not be worked out in time. Try again.",
    autoStopped: "The recording ended by itself after two minutes.",
  },
};

export const de: typeof en = {
  section: "Spracheingabe",
  enable: "Per Sprache diktieren",
  enableHint:
    "Fügt dem Nachrichtenfeld ein Mikrofon und eine Taste zum Sprechen hinzu. Die Sprache wird auf diesem Computer erkannt. Das Mikrofon ist nur während der Aufnahme offen, und die Modelle verlassen den Speicher nach fünf Minuten ohne Nutzung.",
  settingsUnavailable: (error) =>
    error ? `Die Einstellungen sind nicht verfügbar: ${error}` : "Die Einstellungen sind nicht verfügbar.",

  noRecognizer:
    "Diese Version von Sky hat keine Spracherkennung. Für die Spracheingabe braucht es eine Version mit der Sprachfunktion.",
  modelsMissing: (shown, more) =>
    `Die Sprachmodelle sind nicht installiert (es fehlen: ${shown}${more > 0 ? ` und ${String(more)} weitere` : ""}). Leg sie in den Ordner voice-models im Datenordner von Sky oder setze SKY_VOICE_MODEL_DIR (siehe docs/VOICE.md, Fetching models).`,

  model: {
    section: "Sprachmodell",
    missing: (size) =>
      `Die Spracheingabe braucht ein Sprachmodell, das nicht in Sky enthalten ist. Es wird einmal heruntergeladen (${size}) und funktioniert danach ohne Internet.`,
    installed: (size) => `Installiert (${size}).`,
    partly: (done) => `${done} sind schon da; der Download geht dort weiter.`,
    credit: (name, author, licence) => `${name} von ${author}. Lizenz: ${licence}.`,
    download: (size) => `Herunterladen (${size})`,
    resume: "Download fortsetzen",
    stop: "Anhalten",
    check: "Dateien prüfen",
    remove: "Löschen",
    removeNow: "Jetzt löschen",
    keep: "Behalten",
    downloading: "Wird heruntergeladen",
    checking: "Dateien werden geprüft",
    progressLabel: "Download des Sprachmodells",
    announceProgress: (percent) => `Sprachmodell: ${String(percent)} Prozent`,
    announceInstalled: "Das Sprachmodell ist installiert.",
    problems: {
      network:
        "Der Download-Server war nicht erreichbar. Was schon da ist, bleibt erhalten; versuch es später noch einmal.",
      checksum: "Eine heruntergeladene Datei war nicht die erwartete und wurde gelöscht. Versuch es noch einmal.",
      diskFull: "Für das Sprachmodell ist nicht genug Speicherplatz frei.",
      io: "Die Dateien konnten nicht geschrieben werden. Prüf, ob Sky in seinen Datenordner schreiben darf.",
    },
  },

  keySection: "Taste zum Sprechen",
  keyHelp:
    "Halte die Taste gedrückt und sprich; beim Loslassen bekommst du den Text. Du kannst auch das Mikrofon anklicken, sprechen und noch einmal klicken.",
  keyUnusable: "Diese Taste kann nicht verwendet werden.",
  tryInstead: (shortcut) => ` Probier ${shortcut}.`,
  keyInactive: (shortcut, problem) => `Die Taste ${shortcut} ist nicht aktiv: ${problem}`,
  useInstead: (shortcut) => `Stattdessen ${shortcut} verwenden`,
  currentKey: (shortcut) => `Aktuelle Taste zum Sprechen: ${shortcut}`,
  recordHint:
    "Drück die neue Tastenkombination. Esc bricht ab. Solange die aktuelle Taste aktiv ist, startet sie beim Drücken eine Aufnahme, statt hier aufgenommen zu werden.",
  keyFailed: (error, previous) => `${error} Die bisherige Taste (${previous}) bleibt.`,

  afterSection: "Nach dem Diktieren",
  autoSend: "Automatisch senden",
  autoSendHint:
    "Nur wenn das Nachrichtenfeld leer war, nichts angehängt ist und das Modell auf diesem Computer läuft. Sonst wird der Text an deinen Entwurf angehängt, nie darübergeschrieben.",
  language: "Sprache",
  languages: { auto: "Automatisch erkennen", de: "Deutsch", en: "Englisch" },

  dictate: "Diktieren",
  finish: "Diktat beenden",
  listening: "Hört zu … Mikrofon anklicken zum Beenden, Esc zum Verwerfen.",
  transcribing: "Der Text wird erstellt …",
  dismiss: "Ausblenden",
  notices: {
    noSpeech: "Es war nichts zu hören. Halte die Taste gedrückt oder klicke das Mikrofon an und sprich.",
    timeout: "Der Text konnte nicht rechtzeitig erstellt werden. Versuch es noch einmal.",
    autoStopped: "Die Aufnahme wurde nach zwei Minuten von selbst beendet.",
  },
};
