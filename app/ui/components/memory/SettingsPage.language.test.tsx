// SPDX-License-Identifier: AGPL-3.0-only
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { i18n } from "../../i18n";
import { APP_LOCALE_STORAGE_KEY } from "../../i18n/locales";
import SettingsPage from "./SettingsPage";

const setUiLanguage = vi.hoisted(() => vi.fn(() => Promise.resolve()));

vi.mock("../../lib/theme", () => ({
  useTheme: () => ["system", vi.fn()] as const,
}));

vi.mock("../../lib/tauri", () => ({
  deleteAgent: vi.fn(() => Promise.resolve()),
  detectMcpClients: vi.fn(() => Promise.resolve([])),
  getCaptureStats: vi.fn(() => Promise.resolve({ clipboard: 0, screen: 0 })),
  getRemoteAccessStatus: vi.fn(() => Promise.resolve({ status: "connected", tunnel_url: null, relay_url: null })),
  toggleRemoteAccess: vi.fn(() => Promise.resolve({ status: "off" })),
  getKnowledgePath: vi.fn(() => Promise.resolve("/Users/test/Wenlan/pages")),
  getIndexStatus: vi.fn(() => Promise.resolve({})),
  getOpenIn: vi.fn(() => Promise.resolve(null)),
  githubSignIn: vi.fn().mockResolvedValue({ state: "signed_out" }),
  wenlanAccount: vi.fn().mockResolvedValue({ state: "off", sign_ins: [], computers: [] }),
  getProfile: vi.fn(() => Promise.resolve({
    id: "p1",
    name: "Lucian",
    display_name: "Lucian",
    email: null,
    bio: null,
    avatar_path: null,
    created_at: 0,
  })),
  getTelemetryStatus: vi.fn(() =>
    Promise.resolve({ enabled: false, available: true, pending_operations: 0 }),
  ),
  isRunAtLoginEnabled: vi.fn(() => Promise.resolve(false)),
  listAgents: vi.fn(() => Promise.resolve([])),
  setAvatar: vi.fn(() => Promise.resolve()),
  setRunAtLogin: vi.fn(() => Promise.resolve()),
  setOpenIn: vi.fn(() => Promise.resolve()),
  setTelemetryEnabled: vi.fn((enabled: boolean) =>
    Promise.resolve({ enabled, available: true, pending_operations: 0 }),
  ),
  setSetupCompleted: vi.fn(() => Promise.resolve()),
  setUiLanguage,
  skillsFromLibraryEnabled: vi.fn(() => Promise.resolve(false)),
  weeklyRulesEnabled: vi.fn(() => Promise.resolve(false)),
  setWeeklyRulesEnabled: vi.fn(() => Promise.resolve()),
  removeAvatar: vi.fn(() => Promise.resolve()),
  updateAgent: vi.fn(() => Promise.resolve()),
  updateProfile: vi.fn(() => Promise.resolve()),
}));

vi.mock("./sources/SourcesSection", () => ({
  default: () => <div />,
}));

vi.mock("../ChatImport/ImportFlow", () => ({
  ImportFlow: () => <div />,
}));

vi.mock("./RemoteAccessPanel", () => ({
  RemoteAccessPanel: () => <div />,
}));

vi.mock("../intelligence/IntelligenceSetup", () => ({
  AnthropicFields: () => <div />,
  OnDeviceModelCard: () => <div />,
  useApiKeyStatus: () => ({
    data: { hasAnthropic: false, hasOpenAI: false },
    isLoading: false,
  }),
}));

vi.mock("./settings/sections/DiagnosticsSection", () => ({
  default: () => <div />,
}));

function renderSettingsPage(section: React.ComponentProps<typeof SettingsPage>["section"] = "general") {
  const queryClient = new QueryClient({
    defaultOptions: {
      queries: { retry: false },
      mutations: { retry: false },
    },
  });

  return render(
    <QueryClientProvider client={queryClient}>
      <SettingsPage section={section} onBack={() => {}} onImport={() => {}} />
    </QueryClientProvider>,
  );
}

