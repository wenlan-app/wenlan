import { useState, useCallback, useEffect } from "react";
import { useTranslation } from "react-i18next";
import { useQuery, useMutation, useQueryClient } from "@tanstack/react-query";
import {
  listRegisteredSources,
  syncRegisteredSource,
  removeSource,
  openFile,
  getAiMemoryImport,
  startAiMemoryImport,
  type RegisteredSource,
} from "../../../lib/tauri";
import { folderName } from "../../../lib/dateFormat";
import { relativeMs } from "../page/format";
import AddSourceMenu from "./AddSourceMenu";
import AiMemoryDialog from "./AiMemoryDialog";
import { aiToolName, followedAiTools } from "./aiMemoryFollowed";
import ZoteroDisconnectDialog from "./ZoteroDisconnectDialog";
import { FolderImportOrganize } from "./FolderImportOrganize";
import { Button } from "../settings/primitives";
import { isWebBuild } from "../../../web/runtime";

/** `onQuickChats`: where the quick paste of what an AI remembers is offered
 *  under past AI chats, as on home. */
export default function SourcesSection({ onQuickChats }: { onQuickChats?: () => void } = {}) {
  const { t, i18n } = useTranslation();
  const queryClient = useQueryClient();
  const [dialogOpen, setDialogOpen] = useState(false);
  const [confirmRemove, setConfirmRemove] = useState<RegisteredSource | null>(null);
  const [syncingId, setSyncingId] = useState<string | null>(null);
  const [justSyncedId, setJustSyncedId] = useState<string | null>(null);
  const [menuOpenId, setMenuOpenId] = useState<string | null>(null);
  const [aiMemoryOpen, setAiMemoryOpen] = useState(false);
  // A browser cannot show a folder on this computer in Finder or Explorer.
  const canRevealHere = !isWebBuild();

  const { data: sources = [] } = useQuery({
    queryKey: ["registeredSources"],
    queryFn: listRegisteredSources,
    refetchInterval: 10_000,
  });

  // What your AI tools remember is a source too, with its own row here,
  // on or off: the one place to find it, open it and turn it off or on
  // again. It is on by itself; off is only ever the person's (UX-MEM-9).
  // The same status the dialog reads, looked at again while a read runs.
  const aiMemory = useQuery({
    queryKey: ["aiMemoryImport"],
    queryFn: getAiMemoryImport,
    retry: false,
    refetchInterval: (query) => query.state.data?.reading ? 2000 : false,
  });
  const aiFollowed = followedAiTools(aiMemory.data);
  const aiTools = aiFollowed.map((b) => aiToolName(b.tool)).join(t("sourceAccess.aiMemoryListJoin"));
  const aiBroughtIn = aiFollowed.reduce((sum, b) => sum + b.memories, 0);
  const aiOn = aiMemory.data?.import != null;
  const aiHeld = aiMemory.data?.held ?? 0;
  const aiFound = (aiMemory.data?.found ?? []).length > 0;
  // The person turned it off: it stays off until they press Turn on.
  const aiOff = !aiOn && aiMemory.data?.off === true;
  const aiFoundTools = (aiMemory.data?.found ?? []).map((f) => aiToolName(f.tool)).join(t("sourceAccess.aiMemoryListJoin"));
  // Turn on is the dialog's: the person pressing it here is the person.
  const [aiFailure, setAiFailure] = useState<string | null>(null);
  const aiStart = useMutation({
    mutationFn: startAiMemoryImport,
    onMutate: () => setAiFailure(null),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ["aiMemoryImport"] }),
    onError: (error) => setAiFailure(error instanceof Error ? error.message : String(error)),
  });
  const aiLine = aiOn
    ? aiFollowed.length === 0 ? t("sourceAccess.aiMemoryRowNoTool")
      : aiMemory.data?.reading ? t("sourceAccess.aiMemoryRowReading", { tools: aiTools })
      : t("sourceAccess.aiMemoryRowBroughtIn", { tools: aiTools, count: aiBroughtIn })
    : aiOff
      ? !aiFound ? t("sourceAccess.aiMemoryRowNone")
        : !aiMemory.data?.ready ? t("sourceAccess.aiMemoryRowNoModel")
        : aiStart.isPending ? t("sourceAccess.aiMemoryReading")
        : t("sourceAccess.aiMemoryRowOff")
    // Nobody decided: it is on by itself, and says what it waits for.
    : !aiFound ? t("sourceAccess.aiMemoryRowNothingYet")
    : !aiMemory.data?.ready ? t("sourceAccess.aiMemoryRowWaitingModel")
    : t("sourceAccess.aiMemoryRowNotRead", { tools: aiFoundTools });
  const aiButtonClass = "inline-flex items-center gap-1.5 rounded-[var(--mem-radius-sm)] px-3 py-1.5 text-xs font-medium transition-colors border border-[var(--mem-border)] text-[var(--mem-text-secondary)] hover:border-[var(--mem-accent-indigo)] hover:text-[var(--mem-accent-indigo)]";
  const aiRow = aiMemory.data && (
    <div className="rounded-[var(--mem-radius-lg)] border border-[var(--mem-border)] bg-[var(--mem-surface)]" data-testid="sources-ai-memory-row">
      <div className="flex items-center justify-between px-4 py-3">
        <div className="flex-1 min-w-0">
          <span className="block text-sm font-medium text-[var(--mem-text)] truncate">
            {t("sourceAccess.aiMemory")}
          </span>
          <p
            className="mt-0.5"
            role="status"
            style={{
              fontFamily: "var(--mem-font-mono)",
              fontSize: "var(--mem-text-2xs)",
              color: "var(--mem-text-tertiary)",
            }}
          >
            {aiLine}{aiHeld > 0 && t("sourceAccess.aiMemoryRowHeld", { count: aiHeld })}
          </p>
        </div>
        <div className="flex items-center gap-2 ml-3">
          {/* On, also before the first read: one Open for the dialog, where
              Take back, Follow again and Turn off are. Off (the person turned
              it off): Turn on, only when there is something to read and an AI
              to read it with; otherwise the line says why. */}
          {!aiOff ? (
            <button type="button" onClick={() => setAiMemoryOpen(true)} aria-label={t("sourceAccess.aiMemoryOpenLabel")} className={aiButtonClass}>
              {t("sourceAccess.aiMemoryOpen")}
            </button>
          ) : aiFound && aiMemory.data?.ready ? (
            <button type="button" onClick={() => aiStart.mutate()} disabled={aiStart.isPending} aria-label={t("sourceAccess.aiMemoryTurnOnLabel")} className={aiButtonClass}>
              {t("sourceAccess.aiMemoryStart")}
            </button>
          ) : null}
        </div>
      </div>
      {aiFailure && <div role="alert" className="px-4 pb-3 text-xs text-[var(--mem-status-danger-text)]">{t("sourceAccess.aiMemoryFailed")} {aiFailure}</div>}
    </div>
  );


  const syncMutation = useMutation({
    mutationFn: (id: string) => syncRegisteredSource(id),
    onMutate: (id) => setSyncingId(id),
    onSuccess: (_data, id) => {
      setSyncingId(null);
      setJustSyncedId(id);
      setTimeout(() => setJustSyncedId(null), 2000);
      queryClient.invalidateQueries({ queryKey: ["registeredSources"] });
    },
    onError: () => setSyncingId(null),
  });

  const removeMutation = useMutation({
    mutationFn: (id: string) => removeSource(id),
    onSuccess: () => {
      setConfirmRemove(null);
      queryClient.invalidateQueries({ queryKey: ["registeredSources"] });
    },
  });

  const handleReveal = useCallback((path: string) => {
    openFile(path);
    setMenuOpenId(null);
  }, []);

  // Close the kebab menu on outside click or Escape. The listeners are only
  // attached while a menu is open, and the mousedown target is matched against
  // `data-menu-id` on the menu container so clicks on the trigger button
  // itself (which is inside the container) don't close-then-reopen the menu.
  useEffect(() => {
    if (!menuOpenId) return;
    const handleMouseDown = (e: MouseEvent) => {
      const target = e.target as HTMLElement | null;
      if (!target?.closest(`[data-menu-id="${menuOpenId}"]`)) {
        setMenuOpenId(null);
      }
    };
    const handleKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setMenuOpenId(null);
    };
    document.addEventListener("mousedown", handleMouseDown);
    document.addEventListener("keydown", handleKey);
    return () => {
      document.removeEventListener("mousedown", handleMouseDown);
      document.removeEventListener("keydown", handleKey);
    };
  }, [menuOpenId]);

  // Escape closes the Remove-source confirmation dialog. The dialog has its
  // own Cancel button, but keyboard dismiss is the expected pattern for
  // modal dialogs across the app.
  useEffect(() => {
    if (!confirmRemove || confirmRemove.source_type === "zotero") return;
    const handleKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setConfirmRemove(null);
    };
    document.addEventListener("keydown", handleKey);
    return () => document.removeEventListener("keydown", handleKey);
  }, [confirmRemove]);

  return (
    <section className="space-y-3">
      {/* A folder added here finishes like every other import. */}
      <FolderImportOrganize />
      {sources.length === 0 && !aiOn ? (
        <div className="space-y-2">
          <div className="rounded-[var(--mem-radius-lg)] border border-dashed border-[var(--mem-border)] p-8 text-center">
            <p className="text-sm text-[var(--mem-text-secondary)] mb-3">
              {t("settings.sources.empty")}
            </p>
            <Button variant="primary" onClick={() => setDialogOpen(true)}>
              {t("settings.sources.addFirst")}
            </Button>
          </div>
          {aiRow}
        </div>
      ) : (
        <div className="space-y-2">
          {sources.map((source) => {
            const isSyncing = syncingId === source.id;
            const justSynced = justSyncedId === source.id;
            const disconnectPending = source.source_type === "zotero" && source.last_sync_error_detail === "zotero_disconnect_pending";
            const errorCount = source.last_sync_errors ?? 0;
            const hasErrors = errorCount > 0 && !isSyncing && !disconnectPending;
            return (
              <div
                key={source.id}
                className="rounded-[var(--mem-radius-lg)] border border-[var(--mem-border)] bg-[var(--mem-surface)]"
              >
                <div className="flex items-center justify-between px-4 py-3">
                  <div className="flex-1 min-w-0">
                    <div className="flex items-center gap-2">
                      <span className="text-sm font-medium text-[var(--mem-text)] truncate">
                        {disconnectPending ? t("zoteroDisconnect.pendingRowTitle", {space: source.space || t("zoteroDisconnect.pendingSpace")}) : source.source_type === "zotero" ? source.display_name?.trim() || `Zotero ${t("zoteroSource.collection")}` : folderName(source.path)}
                      </span>
                    </div>
                    <p
                      className="mt-0.5"
                      style={{
                        fontFamily: "var(--mem-font-mono)",
                        fontSize: "var(--mem-text-2xs)",
                        color: "var(--mem-text-tertiary)",
                      }}
                    >
                      {disconnectPending ? t("zoteroDisconnect.pendingRow") : isSyncing
                        ? t("sourceContainer.rowSyncing")
                        : `${source.source_type === "obsidian" ? t("sourceAccess.obsidian") : source.source_type === "logseq" ? t("sourceAccess.logseq") : source.source_type === "zotero" ? `Zotero ${t("zoteroSource.collection")}` : source.is_file ? t("sourceContainer.fileType") : t("sourceLibrary.folder")} · ${t("sourceContainer.rowFiles", { count: source.file_count, n: source.file_count.toLocaleString() })} · ${t("sourceContainer.rowMemories", { count: source.memory_count, n: source.memory_count.toLocaleString() })} · ${source.last_sync ? t("sourceContainer.lastSynced", { when: relativeMs(source.last_sync * 1000, i18n.language) }) : t("sourceContainer.neverSynced")}`}
                    </p>
                  </div>

                  <div className="flex items-center gap-2 ml-3">
                    {disconnectPending ? <button type="button" className="page-editor-action" onClick={() => setConfirmRemove(source)}>{t("zoteroDisconnect.finish")}</button> : <button
                      onClick={() => syncMutation.mutate(source.id)}
                      disabled={isSyncing}
                      className={`inline-flex items-center gap-1.5 rounded-[var(--mem-radius-sm)] px-3 py-1.5 text-xs font-medium transition-colors ${
                        justSynced
                          ? "bg-[var(--mem-status-success-bg)] text-[var(--mem-status-success-text)]"
                          : isSyncing
                            ? "bg-[var(--mem-indigo-bg)] text-[var(--mem-accent-indigo)]"
                            : "border border-[var(--mem-border)] text-[var(--mem-text-secondary)] hover:border-[var(--mem-accent-indigo)] hover:text-[var(--mem-accent-indigo)]"
                      }`}
                    >
                      {justSynced ? (
                        <svg
                          className="w-3.5 h-3.5"
                          viewBox="0 0 24 24"
                          fill="none"
                          stroke="currentColor"
                          strokeWidth={1.5}
                          aria-hidden="true"
                        >
                          <path
                            strokeLinecap="round"
                            strokeLinejoin="round"
                            d="M4.5 12.75l6 6 9-13.5"
                          />
                        </svg>
                      ) : (
                        <svg
                          className={`w-3.5 h-3.5${isSyncing ? " animate-spin motion-reduce:animate-none" : ""}`}
                          viewBox="0 0 24 24"
                          fill="none"
                          stroke="currentColor"
                          strokeWidth={1.5}
                          aria-hidden="true"
                        >
                          <path
                            strokeLinecap="round"
                            strokeLinejoin="round"
                            d="M16.023 9.348h4.992V4.356M2.985 19.644v-4.992h4.992m-4.993 0l3.181 3.183a8.25 8.25 0 0013.803-3.7M4.031 9.865a8.25 8.25 0 0113.803-3.7l3.181 3.182m0-4.991v4.99"
                          />
                        </svg>
                      )}
                      {justSynced
                        ? t("settings.sources.synced")
                        : isSyncing
                          ? t("settings.sources.syncing")
                          : t("settings.sources.sync")}
                    </button>}

                    <div className="relative" data-menu-id={source.id}>
                      <button
                        onClick={() =>
                          setMenuOpenId(menuOpenId === source.id ? null : source.id)
                        }
                        className="rounded-[var(--mem-radius-md)] p-1 text-[var(--mem-text-secondary)] hover:bg-[var(--mem-hover-strong)]"
                        aria-label={t("settings.sources.more")}
                        aria-haspopup="menu"
                        aria-expanded={menuOpenId === source.id}
                      >
                        <svg
                          viewBox="0 0 24 24"
                          fill="currentColor"
                          className="w-4 h-4"
                          aria-hidden="true"
                        >
                          <circle cx="5" cy="12" r="1.6" />
                          <circle cx="12" cy="12" r="1.6" />
                          <circle cx="19" cy="12" r="1.6" />
                        </svg>
                      </button>
                      {menuOpenId === source.id && (
                        <div
                          role="menu"
                          className="absolute right-0 top-full mt-1 z-10 w-44 rounded-[var(--mem-radius-md)] border border-[var(--mem-popover-border)] bg-[var(--mem-popover)] shadow-[var(--mem-shadow-overlay)] py-1"
                        >
                          {source.source_type !== "zotero" && canRevealHere && <button
                            role="menuitem"
                            onClick={() => handleReveal(source.path)}
                            className="w-full px-3 py-1.5 text-left text-xs text-[var(--mem-text)] hover:bg-[var(--mem-hover)]"
                          >
                            Reveal in Finder
                          </button>}
                          <button
                            role="menuitem"
                            onClick={() => {
                              setConfirmRemove(source);
                              setMenuOpenId(null);
                            }}
                            className="w-full px-3 py-1.5 text-left text-xs text-[var(--mem-status-danger-text)] hover:bg-[var(--mem-hover)]"
                          >
                            Remove source
                          </button>
                        </div>
                      )}
                    </div>
                  </div>
                </div>

                {hasErrors && (
                  <SourceErrorCallout
                    source={source}
                    errorCount={errorCount}
                    isSyncing={isSyncing}
                    onRetry={() => syncMutation.mutate(source.id)}
                    onReveal={() => handleReveal(source.path)}
                    canReveal={source.source_type !== "zotero" && canRevealHere}
                  />
                )}
              </div>
            );
          })}
          {aiRow}
          <button
            onClick={() => setDialogOpen(true)}
            className="inline-flex w-full items-center justify-center gap-1.5 rounded-[var(--mem-radius-lg)] border border-dashed border-[var(--mem-border)] py-2 text-xs text-[var(--mem-text-tertiary)] hover:border-[var(--mem-accent-indigo)] hover:text-[var(--mem-accent-indigo)] transition-colors"
          >
            <svg
              className="w-3.5 h-3.5"
              viewBox="0 0 24 24"
              fill="none"
              stroke="currentColor"
              strokeWidth={1.5}
              aria-hidden="true"
            >
              <path
                strokeLinecap="round"
                strokeLinejoin="round"
                d="M12 4.5v15m7.5-7.5h-15"
              />
            </svg>
            {t("settings.sources.addSource")}
          </button>
        </div>
      )}

      {/* One way in for every kind of source, Zotero included: the same
          menu the Sources library opens. */}
      {dialogOpen && <AddSourceMenu onQuickChats={onQuickChats} onClose={() => setDialogOpen(false)} />}
      {aiMemoryOpen && <AiMemoryDialog onPaste={onQuickChats} onClose={() => setAiMemoryOpen(false)} />}

      {/* Remove Confirmation Dialog */}
      {confirmRemove?.source_type === "zotero" && <ZoteroDisconnectDialog id={confirmRemove.id} onClose={() => setConfirmRemove(null)} />}
      {confirmRemove && confirmRemove.source_type !== "zotero" && (
        <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/50">
          <div className="w-96 rounded-[var(--mem-radius-lg)] border border-[var(--mem-border)] bg-[var(--mem-surface)] p-6 shadow-[var(--mem-shadow-overlay)]">
            <h3 className="text-sm font-medium text-[var(--mem-text)] mb-2">
              Remove &ldquo;{folderName(confirmRemove.path)}&rdquo;?
            </h3>
            <p className="text-xs text-[var(--mem-text-secondary)] mb-4">
              {confirmRemove.file_count.toLocaleString()} files ·{" "}
              {confirmRemove.memory_count.toLocaleString()} ingested memories will
              remain in your Wenlan library but stop updating.
            </p>
            <div className="flex justify-end gap-2">
              <Button
                variant="secondary"
                size="sm"
                onClick={() => setConfirmRemove(null)}
              >
                Cancel
              </Button>
              <Button
                variant="danger"
                size="sm"
                disabled={removeMutation.isPending}
                onClick={() => removeMutation.mutate(confirmRemove.id)}
              >
                {removeMutation.isPending ? "Removing…" : "Remove source"}
              </Button>
            </div>
          </div>
        </div>
      )}
    </section>
  );
}

