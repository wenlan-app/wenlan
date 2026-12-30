// SPDX-License-Identifier: AGPL-3.0-only
import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, within } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { i18n } from "../../i18n";
import { wenlanAccount } from "../../lib/tauri";
import SettingsPage from "./SettingsPage";
import SettingsSidebar from "./settings/SettingsSidebar";

vi.mock("@tauri-apps/api/app", () => ({ getVersion: vi.fn(() => new Promise(() => {})) }));
vi.mock("@tauri-apps/plugin-shell", () => ({ open: vi.fn() }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));
vi.mock("../../lib/theme", () => ({
  useTheme: () => ["system", vi.fn()] as const,
}));
vi.mock("../../lib/tauri", () => ({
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

function renderPage() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <SettingsSidebar hidden={false} mode="labels" active="account" onSelect={() => {}} />
      <SettingsPage section="account" onBack={() => {}} onImport={() => {}} />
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

  it("UX-SIGN-17 ux_sign_17_settings_has_sync_and_no_sign_in_before_accounts_work", async () => {
    vi.mocked(wenlanAccount).mockResolvedValue({ state: "off", sign_ins: [], computers: [] });
    renderPage();
    expect(within(screen.getByRole("banner")).getByRole("heading", { name: "Sync" })).toBeInTheDocument();
    expect(await screen.findByText("Sync to other computers and phone")).toBeInTheDocument();
    expect(sections()).toEqual(["General", "Appearance", "Intelligence", "Diagnostics", "Connections", "Sync", "Sources", "Memories", "Team", "Experiments"]);
    expect(document.body).not.toHaveTextContent(/sign in|github|account/i);
  });
});
