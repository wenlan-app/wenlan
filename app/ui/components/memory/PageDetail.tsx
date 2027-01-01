// SPDX-License-Identifier: AGPL-3.0-only
import type { SettingsSection } from "./settings/SettingsSidebar";
import { clearPageSection, headingKey, pendingPageSection, requestPageSection, wikilinkHeading } from "../../lib/pageSection";
import SourceDocumentPreview from "./sources/SourceDocumentPreview";
import { SourceDocumentReader } from "./sources/SourceDocumentReader";
import { SourceLifecycleControl } from "./sources/SourceLifecycleControl";
import { resolveSourceReference } from "../../lib/sourceLifecycleApi";
import { RestorePageDialog } from "./pages/RestorePageDialog";
import { archiveWikiPage, canArchivePage } from "./pages/archiveWikiPage";
import { WorkspaceBackButton } from "./navigation/WorkspaceNavigation";
import { useState, useCallback, useMemo, useRef, useEffect, useLayoutEffect, useContext, useId } from "react";
import { useQuery, useQueries, useMutation, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import { createPortal } from "react-dom";
import { toast } from "sonner";
import { WorkspaceDocumentToolsHostContext, WorkspaceNoteGroupContext } from "./navigation/WorkspacePaneHost";
import type { NoteInspectorTab } from "./page/NoteInspectorTabs";
import { TeamSentLine } from "./page/TeamSentLine";
import { PageChangedLine } from "./page/PageChangedLine";
import { openPageMapOnVisit, usePageInspectorSession } from "./page/usePageInspectorSession";
import { takePendingJump } from "../../lib/pageMap/doorTrail";
import { preserveReadingPosition } from "./page/readingReflowAnchor";
import { ArrowLeft, ArrowsIn, ArrowsOut, FilePdf, Info, TreeStructure } from "@phosphor-icons/react";
import {
  getPage,
  getPageLinks,
  getPageRevisions,
  getEntityDetail,
  redistillPage,
  setPageReviewRequired,
  getPageSentences,
  acceptSentenceProposal,
  rejectSentenceProposal,
  updatePage,
  renamePage,
  getDaemonVersion,
  getSystemInfo,
  daemonMeetsFloor,
  recordPageEditorDiagnostic,
  deletePage,
  clipboardWrite,
  removePageLook,
  restorePageLook,
  getPageSources,
  reviewPage,
  pageReviewSupported,
  parseEntityGuardError,
  markPageBasis,
  fetchWebpage,
  ingestWebpage,
  deleteFileChunks,
  getChunks,
  listIndexedFiles,
  type Entity,
  type BasisConfirmOutcome,
  type BasisRef,
  type CodeBasisRef,
  type Page,
  type PageCitation,
  type PageReviewOutcome,
  type IndexedFileInfo,
  type UpdatePageFailureKind,
  fixPageRange,
  fixPageSource,
  FixPageRangeError,
} from "../../lib/tauri";
// Imported from its own module, not the lib/tauri barrel: tests mock that
// barrel, and a mocked module would shadow the value this must stay bound to.
import { PAGE_EDIT_DAEMON_FLOOR } from "../../lib/daemonVersion";
import { confirmAction } from "../../lib/confirmAction";
import { withoutSectionLabel } from "../../lib/displayTitle";
import { useExampleWikiActive } from "../../lib/exampleWiki/mode";
import { EXPLICIT_BROWSE_QUERY_POLICY, useTruthStatus } from "../../hooks/useTruthStatus";
import { PageTruthBadges } from "./PageTruthBadges";
import ContentRenderer, { EmbedPageContext } from "./ContentRenderer";
import { PageReadingLayers, usePageLength } from "./page/PageReadingLayers";
import { pageLayerOffsets } from "./page/pageLayers";
import type { PageLayersSettings } from "./editor/pageLayersEditing";
import type { SentenceProposalSettings } from "./editor/sentenceProposals";
import type { FixNowSettings } from "./editor/fixNow";
import { fixNowErrorKey, fixNowMissingKey } from "./editor/fixNowMessages";
import { getFixTool, type FixTool } from "../../lib/fixTool";
import { type FixNowNotice, fixNowEntry, fixNowKeysFree, setFixNowEntry, useFixNowEntry } from "./page/fixNowStore";
import { fixSourceLines, fixSourceUndoProblem, undoneSources, type FixSourceRun } from "./page/fixSource";
import type { AiChangeMarkSettings } from "./editor/aiChangeMarks";
import type { SentenceAuthorshipSettings } from "./editor/sentenceAuthorship";
import { proposalsInFolds } from "./page/proposalsInFolds";
import RelatedPages from "./page/RelatedPages";
import PageInfo from "./page/PageInfo";
import { PageSessionSources } from "./sessions/SessionSourceSection";
import { OriginalPageView } from "./page/original/OriginalPageView";
import { LookView } from "./page/look/LookView";
import { LookPencil } from "./page/look/LookPencil";
import { usePageLook } from "./page/look/usePageLook";
import { setTaskDone } from "./page/look/lookCheck";
import { pageLooksEnabled } from "./page/look/lookFeature";
import { pinPage, renamePinnedPage, unpinPage, usePinnedPages } from "./navigation/pinnedPages";
import { SCOPE_PRIVATE, useScope } from "./team/scope";
import { markPageShown, pageLastShown } from "../../lib/lastLooked";
import PageInfoDrawer from "./page/PageInfoDrawer";
import { DetailInfoContent, DetailReadingFrame } from "./DetailLayout";
import { InfoAction } from "./page/InfoAction";
import "./page/pageDocumentTools.css";
import KnowledgeContext from "./context/KnowledgeContext";
import { pageReviewNotice, type PageReviewNotice } from "./page/pageReviewNotice";
import { RailPanelTitle } from "./MemoryDetailPrimitives";
import { PageLockedNotice, PageLockSwitch } from "./page/PageLockSwitch";
import { AiUpdateLine } from "./page/AiUpdateLine";
import { isYours, ThisSentence, sentenceWriterLabel } from "./page/ThisSentence";
import { processCitations, stripCitationLinks } from "../../lib/pageCitations";
import { stripLedeLabel } from "../../lib/pageLede";
import CitationChip from "./page/CitationChip";
import { PageTour } from "../onboarding/PageTour";
import { ReferencePreview } from "./links/ReferencePreview";
import { ReferenceNavigationProvider } from "./links/ReferenceNavigationContext";
import type { ReferencePreviewRequest, ReferenceTarget } from "./links/referenceTypes";
import { isWebBuild } from "../../web/runtime";
import { usePersonHere } from "../../web/NotConnectedNote";
import { isTeamMemberMode } from "../../web/team";
import { useExperiment } from "../../lib/experiments";
import { useTeamAccess } from "../../web/teamAccess";
import PageCanvas from "./PageCanvas";
import {
  prepareMarkdownSource,
  serializeMarkdownSource,
  storedRangeForEditorRange,
  type MarkdownSourceProfile,
  type PreparedMarkdownSource,
} from "./editor/markdownSourceContract";
import {
  type PageEditBaseline,
  type PageSaveCoordinatorState,
} from "./editor/pageSaveCoordinator";
import {
  MarkdownEditor,
  type MarkdownEditorHandle,
  type MarkdownEditorStatus,
  type MarkdownEditorSelection,
} from "./editor/MarkdownEditor";
import type { LinkCompletionNote } from "./editor/wikiLinkCompletion";
import type { PastedSourceSaved } from "./editor/sourcePaste";
import { sourceLinkCardMount, sourceLinkIconMount, type SourceLinkIconActions } from "./editor/sourceLinkIcon";
import { sourceLinkKey } from "./editor/sourceLinkKey";
import { SHARE_PREVIEW_APPS, sharePreview as readSharePreview, sharePreviewTitle } from "./sources/sharePreview";
import { getSourceAppFromUrl, sourceAppName, sourceHandleFromUrl, sourceLinkKind, type SourceApp } from "./sources/sourcePresentation";
import { linkCompletionText, pageTitleKey, trimLikeDaemon } from "./editor/pageTitleKey";
import { loadAllLinkCandidates, linkNotesFor } from "./page/linkCandidates";
import { leadingMarkdownH1, leadingMarkdownH1MatchesTitle, withoutLeadingTitleH1 } from "./editor/pageEditorPresentation";
import { MovePageDialog } from "./pages/MovePageDialog";
import { useKnowledgeFolders } from "./pages/useKnowledgeFolders";
import { PageProjectionNotice } from "./pages/PageProjectionNotice";
import { pageRenamed, pageRenameRefusal } from "./pages/pageRenamed";
import { canRename } from "./pages/PageRenameForm";
import { applyTextEdits, renameRewriteExplaining } from "./pages/renameLinkRewrite";
import { inventoryPageFilename, type PageProjectionIssue } from "./pages/pageInventory";
import { loadCodeMirrorEditor } from "./editor/loadCodeMirrorEditor";
import { mergeEdits } from "./editor/mergeDraft";
import { PageAutosave } from "./editor/pageAutosave";
import { createPageOperationId, takePageHandover } from "./editor/pageHandover";
import { NoteReviewNotice, isBlockingRefreshReason, waitingMessage, waitsForAiTool } from "./page/NoteReviewNotice";
import { useBasisActions } from "./page/useBasisActions";
import { cardSection, headingOf } from "../../lib/materialCards";
import { useSaveBeforeLeaving } from "../../lib/useSaveBeforeLeaving";
import { forgetUnsavedWords, leaveUnsavedWords, takeUnsavedWords } from "../../lib/unsavedPageWords";
import { createMaterialGridStore, PageFiles } from "./page/PageFiles";
import { useCodeBasisActions } from "./page/useCodeBasisActions";
import { basisCountLabel } from "./page/format";
import PageExportDialog from "./page/PageExportDialog";
import { SummaryViewSwitch } from "./page/SummaryViewSwitch";
import { ShareDialog } from "./sharing/ShareDialog";
import { useCanShare } from "./sharing/team";
import { SharedWithLine } from "./sharing/SharedWithLine";
import { ConcurrentEditLine, keptFromOwnComputer, markConcurrentEditSeen, unseenConcurrentEdit } from "./sharing/ConcurrentEditLine";
import { isLinkedFile } from "../../lib/savedFrom";
import { pageShare, sharedWriter, sharesForRow, spaceShare, useShares } from "./sharing/sharing";
import { pageFolderPath } from "./pages/pageInventory";
import { isRulesFolder } from "./pages/pageSections";
import { HowIWorkPage } from "./skills/HowIWorkPage";
import { RulesFolderPageHead } from "./skills/RulesToolsHeader";
import { howIWorkHeading, howIWorkPageTitle, isHowIWorkPage } from "./skills/howIWorkModel";

interface PageDetailProps {
  pageId: string;
  projectionIssue?: PageProjectionIssue;
  onProjectionResolved?: () => void;
  /** Navigation intent: ordinary pages can start editing; review origins read. */
  initialMode?: "read" | "edit";
  initialSelection?: MarkdownEditorSelection;
  onSelectionChange?: (selection: MarkdownEditorSelection) => void;
  onEditorReady?: () => void;
  onBack: () => void;
  onDeleted?: (pageId: string) => void;
  /** Lets a list row (the folder tree) archive this page through
   *  its own editor owner: the same flush, confirmation and action lock.
   *  The registered function resolves false when the page is busy. */
  onRegisterArchive?: (pageId: string, archive: (() => Promise<boolean>) | null) => void;
  /** Called after this archived page was restored from its read-only banner. */
  onRestored?: (pageId: string) => void;
  onMemoryClick: (sourceId: string) => void;
  onPageClick?: (pageId: string) => void;
  onEntityClick?: (entityId: string) => void;
  onOpenGraph?: (pageId: string) => void;
  /** Make this tab show another page, instead of opening it in a new tab. */
  onReplacePage?: (pageId: string) => void;
  onOpenReview?: (itemId?: string) => void;
  onDismissAttachedPageNotice?: () => void;
  /** `notShown`: the open editor still holds an older text, so this is a new name, not a read. */
  onPageLoaded?: (page: Pick<Page, "id" | "status" | "title">, notShown?: boolean) => void;
  /** The page could not be loaded, so its tab can stop waiting for a name. */
  onPageLoadFailed?: (pageId: string) => void;
  onSavePendingChange?: (pending: boolean) => void;
  onEditDirtyChange?: (dirty: boolean) => void;
  onRegisterFlush?: (flush: (() => Promise<boolean>) | null) => void;
  showAttachedPageNotice?: boolean;
  /** Someone still getting started: the first page Wenlan writes shows its tips. */
  pageTour?: boolean;
  /** Opens Settings › General, where the name others see is changed. */
  onOpenSettings?: (section?: SettingsSection) => void;
}

/** How often an open page checks for edits made outside Wenlan. */
const PAGE_REFRESH_MS = 5_000;

function relativeTimeFromISO(iso: string, t: TFunction): string {
  const diff = Math.floor((Date.now() - new Date(iso).getTime()) / 1000);
  if (diff < 60) return t("pageDetail.dateline.relativeJustNow");
  if (diff < 3600) {
    return t("pageDetail.dateline.relativeMinutesAgo", {
      count: Math.floor(diff / 60),
    });
  }
  if (diff < 86400) {
    return t("pageDetail.dateline.relativeHoursAgo", {
      count: Math.floor(diff / 3600),
    });
  }
  return t("pageDetail.dateline.relativeDaysAgo", {
    count: Math.floor(diff / 86400),
  });
}

function normalizeLinkLabel(label: string): string {
  return pageTitleKey(label);
}

function parseWikilink(inner: string): { targetLabel: string; displayText: string; hasAlias: boolean } {
  const pipeIndex = inner.indexOf("|");
  const rawTarget = pipeIndex >= 0 ? inner.slice(0, pipeIndex) : inner;
  const headingIndex = rawTarget.indexOf("#");
  const targetLabel = trimLikeDaemon(headingIndex >= 0 ? rawTarget.slice(0, headingIndex) : rawTarget);
  const targetDisplay = targetLabel || rawTarget.trim();
  const alias = pipeIndex >= 0 ? inner.slice(pipeIndex + 1).trim() : "";
  return {
    targetLabel,
    displayText: alias || targetDisplay || inner.trim(),
    hasAlias: alias.length > 0,
  };
}


function localShortcutModifier(): "Cmd" | "Ctrl" {
  if (typeof navigator === "undefined") return "Ctrl";
  return navigator.platform.toLowerCase().startsWith("mac") ? "Cmd" : "Ctrl";
}

const PAGE_LINK_ANCHOR_PREFIX = "#concept:";
/** Between a link's page id and the heading it opens the page at. */
const PAGE_LINK_HEADING_MARK = "~section:";

function safeDecode(text: string): string {
  try {
    return decodeURIComponent(text);
  } catch {
    return text;
  }
}
type MenuInitialFocus = "first" | "last";

type PageEditGate =
  | { kind: "closed" }
  | { kind: "unsupported"; version: string | null }
  | { kind: "normalize"; prepared: PreparedMarkdownSource }
  | { kind: "editor" };

type ConflictLatestSource =
  | { kind: "idle" }
  | { kind: "loading"; operationId: string }
  | { kind: "loaded"; operationId: string; page: Page }
  | { kind: "error"; operationId: string };

function enabledMenuItems(menu: HTMLDivElement | null): HTMLElement[] {
  if (!menu) return [];
  const items = Array.from(
    menu.querySelectorAll<HTMLElement>('[role^="menuitem"]:not(:disabled)'),
  );
  const renderedItems = items.filter((item) => item.getClientRects().length > 0);
  return renderedItems.length > 0 ? renderedItems : items;
}

function focusMenuBoundary(
  menu: HTMLDivElement | null,
  boundary: MenuInitialFocus,
): void {
  const items = enabledMenuItems(menu);
  (items[boundary === "first" ? 0 : items.length - 1] ?? menu)?.focus();
}

function handleMenuKeyDown(
  event: React.KeyboardEvent<HTMLDivElement>,
  menu: HTMLDivElement | null,
  closeMenu: () => void,
  trigger: HTMLButtonElement | null,
): void {
  if (!["ArrowDown", "ArrowUp", "Home", "End", "Escape"].includes(event.key)) {
    return;
  }

  event.preventDefault();
  event.stopPropagation();

  if (event.key === "Escape") {
    closeMenu();
    trigger?.focus();
    return;
  }

  const items = enabledMenuItems(menu);
  if (items.length === 0) return;

  const currentIndex = items.indexOf(document.activeElement as HTMLElement);
  let nextIndex = 0;
  if (event.key === "End") {
    nextIndex = items.length - 1;
  } else if (event.key === "ArrowDown") {
    nextIndex = currentIndex < 0 ? 0 : (currentIndex + 1) % items.length;
  } else if (event.key === "ArrowUp") {
    nextIndex = currentIndex < 0
      ? items.length - 1
      : (currentIndex - 1 + items.length) % items.length;
  }
  items[nextIndex]?.focus();
}

/** Sites that show the daemon a sign-in page instead of the post or document. */
const SIGN_IN_APPS: ReadonlySet<SourceApp> = new Set(["gmail", "slack", "x", "threads", "instagram", "xiaohongshu"]);
const PRIVATE_APPS: ReadonlySet<SourceApp> = new Set(["gmail", "slack"]);
// A note above an article about other pages, as Wikipedia puts first.
const HATNOTE = /redirects here|^for other uses|^this article is about|^not to be confused with/i;

export default function PageDetail({
  pageId,
  projectionIssue,
  onProjectionResolved,
  initialMode = "read",
  initialSelection,
  onSelectionChange,
  onEditorReady,
  onBack,
  onDeleted,
  onRegisterArchive,
  onRestored,
  onMemoryClick,
  onPageClick,
  onEntityClick,
  onOpenGraph,
  onReplacePage,
  onOpenReview,
  onDismissAttachedPageNotice,
  onPageLoaded,
  onPageLoadFailed,
  onSavePendingChange,
  onEditDirtyChange,
  onRegisterFlush,
  showAttachedPageNotice = false,
  pageTour = false,
  onOpenSettings,
}: PageDetailProps) {
  const web = isWebBuild();
  // Fix now is the person's own ask: on the web only in a tab that counts
  // as the person.
  const personHere = usePersonHere();
  // A team member on the web: page actions other than editing have no gate
  // row, and a member with read access changes nothing.
  const teamAccess = useTeamAccess();
  const { t, i18n } = useTranslation();
  const queryClient = useQueryClient();
  const [wikiLinkPreview, setWikiLinkPreview] = useState<ReferencePreviewRequest | null>(null);
  const wikiLinkPreviewLeaveTimerRef = useRef<number | null>(null);
  const [moveOpen, setMoveOpen] = useState(false);
  // A member has folders only while the owner keeps each Space in a folder
  // of its own; then the list holds each of their Spaces as a top folder.
  const memberFolders = useKnowledgeFolders({ enabled: teamAccess.member });
  const [editing, setEditing] = useState(false);
  const [restoreOpen, setRestoreOpen] = useState(false);
  useEffect(() => setRestoreOpen(false), [pageId]);
  const [renaming, setRenaming] = useState(false);
  // IME composition in the rename field: Enter picks a candidate and Escape
  // drops the preedit, so neither may submit or cancel the rename.
  const renameComposingRef = useRef(false);
  const [titleRenamePending, setTitleRenamePending] = useState(false);
  const [renameTitle, setRenameTitle] = useState("");
  const [renameExpectedVersion, setRenameExpectedVersion] = useState<number | null>(null);
  const [renameError, setRenameError] = useState(false);
  // Refused for a reason a reload cannot change: which text says so.
  const [renameRefused, setRenameRefused] = useState<
    "pages.archive.titleTaken" | null
  >(null);
  const exampleWiki = useExampleWikiActive();
  const teamScope = useScope();
  const pagePinned = usePinnedPages().some((pinned) => pinned.id === pageId);
  const readingSessionKey = JSON.stringify([exampleWiki ? "example" : "own", pageId]);
  const { infoOpen, setInfoOpen, canvasOpen, setCanvasOpen, pdfPreview, setPdfPreview, pdfPreviewOpen, setPdfPreviewOpen } = usePageInspectorSession(readingSessionKey);
  const [sourcePreview, setSourcePreview] = useState<IndexedFileInfo | null>(null);
  useEffect(() => {
    setSourcePreview(null);
  }, [pageId]);
  const [canvasWorkspaceExpanded, setCanvasWorkspaceExpanded] = useState(false);
  const [canvasWorkspaceHost, setCanvasWorkspaceHost] = useState<HTMLDivElement | null>(null);
  const [canvasWorkspaceSupported, setCanvasWorkspaceSupported] = useState(false);
  const pageDetailRootRef = useRef<HTMLDivElement | null>(null);
  const readingPositionCleanupRef = useRef<(() => void) | null>(null);
  const canvasWorkspaceExpandedRef = useRef(false);
  const canvasWorkspaceScrollRef = useRef<{ pageId: string; element: HTMLElement; scrollTop: number } | null>(null);
  const canvasWorkspaceRestoreRef = useRef<{ pageId: string; element: HTMLElement; scrollTop: number } | null>(null);
  const inspectorId = useId();
  const documentToolsHost = useContext(WorkspaceDocumentToolsHostContext);
  const [howIWorkActionsHost, setHowIWorkActionsHost] = useState<HTMLElement | null>(null);
  const noteGroup = useContext(WorkspaceNoteGroupContext);
  // A heading or item clicked on the mind map shows where it is in the page.
  const showPageLine = useCallback(({ text, heading }: { text: string; heading: string | null }) => {
    const root = pageDetailRootRef.current;
    if (!root) return;
    const norm = (value: string) => value.replace(/\s+/g, " ").trim().toLowerCase();
    const outsideMap = (el: Element) => !el.closest(".page-canvas, .note-inspector-panel");
    const find = (selector: string, want: string, prefix: boolean) => {
      const target = norm(want);
      if (!target) return null;
      return Array.from(root.querySelectorAll(selector)).find((el) => {
        if (!outsideMap(el)) return false;
        const have = norm(el.textContent ?? "");
        return prefix ? have.startsWith(target.slice(0, 40)) : have === target;
      }) ?? null;
    };
    const headings = "h1, h2, h3, h4, h5, h6";
    const hit = text === heading
      ? find(headings, text, false)
      : find("li, td, p", text, true) ?? (heading ? find(headings, heading, false) : null);
    hit?.scrollIntoView({ block: "center", behavior: "smooth" });
  }, []);


  const setPageDetailRootRef = useCallback((node: HTMLDivElement | null) => {
    readingPositionCleanupRef.current?.();
    readingPositionCleanupRef.current = node ? preserveReadingPosition(node) : null;
    pageDetailRootRef.current = node;
    setCanvasWorkspaceSupported(node?.parentElement?.closest(".wiki-workspace-content") != null);
  }, []);
  const changeCanvasWorkspaceExpanded = useCallback((expanded: boolean) => {
    if (expanded) {
      const wikiWorkspace = pageDetailRootRef.current?.parentElement?.closest<HTMLElement>(".wiki-workspace-content");
      canvasWorkspaceScrollRef.current = wikiWorkspace
        ? { pageId, element: wikiWorkspace, scrollTop: wikiWorkspace.scrollTop }
        : null;
      canvasWorkspaceRestoreRef.current = null;
    } else if (canvasWorkspaceExpandedRef.current) {
      canvasWorkspaceRestoreRef.current = canvasWorkspaceScrollRef.current;
    }
    canvasWorkspaceExpandedRef.current = expanded;
    setCanvasWorkspaceExpanded(expanded);
  }, [pageId]);
  canvasWorkspaceExpandedRef.current = canvasWorkspaceExpanded;
  useLayoutEffect(() => {
    if (canvasWorkspaceScrollRef.current?.pageId !== pageId) {
      canvasWorkspaceScrollRef.current = null;
      canvasWorkspaceRestoreRef.current = null;
    }
  }, [pageId]);
  useLayoutEffect(() => {
    if (canvasWorkspaceExpanded) return;
    const snapshot = canvasWorkspaceRestoreRef.current;
    canvasWorkspaceRestoreRef.current = null;
    canvasWorkspaceScrollRef.current = null;
    if (!snapshot || snapshot.pageId !== pageId || !snapshot.element.isConnected) return;
    snapshot.element.scrollTop = snapshot.scrollTop;
  }, [canvasWorkspaceExpanded, pageId]);
  const [editDirty, setEditDirty] = useState(false);
  const [editInitialDocument, setEditInitialDocument] = useState("");
  const [editInitialHistory, setEditInitialHistory] = useState<unknown>(undefined);
  const [editHasMatchingTitle, setEditHasMatchingTitle] = useState(false);
  // The editor's opening `# heading` is the page's name: editing it renames
  // the page once the writer leaves that line (UX: one title, no rename pencil).
  const titleLineRef = useRef(false);
  const titleLineRenameRef = useRef(false);
  /** The alert on the page is about a refused rename from the title line. */
  const titleLineRefusedRef = useRef(false);
  const [editGate, setEditGate] = useState<PageEditGate>({ kind: "closed" });
  const [editBaseline, setEditBaseline] = useState<PageEditBaseline | null>(null);
  const [sourceProfile, setSourceProfile] =
    useState<MarkdownSourceProfile | null>(null);
  const [saveState, setSaveState] = useState<PageSaveCoordinatorState>({
    phase: "idle",
  });
  // Why the last save did not go through. It stays shown while a retry runs,
  // so the notice does not blink.
  const [saveProblem, setSaveProblem] = useState<Extract<
    PageSaveCoordinatorState,
    { phase: "retryable" | "failed" | "upgrade_required" }
  > | null>(null);
  const [conflictLatest, setConflictLatest] =
    useState<ConflictLatestSource>({ kind: "idle" });
  const [editValidation, setEditValidation] = useState<string | null>(null);
  const [editorFallbackSessionId, setEditorFallbackSessionId] =
    useState<string | null>(null);
  const [editorShortcutModifier, setEditorShortcutModifier] =
    useState<"Cmd" | "Ctrl">(localShortcutModifier);
  const [editorStatus, setEditorStatus] = useState<MarkdownEditorStatus>({
    sessionId: "",
    engine: "loading",
    ready: false,
    compositionActive: false,
    canUndo: false,
    canRedo: false,
  });
  const [editorSessionToken, setEditorSessionToken] = useState<{
    id: string;
    epoch: number;
  } | null>(null);
  const editorFocusIntentRef = useRef<{
    pageId: string;
    beginEditAttempt: number;
    epoch: number | null;
    focus: boolean;
  } | null>(null);
  const focusedEditorSessionRef = useRef<number | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  // Set only alongside a delete-blocked-by-entity actionError, so the "Open
  // the entity" link renders next to that message and nowhere else.
  const [deleteGuardEntityId, setDeleteGuardEntityId] = useState<string | null>(null);
  const setActionErrorMessage = (message: string | null, entityId: string | null = null) => {
    setActionError(message);
    setDeleteGuardEntityId(entityId);
  };
  const [actionMenuOpen, setActionMenuOpen] = useState(false);
  const [pageExportOpen, setPageExportOpen] = useState(false);
  const [sharingOpen, setSharingOpen] = useState(false);
  // "See mine" on the concurrent-edit line: the version Info opens.
  const [openLostVersion, setOpenLostVersion] = useState<number | null>(null);
  const clearOpenLostVersion = useCallback(() => setOpenLostVersion(null), []);
  const [, setConcurrentSeen] = useState(0);
  const shares = useShares();
  const canShare = useCanShare();
  const [actionMenuPlacement, setActionMenuPlacement] = useState<{ top: number; right: number } | null>(null);
  const [redistillNotice, setRedistillNotice] = useState<{
    kind: "success" | "warning" | "error";
    message: string;
  } | null>(null);
  const [reviewNotice, setReviewNotice] = useState<PageReviewNotice | null>(null);
  const basisActions = useBasisActions();
  const codeBasisActions = useCodeBasisActions();
  const [materialGrids] = useState(createMaterialGridStore);
  const [textFiles] = useState(createMaterialGridStore);
  // "Edit it yourself" on a changed basis: the next save also confirms it. The
  // ref is what the (once-built) autosave writer reads; the state drives the UI.
  const confirmIntentRef = useRef<{ pageId: string; basis: BasisRef } | null>(null);
  // Opening the review waits for the stored action to finish: while it is
  // pending, the shell refuses to navigate away from this note.
  const openReviewAfterActionRef = useRef<{ pageId: string; itemId: string } | null>(null);
  const takeReviewToOpen = () => {
    const pending = openReviewAfterActionRef.current;
    openReviewAfterActionRef.current = null;
    return pending;
  };
  const basisSaveOutcomeRef = useRef<(outcome: BasisConfirmOutcome) => void>(() => undefined);
  // The same for changed code: the next save of this note also confirms these lines.
  const codeConfirmIntentRef = useRef<{ pageId: string; row: CodeBasisRef } | null>(null);
  const codeSaveConfirmRef = useRef<(intent: { pageId: string; row: CodeBasisRef }) => void>(() => undefined);
  const [canvasSwitchPending, setCanvasSwitchPending] = useState(false);
  const [storedActionPending, setStoredActionPending] = useState(false);
  const storedActionRef = useRef<object | null>(null);
  const canvasSwitchAttemptRef = useRef(0);
  const canvasSwitchPendingRef = useRef(false);
  const canvasReturnToEditorRef = useRef(false);
  const mountedRef = useRef(false);
  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      storedActionRef.current = null;
      canvasSwitchAttemptRef.current += 1;
    };
  }, []);
  // Fetched beside the page, so the first page opened does not wait for it.
  useEffect(() => { void loadCodeMirrorEditor().catch(() => undefined); }, []);
  const showCanvas = canvasOpen && !editing;
  const editorRef = useRef<MarkdownEditorHandle>(null);
  const editDocumentRef = useRef("");
  const editDirtyRef = useRef(false);
  const editPageTitleRef = useRef("");
  const beginEditAttemptRef = useRef(0);
  const renameAttemptRef = useRef(0);
  const titleRenamePendingRef = useRef(false);
  const titleButtonRef = useRef<HTMLButtonElement>(null);
  const autoEditIntentRef = useRef<{ pageId: string; mode: "read" | "edit" } | null>(null);
  const editorSessionEpochRef = useRef(0);
  const activeEditorSessionRef = useRef<{
    id: string;
    epoch: number;
  } | null>(null);
  const saveStateRef = useRef<PageSaveCoordinatorState>({ phase: "idle" });
  const autosaveRef = useRef<PageAutosave | null>(null);
  const editorPageRef = useRef<Page | null>(null);
  const backAttemptRef = useRef(0);
  const actionMenuTriggerRef = useRef<HTMLButtonElement>(null);
  const infoToggleRef = useRef<HTMLButtonElement>(null);
  const canvasToggleRef = useRef<HTMLButtonElement>(null);
  const pdfToggleRef = useRef<HTMLButtonElement>(null);
  const actionMenuRef = useRef<HTMLDivElement>(null);
  const actionMenuListRef = useRef<HTMLDivElement>(null);
  const actionMenuInitialFocusRef = useRef<MenuInitialFocus>("first");
  // Mouse opens skip the focus ring; keyboard opens keep it, like the Memory menu.
  const [actionMenuKeyboardNavigation, setActionMenuKeyboardNavigation] = useState(false);
  const activePageIdRef = useRef(pageId);
  activePageIdRef.current = pageId;
  // Canonical versions advance during autosave without remounting the editor.
  const editorSessionId = editorSessionToken?.id ?? null;
  const editorSessionEpoch = editorSessionToken?.epoch ?? 0;

  const {
    data: canonicalPage,
    isLoading,
    isLoadingError: pageLoadFailed,
    isFetching: pageIsFetching,
    isFetchedAfterMount: pageFetched,
    isSuccess: pageLoaded,
    refetch: refetchPage,
  } = useQuery({
    queryKey: ["page", pageId],
    queryFn: () => getPage(pageId, "explicit"),
    ...EXPLICIT_BROWSE_QUERY_POLICY,
    // An open page follows edits made in Obsidian or another editor.
    refetchInterval: PAGE_REFRESH_MS,
  });
  // A remote deletion must not unmount the only copy of the local document.
  const page = canonicalPage ?? (
    editing && editorPageRef.current?.id === pageId ? editorPageRef.current : null
  );
  const { cutoverLive } = useTruthStatus();
  // A page's look (UX-LOOK): the switch appears only when it has one. A kept
  // original, an archived page, a topic and the example wiki take none.
  const lookSupported = !!page && page.status === "active" && page.creation_kind !== "original"
    && !exampleWiki && (page as { kind?: string }).kind !== "entity";
  const pageLook = usePageLook({
    pageId,
    supported: lookSupported,
    version: page ? `${page.version}:${page.last_modified}` : "",
  });
  const askAiToDesignPage = async () => {
    if (!page) return;
    try {
      await clipboardWrite(t("pageLook.askAiPrompt", { title: page.title }));
      toast.success(t("pageLook.copied"));
    } catch {
      toast.error(t("pageLook.copyFailed"));
    }
  };
  // A look ticked a checklist item (UX-LOOK-7): the page's own text changes,
  // saved as the person's edit, with Undo. Never over unsaved typing.
  const checkFromLook = async (text: string, occurrence: number, done: boolean) => {
    if (!page) return;
    if (editDirtyRef.current) {
      toast.error(t("pageLook.checkFailed"));
      return;
    }
    const latest = queryClient.getQueryData<Page | null>(["page", page.id]) ?? page;
    const content = setTaskDone(latest.content, text, occurrence, done);
    if (content === null) {
      // Already so is fine; an item the text no longer has is not.
      if (setTaskDone(latest.content, text, occurrence, !done) === null) toast.error(t("pageLook.checkFailed"));
      return;
    }
    const save = (next: string, expectedVersion: number) => updatePage({
      id: latest.id, content: next, expectedVersion, callerId: "wenlan-app", operationId: createPageOperationId(),
    });
    const outcome = await save(content, latest.version).catch(() => null);
    if (outcome?.outcome !== "saved") {
      toast.error(t("pageLook.checkFailed"));
      return;
    }
    const saved = await getPage(latest.id, "explicit").catch(() => null);
    if (saved) queryClient.setQueryData(["page", saved.id], saved);
    toast(t(done ? "pageLook.checked" : "pageLook.unchecked"), {
      action: {
        label: t("pageLook.undo"),
        onClick: () => {
          const current = queryClient.getQueryData<Page | null>(["page", latest.id]);
          const back = current ? setTaskDone(current.content, text, occurrence, !done) : null;
          if (!current || back === null) return;
          void save(back, current.version)
            .then((undone) => {
              if (undone.outcome !== "saved") throw new Error("not saved");
              return getPage(latest.id, "explicit");
            })
            .then((page_) => { if (page_) queryClient.setQueryData(["page", page_.id], page_); })
            .catch(() => toast.error(t("pageLook.checkFailed")));
        },
      },
    });
  };
  // Back to the design: what was just typed is saved first, so the design shows
  // it. A refused save stays on the text, where its message shows.
  const backToLook = () => {
    if (!editDirtyRef.current) {
      pageLook.choose("look");
      return;
    }
    const savedPageId = activePageIdRef.current;
    void flushEditor().then((saved) => {
      if (saved && activePageIdRef.current === savedPageId) pageLook.choose("look");
    });
  };
  // A design that comes back never covers words that are not saved yet.
  const restoreLook = async (id: string, version: number | null) => {
    const showing = pageLook.mode === "look";
    const unsaved = editDirtyRef.current && activePageIdRef.current === id;
    if (unsaved) pageLook.choose("text");
    await restorePageLook(id, version);
    await pageLook.refresh();
    if (unsaved && showing && activePageIdRef.current === id) backToLook();
  };
  const removePageLookWithUndo = async () => {
    if (!page) return;
    const id = page.id;
    try {
      const removedId = await removePageLook(id);
      await pageLook.refresh();
      toast(t("pageLook.removed"), {
        action: {
          label: t("pageLook.undo"),
          onClick: () => {
            void restoreLook(id, removedId)
              .catch(() => toast.error(t("pageLook.restoreFailed")));
          },
        },
      });
    } catch {
      toast.error(t("pageLook.removeFailed"));
    }
  };
  const putBackPageLookWithUndo = async (version: number) => {
    if (!page) return;
    const id = page.id;
    const shownId = pageLook.look?.id ?? null;
    try {
      await restoreLook(id, version);
      if (activePageIdRef.current === id) {
        backToLook();
      }
      toast(t("pageLook.restored"), {
        action: {
          label: t("pageLook.undo"),
          onClick: () => {
            void (shownId === null ? removePageLook(id).then(() => pageLook.refresh()) : restoreLook(id, shownId))
              .catch(() => toast.error(t("pageLook.restoreFailed")));
          },
        },
      });
    } catch {
      toast.error(t("pageLook.restoreFailed"));
    }
  };
  // A heading clicked inside a linked page on the mind map: this page opens at it.
  const pageLoadedId = page?.id;
  useEffect(() => {
    if (!pageLoadedId) return;
    const jump = takePendingJump(pageLoadedId);
    if (!jump) return;
    const timer = setTimeout(() => showPageLine(jump), 250);
    return () => clearTimeout(timer);
  }, [pageLoadedId, showPageLine]);

  // Fails closed on purpose, exactly like `useDaemonVersion`: an unreachable
  // daemon leaves this undefined, and undefined must read as "not available"
  // rather than "unknown, offer it anyway". The backend answers with WHY it is
  // unavailable, because the two reasons send you to different places — one is
  // fixed by upgrading the daemon, the other cannot be fixed here at all.
  const { data: reviewAvailability } = useQuery({
    queryKey: ["page-review-supported"],
    queryFn: pageReviewSupported,
    staleTime: 60_000,
    retry: 1,
    enabled: !web,
  });
  const reviewSupported = reviewAvailability === "ready";
  const reviewUnavailableReason =
    reviewAvailability === "platform_unsupported"
      ? t("pageDetail.reviewUnsupportedPlatform")
      : t("pageDetail.reviewUnsupported");

  const reportedPageTitle = page ? howIWorkPageTitle(page, t) : null;
  const [newSidebar] = useExperiment("new-sidebar");
  const side = teamScope.team?.key ?? SCOPE_PRIVATE;
  // A team page restored before its team is known would be recorded on Private; and with no answer, on no side.
  const sideKnown = !teamScope.teamData || teamScope.teamData.ready;
  // Opening the page in the main view records the version shown, for Recent to compare with later; the right-hand pane records nothing.
  // A copy kept from an earlier visit is not the version shown, and neither is one a failed load left: it waits for the page to load.
  const visitKey = `${side}\n${pageId}`;
  const openKey = newSidebar && noteGroup?.id !== "secondary" && !isTeamMemberMode() && !teamAccess.teamLibrary && sideKnown && pageFetched && pageLoaded && page != null
    ? visitKey : null;
  // What the last visit showed, read before this one is recorded: the changed line is about what came after.
  const [lastVisit, setLastVisit] = useState<{ key: string; version?: number }>();
  // Leaving a page ends its visit, whether or not the next one loads: coming back reads the mark again.
  if (lastVisit && lastVisit.key !== visitKey) setLastVisit(undefined);
  useEffect(() => {
    if (openKey === null || page == null) return;
    const version = pageLastShown(side, pageId);
    // A visit records itself again after a reload that failed: the first reading stands.
    setLastVisit((visit) => (visit?.key === openKey ? visit : { key: openKey, version }));
    markPageShown(side, pageId, page.version);
  }, [openKey]);
  const reportedVersion = newSidebar && !isTeamMemberMode() ? page?.version : undefined;
  const reportingEdit = newSidebar && !isTeamMemberMode() && editing;
  useEffect(() => {
    if (page == null) return;
    // A dirty editor can keep an older document while the canonical page changes.
    const loaded = { id: page.id, status: page.status, title: reportedPageTitle ?? page.title };
    if (reportingEdit && editorPageRef.current && editorPageRef.current.version !== page.version) onPageLoaded?.(loaded, true);
    else onPageLoaded?.(loaded);
  }, [onPageLoaded, page?.id, page?.status, reportedPageTitle, reportedVersion, reportingEdit]);

  // A pinned row keeps the page's current name.
  useEffect(() => {
    if (page != null && !exampleWiki) renamePinnedPage(page.id, page.title);
  }, [exampleWiki, page?.id, page?.title]);

  const openMaterialCard = useMemo(() => onPageClick && ((targetId: string, card: string) => {
    requestPageSection(targetId, cardSection(card));
    onPageClick(targetId);
  }), [onPageClick]);

  // Opened from `[[this page#Heading]]`: show that heading once the page is
  // on screen, in the editor or the reading view, whichever is drawn.
  useEffect(() => {
    const heading = pendingPageSection(pageId);
    if (!heading) return;
    const isCard = heading.startsWith("[!material] ");
    let linedUp = false;
    let tries = 0;
    let timer: number | undefined;
    const revealInView = () => {
      const root = pageDetailRootRef.current;
      if (!root) return false;
      const want = headingKey(heading);
      const hit = Array.from(root.querySelectorAll("h1, h2, h3, h4, h5, h6, .material-card__title")).find((el) => {
        const text = el.textContent ?? "";
        return !el.closest(".page-canvas, .note-inspector-panel")
          && headingKey(el.matches(".material-card__title") ? cardSection(text) : text) === want;
      });
      (hit?.closest(".material-card") ?? hit)?.scrollIntoView({ block: "start" });
      return Boolean(hit);
    };
    const attempt = () => {
      // The editor draws a card only near what is on screen, so it goes there
      // first and the card itself is lined up on a later try.
      const found = isCard
        ? revealInView() || (editorRef.current?.revealHeading(heading), false)
        : editorRef.current?.revealHeading(heading) || revealInView();
      // A page seen before is put back where it was left just after it opens,
      // so a card is lined up once more.
      const shown = found && (!isCard || linedUp);
      linedUp = found;
      if (shown || ++tries >= 30) {
        clearPageSection(pageId);
        return;
      }
      timer = window.setTimeout(attempt, 100);
    };
    // Not in this pass: the page opened before may still be the one drawn.
    timer = window.setTimeout(attempt, 0);
    return () => window.clearTimeout(timer);
  }, [pageId, page?.id]);

  const { data: pageLinks } = useQuery({
    queryKey: ["page-links", pageId],
    queryFn: () => getPageLinks(pageId),
    enabled: !!pageId,
    staleTime: 30_000,
    retry: false,
  });

  // The AI's proposals for the person's sentences (UX-WHO-2). A proposal
  // does not change the page, so look again now and then, and sooner on a
  // locked page where every AI change waits here.
  const { data: pageSentences, refetch: refetchSentences } = useQuery({
    queryKey: ["page-sentences", pageId],
    queryFn: () => getPageSentences(pageId),
    enabled: !!pageId && !exampleWiki,
    staleTime: 15_000,
    refetchInterval: canonicalPage?.review_required === true ? 5_000 : 30_000,
    retry: false,
  });
  const pendingProposals = useMemo(
    () => (pageSentences?.page_id === pageId ? pageSentences.proposals : [])
      .filter((proposal) => proposal.status === "pending"),
    [pageSentences, pageId],
  );

  const { data: pageRevisions, isFetching: revisionsLoading, isError: revisionsError, refetch: refetchRevisions } = useQuery({
    queryKey: ["page-revisions", pageId],
    queryFn: () => getPageRevisions(pageId),
    enabled: !!pageId && !teamAccess.teamLibrary,
    staleTime: 30_000,
    retry: false,
  });
  // A version taken from a shared folder lands without this view writing
  // it: catch the history up so who changed it, and any concurrent edit it
  // replaced, show with it.
  const canonicalVersion = canonicalPage?.version;
  const revisionsVersion = pageRevisions?.current_version;
  useEffect(() => {
    if (canonicalVersion != null && revisionsVersion != null && revisionsVersion < canonicalVersion) {
      void refetchRevisions();
    }
  }, [canonicalVersion, revisionsVersion, refetchRevisions]);
  // And the sentences, so a citation a tool just added is described at once.
  const sentencesVersion = pageSentences?.version;
  useEffect(() => {
    if (canonicalVersion != null && sentencesVersion != null && sentencesVersion < canonicalVersion) {
      void refetchSentences();
    }
  }, [canonicalVersion, sentencesVersion, refetchSentences]);

  const outboundTargetByLabel = useMemo(() => {
    const map = new Map<string, { id: string; title?: string | null }>();
    for (const link of pageLinks?.outbound ?? []) {
      if (link.target_page_id) {
        map.set(normalizeLinkLabel(link.label), { id: link.target_page_id, title: link.target_title });
      }
    }
    return map;
  }, [pageLinks]);
  // Notes linked from the `[[` menu render as links before the save comes back.
  const [pickedLinkTargets, setPickedLinkTargets] = useState<{ pageId: string; targets: ReadonlyMap<string, string> }>({ pageId, targets: new Map() });
  const editorWikiLinkTargets = useMemo(() => new Map([
    ...(pickedLinkTargets.pageId === pageId ? pickedLinkTargets.targets : []),
    ...[...outboundTargetByLabel]
      .filter(([, target]) => target.id !== pageId)
      .map(([label, target]) => [label, target.id] as const),
  ]), [outboundTargetByLabel, pageId, pickedLinkTargets]);

  // `[[Title]]` names a note in the page's own Space and `[[Space/Title]]` one
  // in another, so the `[[` menu reads every Space: one read per Space, so not
  // before a `[` is typed or that menu opens. From then on this page's editor
  // session keeps the list live, so a rename or save refreshes it.
  const [linkListWantedIn, setLinkListWantedIn] = useState<string | null>(null);
  const linkListPlace = `${page?.id}:${editorSessionEpoch}`;
  const wantLinkList = () => setLinkListWantedIn(linkListPlace);
  const linkSpace = page?.space ?? null;
  const { data: linkCandidates } = useQuery({
    // Under ["pages"] so every rename and delete that refreshes the library refreshes this too.
    queryKey: ["pages", "link-notes", linkSpace],
    queryFn: () => loadAllLinkCandidates(linkSpace),
    enabled: editing && !!page && linkListWantedIn === linkListPlace,
    staleTime: 30_000,
    // One more try, for a menu already waiting on the first read.
    retry: 1,
  });
  const linkNotes = useMemo((): LinkCompletionNote[] | null => (
    // No menu until there is a list, rather than say that nothing matches.
    page && linkCandidates ? linkNotesFor({ page, ownSpace: linkSpace, spaces: linkCandidates }) : null
  ), [linkCandidates, linkSpace, page]);

  const showWikiLinkPreview = useCallback((targetId: string, anchor: HTMLAnchorElement, keyboard: boolean) => {
    if (wikiLinkPreviewLeaveTimerRef.current !== null) {
      window.clearTimeout(wikiLinkPreviewLeaveTimerRef.current);
      wikiLinkPreviewLeaveTimerRef.current = null;
    }
    setWikiLinkPreview({ target: { kind: "page", id: targetId }, anchor, keyboard });
  }, []);
  const showReferencePreview = useCallback((target: ReferenceTarget, anchor: HTMLAnchorElement, keyboard: boolean) => {
    if (wikiLinkPreviewLeaveTimerRef.current !== null) window.clearTimeout(wikiLinkPreviewLeaveTimerRef.current);
    wikiLinkPreviewLeaveTimerRef.current = null;
    setWikiLinkPreview({ target, anchor, keyboard });
  }, []);
  const leaveWikiLinkPreview = useCallback(() => {
    if (wikiLinkPreviewLeaveTimerRef.current !== null) window.clearTimeout(wikiLinkPreviewLeaveTimerRef.current);
    wikiLinkPreviewLeaveTimerRef.current = window.setTimeout(() => {
      wikiLinkPreviewLeaveTimerRef.current = null;
      setWikiLinkPreview(null);
    }, 120);
  }, []);
  const dismissWikiLinkPreview = useCallback(() => {
    if (wikiLinkPreviewLeaveTimerRef.current !== null) window.clearTimeout(wikiLinkPreviewLeaveTimerRef.current);
    wikiLinkPreviewLeaveTimerRef.current = null;
    setWikiLinkPreview(null);
  }, []);
  useEffect(() => {
    dismissWikiLinkPreview();
    return () => {
      if (wikiLinkPreviewLeaveTimerRef.current !== null) window.clearTimeout(wikiLinkPreviewLeaveTimerRef.current);
    };
  }, [dismissWikiLinkPreview, editing, pageId]);


  const pageSourcesQuery = {
    queryKey: ["page-sources", pageId],
    queryFn: () => getPageSources(pageId),
  };
  const { data: pageSources, isPending: pageSourcesLoading } = useQuery({
    ...pageSourcesQuery,
    enabled: !!pageId,
  });

  // Imported source memories can be read alongside this note. Ordinary
  // memories retain their existing detail navigation and editing behavior.
  const [pdfCitation, setPdfCitation] = useState<{ pageId: string; sourceId: string; citation: PageCitation } | null>(null);
  const historicalSourceRequest = useRef(0);
  useEffect(() => {
    historicalSourceRequest.current++;
    return () => { historicalSourceRequest.current++; };
  }, [pageId]);
  const openSourceMemory = async (sourceId: string, citation?: PageCitation) => {
    if (canvasSwitchPendingRef.current || titleRenamePendingRef.current) return;
    const requestId = ++historicalSourceRequest.current;
    let sources = pageSources;
    // A click may arrive before the source list. Wait for the same request
    // before deciding whether this marker needs the historical file resolver.
    if (citation?.historical && citation.source_kind === "memory" && pageSourcesLoading
      && !page?.detached_memory_ids?.includes(sourceId)) {
      sources = await queryClient.ensureQueryData(pageSourcesQuery).catch(() => undefined);
      if (requestId !== historicalSourceRequest.current || canvasSwitchPendingRef.current || titleRenamePendingRef.current) return;
    }
    const source = sources?.find((row) => row.source.memory_source_id === sourceId);
    const memory = source?.memory;
    const indexedFile = isLinkedFile(memory?.source_agent);
    // A retained citation may still resolve to an ordinary memory in the
    // reader’s library. Only use the historical file resolver for files or
    // unresolved references. Opening a memory does not recheck the claim.
    const linkedMemory = citation?.source_kind === "memory" &&
      (source?.reference || page?.detached_memory_ids?.includes(sourceId));
    if (citation?.historical && ((!memory && !linkedMemory) || indexedFile)) {
      if (!page?.space) { toast.error(t("sourceLifecycle.referenceUnavailable")); return; }
      void resolveSourceReference(page.space, citation.locator).then(reference => {
        if (requestId !== historicalSourceRequest.current) return;
        const file: IndexedFileInfo = { source: reference.source, source_id: reference.source_id, source_agent: reference.source_agent, title: reference.title, chunk_count: 0, last_modified: 0 };
        if (showCanvas) void requestToggleCanvas();
        changeCanvasWorkspaceExpanded(false);
        if (reference.source_agent === "zotero") {
          setPdfCitation({ pageId, sourceId: file.source_id, citation: { ...citation } });
          setSourcePreview(null); setInfoOpen(false); setPdfPreview(file); setPdfPreviewOpen(true);
        } else { setPdfPreviewOpen(false); setSourcePreview(file); }
      }).catch(() => { if (requestId === historicalSourceRequest.current) toast.error(t("sourceLifecycle.referenceUnavailable")); });
      return;
    }
    if (memory && indexedFile) {
      if (showCanvas) void requestToggleCanvas();
      changeCanvasWorkspaceExpanded(false);
      const file: IndexedFileInfo = {
        source: memory.source_agent === "zotero" ? "file" : "memory",
        source_agent: memory.source_agent,
        source_id: memory.source_id,
        title: memory.title,
        chunk_count: memory.chunk_count,
        last_modified: memory.last_modified,
      };
      if (memory.source_agent === "zotero") {
        setPdfCitation(citation ? { pageId, sourceId, citation: { ...citation } } : null);
        setSourcePreview(null);
        setInfoOpen(false);
        setPdfPreview(file);
        setPdfPreviewOpen(true);
      } else {
        setPdfPreviewOpen(false);
        setSourcePreview(file);
      }
    } else {
      onMemoryClick(sourceId);
    }
  };

  const editorReferenceContext = useMemo(() => ({
    citations: page?.citations,
    sourceMemories: new Map((pageSources ?? []).flatMap((source) => source.memory
      ? [[source.source.memory_source_id, source.memory] as const] : [])),
    sourcesLoading: pageSourcesLoading,
    labels: { page: t("references.page"), memory: t("citation.kind.memory"), source: t("references.source"),
      authored: t("citation.kind.authored"), unverified: t("citation.unverified"), unevaluated: t("thisSentence.evidence.unevaluated"), missing: t("references.missingPage") },
    selfTitle: page?.title,
    pageTitles: new Map([...outboundTargetByLabel.values()].flatMap((target) => target.title ? [[target.id, target.title] as const] : [])),
  }), [outboundTargetByLabel, page?.citations, page?.title, pageSources, pageSourcesLoading, t]);
  useEffect(() => {
    // A save can clear or replace the evidence map. Never keep a stale citation open.
    setWikiLinkPreview((current) => current?.target.kind === "citation" ? null : current);
  }, [page?.citations]);

  // Links saved as sources; the editor shows their site's icon.
  const { data: indexedFiles } = useQuery({ queryKey: ["indexedFiles"], queryFn: () => listIndexedFiles() });
  const sourceLinks = useMemo(() => new Map((indexedFiles ?? [])
    .filter((file) => file.source === "webpage")
    .map((file) => {
      // Mail and chat are never read, so they have no words for a card.
      const app = getSourceAppFromUrl(file.source_id);
      return [file.source_id, { title: file.title, previewable: !app || !PRIVATE_APPS.has(app) }] as const;
    })), [indexedFiles]);
  // A saved link's icon opens its source beside the page, as Sources does.
  const savedWebSource = (url: string) => {
    const webpages = (indexedFiles ?? []).filter((row) => row.source === "webpage");
    return webpages.find((row) => row.source_id === url)
      ?? webpages.find((row) => sourceLinkKey(row.source_id) === sourceLinkKey(url));
  };
  const sourceIconActionsRef = useRef<SourceLinkIconActions | null>(null);
  sourceIconActionsRef.current = {
    label: t("sourcePaste.iconTitle"),
    open: (url) => {
      const file = savedWebSource(url);
      if (!file) return;
      if (showCanvas) void requestToggleCanvas();
      changeCanvasWorkspaceExpanded(false);
      setPdfPreviewOpen(false);
      setSourcePreview(file);
    },
    menu: {
      showLink: t("sourcePaste.showLink"),
      showPreview: t("sourcePaste.showPreview"),
      openSource: t("sourcePaste.openSource"),
      more: t("sourcePaste.moreActions"),
      play: t("sourcePaste.playVideo"),
    },
    // A card's words: the saved page's opening, none when only its link was kept.
    excerpt: async (url) => {
      const file = savedWebSource(url);
      if (!file) return null;
      const chunks = await getChunks("webpage", file.source_id);
      const text = [...chunks].sort((a, b) => a.chunk_index - b.chunk_index)[0]?.content ?? "";
      // Footnote marks such as [1] mean nothing on a card.
      const lines = text.split(/\n+/).map((line) => line.replace(/\[\d+\]/g, "").replace(/\s+/g, " ").trim()).filter(Boolean);
      // The first sentence-like paragraph, past menus and language lists.
      const first = lines.find((line) => line.length >= 60 && /[.!?:。！？：]/.test(line) && !HATNOTE.test(line)) ?? lines.join(" ");
      return first && first !== file.source_id ? first.slice(0, 280) : null;
    },
  };
  const [mountSourceIcon] = useState(() => sourceLinkIconMount(() => sourceIconActionsRef.current ?? { label: "", open: () => undefined }));
  const [mountSourceCard] = useState(() => sourceLinkCardMount(() => sourceIconActionsRef.current ?? { label: "", open: () => undefined }));

  // Entities on this page = the page's own anchor entity plus the anchor
  // entities of its source memories. These are enrichment links, not search.
  const pageEntityIds = useMemo(() => {
    const ids = new Set<string>();
    if (page?.entity_id) ids.add(page.entity_id);
    for (const s of pageSources ?? []) {
      if (s.memory?.entity_id) ids.add(s.memory.entity_id);
    }
    return [...ids];
  }, [page?.entity_id, pageSources]);

  const entityQueries = useQueries({
    queries: pageEntityIds.map((id) => ({
      queryKey: ["entityDetail", id],
      queryFn: () => getEntityDetail(id),
      staleTime: 60_000,
      retry: false,
    })),
  });
  const pageEntities = entityQueries
    .map((q) => q.data?.entity)
    .filter((e): e is Entity => !!e);

  // Canvas nodes arrive with label: null for memory/entity/page refs — the
  // daemon stores the reference, the client renders the backing object. Every
  // name below comes from a query this component already runs; the canvas
  // must not fetch anything of its own.
  const entitySignature = pageEntities
    .map((e) => `${e.id}\u0000${e.name}`)
    .join("|");
  const labelOverrides = useMemo(() => {
    const overrides = new Map<string, string>();
    if (page?.title) overrides.set(`page:${pageId}`, page.title);
    for (const cs of pageSources ?? []) {
      const memory = cs.memory;
      if (!memory) continue;
      const text = (memory.title || memory.summary || memory.content || "").trim();
      if (!text) continue;
      overrides.set(
        `memory:${memory.source_id}`,
        text.length > 64 ? `${text.slice(0, 64).trimEnd()}\u2026` : text,
      );
    }
    for (const entity of pageEntities) {
      overrides.set(`entity:${entity.id}`, entity.name);
    }
    return overrides;
    // pageEntities is rebuilt every render by useQueries; entitySignature is
    // the stable stand-in that actually tracks its content.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pageId, page?.title, pageSources, entitySignature]);

  // The editor folds the same layers the reading view cuts (UX-VIEW-2/3).
  const [pageLength, choosePageLength] = usePageLength();
  // A proposal inside a folded part is counted on that fold's line, so it
  // is never out of sight (UX-WHO-2).
  const foldedProposals = useMemo(
    () => proposalsInFolds(page?.content ?? "", pendingProposals, pageLength),
    [page?.content, pendingProposals, pageLength],
  );
  const editorPageLayers = useMemo<PageLayersSettings>(() => {
    const waiting = (label: string, count: number) => count > 0
      ? `${label} · ${t("sentenceProposals.waiting", { count })}`
      : label;
    return {
      length: pageLength,
      labels: {
        aiDetails: waiting(t("pageLayers.aiDetails"), foldedProposals.ai),
        showFull: waiting(t("pageLayers.showFull"), foldedProposals.short),
      },
      onShowFull: () => choosePageLength("full"),
    };
  }, [pageLength, choosePageLength, t, foldedProposals.ai, foldedProposals.short]);
  const pageHasTwoLengths = pageLayerOffsets(page?.content ?? "").sectionStart !== null;

  /** Words an earlier window left, waiting for the editor to be ready. */
  const resumeWordsRef = useRef(false);
  // Before the opening step below, which now runs in the same layout pass.
  useLayoutEffect(() => {
    renameAttemptRef.current += 1;
    titleRenamePendingRef.current = false;
    setTitleRenamePending(false);
    renameComposingRef.current = false;
    setRenaming(false);
    setRenameExpectedVersion(null);
    setRenameError(false);
    setRenameRefused(null);
    titleLineRefusedRef.current = false;
    storedActionRef.current = null;
    setStoredActionPending(false);
    autosaveRef.current?.reset(null);
    editorPageRef.current = null;
    autoEditIntentRef.current = null;
    confirmIntentRef.current = null;
    setRedistillNotice(null);
    setReviewNotice(null);
    setActionErrorMessage(null);
    // Pending transitions reset; each note retains its own inspector session.
    setCanvasSwitchPending(false);
    canvasSwitchPendingRef.current = false;
    canvasReturnToEditorRef.current = false;
    canvasSwitchAttemptRef.current += 1;
    setEditing(false);
    setEditGate({ kind: "closed" });
    setEditBaseline(null);
    setEditHasMatchingTitle(false);
    titleLineRef.current = false;
    setSourceProfile(null);
    setEditValidation(null);
    setEditorFallbackSessionId(null);
    setEditorSessionToken(null);
    activeEditorSessionRef.current = null;
    beginEditAttemptRef.current += 1;
    editorSessionEpochRef.current += 1;
    editDocumentRef.current = "";
    editDirtyRef.current = false;
    editPageTitleRef.current = "";
    saveStateRef.current = { phase: "idle" };
    setSaveState({ phase: "idle" });
  }, [pageId]);

  const updateSaveState = useCallback((next: PageSaveCoordinatorState) => {
    saveStateRef.current = next;
    setSaveState(next);
    if (next.phase === "retryable" || next.phase === "failed" || next.phase === "upgrade_required") {
      setSaveProblem(next);
    } else if (next.phase !== "pending") {
      setSaveProblem(null);
    }
  }, []);

  useEffect(() => {
    onSavePendingChange?.(saveState.phase === "pending");
  }, [onSavePendingChange, saveState.phase]);

  useEffect(
    () => () => {
      if (saveStateRef.current.phase !== "pending") {
        onSavePendingChange?.(false);
      }
    },
    [onSavePendingChange],
  );

  useEffect(() => {
    onEditDirtyChange?.(editDirtyRef.current);
    return () => onEditDirtyChange?.(false);
  }, [onEditDirtyChange]);

  const updateEditDirty = useCallback(
    (dirty: boolean) => {
      if (editDirtyRef.current === dirty) return;
      editDirtyRef.current = dirty;
      setEditDirty(dirty);
      onEditDirtyChange?.(dirty);
    },
    [onEditDirtyChange],
  );

  const mergeIntoEditorRef = useRef<(startedFrom: string, newer: Page) => string | null>(() => null);
  if (!autosaveRef.current) {
    autosaveRef.current = new PageAutosave({
      write: async (input) => {
        // Only a page known to be archived is refused here. A cache miss is
        // unknown, not a conflict: the daemon answers for it.
        const canonical = queryClient.getQueryData<Page | null>(["page", input.id]);
        if (canonical && canonical.id === input.id && canonical.status !== "active") {
          return { outcome: "conflict", message: "The page is not active." };
        }
        // The confirm intent belongs to the note it was chosen on.
        const intent = confirmIntentRef.current?.pageId === input.id ? confirmIntentRef.current : null;
        const outcome = await updatePage({
          ...input,
          ...(intent && intent.basis.to_version != null
            ? { confirmBasis: { basis_page_id: intent.basis.page_id, version: intent.basis.to_version } }
            : {}),
        });
        if (outcome.outcome === "saved" && intent && outcome.basisConfirm) {
          basisSaveOutcomeRef.current(outcome.basisConfirm);
        }
        const codeIntent = codeConfirmIntentRef.current;
        if (outcome.outcome === "saved" && codeIntent?.pageId === input.id) {
          codeSaveConfirmRef.current(codeIntent);
        }
        return outcome;
      },
      read: (id) => getPage(id, "explicit"),
      operationId: createPageOperationId,
      onChange: () => {},
      onMissing: (id) => { queryClient.setQueryData(["page", id], null); },
      merge: (startedFrom, newer) => mergeIntoEditorRef.current(startedFrom, newer),
      onCanonical: (canonical) => {
        queryClient.setQueryData(["page", canonical.id], canonical);
        void queryClient.invalidateQueries({ queryKey: ["pages"] });
        void queryClient.invalidateQueries({ queryKey: ["knowledge-graph"] });
        void queryClient.invalidateQueries({ queryKey: ["page-links", canonical.id] });
        void queryClient.invalidateQueries({ queryKey: ["page-revisions", canonical.id] });
      },
    });
  }
  const autosave = autosaveRef.current;
  useLayoutEffect(() => {
    autosave.setObserver((snapshot) => {
      updateSaveState(snapshot.state);
      setEditBaseline(snapshot.baseline);
      updateEditDirty(snapshot.dirty);
      setEditValidation(snapshot.validation ? t("pageDetail.editor.empty") : null);
      if (snapshot.state.phase === "conflict") {
        setConflictLatest(snapshot.latest
          ? { kind: "loaded", operationId: snapshot.state.pending.operationId, page: snapshot.latest }
          : { kind: "error", operationId: snapshot.state.pending.operationId });
      }
    });
  }, [autosave, t, updateEditDirty, updateSaveState]);
  useEffect(() => () => autosave.dispose(), [autosave]);

  const flushEditor = useCallback(() => storedActionRef.current
    ? Promise.resolve(false)
    : autosave.flush(), [autosave]);
  const [proposalBusyId, setProposalBusyId] = useState<string | null>(null);
  const decideProposal = useCallback(async (proposalId: string, accept: boolean) => {
    const originPageId = pageId;
    setProposalBusyId(proposalId);
    setActionErrorMessage(null);
    try {
      // Accepting writes the page; anything typed here must land first so
      // the accepted sentence never races the autosave.
      if (accept && !await flushEditor()) return;
      if (accept) await acceptSentenceProposal(originPageId, proposalId);
      else await rejectSentenceProposal(originPageId, proposalId);
      if (accept) {
        await queryClient.invalidateQueries({ queryKey: ["page", originPageId] });
        queryClient.invalidateQueries({ queryKey: ["page-revisions", originPageId] });
        queryClient.invalidateQueries({ queryKey: ["pages"] });
      }
    } catch {
      if (activePageIdRef.current === originPageId) {
        setActionErrorMessage(t(accept ? "sentenceProposals.acceptFailed" : "sentenceProposals.rejectFailed"));
      }
    } finally {
      await queryClient.invalidateQueries({ queryKey: ["page-sentences", originPageId] });
      setProposalBusyId(null);
    }
  }, [flushEditor, pageId, queryClient, t]);
  // The sentences the AI's newest write changed, marked only after the person
  // asks from Info (UX-WHO-2, Qi-Xuan's 2026-11-01 choice).
  const [aiChangesShownFor, setAiChangesShownFor] = useState<string | null>(null);
  const lastAiUpdate = pageSentences?.page_id === pageId ? pageSentences.last_ai_update ?? null : null;
  const aiChangesShown = aiChangesShownFor === pageId && !!lastAiUpdate;
  const removedByAi = useMemo(
    () => (lastAiUpdate?.changes ?? []).flatMap((change) =>
      change.kind === "removed" && change.before ? [change.before] : []),
    [lastAiUpdate],
  );
  const editorAiChangeMarks = useMemo<AiChangeMarkSettings | null>(() => {
    if (!aiChangesShown || !lastAiUpdate || !pageSentences) return null;
    const textByHash = new Map(pageSentences.sentences.map((sentence) => [sentence.hash, sentence.text]));
    const marks = (lastAiUpdate.changes ?? []).flatMap((change) => {
      const text = change.hash ? textByHash.get(change.hash) : undefined;
      return text ? [{ text, before: change.kind === "changed" ? change.before : null }] : [];
    });
    return { marks, beforeLabel: t("aiUpdate.before") };
  }, [aiChangesShown, lastAiUpdate, pageSentences, t]);

  // Keep authorship and cursor identity for Info's "this sentence" (UX-WHO-1/3/4).
  const [cursorSentenceHash, setCursorSentenceHash] = useState<string | null>(null);
  const currentSentences = pageSentences?.page_id === pageId ? pageSentences.sentences : null;
  const cursorSentence = useMemo(
    () => currentSentences?.find((sentence) => sentence.hash === cursorSentenceHash) ?? null,
    [currentSentences, cursorSentenceHash],
  );
  // Who wrote the sentence each citation backs, for the citation's card.
  const writerByOccurrence = useMemo(() => {
    const writers = new Map<number, string>();
    for (const sentence of currentSentences ?? []) {
      if (sentence.author === "original") continue;
      const label = sentenceWriterLabel(t, sentence, sharedWriter(sentence.shared_by, shares.data, t));
      for (const citation of sentence.citations ?? []) writers.set(citation.occurrence, label);
    }
    return writers;
  }, [currentSentences, shares.data, t]);
  const editorSentenceAuthorship = useMemo<SentenceAuthorshipSettings | null>(() => {
    if (!currentSentences) return null;
    return {
      sentences: currentSentences.map((sentence) => ({
        hash: sentence.hash,
        text: sentence.text,
        said: sentence.author === "original" ? null : isYours(sentence) ? "you" : sentence.author === "ai" ? "ai" : null,
        weak: sentence.weak ?? [],
      })),
      onCursorSentence: setCursorSentenceHash,
    };
  }, [currentSentences]);

  const editorSentenceProposals = useMemo<SentenceProposalSettings>(() => ({
    proposals: pendingProposals,
    labels: {
      suggests: t("sentenceProposals.suggests"),
      suggestsRemoving: t("sentenceProposals.suggestsRemoving"),
      accept: t("sentenceProposals.accept"),
      reject: t("sentenceProposals.reject"),
    },
    busyId: proposalBusyId,
    onAccept: (id) => void decideProposal(id, true),
    onReject: (id) => void decideProposal(id, false),
  }), [pendingProposals, proposalBusyId, decideProposal, t]);
  // Fix now (UX: select, say what is wrong, the person's AI tool rewrites
  // that stretch). Kept outside the editor and this view: the editor is
  // rebuilt for the fixed version, and leaving for another section unmounts
  // the page, yet the struck-through old text and Undo must stay.
  const fixNowLive = useFixNowEntry(pageId ?? null);
  const setFixNowFor = setFixNowEntry;
  // The tool the box names before the person presses Fix, and the only one
  // the daemon may ask. Not known: neutral words, and Claude Code alone.
  const fixTool = useQuery({ queryKey: ["fix-tool"], queryFn: getFixTool, enabled: Boolean(pageId), staleTime: 60_000 });
  const refetchFixTool = fixTool.refetch;
  const fixToolHeldBack = fixTool.data === "held-back";
  const fixToolNone = fixTool.data === "none" || fixToolHeldBack;
  const fixToolShown = fixTool.data === "codex" || fixTool.data === "claude-code" ? fixTool.data : null;
  const fixToolWords = useCallback((tool: FixTool | null | undefined) => {
    const name = tool === "codex" ? "Codex" : tool === "claude-code" ? "Claude Code" : null;
    return name
      ? { tool: name, toolMid: name }
      : { tool: t("pageDetail.fixNow.someTool"), toolMid: t("pageDetail.fixNow.someToolMid") };
  }, [t]);
  const fixWords = useMemo(() => fixToolWords(fixToolShown), [fixToolShown, fixToolWords]);
  const fixNowMessage = useCallback((error: FixPageRangeError) => {
    // Named for the tool that was asked; a daemon that doesn't say leaves
    // the one the box named.
    const tool = error.tool === undefined ? fixToolShown : error.tool;
    const key = error.code === "fix_tool_missing" && error.tool !== undefined
      ? fixNowMissingKey(error.tool)
      // A Codex tried but silent: signed out, or not answering.
      : error.code === "fix_tool_signed_out" && tool === "codex" ? "fix_tool_signed_out_codex"
      : fixNowErrorKey(error.code);
    return t(`pageDetail.fixNow.errors.${key}`, fixToolWords(tool));
  }, [fixToolShown, fixToolWords, t]);
  const refreshFixedPage = useCallback(async (id: string) => {
    await queryClient.invalidateQueries({ queryKey: ["page", id] });
    queryClient.invalidateQueries({ queryKey: ["page-revisions", id] });
    queryClient.invalidateQueries({ queryKey: ["pages"] });
  }, [queryClient]);
  // The selection is of other words now, or it is not known what the page
  // holds: the box and the strip go, nothing is found again, and what the
  // person wrote waits for the next selection.
  // An editor started again for newer text begins where this one left off,
  // not at the selection the parent passed down when it last drew.
  const lastSelectionRef = useRef<{ pageId: string; selection: MarkdownEditorSelection } | null>(null);
  const dropFixNow = useCallback((id: string, notice: FixNowNotice, draft: string, at: number) => {
    setFixNowFor(id, { phase: "idle", pinned: null, error: null, draft, done: null, notice });
    // The page is drawn again with the remembered selection, which would
    // cover other words now: keep only a caret.
    if (activePageIdRef.current === id) {
      lastSelectionRef.current = { pageId: id, selection: { anchor: at, head: at } };
      onSelectionChange?.({ anchor: at, head: at });
    }
  }, [onSelectionChange, setFixNowFor]);
  // Said once the page is shown, so a fix that ended while the person was
  // elsewhere still says how.
  const fixNowNotice = fixNowLive?.notice ?? null;
  useEffect(() => {
    if (!pageId || !fixNowNotice) return;
    toast(typeof fixNowNotice === "object" ? fixNowNotice.reason
      : t(`pageDetail.fixNow.errors.${fixNowNotice === "changed" ? "fix_page_changed" : fixNowNotice}`));
    setFixNowFor(pageId, (entry) => entry && entry.notice ? (entry.draft ? { ...entry, notice: null } : null) : entry);
  }, [fixNowNotice, pageId, setFixNowFor, t]);
  // The page is right already; where the sentence came from follows.
  const fixSource = useCallback((id: string, input: Parameters<typeof fixPageSource>[1]) => {
    const done = fixNowEntry(id)?.done;
    const answer = fixPageSource(id, input).catch(() => null);
    const run: FixSourceRun = { version: input.version, answer };
    setFixNowFor(id, (entry) => (entry?.done ? { ...entry, source: run } : entry));
    void answer.then((report) => {
      if (undoneSources.has(answer)) return;
      const entry = fixNowEntry(id);
      const shown = queryClient.getQueryData<{ version?: number }>(["page", id])?.version;
      if (entry?.done && entry.source?.answer === answer && (shown ?? entry.done.version) === entry.done.version) {
        const version = report?.page_version ?? entry.done.version;
        setFixNowFor(id, {
          ...entry,
          source: { ...run, report },
          done: version === entry.done.version ? entry.done : { ...entry.done, version },
        });
        if (version !== entry.done.version) void refreshFixedPage(id);
        return;
      }
      // The strip is gone (closed, or typed past): said once, with its own Undo.
      const lines = fixSourceLines(report, t, i18n.language);
      if (lines.length) {
        toast(lines.join(" "), report?.corrected.length
          ? { action: { label: t("pageDetail.fixNow.undo"), onClick: () => void (async () => {
            if (!done) return;
            if (activePageIdRef.current === id && !await flushEditor()) return void toast.error(t("pageDetail.fixNow.errors.save", fixWords));
            const current = await getPage(id).catch(() => null);
            const version = report?.page_version ?? done.version;
            if (!current || current.version !== version) return void toast.error(t("pageDetail.fixNow.errors.undoChanged"));
            const outcome = await updatePage({ id, content: done.content, expectedVersion: version, callerId: "wenlan-app", operationId: createPageOperationId(), restoredFrom: done.fromVersion }).catch(() => null);
            if (!outcome || outcome.outcome !== "saved") return void toast.error(t(outcome?.outcome === "conflict" && outcome.sourcesPutBack ? "pageHistory.putBackFailed" : "pageDetail.fixNow.errors.undoChanged"));
            undoneSources.add(answer);
            if (outcome.sourcesPutBack) { const problem = fixSourceUndoProblem(outcome.sourcesPutBack, t, i18n.language); if (problem) toast.error(problem); }
            await refreshFixedPage(id);
          })() } }
          : undefined);
      }
    });
  }, [fixWords, flushEditor, i18n.language, queryClient, refreshFixedPage, setFixNowFor, t]);
  const runFixNow = useCallback(async (from: number, to: number, note: string) => {
    const originPageId = pageId;
    if (!originPageId) return;
    // The text the person selected in: the fix is of this, or of nothing.
    const shown = editDocumentRef.current;
    const prior = fixNowEntry(originPageId)?.pinned;
    if (prior && prior.text !== shown) return dropFixNow(originPageId, "changed", note, from);
    const pinned = { from, to, text: shown };
    setFixNowFor(originPageId, { phase: "working", pinned, error: null, draft: note, done: null });
    const fail = (message: string) => {
      setFixNowFor(originPageId, { phase: "idle", pinned, error: message, draft: note, done: null });
    };
    try {
      if (!await flushEditor()) return fail(t("pageDetail.fixNow.errors.save", fixWords));
      // Left before anything was sent: nothing was asked, so nothing waits.
      if (activePageIdRef.current !== originPageId) return setFixNowFor(originPageId, null);
      const latest = await refetchPage();
      const current = latest.data;
      if (activePageIdRef.current !== originPageId || !current || current.id !== originPageId) {
        return setFixNowFor(originPageId, null);
      }
      // A change from elsewhere landed: the selection is of other words now.
      if (prepareMarkdownSource(current.content).editorDocument !== shown) {
        return dropFixNow(originPageId, "changed", note, from);
      }
      const range = storedRangeForEditorRange(current.content, from, to);
      if (!range || range.text.trim() === "") return fail(t("pageDetail.fixNow.errors.other"));
      const result = await fixPageRange(originPageId, { tool: fixToolShown, expectedVersion: current.version, ...range, note });
      // Where the keys are now: the page drawn again for the fix loses them.
      const takeKeys = fixNowKeysFree(document);
      const inText = Boolean(document.activeElement?.closest(".cm-content"));
      const before = shown.slice(from, to);
      const after = prepareMarkdownSource(result.replacement).editorDocument;
      // Still working until the fixed version is the one on screen.
      await refreshFixedPage(originPageId);
      // The editor drawn for the fixed text starts with a caret after it.
      if (activePageIdRef.current === originPageId) {
        const at = from + after.length;
        lastSelectionRef.current = { pageId: originPageId, selection: { anchor: at, head: at } };
        onSelectionChange?.({ anchor: at, head: at });
      }
      setFixNowFor(originPageId, {
        phase: "idle", pinned: null, error: null, draft: "",
        done: { from, to: from + after.length, before, takeKeys, inText, content: current.content, fromVersion: current.version, version: result.version },
      });
      if (current.source_memory_ids.length || current.basis?.length) {
        fixSource(originPageId, { tool: fixToolShown, version: result.version, start: range.start, was: range.text, now: result.replacement, note });
      }
    } catch (error) {
      // Another tool would answer now: the box names it before the next try.
      if (error instanceof FixPageRangeError && error.code === "fix_tool_changed") void queryClient.invalidateQueries({ queryKey: ["fix-tool"] });
      if (error instanceof FixPageRangeError && error.code !== "fix_page_changed") return fail(fixNowMessage(error));
      // The page moved on, or the answer never came back so it is not known
      // whether the fix was saved.
      dropFixNow(originPageId, error instanceof FixPageRangeError ? "changed" : "lost", note, from);
      void refreshFixedPage(originPageId);
    }
  }, [dropFixNow, fixNowMessage, fixSource, fixToolShown, fixWords, flushEditor, onSelectionChange, pageId, queryClient, refetchPage, refreshFixedPage, setFixNowFor, t]);
  const undoFixNow = useCallback(async () => {
    const id = pageId;
    // Read now, not when the strip was drawn: its source may have answered since.
    const state = id ? fixNowEntry(id) : null;
    if (!id || !state?.done) return;
    const { done } = state;
    setFixNowFor(id, { ...state, phase: "undoing", error: null });
    // Typing after the fix lands first, and is never written over.
    if (!await flushEditor()) {
      return setFixNowFor(id, { ...state, phase: "idle", error: t("pageDetail.fixNow.errors.save", fixWords) });
    }
    const latest = await refetchPage().catch(() => null);
    if (activePageIdRef.current !== id) return setFixNowFor(id, null);
    if (latest?.data?.id === id && latest.data.version !== done.version) return dropFixNow(id, "undoChanged", "", done.from);
    let outcome: Awaited<ReturnType<typeof updatePage>>;
    try {
      outcome = await updatePage({
        id, content: done.content, expectedVersion: done.version,
        callerId: "wenlan-app", operationId: createPageOperationId(), restoredFrom: done.fromVersion,
      });
    } catch {
      dropFixNow(id, "lost", "", done.from);
      return void refreshFixedPage(id);
    }
    if (outcome.outcome !== "saved") {
      dropFixNow(id, outcome.outcome === "failure" ? { reason: outcome.message } : outcome.outcome === "conflict" && outcome.sourcesPutBack ? { reason: t("pageHistory.putBackFailed") } : "undoChanged", "", done.from);
      return void refreshFixedPage(id);
    }
    if (state.source) undoneSources.add(state.source.answer);
    if (outcome.sourcesPutBack) {
      const problem = fixSourceUndoProblem(outcome.sourcesPutBack, t, i18n.language);
      if (problem) toast.error(problem);
    }
    // The editor drawn for the old text starts with a caret after it.
    const at = done.from + done.before.length;
    lastSelectionRef.current = { pageId: id, selection: { anchor: at, head: at } };
    onSelectionChange?.({ anchor: at, head: at });
    await queryClient.invalidateQueries({ queryKey: ["page", id] });
    queryClient.invalidateQueries({ queryKey: ["page-revisions", id] });
    setFixNowFor(id, null);
    // Undo had the keys: the text takes them back, also in an editor drawn anew.
    // Only from the page itself or the strip, never from another field.
    const free = () => fixNowKeysFree(document);
    if (activePageIdRef.current === id && free()) requestAnimationFrame(() => { if (free()) editorRef.current?.focus(); });
  }, [dropFixNow, fixWords, flushEditor, onSelectionChange, pageId, queryClient, refetchPage, refreshFixedPage, setFixNowFor, t, i18n.language]);
  // A later save moves the page on; the old text and Undo no longer apply.
  const fixNowDone = fixNowLive?.done && page?.version === fixNowLive.done.version ? fixNowLive.done : null;
  // Pages Fix now does not change yet say so at once, as a locked one does.
  const fixNowShared = Boolean(page && (teamAccess.member || pageShare(shares.data, page.id) || (page.space && spaceShare(shares.data, page.space))));
  const editorFixNow = useMemo<FixNowSettings>(() => ({
    labels: {
      note: t("pageDetail.fixNow.note"),
      to: t("pageDetail.fixNow.to", fixWords),
      fix: t("pageDetail.fixNow.fix"),
      working: t("pageDetail.fixNow.working"),
      undo: t("pageDetail.fixNow.undo"),
      fixed: t("pageDetail.fixNow.fixed"),
      waiting: t("pageDetail.fixNow.waiting", fixWords),
      close: t("pageDetail.fixNow.close"),
      tooLong: t("pageDetail.fixNow.errors.fix_selection_invalid"),
    },
    phase: fixNowLive?.phase ?? "idle",
    pinned: fixNowDone ? null : fixNowLive?.pinned ?? null,
    error: fixNowLive?.error ?? null,
    unavailable: page?.review_required
      ? t("pageDetail.fixNow.errors.fix_page_locked")
      : fixNowShared ? t("pageDetail.fixNow.errors.fix_shared_page")
      : fixToolHeldBack ? t("pageDetail.fixNow.errors.fix_tool_missing_codex")
      : fixToolNone ? t("pageDetail.fixNow.errors.fix_tool_missing_none") : null,
    draft: fixNowDone ? "" : fixNowLive?.draft ?? "",
    done: fixNowDone,
    source: fixNowDone && fixNowLive?.source ? fixSourceLines(fixNowLive.source.report, t, i18n.language) : undefined,
    onFix: (from, to, note) => void runFixNow(from, to, note),
    onUndo: () => void undoFixNow(),
    // No tool last time: one may have been installed or signed in since.
    onOpen: fixToolNone ? () => void refetchFixTool() : undefined,
    // Escape, or the strip's close: a refused fix's message or the "Fixed"
    // strip goes with it.
    onClose: () => { if (pageId) setFixNowFor(pageId, (entry) => (entry && entry.phase !== "idle" ? entry : null)); },
  }), [fixNowDone, fixNowLive, fixNowShared, fixToolHeldBack, fixToolNone, fixWords, i18n.language, refetchFixTool, page?.review_required, pageId, runFixNow, setFixNowFor, t, undoFixNow]);
  useEffect(() => {
    onRegisterFlush?.(flushEditor);
    return () => onRegisterFlush?.(null);
  }, [flushEditor, onRegisterFlush, pageId]);
  useSaveBeforeLeaving(useCallback(() => autosave.snapshot().dirty, [autosave]), flushEditor);
  // The window is really going now: what no save is known to have kept is
  // left for the next one, and taken back if the browser brings this one back.
  useEffect(() => {
    let left: string | null = null;
    const onGone = () => {
      const words = autosave.unsaved();
      left = words && leaveUnsavedWords(words);
    };
    const onBack = () => {
      if (left) forgetUnsavedWords(left);
      left = null;
    };
    window.addEventListener("pagehide", onGone);
    window.addEventListener("pageshow", onBack);
    return () => {
      window.removeEventListener("pagehide", onGone);
      window.removeEventListener("pageshow", onBack);
    };
  }, [autosave]);

  const fetchConflictLatest = useCallback(
    async (operationId: string): Promise<Page | null> => {
      setConflictLatest((currentLatest) =>
        currentLatest.kind === "loaded" &&
        currentLatest.operationId === operationId
          ? currentLatest
          : { kind: "loading", operationId },
      );
      try {
        const latest = await autosave.readConflictLatest(operationId);
        const current = saveStateRef.current;
        if (
          current.phase !== "conflict" ||
          current.pending.operationId !== operationId
        ) {
          return null;
        }
        // Feed both recovery reads and any newer cache observation into the
        // autosaver, so typing cannot restore an older/null conflict preview.
        autosave.observeConflictLatest(latest, operationId);
        const cached = queryClient.getQueryData<Page | null>(["page", pageId]);
        const baseline = autosave.snapshot().baseline;
        if (cached && baseline && (
          cached.version > baseline.version || cached.content !== baseline.content
        )) autosave.observeConflictLatest(cached, operationId);
        const newest = autosave.snapshot().latest;
        if (!newest) {
          setConflictLatest({ kind: "error", operationId });
          return null;
        }
        queryClient.setQueryData<Page | null>(["page", pageId], (currentPage) =>
          currentPage?.id === pageId && currentPage.version >= newest.version
            ? currentPage
            : newest,
        );
        return newest;
      } catch {
        const current = saveStateRef.current;
        if (
          current.phase === "conflict" &&
          current.pending.operationId === operationId
        ) {
          setConflictLatest((currentLatest) =>
            currentLatest.kind === "loaded" &&
            currentLatest.operationId === operationId
              ? currentLatest
              : { kind: "error", operationId },
          );
        }
        return null;
      }
    },
    [autosave, pageId, queryClient],
  );

  // Archive is not a delete: the page keeps its tab, its place in Recently
  // used and its back history. It turns read only and can be restored here.
  const archiveMutation = useMutation({
    mutationFn: (page: Page) => archiveWikiPage(queryClient, page),
    onSuccess: (_result, { id }) => {
      if (activePageIdRef.current !== id) return;
      setActionErrorMessage(null);
      closeEditor();
    },
    onError: (error, { id }) => {
      if (activePageIdRef.current !== id) return;
      const guard = parseEntityGuardError(error);
      if (guard) setActionErrorMessage(guard.message, guard.entityId);
      else setActionErrorMessage(t("pageDetail.archiveError"));
    },
  });

  const deleteMutation = useMutation({
    mutationFn: (id: string) => deletePage(id),
    onSuccess: (_result, id) => {
      unpinPage(id);
      // The detail remains mounted until navigation completes. Mark its caches
      // stale without immediately requesting a page that was just deleted.
      queryClient.invalidateQueries({ queryKey: ["page", id], refetchType: "none" });
      queryClient.invalidateQueries({ queryKey: ["pages"] });
      queryClient.invalidateQueries({ queryKey: ["knowledge-graph"] });
      queryClient.invalidateQueries({ queryKey: ["page-links", id], refetchType: "none" });
      queryClient.invalidateQueries({ queryKey: ["page-revisions", id], refetchType: "none" });
      queryClient.invalidateQueries({ queryKey: ["page-sources", id], refetchType: "none" });
      onDeleted?.(id);
      if (activePageIdRef.current !== id) return;
      setActionErrorMessage(null);
      // Release the action gate before Main requests its navigation flush.
      closeEditor();
      storedActionRef.current = null;
      setStoredActionPending(false);
      void requestBack();
    },
    onError: (error, id) => {
      if (activePageIdRef.current !== id) return;
      const guard = parseEntityGuardError(error);
      if (guard) setActionErrorMessage(guard.message, guard.entityId);
      else setActionErrorMessage(t("pageDetail.deleteError"));
    },
  });

  const renameMutation = useMutation({
    mutationFn: (input: { id: string; title: string; previousTitle: string; expectedVersion: number }) =>
      renamePage(input.id, input.title, input.expectedVersion),
    onSuccess: (renamed, input) => {
      if (renamed.id !== input.id) return;
      pageRenamed(t, queryClient, renamed, input.previousTitle);
      if (activePageIdRef.current !== input.id) return;
      renameAttemptRef.current += 1;
      setRenaming(false);
      setRenameExpectedVersion(null);
      setRenameError(false);
      setRenameRefused(null);
      titleLineRefusedRef.current = false;
      setActionErrorMessage(null);
    },
    onError: (error, input) => {
      if (activePageIdRef.current !== input.id) return;
      const refused = pageRenameRefusal(error);
      // Renamed from the page's first line: there is no form to answer in.
      if (!renaming) {
        titleLineRefusedRef.current = true;
        setActionErrorMessage(t(refused ?? "pageDetail.renameError"));
        return;
      }
      setRenameRefused(refused);
      setRenameError(!refused);
    },
  });

  const redistillMutation = useMutation({
    mutationFn: (id: string) => redistillPage(id),
    onSuccess: (result, id) => {
      queryClient.invalidateQueries({ queryKey: ["page", id] });
      queryClient.invalidateQueries({ queryKey: ["pages"] });
      queryClient.invalidateQueries({ queryKey: ["knowledge-graph"] });
      queryClient.invalidateQueries({ queryKey: ["page-links", id] });
      queryClient.invalidateQueries({ queryKey: ["page-revisions", id] });
      queryClient.invalidateQueries({ queryKey: ["page-sources", id] });
      if (activePageIdRef.current !== id) return;
      if (result.status === "skipped") {
        setRedistillNotice({
          kind: "warning",
          message: result.hint || "Page re-distill skipped.",
        });
        return;
      }
      if (result.gated) {
        // The rebuild was staged as a preview card rather than applied: say so
        // and open it, because nothing changes until the person confirms.
        void queryClient.invalidateQueries({ queryKey: ["pending-revisions"] });
        setRedistillNotice({ kind: "success", message: t("noteBasis.previewReady") });
        openReviewAfterActionRef.current = { pageId: id, itemId: `revision:${id}` };
        return;
      }
      if (!result.updated && result.suggested) {
        // The sentences it disagrees with are the person's own: they decide.
        setRedistillNotice({ kind: "success", message: t("sentenceProposals.waiting", { count: result.suggested }) });
        return;
      }
      if (!result.updated && result.reason) {
        // The daemon ran the rebuild and discarded it (citation gate);
        // saying "already up to date" here would hide the failure.
        setRedistillNotice({
          kind: "warning",
          message: waitsForAiTool(result.reason) || result.reason === "source_removed"
            ? t(waitingMessage(result.reason) === "waitsForAiTool" ? "noteReview.waitsForAiTool" : "noteReview.notChanged")
            : t("pageDetail.redistillBlocked", { reason: result.reason }),
        });
        return;
      }
      setRedistillNotice({
        kind: "success",
        message: result.updated ? t("pageDetail.redistilled") : t("pageDetail.redistillUpToDate"),
      });
    },
    onError: (error, id) => {
      // Part of it may have landed before the request failed.
      void queryClient.invalidateQueries({ queryKey: ["page", id] });
      if (activePageIdRef.current !== id) return;
      setRedistillNotice({
        kind: "error",
        message: t("pageDetail.redistillFailed", {
          message: error instanceof Error ? error.message : String(error),
        }),
      });
    },
  });

  const reviewMutation = useMutation({
    // The content goes with the request because the mark is bound to the exact
    // text that was on screen, not to the page as a moving target. The backend
    // hashes what it is handed here; if the daemon's copy has since changed,
    // the answer is `stale` and the reader is asked to look again.
    mutationFn: ({ id, content }: { id: string; content: string }) => reviewPage(id, content),
    onSuccess: (outcome: PageReviewOutcome, { id }) => {
      if (outcome.kind === "applied") {
        queryClient.invalidateQueries({ queryKey: ["page", id] });
        // The wiki list renders the trust badges, so it is stale now too.
        queryClient.invalidateQueries({ queryKey: ["pages"] });
        queryClient.invalidateQueries({ queryKey: ["knowledge-graph"] });
      }
      if (activePageIdRef.current !== id) return;
      setReviewNotice(pageReviewNotice(outcome, t));
    },
    onError: (_error, { id }) => {
      if (activePageIdRef.current !== id) return;
      setReviewNotice({
        kind: "error",
        message: t("pageDetail.reviewFailed"),
        offerReload: false,
      });
    },
  });

  const reviewRequiredMutation = useMutation({
    mutationFn: ({ id, required }: { id: string; required: boolean }) => setPageReviewRequired(id, required),
    onSuccess: (receipt, { id }) => {
      // The receipt is the daemon's answer; write it into the cached page so
      // the menu and notice flip at once, then let the refetch confirm it.
      queryClient.setQueryData<Page | null>(["page", id], (current) => {
        if (!current) return current;
        const { review_required: _previous, ...rest } = current;
        return receipt.review_required ? { ...rest, review_required: true } : rest;
      });
      queryClient.invalidateQueries({ queryKey: ["page", id] });
      queryClient.invalidateQueries({ queryKey: ["pages"] });
    },
    onError: (error, { id }) => {
      if (activePageIdRef.current !== id) return;
      const notTheirs = String(error).includes("page_unlock_needs_the_person");
      setActionErrorMessage(t(notTheirs ? "pageDetail.unlockNeedsPerson" : "pageDetail.aiSaveFailed"));
    },
  });


  const clearConfirmIntent = () => {
    confirmIntentRef.current = null;
    codeConfirmIntentRef.current = null;
  };
  codeSaveConfirmRef.current = (intent) => {
    // Once the edit is saved the person has accounted for the code: confirm it.
    codeConfirmIntentRef.current = null;
    void codeBasisActions.confirm(intent.pageId, intent.row);
  };
  basisSaveOutcomeRef.current = (outcome) => {
    const intent = confirmIntentRef.current;
    if (!intent || outcome === "not_saved") return;
    clearConfirmIntent();
    if (outcome === "confirmed") basisActions.refresh(intent.pageId);
    else basisActions.noteChangedAgain(intent.pageId, intent.basis.page_id);
  };

  const closeEditor = () => {
    clearConfirmIntent();
    canvasSwitchAttemptRef.current += 1;
    canvasSwitchPendingRef.current = false;
    setCanvasSwitchPending(false);
    autosave.reset(null);
    editorPageRef.current = null;
    activeEditorSessionRef.current = null;
    beginEditAttemptRef.current += 1;
    editorFocusIntentRef.current = null;
    focusedEditorSessionRef.current = null;
    editorSessionEpochRef.current += 1;
    editDocumentRef.current = "";
    editPageTitleRef.current = "";
    setEditing(false);
    setEditGate({ kind: "closed" });
    setEditBaseline(null);
    setEditHasMatchingTitle(false);
    titleLineRef.current = false;
    setSourceProfile(null);
    setEditValidation(null);
    setEditorFallbackSessionId(null);
    setEditorSessionToken(null);
    setEditorStatus({
      sessionId: "",
      engine: "loading",
      ready: false,
      compositionActive: false,
      canUndo: false,
      canRedo: false,
    });
    setConflictLatest({ kind: "idle" });
    updateSaveState({ phase: "idle" });
    updateEditDirty(false);
  };

  const openPageSourceForEditing = (sourcePage: Page, automatic = false) => {
    // Never open an editor on a page that is, or has since become, archived.
    const canonical = queryClient.getQueryData<Page | null>(["page", sourcePage.id]);
    if (activePageIdRef.current !== sourcePage.id || sourcePage.status !== "active" ||
        (canonical && canonical.id === sourcePage.id &&
          (canonical.status !== "active" || canonical.version > sourcePage.version))) return;

    editorFocusIntentRef.current = {
      pageId: sourcePage.id,
      beginEditAttempt: beginEditAttemptRef.current,
      epoch: null,
      focus: !automatic,
    };
    // The new-page screen hands over what it had open; the rest of this
    // function then opens that text instead of the saved one.
    const handed = automatic ? takePageHandover(sourcePage.id) : null;
    const goesOn = handed !== null && prepareMarkdownSource(sourcePage.content).canEditLosslessly;
    // Words typed here that the last window could not save open with the page.
    const left = goesOn ? null : takeUnsavedWords(sourcePage.id);
    // Words back at the page's text still count while an older save may yet land.
    const unsettled = left && (left.source !== sourcePage.content || (left.pending !== null && left.pending.content !== left.source));
    const words = unsettled && prepareMarkdownSource(left.source).canEditLosslessly ? left : null;
    // Another window left the page in a shape that opens only by hand: what was
    // typed here since waits for that, like the words of a closed window.
    if (handed && !goesOn && handed.document !== handed.base.content) {
      leaveUnsavedWords({ baseline: { pageId: sourcePage.id, ...handed.base }, source: handed.document, pending: null });
    }
    resumeWordsRef.current = false;
    const prepared = prepareMarkdownSource(words?.source ?? sourcePage.content);
    const carried = goesOn ? handed : null;
    const startDocument = carried ? carried.document : prepared.editorDocument;
    // Text begun before the page changed is saved against what it began from,
    // so the change is joined or asked about like any other edit elsewhere.
    autosave.reset(carried ? { ...sourcePage, ...carried.base } : sourcePage);
    editorPageRef.current = sourcePage;
    setEditInitialHistory(carried?.editor?.history);
    if (carried?.editor) lastSelectionRef.current = { pageId: sourcePage.id, selection: carried.editor.selection };
    const sessionId = `${sourcePage.id}:${sourcePage.version}`;
    editorSessionEpochRef.current += 1;
    const sessionToken = {
      id: sessionId,
      epoch: editorSessionEpochRef.current,
    };
    editorFocusIntentRef.current = {
      pageId: sourcePage.id,
      beginEditAttempt: beginEditAttemptRef.current,
      epoch: sessionToken.epoch,
      focus: carried ? carried.focused : !automatic,
    };
    activeEditorSessionRef.current = sessionToken;
    setEditorSessionToken(sessionToken);
    setEditorStatus({
      sessionId,
      engine: "loading",
      ready: false,
      compositionActive: false,
      canUndo: false,
      canRedo: false,
    });
    editDocumentRef.current = startDocument;
    editPageTitleRef.current = sourcePage.title;
    updateEditDirty(false);
    titleLineRef.current = leadingMarkdownH1MatchesTitle(
      startDocument,
      sourcePage.title,
    );
    setEditHasMatchingTitle(titleLineRef.current);
    setEditBaseline({
      pageId: sourcePage.id,
      content: sourcePage.content,
      version: sourcePage.version,
    });
    setEditValidation(null);
    setEditorFallbackSessionId(null);
    setConflictLatest({ kind: "idle" });
    updateSaveState({ phase: "idle" });
    if (!prepared.canEditLosslessly) {
      if (automatic) {
        closeEditor();
        setActionErrorMessage(`${t("pageDetail.editor.normalizeTitle")} ${t("pageDetail.editor.normalizeDescription")}`);
        return;
      }
      setSourceProfile(null);
      setEditGate({ kind: "normalize", prepared });
      return;
    }

    setEditInitialDocument(startDocument);
    setSourceProfile(prepared.profile);
    setEditGate({ kind: "editor" });
    if (carried) autosave.setSource(serializeMarkdownSource(startDocument, prepared.profile));
    else if (words) {
      resumeWordsRef.current = true;
      autosave.resume(words);
    }
  };

  const beginEditing = async (automatic = false) => {
    if (teamAccess.member && !teamAccess.canEdit(page?.space)) return;
    if (!page || page.status !== "active" || renaming || renameMutation.isPending || titleRenamePendingRef.current) return;
    setCanvasOpen(false);
    canvasReturnToEditorRef.current = false;
    const originPageId = page.id;
    const beginEditAttempt = ++beginEditAttemptRef.current;
    editorFocusIntentRef.current = {
      pageId: originPageId,
      beginEditAttempt,
      epoch: null,
      focus: !automatic,
    };
    const isActiveBeginEdit = () =>
      activePageIdRef.current === originPageId &&
      beginEditAttemptRef.current === beginEditAttempt &&
      (!automatic || autoEditIntentRef.current?.mode !== "read") &&
      (queryClient.getQueryData<Page | null>(["page", originPageId])?.status ?? "active") === "active";

    setActionErrorMessage(null);
    setEditing(true);
    setActionMenuOpen(false);
    setEditValidation(null);
    updateSaveState({ phase: "idle" });
    // The page is drawn at once and the daemon is checked beside it, so
    // opening shows no waiting screen. A save checks the version again.
    openPageSourceForEditing(queryClient.getQueryData<Page | null>(["page", originPageId]) ?? page, automatic);
    // Text typed before the answer stays on screen, for the save to report on.
    const typedMeanwhile = () => autosave.snapshot().dirty;

    let version: string;
    try {
      const [reportedVersion, systemInfo] = await Promise.all([
        getDaemonVersion(),
        getSystemInfo().catch(() => null),
      ]);
      if (!isActiveBeginEdit()) return;

      version = reportedVersion;
      if (systemInfo?.os) {
        setEditorShortcutModifier(
          systemInfo.os.toLowerCase() === "macos" ? "Cmd" : "Ctrl",
        );
      }
    } catch {
      if (!isActiveBeginEdit() || typedMeanwhile()) return;

      if (automatic) {
        closeEditor();
        setActionErrorMessage(t("pageDetail.editor.upgradeRequired", {
          floor: PAGE_EDIT_DAEMON_FLOOR,
          version: t("pageDetail.editor.unavailableVersion"),
        }));
      } else {
        setEditGate({ kind: "unsupported", version: null });
      }
      void recordPageEditorDiagnostic({
        event: "daemon_floor_blocked",
        reportedVersion: null,
        requiredFloor: PAGE_EDIT_DAEMON_FLOOR,
      }).catch(() => undefined);
      return;
    }
    if (!isActiveBeginEdit() || typedMeanwhile()) return;

    if (!daemonMeetsFloor(version, PAGE_EDIT_DAEMON_FLOOR)) {
      if (automatic) {
        closeEditor();
        setActionErrorMessage(t("pageDetail.editor.upgradeRequired", {
          floor: PAGE_EDIT_DAEMON_FLOOR,
          version,
        }));
      } else {
        setEditGate({ kind: "unsupported", version });
      }
      void recordPageEditorDiagnostic({
        event: "daemon_floor_blocked",
        reportedVersion: version,
        requiredFloor: PAGE_EDIT_DAEMON_FLOOR,
      }).catch(() => undefined);
    }
  };

  // Before the first paint, so the page never shows in another form first.
  useLayoutEffect(() => {
    if (initialMode === "read") {
      autoEditIntentRef.current = { pageId, mode: "read" };
      return;
    }
    if (!page || page.id !== pageId || page.status !== "active" || canvasOpen || isHowIWorkPage(page)) return;
    // What an AI tool made opens as it was, not as its source text (UX-ART-1).
    if (page.creation_kind === "original") return;
    const attempted = autoEditIntentRef.current;
    if (attempted?.pageId === pageId && attempted.mode === "edit") return;
    autoEditIntentRef.current = { pageId, mode: "edit" };
    void beginEditing(true);
    // The intent key, not the page query object, controls this one-shot gate.
    // Refetches and successful saves must not open or reset the editor.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [initialMode, pageId, page?.id, page?.status, canvasOpen]);

  const handleNormalizeAndEdit = () => {
    if (editGate.kind !== "normalize") return;
    const normalizedProfile: MarkdownSourceProfile = {
      bom: editGate.prepared.profile.bom,
      lineEndings: { kind: "lf", separator: "\n" },
    };
    editDocumentRef.current = editGate.prepared.editorDocument;
    setEditInitialDocument(editGate.prepared.editorDocument);
    setSourceProfile(normalizedProfile);
    setEditGate({ kind: "editor" });
    autosave.setSource(serializeMarkdownSource(editGate.prepared.editorDocument, normalizedProfile));
  };

  const saveDocument = (document: string) => {
    if (!sourceProfile) return;
    editDocumentRef.current = document;
    autosave.setSource(serializeMarkdownSource(document, sourceProfile));
    void autosave.flush();
  };

  const handleDocumentChange = (content: string) => {
    if (content !== editDocumentRef.current) setReviewNotice(null);
    editDocumentRef.current = content;
    // Once the opening heading is the title line, it stays the title while
    // it is being retyped; removing the heading hands the name back to the
    // title above the text.
    if (!titleLineRef.current && leadingMarkdownH1MatchesTitle(content, editPageTitleRef.current)) titleLineRef.current = true;
    // A page named after its file cannot be renamed here, so a heading that no
    // longer matches is not its name either.
    const namedByFile = page?.creation_kind === "source" || page?.creation_kind === "imported";
    if (titleLineRef.current && (!leadingMarkdownH1(content) ||
      (namedByFile && !leadingMarkdownH1MatchesTitle(content, editPageTitleRef.current)))) titleLineRef.current = false;
    setEditHasMatchingTitle(titleLineRef.current);
    if (sourceProfile) autosave.setSource(serializeMarkdownSource(content, sourceProfile));
  };

  const currentDraftSource = () =>
    sourceProfile
      ? serializeMarkdownSource(editDocumentRef.current, sourceProfile)
      : editDocumentRef.current;

  mergeIntoEditorRef.current = (startedFrom, newer) => {
    const document = editDocumentRef.current;
    // Text the editor holds in another form (Windows line breaks) stays a choice.
    if (!editing || editGate.kind !== "editor" || currentDraftSource() !== document) return null;
    const edits = mergeEdits(startedFrom, newer.content, document);
    // Undo replays these on other text; there they no longer apply.
    if (!edits) return null;
    // The edits reach handleDocumentChange like typing does; a heading they
    // change was not typed here, so it is no new name for the page.
    const wasTitleLine = titleLineRef.current;
    const heading = leadingMarkdownH1(document)?.text;
    titleLineRef.current = false;
    if (!editorRef.current?.applyExternalEdits((text) => (text === document ? edits : [])) ||
        (edits.length > 0 && editDocumentRef.current === document)) {
      titleLineRef.current = wasTitleLine;
      return null;
    }
    const joined = editDocumentRef.current;
    const ownName = leadingMarkdownH1(joined)?.text === heading && newer.title === editPageTitleRef.current;
    titleLineRef.current = ownName ? wasTitleLine : leadingMarkdownH1MatchesTitle(joined, newer.title);
    editPageTitleRef.current = newer.title;
    setEditHasMatchingTitle(titleLineRef.current);
    editorPageRef.current = newer;
    return currentDraftSource();
  };

  useLayoutEffect(() => {
    if (editing && editGate.kind === "editor" && canonicalPage !== undefined) {
      // An unchanged local document can yield to the archived canonical body.
      // A dirty document or live preedit stays mounted for copy/recovery.
      if (canonicalPage?.status === "archived" && !autosave.snapshot().dirty &&
          !editorStatus.compositionActive && canonicalPage.content !== autosave.snapshot().baseline?.content) {
        closeEditor();
        return;
      }
      // A rename made here rewrote this page's [[links]]: take the same
      // rewrite into the draft rather than stopping on a conflict.
      const baselineContent = autosave.snapshot().baseline?.content;
      const linkRewrite = canonicalPage && baselineContent !== undefined
        ? renameRewriteExplaining(baselineContent, canonicalPage.content)
        : null;
      if (canonicalPage && linkRewrite && autosave.rebaseOnto(
        canonicalPage,
        (text) => applyTextEdits(text, linkRewrite(text)),
        // The editor rewrites its own document once; that document,
        // serialized, is what autosave keeps and saves.
        () => editorRef.current?.applyExternalEdits(linkRewrite) ? currentDraftSource() : null,
      )) {
        editorPageRef.current = canonicalPage;
        return;
      }
      // With the caret in the text the change goes in around it: an editor
      // drawn anew would drop the keys, and what is typed next.
      // The version Fix now just made is drawn anew all the same: its strip is
      // already up, and a change in the text would take it down.
      const focused = document.activeElement;
      const fixed = canonicalPage && fixNowEntry(canonicalPage.id)?.done?.version === canonicalPage.version;
      const writing = !fixed && Boolean(focused?.closest(".cm-content") && pageDetailRootRef.current?.contains(focused));
      if (canonicalPage && autosave.mergeOnto(canonicalPage, writing)) return;
      // Changed in Obsidian or another editor with nothing typed here: show it.
      if (autosave.observeCanonical(canonicalPage) === "adopt" && canonicalPage) {
        openPageSourceForEditing(canonicalPage, true);
      }
    }
    // The opener reads only refs and setters; the canonical page drives this.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [autosave, editing, editGate.kind, canonicalPage, editorStatus.compositionActive]);

  // Escape saves what is typed and leaves the page open for writing: a page
  // has one state, so there is no reading mode to fall back to.
  const saveOnEscape = async () => {
    if (storedActionRef.current) return;
    await flushEditor();
  };

  // The page whose title is being typed in a field of its own, and whether its
  // text was open for writing before that.
  const renameFormRef = useRef<{ pageId: string; returnToEditor: boolean } | null>(null);
  useLayoutEffect(() => {
    if (renaming || titleRenamePending || renameMutation.isPending) return;
    const form = renameFormRef.current;
    renameFormRef.current = null;
    if (form?.pageId !== pageId) return;
    if (form.returnToEditor && !editing) {
      // The map was opened meanwhile: the text opens when it closes.
      if (canvasOpen) canvasReturnToEditorRef.current = true;
      else {
        void beginEditing(true);
        // Opening the text clears the message; why no rename started stays.
        if (actionError) setActionErrorMessage(actionError);
      }
    }
    // The field had the focus and is gone: the title takes it back.
    if (document.activeElement === document.body) titleButtonRef.current?.focus({ preventScroll: true });
    // Runs when the field closes; beginEditing reads the page of that moment.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [renaming, titleRenamePending, renameMutation.isPending]);

  // A refused name is fixed where it was typed, also when "Save title" was
  // clicked and took the focus with it.
  const renameInputRef = useRef<HTMLInputElement>(null);
  useLayoutEffect(() => {
    const input = renameInputRef.current;
    if (!input || !(renameError || renameRefused)) return;
    const focused = document.activeElement;
    if (focused === document.body || input.form?.contains(focused)) input.focus({ preventScroll: true });
  }, [renameError, renameRefused]);

  const requestToggleCanvas = async () => {
    if (canvasSwitchPendingRef.current || titleRenamePendingRef.current) return;
    if (showCanvas) {
      const returnToEditor = canvasReturnToEditorRef.current;
      canvasReturnToEditorRef.current = false;
      setCanvasOpen(false);
      if (returnToEditor) void beginEditing();
      return;
    }
    if (!editing) {
      canvasReturnToEditorRef.current = false;
      setPdfPreviewOpen(false);
      setInfoOpen(false);
      setCanvasOpen(true);
      return;
    }

    const originPageId = pageId;
    const originSession = activeEditorSessionRef.current;
    const originBeginAttempt = beginEditAttemptRef.current;
    const attempt = ++canvasSwitchAttemptRef.current;
    canvasSwitchPendingRef.current = true;
    setCanvasSwitchPending(true);
    const isCurrentAttempt = () =>
      mountedRef.current && activePageIdRef.current === originPageId &&
      canvasSwitchAttemptRef.current === attempt &&
      activeEditorSessionRef.current === originSession &&
      beginEditAttemptRef.current === originBeginAttempt;
    try {
      if (!await flushEditor() || !isCurrentAttempt()) return;
      closeEditor();
      canvasReturnToEditorRef.current = true;
      setPdfPreviewOpen(false);
      setInfoOpen(false);
      setCanvasOpen(true);
    } finally {
      if (mountedRef.current && canvasSwitchAttemptRef.current === attempt) {
        canvasSwitchPendingRef.current = false;
        setCanvasSwitchPending(false);
      }
    }
  };

  const requestPageInfo = async () => {
    if (canvasSwitchPendingRef.current || titleRenamePendingRef.current) return;
    setSourcePreview(null);
    setPdfPreviewOpen(false);
    // Keep the same pane mounted while the map yields back to document editing.
    setInfoOpen(true);
    if (showCanvas) {
      // Switching tools closes the map writer before the editor can resume.
      await requestToggleCanvas();
    }
  };

  const selectInspectorTab = (tab: NoteInspectorTab) => {
    if (canvasSwitchPendingRef.current || titleRenamePendingRef.current) return;
    setSourcePreview(null);
    if (tab === "canvas") {
      if (!showCanvas) void requestToggleCanvas();
    } else if (tab === "pdf" && pdfPreview) {
      if (showCanvas) void requestToggleCanvas();
      setInfoOpen(false);
      setPdfPreviewOpen(true);
    } else {
      void requestPageInfo();
    }
  };
  const closeInspector = () => {
    if (sourcePreview) {
      setSourcePreview(null);
      infoToggleRef.current?.focus({ preventScroll: true });
      return;
    }
    const returningToEditor = showCanvas && canvasReturnToEditorRef.current;
    setPdfPreviewOpen(false);
    changeCanvasWorkspaceExpanded(false);
    if (showCanvas) void requestToggleCanvas();
    else setInfoOpen(false);
    // Each group owns its return target. A map opened while writing resumes
    // that editor; otherwise closing the inspector returns to its own toggle.
    if (!returningToEditor) {
      (pdfPreviewOpen ? pdfToggleRef.current : showCanvas ? canvasToggleRef.current : infoToggleRef.current)?.focus({ preventScroll: true });
    }
  };

  useEffect(() => {
    if (!editing || infoOpen || actionMenuOpen) return;
    const captureUnfocusedEditorEscape = (event: KeyboardEvent) => {
      if (noteGroup && !noteGroup.element?.contains(event.target as Node)) return;
      if (
        event.defaultPrevented ||
        event.isComposing ||
        event.key !== "Escape"
      ) {
        return;
      }
      if (
        event.target instanceof Element &&
        event.target.closest(
          // Navigation owns Escape while its popover or narrow drawer is open.
          // Dismissing those layers must not flush and leave the writing view.
          'input, textarea, select, [contenteditable]:not([contenteditable="false"]), [data-sidebar-escape-scope], [data-sidebar-overlay="true"], [data-page-link-preview], [data-reference-preview], [role="menu"]',
        )
      ) {
        return;
      }
      event.preventDefault();
      event.stopImmediatePropagation();
      void saveOnEscape();
    };
    window.addEventListener("keydown", captureUnfocusedEditorEscape, true);
    return () =>
      window.removeEventListener(
        "keydown",
        captureUnfocusedEditorEscape,
        true,
      );
  }, [editing, infoOpen, actionMenuOpen, saveOnEscape, noteGroup]);

  const requestBack = async () => {
    // Main owns navigation ordering when the flush handle is registered. Queue
    // the intent there immediately so a later sidebar intent can supersede it.
    if (onRegisterFlush) {
      onBack();
      return;
    }
    const originPageId = pageId;
    const attempt = ++backAttemptRef.current;
    if (!await flushEditor() || activePageIdRef.current !== originPageId || backAttemptRef.current !== attempt) return;
    onBack();
  };

  const handleCopyDraft = async () => {
    await clipboardWrite(currentDraftSource());
  };

  const handleEditorFallback = (
    sessionId: string,
    sessionEpoch: number,
    reason: "load" | "construction",
  ) => {
    const active = activeEditorSessionRef.current;
    if (
      !active ||
      active.id !== sessionId ||
      active.epoch !== sessionEpoch
    ) {
      return;
    }
    setEditorFallbackSessionId(sessionId);
    void recordPageEditorDiagnostic({
      event: "editor_fallback",
      reason,
    }).catch(() => undefined);
  };

  const handleEditorStatus = (
    sessionId: string,
    sessionEpoch: number,
    status: MarkdownEditorStatus,
  ) => {
    const active = activeEditorSessionRef.current;
    if (
      !active ||
      active.id !== sessionId ||
      active.epoch !== sessionEpoch ||
      status.sessionId !== sessionId
    ) {
      return;
    }
    autosave.setComposing(status.compositionActive);
    setEditorStatus(status);
    if (status.ready && resumeWordsRef.current) {
      resumeWordsRef.current = false;
      void autosave.flush();
    }
  };

  const handleReloadLatest = async () => {
    if (saveStateRef.current.phase !== "conflict") return;
    const operationId = saveStateRef.current.pending.operationId;
    if (
      editBaseline &&
      currentDraftSource() !== editBaseline.content &&
      !await confirmAction(t("pageDetail.editor.reloadConfirm"), {
        confirm: t("pageDetail.editor.reloadLatest"),
        cancel: t("common.cancel"),
      })
    ) {
      return;
    }
    // The dialog waits for the person; the conflict may have settled meanwhile.
    const asked = saveStateRef.current;
    if (activePageIdRef.current !== pageId || asked.phase !== "conflict" ||
        asked.pending.operationId !== operationId) return;
    // Always ask again: the page may have changed more than once since the
    // notice first appeared.
    await fetchConflictLatest(operationId);
    const current = autosave.snapshot();
    if (
      activePageIdRef.current !== pageId ||
      current.state.phase !== "conflict" ||
      current.state.pending.operationId !== operationId
    ) return;
    const cached = queryClient.getQueryData<Page | null>(["page", pageId]);
    if (cached) autosave.observeConflictLatest(cached, operationId);
    const latest = autosave.snapshot().latest;
    if (!latest || latest.id !== pageId) return;
    const resolved = queryClient.setQueryData<Page | null>(["page", pageId], (currentPage) =>
      currentPage?.id === pageId && currentPage.version >= latest.version
        ? currentPage
        : latest,
    );
    if (resolved?.id !== pageId) return;
    // The existing confirmation authorizes discarding the local draft only.
    // Loading an archived canonical page never restores it or opens an editor.
    if (resolved.status === "archived") closeEditor();
    else if (resolved.status === "active") openPageSourceForEditing(resolved);
  };

  const handleDiscardDeletedDraft = async () => {
    if (canonicalPage !== null || autosave.snapshot().state.phase !== "conflict") return;
    const originPageId = pageId;
    if (!await confirmAction(t("pageDetail.editor.discardConfirm"), {
      confirm: t("pageDetail.editor.discard"),
      cancel: t("common.cancel"),
    })) return;
    // The dialog waits for the person; the page may have moved on meanwhile.
    if (activePageIdRef.current !== originPageId || autosave.snapshot().state.phase !== "conflict") return;
    closeEditor();
  };

  const failureMessage = (kind: UpdatePageFailureKind | "transport") => {
    switch (kind) {
      case "not_found":
        return t("pageDetail.editor.failure.notFound");
      case "auth_required":
        return t("pageDetail.editor.failure.authRequired");
      case "payload_too_large":
        return t("pageDetail.editor.failure.payloadTooLarge");
      case "validation":
        return t("pageDetail.editor.failure.validation");
      case "rate_limited":
        return t("pageDetail.editor.failure.rateLimited");
      case "server":
        return t("pageDetail.editor.failure.server");
      case "transport":
        return t("pageDetail.editor.failure.transport");
      case "other":
        return t("pageDetail.editor.failure.other");
    }
  };

  type StoredPageAction = "redistill" | "review" | "delete" | "archive";
  // True when the action cannot start now: the page is ineligible, or another
  // action, a rename, the map or a live composition holds the page.
  const storedActionRefused = (kind: StoredPageAction) =>
    (kind !== "delete" && page?.status !== "active") ||
    (kind === "archive" && !canArchivePage(page)) ||
    !!storedActionRef.current || titleRenamePendingRef.current || renaming || renameMutation.isPending || canvasSwitchPendingRef.current || showCanvas ||
    (editing && (editGate.kind !== "editor" || !editorStatus?.ready || editorStatus.compositionActive)) ||
    (kind === "review" && !reviewSupported);

  const requestStoredPageAction = async (kind: StoredPageAction) => {
    if (storedActionRefused(kind)) return;
    const originPageId = pageId;
    const originSession = activeEditorSessionRef.current;
    const wasEditing = editing;
    const token = {};
    openReviewAfterActionRef.current = null;
    storedActionRef.current = token;
    setStoredActionPending(true);
    setActionMenuOpen(false);
    const ownsAction = () => mountedRef.current && activePageIdRef.current === originPageId &&
      storedActionRef.current === token;
    let editorClosed = false;
    try {
      // Keep the editor mounted and its draft intact until this exact session
      // has drained. Main's navigation flush remains blocked for this action.
      if (!await autosave.flush() || !ownsAction() ||
          activeEditorSessionRef.current !== originSession) return;
      const snapshot = autosave.snapshot();
      if (snapshot.dirty || snapshot.state.phase !== "idle") return;
      const saved = queryClient.getQueryData<Page | null>(["page", originPageId]) ?? page;
      if (!saved || saved.id !== originPageId || (kind !== "delete" && saved.status !== "active")) return;
      const content = snapshot.baseline?.content ?? saved.content;
      if (kind === "review") {
        setRedistillNotice(null);
        setReviewNotice(null);
        await reviewMutation.mutateAsync({ id: originPageId, content });
      } else if (kind === "delete" || kind === "archive") {
        if (kind === "archive" && (saved.status !== "active" || saved.creation_kind === "entity")) return;
        if (!await confirmAction(t(kind === "archive" ? "pageDetail.archiveConfirm" : "pageDetail.deleteConfirm"), {
          confirm: t(kind === "archive" ? "pageDetail.archivePage" : "pageDetail.deletePage"),
          cancel: t("common.cancel"),
          // Archive can be undone from Archived pages; delete cannot and stays red.
          tone: kind === "archive" ? "neutral" : "danger",
        }) || !ownsAction()) return;
        const current = queryClient.getQueryData<Page | null>(["page", originPageId]) ?? saved;
        setActionErrorMessage(null);
        if (kind === "archive") {
          if (!canArchivePage(current)) return;
          await archiveMutation.mutateAsync(current);
        } else await deleteMutation.mutateAsync(originPageId);
      } else {
        if (!ownsAction() || queryClient.getQueryData<Page | null>(["page", originPageId])?.status !== "active") return;
        setReviewNotice(null);
        setRedistillNotice(null);
        // A rebuild changes the saved body. Retire the old autosave session
        // before the request; it must never overwrite the rebuilt result.
        if (wasEditing) { closeEditor(); editorClosed = true; }
        await redistillMutation.mutateAsync(originPageId);
      }
    } catch {
      // Mutation callbacks own error notices. Failed flushes leave the draft
      // and their existing save/conflict recovery controls mounted.
    } finally {
      if (editorClosed && ownsAction()) {
        try {
          const fresh = await getPage(originPageId, "explicit");
          if (ownsAction() && fresh === null) queryClient.setQueryData(["page", originPageId], null);
          if (ownsAction() && fresh?.id === originPageId) {
            const cached = queryClient.getQueryData<Page | null>(["page", originPageId]);
            const latest = cached && cached.version > fresh.version ? cached : fresh;
            queryClient.setQueryData(["page", originPageId], latest);
            if (latest.status === "active") {
              setEditing(true);
              openPageSourceForEditing(latest, true);
            }
          }
        } catch {
          // Never reopen a possibly stale source after an uncertain rebuild.
          if (ownsAction()) setActionErrorMessage(t("pageDetail.loadError"));
        }
      }
      if (ownsAction()) {
        storedActionRef.current = null;
        setStoredActionPending(false);
        const reviewToOpen = takeReviewToOpen();
        if (reviewToOpen?.pageId === originPageId) onOpenReview?.(reviewToOpen.itemId);
      }
      takeReviewToOpen();
    }
  };

  // Directory actions must use the same editor owner, flush and action lock.
  const archiveActionRef = useRef<() => Promise<boolean>>(() => Promise.resolve(false));
  archiveActionRef.current = async () => {
    if (storedActionRefused("archive")) return false;
    await requestStoredPageAction("archive");
    return true;
  };
  useLayoutEffect(() => {
    onRegisterArchive?.(pageId, async () =>
      activePageIdRef.current === pageId ? archiveActionRef.current() : false);
    return () => onRegisterArchive?.(pageId, null);
  }, [onRegisterArchive, pageId]);

  const closeActionMenu = () => {
    setActionMenuOpen(false);
    actionMenuTriggerRef.current?.focus();
  };

  const openActionMenu = (initialFocus: MenuInitialFocus) => {
    actionMenuInitialFocusRef.current = initialFocus;
    // In the top bar the menu drops below the trigger on its own layer, since
    // the bar clips (and would scroll to) anything that hangs out of it.
    const trigger = documentToolsHost ? actionMenuTriggerRef.current?.getBoundingClientRect() : undefined;
    setActionMenuPlacement(trigger ? { top: trigger.bottom + 4, right: Math.max(8, window.innerWidth - trigger.right) } : null);
    setActionMenuOpen(true);
  };

  const handleMenuTriggerKeyDown = (
    event: React.KeyboardEvent<HTMLButtonElement>,
    openMenu: (initialFocus: MenuInitialFocus) => void,
  ) => {
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    event.preventDefault();
    event.stopPropagation();
    openMenu(event.key === "ArrowDown" ? "first" : "last");
  };

  const handlePageDetailKeyDown = (e: React.KeyboardEvent) => {
    if (
      // Portaled context controls still bubble through this React parent.
      // The drawer owns Escape while open; leaving the editor here would
      // consume the key before the drawer's document listener receives it.
      !editing || infoOpen || actionMenuOpen ||
      e.defaultPrevented ||
      e.nativeEvent.isComposing ||
      e.key !== "Escape"
    ) {
      return;
    }
    if (
      e.target instanceof Element &&
      e.target.closest(
        'input, textarea, select, [contenteditable]:not([contenteditable="false"]), [data-page-link-preview]',
      )
    ) {
      return;
    }
    e.preventDefault();
    e.stopPropagation();
    void saveOnEscape();
  };

  // Before the paint, so no key typed meanwhile misses the text.
  useLayoutEffect(() => {
    const focusIntent = editorFocusIntentRef.current;
    if (
      editing &&
      editGate.kind === "editor" &&
      editorSessionId &&
      focusIntent?.focus &&
      focusIntent.pageId === pageId &&
      focusIntent.beginEditAttempt === beginEditAttemptRef.current &&
      focusIntent.epoch === editorSessionEpoch &&
      focusedEditorSessionRef.current !== editorSessionEpoch
    ) {
      focusedEditorSessionRef.current = editorSessionEpoch;
      editorRef.current?.focus();
    }
  }, [editing, editGate.kind, editorSessionEpoch, editorSessionId, pageId]);

  useEffect(() => {
    if (!actionMenuOpen) return;
    focusMenuBoundary(actionMenuListRef.current, actionMenuInitialFocusRef.current);
  }, [actionMenuOpen]);

  // Opened while every item was still disabled (editor not ready yet): focus
  // fell back to the menu itself, so move it to an item once one enables.
  useEffect(() => {
    const menu = actionMenuListRef.current;
    if (!actionMenuOpen || !menu || document.activeElement !== menu) return;
    if (enabledMenuItems(menu).length > 0) {
      focusMenuBoundary(menu, actionMenuInitialFocusRef.current);
    }
  });

  useEffect(() => {
    if (!actionMenuOpen) return;
    const closeOnOutsideClick = (event: MouseEvent) => {
      if (!actionMenuRef.current?.contains(event.target as Node)) {
        setActionMenuOpen(false);
      }
    };
    document.addEventListener("mousedown", closeOnOutsideClick);
    return () => {
      document.removeEventListener("mousedown", closeOnOutsideClick);
    };
  }, [actionMenuOpen]);

  useEffect(() => { if (pageLoadFailed && !page) onPageLoadFailed?.(pageId); }, [pageLoadFailed, page == null, pageId, onPageLoadFailed]);

  if (isLoading && !page) return null;

  if (pageLoadFailed && !page) {
    return (
      <div className="page-detail-load-state">
        <p role="alert">{t("pageDetail.loadError")}</p>
        <button
          disabled={pageIsFetching}
          onClick={() => void refetchPage()}
          type="button"
        >
          {t("pageDetail.retry")}
        </button>
      </div>
    );
  }

  if (!page) {
    return (
      <div className="flex flex-col items-center justify-center gap-2 py-20">
        <span
          style={{
            fontFamily: "var(--mem-font-body)",
            fontSize: "13px",
            color: "var(--mem-text-tertiary)",
          }}
        >
          Page not found
        </span>
        <WorkspaceBackButton
          onClick={requestBack}
          className="transition-colors text-sm"
          style={{ color: "var(--mem-text-secondary)" }}
        >
          Back
        </WorkspaceBackButton>
      </div>
    );
  }

  const howIWorkPage = isHowIWorkPage(page);
  // A "How I work" page is headed plainly; its tab and lists name its Space.
  const visiblePageTitle = howIWorkHeading(page, t);
  const sourceCount = pageSources?.length ?? page.source_memory_ids.length;
  const basisRefs = page.basis ?? [];
  // A note that relies on other notes is not rebuilt by itself: the daemon says
  // "blocked: has_basis" for that normal state, which reads as a plain update.
  const datelineBlocked = isBlockingRefreshReason(page.refresh_blocked_reason);
  // A note can be rebuilt from its memories or from notes it still relies on.
  const canUpdateFromSources = sourceCount > 0
    || basisRefs.some((entry) => entry.state !== "deleted" && entry.state !== "unavailable");
  const ownPageShare = pageShare(shares.data, page.id);
  const spaceOfPageShare = page.space ? spaceShare(shares.data, page.space) : undefined;
  const pageSharedLine = spaceOfPageShare ?? ownPageShare;
  const concurrentEdit = unseenConcurrentEdit(page.id, page.version, pageRevisions?.entries);
  const ownConcurrentEdit = concurrentEdit !== undefined && keptFromOwnComputer(concurrentEdit, pageRevisions?.entries ?? []);
  const concurrentWriter = concurrentEdit && !ownConcurrentEdit && pageSharedLine ? sharedWriter(concurrentEdit.edited_by, shares.data, t) : null;
  const closeConcurrentEdit = () => {
    if (concurrentEdit) markConcurrentEditSeen(page.id, concurrentEdit.version);
    setConcurrentSeen((count) => count + 1);
  };
  const startConfirmEdit = (basis: BasisRef) => {
    confirmIntentRef.current = { pageId: page.id, basis };
    if (!editing) void beginEditing();
  };
  const startCodeConfirmEdit = (row: CodeBasisRef) => {
    codeConfirmIntentRef.current = { pageId: page.id, row };
    if (!editing) void beginEditing();
  };
  const markBasis = async (basisPageId: string): Promise<boolean> => {
    const originPageId = page.id;
    try {
      await markPageBasis(originPageId, basisPageId);
      basisActions.refresh(originPageId);
      void queryClient.invalidateQueries({ queryKey: ["page", basisPageId] });
      return true;
    } catch {
      return false;
    }
  };
  const unmarkBasis = (basisPageId: string) => { void basisActions.stop(page.id, basisPageId); };
  const codeBasisRefs = page.code_basis ?? [];
  const unmarkCodeBasis = (row: CodeBasisRef) => { void codeBasisActions.stop(page.id, row); };
  const pickLink = (note: LinkCompletionNote, asSource: boolean) => {
    const originPageId = page.id;
    setPickedLinkTargets((current) => ({
      pageId: originPageId,
      targets: new Map([...(current.pageId === originPageId ? current.targets : []), [normalizeLinkLabel(linkCompletionText(note)), note.id]]),
    }));
    if (!asSource) return;
    void markBasis(note.id).then((ok) => {
      if (!ok && mountedRef.current && activePageIdRef.current === originPageId) setActionErrorMessage(t("noteBasis.markFailed"));
    });
  };
  // A pasted link saved as a source, into this page's Space. Sites that need
  // a sign-in show the daemon a login screen, so only their link and a name
  // are kept; so is a page that could not be read.
  const savePastedSource = async (url: string, label?: string): Promise<PastedSourceSaved> => {
    const app = getSourceAppFromUrl(url);
    const signIn = app !== null && SIGN_IN_APPS.has(app);
    const sharePreview = app !== null && SHARE_PREVIEW_APPS.has(app);
    let title = "";
    let content = "";
    if (!signIn || sharePreview) {
      try {
        const fetched = await fetchWebpage(url);
        if (sharePreview && app) {
          // Only what the site gives link previews; the rest is its sign-in wall.
          const preview = readSharePreview(app, fetched);
          if (preview) {
            const short = sharePreviewTitle(preview.text);
            title = preview.who ? t("sourcePaste.previewTitle", { who: preview.who, text: short }) : short;
            content = preview.who ? t("sourcePaste.previewTitle", { who: preview.who, text: preview.text }) : preview.text;
          }
        } else if (app === "youtube") {
          // YouTube can give a video another video's description, so only its
          // name and channel are kept.
          const name = fetched.title.trim().replace(/\s+-\s+YouTube$/, "");
          const author = fetched.author?.trim();
          if (name && name !== "YouTube") {
            title = author && !name.toLowerCase().includes(author.toLowerCase())
              ? t("sourcePaste.videoByTitle", { title: name, author })
              : name;
            content = title;
          }
        } else {
          title = fetched.title.trim();
          content = fetched.content.trim();
        }
      } catch {
        // Saved as a link below.
      }
    }
    const linkOnly = signIn && !content;
    const handle = sourceHandleFromUrl(url);
    const kind = sourceLinkKind(url);
    const appName = app ? sourceAppName(app, i18n.language) : "";
    const fallbackTitle = app
      ? handle
        ? t("sourcePaste.accountTitle", { app: appName, handle })
        : t(kind ? `sourcePaste.${kind}Title` : "sourcePaste.linkTitle", { app: appName })
      // Site and path, so two unreadable pages of one site are told apart.
      : (() => {
        try {
          const parsed = new URL(url);
          return `${parsed.hostname.replace(/^www\./, "")}${parsed.pathname.replace(/\/+$/, "")}`.slice(0, 80);
        } catch {
          return url;
        }
      })();
    let created = true;
    try {
      await ingestWebpage({ url, title: title || label || fallbackTitle, content: content || url, create_only: true, space: page.space ?? null });
    } catch (error) {
      // Saved before: that copy is the source, and stays when the link goes.
      if ((error instanceof Error ? error.message : error) !== "WEBPAGE_ALREADY_EXISTS") throw error;
      created = false;
    }
    void queryClient.invalidateQueries({ queryKey: ["indexedFiles"] });
    return {
      title: title || label || fallbackTitle,
      linkOnly: linkOnly ? "signIn" : content ? undefined : "unreadable",
      // Deleting the link deletes the source, unless it was saved before.
      remove: created ? async () => {
        await deleteFileChunks("webpage", url);
        void queryClient.invalidateQueries({ queryKey: ["indexedFiles"] });
      } : undefined,
    };
  };
  // An entity's own page cannot rely on, or be, a note.
  // A team member's server keeps no basis marks, so the Pages section and its
  // Add a page link stay with the owner.
  // A member who can write the page's Space marks what it relies on there;
  // the gate keeps both pages in that one Space.
  const basisEditable = page.creation_kind !== "entity" && (!teamAccess.member || teamAccess.canEdit(page.space));

  // A page someone wrote reads as written: its own Markdown (tables, a
  // `## Sources` heading of its own, a first H1 that is not the title), with
  // no first sentence lifted out as a lede. Distilled pages keep the display
  // transforms below.
  const authoredBody = page.creation_kind === "authored";

  // Citations first (occurrence counting mirrors the backend and runs over the
  // raw stored body), then the existing display transforms. Without citations
  // the markers are display-stripped; in a page someone wrote, `[1]` is text.
  const citationResult = processCitations(page.content, page.citations);
  const processed = authoredBody && !page.citations?.length
    ? { ...citationResult, content: page.content }
    : citationResult;

  // Resolve a [[wikilink]] to the title it reads as and, for another page, its link.
  const resolveWikilinkTarget = (inner: string) => {
    const link = parseWikilink(inner);
    const target = outboundTargetByLabel.get(normalizeLinkLabel(link.targetLabel));
    const cid = target?.id;
    // A `[[Space/Title]]` link reads as written, so it keeps naming the other Space.
    const labelKey = normalizeLinkLabel(link.targetLabel);
    const namesOtherSpace = !!target?.title && labelKey !== normalizeLinkLabel(target.title)
      && labelKey.endsWith(`/${normalizeLinkLabel(target.title)}`);
    const currentTitle = cid === page.id ? page.title : namesOtherSpace ? link.targetLabel : target?.title;
    // Self references read as the page's name, not a link back to this page.
    const heading = wikilinkHeading(inner);
    const href = cid && cid !== page.id
      ? `${PAGE_LINK_ANCHOR_PREFIX}${cid}${heading ? `${PAGE_LINK_HEADING_MARK}${encodeURIComponent(heading)}` : ""}`
      : undefined;
    return { link, currentTitle, href };
  };
  // Convert [[wikilinks]] to markdown links if they resolve to pages, else plain text
  const renderWikilinks = (content: string) => content.replace(/\[\[([^\]]+)\]\]/g, (_match, inner) => {
    const { link, currentTitle, href } = resolveWikilinkTarget(inner);
    const displayText = !link.hasAlias && currentTitle
      ? currentTitle.replace(/[\\`*_[\]<>]/g, "\\$&")
      : link.displayText;
    return href ? `[${displayText}](${href})` : displayText;
  });
  // The same reading for an authored body, applied to parsed prose only so
  // code keeps its brackets. An unresolved link reads as its label alone.
  const resolveReadingWikilink = (inner: string) => {
    const { link, currentTitle, href } = resolveWikilinkTarget(inner);
    const label = !link.hasAlias && currentTitle ? currentTitle : link.displayText;
    return href ? { label, href } : { label };
  };
  // Distilled bodies: drop the leading H1 and a `## Sources` section (the
  // sources are in Page info). Authored bodies drop only an H1 that repeats
  // the title, which the page heading already shows. So does a page made from
  // a file, whose other headings are the person's own.
  const fileBody = page.creation_kind === "source";
  const cleanedContent = authoredBody
    ? withoutLeadingTitleH1(processed.content, page.title)
    : fileBody ? withoutLeadingTitleH1(renderWikilinks(processed.content), withoutSectionLabel(page.title)).trim()
    : renderWikilinks(processed.content)
      .replace(/^#\s+.*\n+/, "")
      .replace(/## Sources\n[\s\S]*?(?=\n## |\s*$)/, "")
      .trim();

  const sourceMemoryByLocator = new Map(
    (pageSources ?? [])
      .filter((cs) => cs.memory !== null)
      .map((cs) => [cs.source.memory_source_id, cs.memory]),
  );

  // Extract the lede (first sentence) for native rendering under title.
  // Match first sentence ending with ". " or ".\n" — but not inside [[wikilinks]] or after abbreviations.
  // Scan starts after any leading heading lines so a body that opens with
  // "## Section" doesn't leak raw markdown into the plain-text lede.
  const leadingHeadings = cleanedContent.match(/^(?:#{1,6}[^\n]*\n+)+/)?.[0].length ?? 0;
  const bodyAfterHeadings = cleanedContent.slice(leadingHeadings);
  const sentenceEnd = bodyAfterHeadings.search(/\.\s/);
  // The first sentence in two forms: markdown, with its citation links intact
  // for the quote, and the plain text a reader sees. A leading "TLDR:" label
  // is not part of the sentence, so it comes off both. The length cap is
  // measured on the plain text, because the markers here have already been
  // rewritten to `[1](#citation:1)` links: a short sentence carrying a few of
  // them was pushed past the cap and dropped out of the lede, which left the
  // quote without its chips and repeated the sentence in the body.
  const firstSentenceMarkdown =
    sentenceEnd > 0 ? stripLedeLabel(bodyAfterHeadings.slice(0, sentenceEnd + 1).trim()) : "";
  const firstSentenceText = stripCitationLinks(firstSentenceMarkdown);
  // A file that opens with its own heading keeps its order: no sentence moves
  // above that heading.
  const tldr = !authoredBody && !(fileBody && leadingHeadings > 0) && firstSentenceText.length > 0 && firstSentenceText.length < 400
    ? firstSentenceText
    : "";
  // The lede shows the page summary when there is one; the first sentence is
  // cut from the body only when it is what the lede shows (no summary, or a
  // summary that repeats it). Cutting it under a different summary dropped
  // that sentence, and its citations, from the page.
  // Markers sit before the period ("... setup [1][2]."), so stripping them
  // leaves " ." behind; drop that space with the period before comparing.
  const normalizeSentence = (s: string) =>
    stripLedeLabel(stripCitationLinks(renderWikilinks(s)))
      .replace(/\[\d+\]/g, "").replace(/\s+/g, " ").trim().replace(/\s*\.$/, "").toLowerCase();
  const summaryMarkdown = page.summary ? renderWikilinks(stripLedeLabel(page.summary)) : "";
  const ledeText = summaryMarkdown || tldr;
  const ledeIsFirstSentence =
    !page.summary || (tldr !== "" && normalizeSentence(page.summary) === normalizeSentence(tldr));
  // When the lede is the first sentence, render that sentence with its
  // citation links so the chips move up with it instead of disappearing.
  const ledeMarkdown = tldr && ledeIsFirstSentence ? firstSentenceMarkdown : summaryMarkdown;
  const displayContent = tldr && ledeIsFirstSentence
    ? (cleanedContent.slice(0, leadingHeadings) + bodyAfterHeadings.slice(sentenceEnd + 1).trimStart()).trim()
    : cleanedContent;

  const renderCitation = (k: number) => {
    const c = processed.byOccurrence.get(k);
    if (!c) return null;
    return (
      <CitationChip
        number={processed.sourceNumberByOccurrence.get(k) ?? k}
        citation={c}
        sourceMemory={sourceMemoryByLocator.get(c.locator) ?? null}
        sourcesLoading={pageSourcesLoading}
        onOpenMemory={openSourceMemory}
        writer={writerByOccurrence.get(c.occurrence) ?? null}
      />
    );
  };

  // Intercept page/memory link clicks in rendered content (capture phase beats target="_blank")
  const handleContentClick = (e: React.MouseEvent) => {
    const anchor = (e.target as HTMLElement).closest("a");
    if (!anchor || anchor.hasAttribute("data-reference-link")) return;
    const href = anchor.getAttribute("href") || "";
    if (href.startsWith(PAGE_LINK_ANCHOR_PREFIX)) {
      e.preventDefault();
      e.stopPropagation();
      const [targetId, heading] = href.slice(PAGE_LINK_ANCHOR_PREFIX.length).split(PAGE_LINK_HEADING_MARK);
      requestPageSection(targetId, heading ? safeDecode(heading) : null);
      onPageClick?.(targetId);
    } else if (href.startsWith("#memory:")) {
      e.preventDefault();
      e.stopPropagation();
      onMemoryClick(href.replace("#memory:", ""));
    }
  };

  const outboundLinks = pageLinks?.outbound ?? [];
  const inboundLinks = pageLinks?.inbound ?? [];
  const pageRevisionEntries = pageRevisions?.entries ?? [];

  const storedActionBlocked = storedActionPending || renaming || renameMutation.isPending || showCanvas || canvasSwitchPending ||
    (editing && (editGate.kind !== "editor" || !editorStatus?.ready || editorStatus.compositionActive));
  // PageDetail is reused across pages; a slow request for another page must
  // not disable this page's toggle.
  const reviewLockPending = reviewRequiredMutation.isPending && reviewRequiredMutation.variables?.id === page.id;
  const hasRail = pageEntities.length > 0 || outboundLinks.length > 0;
  const canRenamePage = !exampleWiki && !teamAccess.member && canRename(page);
  const canSaveMine = canonicalPage !== null && conflictLatest.kind === "loaded" && conflictLatest.page.status === "active";
  const renameDisabled = storedActionPending || canvasSwitchPending || editing || editDirty || saveState.phase !== "idle" ||
    !!editorStatus?.compositionActive || renameMutation.isPending;
  const titleRenameDisabled = storedActionPending || canvasSwitchPending ||
    titleRenamePending || saveState.phase === "conflict" || editorStatus.compositionActive || renameMutation.isPending ||
    (editing && (editGate.kind !== "editor" || !editorStatus.ready)) ||
    (!editing && (editDirty || saveState.phase !== "idle"));

  const startRename = () => {
    if (!canRenamePage || renaming || renameDisabled) return;
    renameFormRef.current = { pageId: page.id, returnToEditor: canvasReturnToEditorRef.current };
    renameAttemptRef.current += 1;
    setRenameTitle(page.title);
    setRenameExpectedVersion(page.version);
    setRenameError(false);
    setRenameRefused(null);
    setRenaming(true);
  };

  const renameFromTitle = async () => {
    if (!canRenamePage || titleRenameDisabled || renaming || titleRenamePendingRef.current) return;
    setActionErrorMessage(null);
    if (!editing) {
      startRename();
      return;
    }

    // The page opens directly into its editor. Flush its current buffer before
    // switching modes, then use a fresh server version for the rename CAS.
    const originPageId = page.id;
    const originSession = activeEditorSessionRef.current;
    const originBeginAttempt = beginEditAttemptRef.current;
    const attempt = ++renameAttemptRef.current;
    titleRenamePendingRef.current = true;
    setTitleRenamePending(true);
    renameFormRef.current = { pageId: originPageId, returnToEditor: true };
    const ownsEditorAttempt = () => mountedRef.current &&
      activePageIdRef.current === originPageId &&
      activeEditorSessionRef.current === originSession &&
      beginEditAttemptRef.current === originBeginAttempt &&
      renameAttemptRef.current === attempt &&
      storedActionRef.current === null;
    const ownsPageAttempt = (closedBeginAttempt: number) => mountedRef.current &&
      activePageIdRef.current === originPageId &&
      renameAttemptRef.current === attempt &&
      beginEditAttemptRef.current === closedBeginAttempt &&
      storedActionRef.current === null &&
      !canvasSwitchPendingRef.current;

    try {
      if (!originSession || !await flushEditor() || !ownsEditorAttempt()) return;
      closeEditor();
      const closedBeginAttempt = beginEditAttemptRef.current;
      const latest = await refetchPage();
      if (!ownsPageAttempt(closedBeginAttempt)) return;
      if (latest.isError || !latest.data || latest.data.id !== originPageId || latest.data.status !== "active" ||
        latest.data.creation_kind === "entity" || latest.data.creation_kind === "source" ||
        latest.data.creation_kind === "imported") {
        setActionErrorMessage(t("pageDetail.renameError"));
        return;
      }
      setRenameTitle(latest.data.title);
      setRenameExpectedVersion(latest.data.version);
      setRenameError(false);
      setRenameRefused(null);
      setRenaming(true);
    } catch {
      if (activePageIdRef.current === originPageId && renameAttemptRef.current === attempt) {
        setActionErrorMessage(t("pageDetail.renameError"));
      }
    } finally {
      if (renameAttemptRef.current === attempt) {
        titleRenamePendingRef.current = false;
        setTitleRenamePending(false);
      }
    }
  };

  // Leaving the title line saves the text, then renames the page to it. An
  // emptied heading keeps the current name rather than inventing one.
  const renameFromTitleLine = async () => {
    if (!titleLineRef.current || !canRenamePage || titleLineRenameRef.current || renameMutation.isPending ||
      editorStatus.compositionActive || storedActionRef.current) return;
    const typed = leadingMarkdownH1(editDocumentRef.current)?.text ?? "";
    if (!typed || typed === editPageTitleRef.current.trim()) {
      // Typed back to the name the page has: a refused rename is over.
      if (titleLineRefusedRef.current) {
        titleLineRefusedRef.current = false;
        setActionErrorMessage(null);
      }
      return;
    }
    const originPageId = page.id;
    titleLineRenameRef.current = true;
    try {
      if (!await flushEditor()) return;
      const latest = await refetchPage();
      if (activePageIdRef.current !== originPageId || !latest.data || latest.data.id !== originPageId ||
        latest.data.status !== "active") return;
      const title = leadingMarkdownH1(editDocumentRef.current)?.text ?? "";
      if (!title || title === latest.data.title.trim()) return;
      await renameMutation.mutateAsync({ id: originPageId, title, previousTitle: latest.data.title, expectedVersion: latest.data.version });
      if (activePageIdRef.current === originPageId) editPageTitleRef.current = title;
    } catch {
      // The mutation's own error handler reports a refused rename.
    } finally {
      titleLineRenameRef.current = false;
    }
  };
  const handleEditorSelection = (selection: MarkdownEditorSelection) => {
    if (pageId) lastSelectionRef.current = { pageId, selection };
    onSelectionChange?.(selection);
    // A refused fix stays until the person selects something else; what
    // they wrote waits for that selection, until a fix succeeds.
    const pinned = fixNowLive?.phase === "idle" && !fixNowLive.done ? fixNowLive.pinned : null;
    if (pageId && fixNowLive && pinned && (Math.min(selection.anchor, selection.head) !== pinned.from || Math.max(selection.anchor, selection.head) !== pinned.to)) {
      setFixNowFor(pageId, fixNowLive.draft ? { phase: "idle", pinned: null, error: null, draft: fixNowLive.draft, done: null } : null);
    }
    const heading = titleLineRef.current ? leadingMarkdownH1(editDocumentRef.current) : null;
    if (heading && selection.head > heading.lineEnd) void renameFromTitleLine();
  };

  const cancelRename = () => {
    if (renameMutation.isPending || renameComposingRef.current) return;
    renameAttemptRef.current += 1;
    setRenaming(false);
    setRenameExpectedVersion(null);
    setRenameTitle(page.title);
    setRenameError(false);
    setRenameRefused(null);
  };

  const submitRename = (event: React.FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const title = renameTitle.trim();
    if (!title || title === page.title || renameDisabled || renameComposingRef.current) return;
    setRenameError(false);
    setRenameRefused(null);
    if (renameExpectedVersion === null) return;
    renameMutation.mutate({ id: page.id, title, previousTitle: page.title, expectedVersion: renameExpectedVersion });
  };

  const reloadForRename = async () => {
    const originPageId = page.id;
    const attempt = renameAttemptRef.current;
    const result = await refetchPage();
    if (
      activePageIdRef.current === originPageId &&
      result.data?.id === originPageId &&
      renameAttemptRef.current === attempt
    ) {
      setRenameExpectedVersion(result.data.version);
      setRenameError(false);
      setRenameRefused(null);
      // "Reload page" goes away with the message; the typed name keeps the caret.
      if (document.activeElement === document.body || renameInputRef.current?.form?.contains(document.activeElement)) {
        renameInputRef.current?.focus({ preventScroll: true });
      }
    }
  };

  const hideOuterTitleWhileEditing =
    editing && editGate.kind === "editor" && editHasMatchingTitle;

  const inspectorTab: NoteInspectorTab = pdfPreviewOpen ? "pdf" : showCanvas ? "canvas" : "info";
  const inspectorOpen = infoOpen || showCanvas || pdfPreviewOpen;
  const inspectorToggle = <>
    <button id={`${inspectorId}-info`} aria-controls={`${inspectorId}-panel`} ref={infoToggleRef} type="button" className="mem-icon-action workspace-panel-toggle note-inspector-toggle"
      aria-label={t("pageInspector.info")} title={t("pageInspector.info")}
      aria-expanded={inspectorOpen} aria-pressed={infoOpen && !showCanvas && !pdfPreviewOpen} disabled={canvasSwitchPending}
      onClick={(event) => {
        // WebKit pointer clicks do not focus buttons; keep a stable return target.
        event.currentTarget.focus({ preventScroll: true });
        if (sourcePreview) void requestPageInfo();
        else if (infoOpen && !showCanvas && !pdfPreviewOpen) closeInspector();
        else void requestPageInfo();
      }}>
      <Info aria-hidden="true" size={18} />
    </button>
    {/* A team member's web page has no mind map: its links are not served there. */}
    {!teamAccess.member && <button id={`${inspectorId}-canvas`} aria-controls={`${inspectorId}-panel`} ref={canvasToggleRef} type="button" className="mem-icon-action workspace-panel-toggle note-mind-map-toggle"
      aria-label={t("pageCanvas.tabCanvas")} title={t("pageCanvas.tabCanvas")}
      aria-expanded={inspectorOpen} aria-pressed={showCanvas} disabled={canvasSwitchPending}
      onClick={(event) => {
        event.currentTarget.focus({ preventScroll: true });
        if (showCanvas) closeInspector();
        else selectInspectorTab("canvas");
      }}>
      <TreeStructure aria-hidden="true" size={18} />
    </button>}
    {pdfPreview && <button id={`${inspectorId}-pdf`} aria-controls={`${inspectorId}-panel`} ref={pdfToggleRef} type="button"
      className="mem-icon-action workspace-panel-toggle note-pdf-toggle"
      aria-label={t("pdfReader.tab")} title={t("pdfReader.tab")}
      aria-expanded={inspectorOpen} aria-pressed={pdfPreviewOpen} disabled={canvasSwitchPending}
      onClick={event => {
        event.currentTarget.focus({ preventScroll: true });
        if (pdfPreviewOpen) closeInspector();
        else selectInspectorTab("pdf");
      }}><FilePdf aria-hidden="true" size={18} /></button>}
    {documentToolsHost && inspectorOpen && canvasWorkspaceSupported && <button type="button"
      className="mem-icon-action workspace-panel-toggle"
      aria-label={t(canvasWorkspaceExpanded ? "pageCanvas.restoreSidebar" : "pageCanvas.expandWorkspace")}
      title={t(canvasWorkspaceExpanded ? "pageCanvas.restoreSidebar" : "pageCanvas.expandWorkspace")}
      onClick={() => changeCanvasWorkspaceExpanded(!canvasWorkspaceExpanded)}>
      {canvasWorkspaceExpanded ? <ArrowsIn aria-hidden="true" size={18} /> : <ArrowsOut aria-hidden="true" size={18} />}
    </button>}
  </>;

  // The example wiki is for looking at: nothing in it can be moved, renamed or deleted.
  // Page actions sit in the top bar beside the page sidebar toggle, as Obsidian's
  // view header does; the title row keeps only the title.
  // A team member who can write the page's Space gets one item, Archive page;
  // moving, sharing, looks and deleting for good stay the owner's.
  const memberMayArchive = teamAccess.member && teamAccess.canEdit(page.space) && canArchivePage(page);
  const actionsMenu = exampleWiki || (teamAccess.member && !memberMayArchive) ? null : (
      <div className="page-detail-actions-anchor" ref={actionMenuRef}>
                <button
                  ref={actionMenuTriggerRef}
                  type="button"
                  className="mem-icon-action page-detail-actions-menu-trigger"
                  aria-expanded={actionMenuOpen}
                  aria-haspopup="menu"
                  aria-label={t("pageDetail.actions")}
                  title={t("pageDetail.actions")}
                  onKeyDown={(event) => {
                    setActionMenuKeyboardNavigation(true);
                    handleMenuTriggerKeyDown(event, openActionMenu);
                  }}
                  onClick={(event) => {
                    setActionMenuKeyboardNavigation(event.detail === 0);
                    if (actionMenuOpen) {
                      setActionMenuOpen(false);
                    } else {
                      openActionMenu("first");
                    }
                  }}
                >
                  <svg aria-hidden="true" width="16" height="4" viewBox="0 0 16 4" fill="currentColor">
                    <circle cx="2" cy="2" r="1.5" />
                    <circle cx="8" cy="2" r="1.5" />
                    <circle cx="14" cy="2" r="1.5" />
                  </svg>
                </button>
                {moveOpen && <MovePageDialog page={page} onClose={() => setMoveOpen(false)} />}
                {!web && pageExportOpen && <PageExportDialog pageId={page.id} onClose={() => setPageExportOpen(false)} />}
                {sharingOpen && (spaceOfPageShare
                  ? <ShareDialog kind="space" target={spaceOfPageShare.target} title={spaceOfPageShare.target} onClose={() => setSharingOpen(false)} onOpenSettings={onOpenSettings} />
                  : <ShareDialog kind="page" target={page.id} title={page.title} onClose={() => setSharingOpen(false)} onOpenSettings={onOpenSettings} />)}
                {actionMenuOpen ? (
                  <div
                    aria-label={t("pageDetail.actions")}
                    className="mem-popover-surface page-detail-actions-menu"
                    style={actionMenuPlacement ? { position: "fixed", top: actionMenuPlacement.top, right: actionMenuPlacement.right } : undefined}
                    data-keyboard-navigation={actionMenuKeyboardNavigation ? "true" : "false"}
                    onKeyDown={(event) => {
                      setActionMenuKeyboardNavigation(true);
                      handleMenuKeyDown(
                        event,
                        actionMenuListRef.current,
                        () => setActionMenuOpen(false),
                        actionMenuTriggerRef.current,
                      );
                    }}
                    ref={actionMenuListRef}
                    role="menu"
                    tabIndex={-1}
                  >
                    {/* A member who can edit the page's Space moves it between
                        that Space's folders; the dialog offers no others. */}
                    {teamAccess.member && teamAccess.canEdit(page.space) && (memberFolders.data?.folders ?? []).some(folder => folder.path === page.space) && (
                    <button type="button" role="menuitem" disabled={storedActionPending || page.status !== "active" || !inventoryPageFilename(page) || editDirty || saveState.phase !== "idle" || editorStatus?.compositionActive} onClick={() => { closeActionMenu(); setMoveOpen(true); }}>{t("pages.folders.move")}</button>
                    )}
                    {!teamAccess.member && <>
                    <button type="button" role="menuitem" disabled={storedActionPending || page.status !== "active" || !inventoryPageFilename(page) || editDirty || saveState.phase !== "idle" || editorStatus?.compositionActive} onClick={() => { closeActionMenu(); setMoveOpen(true); }}>{t("pages.folders.move")}</button>
                    {!web && <button type="button" role="menuitem" disabled={storedActionBlocked || editDirty || saveState.phase !== "idle"} onClick={() => { closeActionMenu(); setPageExportOpen(true); }}>{t("pageExport.menuAction")}</button>}
                    {page.status === "active" && !exampleWiki && !teamScope.team ? (
                      <button type="button" role="menuitem" disabled={storedActionBlocked} onClick={() => { closeActionMenu(); if (pagePinned) unpinPage(page.id); else pinPage({ id: page.id, title: page.title }); }}>
                        {t(pagePinned ? "sidebar.unpinPage" : "sidebar.pinPage")}
                      </button>
                    ) : null}
                    {pageLooksEnabled() && lookSupported ? (
                      <button type="button" role="menuitem" disabled={storedActionBlocked} onClick={() => { closeActionMenu(); void askAiToDesignPage(); }}>{t("pageLook.askAi")}</button>
                    ) : null}
                    {pageLook.putBack !== null ? (
                      <button type="button" role="menuitem" disabled={storedActionBlocked} onClick={() => { closeActionMenu(); if (pageLook.putBack !== null) void putBackPageLookWithUndo(pageLook.putBack); }}>{t("pageLook.putBack")}</button>
                    ) : null}
                    {pageLook.hasLook ? (
                      <button type="button" role="menuitem" disabled={storedActionBlocked} onClick={() => { closeActionMenu(); void removePageLookWithUndo(); }}>{t("pageLook.remove")}</button>
                    ) : null}
                    {/* A page of a shared Space is shared with it: the item opens
                        that Space's members rather than sharing the page alone. */}
                    {page.status === "active" && !exampleWiki && (canShare || spaceOfPageShare || ownPageShare) ? (
                      <button type="button" role="menuitem" disabled={storedActionBlocked} onClick={() => { closeActionMenu(); setSharingOpen(true); }}>
                        {t(spaceOfPageShare || ownPageShare ? "sharing.menuMembers" : "sharing.menuShare")}
                      </button>
                    ) : null}
                    </>}
                    {canArchivePage(page) && (
                      <button
                        className="page-detail-mobile-menu-item"
                        disabled={storedActionBlocked || renaming || renameMutation.isPending || archiveMutation.isPending || deleteMutation.isPending}
                        onClick={() => void requestStoredPageAction("archive")}
                        role="menuitem"
                        type="button"
                      >
                        {t("pageDetail.archivePage")}
                      </button>
                    )}
                    {!teamAccess.member && <button
                      className="page-detail-menu-danger"
                      disabled={
                        storedActionBlocked || renaming || renameMutation.isPending || deleteMutation.isPending || archiveMutation.isPending
                      }
                      onClick={() => void requestStoredPageAction("delete")}
                      role="menuitem"
                      type="button"
                    >
                      {t("pageDetail.deletePage")}
                    </button>}
                  </div>
                ) : null}
              </div>
  );

  // A page opens ready to edit. When it is only shown (opened from Review,
  // or after the editor closed), a click in the text, or Enter on it, edits it.
  const readModeEditable = !howIWorkPage && page.status === "active" && !editing && !showCanvas && !exampleWiki &&
    (!teamAccess.member || teamAccess.canEdit(page.space));
  const readModeEditDisabled = storedActionPending || renaming || renameMutation.isPending;
  // Cards can be settled with the editor open too, which is how a page opens.
  const cardsEditable = !howIWorkPage && page.status === "active" && !exampleWiki && !readModeEditDisabled &&
    (!teamAccess.member || teamAccess.canEdit(page.space));
  const editMaterialCard = (path: string) => {
    const heading = headingOf(page.content, path) ?? `\`${path}\``;
    if (editing && editorRef.current?.selectText(heading)) return;
    void beginEditing();
  };
  const editFromReading = (event: React.MouseEvent) => {
    if (!readModeEditable || readModeEditDisabled) return;
    const target = event.target as HTMLElement;
    if (target.closest("a, button, input, textarea, select, summary, label, [role='button'], [data-reference-link]")) return;
    // Selecting text to copy is not a request to edit.
    if (globalThis.getSelection?.()?.toString()) return;
    void beginEditing();
  };
  // The pencil sits beside the page's actions only on a page with a design
  // (UX-LOOK-2), so the design starts where the text's title does.
  const lookPencil = pageLook.hasLook
    ? <LookPencil
        editing={!pageLook.shown}
        onChange={(next) => {
          if (next === "look") backToLook();
          else pageLook.choose(next);
        }}
      />
    : null;
  const documentTools = (
    <div className="page-document-tools">
      {!documentToolsHost && inspectorToggle}
      <WorkspaceBackButton
          aria-label={t("main.back")}
          className="mem-icon-action"
          onClick={requestBack}
          type="button"
        >
          <ArrowLeft aria-hidden="true" size={16} />
        </WorkspaceBackButton>
      {!documentToolsHost && lookPencil}
      {!documentToolsHost && actionsMenu}
    </div>
  );


  return (
    <div className={`page-detail document-context-host${inspectorOpen ? " document-context-open" : ""}${showCanvas ? " page-document-map-open" : ""}${canvasWorkspaceExpanded && inspectorOpen ? " page-detail--workspace-expanded" : ""}`} onKeyDown={handlePageDetailKeyDown} ref={setPageDetailRootRef}>
      {documentToolsHost && createPortal(<>{lookPencil}{actionsMenu}{inspectorToggle}</>, documentToolsHost)}
      {restoreOpen && <RestorePageDialog page={page} onClose={() => setRestoreOpen(false)} onRestored={onRestored} />}
      <DetailReadingFrame className="page-detail-document">
        {page.status === "archived" && <div className="wiki-archive-notice" role="status">
          <p>{t("pages.archive.readOnly")}</p>
          {!exampleWiki && (!teamAccess.member || teamAccess.canEdit(page.space)) && <button type="button" onClick={() => setRestoreOpen(true)}>{t("pages.archive.restore")}</button>}
        </div>}
        {/* A design draws the page's title itself (UX-LOOK-1); the app's own
            title stays for screen readers, so the design starts where it would. */}
        {pageLook.shown && <h1 className="sr-only">{visiblePageTitle}</h1>}
        {pageLook.shown && !documentToolsHost && <div className="page-document-title-row">{documentTools}</div>}
        {!pageLook.shown && !hideOuterTitleWhileEditing && (
          <div className="page-document-title-row">
            {renaming ? (
              <form
                className="flex flex-wrap items-center gap-2"
                onSubmit={submitRename}
                aria-busy={renameMutation.isPending}
              >
                <label className="sr-only" htmlFor="page-rename-title">
                  {t("pageDetail.pageTitle")}
                </label>
                <input
                  autoFocus
                  ref={renameInputRef}
                  id="page-rename-title"
                  aria-label={t("pageDetail.pageTitle")}
                  maxLength={500}
                  className="page-detail-title min-w-0 flex-1 rounded border border-[var(--mem-border)] bg-[var(--mem-surface)] px-2 py-1"
                  value={renameTitle}
                  onChange={(event) => {
                    setRenameTitle(event.target.value);
                    setRenameError(false);
                    setRenameRefused(null);
                  }}
                  onCompositionStart={() => { renameComposingRef.current = true; }}
                  onCompositionEnd={() => { renameComposingRef.current = false; }}
                  // Focus loss ends the composition even when compositionend is lost.
                  onBlur={() => { renameComposingRef.current = false; }}
                  onKeyDown={(event) => {
                    if (renameComposingRef.current || event.nativeEvent.isComposing || event.nativeEvent.keyCode === 229) {
                      if (event.key === "Enter") event.preventDefault();
                      return;
                    }
                    if (event.key === "Escape") {
                      event.preventDefault();
                      cancelRename();
                    }
                  }}
                  // Not disabled: that drops the caret, and a refused title is fixed right here.
                  readOnly={renameMutation.isPending}
                />
                <button type="submit" disabled={!renameTitle.trim() || renameTitle.trim() === page.title || renameExpectedVersion === null || renameMutation.isPending}>
                  {renameMutation.isPending ? t("pageDetail.renaming") : t("pageDetail.saveTitle")}
                </button>
                <button type="button" onClick={cancelRename} disabled={renameMutation.isPending}>
                  {t("pageDetail.cancelRename")}
                </button>
                {renameError || renameRefused ? (
                  <span className="flex basis-full items-center gap-2" role="alert">
                    <span>{t(renameRefused ?? "pageDetail.renameError")}</span>
                    {!renameRefused ? (
                      <button type="button" onClick={() => void reloadForRename()} disabled={pageIsFetching}>
                        {t("pageDetail.reloadPage")}
                      </button>
                    ) : null}
                  </span>
                ) : null}
              </form>
            ) : (
              <h1 aria-label={visiblePageTitle} className="page-detail-title">
                {canRenamePage ? (
                  <button
                    aria-label={t("pageDetail.renamePage")}
                    ref={titleButtonRef}
                    className="page-detail-title-edit"
                    disabled={titleRenameDisabled || renaming}
                    onClick={() => void renameFromTitle()}
                    type="button"
                  >
                    {visiblePageTitle}
                  </button>
                ) : visiblePageTitle}
              </h1>
            )}
            {/* A "How I work" page puts its "…" menu at the end of the title row. */}
            {howIWorkPage && !renaming && <span className="how-i-work-title-actions" ref={setHowIWorkActionsHost} />}
            {documentTools}
          </div>
        )}

        {/* Only the main page view, under the app's own title: a design or the editor draws it elsewhere. */}
        {newSidebar && noteGroup?.id !== "secondary" && !pageLook.shown && !renaming
          && !isTeamMemberMode() && !teamAccess.teamLibrary && page != null && lastVisit?.key === visitKey && (
          <PageChangedLine pageId={pageId} revisions={pageRevisions} version={page.version} since={lastVisit.version} shares={sharesForRow(shares.data, page.space)}
            canPutBack={page.status === "active" && !exampleWiki && (!teamAccess.member || teamAccess.canEdit(page.space))} />
        )}

        {pageLook.failed && !pageLook.shown && pageLook.mode === "look" && (
          <p className="page-look-failed" role="status">{t("pageLook.failed")}</p>
        )}
        {pageLook.shown && pageLook.look && (
          <LookView
            pageId={page.id}
            title={page.title}
            look={pageLook.look}
            version={`${page.version}:${page.last_modified}`}
            onFailed={pageLook.markFailed}
            onOpenPage={onPageClick}
            onCheck={(text, occurrence, done) => { void checkFromLook(text, occurrence, done); }}
          />
        )}


        {(pageSharedLine || ownConcurrentEdit) && <div className="page-detail-shared-line">
          {concurrentEdit && (ownConcurrentEdit || concurrentWriter)
            ? <ConcurrentEditLine
                name={concurrentWriter}
                onSeeMine={() => {
                  setOpenLostVersion(concurrentEdit.concurrent_with ?? null);
                  closeConcurrentEdit();
                  void requestPageInfo();
                }}
                onDismiss={closeConcurrentEdit}
              />
            : pageSharedLine && <SharedWithLine share={pageSharedLine} onOpen={() => setSharingOpen(true)} />}
        </div>}

        {/* An archived page is read only, so its review items wait until it is restored. */}
        {onOpenReview && !teamAccess.member && page.status !== "archived" && <NoteReviewNotice key={pageId} page={page}
          onReview={onOpenReview}
          onShowSources={() => void requestPageInfo()}
          disabled={exampleWiki || storedActionPending || canvasSwitchPending || !!editorStatus?.compositionActive}
          basis={{
            actions: basisActions,
            onEditToConfirm: startConfirmEdit,
            onUpdateFromSources: () => { void requestStoredPageAction("redistill"); },
            canUpdateFromSources: canUpdateFromSources && page.status === "active",
            updateFromSourcesDisabled: !canUpdateFromSources || storedActionBlocked || redistillMutation.isPending,
          }}
          codeBasis={{ actions: codeBasisActions, onEditToConfirm: startCodeConfirmEdit }}
        />}

        {projectionIssue && !inventoryPageFilename(page) && <PageProjectionNotice key={`${pageId}:${projectionIssue.expectedVersion}`} pageId={pageId} issue={projectionIssue} disabled={editDirty || saveState.phase !== "idle" || !!editorStatus?.compositionActive} onResolved={onProjectionResolved} />}

        {showAttachedPageNotice && (
          <div
            aria-label={t("pages.composer.attachedNotice", { title: page.title })}
            aria-live="polite"
            className="page-detail-attached-notice"
            role="status"
          >
            <span>{t("pages.composer.attachedNotice", { title: page.title })}</span>
            <button onClick={onDismissAttachedPageNotice} type="button">
              {t("pages.composer.dismissNotice")}
            </button>
          </div>
        )}

        {redistillNotice && (
          <div
            role="status"
            aria-live="polite"
            className="rounded-lg px-3 py-2"
            style={{
              backgroundColor:
                redistillNotice.kind === "error"
                  ? "color-mix(in srgb, var(--mem-signal-red) 8%, transparent)"
                  : redistillNotice.kind === "warning"
                    ? "color-mix(in srgb, var(--mem-signal-amber) 8%, transparent)"
                    : "color-mix(in srgb, var(--mem-signal-green) 8%, transparent)",
              border: "1px solid var(--mem-border)",
              color:
                redistillNotice.kind === "error"
                  ? "var(--mem-signal-red)"
                  : redistillNotice.kind === "warning"
                    ? "var(--mem-accent-amber)"
                    : "var(--mem-text-secondary)",
              fontFamily: "var(--mem-font-body)",
              fontSize: "12px",
              lineHeight: "1.5",
            }}
          >
            {redistillNotice.message}
          </div>
        )}

        {reviewNotice && (
          <div
            role="status"
            aria-live="polite"
            className="rounded-lg px-3 py-2"
            data-testid="page-review-notice"
            style={{
              backgroundColor:
                reviewNotice.kind === "error"
                  ? "color-mix(in srgb, var(--mem-signal-red) 8%, transparent)"
                  : reviewNotice.kind === "warning"
                    ? "color-mix(in srgb, var(--mem-signal-amber) 8%, transparent)"
                    : "color-mix(in srgb, var(--mem-signal-green) 8%, transparent)",
              border: "1px solid var(--mem-border)",
              color:
                reviewNotice.kind === "error"
                  ? "var(--mem-signal-red)"
                  : reviewNotice.kind === "warning"
                    ? "var(--mem-accent-amber)"
                    : "var(--mem-text-secondary)",
              fontFamily: "var(--mem-font-body)",
              fontSize: "12px",
              lineHeight: "1.5",
            }}
          >
            {reviewNotice.message}
            {reviewNotice.offerReload && (
              <button
                className="ml-2 underline"
                onClick={() => {
                  // Clear only once the reload has actually landed. Dropping the
                  // warning first and firing the refetch into the void leaves the
                  // worst state on screen: the same stale text, no warning, and a
                  // Review action that looks ready to approve content the daemon
                  // has already refused once.
                  void (async () => {
                    const reloaded = await refetchPage();
                    if (reloaded.isError) {
                      setReviewNotice({
                        kind: "error",
                        message: t("pageDetail.reviewReloadFailed"),
                        offerReload: true,
                      });
                      return;
                    }
                    setReviewNotice(null);
                  })();
                }}
                type="button"
              >
                {t("pageDetail.reviewReload")}
              </button>
            )}
          </div>
        )}

        {actionError && (
          <div
            aria-live="assertive"
            className="page-detail-action-error"
            role="alert"
          >
            {actionError}
            {deleteGuardEntityId && onEntityClick && (
              <button
                onClick={() => onEntityClick(deleteGuardEntityId)}
                style={{
                  background: "none",
                  border: "none",
                  color: "inherit",
                  cursor: "pointer",
                  font: "inherit",
                  marginLeft: 6,
                  padding: 0,
                  textDecoration: "underline",
                }}
                type="button"
              >
                {t("pageDetail.entityGuardOpen")}
              </button>
            )}
          </div>
        )}

        {/* The text stays mounted behind a look, so an edit in progress is kept. */}
        <div className="page-look-text" hidden={pageLook.shown}>
        {/* A page the person keeps in a Rules folder: the same header as a
            "How I work" page, above their own text. */}
        {!howIWorkPage && page.status === "active" && (
          <RulesFolderPageHead page={page} onOpenPage={(id) => onPageClick?.(id)} />
        )}
        <EmbedPageContext.Provider value={page.id}>
        <PageFiles
          page={page}
          onEdit={cardsEditable ? editMaterialCard : undefined}
          beforeChange={editing ? flushEditor : undefined}
          onOpenCard={openMaterialCard}
          grids={materialGrids}
          textFiles={textFiles}
          renderCards={(markdown) => <ContentRenderer
            content={markdown}
            variant="detail"
            preserveMarkdown
            resolveWikilink={resolveReadingWikilink}
          />}
        >
        {howIWorkPage ? (
          <HowIWorkPage page={page} onOpenPage={(id) => onPageClick?.(id)} titleActionsHost={!pageLook.shown && !hideOuterTitleWhileEditing && !renaming ? howIWorkActionsHost : undefined} />
        ) : editing ? (
          editGate.kind === "unsupported" ? (
            <div className="flex flex-col gap-3">
              <div role="alert" className="page-editor-notice">
                {t("pageDetail.editor.upgradeRequired", {
                  floor: PAGE_EDIT_DAEMON_FLOOR,
                  version:
                    editGate.version ??
                    t("pageDetail.editor.unavailableVersion"),
                })}
              </div>
              <button
                type="button"
                className="page-editor-action self-start"
                onClick={closeEditor}
              >
                {t("pageDetail.editor.cancel")}
              </button>
            </div>
          ) : editGate.kind === "normalize" ? (
            <div className="flex flex-col gap-3">
              <div role="alert" className="page-editor-notice">
                <strong>{t("pageDetail.editor.normalizeTitle")}</strong>
                <div>{t("pageDetail.editor.normalizeDescription")}</div>
              </div>
              <div className="flex items-center gap-2">
                <button
                  type="button"
                  className="page-editor-action"
                  onClick={handleNormalizeAndEdit}
                >
                  {t("pageDetail.editor.normalizeAction")}
                </button>
                <button
                  type="button"
                  className="page-editor-action"
                  onClick={closeEditor}
                >
                  {t("pageDetail.editor.cancel")}
                </button>
              </div>
            </div>
          ) : (
            <div className="page-editor-stack flex flex-col gap-2">
              <div className="page-editor-notices">
                {saveState.phase === "conflict" && (
                  <div role="alert" className="page-editor-notice">
                    <strong>{t("pageDetail.editor.conflictTitle")}</strong>
                    <div>
                      {t(canonicalPage === null
                        ? "pageDetail.editor.failure.notFound"
                        : conflictLatest.kind === "loaded" && conflictLatest.page.status !== "active"
                          ? "pageDetail.editor.conflictArchived"
                          : "pageDetail.editor.conflictBody")}
                      {canSaveMine && ` ${t("pageDetail.editor.conflictSaveMine")}`}
                    </div>
                    {conflictLatest.kind === "loading" && (
                      <div role="status">
                        {t("pageDetail.editor.latestLoading")}
                      </div>
                    )}
                    {conflictLatest.kind === "error" && (
                      <div>{t("pageDetail.editor.latestLoadFailed")}</div>
                    )}
                    {conflictLatest.kind === "loaded" && (
                      <details>
                        <summary>
                          {t("pageDetail.editor.latestSource", {
                            version: conflictLatest.page.version,
                          })}
                        </summary>
                        <pre>{conflictLatest.page.content}</pre>
                      </details>
                    )}
                    <div className="flex flex-wrap items-center gap-2">
                      <button
                        type="button"
                        className="page-editor-action"
                        onClick={handleCopyDraft}
                      >
                        {t("pageDetail.editor.copyDraft")}
                      </button>
                      {conflictLatest.kind === "error" ? (
                        <button
                          type="button"
                          className="page-editor-action"
                          onClick={() => {
                            if (saveStateRef.current.phase === "conflict") {
                              void fetchConflictLatest(
                                saveStateRef.current.pending.operationId,
                              );
                            }
                          }}
                        >
                          {t("pageDetail.editor.retryLatest")}
                        </button>
                      ) : (
                        <button
                          type="button"
                          className="page-editor-action"
                          onClick={handleReloadLatest}
                          disabled={conflictLatest.kind !== "loaded"}
                        >
                          {t("pageDetail.editor.reloadLatest")}
                        </button>
                      )}
                      {canonicalPage === null && (
                        <button
                          type="button"
                          className="page-editor-action"
                          onClick={handleDiscardDeletedDraft}
                        >
                          {t("pageDetail.editor.discard")}
                        </button>
                      )}
                      {canSaveMine && (
                        <button
                          type="button"
                          className="page-editor-action"
                          onClick={() => {
                            void autosave.saveOverLatest();
                            editorRef.current?.focus();
                          }}
                        >
                          {t("pageDetail.editor.saveMine")}
                        </button>
                      )}
                    </div>
                  </div>
                )}
                {saveProblem?.phase === "retryable" && (
                  <div role="alert" className="page-editor-notice">
                    {failureMessage(
                      saveProblem.failure.outcome === "transport"
                        ? "transport"
                        : saveProblem.failure.kind,
                    )}
                    {saveProblem.failure.outcome !== "transport" &&
                      saveProblem.failure.message && (
                        <details>
                          <summary>
                            {t("pageDetail.editor.technicalDetails")}
                          </summary>
                          {saveProblem.failure.message}
                        </details>
                      )}
                    <div className="mt-2 flex flex-wrap items-center gap-2">
                      <button type="button" className="page-editor-action" onClick={() => { void autosave.retry(); editorRef.current?.focus(); }}>
                        {t("pageDetail.editor.retry")}
                      </button>
                      <button type="button" className="page-editor-action" onClick={handleCopyDraft}>
                        {t("pageDetail.editor.copyDraft")}
                      </button>
                    </div>
                  </div>
                )}
                {saveProblem?.phase === "upgrade_required" && (
                  <div role="alert" className="page-editor-notice">
                    {t("pageDetail.editor.upgradeRequired", {
                      floor: saveProblem.requiredFloor,
                      version: saveProblem.reportedVersion,
                    })}
                    <div className="mt-2 flex flex-wrap items-center gap-2">
                      <button type="button" className="page-editor-action" onClick={() => { void autosave.retry(); editorRef.current?.focus(); }}>
                        {t("pageDetail.editor.retry")}
                      </button>
                      <button type="button" className="page-editor-action" onClick={handleCopyDraft}>
                        {t("pageDetail.editor.copyDraft")}
                      </button>
                    </div>
                  </div>
                )}
                {saveProblem?.phase === "failed" && (
                  <div role="alert" className="page-editor-notice">
                    {failureMessage(saveProblem.failure.kind)}
                    {saveProblem.failure.message && (
                      <details>
                        <summary>{t("pageDetail.editor.technicalDetails")}</summary>
                        {saveProblem.failure.message}
                      </details>
                    )}
                    <div className="mt-2 flex flex-wrap items-center gap-2">
                      <button type="button" className="page-editor-action" onClick={() => { void autosave.retry(); editorRef.current?.focus(); }}>
                        {t("pageDetail.editor.retry")}
                      </button>
                      <button type="button" className="page-editor-action" onClick={handleCopyDraft}>
                        {t("pageDetail.editor.copyDraft")}
                      </button>
                    </div>
                  </div>
                )}
                {editValidation && (
                  <div role="alert" className="page-editor-notice">
                    {editValidation}
                  </div>
                )}
              </div>
              {editorSessionId === editorFallbackSessionId && (
                <div role="alert" className="page-editor-notice">
                  <strong>{t("pageDetail.editor.fallbackTitle")}</strong>
                  <div>{t("pageDetail.editor.fallbackBody")}</div>
                </div>
              )}
              <div role="status" aria-live="polite" className="sr-only">
                {saveState.phase === "pending"
                  ? t("pageDetail.editor.saving")
                  : editDirty
                    ? t("pageDetail.editor.unsaved")
                    : t("pageDetail.editor.saved")}
              </div>
              {page.status === "active" && <p
                id="page-markdown-editor-description"
                className="sr-only"
              >
                {t(
                  editorStatus.engine === "native"
                    ? "pageDetail.editor.autosaveDescriptionFallback"
                    : "pageDetail.editor.autosaveDescription",
                  { modifier: editorShortcutModifier },
                )}
              </p>}
              {editorSessionId && (
                <div className={hideOuterTitleWhileEditing ? "page-document-editor page-document-editor--title" : "page-document-editor"}
                  onBlur={(event) => {
                    if (!event.currentTarget.contains(event.relatedTarget as Node | null)) void renameFromTitleLine();
                  }}>
                {hideOuterTitleWhileEditing && <><h1 className="sr-only">{page.title}</h1>{documentTools}</>}
                <MarkdownEditor
                  ref={editorRef}
                  pageLayers={editorPageLayers}
                  materialGrids={materialGrids}
                  textFiles={textFiles}
                  sentenceProposals={editorSentenceProposals}
                  fixNow={!personHere || exampleWiki || page.status !== "active" || autosave.snapshot().readOnly ? null : editorFixNow}
                  pageId={page.id}
                  // Only list items reach an AI tool as rules, and nothing else says so.
                  // What a teammate writes is not one of the person's own rules.
                  placeholder={!isTeamMemberMode() && isRulesFolder(pageFolderPath(page), page.space) ? t("pages.editor.rulePlaceholder") : undefined}
                  aiChangeMarks={editorAiChangeMarks}
                  sentenceAuthorship={editorSentenceAuthorship}
                  initialDocument={editInitialDocument}
                  initialHistory={editInitialHistory}
                  initialSelection={lastSelectionRef.current?.pageId === page.id ? lastSelectionRef.current.selection : initialSelection}
                  onSelectionChange={handleEditorSelection}
                  sessionId={editorSessionId}
                  disabled={storedActionPending || exampleWiki || page.status !== "active" || autosave.snapshot().readOnly}
                  seamless
                  ariaLabel={t("pageDetail.editor.label")}
                  describedBy="page-markdown-editor-description"
                  wikiLinkTargets={editorWikiLinkTargets}
                  linkNotes={linkNotes}
                  onLinkMenuChange={(open) => { if (open) wantLinkList(); }}
                  onLinkBracket={wantLinkList}
                  onLinkPick={pickLink}
                  sourceLinks={sourceLinks}
                  onSavePastedSource={savePastedSource}
                  mountSourceIcon={mountSourceIcon}
                  mountSourceCard={mountSourceCard}
                  referenceContext={editorReferenceContext}
                  onReferenceActivate={(target, anchor) => {
                    if (target.kind === "page") { dismissWikiLinkPreview(); onPageClick?.(target.id); }
                    else if (target.kind === "memory") { dismissWikiLinkPreview(); openSourceMemory(target.id); }
                    else if (target.citation.source_kind === "memory" && (target.sourceMemory || target.citation.historical)) {
                      dismissWikiLinkPreview(); openSourceMemory(target.citation.locator, target.citation);
                    } else showReferencePreview(target, anchor, false);
                  }}
                  onReferencePreview={showReferencePreview}
                  onWikiPageActivate={(targetId, anchor) => {
                    dismissWikiLinkPreview();
                    requestPageSection(targetId, anchor?.dataset.wikiHeading);
                    onPageClick?.(targetId);
                  }}
                  onWikiLinkPreview={showWikiLinkPreview}
                  onWikiLinkPreviewLeave={leaveWikiLinkPreview}
                  onDocumentChange={handleDocumentChange}
                  onSave={saveDocument}
                  onCancel={() => void saveOnEscape()}
                  onStatusChange={(status) => {
                    if (status.ready) onEditorReady?.();
                    handleEditorStatus(
                      editorSessionId,
                      editorSessionEpoch,
                      status,
                    );
                  }}
                  onFallback={(reason) =>
                    handleEditorFallback(
                      editorSessionId,
                      editorSessionEpoch,
                      reason,
                    )
                  }
                />
                <ReferencePreview
                  dataPageLinkPreview
                  request={wikiLinkPreview?.target.kind === "citation" ? {
                    ...wikiLinkPreview,
                    target: { ...wikiLinkPreview.target,
                      sourceMemory: editorReferenceContext.sourceMemories.get(wikiLinkPreview.target.citation.locator) ?? null,
                      sourcesLoading: pageSourcesLoading },
                  } : wikiLinkPreview}
                  citationWriter={wikiLinkPreview?.target.kind === "citation"
                    ? writerByOccurrence.get(wikiLinkPreview.target.citation.occurrence) ?? null
                    : null}
                  onDismiss={dismissWikiLinkPreview}
                  onOpenPage={(targetId) => onPageClick?.(targetId)}
                  onOpenMemory={openSourceMemory}
                  onPointerEnter={() => {
                    if (wikiLinkPreviewLeaveTimerRef.current !== null) window.clearTimeout(wikiLinkPreviewLeaveTimerRef.current);
                    wikiLinkPreviewLeaveTimerRef.current = null;
                  }}
                  onPointerLeave={leaveWikiLinkPreview}
                />
                </div>
              )}
            </div>
          )
        ) : (
          <div>
            <ReferenceNavigationProvider onOpenPage={onPageClick} onOpenMemory={openSourceMemory}>
            <div className={`page-detail-prose${readModeEditable ? " page-detail-prose--editable" : ""}`} data-testid="page-document-reading" onClickCapture={handleContentClick} onClick={editFromReading}
              tabIndex={readModeEditable ? 0 : undefined}
              onKeyDown={(event) => {
                if (event.key !== "Enter" || event.target !== event.currentTarget || !readModeEditable || readModeEditDisabled) return;
                event.preventDefault();
                void beginEditing();
              }}>
              {page.creation_kind === "original" ? (
                <OriginalPageView
                  pageId={page.id}
                  title={page.title}
                  content={processed.content}
                  onOpenMemory={openSourceMemory}
                  onOpenPage={onPageClick}
                  renderMarkdown={(markdown) => (
                    <ContentRenderer content={markdown} variant="detail" renderCitation={renderCitation} />
                  )}
                />
              ) : <>
              {ledeText && (
                <div className="page-detail-lede">
                  {ledeMarkdown ? (
                    <ContentRenderer
                      content={ledeMarkdown}
                      variant="lede"
                      renderCitation={renderCitation}
                    />
                  ) : (
                    <p>{ledeText}</p>
                  )}
                </div>
              )}
              <PageReadingLayers
                content={displayContent}
                length={pageLength}
                onChoose={choosePageLength}
                renderBody={(markdown) => (
                  <ContentRenderer
                    content={markdown}
                    variant="detail"
                    preserveMarkdown={authoredBody}
                    resolveWikilink={authoredBody ? resolveReadingWikilink : undefined}
                    renderCitation={renderCitation}
                  />
                )}
              />
              </>}
            </div>
            </ReferenceNavigationProvider>
          </div>
        )}
        </PageFiles>
        </EmbedPageContext.Provider>
        </div>
      </DetailReadingFrame>

      <div aria-hidden={!canvasWorkspaceExpanded} className="page-detail-canvas-workspace-host" ref={setCanvasWorkspaceHost} />

      <PageInfoDrawer
        docked inspector headerless={!!documentToolsHost}
        keepMounted={!!pdfPreview}
        defaultWidth={pdfPreviewOpen ? 560 : undefined}
        variant={showCanvas ? "canvas" : "info"}
        expanded={canvasWorkspaceExpanded}
        expandedHost={canvasWorkspaceHost}
        onExpandedChange={canvasWorkspaceSupported ? changeCanvasWorkspaceExpanded : undefined}
        returnFocusRef={pdfPreviewOpen ? pdfToggleRef : showCanvas ? canvasToggleRef : infoToggleRef}
        expandLabel={t("pageCanvas.expandWorkspace")}
        restoreLabel={t("pageCanvas.restoreSidebar")}
        open={!sourcePreview && inspectorOpen}
        onClose={closeInspector}
        title={t("pageInspector.label")}
        closeLabel={t("common.close")}
      >
        <div id={`${inspectorId}-panel`} role="region" aria-labelledby={`${inspectorId}-${inspectorTab}`}
          className={`note-inspector-panel${showCanvas ? " note-inspector-panel--canvas" : ""}`}>
          {pdfPreview && <div className="source-document-preview note-inspector-pdf" hidden={!pdfPreviewOpen}>
            <div className="note-inspector-pdf-header"><h3 className="note-info-section-heading" title={pdfPreview.title}>{pdfPreview.title}</h3><SourceLifecycleControl source="file" sourceId={pdfPreview.source_id} space={page.space ?? undefined} /></div>
            <SourceDocumentReader readingSessionKey={readingSessionKey} key={`${pageId}:${pdfPreview.source_id}`} file={pdfPreview} space={page.space ?? undefined} citation={pdfCitation?.pageId === pageId && pdfCitation.sourceId === pdfPreview.source_id ? pdfCitation.citation : undefined} />
          </div>}
          {!pdfPreviewOpen && (showCanvas ? <PageCanvas key={pageId} pageId={pageId} pageTitle={page.title} labelOverrides={labelOverrides}
            onMemoryClick={onMemoryClick} onPageClick={onPageClick} onEntityClick={onEntityClick} onSectionClick={showPageLine} pageEditDirty={editDirty}
            onOpenPageMap={onPageClick ? (id) => { openPageMapOnVisit(queryClient, id, exampleWiki); (onReplacePage ?? onPageClick)(id); } : undefined}
            onShowBigMap={onOpenGraph ? () => onOpenGraph(pageId) : undefined} />
            : <DetailInfoContent className="note-inspector-info">
          {pageHasTwoLengths && <SummaryViewSwitch
            on={pageLength === "short"}
            onChange={(on) => choosePageLength(on ? "short" : "full")}
          />}
          {!web && <InfoAction
            label={t("pageDetail.markPageReviewed")}
            description={reviewSupported ? t("infoActions.reviewPageHint") : reviewUnavailableReason}
            active={cutoverLive && Boolean(page.truth?.human_reviewed)}
            disabled={storedActionBlocked || !reviewSupported}
            pending={reviewMutation.isPending}
            onClick={() => { void requestStoredPageAction("review"); }}
          />}
          <div className="note-info-summary">
          <h3 className="note-info-section-heading">{t("detailInfo.details")}</h3>
          <p className="document-kind-label">{t("knowledgeContext.noteKind")}</p>
            <div className="note-info-dateline">
              {Number.isFinite(Date.parse((page.creation_kind === "source" || page.creation_kind === "imported" || page.creation_kind === "authored" || page.user_edited) ? page.last_modified : page.last_compiled)) && <span className="page-detail-dateline-item">
                {/* "Last distilled" only for a page Wenlan distills from its
                    sources. A page someone wrote (authored, which includes every
                    page created with no sources) or edited by hand was not
                    distilled into its current text; it shows when it last changed. */}
                {page.creation_kind === "source" || page.creation_kind === "imported"
                  || page.creation_kind === "authored" || page.user_edited
                  ? t("pageDetail.dateline.lastUpdated", {
                      time: relativeTimeFromISO(page.last_modified, t),
                    })
                  : t("pageDetail.dateline.lastDistilled", {
                      time: relativeTimeFromISO(page.last_compiled, t),
                    })}
              </span>}
              {basisRefs.length > 0 || codeBasisRefs.length > 0
                ? <span className="page-detail-dateline-item">
                  {basisCountLabel(t, sourceCount, basisRefs.length, codeBasisRefs.length)}
                </span>
                : sourceCount > 0 && <span className="page-detail-dateline-item">
                  {t("pageDetail.dateline.sourceMemories", { count: sourceCount })}
                </span>}
            </div>
            <TeamSentLine pageId={page.id} />
            <AiUpdateLine
              key={page.id}
              pageId={page.id}
              update={lastAiUpdate}
              shown={aiChangesShown}
              onToggleShown={() => setAiChangesShownFor((current) => current === page.id ? null : page.id)}
              removed={removedByAi}
              humanEditedAt={page.human_edited_at}
              time={pageSentences?.last_ai_update
                ? relativeTimeFromISO(new Date(pageSentences.last_ai_update.at * 1000).toISOString(), t)
                : ""}
              disabled={storedActionBlocked || editDirty || saveState.phase !== "idle"}
            />
            <ThisSentence
              key={`${page.id}:${cursorSentence?.hash ?? ""}`}
              pageId={page.id}
              sentence={cursorSentence}
              disabled={storedActionBlocked}
            />
          <div className="flex flex-wrap gap-2">
            {page.stale_reason && <span style={datelineBlocked || page.stale_reason === "source_conflict"
              ? { color: "var(--mem-accent-amber)" }
              : undefined}>
              {page.stale_reason === "source_conflict"
                ? t("pageDetail.dateline.needsReview")
                : page.refresh_blocked_reason === "zotero_selection_changed"
                  ? t("noteReview.sourceSelectionChanged")
                : datelineBlocked
                  ? t("pageDetail.dateline.updateBlocked")
                  : waitsForAiTool(page.refresh_blocked_reason)
                    ? t(`noteReview.${waitingMessage(page.refresh_blocked_reason)}`)
                  : t("noteReview.sourceUpdated")}
            </span>}
            <PageTruthBadges cutoverLive={cutoverLive} truth={page.truth} citations={page.citations} />
          </div>
          </div>
          {/* The daemon refuses to lock an entity shadow page. The switch is
              the page's review lock (UX-WHO-2). */}
          {/* The lock is the owner's: a member sees that the page is locked,
              with no switch. */}
          {page.creation_kind !== "entity" && teamAccess.member && page.review_required === true && <PageLockedNotice />}
          {page.creation_kind !== "entity" && !teamAccess.member && <PageLockSwitch
            locked={page.review_required === true}
            pending={reviewLockPending}
            disabled={storedActionBlocked}
            onChange={(locked) => {
              setActionErrorMessage(null);
              reviewRequiredMutation.mutate({ id: page.id, required: locked });
            }}
          />}
          <div className="note-info-sections">
            {!teamAccess.teamLibrary && <KnowledgeContext standaloneGraph diagramOnly key={pageId} kind="page" id={pageId} title={page.title}
              onOpenGraph={onOpenGraph ? () => onOpenGraph(pageId) : undefined}
              onNavigateMemory={(id) => { setInfoOpen(false); onMemoryClick(id); }}
              onNavigatePage={onPageClick}
              onNavigateEntity={onEntityClick ? (id) => { setInfoOpen(false); onEntityClick(id); } : undefined}
            />}
            {hasRail && (
              <div className="flex flex-col gap-4">
                {pageEntities.length > 0 && (
                  <section className="memory-detail-rail-section">
                    <RailPanelTitle>{t("pageDetail.entities")}</RailPanelTitle>
                    <div className="memory-detail-entity-chip-list">
                      {pageEntities.map((entity) => (
                        <button
                          key={entity.id}
                          type="button"
                          onClick={() => { setInfoOpen(false); onEntityClick?.(entity.id); }}
                          className="memory-detail-entity-chip"
                        >
                          <span className="memory-detail-entity-name">{entity.name}</span>
                          <span className="memory-detail-entity-type">{entity.entity_type}</span>
                        </button>
                      ))}
                    </div>
                  </section>
                )}
                <RelatedPages
                  outbound={outboundLinks}
                  onPageClick={onPageClick}
                  currentPageId={page.id}
                  basis={basisRefs}
                  onMarkBasis={basisEditable ? markBasis : undefined}
                  onUnmarkBasis={basisEditable ? unmarkBasis : undefined}
                />
              </div>
            )}
            <PageInfo
              embedded
              sourceCount={sourceCount}
              selectionImpacts={page.selection_impacts}
              sources={pageSources}
              inbound={inboundLinks}
              revisions={teamAccess.member && revisionsError ? [] : pageRevisionEntries}
              history={teamAccess.member && revisionsError ? undefined : pageRevisions?.history}
              revisionsLoading={revisionsLoading}
              revisionsError={revisionsError && !teamAccess.member}
              onRetryRevisions={() => void refetchRevisions()}
              citations={page.citations}
              citationState={processed.state}
              onMemoryClick={openSourceMemory}
              onPageClick={onPageClick}
              currentPageId={page.id}
              currentSpace={page.space ?? null}
              archived={page.status !== "active"}
              basis={basisRefs}
              onMarkBasis={basisEditable ? markBasis : undefined}
              onUnmarkBasis={basisEditable ? unmarkBasis : undefined}
              codeBasis={codeBasisRefs}
              onUnmarkCodeBasis={teamAccess.member ? undefined : unmarkCodeBasis}
              shares={shares.data}
              openVersion={openLostVersion}
              onOpenedVersion={clearOpenLostVersion}
              sourcesAction={page.status === "active" && canUpdateFromSources && !teamAccess.member ? <button
                className="note-info-sources-action"
                disabled={storedActionBlocked || redistillMutation.isPending}
                aria-busy={redistillMutation.isPending}
                onClick={() => { void requestStoredPageAction("redistill"); }}
                type="button"
              >
                {redistillMutation.isPending
                  ? t("pageDetail.redistillingPage")
                  : t("pageDetail.redistillPage")}
              </button> : undefined}
            />
            <PageSessionSources
              pageId={pageId}
              headingClassName="note-info-section-heading"
              onOpenMemory={(id) => { setInfoOpen(false); onMemoryClick(id); }}
              onOpenPage={onPageClick}
            />
          </div>
            </DetailInfoContent>)}
        </div>
      </PageInfoDrawer>
      {sourcePreview && <SourceDocumentPreview
        key={`${pageId}:${sourcePreview.source_id}`}
        file={sourcePreview}
        space={page.space ?? undefined}
        onClose={() => setSourcePreview(null)}
      />}
      <PageTour
        rootRef={pageDetailRootRef}
        eligible={page.creation_kind === "distilled" && page.status === "active" && !showCanvas}
        newUser={pageTour}
        pageKey={page.id}
      />
    </div>
  );
}
