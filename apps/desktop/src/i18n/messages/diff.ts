/** UI strings: what a write would change in a file. Conventions in docs/design/I18N.md. */
export const en = {
  create: "New file",
  modify: "Changed file",
  /** Read out for the coloured "+3 −1". */
  counts: (added: number, removed: number) =>
    `${added} ${added === 1 ? "line" : "lines"} added, ${removed} ${removed === 1 ? "line" : "lines"} removed`,
  region: "Changes in the file",
  oldLine: "Line before",
  newLine: "Line after",
  content: "Content",
  added: "added",
  removed: "removed",
  gap: "Unchanged lines are not shown",
  noNewline: "no line break at the end",
  truncated: "This is not everything: some lines are cut or left out because the change is too large to show. Only accept it if you know the rest.",
  lineEndings: "The line endings of the file change too. That is not visible in the lines.",
  nothing: "The content stays the same.",
  empty: "The file is empty.",
  accept: "Write this file",
  acceptUnseen: "Write without seeing everything",
  reject: "Reject",
};

export const de: typeof en = {
  create: "Neue Datei",
  modify: "Geänderte Datei",
  counts: (added, removed) =>
    `${added} ${added === 1 ? "Zeile" : "Zeilen"} hinzugefügt, ${removed} ${removed === 1 ? "Zeile" : "Zeilen"} entfernt`,
  region: "Änderungen in der Datei",
  oldLine: "Zeile vorher",
  newLine: "Zeile nachher",
  content: "Inhalt",
  added: "hinzugefügt",
  removed: "entfernt",
  gap: "Unveränderte Zeilen sind ausgeblendet",
  noNewline: "kein Zeilenumbruch am Ende",
  truncated:
    "Das ist nicht alles: Einige Zeilen sind gekürzt oder fehlen, weil die Änderung zu groß für die Anzeige ist. Nimm sie nur an, wenn du den Rest kennst.",
  lineEndings: "Auch die Zeilenenden der Datei ändern sich. In den Zeilen ist das nicht zu sehen.",
  nothing: "Der Inhalt bleibt gleich.",
  empty: "Die Datei ist leer.",
  accept: "Diese Datei schreiben",
  acceptUnseen: "Ungesehenes mitschreiben",
  reject: "Ablehnen",
};
