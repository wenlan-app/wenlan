// SPDX-License-Identifier: AGPL-3.0-only
import { Fragment, useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Archive, CaretLeft, ShareNetwork } from "@phosphor-icons/react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { knowledgeFolderCreate, listHeldSkills, scanLocalSkills, type Page } from "../../../lib/tauri";
import { confirmAction } from "../../../lib/confirmAction";
import { formatTimeAgo } from "../../../lib/dateFormat";
import { exampleWikiActive, useExampleWikiActive } from "../../../lib/exampleWiki/mode";
import { isTeamMemberMode } from "../../../web/team";
import { useTeamAccess } from "../../../web/teamAccess";
import { pinPage, unpinPage, usePinnedPages } from "../navigation/pinnedPages";
import { displayTitle } from "../../../lib/displayTitle";
import { howIWorkPageTitle, howIWorkSpaceName, isHowIWorkPage } from "../skills/howIWorkModel";
import { RulesSetupSettings } from "../skills/RulesSetupSettings";
import { isSkillItem, SpaceRulesWaiting, useSpaceRulesWaiting } from "../skills/RulesNeedYou";
import { HELD_SKILLS_KEY, LOCAL_SKILLS_KEY } from "../skills/FindSkillsView";
import { PluginDirectory, PluginView } from "../skills/PluginSkillList";
import { TileSearch } from "../skills/TileSearch";
import { useTileListState } from "../skills/tileListMemory";
import { useRemovedNote } from "../skills/SkillsNeedYou";
import { localSkillsByName, SkillsList } from "../skills/SkillsList";
import { notHeldSkillEntries, offerSkillEntries, receivedSkillEntries, useHostTeamSkills } from "../skills/TeamSkills";
import { sameTeamServer } from "../team/TeamPage";
import { CommandText } from "../../../web/CommandText";
import { overviewHasRules, RulesStoreList, rulesStoreReadable, rulesTotal, TOOL_SYNC_ON_COMMAND, useReceivedTeamRules, useRulesOverview, useShownTeamRules, useTeamRulesSide } from "../skills/RulesStoreList";
import { reviewItemTools } from "../skills/RulesSetupReviews";
import { targetAgentId } from "../skills/RulesToolsHeader";
import { readHealth, useRulesSetup, useRulesSetupOffer, useRulesSetupRead, useRulesSetupReview } from "../skills/useRulesSetup";
import { RulesReadState } from "../skills/RulesReadState";
import { useScope } from "../team/scope";
import { JoinedTeamPages, joinedTeamHoldsDocs, useJoinedTeamLibrary, useShownJoinedSide } from "../team/joinedLibrary";
import { archivePageFromList, canArchivePage } from "./archiveWikiPage";
import { deleteWikiPage } from "./deleteWikiPage";
import { pageFolderPath } from "./pageInventory";
import { scopedFolders } from "./PageInventoryPanel";
import { pageSpaceContext } from "./pagePresentation";
import { RULES_FOLDER_NAMES, SKILLS_FOLDER_NAMES, folderSection, sectionFolderPath, topFolderIsASpaces, type PageSection } from "./pageSections";
import { SpaceFoldersPrompt } from "./SpaceFoldersPrompt";
import { KNOWLEDGE_FOLDERS_QUERY_KEY, useKnowledgeFolders } from "./useKnowledgeFolders";
import { useSectionPages } from "./useSectionPages";
import { useExperiment } from "../../../lib/experiments";
import { ARCHIVED_PAGES_QUERY_KEY, EXPLICIT_BROWSE_QUERY_POLICY, isKnowledgePage, listAllArchivedPagesExplicitBrowse } from "./listAllPages";
import "./archivedNotes.css";
import "./sectionList.css";

const directoryTabs = ["plugins", "skills", "connectors"] as const;
export type DirectoryTab = typeof directoryTabs[number];

export interface SectionListPageProps {
  readonly gone?: true;
  readonly directoryTab?: DirectoryTab;
  readonly onDirectoryTabChange?: (tab: DirectoryTab) => void;
  readonly section: PageSection;
  /** Docs only: the folder shown, or null for the top of Docs. */
  readonly folderPath?: string | null;
  readonly onBrowseFolder: (folderPath: string | null) => void;
  readonly onCreatePage: (folderPath?: string) => void;
  readonly onOpenDraft: (draftId: string, space: string | null) => void;
  readonly onOpenPage: (page: Page) => void;
  /** Opens a page by id (a rule's source, or the page an accept made). */
  readonly onOpenPageId: (pageId: string) => void;
  readonly onDeletePage?: (pageId: string) => void;
  readonly onArchiveOpenPage?: (pageId: string) => Promise<boolean>;
  /** Skills only: find and install other people's skills. */
  readonly onFindSkills?: () => void;
  /** Tells the shell which folder a new page lands in (the tab strip's +). */
  readonly onCreationFolderPathChange?: (path: string | null) => void;
  /** Docs only: opens a page of a team this computer joined. */
  readonly onOpenTeamPage?: (teamId: string, pageId: string) => void;
  /** Rules only: opens Skills, where a skill answer that holds back a rules change waits. */
  readonly onOpenSkills?: () => void;
  /** Rules only: the waiting change a link from an AI tool opens, once. */
  readonly openChange?: string | null;
  readonly onChangeOpened?: () => void;
  /** Skills only: opens a held skill as a tab, the way a doc opens. */
  readonly onOpenSkill?: (name: string) => void;
  /** Rules only: opens a rules tile that is not a page as a tab. */
  readonly onOpenRule?: (key: string, title: string) => void;
  /** Opens the archived pages. Docs holds the way back to them (UX-HOME-8). */
  readonly onBrowseArchived?: () => void;
  /** Docs only: opens the Add source flow, the first step of an empty library. */
  readonly onAddSource?: () => void;
  readonly onOpenGraph?: () => void;
}

type RowMenu = { readonly pageId: string; readonly x: number; readonly y: number; readonly invoker: HTMLElement };

function changedAt(page: Page): number {
  const value = Date.parse(page.last_modified || page.last_compiled || page.created_at);
  return Number.isFinite(value) ? Math.floor(value / 1000) : 0;
}

/** The list page of one section, in the main area: for Docs, folders as
 *  cards and then pages with when each last changed; for Skills and Rules,
 *  their pages. The left side never lists pages itself (UX-FIND-4). */
