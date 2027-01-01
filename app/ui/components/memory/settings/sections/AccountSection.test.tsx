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
  signInToAccount,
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
  signInToAccount: vi.fn(),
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
function now({ signIn = SIGNED_IN, library = NOT_KEPT, account = signIn.state === "signed_out" ? { ...NO_ACCOUNT, state: "signed_out" } : NO_ACCOUNT, shares = [] }: {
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
  it("UX-SIGN-17: waits to hear who is signed in before it shows Sync alone", async () => {
    now({});
    let answer = (_: GithubSignIn) => {};
    vi.mocked(githubSignIn).mockReturnValue(new Promise((resolve) => { answer = resolve; }));
    const { container } = show();
    await waitFor(() => expect(wenlanAccount).toHaveBeenCalled());
    await act(async () => {});
    expect(container).toBeEmptyDOMElement();
    answer(SIGNED_IN);
    expect(await screen.findByRole("heading", { name: "Alex Kim" })).toBeVisible();
  });

  it("UX-SIGN-1 ux_sign_1_signing_in_leads_to_the_library: one step at a time, and makes its place on GitHub", async () => {
    now({ signIn: { state: "signed_out" }, library: PAGES });
    show();
    // Signing in and a cloud folder read as two ways to one thing.
    expect(await screen.findByText("Or keep it in Google Drive or iCloud")).toBeVisible();
    fireEvent.click(await screen.findByRole("button", { name: "Sign in" }));
    expect(within(screen.getByRole("dialog")).getByText("Your library, on every computer")).toBeVisible();
    press("Continue with GitHub");
    expect(await screen.findByText("WDJB-MJHT")).toBeVisible();

    now({});
    expect(await screen.findByRole("heading", { name: "Your library in GitHub" }, { timeout: 4000 })).toBeVisible();
    expect(keepLibraryOnGithub).not.toHaveBeenCalled();
    vi.mocked(keepLibraryOnGithub).mockResolvedValue({ ...NOT_KEPT, problem: { why: "not_allowed" } });
    await waitFor(() => expect(screen.getByRole("button", { name: "Continue" })).toBeEnabled(), { timeout: 4000 });
    press("Continue");
    expect(await screen.findByRole("heading", { name: "Make a place on GitHub" })).toBeVisible();
    expect(keepLibraryOnGithub).toHaveBeenCalledWith("alex/wenlan", null);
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

  it("UX-SIGN-9: signing in again brings the library back without another step", async () => {
    now({ signIn: { state: "signed_out" }, library: PAGES });
    show();
    fireEvent.click(await screen.findByRole("button", { name: "Sign in" }));
    press("Continue with GitHub");
    await screen.findByText("WDJB-MJHT");
    now({ library: { ...NOT_KEPT, suggested: "alex/notes", starting: true } });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull(), { timeout: 4000 });
    expect(await screen.findByText("alex/notes")).toBeVisible();
    expect(screen.getByText("Syncing…")).toBeVisible();
    expect(keepLibraryOnGithub).not.toHaveBeenCalled();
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

  it("UX-ANYWHERE-14: asks once before the library here and the one in GitHub come together", async () => {
    now({});
    show();
    const two = { why: "two_libraries", library: "lib-1", here: { pages: 1, archived: 0, memories: 0, rules: 2, skills: 0, something: true, arriving: false }, there: { pages: 120, archived: 0, memories: 900, rules: 14, skills: 3, something: true, arriving: false } };
    vi.mocked(keepLibraryOnGithub).mockResolvedValueOnce({ ...NOT_KEPT, problem: two });
    fireEvent.click(await screen.findByRole("button", { name: "Keep it in GitHub" }));
    press("Continue");
    expect(await screen.findByText("Bring two libraries together?")).toBeVisible();
    expect(screen.getByText("1 page, 2 rules")).toBeVisible();
    expect(screen.getByText("120 pages, 900 memories, 14 rules, 3 skills")).toBeVisible();
    // Kept apart, and Settings says why nothing syncs.
    now({ library: { ...NOT_KEPT, problem: two } });
    press("Not now");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(await screen.findByText("It holds a library already. Nothing is sent before you say yes.")).toBeVisible();
    expect(keepLibraryOnGithub).toHaveBeenCalledTimes(1);
    vi.mocked(keepLibraryOnGithub).mockResolvedValueOnce({ ...NOT_KEPT, problem: { ...two, library: "lib-0" } })
      .mockResolvedValueOnce({ ...NOT_KEPT, problem: { ...two, there: { ...two.there, pages: 130 } } }).mockResolvedValueOnce(KEPT);
    press("Keep it in GitHub");
    press("Continue");
    await screen.findByText("Bring two libraries together?");
    press("Bring together");
    // Another library took its place since: that one is asked about.
    expect(await screen.findByText("130 pages, 900 memories, 14 rules, 3 skills")).toBeVisible();
    expect(keepLibraryOnGithub).toHaveBeenLastCalledWith("alex/wenlan", "lib-0");
    press("Bring together");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(keepLibraryOnGithub).toHaveBeenLastCalledWith("alex/wenlan", "lib-1");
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

  it("UX-SIGN-9: a library that waits for GitHub says it is tried again, and can be stopped", async () => {
    now({ library: { ...NOT_KEPT, suggested: "alex/notes", starting: true, problem: { why: "keeps_failing", said: "GitHub did not answer" } } });
    show();
    expect(await screen.findByText("Trying again soon")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Keep it in GitHub" })).toBeNull();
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
    // Asking for a code is not forgetting who this is.
    const asked: GithubSignIn = { ...SIGNED_IN, ...WAITING };
    vi.mocked(githubSignInStart).mockResolvedValue(asked);
    press("Sign in again");
    expect(await screen.findByText("WDJB-MJHT")).toBeVisible();
    expect(screen.getByRole("heading", { name: "Your GitHub code" })).toHaveFocus();
    expect(screen.getByRole("heading", { name: "Alex Kim" })).toBeVisible();
    now({ library: KEPT });
    // As long as the daemon can take, so that the page is drawn in between.
    vi.mocked(libraryOnGithub).mockImplementation(() => new Promise((answer) => { setTimeout(() => answer(KEPT), 100); }));
    vi.mocked(syncLibraryWithGithub).mockResolvedValue(KEPT);
    await waitFor(() => expect(syncLibraryWithGithub).toHaveBeenCalled(), { timeout: 5000 });
    expect(await screen.findByText("Synced")).toBeVisible();
  }, 10_000);

  it("UX-SIGN-10: an account that needs the person again asks for one press, while syncing goes on", async () => {
    now({ signIn: SIGNED_IN, library: KEPT, account: { ...NO_ACCOUNT, state: "sign_in_again" } });
    show();
    expect(await screen.findByText("Sign in again to see your computers.")).toBeVisible();
    expect(screen.getByText("Synced")).toBeVisible();
    vi.mocked(signInToAccount).mockImplementation(async () => {
      now({ signIn: SIGNED_IN, library: KEPT, account: ACCOUNT });
      return ACCOUNT;
    });
    press("Sign in again");
    expect(await screen.findByText("Windows PC")).toBeVisible();
    expect(screen.queryByText("Sign in again to see your computers.")).toBeNull();
  });

  it("UX-SIGN-8: a person who closed the box over a new code keeps their name, and typing it later still counts", async () => {
    now({ signIn: { ...SIGNED_IN, ...WAITING }, library: KEPT });
    show();
    expect(await screen.findByRole("heading", { name: "Alex Kim" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Sign in again" })).toBeVisible();
    now({ library: KEPT });
    expect(await screen.findByRole("button", { name: "Sign out" }, { timeout: 4000 })).toBeVisible();
  });

  it("UX-SIGN-9: asks GitHub to allow the repository that has the library, whatever its name", async () => {
    now({ library: { ...NOT_KEPT, library: { repository: "alex/notes", state: "stopped", problem: { why: "not_allowed" } } } });
    show();
    fireEvent.click(await screen.findByRole("button", { name: "Allow on GitHub" }));
    const box = within(screen.getByRole("dialog"));
    expect(box.getByText("alex/notes")).toBeVisible();
    expect(box.queryByRole("button", { name: "Not made yet?" })).toBeNull();
  });

  it("UX-SIGN-9: says later why the first time ended, and never in Git's words", async () => {
    now({ library: { ...NOT_KEPT, problem: { why: "holds_other_files" } } });
    show();
    expect(await screen.findByText("This repository holds other files. Wenlan needs an empty one.")).toBeVisible();
    press("Keep it in GitHub");
    vi.mocked(keepLibraryOnGithub).mockRejectedValueOnce(new Error("git ls-remote: fatal: unable to access"));
    press("Continue");
    await waitFor(() => expect(within(screen.getByRole("dialog")).getByRole("status")).not.toBeEmptyDOMElement());
    expect(screen.queryByText(/ls-remote/)).toBeNull();
    now({ library: { ...NOT_KEPT, problem: { why: "keeps_failing", said: "git push: fatal: no space" } } });
    press("Close");
    expect(await screen.findByText("That didn't work. Try again.")).toBeVisible();
    expect(screen.queryByText(/git push/)).toBeNull();
    press("Keep it in GitHub");
    // GitHub ended the sign-in meanwhile: a new code, and no riddle.
    vi.mocked(githubSignIn).mockResolvedValue({ ...SIGNED_IN, state: "sign_in_again" });
    vi.mocked(githubSignInCheck).mockResolvedValue(WAITING);
    vi.mocked(keepLibraryOnGithub).mockResolvedValueOnce({ ...NOT_KEPT, problem: { why: "sign_in_again" } });
    press("Continue");
    expect(await screen.findByText("WDJB-MJHT")).toBeVisible();
  });

  it("UX-SIGN-9: when the browser does not open, the whole address stays and nobody is asked if it is made", async () => {
    now({});
    show();
    fireEvent.click(await screen.findByRole("button", { name: "Keep it in GitHub" }));
    vi.mocked(keepLibraryOnGithub).mockResolvedValueOnce({ ...NOT_KEPT, problem: { why: "not_allowed" } });
    press("Continue");
    await screen.findByRole("heading", { name: "Make a place on GitHub" });
    vi.mocked(openExternal).mockRejectedValueOnce(new Error("no browser"));
    press("Open GitHub");
    expect(await screen.findByText(/github\.com\/new\?name=wenlan/)).toBeVisible();
    expect(screen.queryByRole("button", { name: "I made it" })).toBeNull();
    press("Open GitHub");
    expect(await screen.findByRole("button", { name: "I made it" })).toBeVisible();
    press("Open GitHub again");
    expect(openExternal).toHaveBeenCalledTimes(3);
  });

  it("UX-SIGN-10: a computer signed out of the account is gone from the list, though the library's folder still names it", async () => {
    const left = { ...ACCOUNT, computers: ACCOUNT.computers.filter((each) => each.here) };
    now({ library: KEPT, account: left, shares: [SHARE] });
    show();
    expect(await screen.findByText("This computer")).toBeVisible();
    expect(screen.queryByText("Windows PC")).toBeNull();
    expect(screen.queryByRole("button", { name: "Change main" })).toBeNull();
  });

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

  it.each(["on GitHub", "in a folder"])("UX-SIGN-15: a library whose place %s could not be read is not shown as off", async (which) => {
    now({ library: PAGES });
    vi.mocked(which === "on GitHub" ? libraryOnGithub : listShares).mockRejectedValue(new Error("not now"));
    show();
    expect(await screen.findByText("Couldn't read this just now. Wenlan keeps trying.")).toBeVisible();
    expect(screen.queryByRole("button", { name: /Keep it in GitHub/ })).toBeNull();
    expect(screen.queryByRole("button", { pressed: false })).toBeNull();
    expect(screen.queryByText("Next steps")).toBeNull();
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

  it("UX-SHARE-6 says a refused change of the main computer in plain words, with no path", async () => {
    now({ signIn: { state: "signed_out" }, library: PAGES, shares: [SHARE] });
    vi.mocked(setLibraryMainDevice).mockRejectedValueOnce(new Error("/Users/me/Drive/Wenlan/space.json was not found"));
    show();
    await screen.findByText("Organizes your pages");
    press("Change main");
    fireEvent.change(screen.getByRole("combobox", { name: "Choose the main computer" }), { target: { value: "d2" } });
    expect(await screen.findByText("That didn't work. Try again.")).toBeVisible();
    expect(screen.queryByText(/space\.json/)).toBeNull();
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

  it("UX-SIGN-14: says once, under the library, what stays on this computer and what is not here yet", async () => {
    now({ library: KEPT, shares: [{ ...SHARE, not_synced: [
      { kind: "picture", name: "trip.mp4", why: "too_large" },
      { kind: "rules", name: "tool-claudecode", why: "looks_like_key" },
      { kind: "skill", name: "notes", why: "hidden_characters" },
      { kind: "skill", name: "more", why: "not_text" },
      { kind: "rules", why: "needs_answer" },
      { kind: "rules", why: "all_gone" },
    ] }] });
    show();
    expect(await screen.findByText("Only on this computer: trip.mp4 (over 20 MB), your rules for Claude Code (may hold a key), skill notes (hidden characters), and 1 more")).toBeVisible();
    expect(screen.getByText(/^Not here yet: rules in your library.*your rules here are gone, so the library keeps its own/)).toBeVisible();
    expect(screen.getByText("Synced")).toBeVisible();
  });

});
