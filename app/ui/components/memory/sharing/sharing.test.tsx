// SPDX-License-Identifier: AGPL-3.0-only
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { i18n } from "../../../i18n";
import type { PageChangelogEntry, SharedStatus } from "../../../lib/tauri";
import { historyItemLabel } from "../page/historyItems";
import { ConcurrentEditLine, markConcurrentEditSeen, unseenConcurrentEdit } from "./ConcurrentEditLine";
import { cloudName, revealFolderLabel, shareFailure, shortFolder } from "./sharing";

const t = i18n.t.bind(i18n);

const shares: SharedStatus[] = [{
  kind: "space",
  target: "Wedding",
  folder: "/Users/me/Google Drive/Wedding",
  member_id: "me",
  member_name: "Qi-Xuan",
  members: [{ id: "me", name: "Qi-Xuan" }, { id: "yl", name: "Yiling" }],
}];

beforeEach(async () => {
  await i18n.changeLanguage("en");
  localStorage.clear();
});
afterEach(() => vi.restoreAllMocks());

describe("revealFolderLabel", () => {
  it("names each platform's own file manager", () => {
    expect(revealFolderLabel(t, "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)")).toBe("Show in Finder");
    expect(revealFolderLabel(t, "Mozilla/5.0 (Windows NT 10.0; Win64; x64)")).toBe("Show in File Explorer");
    expect(revealFolderLabel(t, "Mozilla/5.0 (X11; Linux x86_64)")).toBe("Open folder");
    expect(revealFolderLabel(t, "")).toBe("Open folder");
  });
});

describe("cloudName", () => {
  it("knows the cloud folders of macOS and Windows", () => {
    expect(cloudName("/Users/me/Library/CloudStorage/GoogleDrive-me@example.com/My Drive/Wedding", t)).toBe("Google Drive");
    expect(cloudName("G:\\My Drive\\Wedding", t)).toBe("Google Drive");
    expect(cloudName("H:\\我的雲端硬碟\\婚禮", t)).toBe("Google Drive");
    expect(cloudName("G:\\Shared drives\\Team\\Wedding", t)).toBe("Google Drive");
    expect(cloudName("/Users/me/Library/Mobile Documents/com~apple~CloudDocs/Wedding", t)).toBe("iCloud Drive");
    expect(cloudName("C:\\Users\\me\\iCloudDrive\\Wedding", t)).toBe("iCloud Drive");
    expect(cloudName("C:\\Users\\me\\OneDrive\\Wedding", t)).toBe("OneDrive");
    expect(cloudName("C:\\Users\\me\\Dropbox\\Wedding", t)).toBe("Dropbox");
  });

  it("does not take an ordinary folder for a cloud one", () => {
    expect(cloudName("C:\\Users\\me\\Documents\\Wedding", t)).toBeNull();
    expect(cloudName("D:\\Backup\\My Drive\\Wedding", t)).toBeNull();
    expect(cloudName("/Users/me/Documents/Wedding", t)).toBeNull();
  });

  it("shows a Windows Google Drive folder by the cloud's name", () => {
    expect(shortFolder("G:\\My Drive\\Wenlan\\Wedding", t)).toBe("Google Drive › Wenlan › Wedding");
  });
});

