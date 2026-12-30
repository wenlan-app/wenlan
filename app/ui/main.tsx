// SPDX-License-Identifier: AGPL-3.0-only
import React from "react";
import ReactDOM from "react-dom/client";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import App from "./App";
import ToastOverlay from "./components/ToastOverlay";
import QuickCaptureWindow from "./components/QuickCaptureWindow";
import TrayPanelWindow from "./components/TrayPanelWindow";
import { initializeI18n } from "./i18n";
import { applyTheme } from "./lib/theme";
import { refuseStrayFileDrops } from "./lib/fileDropGuard";
import { recoverFromRestart } from "./lib/recoverFromRestart";
import { getDaemonVersion, listPages } from "./lib/tauri";
import { pagesKeepUp } from "./lib/pagesKeepUp";
import "./devTools";
import "./index.css";
import { isWebBuild } from "./web/runtime";
import { initializeWebI18n } from "./web/language";
import { isTeamMemberMode } from "./web/team";
import { isTrayHost } from "./web/trayHost";

// Apply theme before first render to prevent flash
applyTheme();
refuseStrayFileDrops();

void bootstrap().catch((error: unknown) => {
  console.error("[bootstrap] failed to initialize the Wenlan UI", error);
  document.documentElement.dataset.bootstrapFailed = "true";
});

async function bootstrap() {
  if (isWebBuild()) await initializeWebI18n();
  else await initializeI18n();

  const isToast = !isWebBuild() && window.location.hash === "#toast";
  const isQuickCapture = !isWebBuild() && window.location.hash === "#quick-capture";
  const isTrayPanel = window.location.hash === "#tray-panel" && (!isWebBuild() || isTrayHost());

  if (isToast) {
    // No StrictMode for the toast overlay — its double-mount behavior causes
    // Tauri event listener registration races in the hidden webview window.
    ReactDOM.createRoot(document.getElementById("root")!).render(
      <ToastOverlay />,
    );
  } else if (isQuickCapture) {
    ReactDOM.createRoot(document.getElementById("root")!).render(
      <React.StrictMode>
        <QuickCaptureWindow />
      </React.StrictMode>,
    );
  } else if (isTrayPanel) {
    ReactDOM.createRoot(document.getElementById("root")!).render(
      <React.StrictMode>
        <TrayPanelWindow />
      </React.StrictMode>,
    );
  } else {
    const queryClient = new QueryClient({
      defaultOptions: {
        queries: {
          retry: false,
          refetchOnWindowFocus: false,
        },
      },
    });
    // A team member's page is served by the team, not by this computer's Wenlan.
    if (!isTeamMemberMode()) {
      recoverFromRestart(queryClient, getDaemonVersion);
      pagesKeepUp(queryClient, async (status) => (await listPages(status, undefined, 1, 0))[0]);
    }

    ReactDOM.createRoot(document.getElementById("root")!).render(
      <React.StrictMode>
        <QueryClientProvider client={queryClient}>
          <App />
        </QueryClientProvider>
      </React.StrictMode>,
    );
  }
}
