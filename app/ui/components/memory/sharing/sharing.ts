// SPDX-License-Identifier: AGPL-3.0-only
// Sharing a Space or one page with people through a cloud folder: the shares
// query, and how a folder and its members are named on screen.
import { useQuery } from "@tanstack/react-query";
import type { TFunction } from "i18next";
import { i18n } from "../../../i18n";
import { daemonErrorMessage, listShares, type SharedMember, type SharedStatus, type TeamInfo } from "../../../lib/tauri";
import { describeSetupError, isDaemonUnreachableError, setupErrorHeadingKey } from "../../../lib/setupErrors";
import { teamWriter } from "./teamPeople";

export const SHARES_KEY = ["shares"] as const;

/** Everything this Wenlan shares, refreshed while the app is open. */
export function useShares() {
  return useQuery({
    queryKey: SHARES_KEY,
    queryFn: () => listShares(),
    // Every second while a pass reports how far it is, else every 10.
    refetchInterval: (query) => (query.state.data?.some((share) => share.progress) ? 1_000 : 10_000),
    staleTime: 5_000,
  });
}

/** Whether something is still being read or could not be, and nothing once it
 *  was read. Not `isPending`: a read that failed is pending again on every new
 *  try, and the words on the screen would jump between the two. */
export function notRead(read: { readonly data: unknown; readonly errorUpdateCount: number }): "loading" | "unavailable" | undefined {
  if (read.data !== undefined) return undefined;
  return read.errorUpdateCount > 0 ? "unavailable" : "loading";
}

export function spaceShare(shares: readonly SharedStatus[] | undefined, space: string): SharedStatus | undefined {
  return shares?.find((share) => share.kind === "space" && share.target === space);
}

export function pageShare(shares: readonly SharedStatus[] | undefined, pageId: string): SharedStatus | undefined {
  return shares?.find((share) => share.kind === "page" && share.target === pageId);
}

/** The lists that may name the people on the page line and in sidebar Recent:
 *  only the page's own Space's, so an id two Spaces share never names the other
 *  one's person; a page with no shared Space has none, and reads "a teammate". */
export function sharesForRow(shares: readonly SharedStatus[] | undefined, space: string | null | undefined): readonly SharedStatus[] | undefined {
  if (!shares) return shares;
  const own = space ? shareOfSpace(shares, space) : undefined;
  return own ? [own] : [];
}

/** The other members, by name. */
export function others(share: SharedStatus): SharedMember[] {
  return share.members.filter((member) => member.id !== share.member_id);
}

type Cloud = "googleDrive" | "icloud" | "dropbox" | "oneDrive";

// Google Drive for desktop on Windows is its own drive (G: by default):
// `G:\My Drive`, or the Drive's name in the person's language. iCloud for
// Windows keeps iCloud Drive in `C:\Users\<name>\iCloudDrive`.
const CLOUD_ROOTS: readonly { cloud: Cloud; match: RegExp }[] = [
  { cloud: "googleDrive", match: /[\\/](?:Library[\\/]CloudStorage[\\/]GoogleDrive-[^\\/]+(?:[\\/](?:My Drive|我的雲端硬碟|我的云端硬盘|Shared drives|共用雲端硬碟|共享云端硬盘))?|Google Drive(?:[\\/](?:My Drive|我的雲端硬碟|我的云端硬盘))?)(?=[\\/]|$)/ },
  { cloud: "googleDrive", match: /^[A-Za-z]:[\\/](?:My Drive|我的雲端硬碟|我的云端硬盘|Shared drives|共用雲端硬碟|共享云端硬盘)(?=[\\/]|$)/ },
  { cloud: "icloud", match: /[\\/]Library[\\/]Mobile Documents[\\/]com~apple~CloudDocs(?=[\\/]|$)/ },
  { cloud: "icloud", match: /[\\/]iCloudDrive(?=[\\/]|$)/ },
  { cloud: "dropbox", match: /[\\/](?:Library[\\/]CloudStorage[\\/])?Dropbox(?:[ -][^\\/]*)?(?=[\\/]|$)/ },
  { cloud: "oneDrive", match: /[\\/](?:Library[\\/]CloudStorage[\\/])?OneDrive(?:[ -][^\\/]*)?(?=[\\/]|$)/ },
];

