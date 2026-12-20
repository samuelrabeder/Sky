import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import App from "./App";
import { installDropGuard } from "./lib/drop";
import { installProductionGuards } from "./lib/guards";
import { applyTheme, readStoredTheme } from "./lib/theme";
import "./styles.css";

const root = document.getElementById("root");
if (!root) throw new Error("#root element missing");

// Apply the mirrored theme before the first render so a dark theme does not flash light. The
// settings store stays the source of truth: App re-applies and re-mirrors it once loaded.
applyTheme(document.documentElement, readStoredTheme(typeof localStorage === "undefined" ? null : localStorage) ?? "system");

if (!import.meta.env.DEV) installProductionGuards();
// A file dropped outside the composer must never make the WebView navigate to it.
installDropGuard();

createRoot(root).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
