// SPDX-License-Identifier: AGPL-3.0-only
import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { CaretLeft } from "@phosphor-icons/react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import { toast } from "sonner";
import { knowledgeFolderCreate, listHeldSkills, scanLocalSkills, type HeldSkill, type Page } from "../../../lib/tauri";
import { confirmAction } from "../../../lib/confirmAction";
import { formatTimeAgo } from "../../../lib/dateFormat";
import { exampleWikiActive, useExampleWikiActive } from "../../../lib/exampleWiki/mode";
import { useTeamAccess } from "../../../web/teamAccess";
import { pinPage, unpinPage, usePinnedPages } from "../navigation/pinnedPages";
import { howIWorkPageTitle, howIWorkSpaceName, isHowIWorkPage } from "../skills/howIWorkModel";
import { RulesSetupSettings } from "../skills/RulesSetupSettings";
import { SpaceRulesWaiting } from "../skills/RulesNeedYou";
import { targetDisplayName } from "../skills/RulesToolsHeader";
import { HELD_SKILLS_KEY, LOCAL_SKILLS_KEY, LocalPane } from "../skills/FindSkillsView";
import { overviewHasRules, RulesStoreList, useRulesOverview } from "../skills/RulesStoreList";
import { readHealth, useRulesSetup, useRulesSetupRead, useRulesSkillUpdates } from "../skills/useRulesSetup";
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
import "./sectionList.css";

export interface SectionListPageProps {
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
  section,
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
  // Busy, still busy or failed: say so (with Try again), never read as empty.
  const rulesRead = useRulesSetupRead(section !== "docs" && !member);
  // Until the first status read answers, whether there is a setup (and its
  // rules) is unknown: the page makes no claim, least of all "No rules yet".
  const rulesSetupUnknown = section === "rules" && (rulesRead.health !== "ok" || rulesRead.loading) && !rulesRead.hasData;
  const skillUpdates = useRulesSkillUpdates(section === "skills" && !!rulesSetup?.adopted);
  // The rules every tool gets live in the shared store, not in pages, so the
  // Rules page shows them too; otherwise it reads "no rules" while every tool has some.
  // Stored rules stay visible after a restore turns delivery off: the store
  // still holds them, and the sidebar counts them.
  // Unreadable saved rules already say so above; the store has nothing to list.
  const savedRulesUnreadable = !!rulesSetup?.notice_codes?.some((notice) => notice.code === "saved_rules_unreadable");
  const showStore = section === "rules" && !!rulesSetup && !savedRulesUnreadable;
  const overview = useRulesOverview(showStore);
  // A busy refresh keeps the last overview; one that failed otherwise is out of date.
  const overviewData = showStore && readHealth(overview) === "failed" ? undefined : overview.data;
  const storeHasRules = showStore && overviewHasRules(overviewData);
  // "No rules yet" waits for the overview, and never sits beside its load error.
  const storeSettledEmpty = !rulesSetupUnknown && (!showStore || (overviewData !== undefined && !storeHasRules));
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

