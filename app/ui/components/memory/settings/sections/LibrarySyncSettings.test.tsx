// SPDX-License-Identifier: AGPL-3.0-only
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { open } from "@tauri-apps/plugin-dialog";
import { i18n } from "../../../../i18n";
import {
  checkFolder,
  listShares,
  lookInSharedFolder,
  shareLibrary,
  stopSharingLibrary,
  suggestLibraryFolder,
  type SharedStatus,
} from "../../../../lib/tauri";
import { open as openExternal } from "@tauri-apps/plugin-shell";
import LibrarySyncSettings from "./LibrarySyncSettings";

vi.mock("../../../../lib/tauri", async (importOriginal) => ({
  daemonErrorMessage: (await importOriginal<typeof import("../../../../lib/tauri")>()).daemonErrorMessage,
  checkFolder: vi.fn(),
  githubSignIn: vi.fn(() => Promise.resolve({ state: "signed_out" })),
  wenlanAccount: vi.fn(() => Promise.resolve({ state: "off", sign_ins: [], computers: [] })),
  listShares: vi.fn(),
  lookInSharedFolder: vi.fn(),
  revealSharedFolder: vi.fn(() => Promise.resolve()),
  shareLibrary: vi.fn(() => Promise.resolve({ exported: 0, applied: 0, conflicts: 0, skipped: 0 })),
  stopSharingLibrary: vi.fn(() => Promise.resolve()),
  suggestLibraryFolder: vi.fn(),
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));
vi.mock("@tauri-apps/plugin-shell", () => ({ open: vi.fn(() => Promise.resolve()) }));

const FOLDER = "/Users/me/Library/CloudStorage/GoogleDrive-me@example.com/My Drive/Wenlan";

const on: SharedStatus = {
  kind: "library",
  target: "library",
  folder: FOLDER,
  member_id: "me",
  member_name: "Me",
  members: [{ id: "me", name: "Me" }],
  last: { at: new Date(Date.now() - 120_000).toISOString(), counts: { exported: 0, applied: 0, conflicts: 0, skipped: 0 } },
  devices: [{ id: "d1", name: "MacBook" }, { id: "d2", name: "Windows PC" }],
  main_device: "d1",
  this_device: "d1",
};

function renderRow() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <LibrarySyncSettings />
    </QueryClientProvider>,
  );
}

beforeEach(async () => {
  Object.defineProperty(HTMLDialogElement.prototype, "showModal", { configurable: true, value(this: HTMLDialogElement) { this.open = true; } });
  Object.defineProperty(HTMLDialogElement.prototype, "close", { configurable: true, value(this: HTMLDialogElement) { this.open = false; } });
  await i18n.changeLanguage("en");
  vi.mocked(listShares).mockResolvedValue([]);
  vi.mocked(suggestLibraryFolder).mockResolvedValue({ folder: null, cloud: null });
  localStorage.clear();
});
afterEach(() => {
  vi.clearAllMocks();
  vi.unstubAllGlobals();
});

