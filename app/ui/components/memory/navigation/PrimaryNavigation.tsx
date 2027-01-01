import { useEffect, useState, type ReactNode } from "react";
import { CaretDown, CaretRight, House, ListChecks, Pulse, PuzzlePiece, Stack, X } from "@phosphor-icons/react";
import { TopicIcon } from "../entities/TopicIcon";
import type { GlobalNavigation } from "./viewState";
import { SpaceMark } from "./SpaceMark";
import { NAVIGATION_DESTINATION_ORDER } from "./navigationPreferences";
import type { PinnedPage } from "./pinnedPages";
import { useFolded } from "../pages/sidebarPlace";
import type { PageSection } from "../pages/pageSections";
import { PageIcon } from "../assets/PageIcon";

/** Something the person opened lately, with the part of the left side it
 *  belongs to: a page (in its section), a Space, or a skill or rule that
 *  lives on the Skills or Rules list without a page of its own. */
export type RecentNavigationPage = {
  readonly id: string;
  readonly title: string;
  readonly section: PageSection | "spaces";
  /** A page when left out. */
  readonly kind?: "page" | "space" | "skill" | "rule" | "team-page";
};
/** How many recently opened things the left side lists. Eight fills the room
 *  under the rows on an ordinary window and still reads at a glance; on a
 *  short window the left side scrolls. */
export const SIDEBAR_RECENT_LISTED = 8;
export const NEW_SIDEBAR_ORDER = ["activity", "rules", "skills"] as const;
/** Shrunk to icons there is no list, so Pages has a row that brings it back. */
const NEW_SIDEBAR_ICONS = ["activity", "pages", "rules", "skills"] as const;
const SIDEBAR_RECENT_SHOWN = 3;

type PrimaryNavigationLabels = {
  readonly entities: string;
  readonly activity?: string;
  readonly graph: string;
  readonly home: string;
  readonly navigation: string;
  readonly pages: string;
  readonly skills: string;
  readonly plugins: string;
  readonly rules: string;
  readonly spaces: string;
  /** Heads the pinned pages. */
  readonly pinned?: string;
  /** Heads the recently opened pages. */
  readonly recent?: string;
  /** "Unpin {{title}}", with the title already filled in by the caller. */
  readonly unpin?: (title: string) => string;
};

type PrimaryNavigationProps = {
  readonly active: GlobalNavigation | "activity" | null;
  readonly compact?: boolean;
  readonly labels: PrimaryNavigationLabels;
  readonly onNavigateEntities?: () => void;
  readonly onNavigateGraph?: () => void;
  readonly onNavigateHome?: () => void;
  readonly onNavigatePages?: () => void;
  readonly onNavigateSkills?: () => void;
  readonly onNavigateRules?: () => void;
  readonly onNavigateSpaces: (create: boolean) => void;
  /** What was opened lately, newest first, across Docs, Skills, Rules and Spaces. */
  readonly recentPages?: readonly RecentNavigationPage[];
  /** Opens a recent Space, skill or rule; pages open as pinned pages do. */
  readonly onOpenRecent?: (item: RecentNavigationPage) => void;
  /** Pages the person pinned, in their order (UX-FIND-6). */
  readonly pinnedPages?: readonly PinnedPage[];
  readonly activePinnedPageId?: string | null;
  /** The skill or rule whose tab is the open view, so its Recent row reads as open. */
  readonly activeRecentTile?: { readonly kind: "skill" | "rule" | "team-page"; readonly id: string } | null;
  readonly onOpenPinnedPage?: (id: string) => void;
  readonly onUnpinPage?: (id: string) => void;
  readonly onMovePinnedPage?: (id: string, beforeId: string | null) => void;
  readonly newSidebar?: boolean;
  readonly onNavigateActivity?: () => void;
  readonly activityNeedsYou?: boolean;
  /** The new sidebar's list of Spaces, folders and pages, under Recent. */
  readonly pagesSection?: ReactNode;
  /** Whether a page is open in a tab; Recent leaves it out. */
  readonly isPageOpen?: (pageId: string) => boolean;
  readonly pageChange?: (pageId: string) => ReactNode;
};