  const sectionTitle = t(section === "docs" ? "sidebar.pages" : section === "skills" ? "sidebar.skills" : "sidebar.rules");
  const folderName = folder === null ? null : folder.split("/").pop() ?? folder;
  const parentPath = folder === null ? null : folder.includes("/") ? folder.slice(0, folder.lastIndexOf("/")) : null;
  const parentName = parentPath === null ? sectionTitle : parentPath.split("/").pop() ?? parentPath;
  const title = folderName ?? sectionTitle;
  // Adopted skills live in tool folders. An update still gets a row when
  // there is no corresponding Skills page in the library.
  const pageBackedUpdates = new Set(rows.filter((page) => page.status === "active").map((page) => page.title));
  const localUpdates = section === "skills" ? [...(skillUpdates ?? [])].filter((name) => !pageBackedUpdates.has(name)) : [];
  // The person's own skills live in Wenlan's skill store, not in pages: list
  // them here too, so the Skills page never reads empty while they exist.
  const ownSkills = section === "skills" && folder === null && !member && !exampleWiki;
  const heldSkills = useQuery({ queryKey: HELD_SKILLS_KEY, queryFn: listHeldSkills, enabled: ownSkills, retry: false });
  const localSkills = useQuery({ queryKey: LOCAL_SKILLS_KEY, queryFn: scanLocalSkills, enabled: ownSkills, retry: false });
  // A disabled query still hands back what another view cached (the sidebar
  // always loads the held skills), so only the Skills list reads them: skills
  // never show on Rules or Docs.
  const heldNames = new Set((ownSkills ? heldSkills.data ?? [] : []).map((skill) => skill.name));
  // One list: a held skill with a page or a new-version row is not listed twice.
  const shownNames = new Set([...pageBackedUpdates, ...localUpdates]);
  const heldRows = (ownSkills ? heldSkills.data ?? [] : []).filter((skill) => !shownNames.has(skill.name));
  const localLeft = (ownSkills ? localSkills.data ?? [] : []).filter((skill) => !heldNames.has(skill.name));
  // A joined team's pages live on its server: Docs lists them on its side.
  const joinedSide = useShownJoinedSide();
  const teamDocs = section === "docs" && folder === null && joinedSide !== null;
  const joinedLibrary = useJoinedTeamLibrary({ enabled: teamDocs });
  const teamPagesShown = teamDocs && joinedTeamHoldsDocs(joinedLibrary, joinedSide);
  const empty = !teamPagesShown && heldRows.length === 0 && localLeft.length === 0 && sections.loaded && rows.length === 0 && folderCards.length === 0 && localUpdates.length === 0 && storeSettledEmpty;
  const menuItems = !canWrite ? [] : [
    ...(section === "docs" && !member ? ["folder" as const] : []),
    // A team member's browser has no skills of its own to hold: the entry
    // shows wherever Wenlan is the person's own.
    ...(section === "skills" && onFindSkills && !member ? ["find" as const] : []),
  ];

