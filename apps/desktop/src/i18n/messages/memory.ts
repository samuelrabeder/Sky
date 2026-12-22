/**
 * UI strings: memory (chapter 08). Conventions in docs/design/I18N.md: German uses "du", whole
 * sentences per key, functions for counts and inserted values.
 *
 * Covers Settings › Memory. The line under a reply is in `chat.notices`.
 */
export const en = {
  section: "Memory",
  loading: "Loading…",
  desktopOnly: "Memory is available in the desktop app.",
  enable: "Use memory in chats",
  enableHint:
    "Sky adds saved memories that fit your message, and the ones you always include. Only you add memories; nothing is saved from chats by itself. Temporary chats never use memory.",
  allowRemote: "Also send memories to cloud services",
  allowRemoteHint:
    "Off: memories are only used with models that run on this computer. On: matching memories are sent to the cloud provider you chat with, after known secrets are removed.",
  off: "Memory is off. You can still look at, delete and export what is saved.",

  addSection: "Remember something",
  text: "What should Sky remember?",
  textHint: "One fact per memory works best. Do not save passwords or keys.",
  kind: "Kind",
  kinds: {
    shortTerm: "Short-term",
    longTerm: "Fact",
    conversation: "Conversation",
    project: "Project",
    preference: "Preference",
    application: "Application",
    temporary: "Temporary",
  },
  kindHints: {
    longTerm: "Kept until you delete it.",
    preference: "Included in every request.",
    project: "A note about something you work on.",
    temporary: "Forgotten when Sky closes; never written to disk.",
  },
  add: "Remember",
  saving: "Saving…",
  saved: "Saved.",
  duplicate: "Sky already remembers this.",
  sensitiveQuestion: (kinds: string) =>
    `This looks like it contains sensitive data (${kinds}). It would be stored unencrypted on this computer. Save it anyway?`,
  sensitiveKinds: {
    privateKey: "private key",
    apiKey: "API key",
    password: "password",
    bearerToken: "access token",
    jwt: "access token",
    urlPassword: "password in a web address",
    cardNumber: "card number",
    iban: "IBAN",
    personalId: "ID number",
  } as Record<string, string>,
  saveAnyway: "Save anyway",

  listSection: "Saved memories",
  count: (n: number) => (n === 1 ? "1 memory" : `${String(n)} memories`),
  search: "Search memories",
  empty: "Nothing is saved yet.",
  noMatch: "No memory matches.",
  more: "Show more",
  always: "Always include",
  alwaysFor: (title: string) => `Always include: ${title}`,
  used: (n: number) => (n === 1 ? "used once" : `used ${String(n)} times`),
  edit: "Edit",
  editFor: (title: string) => `Edit: ${title}`,
  editLabel: "Memory text",
  forget: "Forget",
  forgetFor: (title: string) => `Forget: ${title}`,
  forgetQuestion: "Forget this memory?",
  forgotten: "Forgotten.",
  save: "Save",
  cancel: "Cancel",

  conflictSection: "Contradictions",
  conflictHint: "These memories do not seem to fit together. Which one is right?",
  keepThis: "Keep this one",
  keepThisFor: (title: string) => `Keep this one: ${title}`,
  keepBoth: "Keep both",

  dataSection: "Your data",
  dataHint: (backups: number) =>
    `Memories are stored unencrypted in Sky's data folder on this computer.${
      backups > 0
        ? ` There ${backups === 1 ? "is 1 backup" : `are ${String(backups)} backups`}: a memory you forget stays in it until newer backups replace it, or until you delete everything.`
        : ""
    }`,
  export: "Export…",
  exported: (path: string) => `Exported to ${path}`,
  deleteAll: "Delete everything…",
  deleteAllQuestion: "Delete all memories and their backups? This cannot be undone.",
  deleteAllConfirm: "Delete everything",
  deleting: "Deleting…",
  deletedAll: (n: number) => (n === 1 ? "1 memory was deleted." : `${String(n)} memories were deleted.`),
  residue: (what: string) => `Some copies could not be deleted and may still hold memories: ${what}`,
};

