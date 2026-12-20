import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { applyTheme, readStoredTheme } from "../../lib/theme";
import { installBackend } from "./backend";
import "../../styles.css";

// Test entry point (harness.html): the real, unmodified App against a scripted fake backend.
// It mirrors src/main.tsx except that the Tauri IPC is replaced before App is loaded.
installBackend();

const root = document.getElementById("root");
if (!root) throw new Error("#root element missing");

applyTheme(document.documentElement, readStoredTheme(typeof localStorage === "undefined" ? null : localStorage) ?? "system");

// Loaded after the fake IPC exists, so nothing in App can see a missing backend.
const { default: App } = await import("../../App");

createRoot(root).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
