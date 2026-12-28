/**
 * UI strings: tasks in a folder (ADR 0023). Conventions in docs/design/I18N.md: German uses "du",
 * whole sentences per key, functions for counts and inserted values.
 */
export const en = {
  title: "Task folder",
  /** The composer's button. */
  start: "Work in a folder",
  startHint:
    "Pick a folder for this chat. The model can read the text files in it without asking. You decide whether it may change files.",
  /** Before the folder is picked: who gets what is read. */
  staysHere: "What it reads stays on this computer.",
  goesTo: (recipient: string) =>
    `What it reads is sent to ${recipient}. Sky removes passwords and keys it recognises first, but not every one.`,
  pick: "Choose folder…",
  cancel: "Cancel",
  earlier: "Earlier tasks with changes you can undo",
  show: "Show",
  showNamed: (folder: string, date: string) => `Show the changes in ${folder} from ${date}`,
  level: "What the model may do",
  levels: { plan: "Plan", ask: "Ask", acceptEdits: "Accept edits" },
  levelHints: {
    plan: "It only reads and plans. It cannot change anything.",
    ask: "Sky shows every change and asks before it is made.",
    acceptEdits: "Changes in the folder are made without asking. You can undo them. Files that can start programs still ask.",
  },
  /** Permissions were revoked while the folder was open. */
  noLevel: "The permissions for this folder were taken back. Pick again what the model may do.",
  recipientChanged: (recipient: string) =>
    `You now use ${recipient}. Sky asks before it sends anything from this folder there.`,
  allowRecipient: "Send without asking",
  noTools: "The selected model cannot use tools, so it cannot work in this folder.",
  toolsOff: "Tools are off in this chat, so the model cannot work in this folder.",
  end: "Close folder",
  closed: "This folder is closed. The model can no longer use it.",
  changes: (n: number) => (n === 1 ? "1 changed file" : `${n} changed files`),
  noChanges: "No changed files",
  created: "new",
  undo: "Undo",
  undoNamed: (path: string) => `Undo the change of ${path}`,
  undoCreatedNamed: (path: string) => `Undo ${path}: the new file is deleted`,
  undoAll: "Undo all",
  undoAllConfirm: (n: number) =>
    n === 1
      ? "Put the file back as it was before the task? A new file is deleted."
      : `Put ${n} files back as they were before the task? New files are deleted.`,
  undoBusy: "Wait for the reply or stop it first",
  restored: (n: number) => (n === 1 ? "1 file is back as it was." : `${n} files are back as they were.`),
  changedSince: (paths: string) => `Left alone, because it was changed after Sky: ${paths}`,
  undoFailed: (paths: string) => `Could not be undone: ${paths}`,
  forget: "Delete old versions",
  forgetConfirm: "Delete the old versions Sky kept? The files stay as they are now, and these changes can no longer be undone.",
  hide: "Hide",
  /** A waiting message that joins the running reply. */
  steer: "Add to reply",
  steerNamed: (text: string) => `Add to the running reply: ${text}`,
  steering: "Added after the current step",
  steered: "You added",
};

export const de: typeof en = {
  title: "Aufgabenordner",
  start: "In einem Ordner arbeiten",
  startHint:
    "Wähle einen Ordner für diesen Chat. Das Modell kann die Textdateien darin ohne Rückfrage lesen. Du entscheidest, ob es Dateien ändern darf.",
  staysHere: "Was es liest, bleibt auf diesem Computer.",
  goesTo: (recipient) =>
    `Was es liest, wird an ${recipient} gesendet. Sky entfernt vorher Passwörter und Schlüssel, die es erkennt, aber nicht jeden.`,
  pick: "Ordner wählen …",
  cancel: "Abbrechen",
  earlier: "Frühere Aufgaben mit Änderungen, die du rückgängig machen kannst",
  show: "Anzeigen",
  showNamed: (folder, date) => `Änderungen in ${folder} vom ${date} anzeigen`,
  level: "Was das Modell darf",
  levels: { plan: "Planen", ask: "Fragen", acceptEdits: "Änderungen annehmen" },
  levelHints: {
    plan: "Es liest und plant nur. Ändern kann es nichts.",
    ask: "Sky zeigt jede Änderung und fragt, bevor sie gemacht wird.",
    acceptEdits:
      "Änderungen im Ordner werden ohne Rückfrage gemacht. Du kannst sie rückgängig machen. Bei Dateien, die Programme starten können, fragt Sky weiterhin.",
  },
  noLevel: "Die Berechtigungen für diesen Ordner wurden zurückgenommen. Wähle neu, was das Modell darf.",
  recipientChanged: (recipient) =>
    `Du benutzt jetzt ${recipient}. Sky fragt, bevor es etwas aus diesem Ordner dorthin sendet.`,
  allowRecipient: "Ohne Rückfrage senden",
  noTools: "Das ausgewählte Modell kann keine Werkzeuge verwenden und daher nicht in diesem Ordner arbeiten.",
  toolsOff: "Werkzeuge sind in diesem Chat aus, daher kann das Modell nicht in diesem Ordner arbeiten.",
  end: "Ordner schließen",
  closed: "Dieser Ordner ist geschlossen. Das Modell kann ihn nicht mehr verwenden.",
  changes: (n) => (n === 1 ? "1 geänderte Datei" : `${n} geänderte Dateien`),
  noChanges: "Keine geänderten Dateien",
  created: "neu",
  undo: "Rückgängig",
  undoNamed: (path) => `Änderung an ${path} rückgängig machen`,
  undoCreatedNamed: (path) => `${path} rückgängig machen: Die neue Datei wird gelöscht`,
  undoAll: "Alle rückgängig",
  undoAllConfirm: (n) =>
    n === 1
      ? "Die Datei auf den Stand vor der Aufgabe zurücksetzen? Eine neue Datei wird gelöscht."
      : `${n} Dateien auf den Stand vor der Aufgabe zurücksetzen? Neue Dateien werden gelöscht.`,
  undoBusy: "Warte auf die Antwort oder stoppe sie zuerst",
  restored: (n) => (n === 1 ? "1 Datei ist wieder wie vorher." : `${n} Dateien sind wieder wie vorher.`),
  changedSince: (paths) => `Nicht angetastet, weil nach Sky noch geändert: ${paths}`,
  undoFailed: (paths) => `Konnte nicht rückgängig gemacht werden: ${paths}`,
  forget: "Alte Fassungen löschen",
  forgetConfirm:
    "Die alten Fassungen löschen, die Sky behalten hat? Die Dateien bleiben, wie sie jetzt sind, und diese Änderungen lassen sich nicht mehr rückgängig machen.",
  hide: "Ausblenden",
  steer: "Zur Antwort geben",
  steerNamed: (text) => `Zur laufenden Antwort geben: ${text}`,
  steering: "Kommt nach dem aktuellen Schritt dazu",
  steered: "Von dir ergänzt",
};
