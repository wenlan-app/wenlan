// SPDX-License-Identifier: AGPL-3.0-only
import { forwardRef, useEffect, useMemo, useRef } from "react";
import { GearSix, SidebarSimple } from "@phosphor-icons/react";
import { useTranslation } from "react-i18next";
import { useQuery } from "@tanstack/react-query";
import IdentityCard from "./IdentityCard";
import { PrimaryNavigation, SIDEBAR_RECENT_LISTED, type RecentNavigationPage } from "./navigation/PrimaryNavigation";
import { sectionCounts, useRecentPlaces, useRecentSectionPages, useSectionPages } from "./pages/useSectionPages";
import { howIWorkPageTitle } from "./skills/howIWorkModel";
import { rulePreview, rulesStoreReadable, rulesTotal, storeRuleTiles, useRulesOverview, useRulesStoreShown } from "./skills/RulesStoreList";
import { useRulesSetup, useRulesSetupRead } from "./skills/useRulesSetup";
import { ReviewEnvironmentBadge } from "./navigation/ReviewEnvironmentBadge";
import { SearchEntry } from "./SearchEntry";
import ActivityStatus from "./activity/ActivityStatus";
import { listHeldSkills, listSpaces, scanLocalSkills, type RegisteredSource } from "../../lib/tauri";
import { HELD_SKILLS_KEY, LOCAL_SKILLS_KEY } from "./skills/FindSkillsView";
import { useExampleWikiActive } from "../../lib/exampleWiki/mode";
import ServiceStatus from "./ServiceStatus";
import type { GlobalNavigation } from "./navigation/viewState";
import { movePinnedPage, unpinPage, usePinnedPages } from "./navigation/pinnedPages";
import { ICONS_SIDEBAR_WIDTH, type SidebarMode } from "./navigation/navigationPreferences";
import "./navigation/notes-sidebar.css";
import { isWebBuild } from "../../web/runtime";
import { isTeamMemberMode } from "../../web/team";
import { TeamAccountMenu } from "../../web/TeamAccountMenu";
import { useShownJoinedPageCount } from "./team/joinedLibrary";

interface SidebarProps {
  readonly activeNavigation?: GlobalNavigation | null;
  readonly hidden: boolean;
  readonly mode: SidebarMode;
  readonly onEntityClick: (entityId: string) => void;
  readonly onNavigateEntities?: () => void;
  readonly onNavigateGraph?: () => void;
  readonly onNavigateActivity?: () => void;
 /** Opens a source Activity reports as unreachable. */
 onOpenSource?: (source: RegisteredSource | null) => void;
  readonly activityCurrent?: boolean;
  /** Something on Activity waits for the person (UX-HOME-8). */
  readonly activityNeedsYou?: boolean;
  /** Opens the connect flow from "What your AI can do" when no tool is connected. */
  readonly onConnectTool?: () => void;
  readonly onNavigateHome?: () => void;
  readonly onNavigatePages?: () => void;
  readonly onNavigateSkills?: () => void;
  readonly onNavigateRules?: () => void;
  /** Recent opens a skill or a rules tile as a tab, as it opens a page. */
  readonly onOpenSkill?: (name: string) => void;
  readonly onOpenRule?: (key: string, title: string) => void;
  readonly onNavigateSettings?: () => void;
  readonly onNavigateSpaces?: (create: boolean) => void;
  /** The Private / team switch, above everything; only for someone on a team. */
  readonly switcher?: (compact: boolean) => React.ReactNode;
  readonly onOpenAbout?: () => void;
  readonly onOpenSearch?: (trigger: HTMLButtonElement) => void;
  readonly searchOpen?: boolean;
  readonly searchDisabled?: boolean;
  readonly onRequestClose?: () => void;
  readonly open?: boolean;
  readonly presentation?: "desktop" | "overlay";
  /** Opens a pinned or recently opened page; without it neither list shows. */
  readonly onOpenPinnedPage?: (pageId: string) => void;
  /** Opens a Space listed under Recent. */
  readonly onOpenSpace?: (spaceId: string, spaceName: string) => void;
  readonly activePageId?: string | null;
  readonly activeRecentTile?: { readonly kind: "skill" | "rule"; readonly id: string } | null;
}

function closeAfterNavigation<Arguments extends readonly unknown[]>(
  navigate: (...arguments_: Arguments) => void,
  close: (() => void) | undefined,
): (...arguments_: Arguments) => void;
function closeAfterNavigation<Arguments extends readonly unknown[]>(
  navigate: ((...arguments_: Arguments) => void) | undefined,
  close: (() => void) | undefined,
): ((...arguments_: Arguments) => void) | undefined;
function closeAfterNavigation<Arguments extends readonly unknown[]>(
  navigate: ((...arguments_: Arguments) => void) | undefined,
  close: (() => void) | undefined,
): ((...arguments_: Arguments) => void) | undefined {
  if (!navigate) return undefined;
  return (...arguments_: Arguments) => {
    navigate(...arguments_);
    close?.();
  };
}