describe("shareFailure", () => {
  const put = 'HTTP PUT /api/team/members/0f8c2b6d1e4a4c0f9b7d3a5e6c1f2a3b';

  it("UX-SHARE-1 UX-SHARE-6 never shows a route, a path or an id", async () => {
    const say = (error: unknown) => shareFailure(i18n.t.bind(i18n), error);
    expect(say(`${put} returned 404 Not Found: {"error":"member 0f8c2b6d1e4a4c0f9b7d3a5e6c1f2a3b"}`)).toBe("That didn't work. Try again.");
    expect(say('HTTP POST /api/pages/page_7/shared/sync returned 500 Internal Server Error: {"error":"IO error: Permission denied (os error 13)"}')).toBe("Wenlan was not allowed to do this.");
    expect(say('HTTP POST /api/pages/page_7/shared/sync returned 500 Internal Server Error: {"error":"/Volumes/Drive/space.json: No space left on device (os error 28)"}')).toBe("There is not enough room on this disk.");
    expect(say('HTTP POST /api/pages/page_7/shared/sync returned 422 Unprocessable Entity: {"error":"/Users/me/Wedding cannot be used here: it shares another page"}'))
      .toBe("This folder already shares something. To join it, use Add shared in Spaces.");
    expect(say(`${put}: error sending request for url (http://127.0.0.1:7878/api/team/members/m1)`))
      .toBe("Wenlan's background service isn't responding. Try again in a moment.");
    expect(say(`${put} returned 422 Unprocessable Entity: {"error":"the team server at https://team.example.com cannot be reached"}`)).toBe("Couldn't reach the team server.");
    expect(say(`${put} returned 422 Unprocessable Entity: {"error":"only the team's owner can change the team"}`)).toBe("This team action isn't allowed.");
    const refused = (reason: string) => say(`${put} returned 422 Unprocessable Entity: ${JSON.stringify({ error: reason })}`);
    // A reason another try can't help says what to do instead.
    expect(refused("this is not an invite link: it looks like https://…/join#wlt_…")).toBe("This isn't a working invite link. Ask whoever invited you for a new one.");
    expect(refused("http://team.example.com is not encrypted: use an https:// address, or reach the server over a private network such as Tailscale"))
      .toBe("This address isn't encrypted. Use one that starts with https, or a private network like Tailscale.");
    expect(refused("https://example.com is not a Wenlan team server")).toBe("No Wenlan team was found at this address. Check it for a typo.");
    expect(refused("/Users/me/Drive/Wenlan cannot be used here: it shares the whole library, not a Space or a page")).toBe("This folder holds your whole Wenlan. Choose another one.");
    for (const address of ["192.168.1.5:7878 is not a server address", "my-mac.local:7878 is not an http(s) address"])
      expect(refused(address)).toBe("This address isn't complete. Write it like https://team.example.com or http://192.168.1.20:7879.");
    const locked = "Wenlan may not write in its own library, so it could not finish this. Run `wenlan stop` and `wenlan start`.";
    expect(refused(locked)).toBe(locked);
    await i18n.changeLanguage("zh-Hant");
    expect(refused("This place already holds another library, and this computer has things of its own too."))
      .toBe("裡面已經有一個資料庫。你同意之前什麼都不會送出。");
    expect(say(`${put} returned 422 Unprocessable Entity: {"error":"the team server at https://team.example.com did not answer in time"}`)).toBe("無法連線團隊伺服器。");
    expect(refused(locked)).toBe(i18n.t("setup.errors.permission"));
    // The service words its own reasons in English only.
    const reason = `${put} returned 422 Unprocessable Entity: {"error":"the page is in Wedding, which is shared already"}`;
    expect(say(reason)).toBe(i18n.t("pageFiles.failed"));
    await i18n.changeLanguage("en");
    expect(say(reason)).toBe("the page is in Wedding, which is shared already");
  });
});

describe("historyItemLabel", () => {
  it("names the member behind a change taken from a shared folder", () => {
    const item = { kind: "person_edit" as const, at: 1, version: 4, edited_by: "shared_person:yl" };
    expect(historyItemLabel(t, item, shares)).toBe("Yiling");
    expect(historyItemLabel(t, { ...item, edited_by: "shared_ai:yl" }, shares)).toBe("Yiling's AI tool");
    // Without the shares it falls back to the plain writer label.
    expect(historyItemLabel(t, item)).toBe(t("revisionLabel.writer.other"));
  });
});

describe("concurrent edit line", () => {
  const entries: PageChangelogEntry[] = [
    { version: 6, at: 10, edited_by: "manual_edit" },
    { version: 7, at: 20, edited_by: "shared_person:yl", concurrent_with: 6 },
  ];

  it("shows for the current version until the person closes it", () => {
    expect(unseenConcurrentEdit("page-1", 7, entries)?.concurrent_with).toBe(6);
    expect(unseenConcurrentEdit("page-1", 8, entries)).toBeUndefined();
    expect(unseenConcurrentEdit("page-1", 6, entries)).toBeUndefined();
    markConcurrentEditSeen("page-1", 7);
    expect(unseenConcurrentEdit("page-1", 7, entries)).toBeUndefined();
    expect(unseenConcurrentEdit("page-2", 7, entries)).toBeDefined();
  });

  it("says whose version is shown and where the person's is", async () => {
    const onSeeMine = vi.fn();
    const onDismiss = vi.fn();
    render(<ConcurrentEditLine name="Yiling" onSeeMine={onSeeMine} onDismiss={onDismiss} />);
    expect(screen.getByRole("status")).toHaveTextContent(
      "You and Yiling edited this page at the same time. Yiling's version is shown; yours is in the revision history.",
    );
    await userEvent.click(screen.getByRole("button", { name: "See mine" }));
    await userEvent.click(screen.getByRole("button", { name: "OK" }));
    expect(onSeeMine).toHaveBeenCalledOnce();
    expect(onDismiss).toHaveBeenCalledOnce();
  });
});
