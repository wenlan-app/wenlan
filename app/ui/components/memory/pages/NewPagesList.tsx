// SPDX-License-Identifier: AGPL-3.0-only
import { useQuery } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { CheckCircle } from "@phosphor-icons/react";
import { listRecentVersionChanges, type Page, type PageVersionChange, type SharedStatus } from "../../../lib/tauri";
import { isTeamMemberMode } from "../../../web/team";
import { PeopleIcon } from "../sharing/SharedWithLine";
import { others, pageShare, spaceShare } from "../sharing/sharing";
import { useScope } from "../team/scope";
import { PageIcon } from "../assets/PageIcon";
import { askablePages } from "../../onboarding/useGettingStartedState";
import { addedWhen } from "./WorkingOn";
import { readablePageContent } from "../page/original/originalContent";
import { displayTitle } from "../../../lib/displayTitle";
import { howIWorkPageTitle, isHowIWorkPage } from "../skills/howIWorkModel";

/** How many of the newest pages the Wiki home lists. */
export const NEW_PAGES_LISTED = 5;
/** How many pages Home's "Recently edited" holds: two full rows of four
 *  cards; a narrower window shows fewer whole rows, never a cut card. */
export const HOME_RECENT_LISTED = 6;

/** The newest pages worth opening: written from the user's material or by
 *  the user, newest first. Copies of brought-in files are not among them. */
export function newestPages(pages: readonly Page[], limit = NEW_PAGES_LISTED): Page[] {
  return [...askablePages(pages)]
    .sort((a, b) => (Date.parse(b.created_at) || 0) - (Date.parse(a.created_at) || 0))
    .slice(0, limit);
}

/**
 * The page's opening words for its card on Home: its first paragraph (a
 * page's short form), without Markdown marks or a heading that repeats the
 * title. An original's note of where it came from and the HTML it keeps are
 * not its words. Empty when the page has no prose yet.
 */
