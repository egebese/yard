import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { installTips } from "./lib/ui";
import "./style.css";

// Without the app around it (a browser on the dev server), a stand-in answers as the main process would.
// Imported on demand and not at the top: the condition is known when building, so a build leaves the stand-in out.
if (import.meta.env.DEV && !("yard" in window)) await (await import("./mock/install")).install();

// The window's own buttons sit over the top left corner on a Mac; the header leaves them room.
document.documentElement.classList.toggle("mac", navigator.userAgent.includes("Mac"));
installTips();
createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