export const de: typeof en = {
  section: "Gedächtnis",
  loading: "Wird geladen…",
  desktopOnly: "Das Gedächtnis gibt es in der Desktop-App.",
  enable: "Gedächtnis in Chats verwenden",
  enableHint:
    "Sky fügt gespeicherte Erinnerungen hinzu, die zu deiner Nachricht passen, und die, die immer dabei sein sollen. Nur du legst Erinnerungen an; aus Chats wird nichts von selbst gespeichert. Temporäre Chats verwenden das Gedächtnis nie.",
  allowRemote: "Erinnerungen auch an Cloud-Dienste senden",
  allowRemoteHint:
    "Aus: Erinnerungen werden nur mit Modellen verwendet, die auf diesem Computer laufen. An: Passende Erinnerungen gehen an den Cloud-Anbieter, mit dem du chattest, nachdem bekannte Geheimnisse entfernt wurden.",
  off: "Das Gedächtnis ist aus. Du kannst Gespeichertes trotzdem ansehen, löschen und exportieren.",

  addSection: "Etwas merken",
  text: "Was soll Sky sich merken?",
  textHint: "Am besten eine Tatsache pro Erinnerung. Speichere keine Passwörter oder Schlüssel.",
  kind: "Art",
  kinds: {
    shortTerm: "Kurzzeitig",
    longTerm: "Tatsache",
    conversation: "Unterhaltung",
    project: "Projekt",
    preference: "Vorliebe",
    application: "Anwendung",
    temporary: "Vorübergehend",
  },
  kindHints: {
    longTerm: "Bleibt, bis du sie löschst.",
    preference: "Ist bei jeder Anfrage dabei.",
    project: "Eine Notiz zu etwas, an dem du arbeitest.",
    temporary: "Wird vergessen, wenn Sky beendet wird, und nie auf die Festplatte geschrieben.",
  },
  add: "Merken",
  saving: "Wird gespeichert…",
  saved: "Gespeichert.",
  duplicate: "Das hat Sky sich schon gemerkt.",
  sensitiveQuestion: (kinds) =>
    `Das sieht nach sensiblen Daten aus (${kinds}). Es würde unverschlüsselt auf diesem Computer gespeichert. Trotzdem speichern?`,
  sensitiveKinds: {
    privateKey: "privater Schlüssel",
    apiKey: "API-Schlüssel",
    password: "Passwort",
    bearerToken: "Zugangstoken",
    jwt: "Zugangstoken",
    urlPassword: "Passwort in einer Webadresse",
    cardNumber: "Kartennummer",
    iban: "IBAN",
    personalId: "Ausweisnummer",
  },
  saveAnyway: "Trotzdem speichern",

  listSection: "Gespeicherte Erinnerungen",
  count: (n) => (n === 1 ? "1 Erinnerung" : `${String(n)} Erinnerungen`),
  search: "Erinnerungen durchsuchen",
  empty: "Noch ist nichts gespeichert.",
  noMatch: "Keine Erinnerung passt.",
  more: "Mehr anzeigen",
  always: "Immer dabei",
  alwaysFor: (title) => `Immer dabei: ${title}`,
  used: (n) => (n === 1 ? "einmal verwendet" : `${String(n)}-mal verwendet`),
  edit: "Bearbeiten",
  editFor: (title) => `Bearbeiten: ${title}`,
  editLabel: "Text der Erinnerung",
  forget: "Vergessen",
  forgetFor: (title) => `Vergessen: ${title}`,
  forgetQuestion: "Diese Erinnerung vergessen?",
  forgotten: "Vergessen.",
  save: "Speichern",
  cancel: "Abbrechen",

  conflictSection: "Widersprüche",
  conflictHint: "Diese Erinnerungen passen anscheinend nicht zusammen. Welche stimmt?",
  keepThis: "Diese behalten",
  keepThisFor: (title) => `Diese behalten: ${title}`,
  keepBoth: "Beide behalten",

  dataSection: "Deine Daten",
  dataHint: (backups) =>
    `Erinnerungen liegen unverschlüsselt in Skys Datenordner auf diesem Computer.${
      backups > 0
        ? ` Es gibt ${backups === 1 ? "1 Sicherung" : `${String(backups)} Sicherungen`}: Was du vergessen lässt, bleibt darin, bis neuere Sicherungen sie ersetzen oder du alles löschst.`
        : ""
    }`,
  export: "Exportieren…",
  exported: (path) => `Exportiert nach ${path}`,
  deleteAll: "Alles löschen…",
  deleteAllQuestion: "Alle Erinnerungen und ihre Sicherungen löschen? Das lässt sich nicht rückgängig machen.",
  deleteAllConfirm: "Alles löschen",
  deleting: "Wird gelöscht…",
  deletedAll: (n) => (n === 1 ? "1 Erinnerung wurde gelöscht." : `${String(n)} Erinnerungen wurden gelöscht.`),
  residue: (what) => `Einige Kopien konnten nicht gelöscht werden und enthalten vielleicht noch Erinnerungen: ${what}`,
};
