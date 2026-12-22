/**
 * UI strings: updates (V6-2). Conventions in docs/design/I18N.md: German uses "du", whole sentences
 * per key, functions for counts and inserted values.
 *
 * Covers Settings › Updates and `lib/updates`. Warnings, release notes and the reason updates are
 * unavailable come from the backend and are shown as received.
 */
const mb = (n: number) => (n / 1_000_000).toFixed(1);
const mbDe = (n: number) => mb(n).replace(".", ",");
/** German channel names; an unknown channel id is shown as it is. */
const channelDe = (id: string) => ({ stable: "Stabil", beta: "Beta", nightly: "Nightly" })[id] ?? id;
/** Install sources as the backend names them (`sky_update::source::InstallSource`); unknown ids as received. */
const sourceEn = (id: string) =>
  ({
    windowsInstaller: "Windows installer",
    macApp: "macOS app",
    appImage: "AppImage",
    systemPackage: "system package",
    flatpak: "Flatpak",
    portable: "portable copy",
    unknown: "unknown location",
  })[id] ?? id;
const sourceDe = (id: string) =>
  ({
    windowsInstaller: "Windows-Installer",
    macApp: "macOS-App",
    appImage: "AppImage",
    systemPackage: "Systempaket",
    flatpak: "Flatpak",
    portable: "portable Kopie",
    unknown: "unbekannter Ort",
  })[id] ?? id;

export const en = {
  loading: "Loading…",
  build: (channel: string, source: string) => `${channel} channel build · installed as ${sourceEn(source)}`,
  channel: "Release channel",
  channels: {
    stable: { label: "Stable", hint: "Tested releases. Recommended." },
    beta: { label: "Beta", hint: "Release candidates; may have bugs." },
    nightly: { label: "Nightly", hint: "Automatic builds; expect breakage." },
  },
  autoCheck: "Check for updates once a day",
  autoCheckHint:
    "Off by default. A check downloads one small file from the update server and sends no identifier. Sky never installs anything without you.",
  checkNow: "Check now",
  lastChecked: (when: string) => `Last checked: ${when}`,
  available: (version: string) => `Sky ${version} is available`,
  install: "Install and restart",
  backupHint: "Your settings are backed up first, so you can go back.",
  upToDate: (channel: string) => `Sky is up to date on the ${channel} channel.`,
  rollbackTitle: (version: string) => `Go back to ${version}`,
  /** The sentence with the backup file pattern inserted as `file` (shown as code). */
  rollbackBody: <T>(version: string, file: T): (string | T)[] => [
    `Installs ${version} again and restores the settings saved before the last update. Changes made since then are kept as `,
    file,
    " files, not deleted.",
  ],
  rollbackConfirm: "Go back and restart",
  cancel: "Cancel",
  rollbackButton: (version: string) => `Go back to ${version}…`,
  history: "History",
  historyKind: { updated: "Updated", rolledBack: "Went back", notApplied: "Not installed" },
  formatDate: (date: Date) => date.toLocaleDateString(),

  launch: {
    updatedFrom: (from: string) => `Sky was updated from ${from}.`,
    notApplied: (target: string) => `The update to ${target} did not install; Sky is still on the previous version.`,
    downgraded: (from: string) =>
      `This version is older than ${from}, which ran here before. Data written by the newer version may be read-only.`,
    crashLoop: (to: string, launches: number, from: string) =>
      `Version ${to} was started ${launches} times without running normally. You can go back to ${from} below.`,
  },
  progress: {
    checking: "Checking…",
    downloadingOf: (done: number, total: number) => `Downloading ${mb(done)} of ${mb(total)} MB…`,
    downloading: (done: number) => `Downloading ${mb(done)} MB…`,
    installing: "Installing…",
    restarting: "Restarting…",
  },
  checked: {
    never: "never",
    justNow: "just now",
    minutesAgo: (n: number) => `${n} min ago`,
    hoursAgo: (n: number) => `${n} h ago`,
  },
};

export const de: typeof en = {
  loading: "Wird geladen …",
  build: (channel: string, source: string) => `Build aus dem Kanal „${channelDe(channel)}“ · installiert als ${sourceDe(source)}`,
  channel: "Update-Kanal",
  channels: {
    stable: { label: "Stabil", hint: "Getestete Versionen. Empfohlen." },
    beta: { label: "Beta", hint: "Release-Kandidaten; können Fehler enthalten." },
    nightly: { label: "Nightly", hint: "Automatische Builds; rechne mit Fehlern." },
  },
  autoCheck: "Einmal am Tag nach Updates suchen",
  autoCheckHint:
    "Standardmäßig aus. Eine Prüfung lädt eine kleine Datei vom Update-Server und sendet keine Kennung. Sky installiert nie etwas ohne dich.",
  checkNow: "Jetzt prüfen",
  lastChecked: (when: string) => `Zuletzt geprüft: ${when}`,
  available: (version: string) => `Sky ${version} ist verfügbar`,
  install: "Installieren und neu starten",
  backupHint: "Deine Einstellungen werden vorher gesichert, damit du zurückkehren kannst.",
  upToDate: (channel: string) => `Sky ist im Kanal „${channelDe(channel)}“ auf dem neuesten Stand.`,
  rollbackTitle: (version: string) => `Zurück zu ${version}`,
  rollbackBody: <T>(version: string, file: T): (string | T)[] => [
    `Installiert ${version} erneut und stellt die Einstellungen von vor dem letzten Update wieder her. Seitdem gemachte Änderungen bleiben als `,
    file,
    "-Dateien erhalten und werden nicht gelöscht.",
  ],
  rollbackConfirm: "Zurückkehren und neu starten",
  cancel: "Abbrechen",
  rollbackButton: (version: string) => `Zurück zu ${version} …`,
  history: "Verlauf",
  historyKind: { updated: "Aktualisiert", rolledBack: "Zurückgekehrt", notApplied: "Nicht installiert" },
  formatDate: (date: Date) => date.toLocaleDateString("de"),

  launch: {
    updatedFrom: (from: string) => `Sky wurde von ${from} aktualisiert.`,
    notApplied: (target: string) =>
      `Das Update auf ${target} wurde nicht installiert; Sky läuft noch mit der vorherigen Version.`,
    downgraded: (from: string) =>
      `Diese Version ist älter als ${from}, die hier vorher lief. Daten, die die neuere Version geschrieben hat, sind eventuell nur lesbar.`,
    crashLoop: (to: string, launches: number, from: string) =>
      `Version ${to} wurde ${launches}-mal gestartet, ohne normal zu laufen. Unten kannst du zu ${from} zurückkehren.`,
  },
  progress: {
    checking: "Wird geprüft …",
    downloadingOf: (done: number, total: number) => `${mbDe(done)} von ${mbDe(total)} MB werden heruntergeladen …`,
    downloading: (done: number) => `${mbDe(done)} MB werden heruntergeladen …`,
    installing: "Wird installiert …",
    restarting: "Wird neu gestartet …",
  },
  checked: {
    never: "nie",
    justNow: "gerade eben",
    minutesAgo: (n: number) => `vor ${n} Min.`,
    hoursAgo: (n: number) => `vor ${n} Std.`,
  },
};
