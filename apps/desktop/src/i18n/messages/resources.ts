/**
 * UI strings: resources (V6-2). Conventions in docs/design/I18N.md: German uses "du", whole sentences
 * per key, functions for counts and inserted values.
 *
 * Covers Settings › Resources, the resource plan in a model's details and `lib/resources`. Sizes
 * arrive formatted ("4.1 GiB"); warnings and unload reasons from the backend are shown as received.
 */
export const en = {
  unloaded: (component: string, reason: string) => `Unloaded ${component} (${reason}).`,
  unloadFailed: (component: string, error: string) => `Could not unload ${component}: ${error}`,

  profile: "Resource profile",
  profiles: {
    eco: { label: "Eco", hint: "One model, short context, unloads after 2 minutes idle." },
    balanced: { label: "Balanced", hint: "Half of the RAM, 16k context, unloads after 10 minutes idle." },
    performance: { label: "Performance", hint: "Most of the machine, up to 64k context, keeps models longer." },
    custom: { label: "Custom", hint: "Your own budgets; everything else as in Balanced." },
  },
  profileHint:
    "These are guidelines, not hard caps: Sky shortens the context or unloads idle models to stay inside them and tells you when it does.",

  activeLimits: "Active limits",
  ramBudget: "RAM budget",
  ramBudgetValue: (size: string, assumed: boolean) =>
    assumed ? `${size} (installed RAM unknown, 8 GiB assumed)` : size,
  gpuBudget: "GPU budget",
  noGpu: "No usable GPU",
  maxLoaded: "Models loaded at once",
  longestContext: "Longest context",
  tokens: (n: number) => `${n.toLocaleString("en")} tokens`,
  idleUnload: "Unload when idle",
  idleNever: "Never (only when memory is needed)",
  idleAfter: (minutes: number) => `After ${minutes} min`,
  readingLimits: "Reading the limits…",

  memoryUse: "Memory use",
  memoryCaption: "Memory use by part of Sky",
  part: "Part",
  ram: "RAM",
  gpu: "GPU",
  cpu: "CPU",
  total: "Total",
  systemFree: (available: string, total: string, pressure: "low" | "veryLow" | null) =>
    `System: ${available} of ${total} RAM free${pressure === "veryLow" ? " (very low)" : pressure === "low" ? " (low)" : ""}.`,
  loadedModels: "Loaded models",
  loadedModel: (id: string, size: string, answering: boolean, external: boolean) =>
    `${id}: ${size}${answering ? " (answering)" : ""}${external ? " (loaded by another program)" : ""}`,
  measuring: "Measuring…",

  hardware: "Hardware",
  system: "System",
  cpuValue: (model: string, threads: number) => `${model || "Unknown"}, ${threads} threads`,
  unknown: "Unknown",
  gpuValue: (name: string, size: string | null, shared: boolean) =>
    `${name}${size !== null ? `, ${size}` : ""}${shared ? " (shared memory)" : ""}`,
  noGpuDetected: "None detected",
  detecting: "Detecting…",

  customBudgets: "Custom budgets",
  ramBudgetMib: "RAM budget (MiB)",
  gpuBudgetMib: "GPU budget (MiB)",
  asInBalanced: "As in Balanced",
  idleMinutes: "Unload idle models after (minutes, 0 = never)",
  saveBudgets: "Save budgets",
  budgetNotWhole: (label: string) => `${label} must be a whole number of MiB.`,
  budgetRange: (label: string, min: number, max: number) => `${label} must be between ${min} and ${max} MiB.`,
  idleNotWhole: "Idle time must be a whole number of minutes.",
  idleTooLong: "Idle time can be at most one week (10080 minutes).",

  categories: {
    backend: "Sky (app)",
    webView: "Window (WebView)",
    inference: "Language models",
    speechToText: "Speech recognition",
    textToSpeech: "Speech output",
    visionOcr: "Vision / OCR",
    embeddings: "Embeddings",
  },

  noPlan: (error: string) => `No resource plan: ${error}`,
  released: "Released from memory; it loads again on next use.",
  planLabel: "Resource plan",
  planSummary: (fit: string, context: number, size: string, estimated: boolean) =>
    `${fit} Context ${context.toLocaleString("en")} tokens, about ${size}${estimated ? " (estimated from the size)" : ""}.`,
  unload: "Unload from memory",
  fit: {
    gpu: "Runs fully on the GPU.",
    partial: "Runs partly on the GPU and partly on the CPU.",
    cpu: "Runs on the CPU.",
    tooLarge: "Too large for the current budgets.",
  },
  notice: {
    contextReduced: (granted: number, requested: number) =>
      `Context limited to ${granted.toLocaleString("en")} of ${requested.toLocaleString("en")} tokens to fit the budget.`,
    partialOffload: (gpuPercent: number) => `About ${gpuPercent}% of the model fits on the GPU; replies are slower.`,
    cpuOnly: "No GPU budget is available, so replies come from the CPU and are slower.",
    tooLarge: (needed: string, budget: string) =>
      `Needs about ${needed}, the budget is ${budget}. Choose a smaller model or a larger profile.`,
    kvQuantisation: (context: number) =>
      `With a Q8 KV cache (OLLAMA_KV_CACHE_TYPE=q8_0 on the server) the context could grow to ${context.toLocaleString("en")} tokens.`,
    ramUnknown: "Installed RAM is unknown; the plan assumes 8 GiB.",
  },
};