// ── Error callout ─────────────────────────────────────────────────────
// Shown below a source row when last_sync_errors > 0. Uses Wenlan's warm
// accent as the left-border signal + a subtle tinted background, with a
// friendly headline, detail message, and two actions (retry + reveal).

interface SourceErrorCalloutProps {
  source: RegisteredSource;
  errorCount: number;
  isSyncing: boolean;
  onRetry: () => void;
  onReveal: () => void;
  canReveal?: boolean;
}

function SourceErrorCallout({
  source,
  errorCount,
  isSyncing,
  onRetry,
  onReveal,
  canReveal = true,
}: SourceErrorCalloutProps) {
  const { t } = useTranslation();
  const isGoogleDrive = source.last_sync_error_detail === "google_drive_offline";
  const headline =
    errorCount === 1
      ? "1 file couldn't be read"
      : `${errorCount.toLocaleString()} files couldn't be read`;
  const detail = isGoogleDrive
    ? "These files are stored online in Google Drive. Right-click the folder in Finder and choose “Available offline” so Wenlan can index them."
    : "Wenlan couldn't open these files. Check that the folder is accessible and not locked by another application, then retry.";

  return (
    <div
      className="border-t border-l-[3px] rounded-b-[var(--mem-radius-lg)] px-4 py-3 flex items-start gap-3"
      style={{
        // Set each side explicitly — using `borderColor` shorthand here
        // would also color the (zero-width) right and bottom sides with
        // --mem-border, which would be wrong if a later change adds widths
        // to those sides.
        borderTopColor: "var(--mem-border)",
        borderLeftColor: "var(--mem-status-warning-text)",
        backgroundColor: "var(--mem-status-warning-bg)",
      }}
    >
      <svg
        className="w-4 h-4 shrink-0 mt-0.5"
        fill="none"
        stroke="currentColor"
        strokeWidth={2}
        viewBox="0 0 24 24"
        style={{ color: "var(--mem-status-warning-text)" }}
        aria-hidden="true"
      >
        <path
          strokeLinecap="round"
          strokeLinejoin="round"
          d="M12 9v2m0 4h.01m-6.938 4h13.856c1.54 0 2.502-1.667 1.732-3L13.732 4c-.77-1.333-2.694-1.333-3.464 0L3.34 16c-.77 1.333.192 3 1.732 3z"
        />
      </svg>
      <div className="flex-1 min-w-0">
        <p
          className="text-xs font-medium mb-1"
          style={{ color: "var(--mem-text)" }}
        >
          {headline}
        </p>
        <p
          className="text-xs leading-relaxed mb-2.5"
          style={{ color: "var(--mem-text-secondary)" }}
        >
          {detail}
        </p>
        <div className="flex items-center gap-2">
          <Button
            variant="secondary"
            size="sm"
            disabled={isSyncing}
            onClick={onRetry}
          >
            {isSyncing ? t("sourceContainer.rowSyncing") : "Retry sync"}
          </Button>
          {canReveal && <Button variant="ghost" size="sm" onClick={onReveal}>
            {t("settings.sources.openInFinder")}
          </Button>}
        </div>
      </div>
    </div>
  );
}
