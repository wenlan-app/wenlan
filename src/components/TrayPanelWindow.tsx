// SPDX-License-Identifier: AGPL-3.0-only
import { useEffect } from "react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { initializeI18n } from "../i18n";
import { applyTheme } from "../lib/theme";
import { initializeWebI18n } from "../web/language";
import { isWebBuild } from "../web/runtime";
import { listenForTrayPanelOpened } from "../web/trayHost";
import TrayPanel, { TRAY_PANEL_OPENED_EVENT } from "./TrayPanel";

const queryClient = new QueryClient({
  defaultOptions: { queries: { retry: false, refetchOnWindowFocus: false } },
});

export default function TrayPanelWindow() {
  // The webview lives on while hidden, and the user may have changed the
  // theme or the language in the main window since it last opened.
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    const listening = listenForTrayPanelOpened(TRAY_PANEL_OPENED_EVENT, () => {
      applyTheme();
      if (isWebBuild()) void initializeWebI18n();
      else void initializeI18n();
    });
    void listening.then((stopListening) => {
      if (disposed) {
        stopListening();
        return;
      }
      unlisten = stopListening;
    });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  return (
    <QueryClientProvider client={queryClient}>
      <TrayPanel />
    </QueryClientProvider>
  );
}