export const de: typeof en = {
  unloaded: (component: string, reason: string) => `${component} entladen (${reason}).`,
  unloadFailed: (component: string, error: string) => `${component} konnte nicht entladen werden: ${error}`,

  profile: "Ressourcenprofil",
  profiles: {
    eco: { label: "Sparsam", hint: "Ein Modell, kurzer Kontext, wird nach 2 Minuten ohne Nutzung entladen." },
    balanced: { label: "Ausgewogen", hint: "Die Hälfte des RAMs, 16k Kontext, wird nach 10 Minuten ohne Nutzung entladen." },
    performance: { label: "Leistung", hint: "Fast der ganze Rechner, bis zu 64k Kontext, Modelle bleiben länger geladen." },
    custom: { label: "Eigenes", hint: "Deine eigenen Budgets; alles andere wie bei Ausgewogen." },
  },
  profileHint:
    "Das sind Richtwerte, keine harten Grenzen: Sky kürzt den Kontext oder entlädt ungenutzte Modelle, um sie einzuhalten, und sagt dir, wenn es das tut.",

  activeLimits: "Aktive Grenzen",
  ramBudget: "RAM-Budget",
  ramBudgetValue: (size: string, assumed: boolean) =>
    assumed ? `${size} (installierter RAM unbekannt, 8 GiB angenommen)` : size,
  gpuBudget: "GPU-Budget",
  noGpu: "Keine nutzbare GPU",
  maxLoaded: "Gleichzeitig geladene Modelle",
  longestContext: "Längster Kontext",
  tokens: (n: number) => `${n.toLocaleString("de")} Tokens`,
  idleUnload: "Bei Nichtnutzung entladen",
  idleNever: "Nie (nur wenn Speicher gebraucht wird)",
  idleAfter: (minutes: number) => `Nach ${minutes} Min.`,
  readingLimits: "Grenzen werden gelesen …",

  memoryUse: "Speichernutzung",
  memoryCaption: "Speichernutzung nach Teil von Sky",
  part: "Teil",
  ram: "RAM",
  gpu: "GPU",
  cpu: "CPU",
  total: "Gesamt",
  systemFree: (available: string, total: string, pressure: "low" | "veryLow" | null) =>
    `System: ${available} von ${total} RAM frei${pressure === "veryLow" ? " (sehr wenig)" : pressure === "low" ? " (wenig)" : ""}.`,
  loadedModels: "Geladene Modelle",
  loadedModel: (id: string, size: string, answering: boolean, external: boolean) =>
    `${id}: ${size}${answering ? " (antwortet)" : ""}${external ? " (von einem anderen Programm geladen)" : ""}`,
  measuring: "Wird gemessen …",

  hardware: "Hardware",
  system: "System",
  cpuValue: (model: string, threads: number) =>
    `${model || "Unbekannt"}, ${threads} ${threads === 1 ? "Thread" : "Threads"}`,
  unknown: "Unbekannt",
  gpuValue: (name: string, size: string | null, shared: boolean) =>
    `${name}${size !== null ? `, ${size}` : ""}${shared ? " (gemeinsamer Speicher)" : ""}`,
  noGpuDetected: "Keine erkannt",
  detecting: "Wird erkannt …",

  customBudgets: "Eigene Budgets",
  ramBudgetMib: "RAM-Budget (MiB)",
  gpuBudgetMib: "GPU-Budget (MiB)",
  asInBalanced: "Wie bei Ausgewogen",
  idleMinutes: "Ungenutzte Modelle entladen nach (Minuten, 0 = nie)",
  saveBudgets: "Budgets speichern",
  budgetNotWhole: (label: string) => `${label}: Gib eine ganze Zahl in MiB ein.`,
  budgetRange: (label: string, min: number, max: number) => `${label}: Erlaubt sind ${min} bis ${max} MiB.`,
  idleNotWhole: "Gib die Zeit ohne Nutzung als ganze Zahl in Minuten ein.",
  idleTooLong: "Die Zeit ohne Nutzung darf höchstens eine Woche betragen (10080 Minuten).",

  categories: {
    backend: "Sky (App)",
    webView: "Fenster (WebView)",
    inference: "Sprachmodelle",
    speechToText: "Spracherkennung",
    textToSpeech: "Sprachausgabe",
    visionOcr: "Bilderkennung / OCR",
    embeddings: "Embeddings",
  },

  noPlan: (error: string) => `Kein Ressourcenplan: ${error}`,
  released: "Aus dem Speicher entfernt; es wird bei der nächsten Nutzung wieder geladen.",
  planLabel: "Ressourcenplan",
  planSummary: (fit: string, context: number, size: string, estimated: boolean) =>
    `${fit} Kontext ${context.toLocaleString("de")} Tokens, etwa ${size}${estimated ? " (aus der Größe geschätzt)" : ""}.`,
  unload: "Aus dem Speicher entladen",
  fit: {
    gpu: "Läuft vollständig auf der GPU.",
    partial: "Läuft teils auf der GPU und teils auf der CPU.",
    cpu: "Läuft auf der CPU.",
    tooLarge: "Zu groß für die aktuellen Budgets.",
  },
  notice: {
    contextReduced: (granted: number, requested: number) =>
      `Kontext auf ${granted.toLocaleString("de")} von ${requested.toLocaleString("de")} Tokens begrenzt, damit er ins Budget passt.`,
    partialOffload: (gpuPercent: number) =>
      `Etwa ${gpuPercent} % des Modells passen auf die GPU; Antworten kommen langsamer.`,
    cpuOnly: "Es ist kein GPU-Budget verfügbar, deshalb kommen Antworten von der CPU und sind langsamer.",
    tooLarge: (needed: string, budget: string) =>
      `Braucht etwa ${needed}, das Budget ist ${budget}. Wähl ein kleineres Modell oder ein größeres Profil.`,
    kvQuantisation: (context: number) =>
      `Mit einem Q8-KV-Cache (OLLAMA_KV_CACHE_TYPE=q8_0 auf dem Server) könnte der Kontext auf ${context.toLocaleString("de")} Tokens wachsen.`,
    ramUnknown: "Der installierte RAM ist unbekannt; der Plan geht von 8 GiB aus.",
  },
};
