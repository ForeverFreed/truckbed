import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./i18n";
import "./styles/base.css";
import { App } from "./App";
import { initPressFeedback } from "./lib/pressFeedback";
import { initSpatialNav } from "./lib/spatialNav";
import { initTvLayout } from "./lib/tv";
import { initShellSafeArea } from "./platform";

// 10-foot mode and remote navigation are set up before the first paint (DESIGN.md §12.4).
initTvLayout();
initSpatialNav();
initShellSafeArea();
initPressFeedback();

const root = document.getElementById("root");
if (!root) throw new Error("#root missing from index.html");

createRoot(root).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
