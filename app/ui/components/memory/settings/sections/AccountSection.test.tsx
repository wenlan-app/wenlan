// SPDX-License-Identifier: AGPL-3.0-only
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { open as openExternal } from "@tauri-apps/plugin-shell";
import { i18n } from "../../../../i18n";
import {
  deleteAccount,
  githubSignIn,
  githubSignInCheck,
  githubSignInStart,
  githubSignOut,
  keepLibraryOnGithub,
  libraryOnGithub,
  listShares,
  removeAccountComputer,
  setLibraryMainDevice,
  stopSharingLibrary,
  syncLibraryWithGithub,
  wenlanAccount,
  type GithubSignIn,
  type LibraryOnGithub,
  type SharedStatus,
  type WenlanAccount,
} from "../../../../lib/tauri";
import AccountSection from "./AccountSection";

vi.mock("../../../../lib/tauri", () => ({
  clipboardWrite: vi.fn(() => Promise.resolve()),
  daemonErrorMessage: (error: unknown) => (error instanceof Error ? error.message : null),
  deleteAccount: vi.fn(),
  githubSignIn: vi.fn(),
  githubSignInCheck: vi.fn(),
  githubSignInStart: vi.fn(),
  githubSignOut: vi.fn(),
  keepLibraryOnGithub: vi.fn(),
  libraryOnGithub: vi.fn(),
  listFoldersOnGithub: vi.fn(() => Promise.resolve([])),
  listLinkedVaults: vi.fn(() => Promise.resolve({ vaults: [] })),
  listShares: vi.fn(),
  removeAccountComputer: vi.fn(),
  setLibraryMainDevice: vi.fn(),
  stopSharingLibrary: vi.fn(() => Promise.resolve()),
  syncLibraryWithGithub: vi.fn(),
  wenlanAccount: vi.fn(),
}));
vi.mock("@tauri-apps/plugin-shell", () => ({ open: vi.fn(() => Promise.resolve()) }));

const SIGNED_IN: GithubSignIn = { state: "signed_in", login: "alex", name: "Alex Kim", picture: "data:image/png;base64,AA==" };
const WAITING: GithubSignIn = { state: "waiting", code: "WDJB-MJHT", open: "https://github.com/login/device", check_every: 1 };
const PAGES = { create: "https://github.com/new?name=wenlan", allow: "https://github.com/apps/wenlan-app/installations/new" };
const NOT_KEPT: LibraryOnGithub = { ...PAGES, suggested: "alex/wenlan" };
const KEPT: LibraryOnGithub = { ...NOT_KEPT, library: { repository: "alex/wenlan", state: "synced" } };
const NO_ACCOUNT: WenlanAccount = { state: "off", sign_ins: [], computers: [] };
const ACCOUNT: WenlanAccount = {
  state: "signed_in",
  sign_ins: [{ provider: "github", login: "alex" }],
  library: "github:alex/wenlan",
  computers: [
    { id: "d2", name: "Windows PC", here: false, seen_at: 1 },
    { id: "d1", name: "MacBook", here: true, seen_at: 2 },
  ],
};
const SHARE: SharedStatus = {
  kind: "library", target: "library", folder: "/data/github-library/alex/wenlan", member_id: "me", member_name: "Me", members: [],
  devices: [{ id: "d1", name: "MacBook" }, { id: "d2", name: "Windows PC" }], main_device: "d1", this_device: "d1",
};

function show() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(<QueryClientProvider client={client}><AccountSection /></QueryClientProvider>);
}
const press = (name: string | RegExp) => fireEvent.click(screen.getByRole("button", { name }));

/** What the daemon says from now on. */
function now({ signIn = SIGNED_IN, library = NOT_KEPT, account = NO_ACCOUNT, shares = [] }: {
  signIn?: GithubSignIn; library?: LibraryOnGithub; account?: WenlanAccount; shares?: SharedStatus[];
}) {
  vi.mocked(githubSignIn).mockResolvedValue(signIn);
  vi.mocked(libraryOnGithub).mockResolvedValue(library);
  vi.mocked(wenlanAccount).mockResolvedValue(account);
  vi.mocked(listShares).mockResolvedValue(shares);
}

