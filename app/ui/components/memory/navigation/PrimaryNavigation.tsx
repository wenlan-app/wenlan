import { useState, type ReactNode } from "react";
import { CaretDown, CaretRight, House, ListChecks, Pulse, PuzzlePiece, Stack, X } from "@phosphor-icons/react";
import { TopicIcon } from "../entities/TopicIcon";
import type { GlobalNavigation } from "./viewState";
import { SpaceMark } from "./SpaceMark";
import { NAVIGATION_DESTINATION_ORDER } from "./navigationPreferences";
import type { PinnedPage } from "./pinnedPages";
import type { PageSection } from "../pages/pageSections";

/** Something the person opened lately, with the part of the left side it
 *  belongs to: a page (in its section), a Space, or a skill or rule that
 *  lives on the Skills or Rules list without a page of its own. */
export type RecentNavigationPage = {
  readonly id: string;
  readonly title: string;
  readonly section: PageSection | "spaces";
  /** A page when left out. */
  readonly kind?: "page" | "space" | "skill" | "rule";
};
/** How many recently opened things the left side lists. Eight fills the room
 *  under the rows on an ordinary window and still reads at a glance; on a
 *  short window the left side scrolls. */
export const SIDEBAR_RECENT_LISTED = 8;
export const NEW_SIDEBAR_ORDER = ["activity", "pages", "rules", "skills"] as const;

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
  readonly activeRecentTile?: { readonly kind: "skill" | "rule"; readonly id: string } | null;
  readonly onOpenPinnedPage?: (id: string) => void;
  readonly onUnpinPage?: (id: string) => void;
  readonly onMovePinnedPage?: (id: string, beforeId: string | null) => void;
  readonly newSidebar?: boolean;
  readonly onNavigateActivity?: () => void;
  readonly activityNeedsYou?: boolean;
  readonly spacesSection?: ReactNode;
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
  spacesSection,
  pageChange,
}: PrimaryNavigationProps) {
  const [draggedPin, setDraggedPin] = useState<string | null>(null);
  const [starredOpen, setStarredOpen] = useState(true);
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
    ? NEW_SIDEBAR_ORDER.map(key => ({ key, label: labels[key] ?? "", ...options[key] }))
    : NAVIGATION_DESTINATION_ORDER
      .filter((key) => key !== "entities" && (key !== "home" || onNavigateHome !== undefined))
      .map((key) => ({ key, label: key === "skills" ? labels.plugins : labels[key], ...options[key] }));
  const recent = compact ? [] : newSidebar
    ? recentPages.filter(page => (page.kind ?? "page") === "page" && !pinnedPages.some(pin => pin.id === page.id)).slice(0, 3)
    : recentPages.slice(0, SIDEBAR_RECENT_LISTED);
  // An open page lights its own row; with no row on screen, its section stays lit.
  const openPageListed = newSidebar && !compact
    && [...recent, ...(starredOpen ? pinnedPages : [])].some(page => page.id === activePinnedPageId);
  const sectionLabel: Record<PageSection | "spaces", string> = { docs: labels.pages, skills: labels.skills, rules: labels.rules, spaces: labels.spaces };
  const sectionIcon: Record<PageSection | "spaces", ReactNode> = {
    docs: pageIcon,
    skills: skillIcon,
    rules: ruleIcon,
    spaces: <SpaceMark active={false} inheritColor />,
  };

  const starredHeading = (
    <button className="notes-rail-heading notes-starred-toggle" aria-expanded={starredOpen}
      onClick={() => setStarredOpen(!starredOpen)} type="button">
      {labels.pinned}
      {starredOpen ? <CaretDown aria-hidden="true" /> : <CaretRight aria-hidden="true" />}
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
          {newSidebar ? starredHeading : !compact && labels.pinned && <p aria-hidden="true" className="notes-rail-heading">{labels.pinned}</p>}
          {(!newSidebar || starredOpen) && pinnedPages.map((page) => (
            <div
              className="notes-pinned-page"
              data-dragging={draggedPin === page.id ? "true" : undefined}
              draggable={!compact && !!onMovePinnedPage}
              key={page.id}
              onDragEnd={() => setDraggedPin(null)}
              onDragOver={(event) => { if (draggedPin && draggedPin !== page.id) event.preventDefault(); }}
              onDragStart={(event) => { setDraggedPin(page.id); event.dataTransfer.effectAllowed = "move"; }}
              onDrop={(event) => {
                event.preventDefault();
                if (draggedPin) onMovePinnedPage?.(draggedPin, page.id);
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
          {labels.recent && <p aria-hidden="true" className="notes-rail-heading">{labels.recent}</p>}
          {recent.map((page) => {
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
              onClick={() => isPage ? onOpenPinnedPage(page.id) : onOpenRecent?.(page)}
              title={page.title}
              type="button"
            >
              {!newSidebar && <span aria-hidden="true" className="notes-navigation-glyph">{sectionIcon[page.section]}</span>}
              <span className="notes-pinned-page-title">{page.title}</span>
              {newSidebar && pageChange?.(page.id)}
            </button>;
          })}
        </div>
      )}
      {newSidebar && spacesSection}
    </nav>
  );
}