export default function Sidebar({
  activeNavigation = null,
  hidden,
  mode,
  onEntityClick,
  onNavigateEntities,
  onNavigateGraph,
  onNavigateActivity,
  onOpenSource,
  activityCurrent = false,
  activityNeedsYou = false,
  onConnectTool,
  onNavigateHome,
  onNavigatePages,
  onNavigateSkills,
  onNavigateRules,
  onOpenSkill,
  onOpenRule,
  onNavigateSettings,
  onNavigateSpaces = () => {},
  switcher,
  onOpenAbout,
  onOpenSearch,
  searchOpen = false,
  searchDisabled = false,
  onRequestClose,
  open = !hidden,
  presentation = "desktop",
  onOpenPinnedPage,
  onOpenSpace,
  activePageId = null,
  activeRecentTile = null,
}: SidebarProps) {
  const web = isWebBuild();
  const teamMember = isTeamMemberMode();
  const { t } = useTranslation();
  // A pinned "How I work" page reads as it does in Recent: with its Space.
  const storedPins = usePinnedPages();
  const pinnedPages = useMemo(() => storedPins.map((pinned) => ({ ...pinned, title: howIWorkPageTitle(pinned, t) })), [storedPins, t]);
  const sections = useSectionPages();
  // Rules every tool gets live in the shared store, not in pages; count them
  // too so the sidebar never reads 0 while every tool has rules.
  const rulesQuery = useRulesOverview(!teamMember);
  // The saved rules count only where the Rules page shows them (UX-SKILL-55).
  // Quiet: the sidebar is on every screen, so it reads the status without polling it.
  const rulesSetup = useRulesSetup(!teamMember, { quiet: true });
  const rulesSetupRead = useRulesSetupRead(!teamMember, { quiet: true });
  const rulesOverview = rulesStoreReadable(rulesSetup) ? rulesQuery.data : undefined;
  const rulesStoreShown = useRulesStoreShown();
  const counts = sectionCounts(sections);
  // The same number as the Rules page's header and chips: every rule once.
  // Still loading: no number, rather than a count that grows when it arrives.
  if (counts.rules !== undefined) {
    // The saved rules answer only to the person (a tab that is not signed in as them gets none):
    // then the header has no number either, so the sidebar shows none rather than the pages alone.
    const storeUnread = !teamMember && rulesStoreShown && rulesStoreReadable(rulesSetup) && rulesQuery.data === undefined;
    if ((rulesQuery.isPending && rulesQuery.fetchStatus !== "idle") || (!teamMember && rulesSetupRead.loading) || storeUnread) delete counts.rules;
    else counts.rules = rulesTotal(rulesOverview, sections.bySection.rules);
  }
  // A joined team's pages live on its server; Docs lists them, so count them.
  const joinedPages = useShownJoinedPageCount();
  if (counts.docs !== undefined) {
    if (joinedPages === null) delete counts.docs;
    else counts.docs += joinedPages;
  }
  // Count the skill tiles, including skills only an AI tool has.
  const exampleWiki = useExampleWikiActive();
  const held = useQuery({ queryKey: HELD_SKILLS_KEY, queryFn: listHeldSkills, enabled: !teamMember && !exampleWiki, retry: false });
  const heldSkills = held.data ?? [];
  // A skill only an AI tool has is listed on the Skills page too, so it counts.
  const localSkills = useQuery({ queryKey: LOCAL_SKILLS_KEY, queryFn: scanLocalSkills, enabled: !teamMember && !exampleWiki, retry: false }).data ?? [];
  if (counts.skills !== undefined && !exampleWiki && !teamMember && held.isSuccess) {
    const heldNames = new Set(heldSkills.map((skill) => skill.name));
    // Each name once: two tools can have the same skill Wenlan does not hold yet.
    counts.skills = heldSkills.length + new Set(localSkills.filter((skill) => !heldNames.has(skill.name)).map((skill) => skill.name)).size;
  }
  // Recent is what was opened lately anywhere: pages, Spaces, and the skills
  // and rules that live on their lists without a page of their own.
  const skillNames = useMemo(() => held.data ? new Set(held.data.map((skill) => skill.name)) : null, [held.data]);
  const ruleTiles = useMemo(() => rulesOverview && !exampleWiki
    ? new Map([...storeRuleTiles(rulesOverview)].map(([key, heading]) => [key, rulePreview(heading ?? t("rulesSetup.store.general"))] as const))
    : null, [rulesOverview, exampleWiki, t]);
  const spaces = useQuery({ queryKey: ["spaces"], queryFn: listSpaces, enabled: !teamMember }).data ?? null;
  const recentPlaces = useRecentPlaces({ spaces, skills: skillNames, rules: ruleTiles, limit: SIDEBAR_RECENT_LISTED });
  const recentPageRows = useRecentSectionPages(sections.pages, SIDEBAR_RECENT_LISTED, sections.sectionOf);
  const recentPages: RecentNavigationPage[] = [
    ...recentPageRows.map((recent) => ({ id: recent.id, title: howIWorkPageTitle(recent.page, t), section: recent.section, kind: "page" as const, visitedAt: recent.visitedAt })),
    ...recentPlaces,
  ].sort((left, right) => right.visitedAt - left.visitedAt).slice(0, SIDEBAR_RECENT_LISTED)
    .map(({ visitedAt: _visitedAt, ...item }) => item);
  const openRecent = (item: RecentNavigationPage) => {
    if (item.kind === "space") onOpenSpace?.(item.id, item.title);
    else if (item.kind === "skill") onOpenSkill?.(item.id);
    else if (item.kind === "rule") onOpenRule?.(item.id, item.title);
  };
  const asideRef = useRef<HTMLElement>(null);
  const overlay = presentation === "overlay";
  const compact = !overlay && mode === "icons";
  const closeOverlay = overlay ? onRequestClose : undefined;
  const sidebarVisible = overlay ? open : !hidden;

  useEffect(() => {
    if (!overlay || !open) return;
    const first = asideRef.current?.querySelector<HTMLElement>("button, [href], input, select, textarea, [tabindex]:not([tabindex='-1'])");
    first?.focus();
  }, [open, overlay]);

  const trapFocus = (event: React.KeyboardEvent<HTMLElement>) => {
    if (event.key !== "Tab" || !overlay) return;
    const focusable = asideRef.current?.querySelectorAll<HTMLElement>("button:not(:disabled), [href], input:not(:disabled), select:not(:disabled), textarea:not(:disabled), [tabindex]:not([tabindex='-1'])");
    if (!focusable || focusable.length === 0) return;
    const first = focusable[0];
    const last = focusable[focusable.length - 1];
    if (event.shiftKey && document.activeElement === first) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && document.activeElement === last) {
      event.preventDefault();
      first.focus();
    }
  };

  return (
    <>
      {overlay && open && (
        <button
          aria-label={t("sidebar.close")}
          className="fixed inset-x-0 bottom-0 top-[52px] z-30 border-0 bg-black/40"
          onClick={onRequestClose}
          type="button"
        />
      )}
      <aside
        aria-hidden={!sidebarVisible}
        aria-label={t("sidebar.navigation")}
        className="memory-sidebar notes-workspace-sidebar"
        data-collapsed={hidden}
        data-open={sidebarVisible}
        data-presentation={presentation}
        data-sidebar-overlay={overlay && open ? "true" : undefined}
        inert={!sidebarVisible}
        onKeyDown={trapFocus}
        ref={asideRef}
        style={{
          backgroundColor: "var(--workspace-sidebar-background, var(--mem-sidebar))",
          borderRight: "none",
          boxSizing: "border-box",
          bottom: overlay ? 0 : undefined,
          height: overlay ? "auto" : "100%",
          left: overlay ? 0 : undefined,
          position: overlay ? "fixed" : "relative",
          top: overlay ? 52 : undefined,
          transform: overlay && !open ? "translateX(-100%)" : undefined,
          visibility: !sidebarVisible ? "hidden" : "visible",
          width: overlay ? 240 : hidden ? 0 : compact ? ICONS_SIDEBAR_WIDTH : "var(--workspace-sidebar-width, 240px)",
          zIndex: overlay ? 40 : 2,
        }}
      >
        {!web && switcher?.(compact)}
        {onOpenSearch && (
          <div className={`notes-sidebar-search${compact ? " notes-sidebar-search--compact" : ""}`}>
            <SearchEntry compact={compact} disabled={searchDisabled} expanded={searchOpen} onOpen={onOpenSearch} />
          </div>
        )}
        <div className="notes-icon-rail">
          <PrimaryNavigation
            active={activeNavigation}
            compact={compact}
            labels={{
              entities: t("sidebar.entities"),
              graph: t("sidebar.graph"),
              home: t("sidebar.home"),
              navigation: t("sidebar.navigation"),
              pages: t("sidebar.pages"),
              skills: t("sidebar.skills"),
              rules: t("sidebar.rules"),
              spaces: t("sidebar.spaces"),
              pinned: t("sidebar.pinnedPages"),
              recent: t("sidebar.recentPages"),
              counted: (label, count) => t("sidebar.sectionCount", { label, count }),
              unpin: (title) => t("sidebar.unpinNamed", { title }),
            }}
            counts={counts}
            recentPages={recentPages}
            onOpenRecent={closeAfterNavigation(openRecent, closeOverlay)}
            pinnedPages={pinnedPages}
            activePinnedPageId={activePageId}
            activeRecentTile={activeRecentTile}
            onOpenPinnedPage={closeAfterNavigation(onOpenPinnedPage, closeOverlay)}
            onUnpinPage={unpinPage}
            onMovePinnedPage={movePinnedPage}
            onNavigateEntities={teamMember ? undefined : closeAfterNavigation(onNavigateEntities, closeOverlay)}
            onNavigateGraph={teamMember ? undefined : closeAfterNavigation(onNavigateGraph, closeOverlay)}
            onNavigateHome={closeAfterNavigation(onNavigateHome, closeOverlay)}
            onNavigatePages={closeAfterNavigation(onNavigatePages, closeOverlay)}
            onNavigateSkills={closeAfterNavigation(onNavigateSkills, closeOverlay)}
            onNavigateRules={closeAfterNavigation(onNavigateRules, closeOverlay)}
            onNavigateSpaces={closeAfterNavigation(onNavigateSpaces, closeOverlay)}
          />
        </div>
        <div className={`notes-rail-utilities${compact ? " notes-rail-utilities--icons" : ""}`}>
          {/* The service speaks in Activity's place, so the footer keeps its rows. */}
          {sidebarVisible && !web && (
            <ServiceStatus compact={compact}>
              {onNavigateActivity && (
                <ActivityStatus
                  compact={compact}
                  current={activityCurrent}
                  needsYou={activityNeedsYou}
                  onOpenActivity={closeAfterNavigation(onNavigateActivity, closeOverlay)}
                  onOpenSource={closeAfterNavigation(onOpenSource, closeOverlay)}
                />
              )}
            </ServiceStatus>
          )}
          {/* With no home (UX-HOME-8) what home held is on Activity, so the
              browser gets its row too; it has no service to speak for it. */}
          {sidebarVisible && web && !onNavigateHome && onNavigateActivity && (
            <ActivityStatus
              compact={compact}
              current={activityCurrent}
              needsYou={activityNeedsYou}
              onOpenActivity={closeAfterNavigation(onNavigateActivity, closeOverlay)}
              onOpenSource={closeAfterNavigation(onOpenSource, closeOverlay)}
            />
          )}
          <ReviewEnvironmentBadge compact />
          {web && onNavigateSettings && (
            <button
              aria-label={t("identityCard.settings")}
              className={compact ? "notes-rail-button" : "notes-primary-link"}
              onClick={closeAfterNavigation(onNavigateSettings, closeOverlay)}
              title={compact ? t("identityCard.settings") : undefined}
              type="button"
            >
              <span aria-hidden="true" className="notes-navigation-glyph"><GearSix /></span>
              {!compact && <span>{t("identityCard.settings")}</span>}
            </button>
          )}
          {teamMember && (
            <TeamAccountMenu
              className={compact ? "notes-rail-button" : "notes-primary-link"}
              compact={compact}
              glyphClassName="notes-navigation-glyph"
            />
          )}
          {!web && <IdentityCard
            compact={compact}
            onOpenDetail={closeAfterNavigation(onEntityClick, closeOverlay)}
            onOpenSettings={closeAfterNavigation(onNavigateSettings, closeOverlay)}
            onOpenAbout={closeAfterNavigation(onOpenAbout, closeOverlay)}
            onConnectTool={closeAfterNavigation(onConnectTool, closeOverlay)}
          />}
        </div>
      </aside>
    </>
  );
}

/** Sidebar toggle button for use in the header. */
export const SidebarToggleButton = forwardRef<HTMLButtonElement, { readonly collapsed: boolean; readonly onToggle: () => void }>(function SidebarToggleButton({ collapsed, onToggle }, ref) {
  const { t } = useTranslation();
  return (
    <button
      aria-label={collapsed ? t("sidebar.show") : t("sidebar.hide")}
      data-sidebar-toggle="true"
      aria-expanded={!collapsed}
      ref={ref}
      onClick={onToggle}
      className="mem-icon-action workspace-panel-toggle"
      title={collapsed ? t("sidebar.show") : t("sidebar.hide")}
      type="button"
    >
      <SidebarSimple aria-hidden="true" size={18} />
    </button>
  );
});
