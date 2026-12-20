import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./lab.css";
import { Lab } from "./Lab";

const root = document.getElementById("root");
if (!root) throw new Error("#root element missing");
createRoot(root).render(
  <StrictMode>
    <Lab />
  </StrictMode>,
);