function cloudOf(folder: string): { cloud: Cloud; rest: string } | null {
  for (const { cloud, match } of CLOUD_ROOTS) {
    const found = match.exec(folder);
    if (found) return { cloud, rest: folder.slice(found.index + found[0].length) };
  }
  return null;
}

/** The cloud service a folder syncs with, by name; `null` when it is in none
 *  this knows. */
export function cloudName(folder: string, t: TFunction): string | null {
  const found = cloudOf(folder);
  if (!found) return null;
  switch (found.cloud) {
    case "googleDrive": return "Google Drive";
    case "icloud": return t("sharing.icloud");
    case "dropbox": return "Dropbox";
    case "oneDrive": return "OneDrive";
  }
}

/** A folder as people know it: "Google Drive › Wedding" rather than the
 *  whole path. Outside a known cloud, its last two names. */
export function shortFolder(folder: string, t: TFunction): string {
  const parts = (path: string) => path.split(/[\\/]+/).filter(Boolean);
  const found = cloudOf(folder);
  if (found) {
    const rest = parts(found.rest);
    return [cloudName(folder, t), ...rest.slice(-2)].join(" › ");
  }
  return parts(folder).slice(-2).join(" › ") || folder;
}

/** The sentence under a shared Space's or page's title. */
export function withLine(share: SharedStatus, t: TFunction): string {
  const rest = others(share);
  if (rest.length === 0) return t("sharing.withAlone");
  if (rest.length === 1) return t("sharing.withOne", { name: rest[0].name });
  return t("sharing.withMany", { name: rest[0].name, count: rest.length - 1 });
}

/** Who wrote a page's last version, when it was another member: their name,
 *  or "<name>'s AI tool". `null` for this person and anyone else. */
export function sharedWriter(editedBy: string | null | undefined, shares: readonly SharedStatus[] | undefined, t: TFunction): string | null {
  const fromTeam = teamWriter(editedBy, t);
  if (fromTeam) return fromTeam;
  const found = /^(shared_person|shared_ai):([A-Za-z0-9_-]+)$/.exec(editedBy ?? "");
  if (!found || !shares) return null;
  const [, kind, id] = found;
  for (const share of shares) {
    const member = share.members.find((candidate) => candidate.id === id);
    if (member) return kind === "shared_ai" ? t("sharing.memberAi", { name: member.name }) : member.name;
  }
  return null;
}

/** The button that opens the shared folder, named after the platform's own
 * file manager: Finder on macOS, File Explorer on Windows, and a plain
 * "Open folder" where the platform is Linux or cannot be told. */
export function revealFolderLabel(
  t: TFunction,
  ua: string | undefined = globalThis.navigator?.userAgent,
): string {
  if (ua && /\b(Macintosh|Mac OS X)\b/.test(ua)) return t("sharing.showInFinder");
  if (ua && /\bWindows\b/.test(ua)) return t("sharing.showInExplorer");
  return t("sharing.showInFolder");
}

/** True when a Space syncs through a team server, or this computer hosts it
 *  for a team. */
export function isTeamShare(share: SharedStatus | undefined): boolean {
  return Boolean(share && (share.host || share.hosted));
}

/** The share of a Space by its name, compared the way Space names are. */
export function shareOfSpace(shares: readonly SharedStatus[] | undefined, name: string): SharedStatus | undefined {
  const key = name.trim().toLocaleLowerCase();
  return shares?.find((share) => share.kind === "space" && share.target.trim().toLocaleLowerCase() === key);
}

/** An address, a folder's path, an id, or a failure in the system's own words. */
const NOT_FOR_THE_PERSON = /[\\/{}]|[a-z0-9]_|[0-9a-f]{12}|(?:IO|DB|JSON|Embedding) error: | task: /;

/** Why a sharing step failed, for the screen (UX-SHARE-1, UX-SHARE-6): not
 *  reached, not allowed, or the service's own reason, worded by `reason`. Its
 *  reasons are in English, so they show only there, and one that holds a
 *  route, a path or an id shows nowhere. */
