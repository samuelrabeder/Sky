/**
 * UI strings: permissionPrompt (V6-2). Conventions in docs/design/I18N.md: German uses "du", whole sentences
 * per key, functions for counts and inserted values.
 */
export const en = {
  from: (source: string) => `Permission request from ${source}`,
  moreWaiting: (n: number) => ` · ${n} more waiting`,
  appliesTo: "Applies to: ",
  /** `risk` is the risk label of the question. */
  critical: (risk: string) => `${risk}. This is confirmed every time and cannot be remembered.`,
  tainted: "Content from your screen, a web page or a file influenced this request. Only allow it if you expected it.",
  pinned: "You chose to be asked every time for this.",
  deniedIn: (seconds: number) =>
    seconds > 90 ? `Denied automatically in ${Math.ceil(seconds / 60)} min` : `Denied automatically in ${seconds} s`,
  /** The emergency stop banner (PermissionGate). */
  stopped: "Emergency stop is on. Sky refuses every action that needs permission.",
  resume: "Resume",
  answerFailed: (reason: string) => `Your answer was not fully applied: ${reason}`,
  close: "Close",
};

export const de: typeof en = {
  from: (source) => `Berechtigungsanfrage von ${source}`,
  moreWaiting: (n) => ` · ${n} weitere warten`,
  appliesTo: "Gilt für: ",
  critical: (risk) => `${risk}. Das wird jedes Mal bestätigt und kann nicht gespeichert werden.`,
  tainted:
    "Inhalte von deinem Bildschirm, einer Webseite oder einer Datei haben diese Anfrage beeinflusst. Erlaube sie nur, wenn du sie erwartet hast.",
  pinned: "Du hast festgelegt, dass du hierfür jedes Mal gefragt wirst.",
  deniedIn: (seconds) =>
    seconds > 90 ? `Automatisch abgelehnt in ${Math.ceil(seconds / 60)} min` : `Automatisch abgelehnt in ${seconds} s`,
  stopped: "Not-Aus ist aktiv. Sky lehnt jede Aktion ab, die eine Berechtigung braucht.",
  resume: "Fortsetzen",
  answerFailed: (reason) => `Deine Antwort wurde nicht vollständig übernommen: ${reason}`,
  close: "Schließen",
};
