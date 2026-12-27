// SPDX-License-Identifier: AGPL-3.0-only
import { hostPlatform } from "../../../lib/windowChrome";
import { useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import { CaretRight, Folder, FolderPlus, MagnifyingGlass, Plus, Stack } from "@phosphor-icons/react";
import { PageIcon } from "../assets/PageIcon";
import { PeopleIcon } from "../sharing/SharedWithLine";
import { others, pageShare, spaceShare, useShares } from "../sharing/sharing";
import { createPortal } from "react-dom";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { knowledgeFolderCreate, type knowledgeFoldersList, type Page, type KnowledgeFolder } from "../../../lib/tauri";
import { deleteWikiPage } from "./deleteWikiPage";
import { archivePageFromList, canArchivePage } from "./archiveWikiPage";
import { exampleWikiActive, useExampleWikiActive } from "../../../lib/exampleWiki/mode";
import { confirmAction } from "../../../lib/confirmAction";
import { listAllActivePages, listAllDraftPages, listAllActivePagesExplicitBrowse, listAllDraftPagesExplicitBrowse, EXPLICIT_BROWSE_QUERY_POLICY } from "./listAllPages";
import { pageSpaceContext } from "./pagePresentation";
import { TileSearch } from "../skills/TileSearch";
import { collectPageInventory, filterPageInventory, filterTreeInventory, folderScope, inventoryFolderPath, pageFolderPath, pageMatchesInventoryScope, type WikiInventoryScope } from "./pageInventory";
import { announceFolderMove, followFolder } from "./folderMoves";
import { deleteFolderFromTree } from "./deleteFolder";
import { FolderRenameForm } from "./FolderRenameForm";
import { usePageDrag } from "./usePageDrag";
import { KNOWLEDGE_FOLDERS_QUERY_KEY, useKnowledgeFolders } from "./useKnowledgeFolders";
import { useWikiFolderCreation } from "./WikiFolderCreationContext";
import { useScope } from "../team/scope";
import { pinPage, unpinPage, usePinnedPages } from "../navigation/pinnedPages";
import { useTeamAccess } from "../../../web/teamAccess";
import "./pageInventory.css";
import { displayTitle } from "../../../lib/displayTitle";
import { howIWorkPageTitle } from "../skills/howIWorkModel";
import { isBlockingRefreshReason } from "../page/NoteReviewNotice";

/** A page whose last update failed carries an amber dot in the tree
 *  (UX-FIND-4). A page that rests on other pages is not failing. */
export function pageFailed(page: Page): boolean {
  return page.status !== "draft" && isBlockingRefreshReason(page.refresh_blocked_reason);
}

/** The folders that hold a failed page anywhere under them; a closed one
 *  carries the amber dot too. */
export function foldersWithFailedPages(pages: readonly Page[]): Set<string> {
  const failed = new Set<string>();
  for (const page of pages) {
    const path = pageFolderPath(page);
    if (!path || !pageFailed(page)) continue;
    const parts = path.split("/");
    for (let index = 1; index <= parts.length; index += 1) failed.add(parts.slice(0, index).join("/"));
  }
  return failed;
}

/** Which folders the tree shows on one side of a split library. With no
 *  team every folder shows. A folder with pages under it shows when one of
 *  them is on this side; an empty one shows on the Private side only. */
export function scopedFolders(all: readonly Page[], shown: readonly Page[], split: boolean, teamSide: boolean): (path: string) => boolean {
  if (!split) return () => true;
  const under = (pages: readonly Page[]) => {
    const paths: string[] = [];
    for (const page of pages) {
      const folder = pageFolderPath(page);
      if (folder) paths.push(folder);
    }
    return paths;
  };
  const holds = (paths: readonly string[], folder: string) => paths.some(path => path === folder || path.startsWith(`${folder}/`));
  const anyPaths = under(all);
  const shownPaths = under(shown);
  return (path: string) => holds(shownPaths, path) || (!teamSide && !holds(anyPaths, path));
}

type PageInventoryPanelProps = {
  readonly currentPageId?: string | null;
  readonly currentFolderPath?: string | null;
  readonly fileTree?: boolean;
  readonly inventoryScope?: WikiInventoryScope;
  readonly browsing?: boolean;
  readonly filter?: string;
  readonly onFilterChange?: (filter: string) => void;
  readonly onBrowse?: (scope: WikiInventoryScope) => void;
  readonly onCreatePage?: (folderPath?: string) => void;
  readonly onOpenDraft?: (draftId: string, space: string | null) => void;
  /** `newTab`: keep the open tabs and add one, as Cmd-click or the middle button asks. */
  readonly onOpenPage?: (page: Page, newTab?: boolean) => void;
  /** File-tree mode: called after a note (published page or draft) was deleted from the directory, so the host can close its tab. */
  readonly onDeletePage?: (pageId: string) => void;
  /** Hand an archive request to the editor that has this page open; see WikiWorkspace. */
  readonly onArchiveOpenPage?: (pageId: string) => Promise<boolean>;
  /** Saves whatever is being edited; false when it could not. */
  readonly onSaveOpenPages?: () => Promise<boolean>;
  /** File-tree mode: the number of notes the tree lists, or null until it has loaded. */
  readonly onNoteCountChange?: (count: number | null) => void;
};

type FolderContextMenuState = {
  readonly path: string;
  /** Set when the menu was opened on a note row; absent for folders and empty space. */
  readonly noteId?: string;
  readonly x: number;
  readonly y: number;
  readonly invoker: HTMLElement;
};

type TreePlace = { expanded: Set<string> | null; scrollTop: number };
// One saved place per file tree, keyed by tree + scope, so Spaces, the example wiki and the
// floating picker (which is not a file tree) never share or overwrite each other's place.
const treePlaces = new Map<string, TreePlace>();
function treePlaceFor(key: string): TreePlace {
  let place = treePlaces.get(key);
  if (!place) { place = { expanded: null, scrollTop: 0 }; treePlaces.set(key, place); }
  return place;
}

/** For tests: forget every saved tree place. */
export function clearTreePlaces() { treePlaces.clear(); }

export function PageInventoryPanel(props: PageInventoryPanelProps) {
  const team = useScope().team;
  const exampleWiki = useExampleWikiActive();
  const own = useRef<TreePlace>({ expanded: null, scrollTop: 0 });
  const treeKey = props.fileTree ? `tree:${props.inventoryScope ?? "all"}:${exampleWiki ? "example" : team?.key ?? "private"}` : null;
  // A different tree or scope is a new panel with its own place.
  return <PageInventoryPanelBody key={treeKey ?? "list"} {...props} place={treeKey ? treePlaceFor(treeKey) : own.current} />;
}

/** Cmd-click on a Mac, where Ctrl-click opens the menu; Ctrl-click elsewhere. */
function wantsNewTab(event: React.MouseEvent): boolean {
  return event.metaKey || (event.ctrlKey && hostPlatform() !== "macos");
}

function PageInventoryPanelBody({ place, currentPageId = null, currentFolderPath, fileTree = false, inventoryScope = "all", browsing = false, filter: controlledFilter, onFilterChange, onBrowse, onCreatePage, onOpenDraft, onOpenPage, onDeletePage, onArchiveOpenPage, onSaveOpenPages, onNoteCountChange }: PageInventoryPanelProps & { readonly place: TreePlace }) {
  const { i18n, t } = useTranslation();
  // The example wiki is read-only: no page, draft or folder is created or deleted in it.
  const exampleWiki = useExampleWikiActive();
  const id = useId();
  const queryClient = useQueryClient();
  const shares = useShares();
  const [localFilter, setLocalFilter] = useState("");
  const filter = controlledFilter ?? localFilter;
  const setFilter = onFilterChange ?? setLocalFilter;
  // The Docs tree filter: kept here, never stored, so clearing it restores the
  // tree as it was (open folders and selection live in their own state).
  const [treeQuery, setTreeQuery] = useState("");
  // Which folders are open and how far the tree is scrolled outlive the panel,
  // so Back (or any trip elsewhere) finds the tree as it was left.
  const [expanded, setExpandedState] = useState<Set<string>>(() => place.expanded ?? new Set([""]));
  const setExpanded = (update: (previous: Set<string>) => Set<string>) => setExpandedState(previous => { const next = update(previous); place.expanded = next; return next; });
  const [creating, setCreating] = useState(false);
  const [name, setName] = useState("");
  const [createPending, setCreatePending] = useState(false);
  const [createError, setCreateError] = useState(false);
  const [folderFormParentPath, setFolderFormParentPath] = useState("");
  const [renamingPath, setRenamingPath] = useState<string | null>(null);
  const [contextMenu, setContextMenu] = useState<FolderContextMenuState | null>(null);
  const contextMenuRef = useRef<HTMLDivElement>(null);
  const contextMenuItemRef = useRef<HTMLButtonElement>(null);
  const scrollRef = useRef<HTMLDivElement>(null);
  const scrollRestored = useRef(false);
  const deletingRef = useRef(false);
  const folderFormInvokerRef = useRef<HTMLElement | null>(null);
  const folderCreation = useWikiFolderCreation();
  const explicitBrowse = browsing || fileTree;
  const active = useQuery({ queryKey: explicitBrowse ? ["pages", "active"] : ["pages", "inventory", "passive", "active"], queryFn: explicitBrowse ? listAllActivePagesExplicitBrowse : listAllActivePages, ...(explicitBrowse ? EXPLICIT_BROWSE_QUERY_POLICY : { staleTime: 30_000 }) });
  const drafts = useQuery({ queryKey: explicitBrowse ? ["pages", "draft"] : ["pages", "inventory", "passive", "draft"], queryFn: explicitBrowse ? listAllDraftPagesExplicitBrowse : listAllDraftPages, ...(explicitBrowse ? EXPLICIT_BROWSE_QUERY_POLICY : { staleTime: 30_000 }) });
  const folders = useKnowledgeFolders();
  const scope = useScope();
  const pinnedPages = usePinnedPages();
  // A team member's server keeps no folders and lets no one archive or
  // delete: those stay with the owner, so the list only opens and pins.
  const teamAccess = useTeamAccess();
  const member = teamAccess.member;
  const allPages = useMemo(() => collectPageInventory(active.data ?? [], drafts.data ?? []), [active.data, drafts.data]);
  const pages = useMemo(() => allPages.filter(page => scope.inScope(page.space)), [allPages, scope]);
  const failedFolders = useMemo(() => foldersWithFailedPages(pages), [pages]);
  // A folder holding only the other side's pages stays out of sight; on a
  // team's side, so does any folder with none of its pages.
  const folderShown = useMemo(() => scopedFolders(allPages, pages, scope.teams.length > 0, Boolean(scope.team)), [allPages, pages, scope.teams.length, scope.team]);
  const treeFilter = useMemo(
    () => fileTree && treeQuery.trim() ? filterTreeInventory(pages, treeQuery, page => page.status === "draft" && !page.title.trim() ? t("pages.overview.untitledDraft") : howIWorkPageTitle(page, t)) : null,
    [fileTree, treeQuery, pages, t],
  );
  const shownPages = treeFilter?.pages ?? pages;
  const noteCount = fileTree && active.isSuccess && drafts.isSuccess ? pages.length : null;
  useEffect(() => { onNoteCountChange?.(noteCount); }, [noteCount, onNoteCountChange]);
  const selectedPage = pages.find(page => page.id === currentPageId);
  const selectedPath = selectedPage ? pageFolderPath(selectedPage) : currentFolderPath !== undefined ? currentFolderPath : inventoryFolderPath(inventoryScope);
  const [creationPath, setCreationPath] = useState<string | null>(selectedPath);
  // Follow the selection during render, not in an effect. The workspace feeds
  // the reported path back in as currentFolderPath, and an effect's one-render
  // lag let two values chase each other forever (React's update-depth error).
  const [creationBasis, setCreationBasis] = useState({ selectedPath, currentPageId });
  if (creationBasis.selectedPath !== selectedPath || creationBasis.currentPageId !== currentPageId) {
    setCreationBasis({ selectedPath, currentPageId });
    setCreationPath(selectedPath);
  }
  useEffect(() => { folderCreation?.reportCreationFolderPath(creationPath); }, [creationPath, folderCreation?.reportCreationFolderPath]);
  useLayoutEffect(() => {
    const scroller = scrollRef.current;
    if (!fileTree || !scroller || scrollRestored.current || active.isPending || drafts.isPending) return;
    scrollRestored.current = true;
    scroller.scrollTop = place.scrollTop;
  });
  useEffect(() => {
    const scroller = scrollRef.current;
    if (!fileTree || !scroller) return;
    const remember = () => { if (scrollRestored.current) place.scrollTop = scroller.scrollTop; };
    scroller.addEventListener("scroll", remember, { passive: true });
    return () => scroller.removeEventListener("scroll", remember);
  }, [fileTree, place, active.isPending, drafts.isPending]);
  const toggleFolder = (path: string) => {
    setCreationPath(path);
    setExpanded(previous => { const next = new Set(previous); if (next.has(path)) next.delete(path); else next.add(path); return next; });
  };
  useEffect(() => {
    if (selectedPath === null) return;
    setExpanded(previous => {
      const next = new Set(previous); next.add("");
      const parts = selectedPath.split("/");
      for (let index = 1; index <= parts.length; index++) next.add(parts.slice(0, index).join("/"));
      return next;
    });
  }, [selectedPath]);
  // Bring the open page into view once its folders have opened, so a page
  // opened from a link or another view is visible in a long tree.
  useEffect(() => {
    if (!fileTree || !currentPageId) return;
    const frame = requestAnimationFrame(() => {
      const row = scrollRef.current?.querySelector<HTMLElement>(`[data-page-id="${CSS.escape(currentPageId)}"]`);
      row?.scrollIntoView?.({ block: "nearest" });
    });
    return () => cancelAnimationFrame(frame);
  }, [fileTree, currentPageId, pages.length]);
  const hasFilter = !fileTree && !!filter.trim();
  // A member makes folders only where the owner keeps each Space in a
  // folder of its own (the server then lists their Spaces as top folders),
  // and only inside a Space they can edit.
  const memberSpaces = member ? (folders.data?.folders ?? []).filter(folder => folder.parent_path === "" && teamAccess.canEdit(folder.path)).map(folder => folder.path) : [];
  const canCreate = !exampleWiki && (!member || memberSpaces.length > 0) && !!folders.data && !folders.data.truncated;
  const folderUnavailable = folders.isError || !!folders.data?.truncated;
  const createStateRef = useRef({ canCreate, createPending, creating });
  const requestedCreatePath = (fileTree ? creationPath : selectedPath) ?? "";
  const ownerCreatePath = requestedCreatePath === "" || folders.data?.folders.some(folder => folder.path === requestedCreatePath)
    ? requestedCreatePath
    : "";
  const defaultCreatePath = member
    ? (memberSpaces.includes(ownerCreatePath.split("/")[0]) ? ownerCreatePath : memberSpaces[0] ?? "")
    : ownerCreatePath;
  const defaultCreatePathRef = useRef(defaultCreatePath);
  createStateRef.current = { canCreate, createPending, creating };
  defaultCreatePathRef.current = defaultCreatePath;
  const openCreateFolderFormAt = useCallback((path: string, invoker: HTMLElement | null) => {
    const state = createStateRef.current;
    if (!state.canCreate || state.createPending || state.creating) return;
    setFolderFormParentPath(path);
    folderFormInvokerRef.current = invoker;
    setCreating(true);
    setCreateError(false);
  }, []);
  const openCreateFolderForm = useCallback(() => {
    const activeElement = document.activeElement;
    openCreateFolderFormAt(defaultCreatePathRef.current, activeElement instanceof HTMLElement ? activeElement : null);
  }, [openCreateFolderFormAt]);
  useEffect(() => {
    if (!folderCreation) return;
    return folderCreation.registerCreateFolderForm(openCreateFolderForm);
  }, [folderCreation?.registerCreateFolderForm, openCreateFolderForm]);
  useEffect(() => {
    folderCreation?.reportCanCreateFolder(canCreate);
  }, [canCreate, folderCreation?.reportCanCreateFolder]);
  const closeFolderForm = (restoreFocus: boolean) => {
    setCreating(false);
    setCreateError(false);
    if (restoreFocus) requestAnimationFrame(() => folderFormInvokerRef.current?.focus());
  };
  const openContextMenu = (path: string, invoker: HTMLElement, x: number, y: number, noteId?: string) => {
    setContextMenu({ path, invoker, x, y, ...(noteId ? { noteId } : {}) });
  };
  const contextTarget = (target: EventTarget | null, fallback: HTMLElement) => {
    const element = target instanceof Element ? target : null;
    if (!element) return { path: "", invoker: fallback };
    if (element.closest("form, input, textarea, select, [contenteditable='true']")) return null;
    const note = element.closest<HTMLElement>("[data-page-id]");
    if (note?.dataset.pageId) {
      return { path: note.dataset.folderPath ?? "", noteId: note.dataset.pageId, invoker: note.querySelector<HTMLElement>(".notes-inventory-page") ?? fallback };
    }
    const folder = element.closest<HTMLElement>("[data-folder-path]");
    const path = folder?.dataset.folderPath ?? "";
    const invoker = folder?.querySelector<HTMLElement>(".notes-inventory-scope") ?? (element.closest<HTMLElement>("button") ?? fallback);
    return { path, invoker };
  };
  const handleContextMenu = (event: React.MouseEvent<HTMLDivElement>) => {
    const target = contextTarget(event.target, event.currentTarget);
    if (!target || (member && !target.noteId)) return;
    event.preventDefault();
    openContextMenu(target.path, target.invoker, event.clientX, event.clientY, target.noteId);
  };
  const deleteNote = async (noteId: string) => {
    const note = pages.find(candidate => candidate.id === noteId);
    if (!note || member || deletingRef.current || exampleWikiActive()) return;
    deletingRef.current = true;
    const confirmed = await confirmAction(t("pageDetail.deleteConfirm"), {
      confirm: t("pageDetail.deletePage"),
      cancel: t("common.cancel"),
    });
    // The example may have opened while the question was up.
    if (!confirmed || exampleWikiActive()) { deletingRef.current = false; return; }
    try {
      await deleteWikiPage(queryClient, note);
      onDeletePage?.(noteId);
      requestAnimationFrame(() => {
        const focused = document.activeElement;
        if (!focused || focused === document.body) scrollRef.current?.focus();
      });
    } catch {
      toast(t("pageDetail.deleteError"));
    } finally { deletingRef.current = false; }
  };
  const archiveNote = async (noteId: string, invoker: HTMLElement | undefined) => {
    const note = pages.find(candidate => candidate.id === noteId);
    if (!note) return;
    const archived = await archivePageFromList(queryClient, note, { t, onArchiveOpenPage });
    // The row leaves the tree once archived; otherwise focus goes back to it.
    if (!archived) invoker?.focus();
    else requestAnimationFrame(() => {
      const focused = document.activeElement;
      if (!focused || focused === document.body) scrollRef.current?.focus();
    });
  };
  const handleContextMenuKey = (event: React.KeyboardEvent<HTMLDivElement>) => {
    if ((event.key === "Delete" || event.key === "Backspace") && !event.ctrlKey && !event.metaKey && !event.altKey && !event.shiftKey) {
      const row = event.target instanceof HTMLElement && event.target.matches(".notes-inventory-page") ? event.target.closest<HTMLElement>("[data-page-id]") : null;
      if (row?.dataset.pageId) { event.preventDefault(); void deleteNote(row.dataset.pageId); }
      return;
    }
    if (event.key !== "ContextMenu" && !(event.key === "F10" && event.shiftKey)) return;
    const target = contextTarget(event.target, event.currentTarget);
    if (!target || (member && !target.noteId)) return;
    event.preventDefault();
    const rect = target.invoker.getBoundingClientRect();
    openContextMenu(target.path, target.invoker, rect.left, rect.bottom, target.noteId);
  };
  // A Space's, a team's, a linked vault's or a section's own folder is renamed where it belongs.
  const canChangeFolder = (path: string) => fileTree && !exampleWiki && !member && !folders.data?.truncated && !!folders.data?.folders.some(folder => folder.path === path && !folder.kept_by);
  const folderRenamed = (from: string, to: string) => {
    announceFolderMove({ from, to });
    const follow = (path: string) => followFolder(path, { from, to });
    queryClient.setQueryData<Awaited<ReturnType<typeof knowledgeFoldersList>>>(KNOWLEDGE_FOLDERS_QUERY_KEY, list => list && { ...list, folders: list.folders.map(folder => ({ ...folder, path: follow(folder.path), parent_path: follow(folder.parent_path), name: folder.path === from ? to.split("/").pop()! : folder.name })) });
    setExpanded(previous => new Set([...previous].map(follow)));
    setCreationPath(path => path && follow(path));
    void Promise.all([KNOWLEDGE_FOLDERS_QUERY_KEY, ["pages"], ["page"], ["recent-pages"]].map(queryKey => queryClient.invalidateQueries({ queryKey })));
  };
  const deleteFolder = async (path: string, invoker: HTMLElement) => {
    if (deletingRef.current) return;
    deletingRef.current = true;
    try {
      if (!await deleteFolderFromTree(queryClient, path, t, onSaveOpenPages)) { invoker.focus(); return; }
      announceFolderMove({ from: path, to: null });
      const gone = (other: string) => other === path || other.startsWith(`${path}/`);
      setExpanded(previous => new Set([...previous].filter(other => !gone(other))));
      setCreationPath(current => current && gone(current) ? "" : current);
      requestAnimationFrame(() => {
        const focused = document.activeElement;
        if (!focused || focused === document.body) scrollRef.current?.focus();
      });
    } finally { deletingRef.current = false; }
  };
  // The renamed row appears a render or two later, once the folder list has its new path.
  const refocusPath = useRef<string | null>(null);
  const closeRename = (refocus: boolean, path: string) => {
    refocusPath.current = refocus ? path : null;
    setRenamingPath(null);
  };
  useEffect(() => {
    if (refocusPath.current === null || renamingPath !== null) return;
    const row = scrollRef.current?.querySelector<HTMLElement>(`[data-folder-path="${CSS.escape(refocusPath.current)}"] .notes-inventory-scope`);
    if (!row) return;
    refocusPath.current = null;
    if (document.activeElement === document.body) row.focus();
  });
  const contextNote = contextMenu?.noteId ? pages.find(candidate => candidate.id === contextMenu.noteId) : undefined;
  const openContextNote = (newTab = false) => {
    if (!contextNote) return;
    const draft = contextNote.status === "draft";
    if (draft ? !onOpenDraft : !onOpenPage) return;
    setContextMenu(null);
    if (draft) onOpenDraft?.(contextNote.id, pageSpaceContext(contextNote) ?? null);
    else if (newTab) onOpenPage?.(contextNote, true);
    else onOpenPage?.(contextNote);
  };
  const dismissContextMenu = (restoreFocus: boolean) => {
    if (restoreFocus) contextMenu?.invoker.focus();
    setContextMenu(null);
  };
  useLayoutEffect(() => {
    if (!contextMenu) return;
    const menu = contextMenuRef.current;
    if (!menu) return;
    const bounds = menu.getBoundingClientRect();
    const x = Math.max(8, Math.min(contextMenu.x, window.innerWidth - bounds.width - 8));
    const y = Math.max(8, Math.min(contextMenu.y, window.innerHeight - bounds.height - 8));
    if (x !== contextMenu.x || y !== contextMenu.y) setContextMenu(current => current ? { ...current, x, y } : current);
    contextMenuItemRef.current?.focus();
    const onPointerDown = (event: PointerEvent) => {
      if (!contextMenuRef.current?.contains(event.target as Node)) dismissContextMenu(false);
    };
    const onViewportChange = () => dismissContextMenu(false);
    document.addEventListener("pointerdown", onPointerDown);
    window.addEventListener("resize", onViewportChange);
    window.addEventListener("scroll", onViewportChange, true);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      window.removeEventListener("resize", onViewportChange);
      window.removeEventListener("scroll", onViewportChange, true);
    };
  }, [contextMenu]);
  const selectFolder = (path: string) => {
    setFilter("");
    if (fileTree) toggleFolder(path);
    else onBrowse?.(folderScope(path));
  };
  const drag = usePageDrag({ enabled: fileTree && !exampleWiki && !member && !!folders.data && !folders.data.truncated, folders: folders.data?.folders ?? [], shares: shares.data, queryClient, t });
  const renderPage = (page: Page) => {
    const draft = page.status === "draft";
    const title = draft && !page.title.trim() ? t("pages.overview.untitledDraft") : displayTitle(howIWorkPageTitle(page, t));
    return <li key={page.id} data-folder-path={pageFolderPath(page) ?? ""} data-page-id={page.id} data-page-status={page.status} {...drag.rowProps(page)}><button type="button" className="notes-page-button notes-inventory-page" aria-label={t("pages.overview.openPage", { title })} aria-current={currentPageId === page.id ? "page" : undefined} data-active={currentPageId === page.id ? "true" : undefined} title={title} disabled={draft ? !onOpenDraft : !onOpenPage} onClick={event => draft ? onOpenDraft?.(page.id, pageSpaceContext(page) ?? null) : wantsNewTab(event) ? onOpenPage?.(page, true) : onOpenPage?.(page)} onMouseDown={event => { if (event.button === 1) event.preventDefault(); }} onAuxClick={event => { if (event.button !== 1) return; if (draft) onOpenDraft?.(page.id, pageSpaceContext(page) ?? null); else onOpenPage?.(page, true); }}><PageIcon size={16}/><span className="notes-page-title">{title}</span>{pageFailed(page) && failedDot}{sharedMark(page)}</button></li>;
  };
  // A small amber dot after the title of a page whose last update failed.
  const failedLabel = t("pages.inventory.markFailed");
  const failedDot = <span className="notes-page-mark" role="img" aria-label={failedLabel} title={failedLabel}/>;
  // A small people mark on a page shared with people, alone or with its Space.
  // On a team's side every page is the team's: no mark says so on each.
  const sharedMark = (page: Page) => {
    if (scope.team) return null;
    const share = pageShare(shares.data, page.id) ?? (page.space ? spaceShare(shares.data, page.space) : undefined);
    if (!share) return null;
    const names = others(share).map((member) => member.name).join(", ");
    const label = names ? t("sharing.sharedMarker", { names }) : t("sharing.withAlone");
    return <span className="notes-page-shared" role="img" aria-label={label} title={label}><PeopleIcon className="notes-page-shared-icon" /></span>;
  };
  const renderFolder = (folder: KnowledgeFolder, depth: number): React.ReactNode => {
    const children = (folders.data?.folders ?? []).filter(item => item.path !== folder.path && item.parent_path === folder.path && folderShown(item.path) && (!treeFilter || treeFilter.folders.has(item.path)));
    const noteChildren = (fileTree || !browsing) ? shownPages.filter(page => pageMatchesInventoryScope(page, folderScope(folder.path))) : [];
    const canExpand = children.length > 0 || noteChildren.length > 0;
    const open = canExpand && (treeFilter ? true : expanded.has(folder.path));
    const listId = `${id}-${folder.path}`;
    const folderActive = fileTree ? creationPath === folder.path && !currentPageId : selectedPath === folder.path;
    return <li key={folder.path} data-folder-path={folder.path}>
      <div className="notes-inventory-collection-row" data-active={folderActive ? "true" : undefined} data-drop={drag.dropPath === folder.path ? "true" : undefined} style={{ marginLeft: depth * 14 }}>
        {canExpand ? <button type="button" className="notes-inventory-disclosure" aria-label={t(open ? "pages.inventory.collapse" : "pages.inventory.expand", { name: folder.name })} aria-expanded={open} aria-controls={listId} onClick={() => toggleFolder(folder.path)}><CaretRight aria-hidden="true" size={12}/></button> : <span className="notes-inventory-disclosure-spacer" aria-hidden="true"/>}
        {renamingPath === folder.path ? <FolderRenameForm folder={folder} onRenamed={folderRenamed} onClose={closeRename}/> : <button type="button" className="notes-inventory-scope" data-active={folderActive ? "true" : undefined} aria-current={!fileTree && selectedPath === folder.path ? "page" : undefined} title={folder.name} onClick={() => selectFolder(folder.path)} disabled={!fileTree && !onBrowse}><Folder aria-hidden="true" size={16}/><span>{folder.name}</span>{!open && failedFolders.has(folder.path) && failedDot}</button>}
        {fileTree && renamingPath !== folder.path && (!member || memberSpaces.includes(folder.path.split("/")[0])) && <button type="button" className="notes-inventory-folder-action" aria-label={t("pages.folders.newFolderIn", { name: folder.name })} title={t("pages.folders.newFolderIn", { name: folder.name })} disabled={!canCreate || createPending || creating} onClick={event => openCreateFolderFormAt(folder.path, event.currentTarget)}><FolderPlus aria-hidden="true" size={14}/></button>}
      </div>
      {fileTree && creating && folderFormParentPath === folder.path && folderCreateForm}
      {open && <ul id={listId} className="notes-inventory-collections">{children.map(child => renderFolder(child, depth + 1))}{noteChildren.length > 0 && <li><ul className="notes-page-list notes-inventory-pages" style={{ paddingLeft: depth * 14 }}>{noteChildren.map(renderPage)}</ul></li>}</ul>}
    </li>;
  };
  const create = async (event: React.FormEvent) => {
    event.preventDefault(); if (exampleWikiActive() || !name.trim() || createPending || !canCreate) return;
    setCreatePending(true); setCreateError(false);
    try {
      const parentPath = folderFormParentPath;
      const result = await knowledgeFolderCreate(parentPath, name.trim());
      queryClient.setQueryData(KNOWLEDGE_FOLDERS_QUERY_KEY, { folders: [...(folders.data?.folders ?? []), { path: result.path, parent_path: parentPath, name: name.trim() }], truncated: false });
      setCreating(false); setName("");
      if (fileTree) {
        setCreationPath(result.path);
        setExpanded(previous => new Set([...previous, parentPath, result.path]));
      } else onBrowse?.(folderScope(result.path));
      void queryClient.invalidateQueries({ queryKey: KNOWLEDGE_FOLDERS_QUERY_KEY });
    } catch { setCreateError(true); } finally { setCreatePending(false); }
  };
  const folderCreateForm = creating && <form className="notes-folder-create" onSubmit={create} onKeyDown={event => { if (event.key === "Escape" && !createPending) { event.preventDefault(); event.stopPropagation(); closeFolderForm(true); } }}>
    <label htmlFor={`${id}-name`}>{t("pages.folders.folderName")}</label>
    <input id={`${id}-name`} autoFocus value={name} disabled={createPending} maxLength={100} onChange={event => setName(event.target.value)} />
    <span className="notes-folder-parent">{t("pages.folders.createIn", { name: folderFormParentPath || t("pages.folders.root") })}</span>
    <div>
      <button type="submit" disabled={createPending || !name.trim()}>{t("pages.folders.create")}</button>
      <button type="button" onClick={() => closeFolderForm(true)} disabled={createPending}>{t("pages.folders.cancel")}</button>
    </div>
    {createError && <p role="alert">{t("pages.folders.createError")}</p>}
  </form>;
  return <section aria-label={fileTree ? undefined : t("sidebar.notes")} className={`notes-list-panel notes-inventory-panel${fileTree ? " notes-inventory-panel--file-tree" : ""}`}>
    {fileTree ? <h2 className="sr-only">{t("pages.folders.title")}</h2> : <div className="notes-list-header"><h2>{t("sidebar.notes")}</h2><div className="flex items-center gap-1">
      {!exampleWiki && onCreatePage && <button type="button" className="notes-list-create" aria-label={t("sidebar.newNote")} title={t("sidebar.newNote")} onClick={() => { if (selectedPath === null) onCreatePage(); else onCreatePage(selectedPath); }}><Plus aria-hidden="true" size={16}/></button>}
      {!member && <button type="button" className="notes-list-create" aria-label={t("pages.folders.newFolder")} title={t("pages.folders.newFolder")} disabled={!canCreate || createPending} onClick={event => { if (creating) closeFolderForm(false); else openCreateFolderFormAt(selectedPath ?? "", event.currentTarget); }}><FolderPlus aria-hidden="true" size={16}/></button>}
    </div></div>}
    {!fileTree && folderCreateForm}
    {!fileTree && <label className="notes-list-filter"><span className="sr-only">{t("pages.folders.searchAll")}</span><MagnifyingGlass aria-hidden="true" size={14}/><input aria-label={t("pages.folders.searchAll")} placeholder={t("pages.folders.searchAll")} onChange={event => setFilter(event.target.value)} type="search" value={filter}/></label>}
    {fileTree && <TileSearch value={treeQuery} onChange={setTreeQuery} label={t("pages.folders.filterTree")} />}
    <div className="notes-list-scroll" ref={scrollRef} {...drag.treeProps} data-drop={drag.dropPath === "" ? "true" : undefined} tabIndex={fileTree ? 0 : undefined} role={fileTree ? "group" : undefined} aria-label={fileTree ? t("pages.folders.title") : undefined} onContextMenu={fileTree ? handleContextMenu : undefined} onKeyDown={fileTree ? handleContextMenuKey : undefined}>
      {(active.isPending || drafts.isPending) ? <p className="notes-list-state" role="status">{t("pages.overview.loading")}</p> : (active.isError || drafts.isError) ? <div className="notes-list-state" role="alert"><p>{t("pages.overview.error")}</p><button type="button" onClick={() => { void active.refetch(); void drafts.refetch(); }}>{t("pageDetail.retry")}</button></div> : <>
        {!fileTree && <button type="button" className="notes-inventory-scope notes-inventory-all" aria-label={t("pages.inventory.all")} data-active={selectedPath === null ? "true" : undefined} aria-current={selectedPath === null ? "page" : undefined} onClick={() => { setFilter(""); onBrowse?.("all"); }} disabled={!onBrowse}><Stack aria-hidden="true" size={16}/><span>{t("pages.inventory.all")}</span></button>}
        {hasFilter ? <><p className="notes-folder-parent">{t("pages.folders.searchAll")}</p><ul className="notes-page-list">{filterPageInventory(pages, filter, i18n.language).map(renderPage)}</ul>{!filterPageInventory(pages, filter, i18n.language).length && <p className="notes-list-state">{t("pages.overview.noMatches")}</p>}</> : <>
          {folders.data && !folders.data.truncated && (fileTree ? <ul className="notes-inventory-collections">
            {folders.data.folders.filter(folder => folder.parent_path === "" && folderShown(folder.path) && (!treeFilter || treeFilter.folders.has(folder.path))).map(folder => renderFolder(folder, 0))}
          </ul> : <ul className="notes-inventory-collections">{renderFolder({ path: "", parent_path: "", name: t("pages.folders.root") }, 0)}</ul>)}
          {fileTree && <ul className="notes-page-list notes-inventory-root-pages">{shownPages.filter(page => {
            const path = pageFolderPath(page);
            return folderUnavailable || !path || !folders.data?.folders.some(folder => folder.path === path);
          }).map(renderPage)}</ul>}
          {!fileTree && !browsing && selectedPath === null && <ul className="notes-page-list">{pages.filter(page => pageFolderPath(page) === null).map(renderPage)}</ul>}
          {treeFilter && !shownPages.length && <p className="notes-list-state">{t("pages.folders.filterNothing")}</p>}
          {fileTree && folderFormParentPath === "" && folderCreateForm}
        </>}
        {folderUnavailable && <p className="notes-list-state" role="status">{t("pages.folders.unavailable")}</p>}
      </>}
    </div>
    {contextMenu && createPortal(<div className="mem-popover-surface notes-folder-context-menu" role="menu" aria-label={t("pages.folders.title")} ref={contextMenuRef} style={{ left: contextMenu.x, top: contextMenu.y }} onKeyDown={event => {
      if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); dismissContextMenu(true); }
      else if (event.key === "Tab") dismissContextMenu(false);
      else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
        const items = Array.from(event.currentTarget.querySelectorAll<HTMLElement>("[role='menuitem']"));
        const index = items.indexOf(document.activeElement as HTMLElement);
        if (items.length > 1) { event.preventDefault(); items[(index + (event.key === "ArrowDown" ? 1 : -1) + items.length) % items.length]?.focus(); }
      }
    }}>
      {contextMenu.noteId ? <>
        <button type="button" role="menuitem" ref={contextMenuItemRef} aria-disabled={!contextNote || (contextNote.status === "draft" ? !onOpenDraft : !onOpenPage)} onClick={() => openContextNote()}>{t("pages.folders.openNote")}</button>
        {contextNote?.status === "active" && onOpenPage && <button type="button" role="menuitem" onClick={() => openContextNote(true)}>{t("pages.folders.openInNewTab")}</button>}
        {!exampleWiki && !scope.team && contextNote?.status === "active" && <button type="button" role="menuitem" onClick={() => { const { id, title } = contextNote; setContextMenu(null); if (pinnedPages.some(pinned => pinned.id === id)) unpinPage(id); else pinPage({ id, title }); }}>{t(pinnedPages.some(pinned => pinned.id === contextNote.id) ? "sidebar.unpinPage" : "sidebar.pinPage")}</button>}
        {!exampleWiki && !member && canArchivePage(contextNote) && <button type="button" role="menuitem" onClick={() => { if (!contextNote) return; const { id: noteId } = contextNote; const { invoker } = contextMenu; setContextMenu(null); void archiveNote(noteId, invoker); }}>{t("pageDetail.archivePage")}</button>}
        {!exampleWiki && !member && <button type="button" role="menuitem" className="is-danger" aria-disabled={!contextNote} onClick={() => { if (!contextNote) return; const { id: noteId } = contextNote; setContextMenu(null); void deleteNote(noteId); }}>{t("pages.folders.deleteNote")}</button>}
      </> : <><button type="button" role="menuitem" ref={contextMenuItemRef} aria-disabled={!canCreate || createPending || creating} onClick={() => { if (!canCreate || createPending || creating) return; const { path, invoker } = contextMenu; setContextMenu(null); openCreateFolderFormAt(path, invoker); }}>{t("pages.folders.newFolderIn", { name: contextMenu.path.split("/").pop() || t("pages.folders.root") })}</button>
        {canChangeFolder(contextMenu.path) && <>
          <button type="button" role="menuitem" onClick={() => { const { path } = contextMenu; setContextMenu(null); setRenamingPath(path); }}>{t("pages.folders.rename")}</button>
          <button type="button" role="menuitem" className="is-danger" onClick={() => { const { path, invoker } = contextMenu; setContextMenu(null); void deleteFolder(path, invoker); }}>{t("pages.folders.deleteFolder")}</button>
        </>}
      </>}
    </div>, document.body)}
  </section>;
}