  return (
    <section className="section-list" data-section={section} data-testid="section-list" data-keeps-group-focus="" aria-busy={sections.pending || (section === "docs" && folders.isPending)} aria-labelledby={`${id}-title`}>
      {folder !== null && (
        <button type="button" className="section-list-back" onClick={() => onBrowseFolder(parentPath)}>
          <CaretLeft aria-hidden="true" size={12} />
          <span>{parentName}</span>
        </button>
      )}
      <header className="section-list-header">
        <h1 id={`${id}-title`}>{title}</h1>
        <div className="section-list-header-actions">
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
        {section === "rules" && rulesSetup && <span className="section-list-more" ref={setMenuSlot} />}
        </div>
      </header>

      {rulesSetup && <RulesSetupSettings skillUpdates={section === "skills" ? skillUpdates?.size : undefined} onSkills={section === "skills"}
        menuSlot={section === "rules" ? menuSlot : undefined} onOpenPageId={onOpenPageId} />}
      {section === "rules" && <RulesReadState health={rulesRead.health} retry={rulesRead.retry} className="section-list-state"
        failed={t(rulesRead.hasData ? "rulesSetup.statusStale" : "rulesSetup.statusReadFailed")} />}
      {section === "rules" && rulesRead.loading && rulesRead.health === "ok" && !sections.pending
        && <p className="section-list-state" role="status">{t("rulesSetup.loadingRules")}</p>}
      {/* The Spaces don't need the setup: only a busy setup read holds them back. */}
      {section === "rules" && !rulesSetup && !(rulesSetupUnknown && rulesRead.health !== "failed") && <SpaceRulesWaiting onOpenPage={onOpenPageId} />}
      {section === "docs" && folder === null && !exampleWiki && <SpaceFoldersPrompt noteCount={sections.loaded ? sections.pages.length : null} />}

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

      {sections.pending ? (
        <p className="section-list-state" role="status">{t("pages.overview.loading")}</p>
      ) : sections.failed ? (
        <div className="section-list-state" role="alert">
          <p>{t("pages.overview.error")}</p>
          <button type="button" onClick={sections.retry}>{t("pageDetail.retry")}</button>
        </div>
      ) : (
        <>
          {showStore && <RulesStoreList />}
          {ownSkills && heldSkills.isSuccess && <LocalPane hide={heldNames} />}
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
          {spaceRulePages.length > 0 && (
            <>
              <h2 className="section-list-label" id={`${id}-spaces`}>{t("rulesSetup.store.oneSpace", { count: spaceRulePages.length })}</h2>
              <ul className="section-list-pages rules-space-pages" aria-labelledby={`${id}-spaces`}>
                {spaceRulePages.map((page) => {
                  const space = ruleSpace(page);
                  const label = (spacePageCount.get(space) ?? 0) > 1 ? `${space} · ${page.title}` : space;
                  return (
                    <li key={page.id} data-page-id={page.id} data-page-status={page.status} data-folder-path={pageFolderPath(page) ?? ""}>
                      <button type="button" className="section-list-page" aria-label={t("pages.overview.openPage", { title: label })} title={label}
                        onClick={() => openRow(page)}
                        onContextMenu={(event) => { event.preventDefault(); openMenuAt(page, event.currentTarget, event.clientX, event.clientY); }}>
                        <span className="section-list-page-title">{label}</span>
                      </button>
                    </li>
                  );
                })}
              </ul>
            </>
          )}
          {(pageRows.length > 0 || localUpdates.length > 0 || heldRows.length > 0) && (
            <>
              {section === "docs" && <h2 className="section-list-label" id={`${id}-pages`}>{t("sections.pages")}</h2>}
              {section === "rules" && (storeHasRules || spaceRulePages.length > 0) && <h2 className="section-list-label" id={`${id}-pages`}>{t("rulesSetup.store.pageRules", { count: pageRows.length })}</h2>}
              <ul className="section-list-pages" aria-labelledby={section === "docs" || (section === "rules" && (storeHasRules || spaceRulePages.length > 0)) ? `${id}-pages` : `${id}-title`}>
                {pageRows.map((page) => {
                  const draft = page.status === "draft";
                  const newVersion = page.status === "active" && skillUpdates?.has(page.title);
                  const rowTitle = draft && !page.title.trim() ? t("pages.overview.untitledDraft") : howIWorkPageTitle(page, t);
                  const at = changedAt(page);
                  return (
                    <li key={page.id} data-page-id={page.id} data-page-status={page.status} data-folder-path={pageFolderPath(page) ?? ""}>
                      <button
                        type="button"
                        className="section-list-page"
                        aria-label={newVersion ? t("rulesSetup.openUpdatedSkill", { title: rowTitle }) : t("pages.overview.openPage", { title: rowTitle })}
                        title={rowTitle}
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
                        {newVersion && <span className="rules-setup-skill-update">{t("rulesSetup.newVersion")}</span>}
                        {at > 0 && <time className="section-list-page-time" dateTime={new Date(at * 1000).toISOString()}>{formatTimeAgo(at, locale)}</time>}
                      </button>
                    </li>
                  );
                })}
                {localUpdates.map((name) => (
                  <li key={name} className="section-list-page rules-setup-skill-row">
                    <span className="section-list-page-title">{name}</span>
                    <span className="rules-setup-skill-update">{t("rulesSetup.newVersion")}</span>
                  </li>
                ))}
                {heldRows.map((skill) => (
                  <li key={`held:${skill.name}`} className="section-list-page rules-setup-skill-row" title={skill.description ?? undefined}>
                    <span className="section-list-page-title">{skill.name}</span>
                    <span className="find-skills-muted">{heldScopeLabel(skill, t)}</span>
                  </li>
                ))}
              </ul>
            </>
          )}
          {teamDocs && <JoinedTeamPages variant="docs" onOpenPage={onOpenTeamPage} />}
          {empty && <p className="section-list-state section-list-empty">{t(folder !== null ? "pages.folders.empty" : `sections.empty.${section}`)}</p>}
          {folderUnavailable && section === "docs" && <p className="section-list-state" role="status">{t("pages.folders.unavailable")}</p>}
        </>
      )}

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

/** Where a held skill is used, in a few words. */
function heldScopeLabel(skill: HeldSkill, t: TFunction): string {
  if (skill.scope.kind === "every") return t("findSkills.heldEvery");
  if (skill.scope.kind === "space") return t("findSkills.forSpace", { space: skill.scope.name });
  return t("findSkills.heldTools", { tools: skill.scope.tools.map(targetDisplayName).join(", ") });
}
