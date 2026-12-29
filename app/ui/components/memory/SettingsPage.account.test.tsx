// SPDX-License-Identifier: AGPL-3.0-only
import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, within } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { i18n } from "../../i18n";
import SettingsPage from "./SettingsPage";
import SettingsSidebar, { SETTINGS_GROUPS } from "./settings/SettingsSidebar";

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
  wenlanAccount: vi.fn(() => Promise.resolve({ state: "off", sign_ins: [], computers: [] })),
  listFoldersOnGithub: vi.fn(() => Promise.resolve([])),
  listLinkedVaults: vi.fn(() => Promise.resolve({ vaults: [] })),
  githubSignIn: vi.fn(() => Promise.resolve({ state: "signed_out" })),
}));

function renderPage() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <SettingsPage section="account" onBack={() => {}} onImport={() => {}} />
    </QueryClientProvider>,
  );
}

describe("Settings > Account", () => {
  beforeEach(async () => {
    await i18n.changeLanguage("en");
  });

  it("shows the title, the way to sign in, and the cloud folder", async () => {
    renderPage();
    expect(within(screen.getByRole("banner")).getByRole("heading", { name: "Account" })).toBeInTheDocument();
    expect(await screen.findByRole("button", { name: "Sign in" })).toBeInTheDocument();
    expect(await screen.findByText("Or keep it in Google Drive or iCloud")).toBeInTheDocument();
  });

  it("comes first in the sidebar", () => {
    expect(SETTINGS_GROUPS[0].id).toBe("account");
    render(<SettingsSidebar hidden={false} mode="labels" active="account" onSelect={() => {}} />);
    expect(screen.getByRole("button", { name: "Account" })).toHaveAttribute("data-active", "true");
  });
});
