// SPDX-License-Identifier: AGPL-3.0-only
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { open as openExternal } from "@tauri-apps/plugin-shell";
import { i18n } from "../../../../i18n";
import {
  clipboardWrite,
  connectFolderToGithub,
  githubSignIn,
  githubSignInCheck,
  githubSignInStart,
  githubSignOut,
  listFoldersOnGithub,
  listLinkedVaults,
  syncFolderWithGithub,
  type GithubFolderStatus,
  type GithubSignIn,
  type LinkedVaults,
} from "../../../../lib/tauri";
import GithubFolders from "./GithubFolders";

vi.mock("../../../../lib/tauri", () => ({
  clipboardWrite: vi.fn(() => Promise.resolve()),
  connectFolderToGithub: vi.fn(),
  daemonErrorMessage: (error: unknown) => (error instanceof Error ? error.message : null),
  githubSignIn: vi.fn(),
  githubSignInCheck: vi.fn(),
  githubSignInStart: vi.fn(),
  githubSignOut: vi.fn(),
  listFoldersOnGithub: vi.fn(),
  listLinkedVaults: vi.fn(),
  syncFolderWithGithub: vi.fn(),
}));
vi.mock("@tauri-apps/plugin-shell", () => ({ open: vi.fn(() => Promise.resolve()) }));

const PATH = "/Users/me/journal";
const SIGNED_IN: GithubSignIn = { state: "signed_in", login: "alex" };
const WAITING: GithubSignIn = {
  state: "waiting", code: "WDJB-MJHT", open: "https://github.com/login/device", check_every: 1,
};

function vaults(github?: Partial<GithubFolderStatus>): LinkedVaults {
  return {
    vaults: [{
      path: PATH,
      folder: "Journal",
      ...(github ? { github: { repository: "alex/journal", state: "synced", ...github } } : {}),
    }],
  };
}

function show() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(<QueryClientProvider client={client}><GithubFolders /></QueryClientProvider>);
}

/** What the daemon says the folder is now, whichever call asks. */
function folderIs(github?: Partial<GithubFolderStatus>) {
  vi.mocked(listLinkedVaults).mockResolvedValue(vaults(github));
  vi.mocked(syncFolderWithGithub).mockResolvedValue(vaults(github));
}

beforeEach(async () => {
  Object.defineProperty(HTMLDialogElement.prototype, "showModal", { configurable: true, value(this: HTMLDialogElement) { this.open = true; } });
  Object.defineProperty(HTMLDialogElement.prototype, "close", { configurable: true, value(this: HTMLDialogElement) { this.open = false; } });
  await i18n.changeLanguage("en");
  vi.mocked(listFoldersOnGithub).mockResolvedValue([{ path: PATH, repository: "alex/journal" }]);
  vi.mocked(connectFolderToGithub).mockResolvedValue(vaults());
  vi.mocked(githubSignIn).mockResolvedValue(SIGNED_IN);
  folderIs();
});
afterEach(() => {
  vi.useRealTimers();
  vi.clearAllMocks();
});

