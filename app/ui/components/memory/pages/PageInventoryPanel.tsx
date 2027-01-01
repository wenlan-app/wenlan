// SPDX-License-Identifier: AGPL-3.0-only
import { hostPlatform } from "../../../lib/windowChrome";
import { useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import { Archive, CaretRight, DotsThree, Folder, FolderPlus, MagnifyingGlass, Plus, Stack, User } from "@phosphor-icons/react";
import { PageIcon } from "../assets/PageIcon";
import { PeopleIcon } from "../sharing/SharedWithLine";
import { others, pageShare, spaceShare, useShares } from "../sharing/sharing";
import { createPortal } from "react-dom";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { knowledgeFolderCreate, type knowledgeFoldersList, type Page, type KnowledgeFolder, type Space } from "../../../lib/tauri";
import { deleteWikiPage } from "./deleteWikiPage";
import { archivePageFromList, canArchivePage } from "./archiveWikiPage";
import { exampleWikiActive, useExampleWikiActive } from "../../../lib/exampleWiki/mode";
import { confirmAction } from "../../../lib/confirmAction";
import { listAllActivePages, listAllDraftPages, listAllActivePagesExplicitBrowse, listAllDraftPagesExplicitBrowse, EXPLICIT_BROWSE_QUERY_POLICY } from "./listAllPages";
import { pageSpaceContext } from "./pagePresentation";
import { matchesQuery, TileSearch } from "../skills/TileSearch";
import { SpaceMark } from "../navigation/SpaceMark";
import { collectPageInventory, filterPageInventory, filterTreeInventory, folderScope, inventoryFolderPath, inventoryPageFilename, pageFolderPath, pageMatchesInventoryScope, type WikiInventoryScope } from "./pageInventory";
import { announceFolderMove, followFolder } from "./folderMoves";
import { deleteFolderFromTree } from "./deleteFolder";
import { FolderRenameForm } from "./FolderRenameForm";
import { MovePageDialog } from "./MovePageDialog";
import { PageRenameForm, canRename } from "./PageRenameForm";
import { readOpenedFolders, useFolded, writeOpenedFolders } from "./sidebarPlace";
import type { SidebarRow } from "./sidebarRows";
import { useHasArchived } from "./useHasArchived";
import { usePageDrag } from "./usePageDrag";
import { useRowDrag } from "./useRowDrag";
import { useSidebarRows } from "./useSidebarRows";
import { KNOWLEDGE_FOLDERS_QUERY_KEY, useKnowledgeFolders } from "./useKnowledgeFolders";
import { useWikiFolderCreation } from "./WikiFolderCreationContext";
import { useScope } from "../team/scope";
import { pinPage, unpinPage, usePinnedPages } from "../navigation/pinnedPages";
import { useTeamAccess } from "../../../web/teamAccess";
import "./pageInventory.css";
import { JoinedTeamPages } from "../team/joinedLibrary";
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

/** What the tree needs to be the sidebar's one list (UX-FIND-4). */
export type SidebarList = {
  /** The Spaces of the side shown. */
  readonly spaces: readonly Space[];
  /** What the sections above the list are made of has answered. */
  readonly ready: boolean;
  readonly activeSpaceId?: string | null;
  /** The screen with every Space is open. */
  readonly allSpacesOpen?: boolean;
  readonly onOpenSpace: (id: string, name: string) => void;
  readonly onOpenAllSpaces: () => void;
  readonly onOpenArchived?: () => void;
  /** The person's page about themself: first in their own list, absent on a team's side. */
  readonly onOpenAboutYou?: () => void;
  readonly aboutYouOpen?: boolean;
  readonly onOpenTeamPage?: (teamId: string, pageId: string) => void;
  readonly onPageRenamed?: (id: string, title: string) => void;
};
const NO_SPACES: readonly Space[] = [];
const NO_PAGES: readonly Page[] = [];

type PageInventoryPanelProps = {
  /** Set when the tree is the sidebar's list of Spaces, folders and pages. */
  readonly sidebar?: SidebarList;
  readonly currentPageId?: string | null;
  readonly currentFolderPath?: string | null;
  readonly fileTree?: boolean;
  readonly inventoryScope?: WikiInventoryScope;
  readonly browsing?: boolean;
  readonly filter?: string;
  readonly onFilterChange?: (filter: string) => void;
  readonly onBrowse?: (scope: WikiInventoryScope) => void;
  readonly onCreatePage?: (folderPath?: string, space?: string) => void;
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

type RowMenuItem = { readonly label: string; readonly danger?: boolean; readonly disabled?: boolean; readonly run: (menu: FolderContextMenuState) => void };

type FolderContextMenuState = {
  readonly path: string;
  /** Set when the menu was opened on a note row; absent for folders and empty space. */
  readonly noteId?: string;
  /** In the sidebar, the Space or top-level folder this is. */
  readonly rowKey?: string;
  readonly x: number;
  readonly y: number;
  readonly invoker: HTMLElement;
};

type TreePlace = { expanded: Set<string> | null; scrollTop: number; side?: string };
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
  const side = exampleWiki ? "example" : team?.key ?? "private";
  const treeKey = props.fileTree ? `tree:${props.inventoryScope ?? "all"}:${side}` : null;
  // A different tree or scope is a new panel with its own place.
  const place = treeKey ? treePlaceFor(treeKey) : own.current;
  if (props.sidebar && !place.side) {
    place.side = side;
    place.expanded ??= new Set(["", ...readOpenedFolders(side)]);
  }
  return <PageInventoryPanelBody key={treeKey ?? "list"} {...props} side={side} place={place} />;
}

/** Cmd-click on a Mac, where Ctrl-click opens the menu; Ctrl-click elsewhere. */
function wantsNewTab(event: React.MouseEvent): boolean {
  return event.metaKey || (event.ctrlKey && hostPlatform() !== "macos");
}

function PageInventoryPanelBody({ place, side, sidebar, currentPageId = null, currentFolderPath, fileTree = false, inventoryScope = "all", browsing = false, filter: controlledFilter, onFilterChange, onBrowse, onCreatePage, onOpenDraft, onOpenPage, onDeletePage, onArchiveOpenPage, onSaveOpenPages, onNoteCountChange }: PageInventoryPanelProps & { readonly place: TreePlace; readonly side: string }) {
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
  const scrollRef = useRef<HTMLDivElement>(null);
  const [renamingPageId, setRenamingPageId] = useState<string | null>(null);
  const [movingPageId, setMovingPageId] = useState<string | null>(null);
  const [moreFolded, setMoreFolded] = useFolded("more", true);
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
  const holdsShown = useMemo(() => scopedFolders(allPages, pages, scope.teams.length > 0, Boolean(scope.team)), [allPages, pages, scope.teams.length, scope.team]);
  // On a team's side a folder just made inside one of its Spaces holds nothing yet, and still shows.
  const teamSpaces = sidebar && scope.team ? sidebar.spaces : null;
  const folderShown = useMemo(() => {
    const names = new Set(teamSpaces?.map(space => space.name));
    const own = (folders.data?.folders ?? []).filter(folder => folder.kept_by === "space" && names.has(folder.kept_name ?? folder.name)).map(folder => folder.path);
    return (path: string) => holdsShown(path) || own.some(root => path === root || path.startsWith(`${root}/`));
  }, [holdsShown, teamSpaces, folders.data]);
  const treeFilter = useMemo(
    () => fileTree && treeQuery.trim() ? filterTreeInventory(pages, treeQuery, page => page.status === "draft" && !page.title.trim() ? t("pages.overview.untitledDraft") : howIWorkPageTitle(page, t)) : null,
    [fileTree, treeQuery, pages, t],
  );
  const shownPages = treeFilter?.pages ?? pages;
  // The rows above the filter give way once it is in use; the box stays in view.
  const filtering = !!treeFilter;
  useLayoutEffect(() => {
    if (filtering && sidebar) scrollRef.current?.querySelector(".skills-list-search")?.scrollIntoView?.({ block: "nearest" });
  }, [filtering]);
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
    if (sidebar) {
      // Only what the person opened outlives a refresh, not every folder a page they read is in.
      const kept = readOpenedFolders(side).filter(other => other !== path);
      writeOpenedFolders(side, expanded.has(path) ? kept : [...kept, path]);
    // The sidebar's New menu makes a page beside the open one, whatever folder was looked into last.
    } else setCreationPath(path);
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
      // Lit under Starred or Recent already: the sidebar stays where the person clicked.
      if (sidebar && row?.closest(".notes-rail-nav")?.querySelector(".notes-pinned-pages [aria-current], .notes-recent-pages [aria-current]")) return;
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
  const inSidebar = !!sidebar;
  const openCreateFolderForm = useCallback(() => {
    const activeElement = document.activeElement;
    openCreateFolderFormAt(inSidebar ? "" : defaultCreatePathRef.current, activeElement instanceof HTMLElement ? activeElement : null);
  }, [inSidebar, openCreateFolderFormAt]);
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
  const openContextMenu = (path: string, invoker: HTMLElement, x: number, y: number, noteId?: string, rowKey?: string) => {
    setContextMenu({ path, invoker, x, y, ...(noteId ? { noteId } : {}), ...(rowKey ? { rowKey } : {}) });
  };
  const contextTarget = (target: EventTarget | null, fallback: HTMLElement) => {
    const element = target instanceof Element ? target : null;
    if (!element) return { path: "", invoker: fallback };
    if (element.closest("form, input, textarea, select, [contenteditable='true']")) return null;
    const note = element.closest<HTMLElement>("[data-page-id]");
    if (note?.dataset.pageId) {
      return { path: note.dataset.folderPath ?? "", noteId: note.dataset.pageId, invoker: note.querySelector<HTMLElement>(".notes-inventory-page") ?? fallback };
    }
    const row = element.closest<HTMLElement>("[data-row]");
    const folder = element.closest<HTMLElement>("[data-folder-path]") ?? row;
    // The sidebar's own rows (More, Archived pages) have no menu.
    if (sidebar && !folder) return null;
    const rowKey = row === folder && row?.dataset.rowParent === "" ? row.dataset.row : undefined;
    const path = folder?.dataset.folderPath ?? "";
    const invoker = folder?.querySelector<HTMLElement>(".notes-inventory-scope") ?? (element.closest<HTMLElement>("button") ?? fallback);
    return { path, invoker, rowKey };
  };
  const handleContextMenu = (event: React.MouseEvent<HTMLDivElement>) => {
    const target = contextTarget(event.target, event.currentTarget);
    if (!target || (member && !target.noteId) || sidebar && !target.noteId && !rowMenu(target).length) return;
    event.preventDefault();
    openContextMenu(target.path, target.invoker, event.clientX, event.clientY, target.noteId, target.rowKey);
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
    if (event.altKey && (event.key === "ArrowUp" || event.key === "ArrowDown") && moveRowByKey(event)) return;
    if (event.key !== "ContextMenu" && !(event.key === "F10" && event.shiftKey)) return;
    const target = contextTarget(event.target, event.currentTarget);
    if (!target || (member && !target.noteId) || sidebar && !target.noteId && !rowMenu(target).length) return;
    event.preventDefault();
    const rect = target.invoker.getBoundingClientRect();
    openContextMenu(target.path, target.invoker, rect.left, rect.bottom, target.noteId, target.rowKey);
  };
  // A Space's, a team's, a linked vault's or a section's own folder is renamed where it belongs.
  const canChangeFolder = (path: string) => fileTree && !exampleWiki && !member && !folders.data?.truncated && !!folders.data?.folders.some(folder => folder.path === path && !folder.kept_by);
  const folderRenamed = (from: string, to: string) => {
    announceFolderMove({ from, to });
    if (sidebar) {
      writeOpenedFolders(side, readOpenedFolders(side).map(path => followFolder(path, { from, to })));
      list.follow(from, to);
    }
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
      if (sidebar) list.follow(path, null);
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
  const focusPageRow = (pageId: string) => requestAnimationFrame(() => (scrollRef.current?.querySelector<HTMLElement>(`[data-page-id="${CSS.escape(pageId)}"] .notes-inventory-page`) ?? scrollRef.current)?.focus());
  const closePageRename = (refocus: boolean) => {
    const pageId = renamingPageId;
    setRenamingPageId(null);
    if (refocus && pageId) focusPageRow(pageId);
  };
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
    menu.querySelector<HTMLElement>("[role='menuitem']")?.focus();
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
  // The sidebar's list: Spaces and top-level folders, in the person's order.
  const sideFolders = useMemo(() => folders.data && !folders.data.truncated ? folders.data.folders.filter(folder => folder.path && folderShown(folder.path)) : [], [folders.data, folderShown]);
  const inNoFolder = (list: readonly Page[]) => list.filter(page => {
    const path = pageFolderPath(page);
    // After a refresh that failed, the folders read before still have their rows.
    return !path || !folders.data || folders.data.truncated || !folders.data.folders.some(folder => folder.path === path);
  });
  const arrangeable = !!sidebar && !exampleWiki && !member;
  const list = useSidebarRows({
    enabled: arrangeable, side, spaces: sidebar?.spaces ?? NO_SPACES, folders: sideFolders, pages, listRef: scrollRef,
    loose: sidebar ? inNoFolder(pages) : NO_PAGES,
    ready: !!sidebar?.ready && !active.isPending && !drafts.isPending && !folders.isPending,
  });
  // In the sidebar a Space's pages stand in its row, also where Spaces keep no folders.
  const loosePages = (from: readonly Page[]) => inNoFolder(from).filter(page => !sidebar || !list.bareSpaceOf(page));
  const pagesOfBareSpace = (row: SidebarRow, from: readonly Page[]) => inNoFolder(from).filter(page => list.bareSpaceOf(page)?.key === row.key);
  const openBareSpace = sidebar && selectedPage && inNoFolder([selectedPage]).length > 0 ? list.bareSpaceOf(selectedPage)?.key : undefined;
  useEffect(() => {
    if (openBareSpace) setExpanded(previous => new Set([...previous, openBareSpace]));
  }, [openBareSpace]);
  const childFolders = (parent: string) => {
    const children = (folders.data?.folders ?? []).filter(item => item.path !== parent && item.parent_path === parent && folderShown(item.path));
    return sidebar ? list.inside(parent, children.filter(item => !list.hasRow(item.path))) : children;
  };
  const rowDrag = useRowDrag({
    enabled: arrangeable && list.canArrange && !treeFilter,
    onMove: (parent, id, target) => {
      if (parent === "") list.move(id, target);
      else if (target !== "more") list.moveInside(parent, childFolders(parent), id, target);
    },
  });
  // Option+Up and Option+Down move the row that has the keyboard, among its own.
  const moveRowByKey = (event: React.KeyboardEvent<HTMLElement>): boolean => {
    const button = event.target instanceof HTMLElement && event.target.matches(".notes-inventory-scope") ? event.target : null;
    const row = button?.closest<HTMLElement>("[data-row]");
    const { row: id, rowParent: parent } = row?.dataset ?? {};
    if (!button || !row || id === undefined || parent === undefined || !list.canArrange || treeFilter || row.closest("[data-sidebar-more]") && parent === "") return false;
    event.preventDefault();
    const siblings = parent === "" ? list.shown.map(other => other.key) : childFolders(parent).map(folder => folder.name);
    const beside = siblings[siblings.indexOf(id) + (event.key === "ArrowUp" ? -1 : 1)];
    if (beside === undefined) return true;
    const target = { key: beside, side: event.key === "ArrowUp" ? "before" as const : "after" as const };
    if (parent === "") list.move(id, target); else list.moveInside(parent, childFolders(parent), id, target);
    // Moving the row takes the keyboard off it.
    requestAnimationFrame(() => { button.focus(); button.scrollIntoView?.({ block: "nearest" }); });
    return true;
  };
  const drag = usePageDrag({ inSidebar: !!sidebar, enabled: fileTree && !exampleWiki && !member && !!folders.data && !folders.data.truncated, folders: folders.data?.folders ?? [], shares: shares.data, queryClient, t });
  const rootDrop = drag.dropPath === "" ? "true" : undefined;
  const treeDrag = !sidebar ? drag.treeProps : {
    onDragOver: (event: React.DragEvent) => rowDrag.active() ? rowDrag.onDragOver(event) : drag.treeProps?.onDragOver(event),
    onDragLeave: (event: React.DragEvent<HTMLElement>) => { rowDrag.onDragLeave(event); drag.treeProps?.onDragLeave(event); },
    onDrop: (event: React.DragEvent) => rowDrag.active() ? rowDrag.onDrop(event) : drag.treeProps?.onDrop(event),
  };
  /** The "…" at the end of a row in the sidebar: the same menu as a right-click. */
  const menuButton = (path: string, name: string, noteId?: string, rowKey?: string) => <button type="button" className="notes-inventory-folder-action" aria-label={t("pages.folders.actionsFor", { name })} title={t("pages.folders.actions")} aria-haspopup="menu" onClick={event => { const bounds = event.currentTarget.getBoundingClientRect(); openContextMenu(path, event.currentTarget, bounds.left, bounds.bottom + 4, noteId, rowKey); }}><DotsThree aria-hidden="true" size={16}/></button>;
  const renderPage = (page: Page) => {
    const draft = page.status === "draft";
    const title = draft && !page.title.trim() ? t("pages.overview.untitledDraft") : displayTitle(howIWorkPageTitle(page, t));
    return <li key={page.id} data-folder-path={pageFolderPath(page) ?? ""} data-page-id={page.id} data-page-status={page.status} {...(renamingPageId === page.id ? undefined : drag.rowProps(page))}>{renamingPageId === page.id ? <PageRenameForm page={page} onSaveOpenPages={onSaveOpenPages} onRenamed={sidebar?.onPageRenamed} onClose={closePageRename}/> : <button type="button" className="notes-page-button notes-inventory-page" aria-label={t("pages.overview.openPage", { title })} aria-current={currentPageId === page.id ? "page" : undefined} data-active={currentPageId === page.id ? "true" : undefined} title={contextMenu ? undefined : title} disabled={draft ? !onOpenDraft : !onOpenPage} onClick={event => draft ? onOpenDraft?.(page.id, pageSpaceContext(page) ?? null) : wantsNewTab(event) ? onOpenPage?.(page, true) : onOpenPage?.(page)} onMouseDown={event => { if (event.button === 1) event.preventDefault(); }} onAuxClick={event => { if (event.button !== 1) return; if (draft) onOpenDraft?.(page.id, pageSpaceContext(page) ?? null); else onOpenPage?.(page, true); }}><PageIcon size={16}/><span className="notes-page-title">{title}</span>{pageFailed(page) && failedDot(t("pages.inventory.markFailed"))}{sharedMark(page)}</button>}{sidebar && renamingPageId !== page.id && !exampleWiki && menuButton(pageFolderPath(page) ?? "", title, page.id)}</li>;
  };
  const readFailed = <div className="notes-list-state" role="alert"><p>{t("pages.overview.error")}</p><button type="button" onClick={() => { void active.refetch(); void drafts.refetch(); }}>{t("pageDetail.retry")}</button></div>;
  // While Wenlan is away, the list it gave before stays in place. A teammate's
  // list goes, since a refusal can also mean it is no longer theirs to see.
  const nothingRead = member ? active.isError || drafts.isError : active.isLoadingError || drafts.isLoadingError;
  // A small amber dot after the title of a page whose last update failed.
  const failedDot = (label: string) => <span className="notes-page-mark" role="img" aria-label={label} title={label}/>;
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
  /** Whether this side's person may write in a Space. */
  const canWriteIn = (space: string | null) => !exampleWiki && !member && (!scope.team || space !== null && scope.teamWritable.includes(space));
  const spaceOfFolder = (path: string) => list.rowHolding(path)?.space?.name ?? null;
  // A row moved in or out of More takes the focus along, once the list shows it there; More has it while folded.
  const movedRow = useRef<{ readonly key: string; readonly hidden: boolean } | null>(null);
  useEffect(() => {
    const moved = movedRow.current;
    if (!moved || list.hidden.some(row => row.key === moved.key) !== moved.hidden) return;
    movedRow.current = null;
    if (document.activeElement !== document.body) return;
    const row = scrollRef.current?.querySelector<HTMLElement>(`[data-row="${CSS.escape(moved.key)}"] .notes-inventory-scope`);
    (row ?? scrollRef.current?.querySelector<HTMLElement>(".notes-inventory-more"))?.focus();
  });
  /** What a row's menu offers in the sidebar; nothing to offer, no menu. */
  const rowMenu = ({ path, rowKey }: { readonly path: string; readonly rowKey?: string }): readonly RowMenuItem[] => {
    const row = rowKey ? [...list.shown, ...list.hidden].find(other => other.key === rowKey) : undefined;
    const space = row?.space?.name ?? spaceOfFolder(path);
    const writable = canWriteIn(space);
    const lastShown = list.shown[list.shown.length - 1]?.key ?? "";
    const items: (RowMenuItem | false | undefined)[] = [
      onCreatePage && writable && { label: t("pages.folders.newPageInside"), run: () => onCreatePage(path || undefined, space ?? undefined) },
      !!path && writable && canCreate && { label: t("pages.folders.newFolderInside"), disabled: createPending || creating, run: ({ invoker }) => openCreateFolderFormAt(path, invoker) },
      writable && canChangeFolder(path) && { label: t("pages.folders.rename"), run: () => setRenamingPath(path) },
      row && list.canArrange && (list.shown.includes(row)
        ? { label: t("pages.folders.moveToMore"), run: () => { movedRow.current = { key: row.key, hidden: true }; list.move(row.key, "more"); } }
        : { label: t("pages.folders.moveOutOfMore"), run: () => { movedRow.current = { key: row.key, hidden: false }; list.move(row.key, { key: lastShown, side: "after" }); } }),
      writable && canChangeFolder(path) && { label: t("pages.folders.deleteFolder"), danger: true, run: ({ invoker }) => void deleteFolder(path, invoker) },
    ];
    return items.filter(item => !!item);
  };
  // The row's menu offers it too, so Tab passes this one by: a long list stays quick to get past.
  const newPageButton = (name: string, folderPath: string | undefined, space: string | null) => onCreatePage && canWriteIn(space) && <button type="button" tabIndex={-1} className="notes-inventory-folder-action" aria-label={t("pages.folders.newPageIn", { name })} title={t("pages.folders.newPageInside")} onClick={() => onCreatePage(folderPath, space ?? undefined)}><Plus aria-hidden="true" size={16}/></button>;
  const dropLine = (parent: string, id: string) => rowDrag.target?.parent === parent && rowDrag.target.to !== "more" && rowDrag.target.to.key === id ? rowDrag.target.to.side : undefined;
  /** `row`: the Space or folder of the sidebar's own list this folder belongs to. */
  const renderFolder = (folder: KnowledgeFolder, depth: number, filter = treeFilter, row?: SidebarRow): React.ReactNode => {
    const children = childFolders(folder.path).filter(item => !filter || filter.folders.has(item.path));
    const noteChildren = (fileTree || !browsing) ? (filter?.pages ?? pages).filter(page => pageMatchesInventoryScope(page, folderScope(folder.path))) : [];
    const canExpand = children.length > 0 || noteChildren.length > 0;
    const open = canExpand && (filter ? true : expanded.has(folder.path));
    const listId = `${id}-${folder.path}`;
    const space = row?.space ?? null;
    const folderActive = sidebar ? !!space && space.id === sidebar.activeSpaceId : fileTree ? creationPath === folder.path && !currentPageId : selectedPath === folder.path;
    const [rowParent, rowId] = row ? ["", row.key] : [folder.parent_path, folder.name];
    const openName = () => {
      if (!space) { selectFolder(folder.path); return; }
      if (canExpand && !expanded.has(folder.path)) toggleFolder(folder.path);
      sidebar?.onOpenSpace(space.id, space.name);
    };
    const renaming = renamingPath === folder.path;
    return <li key={row?.key ?? folder.path} data-folder-path={folder.path} {...(sidebar ? { "data-row": rowId, "data-row-parent": rowParent, "data-drop-line": dropLine(rowParent, rowId), "data-dragging": rowDrag.dragging === `${rowParent}\n${rowId}` || undefined } : undefined)}>
      <div className="notes-inventory-collection-row" data-active={folderActive ? "true" : undefined} data-drop={drag.dropPath === folder.path ? "true" : undefined} style={{ marginLeft: depth * 14 }} {...(sidebar && !renaming ? rowDrag.headProps(rowParent, rowId) : undefined)}>
        {canExpand ? <button type="button" className="notes-inventory-disclosure" aria-label={t(open ? "pages.inventory.collapse" : "pages.inventory.expand", { name: folder.name })} aria-expanded={open} aria-controls={listId} onClick={() => toggleFolder(folder.path)}><CaretRight aria-hidden="true" size={12}/></button> : <span className="notes-inventory-disclosure-spacer" aria-hidden="true"/>}
        {renaming ? <FolderRenameForm folder={folder} onRenamed={folderRenamed} onClose={closeRename}/> : <button type="button" className="notes-inventory-scope" data-active={folderActive ? "true" : undefined} aria-current={(sidebar ? folderActive : !fileTree && selectedPath === folder.path) ? "page" : undefined} aria-keyshortcuts={sidebar && list.canArrange ? "Alt+ArrowUp Alt+ArrowDown" : undefined} title={contextMenu ? undefined : folder.name} onClick={openName} disabled={!fileTree && !onBrowse}>{space ? <SpaceMark active={false} inheritColor/> : <Folder aria-hidden="true" size={16}/>}<span>{folder.name}</span>{!open && failedFolders.has(folder.path) && failedDot(t("pages.inventory.markFailedInside"))}</button>}
        {sidebar ? !renaming && !exampleWiki && <>{newPageButton(folder.name, folder.path, spaceOfFolder(folder.path))}{rowMenu({ path: folder.path, rowKey: row?.key }).length > 0 && menuButton(folder.path, folder.name, undefined, row?.key)}</> : fileTree && !renaming && (!member || memberSpaces.includes(folder.path.split("/")[0])) && <button type="button" className="notes-inventory-folder-action" aria-label={t("pages.folders.newFolderIn", { name: folder.name })} title={t("pages.folders.newFolderIn", { name: folder.name })} disabled={!canCreate || createPending || creating} onClick={event => openCreateFolderFormAt(folder.path, event.currentTarget)}><FolderPlus aria-hidden="true" size={14}/></button>}
      </div>
      {fileTree && creating && folderFormParentPath === folder.path && folderCreateForm}
      {open && <ul id={listId} className="notes-inventory-collections">{children.map(child => renderFolder(child, depth + 1, filter))}{noteChildren.length > 0 && <li><ul className="notes-page-list notes-inventory-pages" style={{ paddingLeft: depth * 14 }}>{noteChildren.map(renderPage)}</ul></li>}</ul>}
    </li>;
  };
  /** One row of the sidebar's own list. A Space with no folder of its own opens to its pages. */
  const renderRow = (row: SidebarRow, filter: typeof treeFilter = null) => {
    if (row.folder) return renderFolder(row.folder, 0, filter, row);
    const space = row.space!;
    const current = space.id === sidebar?.activeSpaceId;
    const inside = pagesOfBareSpace(row, filter?.pages ?? pages);
    const open = inside.length > 0 && (!!filter || expanded.has(row.key));
    const listId = `${id}-${row.key}`;
    return <li key={row.key} data-row={row.key} data-row-parent="" data-no-page-drop data-drop-line={dropLine("", row.key)} data-dragging={rowDrag.dragging === `\n${row.key}` || undefined}>
      <div className="notes-inventory-collection-row" data-active={current ? "true" : undefined} {...rowDrag.headProps("", row.key)}>
        {inside.length > 0 ? <button type="button" className="notes-inventory-disclosure" aria-label={t(open ? "pages.inventory.collapse" : "pages.inventory.expand", { name: row.name })} aria-expanded={open} aria-controls={listId} onClick={() => toggleFolder(row.key)}><CaretRight aria-hidden="true" size={12}/></button> : <span className="notes-inventory-disclosure-spacer" aria-hidden="true"/>}
        <button type="button" className="notes-inventory-scope" data-active={current ? "true" : undefined} aria-current={current ? "page" : undefined} aria-keyshortcuts={list.canArrange ? "Alt+ArrowUp Alt+ArrowDown" : undefined} title={contextMenu ? undefined : row.name} onClick={() => { if (inside.length > 0 && !expanded.has(row.key)) toggleFolder(row.key); sidebar?.onOpenSpace(space.id, space.name); }}><SpaceMark active={false} inheritColor/><span>{row.name}</span>{!open && inside.some(pageFailed) && failedDot(t("pages.inventory.markFailedInside"))}</button>
        {!exampleWiki && <>{newPageButton(row.name, undefined, space.name)}{rowMenu({ path: "", rowKey: row.key }).length > 0 && menuButton("", row.name, undefined, row.key)}</>}
      </div>
      {open && <ul id={listId} className="notes-page-list notes-inventory-pages">{inside.map(renderPage)}</ul>}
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
        if (sidebar) { if (!parentPath) madeFolder.current = result.path; else if (!expanded.has(parentPath)) toggleFolder(parentPath); }
        else setCreationPath(result.path);
        setExpanded(previous => new Set([...previous, parentPath, result.path]));
      } else onBrowse?.(folderScope(result.path));
      void queryClient.invalidateQueries({ queryKey: KNOWLEDGE_FOLDERS_QUERY_KEY });
    } catch { setCreateError(true); } finally { setCreatePending(false); }
  };
  const folderCreateForm = creating && <form className="notes-folder-create" data-sidebar-escape-scope="true" onSubmit={create} onKeyDown={event => { if (event.key === "Escape" && !createPending) { event.preventDefault(); event.stopPropagation(); closeFolderForm(true); } }}>
    <label htmlFor={`${id}-name`}>{t("pages.folders.folderName")}</label>
    <input id={`${id}-name`} autoFocus value={name} disabled={createPending} maxLength={100} onChange={event => setName(event.target.value)} />
    <span className="notes-folder-parent">{t("pages.folders.createIn", { name: folderFormParentPath || t("pages.folders.root") })}</span>
    <div>
      <button type="submit" disabled={createPending || !name.trim()}>{t("pages.folders.create")}</button>
      <button type="button" onClick={() => closeFolderForm(true)} disabled={createPending}>{t("pages.folders.cancel")}</button>
    </div>
    {createError && <p role="alert">{t("pages.folders.createError")}</p>}
  </form>;
  // Under More: what the list has no room for, or the person put away, and the pages in no folder.
  const moreOpen = !moreFolded;
  const moreRef = useRef<HTMLDivElement>(null);
  // More stands at the foot of the window, so what it holds would open out of sight below it.
  const showMore = () => requestAnimationFrame(() => moreRef.current?.scrollIntoView?.({
    block: "nearest",
    behavior: window.matchMedia?.("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth",
  }));
  const hasArchived = useHasArchived(!!sidebar?.onOpenArchived);
  const looseInMore = !list.looseShown;
  const currentRow = selectedPage && currentPageId ? openBareSpace ?? list.rowHolding(pageFolderPath(selectedPage))?.key : undefined;
  const currentInMore = !!sidebar && (sidebar.allSpacesOpen
    || list.hidden.some(row => row.space && row.space.id === sidebar.activeSpaceId || row.key === currentRow)
    || looseInMore && !!selectedPage && loosePages([selectedPage]).length > 0);
  const holdsMatch = (row: SidebarRow) => !!treeFilter && (row.folder ? treeFilter.folders.has(row.folder.path) : pagesOfBareSpace(row, treeFilter.pages).length > 0);
  const sidebarList = () => {
    // The filter looks through the whole list, so while it is in use every match stands below it.
    const hidden = !treeFilter ? list.hidden : list.all.filter(row => matchesQuery(treeQuery, row.name) || holdsMatch(row));
    const loose = looseInMore || treeFilter ? loosePages(shownPages) : [];
    return <>
      {sidebar?.onOpenAboutYou && <ul className="notes-page-list notes-inventory-root-pages"><li><button type="button" className="notes-page-button notes-inventory-page" data-active={sidebar.aboutYouOpen ? "true" : undefined} aria-current={sidebar.aboutYouOpen ? "page" : undefined} onClick={sidebar.onOpenAboutYou}><User aria-hidden="true" size={16}/><span className="notes-page-title">{t("aboutYou.title")}</span></button></li></ul>}
      {folderFormParentPath === "" && folderCreateForm}
      <ul className="notes-inventory-collections">{!treeFilter && list.shown.map(row => renderRow(row))}</ul>
      {list.looseShown && !treeFilter && <ul className="notes-page-list notes-inventory-root-pages" data-top-level data-drop={rootDrop}>{loosePages(pages).map(renderPage)}</ul>}
      {scope.team && <JoinedTeamPages variant="sidebar" onOpenPage={sidebar?.onOpenTeamPage}/>}
      <div ref={moreRef} data-sidebar-more data-drop={rowDrag.target?.to === "more" ? "true" : undefined}>
        <button type="button" className="notes-page-button notes-inventory-page notes-inventory-more" aria-expanded={moreOpen} aria-current={currentInMore && !moreOpen ? "true" : undefined} data-active={currentInMore && !moreOpen ? "true" : undefined} onClick={() => { setMoreFolded(moreOpen); setTreeQuery(""); if (!moreOpen) showMore(); }}><DotsThree aria-hidden="true" size={16}/><span className="notes-page-title">{list.hidden.length > 0 ? t("sidebar.moreSpaces", { count: list.hidden.length }) : t("sidebar.more")}</span></button>
        {moreOpen && <>
          {list.all.length + loose.length > 0 || treeFilter ? <TileSearch value={treeQuery} onChange={setTreeQuery} label={t("pages.folders.filterTree")} /> : null}
          <ul className="notes-inventory-collections">{hidden.map(row => renderRow(row, holdsMatch(row) ? treeFilter : null))}</ul>
          {loose.length > 0 && <ul className="notes-page-list notes-inventory-root-pages" data-top-level data-drop={rootDrop}>{loose.map(renderPage)}</ul>}
          {treeFilter && hidden.length + loose.length === 0 && <p className="notes-list-state">{t("pages.folders.filterNothing")}</p>}
          {!treeFilter && <ul className="notes-page-list notes-inventory-root-pages">
            {hasArchived && <li><button type="button" className="notes-page-button notes-inventory-page" onClick={sidebar?.onOpenArchived}><Archive aria-hidden="true" size={16}/><span className="notes-page-title">{t("pages.archive.title")}</span></button></li>}
            <li><button type="button" className="notes-page-button notes-inventory-page" data-active={sidebar?.allSpacesOpen ? "true" : undefined} aria-current={sidebar?.allSpacesOpen ? "page" : undefined} onClick={sidebar?.onOpenAllSpaces}><SpaceMark active={false} inheritColor/><span className="notes-page-title">{t("sidebar.allSpaces")}</span></button></li>
          </ul>}
        </>}
      </div>
    </>;
  };
  // A folder just made is brought into view; with no room in the list it stands under More, opened.
  const madeFolder = useRef<string | null>(null);
  useEffect(() => {
    const made = madeFolder.current && list.all.find(row => row.folder?.path === madeFolder.current);
    if (!made) return;
    const row = scrollRef.current?.querySelector(`[data-row="${CSS.escape(made.key)}"]`);
    if (!row && moreFolded) { setMoreFolded(false); return; }
    madeFolder.current = null;
    row?.scrollIntoView?.({ block: "nearest" });
  });
  const movingPage = movingPageId ? pages.find(page => page.id === movingPageId) : undefined;
  return <section aria-label={fileTree ? undefined : t("sidebar.notes")} className={`notes-list-panel notes-inventory-panel${fileTree ? " notes-inventory-panel--file-tree" : ""}${sidebar ? " notes-inventory-panel--sidebar" : ""}`}>
    {fileTree ? <h2 className="sr-only">{t("pages.folders.title")}</h2> : <div className="notes-list-header"><h2>{t("sidebar.notes")}</h2><div className="flex items-center gap-1">
      {!exampleWiki && onCreatePage && <button type="button" className="notes-list-create" aria-label={t("sidebar.newNote")} title={t("sidebar.newNote")} onClick={() => { if (selectedPath === null) onCreatePage(); else onCreatePage(selectedPath); }}><Plus aria-hidden="true" size={16}/></button>}
      {!member && <button type="button" className="notes-list-create" aria-label={t("pages.folders.newFolder")} title={t("pages.folders.newFolder")} disabled={!canCreate || createPending} onClick={event => { if (creating) closeFolderForm(false); else openCreateFolderFormAt(selectedPath ?? "", event.currentTarget); }}><FolderPlus aria-hidden="true" size={16}/></button>}
    </div></div>}
    {!fileTree && folderCreateForm}
    {!fileTree && <label className="notes-list-filter"><span className="sr-only">{t("pages.folders.searchAll")}</span><MagnifyingGlass aria-hidden="true" size={14}/><input aria-label={t("pages.folders.searchAll")} placeholder={t("pages.folders.searchAll")} onChange={event => setFilter(event.target.value)} type="search" value={filter}/></label>}
    {fileTree && !sidebar && <TileSearch value={treeQuery} onChange={setTreeQuery} label={t("pages.folders.filterTree")} />}
    <div className="notes-list-scroll" ref={scrollRef} {...treeDrag} data-drop={sidebar ? undefined : rootDrop} tabIndex={fileTree ? sidebar ? -1 : 0 : undefined} role={fileTree ? "group" : undefined} aria-label={fileTree ? t("pages.folders.title") : undefined} onContextMenu={fileTree ? handleContextMenu : undefined} onKeyDown={fileTree ? handleContextMenuKey : undefined}>
      {(active.isPending || drafts.isPending || sidebar && !list.settled) ? <p className="notes-list-state" role="status">{t("pages.overview.loading")}</p> : nothingRead ? readFailed : <>
      {(active.isError || drafts.isError) && readFailed}
        {!fileTree && <button type="button" className="notes-inventory-scope notes-inventory-all" aria-label={t("pages.inventory.all")} data-active={selectedPath === null ? "true" : undefined} aria-current={selectedPath === null ? "page" : undefined} onClick={() => { setFilter(""); onBrowse?.("all"); }} disabled={!onBrowse}><Stack aria-hidden="true" size={16}/><span>{t("pages.inventory.all")}</span></button>}
        {sidebar ? sidebarList() : hasFilter ? <><p className="notes-folder-parent">{t("pages.folders.searchAll")}</p><ul className="notes-page-list">{filterPageInventory(pages, filter, i18n.language).map(renderPage)}</ul>{!filterPageInventory(pages, filter, i18n.language).length && <p className="notes-list-state">{t("pages.overview.noMatches")}</p>}</> : <>
          {folders.data && !folders.data.truncated && (fileTree ? <ul className="notes-inventory-collections">
            {folders.data.folders.filter(folder => folder.parent_path === "" && folderShown(folder.path) && (!treeFilter || treeFilter.folders.has(folder.path))).map(folder => renderFolder(folder, 0))}
          </ul> : <ul className="notes-inventory-collections">{renderFolder({ path: "", parent_path: "", name: t("pages.folders.root") }, 0)}</ul>)}
          {fileTree && <ul className="notes-page-list notes-inventory-root-pages">{loosePages(shownPages).map(renderPage)}</ul>}
          {!fileTree && !browsing && selectedPath === null && <ul className="notes-page-list">{pages.filter(page => pageFolderPath(page) === null).map(renderPage)}</ul>}
          {treeFilter && !shownPages.length && <p className="notes-list-state">{t("pages.folders.filterNothing")}</p>}
          {fileTree && folderFormParentPath === "" && folderCreateForm}
        </>}
        {folderUnavailable && !active.isError && !drafts.isError && <p className="notes-list-state" role="status">{t("pages.folders.unavailable")}</p>}
      </>}
    </div>
    {contextMenu && createPortal(<div className="mem-popover-surface notes-folder-context-menu" data-sidebar-escape-scope="true" role="menu" aria-label={t("pages.folders.title")} ref={contextMenuRef} style={{ left: contextMenu.x, top: contextMenu.y }} onKeyDown={event => {
      if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); dismissContextMenu(true); }
      else if (event.key === "Tab") dismissContextMenu(false);
      else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
        const items = Array.from(event.currentTarget.querySelectorAll<HTMLElement>("[role='menuitem']"));
        const index = items.indexOf(document.activeElement as HTMLElement);
        if (items.length > 1) { event.preventDefault(); items[(index + (event.key === "ArrowDown" ? 1 : -1) + items.length) % items.length]?.focus(); }
      }
    }}>
      {contextMenu.noteId ? <>
        {!(sidebar && contextNote?.status === "active") && <button type="button" role="menuitem" aria-disabled={!contextNote || (contextNote.status === "draft" ? !onOpenDraft : !onOpenPage)} onClick={() => openContextNote()}>{t("pages.folders.openNote")}</button>}
        {contextNote?.status === "active" && onOpenPage && <button type="button" role="menuitem" onClick={() => openContextNote(true)}>{t("pages.folders.openInNewTab")}</button>}
        {sidebar && contextNote && canWriteIn(contextNote.space ?? null) && canRename(contextNote) && <button type="button" role="menuitem" onClick={() => { setContextMenu(null); setRenamingPageId(contextNote.id); }}>{t("pages.folders.rename")}</button>}
        {sidebar && contextNote?.status === "active" && canWriteIn(contextNote.space ?? null) && inventoryPageFilename(contextNote) && <button type="button" role="menuitem" onClick={() => { setContextMenu(null); setMovingPageId(contextNote.id); }}>{t("pages.folders.move")}</button>}
        {!exampleWiki && !scope.team && contextNote?.status === "active" && <button type="button" role="menuitem" onClick={() => { const { id, title } = contextNote; setContextMenu(null); if (pinnedPages.some(pinned => pinned.id === id)) unpinPage(id); else pinPage({ id, title }); }}>{t(pinnedPages.some(pinned => pinned.id === contextNote.id) ? "sidebar.unpinPage" : "sidebar.pinPage")}</button>}
        {!exampleWiki && !member && canArchivePage(contextNote) && <button type="button" role="menuitem" onClick={() => { if (!contextNote) return; const { id: noteId } = contextNote; const { invoker } = contextMenu; setContextMenu(null); void archiveNote(noteId, invoker); }}>{t("pageDetail.archivePage")}</button>}
        {!exampleWiki && !member && <button type="button" role="menuitem" className="is-danger" aria-disabled={!contextNote} onClick={() => { if (!contextNote) return; const { id: noteId } = contextNote; setContextMenu(null); void deleteNote(noteId); }}>{t("pages.folders.deleteNote")}</button>}
      </> : sidebar ? rowMenu(contextMenu).map(item => <button key={item.label} type="button" role="menuitem" className={item.danger ? "is-danger" : undefined} aria-disabled={item.disabled} onClick={() => { setContextMenu(null); item.run(contextMenu); }}>{item.label}</button>) : <><button type="button" role="menuitem" aria-disabled={!canCreate || createPending || creating} onClick={() => { if (!canCreate || createPending || creating) return; const { path, invoker } = contextMenu; setContextMenu(null); openCreateFolderFormAt(path, invoker); }}>{t("pages.folders.newFolderIn", { name: contextMenu.path.split("/").pop() || t("pages.folders.root") })}</button>
        {canChangeFolder(contextMenu.path) && <>
          <button type="button" role="menuitem" onClick={() => { const { path } = contextMenu; setContextMenu(null); setRenamingPath(path); }}>{t("pages.folders.rename")}</button>
          <button type="button" role="menuitem" className="is-danger" onClick={() => { const { path, invoker } = contextMenu; setContextMenu(null); void deleteFolder(path, invoker); }}>{t("pages.folders.deleteFolder")}</button>
        </>}
      </>}
    </div>, document.body)}
    {movingPage && createPortal(<MovePageDialog page={movingPage} onClose={() => { setMovingPageId(null); focusPageRow(movingPage.id); }}/>, document.body)}
  </section>;
}