export function shareFailure(t: TFunction, error: unknown, reason: (message: string) => string = (message) => message): string {
  const said = daemonErrorMessage(error);
  // In a browser, `fetch` throws a TypeError when nothing answered.
  if (error instanceof TypeError || (said === null && isDaemonUnreachableError(error))) return t("setup.settingUp.daemonUnreachable");
  const message = said ?? (error instanceof Error ? error.message : String(error));
  if (/^the team server at \S+ (?:cannot|did not|answered) /.test(message)) return t("team.shareUnavailable");
  if (/^the team server no longer accepts this member key/.test(message)) return t("sharing.linkEnded");
  if (/^only the (?:person|team's owner) can |^the team server does not (?:let|host) /i.test(message)) return t("team.shareNotAllowed");
  if (/^this is not an invite link|^this invite key is not valid|^this is not a member key/.test(message)) return t("sharing.notAnInvite");
  if (/ is not encrypted: use an https:/.test(message)) return t("sharing.addressNotSafe");
  if (/ is not (?:a server address|an http\(s\) address)$|^the server address must not hold /.test(message)) return t("sharing.addressNotWhole");
  if (/ is not a Wenlan team server$/.test(message)) return t("sharing.noTeamThere");
  if (/ cannot be used here: it shares the whole library/.test(message)) return t("sharing.folderHoldsLibrary");
  if (/ cannot be used here: it shares /.test(message)) return t("sharing.alreadyShared");
  if (i18n.language.startsWith("en") && !NOT_FOR_THE_PERSON.test(message)) return reason(message);
  if (/^This place already holds another library/.test(message)) return t("githubFolder.why.two_libraries");
  if (/^Wenlan may not write in its /.test(message)) return t("setup.errors.permission");
  // Another try may not help these, so what kind of failure it was is still said.
  const { kind } = describeSetupError(message);
  return t(kind === "permission" || kind === "disk" || kind === "timeout" ? setupErrorHeadingKey(kind) : "pageFiles.failed");
}

/** Which team a shared Space belongs to: its team's id once the server has
 *  said, else its server; `null` for a Space on no team. The address is
 *  only a fallback key, never shown. */
export function teamKeyOf(share: SharedStatus | undefined): string | null {
  if (!share || share.kind !== "space") return null;
  if (share.team?.id) return `team:${share.team.id}`;
  if (share.host) return `host:${share.host.replace(/^[a-z][a-z0-9+.-]*:\/\//i, "").replace(/\/+$/, "")}`;
  return share.hosted ? "hosted" : null;
}

/** A team as people read it: the name its owner gave it, the same for
 *  everyone, or plain "Team" until it has one. */
export function teamLabel(t: TFunction, team: TeamInfo | null | undefined): string {
  return team?.name?.trim() || t("team.unnamed");
}

/** Why a team Space stopped syncing: this person's key no longer works, or
 *  the team's server cannot be reached for now (turned off, or offline).
 *  The second picks up again by itself. */
export function teamPausedText(t: TFunction, share: Pick<SharedStatus, "last">): string {
  return share.last?.paused?.includes("member key") ? t("team.pausedRemoved") : t("team.pausedOff");
}

export type TeamSpaceGroup<T> = {
  readonly key: string;
  /** The team, once its server has said; `null` before. */
  readonly team: TeamInfo | null;
  readonly spaces: T[];
};

/** Splits Spaces into the person's own (Private) and one group per team.
 *  Order inside each is kept. */
export function groupTeamSpaces<T extends { name: string }>(
  spaces: readonly T[],
  shares: readonly SharedStatus[] | undefined,
): { own: T[]; groups: TeamSpaceGroup<T>[] } {
  const own: T[] = [];
  const byTeam = new Map<string, { team: TeamInfo | null; spaces: T[] }>();
  for (const space of spaces) {
    const share = shareOfSpace(shares, space.name);
    const key = teamKeyOf(share);
    if (!key) {
      own.push(space);
      continue;
    }
    const group = byTeam.get(key) ?? { team: share?.team ?? null, spaces: [] };
    group.spaces.push(space);
    byTeam.set(key, group);
  }
  const groups = [...byTeam].map(([key, group]) => ({ key, team: group.team, spaces: group.spaces }));
  return { own, groups };
}
