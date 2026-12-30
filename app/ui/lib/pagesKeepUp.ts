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
  /** Pages seen leaving. The Pages list cannot be asked, so it is told. */
  const left = new Set<string>();

  const look = async () => {
    const shell = client.getQueryState<Page[]>(SHELL_PAGES_QUERY_KEY);
    if (looking || document.hidden || !shell?.data || shell.fetchStatus === "fetching") return;
    looking = true;
    try {
      if (Date.now() >= restUntil) await readAgain();
      browse(client, left);
    } catch {
      // Wenlan is away: recoverFromRestart looks after that.
    } finally {
      looking = false;
    }
  };

  const newestNow = async () => {
    const [active, archived] = await Promise.all([newest("active"), newest("archived")]);
    const why = [active, archived].map((page) => `${page?.id}:${page?.version}:${page?.last_modified}`).join(" ");
    return { active, archived, why };
  };

  const readAgain = async () => {
    const { active, archived, why } = await newestNow();
    const before = client.getQueryData<Page[]>(SHELL_PAGES_QUERY_KEY) ?? [];
    const missing = active && !before.some((page) => page.id === active.id
      && page.version === active.version && page.last_modified === active.last_modified);
    const gone = archived && before.some((page) => page.id === archived.id && page.version < archived.version);
    // The same answer never asks twice, should the two reads ever disagree for good.
    if (why === readFor) return;
    readFor = why;
    if (archived) left.add(archived.id);
    if (!missing && !gone) return;
    const began = Date.now();
    await Promise.all(LISTS.map((queryKey) => client.invalidateQueries({ queryKey })));
    restUntil = Date.now() + Math.max(REST_MS, REST_PER_READ * (Date.now() - began));
    // A read that failed, or during which pages changed and so could skip one, is done again.
    const after = client.getQueryState<Page[]>(SHELL_PAGES_QUERY_KEY);
    if (after?.status !== "success" || (await newestNow()).why !== why) { readFor = ""; return; }
    const listed = new Set(after.data?.map((page) => page.id));
    for (const page of before) if (!listed.has(page.id)) left.add(page.id);
  };

  const timer = setInterval(() => void look(), LOOK_EVERY_MS);
  const shown = () => void look();
  document.addEventListener("visibilitychange", shown);
  return () => { clearInterval(timer); document.removeEventListener("visibilitychange", shown); };
}

/** No timer may read as a person (`EXPLICIT_BROWSE_QUERY_POLICY`), so the Pages
 *  list takes what is new from the list just read. What it already shows stays,
 *  except pages that were seen leaving. */
function browse(client: QueryClient, left: Set<string>) {
  const listed = client.getQueryData<Page[]>(SHELL_PAGES_QUERY_KEY) ?? [];
  const active = new Set(listed.map((page) => page.id));
  for (const id of active) left.delete(id);
  tell(client, BROWSED_KEY, (browsed) => {
    const now = new Map(browsed.map((page) => [page.id, page]));
    const news = listed.filter((page) => (now.get(page.id)?.version ?? -1) < page.version);
    if (!news.length && !browsed.some((page) => left.has(page.id))) return browsed;
    for (const page of news) now.set(page.id, page);
    for (const id of left) now.delete(id);
    return [...now.values()];
  });
  // A draft published or deleted in another window is no draft here either.
  tell(client, DRAFTS_KEY, (drafts) => (
    drafts.some((page) => active.has(page.id) || left.has(page.id))
      ? drafts.filter((page) => !active.has(page.id) && !left.has(page.id)) : drafts));
}

function tell(client: QueryClient, key: readonly string[], change: (pages: Page[]) => Page[]) {
  const query = client.getQueryState<Page[]>(key);
  if (!query?.data || query.fetchStatus === "fetching") return;
  const next = change(query.data);
  if (next !== query.data) client.setQueryData(key, next);
}