describe("SettingsPage language selector", () => {
  afterEach(() => vi.unstubAllGlobals());
  beforeEach(async () => {
    window.localStorage.clear();
    await i18n.changeLanguage("en");
  });

  it("shows all supported interface language choices", () => {
    renderSettingsPage();

    expect(screen.getByLabelText("Language")).toHaveValue("system");
    expect(screen.getByRole("option", { name: "System" })).toBeInTheDocument();
    expect(screen.getByRole("option", { name: "English" })).toBeInTheDocument();
    expect(
      screen.getByRole("option", { name: "简体中文" }),
    ).toBeInTheDocument();
    expect(
      screen.getByRole("option", { name: "繁體中文" }),
    ).toBeInTheDocument();
  });

  it("persists language changes and updates the active i18n language", async () => {
    const user = userEvent.setup();
    renderSettingsPage();

    await user.selectOptions(screen.getByLabelText("Language"), "zh-Hant");

    expect(window.localStorage.getItem(APP_LOCALE_STORAGE_KEY)).toBe("zh-Hant");
    expect(i18n.language).toBe("zh-Hant");
  });

  it("shows the owner's web build the app's General, with app-only rows saying so", async () => {
    vi.stubGlobal("__WENLAN_WEB__", true);
    const user = userEvent.setup();
    renderSettingsPage();

    expect(await screen.findByText("Display name")).toBeInTheDocument();
    expect(screen.getByText("Run Wenlan in background at login")).toBeInTheDocument();
    expect(screen.getByText("Share optional usage stats")).toBeInTheDocument();
    expect(await screen.findByText("/Users/test/Wenlan/pages")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Copy" })).toBeInTheDocument();
    // Run at login and the welcome screen need this computer: each shows the
    // terminal command. The photo needs a file picker the browser cannot give
    // the daemon, so that row is left out. The export folder is chosen by
    // typing its path.
    expect(screen.getAllByTestId("settings-web-command").map((node) => node.textContent)).toEqual([
      "To keep Wenlan running after you log in, run wenlan start in a terminal.",
      "To go through setup again, run wenlan setup in a terminal.",
    ]);
    expect(screen.queryByText("Photo")).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Change photo" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Open folder" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Choose folder" })).toBeInTheDocument();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();

    await user.selectOptions(screen.getByLabelText("Language"), "zh-Hant");
    expect(setUiLanguage).toHaveBeenCalledWith("zh-Hant");
  });

  it("tells the owner's web build the terminal command for tools not connected, and shows Web access with a Stop button", async () => {
    vi.stubGlobal("__WENLAN_WEB__", true);
    renderSettingsPage("agents");

    const note = await screen.findByTestId("settings-web-command");
    expect(note.textContent).toBe("To connect the AI tools on this computer, run wenlan setup in a terminal.");
    expect(note.querySelector("code")?.textContent).toBe("wenlan setup");
    expect(screen.queryByText("Open the Wenlan app for this.")).not.toBeInTheDocument();
    expect(await screen.findByText("Web access")).toBeInTheDocument();
    expect(await screen.findByRole("button", { name: "Stop for now" })).toBeInTheDocument();
  });

  it("opens any section on the owner's web build", () => {
    vi.stubGlobal("__WENLAN_WEB__", true);
    renderSettingsPage("experiments");

    expect(screen.getByText(/Turning one off never deletes anything/)).toBeInTheDocument();
    expect(screen.queryByLabelText("Language")).not.toBeInTheDocument();
  });

  it("keeps a team member on General, with only the language row", () => {
    vi.stubGlobal("__WENLAN_WEB__", true);
    window.history.replaceState(null, "", "/app");
    try {
      renderSettingsPage("experiments");

      expect(screen.getByLabelText("Language")).toBeInTheDocument();
      expect(screen.queryByText(/Turning one off never deletes anything/)).not.toBeInTheDocument();
      expect(screen.queryByText("Run Wenlan in background at login")).not.toBeInTheDocument();
    } finally {
      window.history.replaceState(null, "", "/");
    }
  });
});
