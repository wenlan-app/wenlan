// SPDX-License-Identifier: AGPL-3.0-only
import type { QueryClient } from "@tanstack/react-query";
import type { Page } from "./tauri";

const LOOK_EVERY_MS = 5_000;
/** A run of changes, such as a first sync, reads the lists again this often at
 *  most, and less often on a library so large that reading them takes long. */
const REST_MS = 15_000;
const REST_PER_READ = 20;
/** The list of pages the sidebar, the open tabs and the Pages row share. */
export const SHELL_PAGES_QUERY_KEY = ["pages", "inventory", "passive", "active"] as const;
/** The same pages as the Pages list reads them, marked as asked for by a person. */
const BROWSED_KEY = ["pages", "active"] as const;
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

  const look = async () => {
    if (looking || document.hidden || Date.now() < restUntil) return;
    const listed = client.getQueryState<Page[]>(SHELL_PAGES_QUERY_KEY);
    if (!listed?.data || listed.fetchStatus === "fetching") return;
    looking = true;
    try {
      const [active, archived] = await Promise.all([newest("active"), newest("archived")]);
      const list = client.getQueryData<Page[]>(SHELL_PAGES_QUERY_KEY) ?? [];
      const missing = active && !list.some((page) => page.id === active.id
        && page.version === active.version && page.last_modified === active.last_modified);
      const left = archived && list.some((page) => page.id === archived.id && page.version < archived.version);
      const why = [active, archived].map((page) => `${page?.id}:${page?.version}:${page?.last_modified}`).join(" ");
      // The same answer never asks twice, should the two reads ever disagree for good.
      if ((!missing && !left) || why === readFor) return;
      readFor = why;
      const began = Date.now();
      await Promise.all(LISTS.map((queryKey) => client.invalidateQueries({ queryKey })));
      // A read that failed is tried again on the next look.
      if (client.getQueryState(SHELL_PAGES_QUERY_KEY)?.status !== "success") readFor = "";
      else browse(client, list);
      restUntil = Date.now() + Math.max(REST_MS, REST_PER_READ * (Date.now() - began));
    } catch {
      // Wenlan is away: recoverFromRestart looks after that.
    } finally {
      looking = false;
    }
  };

  const timer = setInterval(() => void look(), LOOK_EVERY_MS);
  const shown = () => void look();
  document.addEventListener("visibilitychange", shown);
  return () => { clearInterval(timer); document.removeEventListener("visibilitychange", shown); };
}

/** No timer may read as a person (`EXPLICIT_BROWSE_QUERY_POLICY`), so the Pages
 *  list takes what is new from the list just read. What it already shows stays,
 *  except pages that left the list since it was read before. */
function browse(client: QueryClient, before: readonly Page[]) {
  const listed = client.getQueryData<Page[]>(SHELL_PAGES_QUERY_KEY) ?? [];
  client.setQueryData<Page[]>(BROWSED_KEY, (browsed) => {
    if (!browsed) return browsed;
    const now = new Map(browsed.map((page) => [page.id, page]));
    for (const page of listed) {
      const known = now.get(page.id);
      if (!known || known.version < page.version) now.set(page.id, page);
    }
    const still = new Set(listed.map((page) => page.id));
    for (const page of before) if (!still.has(page.id)) now.delete(page.id);
    return [...now.values()];
  });
}
