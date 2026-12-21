import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { StrictMode, useEffect, useState } from "react";
import { createRoot } from "react-dom/client";
import { readStoredLanguage, resolveLanguage, systemLanguages } from "../i18n";
import { de, en } from "../i18n/messages/dot";
import { isDotState, type DotState } from "../lib/dot";
import { Dot } from "./Dot";
import "./dot.css";

/** Event the backend sends to this window only (`features/dot`). */
const DOT_EVENT = "sky://dot";

function DotApp() {
  const [state, setState] = useState<DotState>("idle");
  // Same origin as the chat window: its mirrored language choice is readable here.
  const lang = resolveLanguage(readStoredLanguage(typeof localStorage === "undefined" ? null : localStorage) ?? "system", systemLanguages());

  useEffect(() => {
    let live = true;
    const unlisten = listen<unknown>(DOT_EVENT, (e) => {
      if (isDotState(e.payload)) setState(e.payload);
    });
    invoke<unknown>("dot_state")
      .then((s) => {
        if (live && isDotState(s)) setState(s);
      })
      .catch(() => undefined);
    return () => {
      live = false;
      void unlisten.then((stop) => {
        stop();
      });
    };
  }, []);

  useEffect(() => {
    document.documentElement.lang = lang;
  }, [lang]);

  return <Dot state={state} strings={lang === "de" ? de : en} onActivate={() => void invoke("dot_activate").catch(() => undefined)} />;
}

const root = document.getElementById("dot");
if (root) {
  createRoot(root).render(
    <StrictMode>
      <DotApp />
    </StrictMode>,
  );
}
