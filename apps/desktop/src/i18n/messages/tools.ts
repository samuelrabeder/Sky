/**
 * UI strings: tools in the chat (ADR 0014). Conventions in docs/design/I18N.md: German uses "du", whole
 * sentences per key, functions for counts and inserted values.
 */
export const en = {
  /** Names of the built-in tools, as `lib/tools` looks them up. */
  names: {
    current_time: "Check the time",
    list_folder: "List a folder",
    read_file: "Read a file",
    write_file: "Write a file",
    edit_file: "Edit a file",
  },
  /** A tool of a server the user connected: in the list of steps, and in its permission question. */
  connected: {
    name: "Connected tool",
    title: "Use a connected tool",
    /** `detail` holds the arguments, shortened. */
    question: (server: string, tool: string) => `${server} wants to run its tool "${tool}".`,
    detail: (text: string) => `With ${text}`,
    description: "The tool runs in a program you connected, with your rights. Sky cannot check what it does.",
  },
  /** What a built-in tool wants to do, in its permission question. */
  questions: {
    list_folder: "The model wants to see the names of the files in this folder.",
    read_file: "The model wants to read the text of this file.",
    write_file: "The model wants to write this file in the task folder.",
    edit_file: "The model wants to change this file in the task folder.",
  },
  /** Shown when the answer for a folder can be remembered. */
  folderScope: "If you allow this for longer than once, it also covers every file and folder inside.",
  /** Who gets what the tool reads, for a provider that is not on this computer. */
  recipient: (name: string) => `What Sky reads here is sent to ${name}. You are asked every time.`,
  /** The switch in the composer. */
  toggle: "Tools",
  toggleOn: "Tools are on for this chat",
  toggleOff: "Tools are off for this chat",
  unsupported: "This model cannot use tools",
  /** The list of steps in a reply. */
  steps: "Tools used",
  done: "Done",
  waiting: "Waiting for your permission",
  running: "Running…",
  reasons: {
    refused: "Not allowed",
    blocked: "Blocked by your settings",
    unanswered: "No answer, so not allowed",
    repeated: "Already refused in this reply",
    stopped: "Stopped",
    limit: "Not run: limit for one reply reached",
    invalidCall: "The model asked for it incorrectly",
    timeout: "Took too long",
    notFound: "Not found",
    protected: "Sky does not access this place",
    outside: "Outside the folders Sky may use",
    planning: "Not done: the task folder is set to Plan",
    unsupported: "This kind of file cannot be read",
    failed: "Failed",
  },
  limitReached: "Sky stopped here because the limit of tool steps for one reply was reached. The answer may be incomplete.",
  settings: {
    legend: "Tools",
    enable: "Let the model use tools in chats",
    hint: "Models that support it can check the time, list folders and read text files in your home folder. Sky asks before it opens a folder or a file. With a cloud provider, what is read is sent there.",
  },
};

export const de: typeof en = {
  names: {
    current_time: "Uhrzeit abrufen",
    list_folder: "Ordner auflisten",
    read_file: "Datei lesen",
    write_file: "Datei schreiben",
    edit_file: "Datei bearbeiten",
  },
  connected: {
    name: "Verbundenes Werkzeug",
    title: "Verbundenes Werkzeug benutzen",
    question: (server, tool) => `${server} möchte sein Werkzeug „${tool}“ ausführen.`,
    detail: (text) => `Angaben: ${text}`,
    description:
      "Das Werkzeug läuft in einem Programm, das du verbunden hast, mit deinen Rechten. Sky kann nicht prüfen, was es tut.",
  },
  questions: {
    list_folder: "Das Modell möchte die Namen der Dateien in diesem Ordner sehen.",
    read_file: "Das Modell möchte den Text dieser Datei lesen.",
    write_file: "Das Modell möchte diese Datei im Aufgabenordner schreiben.",
    edit_file: "Das Modell möchte diese Datei im Aufgabenordner ändern.",
  },
  folderScope: "Wenn du das länger als einmal erlaubst, gilt es auch für alle Dateien und Ordner darin.",
  recipient: (name) => `Was Sky hier liest, wird an ${name} gesendet. Du wirst jedes Mal gefragt.`,
  toggle: "Werkzeuge",
  toggleOn: "Werkzeuge sind in diesem Chat an",
  toggleOff: "Werkzeuge sind in diesem Chat aus",
  unsupported: "Dieses Modell kann keine Werkzeuge verwenden",
  steps: "Verwendete Werkzeuge",
  done: "Fertig",
  waiting: "Wartet auf deine Erlaubnis",
  running: "Läuft …",
  reasons: {
    refused: "Nicht erlaubt",
    blocked: "Durch deine Einstellungen gesperrt",
    unanswered: "Keine Antwort, daher nicht erlaubt",
    repeated: "In dieser Antwort schon abgelehnt",
    stopped: "Gestoppt",
    limit: "Nicht ausgeführt: Grenze für eine Antwort erreicht",
    invalidCall: "Das Modell hat es fehlerhaft angefordert",
    timeout: "Hat zu lange gedauert",
    notFound: "Nicht gefunden",
    protected: "Auf diesen Ort greift Sky nicht zu",
    outside: "Außerhalb der Ordner, die Sky nutzen darf",
    planning: "Nicht gemacht: Der Aufgabenordner steht auf Planen",
    unsupported: "Diese Art von Datei kann nicht gelesen werden",
    failed: "Fehlgeschlagen",
  },
  limitReached:
    "Sky hat hier aufgehört, weil die Grenze für Werkzeugschritte in einer Antwort erreicht war. Die Antwort ist möglicherweise unvollständig.",
  settings: {
    legend: "Werkzeuge",
    enable: "Das Modell darf in Chats Werkzeuge verwenden",
    hint: "Modelle, die das unterstützen, können die Uhrzeit abrufen, Ordner auflisten und Textdateien in deinem Benutzerordner lesen. Sky fragt, bevor es einen Ordner oder eine Datei öffnet. Bei einem Cloud-Anbieter wird das Gelesene dorthin gesendet.",
  },
};