describe("GithubFolders", () => {
  it("shows nothing when no linked folder is on GitHub and nobody is signed in", async () => {
    vi.mocked(listFoldersOnGithub).mockResolvedValue([]);
    vi.mocked(githubSignIn).mockResolvedValue({ state: "signed_out" });
    const { container } = show();
    await waitFor(() => expect(githubSignIn).toHaveBeenCalled());
    await act(async () => {});
    expect(container).toBeEmptyDOMElement();
  });

  it("UX-SIGN-7 ux_sign_7_connect_shows_one_step_at_a_time: what is sent, then the short code, then Synced", async () => {
    vi.mocked(githubSignIn).mockResolvedValue({ state: "signed_out" });
    vi.mocked(githubSignInStart).mockResolvedValue(WAITING);
    vi.mocked(githubSignInCheck).mockResolvedValueOnce(WAITING).mockResolvedValue(SIGNED_IN);
    show();
    fireEvent.click(await screen.findByRole("button", { name: "Connect Journal to GitHub" }));
    expect(screen.getByRole("heading", { name: "Journal in GitHub" })).toBeVisible();
    expect(screen.getByText("Your pages and attachments, AI edits too")).toBeVisible();
    expect(connectFolderToGithub).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "Continue" }));
    expect(await screen.findByText("WDJB-MJHT")).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "Copy and open GitHub" }));
    await waitFor(() => expect(openExternal).toHaveBeenCalledWith("https://github.com/login/device"));
    expect(clipboardWrite).toHaveBeenCalledWith("WDJB-MJHT");
    expect(connectFolderToGithub).not.toHaveBeenCalled();

    folderIs({ state: "synced" });
    vi.mocked(githubSignIn).mockResolvedValue(SIGNED_IN);
    await waitFor(() => expect(connectFolderToGithub).toHaveBeenCalledWith(PATH, true), { timeout: 4000 });
    expect(await screen.findByText("Synced")).toBeVisible();
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getByText("Signed in as alex")).toBeVisible();
  });

  it("UX-SIGN-1: a code that ran out offers a new one", async () => {
    vi.mocked(githubSignIn).mockResolvedValue({ state: "signed_out" });
    vi.mocked(githubSignInStart).mockResolvedValue(WAITING);
    vi.mocked(githubSignInCheck).mockResolvedValue({ state: "signed_out", problem: "code_expired" });
    show();
    fireEvent.click(await screen.findByRole("button", { name: "Connect Journal to GitHub" }));
    fireEvent.click(screen.getByRole("button", { name: "Continue" }));
    expect(await screen.findByRole("heading", { name: "That code ran out" }, { timeout: 4000 })).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "Get a new code" }));
    expect(await screen.findByText("WDJB-MJHT")).toBeVisible();
    expect(githubSignInStart).toHaveBeenCalledTimes(2);
  });

  it("UX-SIGN-7: asks to pick the repository on GitHub when Wenlan may not use it yet", async () => {
    show();
    fireEvent.click(await screen.findByRole("button", { name: "Connect Journal to GitHub" }));
    folderIs({ state: "stopped", problem: { why: "not_allowed" } });
    fireEvent.click(screen.getByRole("button", { name: "Continue" }));
    expect(await screen.findByText("On GitHub, pick just this one")).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "Open GitHub" }));
    expect(openExternal).toHaveBeenCalledWith(expect.stringContaining("github.com/apps/"));
    // Closed before it was picked: the row leads back to the same step.
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    fireEvent.click(await screen.findByRole("button", { name: "Allow on GitHub" }));
    expect(screen.getByText("On GitHub, pick just this one")).toBeVisible();
  });

  it("UX-SIGN-4: says why it stopped, and deletes many files only after a yes", async () => {
    folderIs({ state: "stopped", problem: { why: "many_gone", count: 12, on_github: false } });
    show();
    expect(await screen.findByText("12 files are gone here. They're still on GitHub.")).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "Delete on GitHub too…" }));
    expect(screen.getByText("Delete 12 files on GitHub too?")).toBeVisible();
    expect(syncFolderWithGithub).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(syncFolderWithGithub).not.toHaveBeenCalled();

    // Many went on GitHub too: that takes a yes of its own, and keeps the first.
    folderIs({ state: "stopped", problem: { why: "many_gone", count: 30, on_github: true } });
    fireEvent.click(screen.getByRole("button", { name: "Delete on GitHub too…" }));
    fireEvent.click(screen.getByRole("button", { name: "Delete" }));
    await waitFor(() => expect(syncFolderWithGithub).toHaveBeenLastCalledWith(PATH, { on_github: 12 }));
    fireEvent.click(await screen.findByRole("button", { name: "Delete here too…" }));
    expect(screen.getByText("Delete 30 files from this folder too?")).toBeVisible();
    folderIs({ state: "synced" });
    fireEvent.click(screen.getByRole("button", { name: "Delete" }));
    await waitFor(() => expect(syncFolderWithGithub).toHaveBeenLastCalledWith(PATH, { on_github: 12, in_folder: 30 }));
    expect(await screen.findByText("Synced")).toBeVisible();
  });

  it("UX-SIGN-4: a no to one side forgets the yes to the other", async () => {
    folderIs({ state: "stopped", problem: { why: "many_gone", count: 12, on_github: false } });
    show();
    const remove = await screen.findByRole("button", { name: "Delete on GitHub too…" });
    folderIs({ state: "stopped", problem: { why: "many_gone", count: 30, on_github: true } });
    fireEvent.click(remove);
    fireEvent.click(screen.getByRole("button", { name: "Delete" }));
    fireEvent.click(await screen.findByRole("button", { name: "Delete here too…" }));
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    fireEvent.click(await screen.findByRole("button", { name: "Delete here too…" }));
    fireEvent.click(screen.getByRole("button", { name: "Delete" }));
    await waitFor(() => expect(syncFolderWithGithub).toHaveBeenLastCalledWith(PATH, { in_folder: 30 }));
  });

  it("UX-SIGN-1: a code that is gone without a reason, after a restart, offers a new one", async () => {
    vi.mocked(githubSignIn).mockResolvedValue({ state: "signed_out" });
    vi.mocked(githubSignInStart).mockResolvedValue(WAITING);
    vi.mocked(githubSignInCheck)
      .mockRejectedValueOnce(new Error("The GitHub sign-in could not be saved: disk full"))
      .mockResolvedValue({ state: "signed_out" });
    show();
    fireEvent.click(await screen.findByRole("button", { name: "Connect Journal to GitHub" }));
    fireEvent.click(screen.getByRole("button", { name: "Continue" }));
    expect(await screen.findByText(/could not be saved: disk full/, undefined, { timeout: 4000 })).toBeVisible();
    fireEvent.click(await screen.findByRole("button", { name: "Get a new code" }, { timeout: 4000 }));
    expect(await screen.findByText("WDJB-MJHT")).toBeVisible();
  });

  it("UX-SIGN-7: connecting that fails after the sign-in can be tried again", async () => {
    vi.mocked(githubSignIn).mockResolvedValue({ state: "signed_out" });
    vi.mocked(githubSignInStart).mockResolvedValue(WAITING);
    vi.mocked(githubSignInCheck).mockResolvedValue(SIGNED_IN);
    vi.mocked(connectFolderToGithub).mockRejectedValueOnce(new Error("folder_is_not_on_github"));
    show();
    fireEvent.click(await screen.findByRole("button", { name: "Connect Journal to GitHub" }));
    fireEvent.click(screen.getByRole("button", { name: "Continue" }));
    expect(await screen.findByText("That didn't work. Try again.", undefined, { timeout: 4000 })).toBeVisible();
    vi.mocked(githubSignIn).mockResolvedValue(SIGNED_IN);
    folderIs({ state: "synced" });
    fireEvent.click(screen.getByRole("button", { name: "Continue" }));
    expect(await screen.findByText("Synced")).toBeVisible();
    expect(githubSignInStart).toHaveBeenCalledTimes(1);
  });

  it("says where to go when the browser does not open", async () => {
    vi.mocked(githubSignIn).mockResolvedValue({ state: "signed_out" });
    vi.mocked(githubSignInStart).mockResolvedValue(WAITING);
    vi.mocked(githubSignInCheck).mockResolvedValue(WAITING);
    vi.mocked(openExternal).mockRejectedValueOnce(new Error("no browser"));
    show();
    fireEvent.click(await screen.findByRole("button", { name: "Connect Journal to GitHub" }));
    fireEvent.click(screen.getByRole("button", { name: "Continue" }));
    await screen.findByText("WDJB-MJHT");
    fireEvent.click(screen.getByRole("button", { name: "Copy and open GitHub" }));
    expect(await screen.findByText("Didn't open? Go to github.com/login/device")).toBeVisible();
  });

  it("keeps the address up while it looks whether the repository was picked", async () => {
    folderIs({ state: "stopped", problem: { why: "not_allowed" } });
    vi.mocked(openExternal).mockRejectedValueOnce(new Error("no browser"));
    show();
    fireEvent.click(await screen.findByRole("button", { name: "Allow on GitHub" }));
    fireEvent.click(screen.getByRole("button", { name: "Open GitHub" }));
    const address = /Go to github\.com\/apps\//;
    expect(await screen.findByText(address)).toBeVisible();
    await waitFor(() => expect(syncFolderWithGithub).toHaveBeenCalled(), { timeout: 7000 });
    expect(screen.getByText(address)).toBeVisible();
  }, 10_000);

  it("a stop that fails says so on that folder, also when the sign-in cannot be read", async () => {
    folderIs({});
    vi.mocked(githubSignIn).mockRejectedValue(new Error("no"));
    vi.mocked(connectFolderToGithub).mockRejectedValue(new Error("no"));
    show();
    fireEvent.click(await screen.findByRole("button", { name: "Stop syncing Journal" }));
    expect(await screen.findByText("That didn't work. Try again.")).toBeVisible();
  });

  it("UX-SIGN-5: names the second versions it kept", async () => {
    folderIs({ kept_both: ["plan (other version, 2026-12-27).md"] });
    show();
    expect(await screen.findByText(/both versions are kept: plan \(other version, 2026-12-27\)\.md/)).toBeVisible();
  });

  it("UX-SIGN-7: asks to sign in again once, not on every folder", async () => {
    vi.mocked(githubSignIn).mockResolvedValue({ state: "sign_in_again", login: "alex" });
    vi.mocked(githubSignInStart).mockResolvedValue(WAITING);
    folderIs({ state: "stopped", problem: { why: "sign_in_again" } });
    show();
    fireEvent.click(await screen.findByRole("button", { name: "Sign in again" }));
    expect(screen.getByText("Paused")).toBeInTheDocument();
    expect(await screen.findByText("WDJB-MJHT")).toBeVisible();
    // Signed in again: the folder is looked at without another press.
    folderIs({ state: "synced" });
    vi.mocked(githubSignIn).mockResolvedValue(SIGNED_IN);
    vi.mocked(githubSignInCheck).mockResolvedValue(SIGNED_IN);
    await waitFor(() => expect(syncFolderWithGithub).toHaveBeenCalledWith(PATH), { timeout: 4000 });
    expect(await screen.findByText("Synced")).toBeVisible();
  });

  it("stops a folder and signs out with one press each", async () => {
    folderIs({});
    vi.mocked(githubSignOut).mockResolvedValue({ state: "signed_out" });
    show();
    fireEvent.click(await screen.findByRole("button", { name: "Stop syncing Journal" }));
    await waitFor(() => expect(connectFolderToGithub).toHaveBeenCalledWith(PATH, false));
    fireEvent.click(screen.getByRole("button", { name: "Sign out" }));
    await waitFor(() => expect(githubSignOut).toHaveBeenCalled());
  });

  it("says so in general words when a newer Wenlan gives a reason it does not know", async () => {
    folderIs({ state: "stopped", problem: { why: "something_new" } });
    show();
    expect(await screen.findByText("Wenlan can't sync this folder now.")).toBeVisible();
    expect(screen.getByRole("button", { name: "Try again" })).toBeVisible();
  });
});
