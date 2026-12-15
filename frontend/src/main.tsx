import React from "react";
import ReactDOM from "react-dom/client";
import "./styles/tokens.css";
import "./styles/cockpit.css";
import "./styles/phase3.css";
import "./styles/phase4.css";
import "./styles/overview-core.css";
import { App } from "./App";

// Apply initial optical theme synchronously before first React paint so Paper
// never flashes Obsidian or catches nav/button transitions mid-fade.
(() => {
  try {
    const qsTheme = new URLSearchParams(window.location.search).get("theme");
    if (qsTheme === "obsidian" || qsTheme === "paper") {
      document.documentElement.setAttribute("data-theme", qsTheme);
      return;
    }
    if (qsTheme === "dim") {
      document.documentElement.setAttribute("data-theme", "obsidian");
      return;
    }
    const raw = window.localStorage.getItem("jarvis.cockpit.config.v1");
    if (raw) {
      const parsed = JSON.parse(raw) as { theme?: string };
      if (parsed.theme === "paper") {
        document.documentElement.setAttribute("data-theme", "paper");
        return;
      }
    }
  } catch {
    // Ignore storage/URL access errors
  }
  document.documentElement.setAttribute("data-theme", "obsidian");
})();

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>
);
