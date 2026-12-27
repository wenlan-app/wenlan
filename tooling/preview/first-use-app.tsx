// SPDX-License-Identifier: AGPL-3.0-only
// Actual Main/FirstUseGuide components with the existing isolated Tauri test runtime.
import React from "react";
import { createRoot } from "react-dom/client";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { AppToaster } from "../../app/ui/components/AppToaster";
import Main from "../../app/ui/components/memory/Main";
import { initializeI18n } from "../../app/ui/i18n";
import "../../app/ui/index.css";
import { setExampleWikiActive } from "../../app/ui/lib/exampleWiki/mode";
const params = new URLSearchParams(location.search);
const locale = params.get("locale") ?? "zh-Hant";
const theme = params.get("theme") === "dark" ? "dark" : "light";
document.documentElement.dataset.theme = theme;
document.documentElement.lang = locale;
// `example=1` opens the example wiki.
if (params.get("example")) setExampleWikiActive(true);
const client = new QueryClient({ defaultOptions: { queries: { retry: false, refetchOnWindowFocus: false } } });
void initializeI18n(undefined, { storage: { getItem: () => locale, setItem: () => {} }, systemLanguages: [locale] }).then(() => {
  // `view=import` opens straight on the Import page, for the import finish states.
  // `view=sources` opens the Sources library and `view=settings-sources`
  // Settings → Sources, for the folder import's finish.
  const view = params.get("view");
  const initialView = view === "import" ? { kind: "import" as const }
    : view === "sources" ? { kind: "sources" as const }
      : view === "settings-sources" ? { kind: "settings" as const, section: "sources" as const }
        : undefined;
  createRoot(document.getElementById("root")!).render(<React.StrictMode><QueryClientProvider client={client}><Main initialView={initialView} /><AppToaster /></QueryClientProvider></React.StrictMode>);
});
