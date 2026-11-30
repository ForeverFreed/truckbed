import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import "./styles/theme.css";
import "./styles/app.css";

const root = document.getElementById("root");
if (!root) throw new Error("#root missing from index.html");

// Pages restore their own scroll position (data loads asynchronously, so the browser's
// automatic restoration would run against a page that isn't tall enough yet).
if ("scrollRestoration" in history) history.scrollRestoration = "manual";

createRoot(root).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