describe("library sync row", () => {
  it("UX-SIGN-15: an earlier answer of off is not shown once reads fail, and one of on stays", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    vi.mocked(listShares).mockResolvedValue([]);
    renderRow();
    expect(await screen.findByRole("button", { name: "Sync to other computers and phone" })).toHaveAttribute("aria-pressed", "false");
    vi.mocked(listShares).mockRejectedValue(new Error("not now"));
    await act(() => vi.advanceTimersByTimeAsync(10_000));
    expect(await screen.findByText("Couldn't read this just now. Wenlan keeps trying.")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Sync to other computers and phone" })).toBeNull();
    vi.mocked(listShares).mockResolvedValue([on]);
    await act(() => vi.advanceTimersByTimeAsync(10_000));
    expect(await screen.findByRole("button", { name: "Sync to other computers and phone" })).toHaveAttribute("aria-pressed", "true");
    vi.mocked(listShares).mockRejectedValue(new Error("not now"));
    await act(() => vi.advanceTimersByTimeAsync(20_000));
    expect(screen.getByRole("button", { name: "Sync to other computers and phone" })).toHaveAttribute("aria-pressed", "true");
    vi.useRealTimers();
  });

  it("starts syncing on the owner's web build with a typed folder path", async () => {
    vi.stubGlobal("__WENLAN_WEB__", true);
    vi.mocked(checkFolder).mockResolvedValue({ exists: true, is_dir: true, path: FOLDER, readable: true });
    vi.mocked(lookInSharedFolder).mockResolvedValue(null);
    renderRow();
    await userEvent.click(await screen.findByRole("button", { name: "Sync to other computers and phone" }));
    // The browser cannot look for a cloud drive, so it does not claim there is none.
    expect(suggestLibraryFolder).not.toHaveBeenCalled();
    expect(screen.queryByText(/No Google Drive on this computer/)).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Choose…" }));
    await userEvent.type(await screen.findByLabelText("Folder path"), "~/Drive/Wenlan");
    await waitFor(() => expect(screen.getByRole("button", { name: "Choose" })).toBeEnabled());
    expect(checkFolder).toHaveBeenLastCalledWith("~/Drive/Wenlan");
    await userEvent.click(screen.getByRole("button", { name: "Choose" }));
    await waitFor(() => expect(screen.getByRole("button", { name: "Start syncing" })).toBeEnabled());
    await userEvent.click(screen.getByRole("button", { name: "Start syncing" }));
    await waitFor(() => expect(shareLibrary).toHaveBeenCalledWith(FOLDER, null, null));
    expect(open).not.toHaveBeenCalled();
  });

  it("UX-SHARE-6 says a sync that could not start in plain words, with no path", async () => {
    vi.stubGlobal("__WENLAN_WEB__", true);
    vi.mocked(checkFolder).mockResolvedValue({ exists: true, is_dir: true, path: FOLDER, readable: true });
    vi.mocked(lookInSharedFolder).mockResolvedValue(null);
    vi.mocked(shareLibrary).mockRejectedValueOnce('HTTP POST /api/library/sync returned 500 Internal Server Error: {"error":"/Volumes/Drive/library.json: No space left on device (os error 28)"}');
    renderRow();
    await userEvent.click(await screen.findByRole("button", { name: "Sync to other computers and phone" }));
    await userEvent.click(screen.getByRole("button", { name: "Choose…" }));
    await userEvent.type(await screen.findByLabelText("Folder path"), "~/Drive/Wenlan");
    await waitFor(() => expect(screen.getByRole("button", { name: "Choose" })).toBeEnabled());
    expect(checkFolder).toHaveBeenLastCalledWith("~/Drive/Wenlan");
    await userEvent.click(screen.getByRole("button", { name: "Choose" }));
    await waitFor(() => expect(screen.getByRole("button", { name: "Start syncing" })).toBeEnabled());
    await userEvent.click(screen.getByRole("button", { name: "Start syncing" }));
    expect((await screen.findByRole("alert")).textContent).toBe("There is not enough room on this disk.");
  });

  it("offers Change but not Open for a synced folder on the owner's web build", async () => {
    vi.stubGlobal("__WENLAN_WEB__", true);
    vi.mocked(listShares).mockResolvedValue([on]);
    renderRow();
    expect(await screen.findByRole("button", { name: "Change" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Open" })).not.toBeInTheDocument();
    expect(screen.queryByTestId("settings-web-command")).not.toBeInTheDocument();
  });

  it("UX-QUIET-1: says Syncing while pages wait for the next turn", async () => {
    const last = on.last!;
    vi.mocked(listShares).mockResolvedValue([{ ...on, last: { ...last, counts: { ...last.counts, waiting: 40 } } }]);
    renderRow();
    expect(await screen.findByText("Google Drive · Syncing…")).toBeInTheDocument();
  });

  it("is off by default and starts syncing with the chosen folder", async () => {
    vi.mocked(open).mockResolvedValue(FOLDER);
    vi.mocked(lookInSharedFolder).mockResolvedValue(null);
    renderRow();
    expect(await screen.findByText("Uses Google Drive or iCloud")).toBeInTheDocument();
    await userEvent.click(await screen.findByRole("button", { name: "Sync to other computers and phone" }));
    expect(screen.getByText("Won't sync")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Choose…" }));
    await waitFor(() => expect(screen.getByRole("button", { name: "Start syncing" })).toBeEnabled());
    await userEvent.click(screen.getByRole("button", { name: "Start syncing" }));
    await waitFor(() => expect(shareLibrary).toHaveBeenCalledWith(FOLDER, null, null));
  });

  it("says phone AI needs Google Drive when the folder is in iCloud", async () => {
    vi.mocked(open).mockResolvedValue("/Users/me/Library/Mobile Documents/com~apple~CloudDocs/Wenlan");
    vi.mocked(lookInSharedFolder).mockResolvedValue(null);
    renderRow();
    await userEvent.click(await screen.findByRole("button", { name: "Sync to other computers and phone" }));
    expect(screen.getByText("Reads pages with computers off")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Choose…" }));
    expect(await screen.findByText("Needs Google Drive")).toBeInTheDocument();
  });

  it("merges into a library the folder already holds, as that member", async () => {
    vi.mocked(open).mockResolvedValue(FOLDER);
    vi.mocked(lookInSharedFolder).mockResolvedValue({ kind: "library", name: "library", members: [{ id: "m-1", name: "Me" }] });
    renderRow();
    await userEvent.click(await screen.findByRole("button", { name: "Sync to other computers and phone" }));
    await userEvent.click(screen.getByRole("button", { name: "Choose…" }));
    expect(await screen.findByText("Your other computer's Wenlan")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Merge" }));
    await waitFor(() => expect(shareLibrary).toHaveBeenCalledWith(FOLDER, "m-1", null));
  });

  it("UX-ANYWHERE-14: says that a library is still arriving while only its files are there", async () => {
    vi.mocked(open).mockResolvedValue(FOLDER);
    vi.mocked(lookInSharedFolder).mockRejectedValue("The library in this folder is still arriving. Nothing was sent.");
    renderRow();
    await userEvent.click(await screen.findByRole("button", { name: "Sync to other computers and phone" }));
    await userEvent.click(screen.getByRole("button", { name: "Choose…" }));
    expect(await screen.findByText("The library in this folder is still arriving. Try again once it is all here.")).toBeInTheDocument();
  });

  it("UX-ANYWHERE-14: shows what two libraries hold, and brings them together only after a yes", async () => {
    vi.mocked(open).mockResolvedValue(FOLDER);
    vi.mocked(lookInSharedFolder).mockResolvedValue({
      kind: "library", name: "library", members: [{ id: "m-1", name: "Me" }],
      two_libraries: {
        library: "lib-1",
        here: { pages: 0, archived: 0, memories: 0, rules: 0, skills: 0, something: true, arriving: false },
        there: { pages: 120, archived: 3, memories: 900, rules: 14, skills: 1, something: true, arriving: true },
      },
    });
    renderRow();
    const openBox = async () => {
      await userEvent.click(await screen.findByRole("button", { name: "Sync to other computers and phone" }));
      await userEvent.click(screen.getByRole("button", { name: "Choose…" }));
      expect(await screen.findByText("Bring two libraries together?")).toBeInTheDocument();
    };
    await openBox();
    expect(screen.getByText("Something of its own")).toBeInTheDocument();
    expect(screen.getByText("120 pages, 3 archived pages, 900 memories, 14 rules, 1 skill")).toBeInTheDocument();
    expect(screen.getByText("More is still arriving")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Not now" }));
    expect(screen.queryByText("Bring two libraries together?")).not.toBeInTheDocument();
    expect(shareLibrary).not.toHaveBeenCalled();
    await openBox();
    await userEvent.click(screen.getByRole("button", { name: "Bring together" }));
    await waitFor(() => expect(shareLibrary).toHaveBeenCalledWith(FOLDER, "m-1", "lib-1"));
  });

  it("UX-ANYWHERE-14: a yes to one library is not a yes to another that took its place", async () => {
    const holds = { pages: 2, archived: 0, memories: 0, rules: 0, skills: 0, something: true, arriving: false };
    const other = (library: string, pages: number) => ({
      kind: "library" as const, name: "library", members: [{ id: library, name: "Me" }],
      two_libraries: { library, here: holds, there: { ...holds, pages } },
    });
    vi.mocked(open).mockResolvedValue(FOLDER);
    vi.mocked(lookInSharedFolder).mockResolvedValueOnce(other("lib-1", 7)).mockResolvedValue(other("lib-2", 9));
    vi.mocked(shareLibrary).mockRejectedValueOnce("This place already holds another library.");
    renderRow();
    await userEvent.click(await screen.findByRole("button", { name: "Sync to other computers and phone" }));
    await userEvent.click(screen.getByRole("button", { name: "Choose…" }));
    await screen.findByText("7 pages");
    await userEvent.click(screen.getByRole("button", { name: "Bring together" }));
    expect(await screen.findByText("9 pages")).toBeInTheDocument();
    expect(screen.getByRole("alert")).toHaveTextContent("another library");
    await userEvent.click(screen.getByRole("button", { name: "Bring together" }));
    await waitFor(() => expect(shareLibrary).toHaveBeenLastCalledWith(FOLDER, "lib-2", "lib-2"));
  });

  it("UX-ANYWHERE-14: asks about a library that arrived in an empty folder before Start", async () => {
    const holds = { pages: 2, archived: 0, memories: 0, rules: 0, skills: 0, something: true, arriving: false };
    vi.mocked(open).mockResolvedValue(FOLDER);
    vi.mocked(lookInSharedFolder).mockResolvedValueOnce(null).mockResolvedValue({
      kind: "library", name: "library", members: [{ id: "m-1", name: "Me" }],
      two_libraries: { library: "lib-1", here: holds, there: { ...holds, pages: 9 } },
    });
    vi.mocked(shareLibrary).mockRejectedValueOnce("This place already holds another library.");
    renderRow();
    await userEvent.click(await screen.findByRole("button", { name: "Sync to other computers and phone" }));
    await userEvent.click(screen.getByRole("button", { name: "Choose…" }));
    const start = screen.getByRole("button", { name: "Start syncing" });
    await waitFor(() => expect(start).toBeEnabled());
    await userEvent.click(start);
    expect(await screen.findByText("Bring two libraries together?")).toBeInTheDocument();
    expect(screen.getByText("9 pages")).toBeInTheDocument();
  });

  it("UX-ANYWHERE-14: a folder that holds another library now says it waits for a yes", async () => {
    vi.mocked(listShares).mockResolvedValue([{ ...on, last: { ...on.last!, paused: "This place already holds another library, and this computer has pages too." } }]);
    renderRow();
    expect(await screen.findByText("It holds a library already. Nothing is sent before you say yes.")).toBeInTheDocument();
  });

  it("refuses a folder that holds a Space share", async () => {
    vi.mocked(open).mockResolvedValue(FOLDER);
    vi.mocked(lookInSharedFolder).mockResolvedValue({ kind: "space", name: "Wedding", members: [] });
    renderRow();
    await userEvent.click(await screen.findByRole("button", { name: "Sync to other computers and phone" }));
    await userEvent.click(screen.getByRole("button", { name: "Choose…" }));
    expect(await screen.findByRole("alert")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Start syncing" })).toBeDisabled();
  });

  it("says when it synced last, and shows the folder", async () => {
    vi.mocked(listShares).mockResolvedValue([on]);
    renderRow();
    expect(await screen.findByText("Google Drive · synced 2 min. ago")).toBeInTheDocument();
    expect(screen.getByText("Google Drive › Wenlan")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Open" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Change" })).toBeInTheDocument();
  });

  it("asks before it stops syncing", async () => {
    vi.mocked(listShares).mockResolvedValue([on]);
    renderRow();
    await userEvent.click(await screen.findByRole("button", { name: "Sync to other computers and phone" }));
    expect(screen.getByText("Stop syncing? Your pages stay.")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Stop syncing" }));
    await waitFor(() => expect(stopSharingLibrary).toHaveBeenCalledOnce());
  });

  it("picks this computer's Google Drive by itself", async () => {
    vi.mocked(suggestLibraryFolder).mockResolvedValue({ folder: FOLDER, cloud: "google_drive" });
    vi.mocked(lookInSharedFolder).mockResolvedValue(null);
    renderRow();
    await userEvent.click(await screen.findByRole("button", { name: "Sync to other computers and phone" }));
    expect(await screen.findByText("Your Google Drive, picked for you")).toBeInTheDocument();
    expect(screen.getByText("Google Drive › Wenlan")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Change…" })).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Start syncing" }));
    await waitFor(() => expect(shareLibrary).toHaveBeenCalledWith(FOLDER, null, null));
  });

  it("offers to merge at once when the other computer's library is in the Drive", async () => {
    vi.mocked(suggestLibraryFolder).mockResolvedValue({ folder: FOLDER, cloud: "google_drive" });
    vi.mocked(lookInSharedFolder).mockResolvedValue({ kind: "library", name: "library", members: [{ id: "m-1", name: "Me" }] });
    renderRow();
    await userEvent.click(await screen.findByRole("button", { name: "Sync to other computers and phone" }));
    await userEvent.click(await screen.findByRole("button", { name: "Merge" }));
    await waitFor(() => expect(shareLibrary).toHaveBeenCalledWith(FOLDER, "m-1", null));
  });

  it("says how to get Google Drive when this computer has none", async () => {
    renderRow();
    await userEvent.click(await screen.findByRole("button", { name: "Sync to other computers and phone" }));
    expect(await screen.findByText(/No Google Drive on this computer/)).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Get Google Drive" }));
    expect(openExternal).toHaveBeenCalledWith("https://www.google.com/drive/download/");
  });

  it("shows how far a running pass has come", async () => {
    vi.mocked(listShares).mockResolvedValue([{ ...on, progress: { done: 120, total: 480 } }]);
    renderRow();
    expect(await screen.findByText("Google Drive · syncing 120 of 480 pages")).toBeInTheDocument();
  });

  it("lists the next steps until the person closes them", async () => {
    vi.mocked(listShares).mockResolvedValue([{ ...on, devices: [on.devices![0]] }]);
    const { unmount } = renderRow();
    expect(await screen.findByText("Open Settings › Sync and start")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "How" }));
    expect(screen.getByText("Let your phone's AI read your pages")).toBeInTheDocument();
    expect(screen.getByText("Tell it: “Read Wenlan › 給 AI 讀的頁面 in my Google Drive.”")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Got it" }));
    unmount();

    // The other computer joined: ticked by itself.
    vi.mocked(listShares).mockResolvedValue([on]);
    renderRow();
    expect(await screen.findByText("Windows PC is connected")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Done" }));
    expect(screen.queryByText("Next steps")).not.toBeInTheDocument();
  });

  it("waits to know what the folder holds before it starts", async () => {
    vi.mocked(suggestLibraryFolder).mockResolvedValue({ folder: FOLDER, cloud: "google_drive" });
    let answer: (value: Awaited<ReturnType<typeof lookInSharedFolder>>) => void = () => undefined;
    vi.mocked(lookInSharedFolder).mockReturnValue(new Promise((resolve) => { answer = resolve; }));
    renderRow();
    await userEvent.click(await screen.findByRole("button", { name: "Sync to other computers and phone" }));
    expect(await screen.findByText("Google Drive › Wenlan")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Start syncing" })).toBeDisabled();
    answer({ kind: "library", name: "library", members: [{ id: "m-1", name: "Me" }] });
    await userEvent.click(await screen.findByRole("button", { name: "Merge" }));
    await waitFor(() => expect(shareLibrary).toHaveBeenCalledWith(FOLDER, "m-1", null));
  });

  it("lists the next steps again for another folder", async () => {
    vi.mocked(listShares).mockResolvedValue([{ ...on, devices: [on.devices![0]] }]);
    const { unmount } = renderRow();
    await userEvent.click(await screen.findByRole("button", { name: "Done" }));
    expect(screen.queryByText("Next steps")).not.toBeInTheDocument();
    unmount();
    vi.mocked(listShares).mockResolvedValue([{ ...on, folder: `${FOLDER} 2`, devices: [on.devices![0]] }]);
    renderRow();
    expect(await screen.findByText("Next steps")).toBeInTheDocument();
  });

  it("shows a held-back run as a warning", async () => {
    vi.mocked(listShares).mockResolvedValue([{ ...on, last: { ...on.last!, held_back: "x" } }]);
    renderRow();
    expect(await screen.findByText("Another computer archived many pages. Kept here.")).toBeInTheDocument();
  });
});