type NavButtonProps = {
  readonly active: boolean;
  readonly compact?: boolean;
  readonly icon: React.ReactNode;
  readonly label: string;
  readonly onClick?: () => void;
};

function NavButton({ active, compact = false, icon, label, onClick }: NavButtonProps) {
  if (!onClick) return null;
  return (
    <button
      aria-current={active ? "page" : undefined}
      aria-label={label}
      className={compact ? "notes-rail-button" : "notes-primary-link"}
      data-active={active ? "true" : undefined}
      onClick={onClick}
      title={compact ? label : undefined}
      type="button"
    >
      <span aria-hidden="true" className="notes-navigation-glyph">{icon}</span>
      {!compact && <span>{label}</span>}
    </button>
  );
}

const iconStyle = { color: "currentColor" } as const;
const homeIcon = <House aria-hidden="true" data-navigation-icon="home" focusable="false" size={16} style={iconStyle} weight="regular" />;
const pageIcon = <Stack aria-hidden="true" data-navigation-icon="wiki-stack" focusable="false" size={16} style={iconStyle} weight="regular" />;
const skillIcon = <PuzzlePiece aria-hidden="true" data-navigation-icon="skills" focusable="false" size={16} style={iconStyle} weight="regular" />;
const ruleIcon = <ListChecks aria-hidden="true" data-navigation-icon="rules" focusable="false" size={16} style={iconStyle} weight="regular" />;
const entityIcon = <TopicIcon data-navigation-icon="entities" size={16} style={iconStyle} />;
const graphIcon = <svg aria-hidden="true" data-navigation-icon="graph" height="16" style={iconStyle} viewBox="0 0 24 24" width="16"><circle cx="5" cy="6" fill="none" r="2" stroke="currentColor" strokeWidth="2" /><circle cx="19" cy="6" fill="none" r="2" stroke="currentColor" strokeWidth="2" /><circle cx="12" cy="18" fill="none" r="2" stroke="currentColor" strokeWidth="2" /><path d="M7 6h10M6 8l5 8M18 8l-5 8" fill="none" stroke="currentColor" strokeWidth="2" /></svg>;

