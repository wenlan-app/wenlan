// SPDX-License-Identifier: AGPL-3.0-only
import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, within } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { i18n } from "../../i18n";
import { getAboutYou, wenlanAccount } from "../../lib/tauri";
import SettingsPage from "./SettingsPage";
import SettingsSidebar from "./settings/SettingsSidebar";

vi.mock("@tauri-apps/api/app", () => ({ getVersion: vi.fn(() => new Promise(() => {})) }));
vi.mock("@tauri-apps/plugin-shell", () => ({ open: vi.fn() }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));
vi.mock("../../lib/theme", () => ({
  useTheme: () => ["system", vi.fn()] as const,
}));
vi.mock("./settings/sections/GeneralSection", () => ({ default: () => <div>General settings</div> }));
vi.mock("../../lib/tauri", () => ({
  getAboutYou: vi.fn(),
  listShares: vi.fn(() => Promise.resolve([])),
  lookInSharedFolder: vi.fn(),
  revealSharedFolder: vi.fn(() => Promise.resolve()),
  shareLibrary: vi.fn(),
  stopSharingLibrary: vi.fn(),
  setLibraryMainDevice: vi.fn(),
  libraryOnGithub: vi.fn(() => Promise.resolve({ create: "", allow: "" })),
  wenlanAccount: vi.fn(() => Promise.resolve({ state: "signed_out", sign_ins: [], computers: [] })),
  listFoldersOnGithub: vi.fn(() => Promise.resolve([])),
  listLinkedVaults: vi.fn(() => Promise.resolve({ vaults: [] })),
  githubSignIn: vi.fn(() => Promise.resolve({ state: "signed_out" })),
}));

function renderPage(section: "account" | "about-you" = "account", ownLibrary = true) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <SettingsSidebar hidden={false} mode="labels" active={section} ownLibrary={ownLibrary} onSelect={() => {}} />
      <SettingsPage section={section} ownLibrary={ownLibrary} onBack={() => {}} onImport={() => {}} />
    </QueryClientProvider>,
  );
}
const sections = () => within(screen.getByRole("navigation", { name: "Settings" })).getAllByRole("button").map((button) => button.getAttribute("aria-label"));

describe("Settings > Account", () => {
  beforeEach(async () => {
    await i18n.changeLanguage("en");
  });

  it("shows the title, the way to sign in, and the cloud folder", async () => {
    renderPage();
    expect(await within(screen.getByRole("banner")).findByRole("heading", { name: "Account" })).toBeInTheDocument();
    expect(await screen.findByRole("button", { name: "Sign in" })).toBeInTheDocument();
    expect(await screen.findByText("Or keep it in Google Drive or iCloud")).toBeInTheDocument();
  });

  it("comes first in the sidebar", async () => {
    renderPage();
    expect(await screen.findByRole("button", { name: "Account" })).toHaveAttribute("data-active", "true");
    expect(sections()[0]).toBe("Account");
  });

  it("UX-YOU-4 ux_you_4_about_you_is_in_settings_right_under_account", async () => {
    vi.mocked(getAboutYou).mockResolvedValue({ text: "- Lives in Lyon", version: "v1", lines: ["Lives in Lyon"] });
    const view = renderPage("about-you");
    await screen.findByRole("button", { name: "Account" });
    expect(sections().slice(0, 2)).toEqual(["Account", "About you"]);
    expect(screen.getAllByRole("heading", { name: "About you" })).toHaveLength(1);
    expect(await screen.findByText("Only you and your AI tools. Never shared with a team.")).toBeInTheDocument();
    view.unmount();
    // A team's library or the example has none, also when the address asks for it.
    renderPage("about-you", false);
    expect(sections()).not.toContain("About you");
    expect(screen.getByText("General settings")).toBeInTheDocument();
    expect(screen.queryByText("Only you and your AI tools. Never shared with a team.")).toBeNull();
  });

  it("UX-SIGN-17 ux_sign_17_settings_has_sync_and_no_sign_in_before_accounts_work", async () => {
    vi.mocked(wenlanAccount).mockResolvedValue({ state: "off", sign_ins: [], computers: [] });
    renderPage();
    expect(within(screen.getByRole("banner")).getByRole("heading", { name: "Sync" })).toBeInTheDocument();
    expect(await screen.findByText("Sync to other computers and phone")).toBeInTheDocument();
    expect(sections()).toEqual(["About you", "General", "Appearance", "Intelligence", "Diagnostics", "Connections", "Sync", "Sources", "Memories", "Team", "Experiments"]);
    expect(document.body).not.toHaveTextContent(/sign in|github|account/i);
  });
});