export function pagePreview(page: Pick<Page, "title" | "content" | "summary" | "creation_kind">): string {
  const body = readablePageContent(page).replace(/^---\n[\s\S]*?\n---\n?/, "");
  for (const block of body.split(/\n\s*\n/)) {
    const text = block
      .split("\n")
      .filter((line) => !/^\s*#{1,6}\s/.test(line) && !/^\s*(```|~~~|!\[)/.test(line))
      .join(" ")
      .replace(/!?\[\[([^\]|]+)(?:\|([^\]]+))?\]\]/g, (_, target, label) => label ?? target)
      .replace(/\[([^\]]+)\]\([^)]*\)/g, "$1")
      .replace(/[*_`>~]+/g, "")
      .replace(/^\s*[-+]\s+/, "")
      .replace(/\s+/g, " ")
      .trim();
    if (text && text !== page.title.trim()) return text;
  }
  return page.summary?.trim() ?? "";
}

/** A row of the home's recent list: whether the AI wrote the page, so the
 *  row can say so quietly. */
export interface RecentPage {
  readonly page: Page;
  readonly byAi: boolean;
  /** Unix seconds: when you last edited it, or when the AI wrote it. */
  readonly at: number;
}

/** How many of your newest saves say who wrote a page nobody edited. */
const OWN_SAVES_READ = 100;

/** "authored" says how few sources a page has, not who wrote it: an AI tool's
 *  page from a chat is one too. Until you edit it, the page itself can't say. */
const writerUnsaid = (page: Page) =>
  page.creation_kind === "authored" && page.user_edited !== true && page.human_edited_at == null;

/**
 * The home's recent list (UX-HOME-3): pages you edited, by when you last did,
 * and pages the AI newly wrote, by when it wrote them. The AI's small edits
 * don't bring a page back up. A page counts as yours once you wrote or edited
 * it. `ownSaves` are your newest saves, new pages included: they tell your
 * "authored" pages from an AI tool's. Without them, or on a page others share,
 * an "authored" page counts as yours.
 */
export function recentPages(
  pages: readonly Page[],
  limit = HOME_RECENT_LISTED,
  ownSaves?: readonly PageVersionChange[],
  shares?: readonly SharedStatus[],
): RecentPage[] {
  // Pages older than a full list's last save may be yours too.
  const readBackTo = ownSaves && ownSaves.length >= OWN_SAVES_READ ? ownSaves[ownSaves.length - 1].at * 1000 : 0;
  return askablePages(pages)
    .map((page) => {
      const created = Date.parse(page.created_at) || 0;
      const save = writerUnsaid(page) ? ownSaves?.find((own) => own.page_id === page.id) : undefined;
      // A page Wenlan holds back for its support (`truth`) is left out of the saves, whoever wrote it.
      const aiWrote = writerUnsaid(page) && !save && !page.truth && ownSaves !== undefined && created >= readBackTo
        && shares !== undefined && !pageShare(shares, page.id) && !(page.space && spaceShare(shares, page.space));
      const yours = page.user_edited === true || (page.creation_kind === "authored" && !aiWrote);
      const edited = page.human_edited_at ?? save?.at;
      return { page, byAi: !yours, at: !yours ? created : edited != null ? edited * 1000 : Date.parse(page.last_modified) || 0 };
    })
    .sort((a, b) => b.at - a.at)
    .slice(0, limit)
    .map(({ page, byAi, at }) => ({ page, byAi, at: Math.floor(at / 1000) }));
}

/**
 * The Wiki home's way into the library: the newest pages, one click each.
 * Before this the home had no page list at all, so pages an AI tool wrote
 * from the user's material were only reachable through the directory, which
 * stays hidden while the getting-started checklist is open and opens on an
 * empty "Recently used" list. Pages the AI tool is writing right now land
 * here too, ticked, so pressing "write pages" never takes the list away.
 */
export function NewPagesList({
  pages,
  onSelectPage,
  onBrowseAll,
  justWritten,
  shares,
}: {
  readonly pages: readonly Page[];
  readonly onSelectPage: (pageId: string) => void;
  readonly onBrowseAll?: () => void;
  /** Pages the current run wrote. */
  readonly justWritten?: ReadonlySet<string>;
  /** What this Wenlan shares; a shared page gets a small people mark. */
  readonly shares?: readonly SharedStatus[];
}) {
  const { t, i18n } = useTranslation();
  const scope = useScope();
  const unsaid = pages.filter(writerUnsaid).map((page) => page.id);
  // Asked again when a page joins, so its writer is never told from an older answer.
  const ownSaves = useQuery({
    queryKey: ["recentPageVersions", "home", unsaid],
    queryFn: () => listRecentVersionChanges(OWN_SAVES_READ),
    // A team's page may be another member's, and this list holds only yours.
    enabled: unsaid.length > 0 && !scope.team && !isTeamMemberMode(),
    staleTime: 30_000,
  });
  const rows = recentPages(pages, HOME_RECENT_LISTED, ownSaves.data, shares);
  if (rows.length === 0) return null;
  return (
    <section className="wiki-new-pages" data-testid="wiki-new-pages" aria-labelledby="wiki-new-pages-title">
      <header className="wiki-new-pages-header">
        <h2 id="wiki-new-pages-title">{t("pages.overview.recentTitle")}</h2>
        {onBrowseAll ? (
          <button type="button" className="wiki-new-pages-all" onClick={onBrowseAll}>
            {t("pages.overview.seeAllPages")}
          </button>
        ) : null}
      </header>
      <ul>
        {rows.map(({ page, byAi, at }) => {
          const fresh = justWritten?.has(page.id) === true;
          const title = displayTitle(howIWorkPageTitle(page, t));
          const preview = isHowIWorkPage(page) ? t("howIWork.page.preview") : pagePreview(page);
          // On a team's side every page is the team's: no mark says so on each.
          const share = scope.team ? undefined : pageShare(shares, page.id) ?? (page.space ? spaceShare(shares, page.space) : undefined);
          const sharedWith = share ? others(share).map((member) => member.name).join(", ") : "";
          return (
            <li key={page.id}>
              <button
                type="button"
                className="wiki-new-pages-row"
                data-fresh={fresh ? "true" : undefined}
                onClick={() => onSelectPage(page.id)}
              >
                <span className="wiki-new-pages-head">
                  {fresh ? (
                    <CheckCircle aria-hidden="true" weight="fill" size={16} className="wiki-new-pages-icon wiki-new-pages-icon--fresh" />
                  ) : (
                    <PageIcon className="wiki-new-pages-icon" size={16} />
                  )}
                  <span className="wiki-new-pages-title" title={title}>{title}</span>
                </span>
                <span className="wiki-new-pages-preview">{preview}</span>
                {/* Home counts nothing, sources included (UX-HOME-2). */}
                {fresh ? <span className="wiki-new-pages-meta">{t("pages.overview.justWritten")}</span>
                  : (
                    <span className="wiki-new-pages-by">
                      {share ? <span className="wiki-new-pages-shared" role="img" aria-label={sharedWith ? t("sharing.sharedMarker", { names: sharedWith }) : t("sharing.withAlone")} title={sharedWith ? t("sharing.sharedMarker", { names: sharedWith }) : t("sharing.withAlone")}><PeopleIcon className="wiki-new-pages-shared-icon" /></span> : null}
                      {byAi ? <>{t("pages.overview.aiWrote")}<span className="wiki-new-pages-dot" aria-hidden="true"> · </span></> : null}
                      {at > 0 ? addedWhen(i18n.language, at) : null}
                    </span>
                  )}
              </button>
            </li>
          );
        })}
      </ul>
    </section>
  );
}
