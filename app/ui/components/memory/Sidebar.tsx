// SPDX-License-Identifier: AGPL-3.0-only
import { forwardRef, useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { GearSix, SidebarSimple } from "@phosphor-icons/react";
import { useTranslation } from "react-i18next";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { AccountRow } from "./AccountRow";
import IdentityCard from "./IdentityCard";
import type { SettingsSection } from "./settings/SettingsSidebar";
import { useJoinedTeamLibrary, useRecentTeamPages } from "./team/joinedLibrary";
import { PrimaryNavigation, SIDEBAR_RECENT_LISTED, type RecentNavigationPage } from "./navigation/PrimaryNavigation";
import { useRecentPlaces, useRecentSectionPages, useSectionPages } from "./pages/useSectionPages";
import { howIWorkPageTitle } from "./skills/howIWorkModel";
import { rulePreview, rulesStoreReadable, storeRuleTiles, useRulesOverview } from "./skills/RulesStoreList";
import { useRulesSetup } from "./skills/useRulesSetup";
import { ReviewEnvironmentBadge } from "./navigation/ReviewEnvironmentBadge";
import { SearchEntry } from "./SearchEntry";
import ActivityStatus, { brokenSources } from "./activity/ActivityStatus";
import { getPageRevisions, listHeldSkills, listRegisteredSources, listSpaces, type RegisteredSource } from "../../lib/tauri";
import { HELD_SKILLS_KEY } from "./skills/FindSkillsView";
import { useExampleWikiActive } from "../../lib/exampleWiki/mode";
import ServiceStatus from "./ServiceStatus";
import type { GlobalNavigation } from "./navigation/viewState";
import { movePinnedPage, unpinPage, usePinnedPages } from "./navigation/pinnedPages";
import { ICONS_SIDEBAR_WIDTH, type SidebarMode } from "./navigation/navigationPreferences";
import "./navigation/notes-sidebar.css";
import { isWebBuild } from "../../web/runtime";
import { isTeamMemberMode } from "../../web/team";
import { TeamAccountMenu } from "../../web/TeamAccountMenu";
import { latestPageChange } from "./page/latestPageChange";
import { sharesForRow } from "./sharing/sharing";
import { pageLastShown, subscribeLastLooked } from "../../lib/lastLooked";
import { SCOPE_PRIVATE, useScope, scopeBlocked } from "./team/scope";

interface SidebarProps {
  readonly activeNavigation?: GlobalNavigation | "activity" | null;
  /** The screen beside the sidebar already says the side's pages could not load. */
  readonly scopeNoticeShown?: boolean;
  readonly hidden: boolean;
  readonly mode: SidebarMode;
  readonly onEntityClick: (entityId: string) => void;
  readonly onNavigateEntities?: () => void;
  readonly onNavigateGraph?: () => void;
  readonly onNavigateActivity?: () => void;
  /** The new sidebar's Activity row itself, where it differs from the other links there. */
  readonly onActivityRow?: () => void;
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
  readonly onNavigateSettings?: (section: SettingsSection) => void;
  readonly onNavigateSpaces?: (create: boolean) => void;
  /** The Private / team switch, above everything; only for someone on a team. */
  readonly switcher?: (compact: boolean) => React.ReactNode;
  readonly newSidebar?: boolean;
  /** The new sidebar's list of Spaces, folders and pages. */
  readonly pagesSection?: React.ReactNode;
  /** Whether a page is open in a tab; Recent leaves it out. */
  readonly isPageOpen?: (pageId: string) => boolean;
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
  /** Opens a page on a team's own server listed under Recent. */
  readonly onOpenTeamPage?: (teamId: string, pageId: string) => void;
  readonly activePageId?: string | null;
  readonly activeRecentTile?: { readonly kind: "skill" | "rule" | "team-page"; readonly id: string } | null;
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

export function shouldShowNewSidebar(enabled: boolean, teamMember: boolean): boolean {
  return enabled && !teamMember;
}

function PageChange({ id, space }: { id: string; space?: string | null }) {
  const { t } = useTranslation();
  const { team, teamData } = useScope();
  const client = useQueryClient();
  const { data } = useQuery({
    queryKey: ["page-revisions", id],
    queryFn: () => getPageRevisions(id),
    staleTime: 30_000,
    retry: false,
  });
  useEffect(() => client.getQueryCache().subscribe((event) => {
    if (event.type === "updated" && event.action.type === "invalidate" &&
        event.query.queryKey[0] === "page" && event.query.queryKey[1] === id) {
      void client.invalidateQueries({ queryKey: ["page-revisions", id] });
    }
  }), [client, id]);
  // The page line's change, while it is newer than the version last opened in the main view; a page never opened shows none.
  const change = latestPageChange(data, t, sharesForRow(teamData?.shares, space));
  const side = team?.key ?? SCOPE_PRIVATE;
  const lastOpened = useSyncExternalStore(subscribeLastLooked, () => pageLastShown(side, id));
  if (!change || lastOpened === undefined || change.item.version <= lastOpened) return null;
  return <span className="notes-new-sidebar-author">{t("sidebar.changedBy", { name: change.name })}</span>;
}

/** The old sidebar's Activity row, shown only while a source cannot be
 *  reached: the same warning, and the same way to the source. */
function BrokenSourcesStatus(props: {
  readonly compact: boolean;
  readonly current: boolean;
  readonly onOpenActivity: () => void;
  readonly onOpenSource: (source: RegisteredSource | null) => void;
}) {
  const sources = useQuery({ queryKey: ["registeredSources"], queryFn: () => listRegisteredSources(), refetchInterval: 60_000, retry: false });
  if (brokenSources(sources.data).length === 0) return null;
  return <ActivityStatus {...props} />;
}

export default function Sidebar({
  activeNavigation = null,
  scopeNoticeShown = false,
  hidden,
  mode,
  onEntityClick,
  onNavigateEntities,
  onNavigateGraph,
  onNavigateActivity,
  onActivityRow = onNavigateActivity,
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
  newSidebar = false,
  pagesSection,
  isPageOpen,
  onOpenAbout,
  onOpenSearch,
  searchOpen = false,
  searchDisabled = false,
  onRequestClose,
  open = !hidden,
  presentation = "desktop",
  onOpenPinnedPage,
  onOpenSpace,
  onOpenTeamPage,
  activePageId = null,
  activeRecentTile = null,
}: SidebarProps) {
  const web = isWebBuild();
  const teamMember = isTeamMemberMode();
  const { t } = useTranslation();
  const useNewSidebar = shouldShowNewSidebar(newSidebar, teamMember);
  const scope = useScope();
  const teamSide = useNewSidebar && !!scope.team;
  const { teamData } = scope;
  const blocked = scopeBlocked(scope);
  const showLists = !useNewSidebar || teamData?.ready !== false;
  const [wideSearchHint, setWideSearchHint] = useState(false);
  useEffect(() => {
    if (!useNewSidebar || typeof window.matchMedia !== "function") { setWideSearchHint(false); return; }
    const media = window.matchMedia("(min-width: 900px)");
    const update = () => setWideSearchHint(media.matches);
    update();
    media.addEventListener("change", update);
    return () => media.removeEventListener("change", update);
  }, [useNewSidebar]);
  const sections = useSectionPages();
  // A pinned "How I work" page reads as it does in Recent: with its Space.
  const storedPins = usePinnedPages();
  const pinnedPages = useMemo(() => storedPins
    .filter((pinned) => !useNewSidebar || sections.pages.some((page) => page.status === "active" && page.id === pinned.id))
    .map((pinned) => ({ ...pinned, title: howIWorkPageTitle(pinned, t) })), [storedPins, t, useNewSidebar, sections.pages]);
  const mixedRecent = !teamMember && !useNewSidebar;
  const rulesQuery = useRulesOverview(mixedRecent);
  const rulesSetup = useRulesSetup(mixedRecent, { quiet: true });
  const rulesOverview = rulesStoreReadable(rulesSetup) ? rulesQuery.data : undefined;
  const exampleWiki = useExampleWikiActive();
  const held = useQuery({ queryKey: HELD_SKILLS_KEY, queryFn: listHeldSkills, enabled: mixedRecent && !exampleWiki, retry: false });
  // Recent is what was opened lately anywhere: pages, Spaces, and the skills
  // and rules that live on their lists without a page of their own.
  const skillNames = useMemo(() => held.data ? new Set(held.data.map((skill) => skill.name)) : null, [held.data]);
  const ruleTiles = useMemo(() => rulesOverview && !exampleWiki
    ? new Map([...storeRuleTiles(rulesOverview)].map(([key, heading]) => [key, rulePreview(heading ?? t("rulesSetup.store.general"))] as const))
    : null, [rulesOverview, exampleWiki, t]);
  const spaces = useQuery({ queryKey: ["spaces"], queryFn: listSpaces, enabled: !teamMember }).data ?? null;
  const recentPlaces = useRecentPlaces({ spaces, skills: skillNames, rules: ruleTiles, limit: SIDEBAR_RECENT_LISTED });
  const recentPageRows = useRecentSectionPages(sections.pages, useNewSidebar ? Math.max(3, sections.pages.length) : SIDEBAR_RECENT_LISTED, sections.sectionOf);
  // A page on the team's own server is in no list of this library.
  const shownTeam = teamSide && !scope.teamPending ? scope.team : null;
  const teamLibrary = useJoinedTeamLibrary({ enabled: shownTeam !== null });
  const recentTeamRows = useRecentTeamPages(teamLibrary.data, shownTeam);
  const sidebarRecentPages: RecentNavigationPage[] = useNewSidebar
    ? [
      ...recentPageRows.map(recent => ({ id: recent.id, title: howIWorkPageTitle(recent.page, t), section: recent.section, visitedAt: recent.visitedAt })),
      ...recentTeamRows.map(recent => ({ id: recent.id, title: recent.title, section: "docs" as const, kind: "team-page" as const, visitedAt: recent.visitedAt })),
    ].sort((left, right) => right.visitedAt - left.visitedAt).map(({ visitedAt: _visitedAt, ...item }) => item)
    : [
    ...recentPageRows.map((recent) => ({ id: recent.id, title: howIWorkPageTitle(recent.page, t), section: recent.section, kind: "page" as const, visitedAt: recent.visitedAt })),
    ...recentPlaces,
  ].sort((left, right) => right.visitedAt - left.visitedAt).slice(0, SIDEBAR_RECENT_LISTED)
    .map(({ visitedAt: _visitedAt, ...item }) => item);
  const openRecent = (item: RecentNavigationPage) => {
    if (item.kind === "space") onOpenSpace?.(item.id, item.title);
    else if (item.kind === "skill") onOpenSkill?.(item.id);
    else if (item.kind === "rule") onOpenRule?.(item.id, item.title);
    else if (item.kind === "team-page") {
      const row = recentTeamRows.find(recent => recent.id === item.id);
      if (row) onOpenTeamPage?.(row.teamId, row.pageId);
    }
  };
  const asideRef = useRef<HTMLElement>(null);
  const overlay = presentation === "overlay";
  const compact = !overlay && mode === "icons";
  const openSettings = onNavigateSettings && (() => onNavigateSettings("general"));
  const closeOverlay = overlay ? onRequestClose : undefined;
  const sidebarVisible = overlay ? open : !hidden;

  // The new sidebar's drawer focuses its first control that can take focus.
  // Off, it tries the first control, as before, and a disabled one keeps
  // focus where it was.
  useEffect(() => {
    if (!overlay || !open) return;
    const first = asideRef.current?.querySelector<HTMLElement>(useNewSidebar
      ? "button:not(:disabled), [href], input:not(:disabled), select:not(:disabled), textarea:not(:disabled), [tabindex]:not([tabindex='-1']):not(:disabled)"
      : "button, [href], input, select, textarea, [tabindex]:not([tabindex='-1'])");
    first?.focus();
  }, [open, overlay, useNewSidebar]);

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
        data-side={teamSide ? "team" : undefined}
        inert={!sidebarVisible}
        onKeyDown={trapFocus}
        ref={asideRef}
        style={{
          // A team's side wears a very light tint of the team color, so it never looks like Private.
          backgroundColor: teamSide
            ? "color-mix(in srgb, var(--mem-accent-sage) 5%, var(--workspace-sidebar-background, var(--mem-sidebar)))"
            : "var(--workspace-sidebar-background, var(--mem-sidebar))",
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
        {useNewSidebar ? <div className={`notes-new-sidebar-place${compact ? " notes-new-sidebar-place--compact" : ""}`}>
          {switcher?.(compact)}
        </div> : !web && switcher?.(compact)}
        {onOpenSearch && (
          <div className={`notes-sidebar-search${compact ? " notes-sidebar-search--compact" : ""}${useNewSidebar ? " notes-sidebar-search--new" : ""}`}>
            <SearchEntry compact={compact} showShortcut={!useNewSidebar || wideSearchHint} disabled={searchDisabled} expanded={searchOpen} onOpen={onOpenSearch} />
          </div>
        )}
        <div className="notes-icon-rail">
          {useNewSidebar && teamData?.error && !(blocked && scopeNoticeShown) && <div className="scope-notice" role="alert">{t(blocked ? "sidebar.scopeLoadFailed" : "sidebar.spacesLoadFailed")} <button type="button" onClick={teamData.retry}>{t("sidebar.retry")}</button></div>}
          {useNewSidebar && blocked && !teamData?.error && <div className="scope-notice" role="status">{t("sidebar.loadingSpaces")}</div>}
          <PrimaryNavigation
            active={activeNavigation}
            compact={compact}
            labels={{
              entities: t("sidebar.entities"),
              activity: t("sidebar.activity"),
              graph: t("sidebar.graph"),
              home: t("sidebar.home"),
              navigation: t("sidebar.navigation"),
              pages: useNewSidebar ? t("sidebar.notes") : t("sidebar.pages"),
              skills: t("sidebar.skills"),
              plugins: t("sections.plugins"),
              rules: t("sidebar.rules"),
              spaces: t("sidebar.spaces"),
              pinned: t("sidebar.pinnedPages"),
              recent: t("sidebar.recentPages"),
              unpin: (title) => t("sidebar.unpinNamed", { title }),
            }}
            newSidebar={useNewSidebar}
            onNavigateActivity={closeAfterNavigation(onActivityRow, closeOverlay)}
            activityNeedsYou={activityNeedsYou}
            pagesSection={useNewSidebar && showLists && pagesSection}
            isPageOpen={isPageOpen}
            pageChange={useNewSidebar && sidebarVisible && !compact ? id => <PageChange id={id} space={recentPageRows.find(row => row.id === id)?.page.space} /> : undefined}
            recentPages={showLists ? sidebarRecentPages : []}
            onOpenRecent={closeAfterNavigation(openRecent, closeOverlay)}
            pinnedPages={showLists ? pinnedPages : []}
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
          {/* The new sidebar has Activity in its list, so a source that cannot be
              reached is said here only then, where the old sidebar says it. */}
          {sidebarVisible && useNewSidebar && (!web || !onNavigateHome) && onNavigateActivity && onOpenSource && (
            <BrokenSourcesStatus
              compact={compact}
              current={false}
              onOpenActivity={closeAfterNavigation(onNavigateActivity, closeOverlay)}
              onOpenSource={closeAfterNavigation(onOpenSource, closeOverlay)}
            />
          )}
          {/* The service speaks in Activity's place, so the footer keeps its rows. */}
          {sidebarVisible && !web && !useNewSidebar && (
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
          {sidebarVisible && web && !onNavigateHome && onNavigateActivity && !useNewSidebar && (
            <ActivityStatus
              compact={compact}
              current={activityCurrent}
              needsYou={activityNeedsYou}
              onOpenActivity={closeAfterNavigation(onNavigateActivity, closeOverlay)}
              onOpenSource={closeAfterNavigation(onOpenSource, closeOverlay)}
            />
          )}
          <ReviewEnvironmentBadge compact />
          {!web && !useNewSidebar && <IdentityCard
            compact={compact}
            onOpenDetail={closeAfterNavigation(onEntityClick, closeOverlay)}
            onOpenSettings={closeAfterNavigation(openSettings, closeOverlay)}
            onOpenAbout={closeAfterNavigation(onOpenAbout, closeOverlay)}
            onConnectTool={closeAfterNavigation(onConnectTool, closeOverlay)}
          />}
          {sidebarVisible && !web && useNewSidebar && <ServiceStatus compact={compact} />}
          {useNewSidebar && onNavigateSettings && (
            <AccountRow compact={compact} onOpenSettings={(section) => { onNavigateSettings(section); closeOverlay?.(); }} />
          )}
          {web && !useNewSidebar && openSettings && (
            <button
              aria-label={t("identityCard.settings")}
              className={compact ? "notes-rail-button" : "notes-primary-link"}
              onClick={closeAfterNavigation(openSettings, closeOverlay)}
              title={compact ? t("identityCard.settings") : undefined}
              type="button"
            >
              <span aria-hidden="true" className="notes-navigation-glyph"><GearSix data-navigation-icon="settings" /></span>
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
      <SidebarSimple aria-hidden="true" size={22} />
    </button>
  );
});