export function SectionListPage({
  gone,
  section,
  directoryTab,
  onDirectoryTabChange,
  folderPath = null,
  onBrowseFolder,
  onCreatePage,
  onOpenDraft,
  onOpenPage,
  onOpenPageId,
  onDeletePage,
  onArchiveOpenPage,
  onFindSkills,
  onCreationFolderPathChange,
  onOpenTeamPage,
  onOpenSkills,
  openChange,
  onChangeOpened,
  onOpenSkill,
  onOpenRule,
  onBrowseArchived,
  onAddSource,
  onOpenGraph,
}: SectionListPageProps) {
  const { t, i18n } = useTranslation();
  const locale = i18n.resolvedLanguage ?? i18n.language;
  const id = useId();
  const queryClient = useQueryClient();
  const exampleWiki = useExampleWikiActive();
  const teamAccess = useTeamAccess();
  const member = teamAccess.member;
  const scope = useScope();
  const rulesSetup = useRulesSetup(section !== "docs" && !member);
  const rulesOffer = useRulesSetupOffer(section === "rules" && !member);
  // The way back to archived pages, at the foot of Docs, only when there is one.
  const docsRoot = section === "docs" && folderPath === null && !exampleWiki && !scope.team && !member;
  const archiveEntry = !!onBrowseArchived && docsRoot;
  const archived = useQuery({
    queryKey: ARCHIVED_PAGES_QUERY_KEY,
    queryFn: listAllArchivedPagesExplicitBrowse,
    ...EXPLICIT_BROWSE_QUERY_POLICY,
    // Also read when there is no way to browse them (Home on): "No pages yet"
    // must not claim an empty library while archived pages exist.
    enabled: docsRoot,
  });
  const hasArchivedPages = (archived.data ?? []).some(isKnowledgePage);
  const hasArchived = archiveEntry && hasArchivedPages;
  // Busy, still busy or failed: say so (with Try again), never read as empty.
  const rulesRead = useRulesSetupRead(section !== "docs" && !member);
  // Until the first status read answers, whether there is a setup (and its
  // rules) is unknown: the page makes no claim, least of all "No rules yet".
  const rulesSetupUnknown = section === "rules" && (rulesRead.health !== "ok" || rulesRead.loading) && !rulesRead.hasData;
  // The rules every tool gets live in the shared store, not in pages, so the
  // Rules page shows them too; otherwise it reads "no rules" while every tool has some.
  // Stored rules stay visible after a restore turns delivery off: the store
  // still holds them.
  // Unreadable saved rules already say so above; the store has nothing to list.
  const showStore = section === "rules" && rulesStoreReadable(rulesSetup);
  const overview = useRulesOverview(showStore);
  // On a team's side, Rules lists that team's (UX-FIND-4), whatever the setup here.
  const teamRulesSide = useTeamRulesSide();
  const rulesSide = section === "rules" && !member ? teamRulesSide : null;
  const teamRules = useShownTeamRules(showStore, rulesSide);
  const waitingReview = useRulesSetupReview(showStore || (section === "skills" && !!rulesSetup));
  // What Wenlan asks about the person's own library waits on Private, never beside a team's things.
  const ownSide = scope.team === null && !scope.teamPending;
  const asksSpaceRules = section === "rules" && ownSide;
  const waitingSpaces = useSpaceRulesWaiting(asksSpaceRules);
  const waitingReviewKeys = new Map<string, string>();
  if (readHealth(waitingReview) !== "failed" && waitingReview.data) {
    for (const item of waitingReview.data.items) {
      // Skill proposals are answered on Skills. Other tool changes can open
      // the review row directly from that tool's rules tile.
      if (isSkillItem(item)) continue;
      for (const id of reviewItemTools(item, waitingReview.data)) {
        const tool = targetAgentId(id);
        if (!waitingReviewKeys.has(tool)) waitingReviewKeys.set(tool, item.kind === "personal_plan" ? `${item.plan.page_merge ? "move" : "plan"}:${item.id}` : `item:${item.id}`);
      }
    }
  }
  const waitingSpaceIds = new Map(waitingSpaces.spaces.map((space) => [space.space_name, space.space_id]));
  // A busy refresh keeps the last overview; one that failed otherwise is out of date.
  const overviewData = showStore && readHealth(overview) === "failed" ? undefined : overview.data;
  // The team's rules this computer hosts, or received from its teams, show as tiles too.
  const storeHasRules = (showStore && overviewHasRules(overviewData)) || teamRules.holds;
  // "No rules yet" waits for the overview, and never sits beside its load error.
  const storeSettledEmpty = !rulesSetupUnknown && !storeHasRules && (rulesSide ? teamRules.none : !showStore || overviewData !== undefined);
  const pinnedPages = usePinnedPages();
  const sections = useSectionPages(true);
  const folders = useKnowledgeFolders();
  const folderUnavailable = folders.isError || !!folders.data?.truncated;
  const folder = section === "docs" ? folderPath : null;
  const folderShown = useMemo(
    () => scopedFolders(sections.allPages, sections.pages, scope.teams.length > 0, Boolean(scope.team)),
    [sections.allPages, sections.pages, scope.teams.length, scope.team],
  );
  const sectionPages = sections.bySection[section];

  // Folders are cards only under Docs: a folder named Rules or Skills (and
  // what is in it) shows in its own section instead. A folder holding a
  // Docs page is always a card, whatever its name, so no page counted under
  // Docs is ever out of reach (a Space may itself be called Rules).
  const layout = sections.layout;
  const folderCards = useMemo(() => {
    if (section !== "docs" || folderUnavailable) return [];
    return (folders.data?.folders ?? [])
      .filter((item) => item.parent_path === (folder ?? "") && item.path !== (folder ?? "") && folderShown(item.path))
      .map((item) => ({
        ...item,
        count: sectionPages.filter((page) => {
          const path = pageFolderPath(page);
          return path === item.path || !!path?.startsWith(`${item.path}/`);
        }).length,
      }))
      .filter((item) => item.count > 0 || folderSection(item.path, layout) === "docs");
  }, [folder, folderShown, folderUnavailable, folders.data, layout, section, sectionPages]);

  const knownFolder = (path: string) => !!folders.data?.folders.some((item) => item.path === path);
  const rows = useMemo(() => {
    if (section !== "docs") return sectionPages;
    return sectionPages.filter((page) => {
      const path = pageFolderPath(page);
      if (folder !== null) return path === folder;
      // The top of Docs lists the pages in no folder, and every page while
      // folders cannot be read, so none is ever out of reach.
      return folderUnavailable || !path || !knownFolder(path);
    });
    // `knownFolder` reads `folders.data`, which is listed.
  }, [folder, folderUnavailable, folders.data, section, sectionPages]);

  // A new page lands in the folder in view; in Skills and Rules, in that
  // section's folder.
  const namedFolders = (folders.data?.folders ?? []).map((item) => item.path);
  const sectionFolder = section === "docs" ? folder : sectionFolderPath(section, namedFolders, layout);
  useEffect(() => {
    onCreationFolderPathChange?.(sectionFolder);
    return () => onCreationFolderPathChange?.(null);
  }, [onCreationFolderPathChange, sectionFolder]);

  const canWrite = !exampleWiki && !(member && teamAccess.writable.length === 0);
  const canCreateFolder = !exampleWiki && !member && !!folders.data && !folders.data.truncated;
  const [newOpen, setNewOpen] = useState(false);
  const [creating, setCreating] = useState(false);
  const [name, setName] = useState("");
  const [createPending, setCreatePending] = useState(false);
  const [createError, setCreateError] = useState(false);
  const newRef = useRef<HTMLDivElement>(null);
  const newButtonRef = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (!newOpen) return;
    newRef.current?.querySelector<HTMLElement>("[role='menuitem']:not([aria-disabled='true'])")?.focus();
    const onPointerDown = (event: PointerEvent) => {
      if (!newRef.current?.contains(event.target as Node)) setNewOpen(false);
    };
    document.addEventListener("pointerdown", onPointerDown);
    return () => document.removeEventListener("pointerdown", onPointerDown);
  }, [newOpen]);

  const newPage = async () => {
    if (section === "docs") { onCreatePage(folder ?? undefined); return; }
    if (sectionFolder !== null) { onCreatePage(sectionFolder); return; }
    // The section has no folder yet: make it, named as the section is, so
    // the page counts as a rule (or a skill) from its first save.
    const names = section === "rules" ? RULES_FOLDER_NAMES : SKILLS_FOLDER_NAMES;
    const label = t(section === "rules" ? "sidebar.rules" : "sidebar.skills");
    const folderName = names.includes(label) ? label : names[0];
    if (createPending) return;
    // Never somewhere else: a page made outside that folder would be a Docs
    // page, and a folder of that name inside a Space is that Space's alone.
    if (!canCreateFolder || topFolderIsASpaces(folderName, layout)) { toast(t("sections.noFolder", { section: label })); return; }
    setCreatePending(true);
    try {
      const made = await knowledgeFolderCreate("", folderName);
      void queryClient.invalidateQueries({ queryKey: KNOWLEDGE_FOLDERS_QUERY_KEY });
      onCreatePage(made.path);
    } catch {
      toast(t("sections.noFolder", { section: label }));
    } finally {
      setCreatePending(false);
    }
  };
  const createFolder = async (event: React.FormEvent) => {
    event.preventDefault();
    if (exampleWikiActive() || !name.trim() || createPending || !canCreateFolder) return;
    setCreatePending(true);
    setCreateError(false);
    try {
      const parentPath = folder ?? "";
      const result = await knowledgeFolderCreate(parentPath, name.trim());
      queryClient.setQueryData(KNOWLEDGE_FOLDERS_QUERY_KEY, { folders: [...(folders.data?.folders ?? []), { path: result.path, parent_path: parentPath, name: name.trim() }], truncated: false });
      setCreating(false);
      setName("");
      void queryClient.invalidateQueries({ queryKey: KNOWLEDGE_FOLDERS_QUERY_KEY });
    } catch {
      setCreateError(true);
    } finally {
      setCreatePending(false);
    }
  };
  const closeFolderForm = () => {
    setCreating(false);
    setCreateError(false);
    requestAnimationFrame(() => newButtonRef.current?.focus());
  };

  // A page row's own menu: open, pin, archive, delete (UX-FIND-6).
  const [menu, setMenu] = useState<RowMenu | null>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const menuPage = menu ? sectionPages.find((page) => page.id === menu.pageId) : undefined;
  const busyRef = useRef(false);
  useLayoutEffect(() => {
    if (!menu) return;
    const element = menuRef.current;
    if (!element) return;
    const bounds = element.getBoundingClientRect();
    const x = Math.max(8, Math.min(menu.x, window.innerWidth - bounds.width - 8));
    const y = Math.max(8, Math.min(menu.y, window.innerHeight - bounds.height - 8));
    if (x !== menu.x || y !== menu.y) setMenu((current) => current ? { ...current, x, y } : current);
    element.querySelector<HTMLElement>("[role='menuitem']")?.focus();
    const dismiss = () => setMenu(null);
    const onPointerDown = (event: PointerEvent) => {
      if (!menuRef.current?.contains(event.target as Node)) dismiss();
    };
    document.addEventListener("pointerdown", onPointerDown);
    window.addEventListener("resize", dismiss);
    window.addEventListener("scroll", dismiss, true);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      window.removeEventListener("resize", dismiss);
      window.removeEventListener("scroll", dismiss, true);
    };
  }, [menu]);
  const openRow = (page: Page) => {
    if (page.status === "draft") onOpenDraft(page.id, pageSpaceContext(page) ?? null);
    else onOpenPage(page);
  };
  const deleteRow = async (page: Page) => {
    if (member || busyRef.current || exampleWikiActive()) return;
    busyRef.current = true;
    const confirmed = await confirmAction(t("pageDetail.deleteConfirm"), {
      confirm: t("pageDetail.deletePage"),
      cancel: t("common.cancel"),
    });
    // The example may have opened while the question was up.
    if (!confirmed || exampleWikiActive()) { busyRef.current = false; return; }
    try {
      await deleteWikiPage(queryClient, page);
      onDeletePage?.(page.id);
    } catch {
      toast(t("pageDetail.deleteError"));
    } finally {
      busyRef.current = false;
    }
  };
  const openMenuAt = (page: Page, invoker: HTMLElement, x: number, y: number) => setMenu({ pageId: page.id, invoker, x, y });

  // Rules the AI drew from pages and nobody answered yet are one row of the
  // setup's list (RulesNeedYou); they count only after Accept (UX-SKILL-1).
  // A Space's own accepted rules live on its pages: one line per Space,
  // opening that page. Any other rules page stays listed under its own label.
  const [menuSlot, setMenuSlot] = useState<HTMLElement | null>(null);
  const spaceRulePages = section === "rules" ? rows.filter((page) => page.status === "active" && ruleSpace(page)) : [];
  const spacePageCount = new Map<string, number>();
  for (const page of spaceRulePages) spacePageCount.set(ruleSpace(page), (spacePageCount.get(ruleSpace(page)) ?? 0) + 1);
  const pageRows = section === "rules" ? rows.filter((page) => !spaceRulePages.includes(page)) : rows;

  // The list goes by the name of the sidebar row that opens it.
  const [newSidebarChoice] = useExperiment("new-sidebar");
  const newSidebar = newSidebarChoice && !isTeamMemberMode();
  const sectionTitle = t(section === "docs" ? (newSidebar ? "sidebar.notes" : "sidebar.pages") : section === "skills" ? "sidebar.skills" : "sidebar.rules");
  // With no folders above them, the pages need no label that repeats the title.
  const pagesLabel = section === "docs" && (!newSidebar || folder !== null || folderCards.length > 0);
  const folderName = folder === null ? null : folder.split("/").pop() ?? folder;
  const parentPath = folder === null ? null : folder.includes("/") ? folder.slice(0, folder.lastIndexOf("/")) : null;
  const parentName = parentPath === null ? sectionTitle : parentPath.split("/").pop() ?? parentPath;
  // The person's own skills live in Wenlan's skill store, not in pages: list
  // them here too, so the Skills page never reads empty while they exist.
  const skillsRoot = section === "skills" && folder === null && !member && !exampleWiki;
  // On a team's side Skills lists only that team's skills, as Rules lists only
  // its rules (useRulesStoreShown); while the team is loading or failed, none.
  const teamSide = skillsRoot && (scope.team !== null || !!scope.teamPending);
  const ownSkills = skillsRoot && !teamSide;
  const hostedSide = teamSide && !!scope.team?.hosted;
  const heldSkills = useQuery({ queryKey: HELD_SKILLS_KEY, queryFn: listHeldSkills, enabled: ownSkills || hostedSide, retry: false });
  const localSkills = useQuery({ queryKey: LOCAL_SKILLS_KEY, queryFn: scanLocalSkills, enabled: ownSkills, retry: false });
  // A disabled query still hands back what another view cached (the sidebar
  // always loads the held skills), so only the Skills list reads them: skills
  // never show on Rules or Docs.
  // The team's skills (UX-SKILL-SHARE-3): the owner's shared ones on the
  // computer that hosts a team, and those a teammate's computer received.
  // The Review build has no team commands, as on the Rules page (useRulesStoreShown).
  const teamSkillsShown = skillsRoot && !scope.teamPending && !__WENLAN_REVIEW__;
  const hostSkills = useHostTeamSkills(teamSkillsShown);
  const { received: allReceived, settled: receivedSettled, failed: receivedFailed, retry: retryReceived } = useReceivedTeamRules(teamSkillsShown);
  // A change offered to a shared skill waits for the owner (UX-SKILL-SHARE-4): its tile comes first.
  const sideTeam = teamSide ? scope.team : null;
  // On a team's side only what that team sent shows: its tiles and its notices, never another team's.
  const receivedSkills = teamSide && allReceived
    ? { ...allReceived, teams: allReceived.teams.filter((team) => !!sideTeam?.host && sameTeamServer(team.url, sideTeam.host)) } : allReceived;
  // On a team's side, the hosted team's tiles come from this computer and a
  // joined team's from what its server sent.
  const hostShown = !teamSide || !!sideTeam?.hosted;
  const receivedTiles = receivedSkillEntries(receivedSkills, t);
  const teamSkillTiles = teamSkillsShown ? [...hostShown ? offerSkillEntries(hostSkills.offers, hostSkills.team, t) : [], ...receivedTiles, ...hostShown ? notHeldSkillEntries(hostSkills.rows, hostSkills.team, t) : []] : [];
  // The hosted team's side shows the owner's skills shared with it, and no other.
  const sharedNames = new Set((hostSkills.rows ?? []).map((row) => row.name));
  const heldRows = ownSkills ? heldSkills.data ?? [] : hostedSide ? (heldSkills.data ?? []).filter((skill) => sharedNames.has(skill.name)) : [];
  const heldNames = new Set(heldRows.map((skill) => skill.name));
  // The skills the AI tools have that Wenlan doesn't hold yet. The daemon's
  // scan already leaves out the folders it placed for a team (UX-SKILL-SHARE-3).
  // Each name once, with every tool that has a copy: two tools can have the same skill.
  const localLeft = useMemo(() => localSkillsByName((ownSkills && heldSkills.isSuccess ? localSkills.data ?? [] : [])
    .filter((skill) => !heldNames.has(skill.name))),
    // `heldNames` follows `heldSkills.data`.
    [ownSkills, heldSkills.isSuccess, heldSkills.data, localSkills.data]);
  // Held skills whose own folder a tool still has: one tool's skill can be given to the rest.
  const localHeld = useMemo(() => (ownSkills && heldSkills.isSuccess ? localSkills.data ?? [] : []).filter((skill) => heldNames.has(skill.name)),
    [ownSkills, heldSkills.isSuccess, heldSkills.data, localSkills.data]);
  // A skill with a page is listed once as a tile; other pages keep their rows.
  const skillNames = new Set([...heldNames, ...localLeft.map((skill) => skill.name)]);
  const shownPageRows = section === "skills" ? pageRows.filter((page) => !(page.status === "active" && skillNames.has(page.title))) : pageRows;
  // A removal can still be undone from the list, so its line keeps the list on screen.
  const removedNote = useRemovedNote();
  const updateNames = [
    ...readHealth(waitingReview) === "failed" ? [] : [...waitingReview.data?.updated ?? [], ...waitingReview.data?.sent ?? [], ...waitingReview.data?.removed ?? []].map((line) => line.name),
    ...removedNote.map((note) => note.name),
  ];
  const extraUpdates = new Set(updateNames.filter((name) => !skillNames.has(name)));
  // One search for the Skills page: the list's box narrows its tiles and, while
  // the box is on screen, the cards that need the person above them.
  const skillListState = useTileListState("skills");
  // A team's Skills is laid out as Private's: the same header and panel, with its title in place of the tabs.
  const SectionBody = skillsRoot ? "div" : Fragment;
  const [localTab, setLocalTab] = useState<DirectoryTab>("skills");
  const [directoryQuery, setDirectoryQuery] = useState("");
  const directorySection = useRef<HTMLElement>(null);
  const savedScroll = useRef<{ element: Element; top: number } | null>(null);
  const pluginTrigger = useRef<HTMLElement | null>(null);
  const pluginBack = useRef<HTMLButtonElement>(null);
  const [openPlugin, setOpenPlugin] = useState<{ key: string; from: DirectoryTab; skill?: string; query: string } | null>(null);

  const tab = ownSkills ? directoryTab ?? localTab : "skills";
  const directory = ownSkills && tab !== "skills";
  const selectTab = (next: DirectoryTab) => {
    if (tab === next) return;
    setNewOpen(false);
    setDirectoryQuery("");
    (onDirectoryTabChange ?? setLocalTab)(next);
  };
  const labels = { plugins: t("sections.plugins"), skills: t("sidebar.skills"), connectors: t("sections.connectors") };
  const showPlugin = (key: string, skill?: string) => {
    pluginTrigger.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    let element: Element | null = directorySection.current?.parentElement ?? null;
    while (element && !/(auto|scroll)/.test(getComputedStyle(element).overflowY)) element = element.parentElement;
    element ??= document.scrollingElement;
    if (element) savedScroll.current = { element, top: element.scrollTop };
    setOpenPlugin({ key, from: tab, skill, query: tab === "skills" ? skillListState.query : directoryQuery });
    if (element) element.scrollTop = 0;
  };
  const closePlugin = () => {
    if (!openPlugin) return;
    if (openPlugin.from === "skills") skillListState.setQuery(openPlugin.query);
    else setDirectoryQuery(openPlugin.query);
    setOpenPlugin(null);
  };
  useLayoutEffect(() => {
    if (openPlugin) pluginBack.current?.focus({ preventScroll: true });
    else if (pluginTrigger.current) {
      pluginTrigger.current.focus({ preventScroll: true });
      pluginTrigger.current = null;
      if (savedScroll.current) savedScroll.current.element.scrollTop = savedScroll.current.top;
      savedScroll.current = null;
    }
  }, [openPlugin]);
  useEffect(() => {
    if (!openPlugin) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); closePlugin(); }
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  });

  const pluginSkills = ownSkills ? heldSkills.data?.pluginSkills?.filter(row => row.names.length) : undefined;
  const showSkillList = skillsRoot && (pluginSkills?.length ?? 0) + heldRows.length + localLeft.length + extraUpdates.size + teamSkillTiles.length > 0;
  const skillSearch = showSkillList ? {
    query: skillListState.query,
    describe: (name: string) => heldRows.find((skill) => skill.name === name)?.description ?? localLeft.find((skill) => skill.name === name)?.description,
  } : undefined;
  // The Rules header and chips count each rule once.
  const ruleCount = section === "rules" && !rulesSide && sections.settled && (!showStore || overview.data !== undefined)
    ? rulesTotal(showStore ? overviewData : undefined, sections.bySection.rules) : null;
  // The total shows once: on the "All" chip when the store's chips are there, else in the header.
  const title = folderName ?? (ruleCount && !showStore ? t("sections.titleCount", { title: sectionTitle, count: ruleCount }) : sectionTitle);
  // A joined team's pages live on its server: Docs lists them on its side.
  const joinedSide = useShownJoinedSide();
  const teamDocs = section === "docs" && folder === null && joinedSide !== null;
  const joinedLibrary = useJoinedTeamLibrary({ enabled: teamDocs });
  const teamPagesShown = teamDocs && joinedTeamHoldsDocs(joinedLibrary, joinedSide);
  // "No skills yet" only after the skill lists answered: while they load (a real setup takes a while) the page says nothing wrong.
  const skillsPending = ownSkills ? heldSkills.isPending || localSkills.isPending : teamSide && (!!scope.teamPending || (hostedSide ? (!hostSkills.settled && !hostSkills.failed) || heldSkills.isPending : !receivedSettled));
  // A team's side whose skills couldn't be read says so, with Retry, never "No skills yet":
  // the hosted team's from the held skills and what it shares, a joined team's from what it sent.
  const heldFailed = heldSkills.isError && heldSkills.data === undefined;
  const teamFailed = rulesSide ? teamRules.failed
    : teamSkillsShown && teamSide && (hostedSide ? heldFailed || hostSkills.failed : receivedFailed);
  const retryTeam = () => { if (rulesSide) { teamRules.retry(); return; } if (!hostedSide) { retryReceived(); return; } if (heldFailed) void heldSkills.refetch(); if (hostSkills.failed) hostSkills.retry(); };
  // A joined team whose server can't be reached and that sent nothing yet.
  // A joined team with no tiles here: its link ended, it was not asked yet
  // (still loading), or its server was not reached.
  const quietTeams = (teamSide && !hostedSide && teamSkillTiles.length === 0 ? receivedSkills?.teams
    : rulesSide && !rulesSide.hosted && !teamRules.holds ? teamRules.received?.teams : undefined) ?? [];
  const linkEndedTeam = quietTeams.find((team) => team.link_ended);
  const notAskedYet = !linkEndedTeam && quietTeams.some((team) => team.not_asked);
  const unreachableTeam = linkEndedTeam || notAskedYet ? undefined : quietTeams.find((team) => !team.reachable);
  const empty = !teamFailed && !unreachableTeam && !linkEndedTeam && !notAskedYet && !skillsPending && !teamPagesShown && !pluginSkills?.length && heldRows.length === 0 && localLeft.length === 0 && teamSkillTiles.length === 0 && sections.loaded && rows.length === 0 && folderCards.length === 0 && storeSettledEmpty;
  // Beside the folder tree the lists would only repeat it, so the tree is the
  // list and this side offers a start. The stylesheet picks one by whether the
  // tree is on screen; a team this computer joined has no tree of its pages.
  const besideTree = section === "docs" && !teamDocs && !empty && !sections.failed;
  const menuItems = !canWrite ? [] : [
    ...(section === "docs" && !member ? ["folder" as const] : []),
    // A team member's browser has no skills of its own to hold: the entry
    // shows wherever Wenlan is the person's own.
    ...(section === "skills" && onFindSkills && !member && !teamSide ? ["find" as const] : []),
  ];

  // The skill tiles are the "Skills" region; the page does not name a second one.
  return (
    <section ref={directorySection} className="section-list" data-section={section} data-beside-tree={besideTree ? "true" : undefined} data-testid="section-list" data-keeps-group-focus="" aria-busy={(sections.pending && !showSkillList) || (section === "docs" && folders.isPending)} aria-labelledby={showSkillList ? undefined : `${id}-title`}>
      {besideTree && (
        <div className="section-list-start">
          <p>{t(canWrite ? "sections.pickOrStart" : "sections.pick")}</p>
          {canWrite && <button type="button" className="section-list-new-button" onClick={() => void newPage()}>{t("pages.overview.newPage")}</button>}
        </div>
      )}
      {gone && <p className="section-list-state" role="status">{t(section === "skills" ? "rulesSetup.tile.skillGone" : "rulesSetup.tile.ruleGone")}</p>}
      {folder !== null && (
        <button type="button" className="section-list-back" onClick={() => onBrowseFolder(parentPath)}>
          <CaretLeft aria-hidden="true" size={12} />
          <span>{parentName}</span>
        </button>
      )}
      <header style={openPlugin ? { display: "none" } : undefined} className={skillsRoot ? "section-list-header directory-header" : "section-list-header"}>
        <h1 id={`${id}-title`} className={ownSkills ? "sr-only" : undefined}>{directory ? labels[tab] : title}</h1>
        {ownSkills && <div role="tablist" className="directory-tabs" aria-label={labels.plugins}>
          {directoryTabs.map((key, index) => (
            <button key={key} role="tab" id={`${id}-${key}`} data-directory={key}
              aria-selected={key === tab} aria-controls={`${id}-panel`} aria-label={labels[key]} data-label={key === "skills" && tab === key ? title : labels[key]}
              tabIndex={key === tab ? 0 : -1} type="button" onClick={() => selectTab(key)}
              onKeyDown={event => {
                const last = directoryTabs.length - 1;
                const target = event.key === "Home" ? 0 : event.key === "End" ? last
                  : event.key === "ArrowRight" ? (index + 1) % directoryTabs.length
                  : event.key === "ArrowLeft" ? (index + last) % directoryTabs.length : null;
                if (target === null) return;
                event.preventDefault();
                event.currentTarget.parentElement?.querySelectorAll("button")[target]?.focus();
                selectTab(directoryTabs[target]);
              }}>
              {key === "skills" && tab === key ? title : labels[key]}
            </button>
          ))}
        </div>}
        {!skillsRoot && showSkillList && <TileSearch key="skills" value={skillListState.query} onChange={skillListState.setQuery}
          label={t("rulesSetup.skillList.search")} />}
        {!directory && <div className="section-list-header-actions">
        {section === "docs" && onOpenGraph && <button className="section-list-graph-button" onClick={onOpenGraph} type="button"><ShareNetwork aria-hidden="true" size={16} />{t("sidebar.graph")}</button>}
        {canWrite && (
          <div className="section-list-new" ref={newRef}>
            <button
              ref={newButtonRef}
              type="button"
              className="section-list-new-button"
              disabled={createPending}
              aria-haspopup={menuItems.length > 0 ? "menu" : undefined}
              aria-expanded={menuItems.length > 0 ? newOpen : undefined}
              onClick={() => { if (menuItems.length > 0) setNewOpen((open) => !open); else void newPage(); }}
            >
              {t("sections.new")}
            </button>
            {newOpen && (
              <div
                className="mem-popover-surface notes-folder-context-menu section-list-new-menu"
                role="menu"
                aria-label={t("sections.new")}
                onKeyDown={(event) => {
                  if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); setNewOpen(false); newButtonRef.current?.focus(); }
                  else if (event.key === "Tab") setNewOpen(false);
                  else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
                    const items = Array.from(event.currentTarget.querySelectorAll<HTMLElement>("[role='menuitem']"));
                    const index = items.indexOf(document.activeElement as HTMLElement);
                    if (items.length > 1) { event.preventDefault(); items[(index + (event.key === "ArrowDown" ? 1 : -1) + items.length) % items.length]?.focus(); }
                  }
                }}
              >
                <button type="button" role="menuitem" onClick={() => { setNewOpen(false); void newPage(); }}>{t("pages.overview.newPage")}</button>
                {menuItems.includes("folder") && (
                  <button type="button" role="menuitem" aria-disabled={!canCreateFolder} onClick={() => { if (!canCreateFolder) return; setNewOpen(false); setCreating(true); setCreateError(false); }}>{t("pages.folders.newFolder")}</button>
                )}
                {menuItems.includes("find") && (
                  <button type="button" role="menuitem" onClick={() => { setNewOpen(false); onFindSkills?.(); }}>{t("findSkills.entry")}</button>
                )}
              </div>
            )}
          </div>
        )}
        {/* The rules setup's "⋯" (Restore, Bring in) sits here, beside New. */}
        {section !== "docs" && rulesSetup && <span className="section-list-more" ref={setMenuSlot} />}
        </div>}
        {/* On the directory the search comes last, so it keeps its place on every tab and the Tab key follows what is seen. */}
        {skillsRoot && (directory ? <TileSearch key={tab} value={directoryQuery} onChange={setDirectoryQuery}
          label={t(tab === "plugins" ? "rulesSetup.skillList.searchPlugins" : "rulesSetup.skillList.searchConnectors")} />
          : showSkillList && <TileSearch key="skills" value={skillListState.query} onChange={skillListState.setQuery}
            label={t("rulesSetup.skillList.search")} />)}
      </header>

      {openPlugin && <>
        <button ref={pluginBack} type="button" className="section-list-back" onClick={closePlugin}>{t(openPlugin.from === "plugins" ? "rulesSetup.skillList.backPlugins" : openPlugin.from === "skills" ? "rulesSetup.skillList.backSkills" : "rulesSetup.skillList.backConnectors")}</button>
        <PluginView rows={heldSkills.data?.pluginSkills ?? []} connectors={heldSkills.data?.connectors ?? []} groupKey={openPlugin.key} highlight={openPlugin.skill} />
      </>}
      <SectionBody {...(ownSkills ? { style: openPlugin ? { display: "none" } : undefined, className: "directory-panel", id: `${id}-panel`, role: "tabpanel", "aria-labelledby": `${id}-${tab}` } : skillsRoot ? { className: "directory-panel" } : {})}>
      {directory ? (
        heldSkills.isPending ? <p role="status" className="section-list-state">{t("rulesSetup.skillList.directoryLoading")}</p>
          : heldSkills.isError || (tab === "plugins" ? !heldSkills.data.pluginSkills : !heldSkills.data.connectors) ? (
            <div role="alert" className="section-list-state">
              <p>{t("rulesSetup.skillList.directoryFailed")}</p>
              <button type="button" onClick={() => void heldSkills.refetch()}>{t("pageDetail.retry")}</button>
            </div>
          ) : <PluginDirectory key={tab} rows={heldSkills.data.pluginSkills ?? []} connectors={heldSkills.data.connectors ?? []}
            kind={tab} query={directoryQuery} onOpen={showPlugin} />
      ) : <>
      {(rulesSetup || rulesOffer) && ownSide && <RulesSetupSettings onSkills={section === "skills"} skillSearch={skillSearch} menuSlot={menuSlot} onOpenPageId={onOpenPageId}
        onOpenSkills={onOpenSkills} openChange={openChange} onChangeOpened={onChangeOpened} />}
      {section === "rules" && !rulesRead.refused && <RulesReadState health={rulesRead.health} retry={rulesRead.retry} className="section-list-state"
        failed={t(rulesRead.hasData ? "rulesSetup.statusStale" : "rulesSetup.statusReadFailed")} />}
      {section === "rules" && (rulesSide ? teamRules.loading && !notAskedYet : rulesRead.loading && rulesRead.health === "ok") && !sections.pending
        && <p className="section-list-state" role="status">{t("rulesSetup.loadingRules")}</p>}
      {/* The Spaces don't need the setup: only a busy setup read holds them back. */}
      {asksSpaceRules && !rulesSetup && !(rulesSetupUnknown && rulesRead.health !== "failed") && <SpaceRulesWaiting onOpenPage={onOpenPageId} />}
      {section === "docs" && ownSide && folder === null && !exampleWiki && <SpaceFoldersPrompt noteCount={sections.loaded ? sections.pages.length : null} />}

      {creating && (
        <form className="notes-folder-create section-list-folder-form" onSubmit={createFolder} onKeyDown={(event) => { if (event.key === "Escape" && !createPending) { event.preventDefault(); event.stopPropagation(); closeFolderForm(); } }}>
          <label htmlFor={`${id}-name`}>{t("pages.folders.folderName")}</label>
          <input id={`${id}-name`} autoFocus value={name} disabled={createPending} maxLength={100} onChange={(event) => setName(event.target.value)} />
          <div>
            <button type="submit" disabled={createPending || !name.trim()}>{t("pages.folders.create")}</button>
            <button type="button" onClick={closeFolderForm} disabled={createPending}>{t("pages.folders.cancel")}</button>
          </div>
          {createError && <p role="alert">{t("pages.folders.createError")}</p>}
        </form>
      )}

      {/* The directory is independent of the library pages that follow it. */}
      {teamFailed ? (
        <div role="alert" className="section-list-state">
          {rulesSide && teamRules.syncOff ? <CommandText i18nKey="rulesSetup.teamRulesSyncOff" command={TOOL_SYNC_ON_COMMAND} />
            : <p>{t(rulesSide ? "rulesSetup.teamRulesFailed" : hostedSide ? "rulesSetup.teamSkillsFailed" : "rulesSetup.teamReceivedSkillsFailed")}</p>}
          <button type="button" onClick={retryTeam}>{t("pageDetail.retry")}</button>
        </div>
      ) : linkEndedTeam ? (
        <p role="status" className="section-list-state">{t("team.joinedLinkEnded", { team: linkEndedTeam.team?.trim() || t("rulesSetup.store.teamReceived.theTeam") })}</p>
      ) : notAskedYet ? (
        <p role="status" className="section-list-state">{t(rulesSide ? "rulesSetup.loadingRules" : "rulesSetup.loadingSkills")}</p>
      ) : unreachableTeam ? (
        <p role="status" className="section-list-state">{t(rulesSide ? "rulesSetup.store.teamReceived.unreachableNone" : "rulesSetup.store.teamSkill.unreachableNone", { team: unreachableTeam.team?.trim() || t("rulesSetup.store.teamReceived.theTeam") })}</p>
      ) : showSkillList && <SkillsList pluginSkills={pluginSkills} onOpenPlugin={showPlugin} listState={skillListState} onOpen={(name) => onOpenSkill?.(name)} held={heldRows} local={localLeft} shareable={localHeld} toolIds={rulesSetup?.tools?.map((tool) => tool.id)} sharedCount={heldSkills.data?.sharedCount} autoShared={heldSkills.data?.autoShared} canUse={rulesRead.hasData && (!rulesSetup || rulesSetup.adopted)} reviewEnabled={!!rulesSetup && !teamSide} teamOnly={teamSide}
        team={{ name: hostSkills.team, shared: hostSkills.rows, tiles: teamSkillTiles, received: receivedSkills }} />}
      {sections.pending ? (
        !showSkillList && <p className="section-list-state" role="status">{t(section === "skills" ? "rulesSetup.loadingSkills" : "pages.overview.loading")}</p>
      ) : sections.failed ? (
        <div className="section-list-state" role="alert">
          <p>{t("pages.overview.error")}</p>
          <button type="button" onClick={sections.retry}>{t("pageDetail.retry")}</button>
        </div>
      ) : (
        <>
          {section === "rules" && <RulesStoreList showStore={showStore} onOpen={(key, title) => onOpenRule?.(key, title)}
            spacePages={spaceRulePages.map((page) => { const space = ruleSpace(page); return { page, label: (spacePageCount.get(space) ?? 0) > 1 ? `${space} · ${page.title}` : space, space }; })}
            pages={shownPageRows.map((page) => ({ page, label: page.status === "draft" && !page.title.trim() ? t("pages.overview.untitledDraft") : displayTitle(howIWorkPageTitle(page, t)) }))}
            toolIds={rulesSetup?.tools?.map((tool) => tool.id)} waitingReviewKeys={waitingReviewKeys} waitingSpaceIds={waitingSpaceIds} applied={[...waitingReview.data?.applied ?? [], ...waitingReview.data?.held_back ?? []]} openPage={openRow} openMenu={openMenuAt} />}
          {folderCards.length > 0 && (
            <>
              <h2 className="section-list-label" id={`${id}-folders`}>{t("pages.folders.title")}</h2>
              <ul className="section-list-folders" aria-labelledby={`${id}-folders`}>
                {folderCards.map((card) => (
                  <li key={card.path} data-folder-path={card.path}>
                    <button type="button" className="section-list-folder" aria-label={card.name} aria-description={t("pages.folders.noteCount", { count: card.count })} onClick={() => onBrowseFolder(card.path)}>
                      <span className="section-list-folder-name">{card.name}</span>
                      <span aria-hidden="true" className="section-list-folder-count">{card.count}</span>
                    </button>
                  </li>
                ))}
              </ul>
            </>
          )}
          {section !== "rules" && shownPageRows.length > 0 && (
            <>
              {pagesLabel && <h2 className="section-list-label" id={`${id}-pages`}>{t("sections.pages")}</h2>}
              {section === "skills" && heldRows.length > 0 && <h2 className="section-list-label" id={`${id}-pages`}>{t("rulesSetup.skillList.pages", { count: shownPageRows.length })}</h2>}
              <ul className="section-list-pages" aria-labelledby={pagesLabel || (section === "skills" && heldRows.length > 0) ? `${id}-pages` : `${id}-title`}>
                {shownPageRows.map((page) => {
                  const draft = page.status === "draft";
                  const rowTitle = draft && !page.title.trim() ? t("pages.overview.untitledDraft") : displayTitle(howIWorkPageTitle(page, t));
                  const at = changedAt(page);
                  return (
                    <li key={page.id} data-page-id={page.id} data-page-status={page.status} data-folder-path={pageFolderPath(page) ?? ""}>
                      <button
                        type="button"
                        className="section-list-page"
                        aria-label={t("pages.overview.openPage", { title: rowTitle })}
                        title={menu ? undefined : rowTitle}
                        onClick={() => openRow(page)}
                        onContextMenu={(event) => { event.preventDefault(); openMenuAt(page, event.currentTarget, event.clientX, event.clientY); }}
                        onKeyDown={(event) => {
                          if (event.key !== "ContextMenu" && !(event.key === "F10" && event.shiftKey)) return;
                          event.preventDefault();
                          const bounds = event.currentTarget.getBoundingClientRect();
                          openMenuAt(page, event.currentTarget, bounds.left, bounds.bottom);
                        }}
                      >
                        <span className="section-list-page-title">{rowTitle}</span>
                        {at > 0 && <time className="section-list-page-time" dateTime={new Date(at * 1000).toISOString()}>{formatTimeAgo(at, locale)}</time>}
                      </button>
                    </li>
                  );
                })}
              </ul>
            </>
          )}
          {teamDocs && <JoinedTeamPages variant="docs" onOpenPage={onOpenTeamPage} />}
          {empty && <p className="section-list-state section-list-empty">{t(folder !== null ? "pages.folders.empty" : `sections.empty.${section}`)}</p>}
          {empty && teamSide && sideTeam && <p className="section-list-state">{t(sideTeam.hosted ? "sections.teamSkillsHow.hosted" : "sections.teamSkillsHow.joined")}</p>}
          {empty && rulesSide && <p className="section-list-state">{t(rulesSide.hosted ? "sections.teamRulesHow.hosted" : "sections.teamRulesHow.joined")}</p>}
          {empty && section === "docs" && folder === null && onAddSource && !archived.isPending && !hasArchivedPages && (
            <p className="section-list-state section-list-first-step">
              {t("sections.firstStep")}
              <button type="button" className="section-list-new-button" onClick={onAddSource}>{t("sections.firstStepAction")}</button>
            </p>
          )}
          {folderUnavailable && section === "docs" && <p className="section-list-state" role="status">{t("pages.folders.unavailable")}</p>}
          {/* No count beside it, as before on home (UX-HOME-2). */}
          {hasArchived && (
            <button className="wiki-archive-entry wiki-archive-entry--docs" type="button" onClick={onBrowseArchived}>
              <Archive size={16} aria-hidden />
              {t("pages.archive.title")}
            </button>
          )}
        </>
      )}

      </>}
      </SectionBody>
      {menu && createPortal(
        <div
          className="mem-popover-surface notes-folder-context-menu"
          role="menu"
          aria-label={menuPage ? howIWorkPageTitle(menuPage, t) : undefined}
          ref={menuRef}
          style={{ left: menu.x, top: menu.y }}
          onKeyDown={(event) => {
            if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); menu.invoker.focus(); setMenu(null); }
            else if (event.key === "Tab") setMenu(null);
            else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
              const items = Array.from(event.currentTarget.querySelectorAll<HTMLElement>("[role='menuitem']"));
              const index = items.indexOf(document.activeElement as HTMLElement);
              if (items.length > 1) { event.preventDefault(); items[(index + (event.key === "ArrowDown" ? 1 : -1) + items.length) % items.length]?.focus(); }
            }
          }}
        >
          <button type="button" role="menuitem" aria-disabled={!menuPage} onClick={() => { if (!menuPage) return; setMenu(null); openRow(menuPage); }}>{t("pages.folders.openNote")}</button>
          {!exampleWiki && !scope.team && menuPage?.status === "active" && (
            <button type="button" role="menuitem" onClick={() => { const { id: pageId, title: pageTitle } = menuPage; setMenu(null); if (pinnedPages.some((pinned) => pinned.id === pageId)) unpinPage(pageId); else pinPage({ id: pageId, title: pageTitle }); }}>
              {t(pinnedPages.some((pinned) => pinned.id === menuPage.id) ? "sidebar.unpinPage" : "sidebar.pinPage")}
            </button>
          )}
          {!exampleWiki && !member && canArchivePage(menuPage) && (
            <button type="button" role="menuitem" onClick={() => { if (!menuPage) return; const { invoker } = menu; setMenu(null); void archivePageFromList(queryClient, menuPage, { t, onArchiveOpenPage }).then((archived) => { if (!archived) invoker.focus(); }); }}>{t("pageDetail.archivePage")}</button>
          )}
          {!exampleWiki && !member && (
            <button type="button" role="menuitem" className="is-danger" aria-disabled={!menuPage} onClick={() => { if (!menuPage) return; setMenu(null); void deleteRow(menuPage); }}>{t("pages.folders.deleteNote")}</button>
          )}
        </div>,
        document.body,
      )}
    </section>
  );
}

/** The Space whose accepted rules a "How I work" page holds; "" for any other page. */
function ruleSpace(page: Page): string {
  return isHowIWorkPage(page) ? howIWorkSpaceName(page) : "";
}