export function PrimaryNavigation({
  active,
  compact = false,
  labels,
  onNavigateEntities,
  onNavigateGraph,
  onNavigateHome,
  onNavigatePages,
  onNavigateSkills,
  onNavigateRules,
  onNavigateSpaces,
  recentPages = [],
  onOpenRecent,
  pinnedPages = [],
  activePinnedPageId = null,
  activeRecentTile = null,
  onOpenPinnedPage,
  onUnpinPage,
  onMovePinnedPage,
  newSidebar = false,
  onNavigateActivity,
  activityNeedsYou = false,
  pagesSection,
  isPageOpen,
  pageChange,
}: PrimaryNavigationProps) {
  const [draggedPin, setDraggedPin] = useState<string | null>(null);
  const [starredOpen, setStarredOpen] = useState(true);
  const [recentFolded, setRecentFolded] = useFolded("recent");
  // Recent as it stood when one of its pages was clicked. That page is now
  // open in a tab, yet its row stays, lit, until the person moves to another.
  const [clicked, setClicked] = useState<{ readonly id: string; readonly rows: readonly string[] } | null>(null);
  const openPageId = activePinnedPageId ?? (activeRecentTile?.kind === "team-page" ? activeRecentTile.id : null);
  useEffect(() => {
    if (openPageId) setClicked(current => current?.id === openPageId ? current : null);
  }, [openPageId]);
  const options = {
    activity: {
      icon: <span className="notes-new-sidebar-activity-icon">
        <Pulse aria-hidden="true" data-navigation-icon="activity" size={16} />
        {activityNeedsYou && <i aria-hidden="true" />}
      </span>,
      onClick: onNavigateActivity,
    },
    home: { icon: homeIcon, onClick: onNavigateHome },
    pages: { icon: pageIcon, onClick: onNavigatePages },
    skills: { icon: skillIcon, onClick: onNavigateSkills },
    rules: { icon: ruleIcon, onClick: onNavigateRules },
    spaces: { icon: <SpaceMark active={active === "spaces"} inheritColor />, onClick: () => onNavigateSpaces(false) },
    graph: { icon: graphIcon, onClick: onNavigateGraph },
    entities: { icon: entityIcon, onClick: onNavigateEntities },
  };
  const destinations = newSidebar
    ? (compact ? NEW_SIDEBAR_ICONS : NEW_SIDEBAR_ORDER).map(key => ({ key, label: labels[key] ?? "", ...options[key] }))
    : NAVIGATION_DESTINATION_ORDER
      .filter((key) => key !== "entities" && (key !== "home" || onNavigateHome !== undefined))
      .map((key) => ({ key, label: key === "skills" ? labels.plugins : labels[key], ...options[key] }));
  const newRecent = () => {
    const listed = recentPages.filter(page => !pinnedPages.some(pin => pin.id === page.id));
    // None of them left means the window shows the other side now.
    const kept = clicked?.rows.flatMap(id => listed.find(page => page.id === id) ?? []) ?? [];
    if (kept.length > 0 && kept.length === clicked?.rows.length) return kept;
    const available = listed.filter(page => !clicked?.rows.includes(page.id) && !isPageOpen?.(page.id));
    return [...kept, ...available].slice(0, SIDEBAR_RECENT_SHOWN);
  };
  const recent = compact ? [] : newSidebar ? newRecent() : recentPages.slice(0, SIDEBAR_RECENT_LISTED);
  // An open page is lit in the list of pages, where it has a row or a folder.
  // Rules and Skills keep their own row lit: their folders are not in that list.
  const openPageListed = newSidebar && !compact && activePinnedPageId !== null && active !== "rules" && active !== "skills";
  const sectionLabel: Record<PageSection | "spaces", string> = { docs: labels.pages, skills: labels.skills, rules: labels.rules, spaces: labels.spaces };
  const sectionIcon: Record<PageSection | "spaces", ReactNode> = {
    docs: pageIcon,
    skills: skillIcon,
    rules: ruleIcon,
    spaces: <SpaceMark active={false} inheritColor />,
  };

  const foldHeading = (label: string | undefined, open: boolean, toggle: () => void) => (
    <button className="notes-rail-heading notes-starred-toggle" aria-expanded={open} onClick={toggle} type="button">
      {label}
      {open ? <CaretDown aria-hidden="true" /> : <CaretRight aria-hidden="true" />}
    </button>
  );

  return (
    <nav aria-label={labels.navigation} className={`notes-rail-nav${newSidebar ? " notes-rail-nav--new" : ""}${compact ? " notes-rail-nav--icons" : " notes-rail-nav--labels"}`}>
      {destinations.map((destination) => (
        <NavButton active={active === destination.key && !openPageListed}
          compact={compact} icon={destination.icon} key={destination.key} label={destination.label} onClick={destination.onClick} />
      ))}
      {onOpenPinnedPage && (!newSidebar || !compact) && pinnedPages.length > 0 && (
        <div aria-label={labels.pinned} className="notes-pinned-pages" role="group">
          {newSidebar ? foldHeading(labels.pinned, starredOpen, () => setStarredOpen(!starredOpen)) : !compact && labels.pinned && <p aria-hidden="true" className="notes-rail-heading">{labels.pinned}</p>}
          {(!newSidebar || starredOpen) && pinnedPages.map((page) => (
            <div
              className="notes-pinned-page"
              data-dragging={draggedPin === page.id ? "true" : undefined}
              draggable={!compact && !!onMovePinnedPage}
              key={page.id}
              onDragEnd={() => setDraggedPin(null)}
              onDragOver={(event) => { if (draggedPin && draggedPin !== page.id) event.preventDefault(); }}
              onDragStart={(event) => {
                setDraggedPin(page.id);
                event.dataTransfer.effectAllowed = "move";
                // The Linux app's web view never drops a drag that carries nothing.
                event.dataTransfer.setData("application/x-wenlan-star", page.id);
              }}
              onDrop={(event) => {
                event.preventDefault();
                if (draggedPin) {
                  // Dragged down, the page lands below the row it is dropped on,
                  // so one row down moves it and the last place can be reached.
                  const from = pinnedPages.findIndex((pin) => pin.id === draggedPin);
                  const to = pinnedPages.findIndex((pin) => pin.id === page.id);
                  onMovePinnedPage?.(draggedPin, from !== -1 && from < to ? pinnedPages[to + 1]?.id ?? null : page.id);
                }
                setDraggedPin(null);
              }}
            >
              <button
                aria-current={activePinnedPageId === page.id ? "page" : undefined}
                aria-label={page.title}
                className={compact ? "notes-rail-button" : "notes-primary-link"}
                data-active={activePinnedPageId === page.id ? "true" : undefined}
                onClick={() => onOpenPinnedPage(page.id)}
                title={compact || newSidebar ? page.title : undefined}
                type="button"
              >
                {compact && (
                  <span aria-hidden="true" className="notes-navigation-glyph">
                    <span className="notes-pinned-page-initial">{[...page.title.trim()][0] ?? ""}</span>
                  </span>
                )}
                {!compact && newSidebar && <PageIcon size={16} />}
                {!compact && <span className="notes-pinned-page-title">{page.title}</span>}
              </button>
              {!compact && onUnpinPage && labels.unpin && (
                <button
                  aria-label={labels.unpin(page.title)}
                  className="notes-pinned-page-unpin"
                  onClick={() => onUnpinPage(page.id)}
                  title={labels.unpin(page.title)}
                  type="button"
                >
                  <X aria-hidden="true" size={12} />
                </button>
              )}
            </div>
          ))}
        </div>
      )}
      {onOpenPinnedPage && recent.length > 0 && (
        <div aria-label={labels.recent} className="notes-recent-pages" role="group">
          {newSidebar ? foldHeading(labels.recent, !recentFolded, () => setRecentFolded(!recentFolded)) : labels.recent && <p aria-hidden="true" className="notes-rail-heading">{labels.recent}</p>}
          {!(newSidebar && recentFolded) && recent.map((page) => {
            const isPage = (page.kind ?? "page") === "page";
            const current = isPage ? activePinnedPageId === page.id : !!activeRecentTile && activeRecentTile.kind === page.kind && activeRecentTile.id === page.id;
            return <button
              aria-current={current ? "page" : undefined}
              aria-label={page.title}
              aria-description={newSidebar ? undefined : sectionLabel[page.section]}
              className="notes-primary-link notes-recent-page"
              data-active={current ? "true" : undefined}
              data-section={page.section}
              key={`${page.kind ?? "page"}:${page.id}`}
              onClick={() => {
                if (newSidebar) setClicked({ id: page.id, rows: recent.map(row => row.id) });
                if (isPage) onOpenPinnedPage(page.id); else onOpenRecent?.(page);
              }}
              title={page.title}
              type="button"
            >
              {newSidebar ? <PageIcon size={16} /> : <span aria-hidden="true" className="notes-navigation-glyph">{sectionIcon[page.section]}</span>}
              {newSidebar ? <span className="notes-recent-lines"><span className="notes-pinned-page-title">{page.title}</span>{isPage && pageChange?.(page.id)}</span>
                : <span className="notes-pinned-page-title">{page.title}</span>}
            </button>;
          })}
        </div>
      )}
      {newSidebar && !compact && pagesSection}
    </nav>
  );
}
