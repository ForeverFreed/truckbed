import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./i18n";
import "./styles/base.css";
import { App } from "./App";
import { initAnnouncer } from "./lib/announce";
import { initChunkErrors } from "./lib/chunkErrors";
import { initPressFeedback } from "./lib/pressFeedback";
import { initSpatialNav } from "./lib/spatialNav";
import { initTheme } from "./lib/theme";
import { initTvLayout } from "./lib/tv";
import { initShellSafeArea } from "./platform";

// The theme, 10-foot mode and remote navigation are set up before the first paint (DESIGN.md §4.2, §12.4).
initTheme();
initTvLayout();
initSpatialNav();
initAnnouncer();
initShellSafeArea();
initPressFeedback();
initChunkErrors();

const root = document.getElementById("root");
if (!root) throw new Error("#root missing from index.html");

createRoot(root).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
