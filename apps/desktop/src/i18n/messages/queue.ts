/** UI strings: messages that wait for the running reply. Conventions in docs/design/I18N.md. */
export const en = {
  title: "Queued messages",
  /** The composer's button while a reply runs. */
  add: "Queue message",
  next: "Sent when the reply is complete.",
  held: {
    stopped: "Waiting: the reply was stopped.",
    failed: "Waiting: the reply failed.",
    changed: "Waiting: another provider or model is selected now.",
    refused: "Waiting: the message could not be sent.",
  },
  sendNow: "Send now",
  edit: "Edit",
  editNamed: (text: string) => `Edit queued message: ${text}`,
  editBlocked: "Send or clear your draft first",
  remove: "Remove",
  removeNamed: (text: string) => `Remove queued message: ${text}`,
  attachments: (n: number) => (n === 1 ? "1 attachment" : `${n} attachments`),
  full: (max: number) => `Up to ${max} messages can wait. Remove one or wait for the reply.`,
};

export const de: typeof en = {
  title: "Nachrichten in der Warteschlange",
  add: "Nachricht einreihen",
  next: "Wird gesendet, sobald die Antwort fertig ist.",
  held: {
    stopped: "Wartet: Die Antwort wurde gestoppt.",
    failed: "Wartet: Die Antwort ist fehlgeschlagen.",
    changed: "Wartet: Inzwischen ist ein anderer Anbieter oder ein anderes Modell ausgewählt.",
    refused: "Wartet: Die Nachricht konnte nicht gesendet werden.",
  },
  sendNow: "Jetzt senden",
  edit: "Bearbeiten",
  editNamed: (text) => `Eingereihte Nachricht bearbeiten: ${text}`,
  editBlocked: "Sende oder leere zuerst deinen Entwurf",
  remove: "Entfernen",
  removeNamed: (text) => `Eingereihte Nachricht entfernen: ${text}`,
  attachments: (n) => (n === 1 ? "1 Anhang" : `${n} Anhänge`),
  full: (max) => `Höchstens ${max} Nachrichten können warten. Entferne eine oder warte auf die Antwort.`,
};
