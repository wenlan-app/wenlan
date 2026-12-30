// SPDX-License-Identifier: AGPL-3.0-only
import type { QueryClient } from "@tanstack/react-query";
import type { Page } from "./tauri";

const LOOK_EVERY_MS = 5_000;
/** A run of changes, such as a first sync, reads the lists again this often at
 *  most, and less often on a library so large that reading them takes long. */
const REST_MS = 15_000;
const REST_PER_READ = 10;
/** The list of pages the sidebar, the open tabs and the Pages row share. */
export const SHELL_PAGES_QUERY_KEY = ["pages", "inventory", "passive", "active"] as const;
/** The same pages and the drafts as the Pages list reads them, marked as asked for by a person. */
const BROWSED_KEY = ["pages", "active"] as const;
const DRAFTS_KEY = ["pages", "draft"] as const;
/** Everywhere else a page, its folder or its Space is listed or counted. */
const LISTS = [
  ["pages", "inventory"], ["knowledge-folders"], ["recent-concepts"], ["recent-pages"],
  ["space-pages"], ["spaces"], ["spaces-page-counts"], ["sidebar-space-page-counts"],
] as const;

type Newest = (status: "active" | "archived") => Promise<Page | undefined>;

/** Pages also change outside this window: an AI tool writes one, or one
 *  arrives from another computer. While the window is visible this looks at the
 *  newest page and, when the list on screen does not have it, reads the lists
 *  again. It never reads an open page again: that one looks after itself. */
export function pagesKeepUp(client: QueryClient, newest: Newest): () => void {
  let looking = false;
  let restUntil = -Infinity;
  let readFor = "";
  let lastArchived: string | undefined;
  /** Pages the lists had before they were last read whole. */
  const had = new Set<string>();
  /** Pages seen leaving, until the Pages list was told. */
  const left = new Set<string>();

  const look = async () => {
    const shell = client.getQueryState<Page[]>(SHELL_PAGES_QUERY_KEY);
    if (looking || document.hidden || !shell?.data || shell.fetchStatus === "fetching") return;
    looking = true;
    try {
      if (Date.now() >= restUntil) {
        // Whichever list was read last is right. When that is the Pages list, read this one too.
        if (pagesReadSince(client)) await readLists(shell.data, (await newestNow()).why);
        else await readAgain();
      }
      browse(client, left);
    } catch {
      // Wenlan is away: recoverFromRestart looks after that.
    } finally {
      looking = false;
    }
  };

  const newestNow = async () => {
    const [active, archived] = await Promise.all([newest("active"), newest("archived")]);
    const [is, was] = [active, archived].map((page) => `${page?.id}:${page?.version}:${page?.last_modified}`);
    return { active, archived, was, why: `${is} ${was}` };
  };

  const readAgain = async () => {
    const { active, archived, was, why } = await newestNow();
    const shell = client.getQueryState<Page[]>(SHELL_PAGES_QUERY_KEY);
    const before = shell?.data ?? [];
    const missing = active && !before.some((page) => page.id === active.id
      && page.version === active.version && page.last_modified === active.last_modified);
    // Only the newest archived page is seen, so any new one may stand for
    // several: on the first look, one archived since the list was read.
    const gone = lastArchived === undefined
      ? archived && (Date.parse(archived.last_modified) + 1_000 >= (shell?.dataUpdatedAt ?? 0)
        || before.some((page) => page.id === archived.id && page.version < archived.version))
      : was !== lastArchived;
    // The same answer never asks twice, should the two reads ever disagree for good.
    if (why === readFor) return;
    readFor = why;
    lastArchived = was;
    if (archived) left.add(archived.id);
    if (!missing && !gone && !had.size) return;
    await readLists(before, why);
  };

  const readLists = async (before: readonly Page[], why: string) => {
    for (const page of before) had.add(page.id);
    // Settled only at the end: Wenlan may be away before the check below answers.
    readFor = "";
    const began = Date.now();
    await Promise.all(LISTS.map((queryKey) => client.invalidateQueries({ queryKey })));
    restUntil = Date.now() + Math.max(REST_MS, REST_PER_READ * (Date.now() - began));
    // A read that failed, or during which pages changed and so could skip one, is done again.
    const after = client.getQueryState<Page[]>(SHELL_PAGES_QUERY_KEY);
    const now = await newestNow();
    if (after?.status !== "success" || now.why !== why) { readFor = ""; return; }
    readFor = why;
    lastArchived = now.was;
    const listed = new Set(after.data?.map((page) => page.id));
    for (const id of had) if (!listed.has(id)) left.add(id);
    had.clear();
  };

  const timer = setInterval(() => void look(), LOOK_EVERY_MS);
  const shown = () => void look();
  document.addEventListener("visibilitychange", shown);
  return () => { clearInterval(timer); document.removeEventListener("visibilitychange", shown); };
}

/** The Pages list was read after the shell's and says something else. */
function pagesReadSince(client: QueryClient): boolean {
  const shell = client.getQueryState<Page[]>(SHELL_PAGES_QUERY_KEY);
  const browsed = client.getQueryState<Page[]>(BROWSED_KEY);
  if (!shell?.data || !browsed?.data || browsed.fetchStatus === "fetching") return false;
  if (browsed.dataUpdatedAt <= shell.dataUpdatedAt) return false;
  const versions = new Map(shell.data.map((page) => [page.id, page.version]));
  return browsed.data.length !== versions.size || browsed.data.some((page) => versions.get(page.id) !== page.version);
}

/** No timer may read as a person (`EXPLICIT_BROWSE_QUERY_POLICY`), so the Pages
 *  list takes what is new from the shell's list when that was read later. What
 *  it already shows stays, except pages that were seen leaving. */
function browse(client: QueryClient, left: Set<string>) {
  const shell = client.getQueryState<Page[]>(SHELL_PAGES_QUERY_KEY);
  const browsed = client.getQueryState<Page[]>(BROWSED_KEY);
  if (!shell?.data || !browsed?.data || browsed.fetchStatus === "fetching") return;
  if (browsed.dataUpdatedAt > shell.dataUpdatedAt) return;
  const active = new Set(shell.data.map((page) => page.id));
  for (const id of active) left.delete(id);
  const as = { updatedAt: shell.dataUpdatedAt };
  const now = new Map(browsed.data.map((page) => [page.id, page]));
  const news = shell.data.filter((page) => (now.get(page.id)?.version ?? -1) < page.version);
  if (news.length || browsed.data.some((page) => left.has(page.id))) {
    for (const page of news) now.set(page.id, page);
    for (const id of left) now.delete(id);
    client.setQueryData<Page[]>(BROWSED_KEY, [...now.values()], as);
  }
  // A draft published or deleted in another window is no draft here either.
  const drafts = client.getQueryState<Page[]>(DRAFTS_KEY);
  if (drafts?.fetchStatus === "fetching") return;
  const still = drafts?.data?.filter((page) => !active.has(page.id) && !left.has(page.id));
  if (still && still.length !== drafts?.data?.length) client.setQueryData<Page[]>(DRAFTS_KEY, still, as);
  left.clear();
}