beforeEach(async () => {
  Object.defineProperty(HTMLDialogElement.prototype, "showModal", { configurable: true, value(this: HTMLDialogElement) { this.open = true; } });
  Object.defineProperty(HTMLDialogElement.prototype, "close", { configurable: true, value(this: HTMLDialogElement) { this.open = false; } });
  await i18n.changeLanguage("en");
  vi.mocked(githubSignInStart).mockResolvedValue(WAITING);
  vi.mocked(githubSignInCheck).mockResolvedValue(SIGNED_IN);
});
afterEach(() => { vi.clearAllMocks(); });

describe("Settings › Account", () => {
  it("UX-SIGN-1 ux_sign_1_signing_in_leads_to_the_library: one step at a time, and makes its place on GitHub", async () => {
    now({ signIn: { state: "signed_out" }, library: PAGES });
    show();
    fireEvent.click(await screen.findByRole("button", { name: "Sign in" }));
    expect(within(screen.getByRole("dialog")).getByText("Your library, on every computer")).toBeVisible();
    press("Continue with GitHub");
    expect(await screen.findByText("WDJB-MJHT")).toBeVisible();

    now({});
    expect(await screen.findByRole("heading", { name: "Your library in GitHub" }, { timeout: 4000 })).toBeVisible();
    expect(keepLibraryOnGithub).not.toHaveBeenCalled();
    vi.mocked(keepLibraryOnGithub).mockResolvedValue({ ...NOT_KEPT, problem: { why: "not_allowed" } });
    press("Continue");
    expect(await screen.findByRole("heading", { name: "Make its place on GitHub" })).toBeVisible();
    expect(keepLibraryOnGithub).toHaveBeenCalledWith("alex/wenlan");
    press("Open GitHub");
    expect(openExternal).toHaveBeenLastCalledWith(PAGES.create);
    press("I made it");
    expect(await screen.findByRole("heading", { name: "Allow Wenlan" })).toBeVisible();
    press("Open GitHub");
    expect(openExternal).toHaveBeenLastCalledWith(PAGES.allow);

    now({ library: KEPT });
    vi.mocked(keepLibraryOnGithub).mockResolvedValue(KEPT);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull(), { timeout: 7000 });
    expect(await screen.findByText("Synced")).toBeVisible();
    expect(screen.getByText("alex/wenlan")).toBeVisible();
  }, 15_000);

  it("UX-SIGN-10: a second computer finds the library waiting, and one button brings it here", async () => {
    now({ signIn: { state: "signed_out" }, library: PAGES });
    show();
    fireEvent.click(await screen.findByRole("button", { name: "Sign in" }));
    press("Continue with GitHub");
    await screen.findByText("WDJB-MJHT");
    now({ account: ACCOUNT });
    expect(await screen.findByRole("heading", { name: "Welcome back, Alex Kim" }, { timeout: 6000 })).toBeVisible();
    // The repository is there, so nobody is asked to make one.
    vi.mocked(keepLibraryOnGithub).mockResolvedValueOnce({ ...NOT_KEPT, problem: { why: "not_allowed" } });
    press("Bring it here");
    expect(await screen.findByRole("heading", { name: "Allow Wenlan" })).toBeVisible();
    expect(screen.queryByRole("button", { name: "Not made yet?" })).toBeNull();
  }, 10_000);

  it("UX-SIGN-9: says why a repository cannot hold the library, and tries again", async () => {
    now({});
    show();
    fireEvent.click(await screen.findByRole("button", { name: "Keep it in GitHub" }));
    vi.mocked(keepLibraryOnGithub).mockResolvedValueOnce({ ...NOT_KEPT, problem: { why: "holds_other_files" } });
    press("Continue");
    expect(await screen.findByText("This repository holds other files. Wenlan needs an empty one.")).toBeVisible();
    vi.mocked(keepLibraryOnGithub).mockResolvedValueOnce(KEPT);
    press("Continue");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("UX-SIGN-9: a first time that takes longer than the answer goes on in Settings, and can be stopped", async () => {
    now({});
    show();
    fireEvent.click(await screen.findByRole("button", { name: "Keep it in GitHub" }));
    now({ library: { ...NOT_KEPT, starting: true } });
    vi.mocked(keepLibraryOnGithub).mockRejectedValueOnce(new Error("timed out"));
    press("Continue");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(await screen.findByText("Syncing…")).toBeVisible();
    press("Stop");
    await waitFor(() => expect(stopSharingLibrary).toHaveBeenCalledOnce());
  });

  it("UX-SIGN-8: shows the picture and the name, and signs out with one press", async () => {
    now({ library: KEPT });
    const { container } = show();
    expect(await screen.findByRole("heading", { name: "Alex Kim" })).toBeVisible();
    expect(container.querySelector("img.account-picture")).toHaveAttribute("src", SIGNED_IN.picture);
    expect(screen.queryByText("Sync to other computers and phone")).toBeNull();
    press("Sign out");
    await waitFor(() => expect(githubSignOut).toHaveBeenCalledOnce());
  });

  it("UX-SIGN-7: asks once to sign in again, then looks at the library without another press", async () => {
    const paused: LibraryOnGithub = { ...KEPT, library: { repository: "alex/wenlan", state: "stopped", problem: { why: "sign_in_again" } } };
    now({ signIn: { ...SIGNED_IN, state: "sign_in_again" }, library: paused });
    show();
    expect(await screen.findByText("Paused")).toBeVisible();
    press("Sign in again");
    expect(await screen.findByText("WDJB-MJHT")).toBeVisible();
    now({ library: KEPT });
    vi.mocked(syncLibraryWithGithub).mockResolvedValue(KEPT);
    await waitFor(() => expect(syncLibraryWithGithub).toHaveBeenCalled(), { timeout: 5000 });
    expect(await screen.findByText("Synced")).toBeVisible();
  }, 10_000);

  it("UX-SIGN-10: lists the computers, this one first, and signs another one out only after a yes", async () => {
    now({ library: KEPT, account: ACCOUNT, shares: [SHARE] });
    show();
    expect(await screen.findByText("This computer")).toBeVisible();
    const names = screen.getAllByText(/^(MacBook|Windows PC)$/).map((each) => each.textContent);
    expect(names).toEqual(["MacBook", "Windows PC"]);
    press("Remove Windows PC");
    expect(screen.getByText("Sign Windows PC out? Its pages stay there.")).toBeVisible();
    press("Cancel");
    expect(removeAccountComputer).not.toHaveBeenCalled();
    press("Remove Windows PC");
    press("Remove");
    await waitFor(() => expect(removeAccountComputer).toHaveBeenCalledWith("d2"));
  });

  it("changes which computer organizes the pages, with no account too", async () => {
    now({ signIn: { state: "signed_out" }, library: PAGES, shares: [SHARE] });
    show();
    expect(await screen.findByText("Organizes your pages")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Remove Windows PC" })).toBeNull();
    press("Change main");
    fireEvent.change(screen.getByRole("combobox", { name: "Choose the main computer" }), { target: { value: "d2" } });
    await waitFor(() => expect(setLibraryMainDevice).toHaveBeenCalledWith("d2"));
  });

  it("UX-SIGN-10: deletes the account after a yes, and says what is not deleted", async () => {
    now({ library: KEPT, account: ACCOUNT });
    vi.mocked(deleteAccount).mockRejectedValueOnce(new Error("Wenlan's account service did not answer."));
    show();
    fireEvent.click(await screen.findByRole("button", { name: "Delete account…" }));
    expect(screen.getByText(/Your pages stay here and in GitHub/)).toBeVisible();
    press("Delete account");
    expect(await screen.findByText("Wenlan's account service did not answer.")).toBeVisible();
  });

  it("UX-SIGN-10: a computer removed elsewhere says so and offers to sign in", async () => {
    now({ signIn: { state: "signed_out" }, library: PAGES, account: { ...NO_ACCOUNT, state: "removed_elsewhere" } });
    show();
    expect(await screen.findByText("This computer was removed. Its pages are still here.")).toBeVisible();
    expect(screen.getByRole("button", { name: "Sign in" })).toBeVisible();
    await act(async () => {});
  });
});
