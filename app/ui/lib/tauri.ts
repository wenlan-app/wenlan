// SPDX-License-Identifier: AGPL-3.0-only
import { invoke as tauriInvoke } from "@tauri-apps/api/core";
import { daemonStartupWait } from "./daemonStartup";
import { exampleWikiActive } from "./exampleWiki/mode";
import { exampleInvoke } from "./exampleWiki/invoke";
import type { FixTool } from "./fixTool";
import { KNOWN_CLIENT_DISPLAY_NAMES, resolveAgentDisplayName } from "./agents";
import type {
  ApplyRepairRequest, PrepareRepairRequest, PrepareCurrentRepairRequest, RepairApplyReceipt, RepairLintQuery,
  RepairLintReport, RepairManifest, RepairOperationStatus, RepairPrepareOperationRequest, RepairPrepareOperationStatus, RepairPlanEntriesPage, RepairPlanEntriesRequest, RepairRecovery,
  RepairPlanRequest, RepairPlanSummary, RepairRuntimeResumeApproval, RepairVerificationReceipt, VerifyRepairRequest,
} from "./repairTypes";
export { daemonMeetsFloor } from "./daemonVersion";

// Every command below goes through here. While a window that opened before the
// daemon answered is waiting for it, daemon calls wait instead of failing
// (./daemonStartup). Otherwise the call is sent synchronously, as before.
// The arguments pass through exactly as given, so a call reads the same to
// Tauri (and to tests that mock it) as it did before this wrapper existed.
function invoke<T>(...call: Parameters<typeof tauriInvoke>): Promise<T> {
  // The example wiki answers from its own data and never reaches the daemon.
  if (exampleWikiActive()) return exampleInvoke<T>(call[0], call[1] as Record<string, unknown> | undefined);
  const wait = daemonStartupWait(call[0]);
  if (wait) return wait.then(() => tauriInvoke<T>(...call));
  return tauriInvoke<T>(...call);
}

export { invoke as invokeDaemonCommand };

export async function repairLint(query: RepairLintQuery): Promise<RepairLintReport> {
  return invoke("repair_lint", { query });
}

export async function repairPrepare(request: PrepareRepairRequest): Promise<RepairManifest> {
  return invoke("repair_prepare", { request });
}

export async function repairPrepareCurrent(request: PrepareCurrentRepairRequest): Promise<RepairManifest> {
  return invoke("repair_prepare_current", { request });
}

export async function repairPrepareOperation(request: RepairPrepareOperationRequest): Promise<RepairPrepareOperationStatus> {
  return invoke("repair_prepare_operation", { request });
}

export async function repairPrepareOperationStatus(request: RepairPrepareOperationRequest): Promise<RepairPrepareOperationStatus> {
  return invoke("repair_prepare_operation_status", { request });
}

export async function repairPrepareOperationCancel(request: RepairPrepareOperationRequest): Promise<RepairPrepareOperationStatus> {
  return invoke("repair_prepare_operation_cancel", { request });
}

export async function repairRecovery(reviewId: string): Promise<RepairRecovery | null> {
  return invoke("repair_recovery", { reviewId });
}

export async function repairValidateManifest(manifest: RepairManifest): Promise<boolean> {
  return invoke("repair_validate_manifest", { manifest });
}

export async function repairApply(request: ApplyRepairRequest): Promise<RepairApplyReceipt> {
  return invoke("repair_apply", { request });
}

/** Observe an exact manifest without retrying its write. */
export async function repairOperationStatus(request: ApplyRepairRequest): Promise<RepairOperationStatus> {
  return invoke("repair_operation_status", { request });
}

/** A cancellation is confirmed only by the returned cancelled state. */
export async function repairCancel(request: ApplyRepairRequest): Promise<RepairOperationStatus> {
  return invoke("repair_cancel", { request });
}

export async function repairVerify(request: VerifyRepairRequest): Promise<RepairVerificationReceipt> {
  return invoke("repair_verify", { request });
}

/**
 * Ask native code to resume normal runtime service after a terminal
 * verification receipt. Native measures process identity and only restarts
 * positively owned services; it resolves once lifecycle handoff has
 * finished. Callers must still confirm normal service (e.g. `getActivity`)
 * before treating the repair as usable — a resolved promise here is not
 * itself proof the daemon answers requests again.
 */
export async function repairResumeRuntime(request: RepairRuntimeResumeApproval): Promise<void> {
  return invoke("repair_resume_runtime", { request });
}

export async function repairPlan(request: RepairPlanRequest): Promise<RepairPlanSummary> {
  return invoke("repair_plan", { request });
}

export async function repairPlanEntries(request: RepairPlanEntriesRequest): Promise<RepairPlanEntriesPage> {
  return invoke("repair_plan_entries", { request });
}

export async function setTrafficLightsVisible(visible: boolean): Promise<void> {
  return invoke("set_traffic_lights_visible", { visible });
}

/** Tell the native global-hotkey guard whether this window has an IME composition in progress. */
export async function setEditorComposing(active: boolean): Promise<void> {
  return invoke("set_editor_composing", { active });
}

export interface SearchResult {
  id: string;
  content: string;
  source: string;
  source_id: string;
  title: string;
  url: string | null;
  chunk_index: number;
  last_modified: number;
  score: number;
  chunk_type?: string;
  language?: string;
  semantic_unit?: string;
  memory_type?: string;
  domain?: string;
  space?: string | null;
  source_agent?: string;
  confidence?: number;
  confirmed?: boolean;
  entity_id?: string;
  entity_name?: string;
  quality?: string;
  is_archived?: boolean;
  is_recap?: boolean;
  structured_fields?: string | null;  // JSON string from Rust
  retrieval_cue?: string | null;
  /** Why a memory is on hold; only the person's own search returns one. */
  on_hold?: string | null;
}

export interface IndexStatus {
  is_running: boolean;
  files_indexed: number;
  files_total: number;
  last_error: string | null;
  sources_connected: string[];
  reranker: RerankerStatus;
  reranker_light: RerankerStatus;
  reranker_mode: string;
  /** Only when the last daily backup failed; missing otherwise. */
  daily_backup?: DailyBackupStatus | null;
}

export interface DailyBackupStatus {
  /** Unix seconds of the newest daily backup, when there is one. */
  last_taken_at?: number | null;
  /** Why the last try made no backup, as the daemon kept it. */
  failure: string;
}

export type RerankerStatus =
  | { state: "disabled" }
  | { state: "active"; model_id: string }
  | { state: "failed"; reason: string };

export interface SourceStatus {
  name: string;
  connected: boolean;
  requires_auth: boolean;
  last_sync: number | null;
  document_count: number;
  error: string | null;
}

type DomainCompat = { domain?: string | null; space?: string | null };

function withDomain<T extends DomainCompat>(item: T): T {
  if (item.domain !== undefined || item.space === undefined) return item;
  return { ...item, domain: item.space };
}

function withDomainArray<T extends DomainCompat>(items: T[]): T[] {
  return items.map(withDomain);
}

export async function search(
  query: string,
  limit?: number,
  sourceFilter?: string,
): Promise<SearchResult[]> {
  const results = await invoke<SearchResult[]>("search", {
    query,
    limit: limit ?? 10,
    sourceFilter: sourceFilter ?? null,
  });
  return withDomainArray(results);
}

export async function getIndexStatus(): Promise<IndexStatus> {
  return invoke("get_index_status");
}

export async function addWatchPath(path: string): Promise<void> {
  return invoke("add_watch_path", { path });
}

export async function removeWatchPath(path: string): Promise<void> {
  return invoke("remove_watch_path", { path });
}

export async function reindex(): Promise<void> {
  return invoke("reindex");
}

export async function listWatchPaths(): Promise<string[]> {
  return invoke("list_watch_paths");
}

export async function connectSource(sourceName: string): Promise<void> {
  return invoke("connect_source", { sourceName });
}

export async function disconnectSource(sourceName: string): Promise<void> {
  return invoke("disconnect_source", { sourceName });
}

export async function syncSource(sourceName: string): Promise<void> {
  return invoke("sync_source", { sourceName });
}

export async function listSources(): Promise<SourceStatus[]> {
  return invoke("list_sources");
}

// ===== Registered Sources =====

export type SourceTypeStr = "obsidian" | "logseq" | "directory" | "okf" | "zotero";
export type SyncStatusStr =
  | "Active"
  | "Paused"
  | { Error: string }
  | { Unavailable: string };

/**
 * Categorized sync error detail string. The Rust side sends this as
 * `Option<String>`, so any string is possible on the wire. The frontend
 * treats these as opaque keys and matches known values for targeted
 * messaging, falling through to a generic message otherwise.
 *
 * Known values (as of this writing): "google_drive_offline", "file_read_errors",
 * "document_enrichment_failed" (the files read fine, the worker gave up on them).
 */
export type SyncErrorDetail = string;

export interface RegisteredSource {
  id: string;
  source_type: SourceTypeStr;
  path: string;
  /** Human-readable source name when supplied by the registration. */
  display_name?: string | null;
  status: SyncStatusStr;
  last_sync: number | null;
  file_count: number;
  memory_count: number;
  last_sync_errors?: number;
  last_sync_error_detail?: SyncErrorDetail | null;
  /** Space new documents land in; set only for okf sources. */
  space?: string | null;
  /** okf sources: queued files not yet prepared after the last sync. */
  queued_files?: number;
  /** okf sources: files not yet handed to the queue after the last sync. */
  waiting_files?: number;
  /** A `directory` source that is one file, not a folder. */
  is_file?: boolean;
}

export interface SyncStats {
  files_found: number;
  ingested: number;
  skipped: number;
  errors: number;
  error_detail?: SyncErrorDetail | null;
  skipped_files?: Array<{ path: string; reason: string }>;
  /** Folder sources only: files left out for their kind or size. */
  left_out?: number;
  /** Queued files not yet prepared after this sync. For a folder, set only
   *  when the sync ran out of time to read them all. */
  queued_files?: number;
  /** okf sources only: files not yet handed to the queue after this sync. */
  waiting_files?: number;
}

export async function listRegisteredSources(): Promise<RegisteredSource[]> {
  return invoke("list_registered_sources");
}

/** `followChanges: false` registers an import-once source: read now and on
 *  Refresh, never by background checks. Omitted means follow changes. */
export async function addSource(
  sourceType: SourceTypeStr,
  path: string,
  followChanges?: boolean,
): Promise<RegisteredSource> {
  return invoke("add_source", followChanges === undefined ? { sourceType, path } : { sourceType, path, followChanges });
}

/** Switch a source between following changes and import-once. */
export async function setSourceFollowChanges(id: string, followChanges: boolean): Promise<RegisteredSource> {
  return invoke("set_source_follow_changes", { id, followChanges });
}

/** Import-once sources are stored as `Paused`, which background checks skip. */
export function sourceFollowsChanges(source: Pick<RegisteredSource, "status">): boolean {
  return source.status !== "Paused";
}

export interface ZoteroDisconnectPreview {
  identity: { registration_id: string; locator: string; server_id: string; space_id: string };
  identity_digest: string; space_name: string; revision: number; canonical_item_ids: string[]; affected_page_ids: string[]; impact_scope_known: boolean; pending_disconnect: boolean; disconnected: boolean;
}
export async function getZoteroDisconnectPreview(id: string): Promise<ZoteroDisconnectPreview> {
  return invoke("get_zotero_disconnect_preview", { id });
}
export async function removeSource(id: string, expectedZoteroPreview?: ZoteroDisconnectPreview): Promise<void> {
  return invoke("remove_source", expectedZoteroPreview ? { id, expectedZoteroPreview } : { id });
}

export async function syncRegisteredSource(id: string): Promise<SyncStats> {
  return invoke("sync_registered_source", { id });
}

/** `reason` of a file that was read, but has no page until an AI model makes one. */
export const PAGE_WAITS_FOR_MODEL = "page_waits_for_model";

export interface UnreadableFile {
  path: string;
  reason: string;
}

/** Files in a source that Wenlan could not read (no text, corrupt), or has no page for yet, by full path. */
export async function listUnreadableFiles(id: string): Promise<UnreadableFile[]> {
  return invoke("list_unreadable_files", { id });
}

export interface ZoteroCollection {
  key: string;
  name: string;
  item_count: number;
}

export interface ZoteroCollectionsResult {
  server_id: string | null;
  collections: ZoteroCollection[];
}

export async function listZoteroCollections(): Promise<ZoteroCollectionsResult> {
  return invoke("list_zotero_collections");
}

export interface ZoteroItemSummary {
  key: string;
  title: string;
  item_type: string;
}
export interface ZoteroItemsResult {
  server_id: string;
  collection_key: string;
  items: ZoteroItemSummary[];
  complete: boolean;
}
export async function listZoteroItems(collectionKey: string, expectedServerId: string): Promise<ZoteroItemsResult> {
  return invoke("list_zotero_items", { collectionKey, expectedServerId });
}

export async function addZoteroSource(
  collectionKey: string,
  expectedServerId: string | null,
  space: string,
  itemKeys?: string[],
): Promise<RegisteredSource> {
  return invoke("add_zotero_source", { collectionKey, expectedServerId, space, itemKeys });
}

/** Read the running daemon's version string from GET /api/health. */
export async function getDaemonVersion(): Promise<string> {
  return invoke("daemon_version");
}

/** Read-only daemon/app version report for the version banner. Never restarts. */
export interface DaemonVersionStatus {
  daemon: string;
  app: string;
  matched: boolean;
  owner: "launchd" | "sidecar" | "unknown";
  program?: string | null;
  /** Retained recovery outcome, including an event emitted before UI startup. */
  restarted?: boolean;
  error?: string | null;
}

/** Outcome of one self-heal attempt, emitted as `daemon://version`. */
export interface DaemonVersionEvent {
  daemon: string;
  app: string;
  matched: boolean;
  restarted: boolean;
  owner: "launchd" | "sidecar" | "unknown";
  error?: string | null;
  program?: string | null;
}

export async function getDaemonVersionStatus(): Promise<DaemonVersionStatus> {
  return invoke("daemon_version_status");
}

/**
 * Restart a mismatched daemon with the startup self-heal branch logic.
 * Resolves with the new health version; rejects with a typed error string
 * for the banner to show inline.
 */
export async function restartDaemon(): Promise<string> {
  return invoke("restart_daemon");
}

export type UploadSkipReason = "format" | "tooBig" | "noText";
export interface UploadOutcome {
  added: string[];
  already: string[];
  skipped: { name: string; reason: UploadSkipReason }[];
  chatExports: string[];
}

/** Stage every picked file (documents and zips) and register the uploads
 *  folder once; the outcome says what came in and what did not, and why. */
export async function uploadSourceFiles(paths: string[]): Promise<UploadOutcome> {
  return invoke("upload_source_files", { paths });
}

/** The folder that files added with "Add your material" are copied into. */
export async function uploadsFolder(): Promise<string> {
  return invoke("uploads_folder");
}

/** Delete one uploaded file and let its text leave the library. Refused for
 *  any file outside the uploads folder. */
export async function deleteUploadedFile(path: string): Promise<void> {
  return invoke("delete_uploaded_file", { path });
}

export interface IndexedFileInfo {
  source: string;
  source_id: string;
  /** Set when a note kept as several stored sections is shown as one row: the stored ids, in reading order. */
  section_ids?: string[];
  title: string;
  url?: string | null;
  summary?: string;
  chunk_count: number;
  last_modified: number;
  processing?: boolean;
  memory_type?: string | null;
  domain?: string | null;
  space?: string | null;
  source_agent?: string | null;
  confidence?: number | null;
  confirmed?: boolean | null;
  pinned?: boolean;
}

export async function listIndexedFiles(space?: string): Promise<IndexedFileInfo[]> {
  const files = space === undefined
    ? await invoke<IndexedFileInfo[]>("list_indexed_files")
    : await invoke<IndexedFileInfo[]>("list_indexed_files", { space });
  return withDomainArray(files);
}

export interface SourceAnnotationPage {
  id: string;
  title: string;
}

export interface SourceAnnotation {
  source: string;
  source_id: string;
  notes: string;
  page_ids: string[];
  version: number;
  updated_at: number;
  pages: SourceAnnotationPage[];
}

export interface UpdateSourceAnnotationRequest {
  source: string;
  source_id: string;
  space?: string;
  expected_version: number;
  notes?: string;
  page_ids?: string[];
}

export async function getSourceAnnotation(
  source: string,
  sourceId: string,
  space?: string,
): Promise<SourceAnnotation> {
  return invoke<SourceAnnotation>("get_source_annotation", {
    source,
    sourceId,
    ...(space === undefined ? {} : { space }),
  });
}

export async function updateSourceAnnotation(
  req: UpdateSourceAnnotationRequest,
): Promise<SourceAnnotation> {
  return invoke<SourceAnnotation>("update_source_annotation", { req });
}

export async function deleteFileChunks(source: string, sourceId: string): Promise<void> {
  return invoke("delete_file_chunks", { source, sourceId });
}

export async function deleteByTimeRange(start: number, end: number): Promise<void> {
  return invoke("delete_by_time_range", { start, end });
}

export async function deleteBulk(items: { source: string; sourceId: string }[]): Promise<void> {
  return invoke("delete_bulk", {
    items: items.map((i) => ({ source: i.source, source_id: i.sourceId })),
  });
}

export async function openFile(url: string): Promise<void> {
  const path = url.startsWith("file://") ? url.slice(7) : url;
  return invoke("open_file", { path });
}

/**
 * Open a search result's target. Unlike {@link openFile}, this does NOT strip
 * a `file://` prefix — `open_search_result` refuses `file:` URLs on purpose,
 * since the value came from a search result and is attacker-influenced (see
 * the Rust command's doc comment). Local files reach it as bare paths, which
 * it checks against an allowlist of indexed document types.
 */
export async function openSearchResult(url: string): Promise<void> {
  return invoke("open_search_result", { url });
}

/** AI tool families with a link that opens a new chat with the question typed
 *  in (never sent). Mirrors `prompt_link` in `app/src/ask_tool.rs`. */
export const PROMPT_LINK_FAMILIES: readonly string[] = ["claude-desktop", "claude-code", "codex", "cursor"];

/** Open a connected AI tool with `prompt` in its composer. Rejects when the
 *  tool has no such link or nothing on this machine opens it. */
export async function openToolWithPrompt(family: string, prompt: string): Promise<void> {
  return invoke("open_tool_with_prompt", { family, prompt });
}

export interface SourceDirEntry {
  name: string;
  isDirectory: boolean;
}

/**
 * List the immediate entries of a directory (for the Sources browser).
 * Reads via the Rust `read_source_dir` command rather than the webview fs
 * plugin, because `fs:default` has no path scope — a registered source's path
 * isn't readable from the webview on a fresh launch. Names only, dotfiles
 * hidden. Sorting is the caller's job.
 */
export async function readSourceDir(path: string): Promise<SourceDirEntry[]> {
  return invoke("read_source_dir", { path });
}

export interface ObsidianVault {
  name: string;
  path: string;
}

/**
 * Read the user's real Obsidian vaults from Obsidian's own vault registry
 * (macOS: `~/Library/Application Support/obsidian/obsidian.json`), most
 * recently opened first. Read in Rust because the webview's `fs:default`
 * scope only covers app-specific directories — it can't reach Obsidian's
 * registry. Never throws: no Obsidian, an unreadable registry, or a vault
 * whose folder is gone all just mean an empty list.
 */
export async function detectObsidianVaults(): Promise<ObsidianVault[]> {
  return invoke("detect_obsidian_vaults");
}

/**
 * Read a text file's full contents for inline preview in the detail pane.
 * Backed by the Rust `read_text_file` command (same reason as readSourceDir:
 * the webview fs plugin is unscoped). Caller must gate to text extensions —
 * the command rejects files over 512 KiB. Named `readSourceText` to avoid
 * colliding with the fs plugin's own `readTextFile`.
 */
export async function readSourceText(path: string): Promise<string> {
  return invoke("read_text_file", { path });
}

export interface ChunkDetail {
  id: string;
  content: string;
  chunk_index: number;
  chunk_type: string | null;
  language: string | null;
}

export async function getChunks(source: string, sourceId: string, space?: string): Promise<ChunkDetail[]> {
  return invoke("get_chunks", space === undefined ? { source, sourceId } : { source, sourceId, space });
}

export async function updateChunk(id: string, content: string): Promise<void> {
  return invoke("update_chunk", { id, content });
}

export interface QuickCaptureRequest {
  title?: string;
  content: string;
  tags?: string[];
  domain?: string;
}

export async function quickCapture(req: QuickCaptureRequest): Promise<number> {
  return invoke("quick_capture", { req });
}

export async function clipboardWrite(text: string): Promise<void> {
  const { writeText } = await import("tauri-plugin-clipboard-x-api");
  await writeText(text);
}

export interface IngestWebpageRequest {
  url: string;
  title: string;
  content: string;
  metadata?: Record<string, string> | null;
  create_only?: boolean;
  /** Destination Space; omitted uses the default Space. */
  space?: string | null;
}

export interface IngestResponse {
  chunks_created: number;
  document_id: string;
}

export async function ingestWebpage(req: IngestWebpageRequest): Promise<IngestResponse> {
  return invoke("ingest_webpage", { req });
}

/** A public page's title and text, read by the daemon and not saved. */
export interface FetchWebpageResponse {
  url: string;
  final_url: string;
  title: string;
  content: string;
  content_type: string;
  extraction: "html_semantic" | "html_body" | "plain_text" | "html_metadata";
  /** The text the page gives link previews, when it has one. */
  description?: string | null;
  /** Who made the page, such as an article's byline or a video's channel. */
  author?: string | null;
  untrusted: boolean;
}

export async function fetchWebpage(url: string): Promise<FetchWebpageResponse> {
  return invoke("fetch_webpage", { url });
}

export async function getApiKey(): Promise<string | null> {
  return invoke("get_api_key");
}

export async function setApiKey(key: string): Promise<void> {
  return invoke("set_api_key", { key });
}

export async function getModelChoice(): Promise<[string | null, string | null]> {
  return invoke("get_model_choice");
}

// The daemon config endpoint is patch-based: null preserves the current value.
export async function setModelChoice(
  routineModel: string | null,
  synthesisModel: string | null
): Promise<void> {
  return invoke("set_model_choice", { routineModel, synthesisModel });
}

// ── Resolved routing (daemon ≥ PR #357) ──────────────────────────────────
// Feature detection: getResolvedRouting() resolves to null on a daemon that
// predates the endpoint (the live 0.13.2 daemon) — callers render LEGACY mode.
// Never contains key material.

/** How one job resolves. `mode`: "pinned" | "pinned_unavailable" | "auto".
 *  `source` (everyday): "anthropic"|"external"|"on_device"|"basic";
 *  (synthesis): "anthropic"|"external"|"on_device"|"none". `pin`: the raw
 *  configured source pin, or `null` when unpinned — distinct from `source`
 *  (the RESOLVED source): on a `pinned_unavailable` result the two differ,
 *  letting the app say "Pinned to X — using Y". */
export interface JobRoute {
  source: string;
  model: string | null;
  mode: string;
  pin: string | null;
}

export interface ResolvedRouting {
  everyday: JobRoute;
  synthesis: JobRoute;
  pool: {
    anthropic: { configured: boolean; everyday_model: string | null; synthesis_model: string | null };
    external: { endpoint: string; model: string } | null;
    on_device: { selected: string | null; loaded: boolean } | null;
  };
}

/** Resolved per-job routing, or null when the daemon lacks the endpoint (404).
 *  A null return is the signal to render source pins read-only (LEGACY mode). */
export async function getResolvedRouting(): Promise<ResolvedRouting | null> {
  return invoke("get_resolved_routing");
}

// Patch-based like setModelChoice: null leaves a pin untouched, "" clears it, a
// source name pins. Only call once getResolvedRouting() returned non-null.
//
// onlyIfUnset makes a fill-the-blanks write atomic on the daemon: a named pin
// lands only on a job that holds none. Pass it whenever the pins being sent came
// from an earlier routing read, so a pin the user chose since that read wins.
// Leave it off for a choice the user just made, because that one must overwrite.
//
// The key is omitted when false, so every call that predates the flag puts the
// same arguments on the wire as before. This mirrors the Rust side, which adds
// only_if_unset to the daemon request body only when it is true.
export async function setSourcePin(
  everydaySource: string | null,
  synthesisSource: string | null,
  onlyIfUnset = false
): Promise<void> {
  const args: Record<string, unknown> = { everydaySource, synthesisSource };
  if (onlyIfUnset) args.onlyIfUnset = true;
  return invoke("set_source_pin", args);
}

/** Explicit automatic-AI preference. An older daemon without the field keeps
 * its legacy behavior; the daemon distinguishes that from a new Off install. */
export async function getBackgroundAiEnabled(): Promise<boolean> {
  return invoke("get_background_ai_enabled");
}

export async function setBackgroundAiEnabled(enabled: boolean): Promise<void> {
  return invoke("set_background_ai_enabled", { enabled });
}

/** Whether Claude Code and Codex conversations keep the pages up to date while
 * no background AI does (UX-HAND-9). Null from a daemon older than that. */
export async function getPagesInChat(): Promise<boolean | null> {
  return invoke("get_pages_in_chat");
}

export async function setPagesInChat(on: boolean): Promise<void> {
  return invoke("set_pages_in_chat", { on });
}

/** The same beside a background AI that may not correct sentences, off at
 * first (UX-HAND-10). */
export async function getPagesInChatBesideModel(): Promise<boolean | null> {
  return invoke("get_pages_in_chat_beside_model");
}

export async function setPagesInChatBesideModel(on: boolean): Promise<void> {
  return invoke("set_pages_in_chat_beside_model", { on });
}

/** Each Space's pages in a folder of its own. `null` = not asked yet. */
export async function getSpaceFolders(): Promise<boolean | null> {
  return invoke("get_space_folders");
}

export async function setSpaceFolders(on: boolean): Promise<void> {
  return invoke("set_space_folders", { on });
}

/** The app's language; what Wenlan writes about conversations follows it. */
export async function setUiLanguage(language: string): Promise<void> {
  return invoke("set_ui_language", { language });
}

export interface SystemInfo {
  total_ram_gb: number;
  available_ram_gb: number;
  has_metal: boolean;
  has_cuda: boolean;
  os: string;
  arch: string;
  recommended_builtin: string;
}

export async function getSystemInfo(): Promise<SystemInfo> {
  return invoke("get_system_info");
}

export async function getExternalLlm(): Promise<[string | null, string | null]> {
  return invoke("get_external_llm");
}

// The daemon config endpoint is patch-based: null endpoint/model preserves the
// current value. apiKey tri-state (spec §7.2): undefined/null = preserve stored
// key, "" = clear, non-empty = replace. Only pass a key when
// useDaemonVersion().supportsExternalKey — 0.12 daemons must never see it.
export async function setExternalLlm(
  endpoint: string | null,
  model: string | null,
  apiKey?: string | null
): Promise<void> {
  return invoke("set_external_llm", { endpoint, model, apiKey: apiKey ?? null });
}

export interface TestLlmResponse {
  response: string;
}

export async function testExternalLlm(
  endpoint: string,
  model: string,
  apiKey?: string | null
): Promise<TestLlmResponse> {
  return invoke("test_external_llm", { endpoint, model, apiKey: apiKey ?? null });
}

/** True when the daemon (≥ 0.13) has a stored external-provider API key.
 *  Always false on 0.12. The key value itself is never readable. */
export async function getExternalLlmKeyConfigured(): Promise<boolean> {
  return invoke("get_external_llm_key_configured");
}

/** Model auto-discovery: GET {endpoint}/models (OpenAI `{data:[{id}]}` shape),
 *  Bearer auth when a key is given, 5s timeout. Spec §1. */
export async function listExternalModels(
  endpoint: string,
  apiKey?: string | null
): Promise<string[]> {
  return invoke("list_external_models", { endpoint, apiKey: apiKey ?? null });
}

export interface OnDeviceModelEntry {
  id: string;
  display_name: string;
  param_count: string;
  ram_required_gb: number;
  file_size_gb: number;
  cached: boolean;
  /// Runs on this computer. Older daemons omit it; read missing as true.
  fits?: boolean;
  /// Runs at least partly on the CPU here, so it may be slow.
  may_be_slow?: boolean;
  /// Not downloaded and the disk has too little free space for it.
  no_disk_space?: boolean;
  /// Offered before "Show all" (at most three).
  shortlisted?: boolean;
}

export interface OnDeviceModelResponse {
  /// ID of the model currently loaded in the daemon (if any).
  loaded: string | null;
  /// ID the user has selected in config (may differ from loaded).
  selected: string | null;
  /// All available models with per-model cache state.
  models: OnDeviceModelEntry[];
  /// Total memory of this computer in GB; missing when unreadable.
  total_ram_gb?: number | null;
}

export async function getOnDeviceModel(): Promise<OnDeviceModelResponse> {
  return invoke("get_on_device_model");
}

/// Triggers download + hot-load. Long-running (minutes for 2.7GB).
export async function downloadOnDeviceModel(modelId: string): Promise<void> {
  return invoke("download_on_device_model", { modelId });
}

/** Bytes downloaded so far for an in-flight on-device model download, read
 *  from the hf-hub cache's in-progress `.part` file. `null` when no download
 *  is in progress. There is no reliable total to compare this against — see
 *  callers for how the estimated file size is used only as a rough, always
 *  under-run, denominator. */
export async function onDeviceModelDownloadBytes(): Promise<number | null> {
  return invoke("on_device_model_download_bytes");
}

export interface ActivitySummary {
  id: string;
  started_at: number;
  ended_at: number;
  is_live: boolean;
  app_names: string[];
}

export async function listActivities(): Promise<ActivitySummary[]> {
  return invoke("list_activities");
}

export async function rebuildActivities(): Promise<number> {
  return invoke("rebuild_activities");
}

export type CaptureStats = Record<string, number>;

export async function getCaptureStats(): Promise<CaptureStats> {
  return invoke("get_capture_stats");
}

// ── Activity status (daemon ≥ activity route; GET /api/activity) ───────────
// Field names and enum string values mirror wenlan_types::activity exactly.

// "unknown" is a word from a daemon newer than this app: the app's Rust client
// reads any unrecognized value in these enums as it rather than failing the
// read. activitySentence.ts narrows each one to the words this build knows.
export type ActivityState =
  | "up_to_date"
  | "off"
  | "organizing"
  | "waiting_for_idle"
  | "blocked"
  | "unknown";
export type ActivityAssetKind = "memories" | "entities" | "pages" | "unknown";
export type ActivityStepName =
  | "store"
  | "embed"
  | "summarize"
  | "link"
  | "detect"
  | "confirm"
  | "write"
  | "unknown";
export type ActivityStepState = "idle" | "running" | "blocked" | "unknown";
export type ActivityJob = "everyday" | "synthesis" | "unknown";
export type ActivityLane =
  | "on_device"
  | "external"
  | "anthropic"
  | "basic"
  | "none"
  | "unknown";

export interface ActivityRoute {
  job: ActivityJob;
  lane: ActivityLane;
  model: string | null;
  mode: string;
  available: boolean;
}

export interface ActivityStep {
  name: ActivityStepName;
  state: ActivityStepState;
  done: number;
  total: number;
  failed: number;
  job: ActivityJob | null;
}

export interface ActivityAssetStatus {
  kind: ActivityAssetKind;
  state: ActivityStepState;
  done: number;
  total: number;
  blocked: number;
  steps: ActivityStep[];
}

/** Open refinement rows for one action and status, verbatim labels. */
export interface ActivityRefinementGroup {
  action: string;
  status: string;
  count: number;
}

/** Open refinement suggestions. Reported only: never part of `state`. */
export interface ActivityRefinement {
  ready_for_review: number;
  not_ready: number;
  /** Housekeeping found and not applied; Activity lists it, Review does not. */
  found_not_applied: number;
  groups: ActivityRefinementGroup[];
}

export interface ActivityResponse {
  state: ActivityState;
  last_activity_at: number | null;
  assets: ActivityAssetStatus[];
  everyday: ActivityRoute;
  synthesis: ActivityRoute;
  refinement: ActivityRefinement;
  /** No page changed for a day while saved items wait. `since` in Unix seconds. */
  pages_stalled?: { since: number; waiting: number; failed?: number } | null;
}

/** `/api/activity` as sent: a daemon from before `refinement` omits it. */
type ActivityWire = Omit<ActivityResponse, "refinement"> & {
  refinement?: Omit<ActivityRefinement, "found_not_applied"> & { found_not_applied?: number };
};

export async function getActivity(): Promise<ActivityResponse> {
  // A flat generic keeps `get_activity` visible to the command scanners in
  // reviewCommandContract.test.ts and tooling/preview/mocks/live-invoke.test.ts.
  const response = await invoke<ActivityWire>("get_activity");
  // The browser preview proxies the daemon's raw JSON, so a daemon from
  // before `refinement` existed sends none. The app's Rust client already
  // fills zeros through its serde default.
  return {
    ...response,
    refinement: {
      ...(response.refinement ?? { ready_for_review: 0, not_ready: 0, groups: [] }),
      // A daemon from before housekeeping moved out of Review omits it.
      found_not_applied: response.refinement?.found_not_applied ?? 0,
    },
  };
}

// ── Tags ────────────────────────────────────────────────────────────────

export interface TagData {
  tags: string[];
  document_tags: Record<string, string[]>;
  categories: string[];
  document_categories: Record<string, string>;
}

// ── Spaces ──────────────────────────────────────────────────────────────

export interface Space {
  id: string;
  name: string;
  description: string | null;
  suggested: boolean;
  starred: boolean;
  sort_order: number;
  memory_count: number;
  entity_count: number;
  created_at: number;
  updated_at: number;
}

export async function listAllTags(): Promise<TagData> {
  return invoke("list_all_tags");
}

export async function setDocumentTags(
  source: string,
  sourceId: string,
  tags: string[],
): Promise<string[]> {
  return invoke("set_document_tags", { source, sourceId, tags });
}

/** Atomically add or remove one tag without replacing concurrently edited tags. */
export async function patchDocumentTag(
  source: string,
  sourceId: string,
  tag: string,
  action: "add" | "remove",
): Promise<void> {
  return invoke("patch_document_tag", { source, sourceId, tag, action });
}

export async function deleteTag(name: string): Promise<void> {
  return invoke("delete_tag", { name });
}

export async function suggestTags(
  source: string,
  sourceId: string,
  lastModified: number,
): Promise<string[]> {
  return invoke("suggest_tags", { source, sourceId, lastModified });
}

export async function listSpaces(): Promise<Space[]> {
  return invoke("list_spaces");
}

// ── AI tools follow how you work ─────────────────────────────────────

export type SkillLineKind = "rule" | "decision" | "pitfall";

export interface SkillLine {
  id: string;
  kind: SkillLineKind;
  text: string;
  source_page_id: string;
  source_page_title: string;
  source_revision: number;
  source_revision_at: number;
  source_quote: string;
  person_edited?: boolean;
  /** Holds for any project: AI tools read it in every Space (UX-SKILL-5). */
  general?: boolean;
  /** The person wrote this line themselves; it counts at once (UX-SKILL-10). */
  hand_written?: boolean;
  /** The person asked for this rule to be saved (UX-SKILL-14): the name of
   *  the AI tool it was saved from, or `SAVED_FROM_TERMINAL`. Never shown as
   *  written by the person. */
  saved_from?: string | null;
  /** `saved_from` as its parts, so it can be said in the app's language:
   *  the terminal, an AI tool by name, an AI tool whose own name reads as
   *  the terminal, the person or Wenlan (shown in quotes), or an AI tool
   *  with no usable name. Absent from an older daemon. */
  saved_by?: { kind: SavedByKind; name?: string | null } | null;
}

export type SavedByKind = "terminal" | "tool" | "self_named" | "unnamed";

/** `SkillLine.saved_from` for a rule saved with the `wenlan` command. */
export const SAVED_FROM_TERMINAL = "terminal";
/** The writer a page's history names when the person pressed Remove on a
 *  saved rule in the app (`wenlan_types::RULE_REMOVED_IN_APP`). */
export const RULE_REMOVED_IN_APP = "wenlan-app";

/** `waiting`: the page is locked, so the removal waits as a card. */
export interface RemoveSavedRuleResponse {
  status: "saved" | "removed" | "waiting";
  id: string;
  page_id: string;
  page_title: string;
  revision_card_id?: string | null;
  message: string;
}

/** `file`: Wenlan keeps the rules in a file the tool always reads. `mcp`:
 *  the tool gets them only when it asks Wenlan. */
export type RulesDeliveryMethod = "file" | "mcp";
export type RulesDeliveryState =
  | "delivered" | "covered_by_another_file" | "folder_missing" | "over_limit"
  | "setting_off" | "isolated_run" | "not_connected" | "no_rules" | "out_of_date"
  | "blocked" | "on_request";

/** Where one AI tool stands with the rules used in every Space
 *  (UX-SKILL-8). It says what Wenlan wrote, never whether the AI follows it. */
export interface ToolRulesDelivery {
  id: string;
  display_name: string;
  connected: boolean;
  method: RulesDeliveryMethod;
  state: RulesDeliveryState;
  blocked_reason?: string | null;
  /** When Wenlan last wrote its part, unix seconds; only when delivered. */
  delivered_at?: number | null;
  rule_count: number;
}

export interface SpaceRulesSuggestion {
  space_id: string;
  space_name: string;
  lines: SkillLine[];
}

export interface SpaceRulesActionResponse {
  space_id: string;
  status: string;
  rules_page_id?: string | null;
  undo_available: boolean;
}

export interface SkillsRefreshResponse {
  spaces_considered: number;
  spaces_unchanged: number;
  spaces_updated: number;
  suggestions: number;
  failures: number;
  model_calls: number;
}

export interface SkillSuggestion {
  id: string;
  skill: string;
  old_line: string;
  new_line: string;
  reason: string;
  source_rule_id: string;
  source_page: string;
  /** The person made this change, and can still undo it. */
  applied?: boolean;
}

export interface SkillSuggestionActionResponse {
  suggestion: SkillSuggestion;
  applied: boolean;
  undo_available: boolean;
}

export interface SkillBorrowRecord {
  at: number;
  tool: string;
  space_id: string;
  page_title: string;
  rule_id: string;
  self_report?: "changed_plan" | null;
}

/** The one Settings switch for how-I-work rules (UX-SKILL-1). */
export async function setSkillsFromLibraryEnabled(on: boolean): Promise<void> {
  return invoke("set_skills_from_library", { on });
}

export async function skillsFromLibraryEnabled(): Promise<boolean> {
  return invoke("get_skills_from_library_enabled");
}

/** The Settings switch "Learn from the week" (UX-SKILL-54). On by default. */
export async function setWeeklyRulesEnabled(on: boolean): Promise<void> {
  return invoke("set_weekly_rules", { on });
}

export async function weeklyRulesEnabled(): Promise<boolean> {
  return invoke("get_weekly_rules_enabled");
}

export async function listSpaceRulesSuggestions(): Promise<SpaceRulesSuggestion[]> {
  return invoke("list_space_rules_suggestions");
}

/** `thisSpaceOnly` = the "other Spaces too" box was cleared (UX-SKILL-1). */
export async function acceptSpaceRules(spaceId: string, thisSpaceOnly = false): Promise<SpaceRulesActionResponse> {
  return invoke("accept_space_rules", { spaceId, thisSpaceOnly });
}

/** `thisSpaceOnly` = the "other Spaces too" box was cleared (UX-SKILL-1). */
export async function declineSpaceRules(spaceId: string, thisSpaceOnly = false): Promise<SpaceRulesActionResponse> {
  return invoke("decline_space_rules", { spaceId, thisSpaceOnly });
}

export async function refreshSkills(): Promise<SkillsRefreshResponse> {
  return invoke("refresh_skills");
}

export async function undoSpaceRules(spaceId: string): Promise<SpaceRulesActionResponse> {
  return invoke("undo_space_rules", { spaceId });
}

/** Tool by tool, whether the rules used in every Space reached it. */
/** The rules AI tools are told in one Space (or, with no Space, in every
 *  Space), as the daemon decides them: each line says the page it is on,
 *  whether the person wrote it, and whether it holds for every Space. */
export interface SpaceRulesResponse {
  space_id: string;
  space_name: string;
  rules_page_id?: string | null;
  lines: SkillLine[];
  /** The pages that keep the rules the person asked to be saved, by id,
   *  whatever they are titled now (UX-SKILL-14). The daemon's ledger says
   *  which they are; a page's title never does. */
  saved_rules_page_ids?: string[];
}

/** Read as the person: the daemon records only an AI tool's read. */
export async function getSpaceRules(space: string | null): Promise<SpaceRulesResponse> {
  const response = await invoke<Partial<SpaceRulesResponse> | null>("get_space_rules", { space: space?.trim() || null });
  return { space_id: response?.space_id ?? "", space_name: response?.space_name ?? "", rules_page_id: response?.rules_page_id ?? null, lines: response?.lines ?? [], saved_rules_page_ids: response?.saved_rules_page_ids ?? [] };
}

/** The person presses Remove on a rule they had asked to be saved
 *  (UX-SKILL-14). Sent as the person, with no quoted words: the press is
 *  the ask. AI tools are no longer told the rule; the page's history keeps it. */
export async function removeSavedRule(id: string): Promise<RemoveSavedRuleResponse> {
  return invoke("remove_saved_rule", { id });
}

export async function getRulesDelivery(): Promise<ToolRulesDelivery[]> {
  const response = await invoke<{ tools?: ToolRulesDelivery[] } | null>("get_rules_delivery");
  return response?.tools ?? [];
}

export type PullbackAction = "tool_only" | "all_tools" | "dismiss" | "revert";

export interface RulesSetupNotice {
  // The daemon can add codes before the app learns their localized copy.
  code: string;
  tools?: string[];
  /** The folder the notice is about, when the person has to find it. */
  path?: string;
}

export interface PullbackCard {
  id: string;
  kind: "scope" | "conflict";
  files: string[];
  diff: string;
  reason: string;
  reason_code?: string;
  diff_codes?: string[];
  /** Files that leave Wenlan's care if the change is kept in their tool: they
   *  no longer hold the shared rules (UX-SKILL-37). */
  leaves_shared?: string[];
  /** Files whose change, used in all tools, would remove every shared rule. */
  empties_shared?: string[];
  /** Files whose change edits a shared rule and the tool's own lines at once;
   *  their card offers no "Use in all tools". */
  changes_own_lines?: string[];
  /** Files on this card that their tool deleted: gone, not emptied or cut. */
  removed?: string[];
  /** Files whose command or subagent no other tool holds or would get: the
   *  card offers only keeping the deletion or putting it back. */
  only_in_its_tool?: string[];
}

export interface PullbackDecision {
  id: string;
  action: PullbackAction;
  file?: string;
}

export interface PullbackPreview {
  diff: string;
  plan: string;
  plan_codes?: RulesSetupNotice[];
  diff_codes?: string[];
}

export interface RulesSetupTool {
  id: string;
  name: string;
}

export interface RulesSetupStatus {
  enabled: boolean;
  adopted: boolean;
  bring_in_undo_id?: string;
  can_adopt: boolean;
  can_restore: boolean;
  in_sync: boolean;
  /** A sync would change something for a reason other than a held or blocked
   *  file. `in_sync` is also false while any file is held; this is not. */
  sync_needed?: boolean;
  proposals: PullbackCard[];
  review_tools: Record<string, RulesSetupTool>;
  last_checked_at?: number;
  tools?: RulesToolStatus[];
  mcp_key_notices?: string[];
  rule_import_finished?: boolean;
  /** Whole-setup states, such as saved rules that can't be read. */
  notice_codes?: RulesSetupNotice[];
}

export interface RulesToolStatus extends RulesSetupTool {
  state: "up_to_date" | "needs_review" | "not_managed";
  counts: Record<"rules" | "skills" | "commands" | "subagents" | "mcp", number>;
  /** Why the tool needs review, such as `rule_file_linked` (UX-SKILL-30), or
   *  `rule_file_own_version` for a tool that keeps its own file (UX-SKILL-37). */
  reason_code?: string;
}

export interface RulesSetupChange {
  path: string;
  added: number;
  removed: number;
  diff: string;
  tool?: RulesSetupTool;
  notice_codes?: string[];
  text_diff?: { kind: "file_text" } | { kind: "extracted"; diff: string };
}

export interface RulesSettingsPlan {
  token: string;
  files: RulesSetupChange[];
  notice?: string;
}

export interface RulesAdoptionPlan {
  token: string;
  files: RulesSetupChange[];
  rule_sources?: string[];
  settings?: RulesSettingsPlan;
  notes?: string[];
  note_codes?: RulesSetupNotice[];
  tools?: { name: string; rule_files: number; skills: number; other_files: number }[];
  skipped_files?: string[];
  skipped_tools?: string[];
  skipped_tool_codes?: RulesSetupNotice[];
  /** Pointed files brought in as rules read when needed; `path` is their `files` row. */
  read_when_needed?: { name: string; when: string; text: string; path: string }[];
  skills: ({
    path: string;
    tool?: RulesSetupTool;
    reason_code?: string;
    byte_copy_reason?: string;
    byte_copy_reason_code?: string;
  } & (
    | { outcome: "tracked_upstream"; upstream: SkillUpstream }
    | { outcome: "plain_copy" }
    | { outcome: "skipped"; reason: string }
  ))[];
}

type SkillUpstream =
  | { kind: "github"; repository: string; directory: string; revision?: string; checkout?: string }
  | { kind: "npm"; package: string; version: string; directory: string };

export interface AdoptedSkillUpdate {
  name: string;
  upstream: SkillUpstream;
  status: { state: "current" } | { state: "available"; revision: string } | { state: "unavailable"; reason: string };
}

export type SavedSkillScope = { kind: "shared" } | { kind: "tool"; tool: string };
/** One text of a skill whose copies differ, in the words only it has (UX-SKILL-53). */
export interface SkillWording {
  tools: string[];
  says?: string[];
  /** Set when `says` is empty: the sentences this text does without. */
  lacks?: string[];
  more?: number;
  other_files?: string[];
}

export interface RulesSkillProposal {
  id: string;
  name: string;
  origin: { kind: "agent"; agent: string } | { kind: "tool" | "delivery"; tool: string };
  scope: SavedSkillScope;
  /** `diff`: the whole change against Wenlan's current file; absent for a new file. */
  files: { path: string; text: string | null; cut?: boolean; diff?: string | null }[];
  changes?: { removed: string[]; oversized?: unknown[]; permissions?: unknown[] };
  /** Wenlan's own copy changed after the suggesting app last read it. */
  base_changed?: boolean;
  /** Wenlan's newer lines and the app's edit touch the same lines: the change replaces Wenlan's newer lines. */
  base_conflict?: boolean;
  /** The AI tools the skill reaches once accepted. */
  reaches_tools?: string[];
  /** Other AI tools that saved a different version while this one waits (UX-SKILL-50). */
  also_saved_by?: string[];
  /** Other tools whose own copy holds exactly this change: one card covers them (UX-SKILL-53). */
  same_in?: string[];
  /** Those other versions, each as its own change; leaving the card out brings the newest up. */
  other_versions?: RulesSkillProposal[];
  /** A web AI app suggested it, not a tool on this computer. */
  from_web?: boolean;
  /** Why an AI tool's save asks instead of going on by itself: the check that stopped it (UX-SKILL-50). */
  hold?: RulesSkillHold;
  /** Several tools keep their own, different copy of this new skill: one card, the newest copy as its text (UX-SKILL-53). */
  twin?: { newer: string; older: string[]; wordings?: SkillWording[]; /** The wordings say every difference. */ all_said?: boolean };
}

export type RulesSkillHold = "runs_command" | "looks_like_key" | "hidden_text" | "file_added_or_removed" | "other_version"
  | "undone_before" | "left_out_other" | "no_save_time" | "skill_changed"
  | "under_review" | "from_author" | "tool_has_own_version" | "tool_never_had_it"
  | "tool_copy_missing" | "listens_beyond_computer" | "delivery_failed";

/** A tool a rule change leaves as it is until the person reviews it (UX-SKILL-39). */
export interface SkippedTool {
  tool: string;
  /** Why, with the one step, in the daemon's words. */
  reason: string;
  /** The same reason as the app localizes it, when it has one. */
  reason_code?: string;
}

export interface PersonalRulePlan {
  id: string;
  proposer: string | null;
  /** Wenlan's rules changed after the suggesting app last read them. */
  base_changed?: boolean;
  /** Wenlan's newer lines and the app's edit touch the same lines: the change replaces Wenlan's newer lines. */
  base_conflict?: boolean;
  changes: {
    diff: string;
    layer?: { kind: "shared" } | { kind: "tool"; tool: string } | { kind: "read_when_needed"; name: string };
    before?: string;
    after?: string;
    affected_tools?: string[];
  }[];
  blocked_tools: string[];
  /** Tools that need review first: the plan leaves them as they are and reaches the others. Each reason names the step. */
  skipped_tools?: SkippedTool[];
  /** Tools that keep their own version of their rule file: the plan doesn't change them (UX-SKILL-37). */
  kept_tools?: string[];
  page_merge?: {
    rule_count: number;
    excludes_space_only: boolean;
    excluded: { page_id: string | null; line: number }[];
  };
  /** The plan only takes out the older "How I work" heading (UX-SKILL-31). */
  removes_heading?: boolean;
  /** Steps Apply also takes so a tool that needs review gets the change too (UX-SKILL-40). */
  also_does?: AlsoStep[];
  /** The change can't be made without its "Also does" steps: Apply is the only yes. */
  needs_steps?: boolean;
}

/** One step Apply takes besides the rule change itself (UX-SKILL-40). */
export interface AlsoStep {
  /** The tool's rules id, as in `affected_tools`. */
  tool: string;
  kind: string;
  /** The line the daemon writes for it, in English. */
  line: string;
  reason?: string;
  reason_code?: string;
}

export type RulesReviewItem = { id: string; answers: PullbackAction[] } & (
  | { kind: "tool_edit"; card: PullbackCard }
  | { kind: "skill_proposal"; proposal: RulesSkillProposal }
  /** `can_update`: Wenlan can download this version, so it can be taken
   *  through its update plan; otherwise it can only be skipped. */
  | { kind: "skill_update"; update: AdoptedSkillUpdate; can_update?: boolean }
  | { kind: "settings"; plan: RulesSettingsPlan }
  | { kind: "personal_plan"; plan: PersonalRulePlan }
);

export interface RulesReviewList {
  items: RulesReviewItem[];
  review_tools: Record<string, RulesSetupTool>;
  /** Skills Wenlan moved to their author's new version by itself: nothing to answer, each can be undone. */
  updated?: SkillUpdatedLine[];
  /** Edits made in one tool that Wenlan sent to the other tools by itself: nothing to answer, each can be undone. */
  sent?: ToolChangeSentLine[];
  /** Rules Wenlan added or took out by itself (UX-SKILL-51): one quiet line each with Undo, never a row. */
  applied?: AppliedChangeLine[];
  /** Rules Wenlan took out more than 7 days ago that nobody put back: for the "Not sent to your tools" mark and its Undo. */
  held_back?: AppliedChangeLine[];
  /** Outdated skill suggestions Wenlan set aside (UX-SKILL-50): each is told once on Skills. */
  set_aside?: SetAsideSkillSuggestion[];
  /** Skills the person removed lately: each can be undone. */
  removed?: SkillRemovedLine[];
  /** Rule lines added in one tool that Wenlan shared with every tool by itself: nothing to answer, each can be undone. */
  shared_lines?: RuleLinesSharedLine[];
}
/** `<name> removed from <tools>`, with Undo (undo-update takes the id). */
export interface SkillRemovedLine {
  id: string;
  name: string;
  /** The tools whose copy was taken away, by display name. */
  tools: string[];
  /** Exact source folders taken away, for the row and Undo. */
  folders?: string[];
  at: number;
  /** The removal stopped before Wenlan could prove recovery is complete. */
  recovery_pending?: boolean;
  /** The person deleted the copy in the tool itself; Wenlan leaves it out there only. */
  by_hand?: boolean;
}
export interface AppliedChangeLine {
  /** Names this change for Undo. */
  id: string;
  kind: "added" | "taken_out" | "changed";
  /** For `changed`: the AI app or tool that changed the rules, by its own name. */
  by?: string;
  /** Where the change came from. The weekly kinds are said without a number (UX-SKILL-54). */
  from?: "weekly_preferences" | "weekly_lessons";
  count: number;
  /** Seconds since 1970. */
  at: number;
  /** Held back until a tool's file is reviewed. */
  waiting?: boolean;
  /** The rules the change touched, in the person's words. */
  texts?: string[];
}

/** An outdated skill suggestion that Wenlan set aside instead of applying. */
export interface SetAsideSkillSuggestion {
  id: string;
  name: string;
  count: number;
}
export interface RuleLinesSharedLine {
  /** Names this line for Undo. */
  id: string;
  /** The tool the line was added in, by display name. */
  tool: string;
  /** The other tools that got it, by display name. */
  tools: string[];
  /** Tools that did not get it yet: their rules file has an edit waiting for review. */
  waiting?: string[];
  /** The rule lines as written, each a list item. */
  lines: string[];
  at: number;
}
export interface ToolChangeSentLine {
  /** Names this line for Undo. */
  id: string;
  /** The command or subagent. */
  name: string;
  /** The tool the edit was made in, by display name. */
  tool: string;
  /** The tools that got it, by display name. */
  tools: string[];
  /** An AI tool's save Wenlan sent on by itself (UX-SKILL-50): `tool` is empty. */
  from_ai_tool?: boolean;
  added?: boolean;
  answer?: "accepted" | "added" | "dismissed";
  /** The old and the new words of the skill's text (UX-ASK-5). */
  changes?: TextChanges;
  /** The same changes in whole sentences, up to a limit. */
  all_changes?: { old?: string; new?: string }[];
  /** The skill's other files that changed with it. */
  other_files?: string[];
  /** The person's other tools that did not get it, and why. Absent when Wenlan did not note them. */
  left_out?: ToolLeftOut[];
  /** The tool it was made in has moved on since, so it is only in `tools`. */
  earlier?: boolean;
  at: number;
}
export interface TextChanges {
  count: number;
  /** The first changes; without `old` one was added, without `new` it was taken out. Empty when most of the text is new. */
  shown?: { old?: string; new?: string }[];
}
export interface ToolLeftOut {
  tool: string;
  why: "not_there" | "own_version" | "folder_gone";
}
export interface SkillUpdatedLine {
  /** Names this update for Undo. */
  id: string;
  name: string;
  from?: string;
  to: string;
  /** The tools whose copy changed, by display name. */
  tools: string[];
  at: number;
}

export interface RulesSkillReviewRequest {
  id: string;
  action: "preview" | "accept" | "dismiss";
  scope?: SavedSkillScope;
  token?: string;
}

export type RulesSkillReviewResult =
  | { status: "review_preview"; proposal: RulesSkillProposal; delivery: {
      token: string; blocked: string[];
      /** The blocked paths where the tool keeps its own copy of the skill. */
      blocked_own_copy?: string[];
      /** `path`: home-relative, including the tool's folder. */
      files: { path?: string; before?: { permissions: string } | null; after?: { permissions: string } | null }[];
      /** The tools (as saved-skill tool ids, such as `cursor`) whose own version the shared one replaces. */
      cleared_overrides?: string[];
    } }
  | { status: "saved"; delivery?: RulesSyncReport }
  | { status: "dismissed" };

export interface RulesSyncReport {
  written: string[];
  blocked: string[];
  blocked_codes?: RulesSetupNotice[];
  notice_codes?: RulesSetupNotice[];
  proposals: PullbackCard[];
  message: string;
  bring_in_undo_id?: string;
  /** Rule files restore left as they are, with their text before Wenlan. */
  left_as_edited?: { tool: string; original?: string }[];
}

export const getRulesSetupStatus = () => invoke<RulesSetupStatus>("rules_setup_status");
export const getRulesSetupReview = () => invoke<RulesReviewList>("rules_setup_review_list");
/** The rules every tool gets, and each tool's own lines (read-only). */
export interface PersonalRulesOverview {
  shared: string;
  tools: { tool: string; text: string; origin?: PersonalRuleOrigin }[];
  /** Rules whose full text is read only when they apply; absent from older daemons. */
  read_when_needed?: { name: string; when: string; only: string[]; path: string; body: string; origin?: PersonalRuleOrigin }[];
  /** Who set each group of the shared rules: its newest known line, by `##` heading (null before the first). */
  shared_origins?: { heading: string | null; origin: PersonalRuleOrigin }[];
}
/** Who set a rule line, when Wenlan still has the evidence. `time` is Unix seconds. */
export interface PersonalRuleOrigin {
  author: string | null;
  proposer: string | null;
  confirmer: string | null;
  time: number | null;
  pages?: { location: { page_id: string | null; line: number }; rule_id: string }[];
}
export const getPersonalRulesOverview = () => invoke<PersonalRulesOverview>("rules_setup_personal_overview");

/** Where a held skill is used: every tool, some tools (Wenlan's tool ids), or one Space. */
export type HeldSkillScope = { kind: "every" } | { kind: "tools"; tools: string[] } | { kind: "space"; name: string };

/** A skill the person holds: taken in, saved, installed, or shipped with Wenlan. */
export interface HeldSkill {
  /** Local artwork, supplied only on the person’s directory rows. */
  iconPng?: string;
  name: string;
  description: string | null;
  store: "personal" | "saved" | "registry" | "builtin";
  scope: HeldSkillScope;
  /** Whether the daemon read back this skill in every tool that can receive it. */
  shared?: boolean;
  /** Why this skill remains in only its named tool or tools. */
  reason?: string;
  oldCopy?: boolean;
  /** An installed skill no tool gets (its safety check did not pass, or its
   *  stored files cannot be read whole): listed by name with `reason`. */
  withheld?: boolean;
  /** The source tool for an explicit Keep-only choice. */
  onlyToolId?: string;
  onlyTool?: string;
  /** Every enabled tool (Wenlan's tool ids) that lacks this skill, when the
   *  person removed it from some tool by hand or left it out there; Use in
   *  all tools puts it in all of them. */
  leftOut?: string[];
  /** Who put it in the person's set; absent when that is not known. */
  setBy?: { kind: "person_in_tool"; tool: string; also?: string[] } | { kind: "saved"; by?: string } | { kind: "installed"; source: string } | { kind: "wenlan" };
  /** The managed tools whose skills folder holds it on disk now; absent for
   *  a Space's skill and without a setup. */
  delivered?: string[];
  /** Where the Skills page lists it: the daemon's `shared` flag wins; older
   *  responses infer it from `delivered` and managed tools. Set by `listHeldSkills`. */
  placed?: HeldSkillScope;
}

export interface PluginSkills {
  tool: string;
  plugin: string;
  /** The catalog folder the cached package came from. */
  market?: string;
  displayName?: string;
  /** Only explicit user settings, independent of the cached version. */
  configuredEnabled?: boolean;
  /** Base64-encoded local thumbnail. Never a source URL or file path. */
  iconPng?: string;
  skillIcons?: Record<string, string>;
  description?: string;
  skillDescriptions?: Record<string, string>;
  connectors?: string[];
  names: string[];
}

export interface HeldSkillList extends Array<HeldSkill> {
  pluginSkills?: PluginSkills[];
  connectors?: { tool: string; name: string }[];
  /** Number of held skills the daemon confirms shared across tools that can receive them. */
  sharedCount?: number;
  tools?: string[];
  /** One-shot receipts for skills the daemon shared while assembling this response. */
  autoShared?: SkillAutoShareReceipt[];
}

/** Every skill the person holds, merged by name (adopted setup, saved, installed).
 *  The daemon's held list carries only what it will send to the tools; an
 *  installed skill whose safety check said "warn" is still the person's, so it
 *  is listed from the installed list too. */
export async function listHeldSkills(): Promise<HeldSkillList> {
  const [list, installed] = await Promise.all([
    invoke<{ skills?: HeldSkill[]; skillIcons?: Record<string, string>; tools?: string[]; sharedCount?: number; autoShared?: SkillAutoShareReceipt[]; pluginSkills?: PluginSkills[]; connectors?: HeldSkillList["connectors"] } | undefined>("rules_setup_held_skills"),
    invoke<InstalledSkill[] | undefined>("skills_installed"),
  ]);
  const managed = new Set(list?.tools ?? []);
  const artwork = new Map(Object.entries(list?.skillIcons ?? {}));
  const held = (list?.skills ?? []).map((row): HeldSkill => {
    const iconPng = artwork.get(row.name);
    const skill = iconPng ? { ...row, iconPng } : row;
    const delivered = skill.delivered ? [...new Set(skill.delivered)] : undefined;
    if (skill.scope.kind === "space") return skill;
    if (skill.shared === true) return { ...skill, ...(delivered ? { delivered } : {}), placed: { kind: "every" } };
    if (skill.shared === false) return delivered ? { ...skill, delivered, placed: { kind: "tools", tools: delivered } } : skill;
    if (!delivered || !managed.size) return skill;
    const every = [...managed].every((tool) => delivered.includes(tool));
    return { ...skill, placed: every ? { kind: "every" } : { kind: "tools", tools: delivered } };
  });
  const names = new Set(held.map((skill) => skill.name));
  for (const skill of installed ?? []) {
    if (names.has(skill.name)) continue;
    names.add(skill.name);
    held.push({
      name: skill.name,
      description: skill.description,
      store: "registry",
      shared: false,
      scope: skill.scope.kind === "space" ? { kind: "space", name: skill.scope.name } : { kind: "every" },
    });
  }
  return Object.assign(held.sort((a, b) => a.name.localeCompare(b.name)), { sharedCount: list?.sharedCount, tools: list?.tools, autoShared: list?.autoShared, pluginSkills: list?.pluginSkills, connectors: list?.connectors });
}
/** Applies a plan only if the daemon still holds the plan the person saw. */
/** `withAlso`: the person saw the plan's "Also does" steps, so Apply takes them too (UX-SKILL-40). */
/** The applied version; `team` (on a team's host) says, one daemon sentence
 *  each, what the change did to the team's copies of the person's shared rules. */
export const applyPersonalRulePlan = (plan: PersonalRulePlan, withAlso = true) =>
  invoke<{ team?: string[] } | null | undefined>("rules_setup_apply_personal_plan", { planId: plan.id, expectedPlan: plan, withAlso });
export const declinePageRuleMerge = (planId: string) => invoke<void>("rules_setup_decline_page_merge", { planId });
export const reviewRulesSkill = (request: RulesSkillReviewRequest) => invoke<RulesSkillReviewResult>("rules_setup_skill_review", { request });
export const applyRulesSettings = (token: string) => invoke<RulesSyncReport>("rules_setup_settings_apply", { token });
export const dismissRulesSkillUpdate = (id: string) => invoke<void>("rules_setup_dismiss_update", { id });

/** What taking an adopted skill's new version does (UX-SKILL-41): the tools
 *  whose copy changes, and each of the skill's files that changes. */
export interface SkillUpdatePlan {
  id: string;
  /** Names exactly this plan; the yes carries it. */
  token: string;
  name: string;
  /** The version in use now, when the source names one. */
  from?: string;
  to: string;
  /** The tools whose copy changes, by display name. */
  tools: string[];
  files: { path: string; change: "added" | "changed" | "removed"; runs?: boolean; diff?: string }[];
}
export interface SkillUpdateTaken { name: string; to: string; tools: string[]; waiting?: string[] }
/** Downloads the new version, so it is asked only when the person presses Update or See changes. */
export const planRulesSkillUpdate = (id: string) => invoke<SkillUpdatePlan>("rules_setup_update_plan", { id });
export const takeRulesSkillUpdate = (id: string, token: string) => invoke<SkillUpdateTaken>("rules_setup_take_update", { id, token });
/** Puts back the version an update Wenlan took by itself replaced, and leaves that update out. */
/** Takes back rules Wenlan added or took out by itself, and remembers it so it does not do the same again. */
/** `count` lines were taken out or put back; `kept` stayed because they are the person's now. */
export interface AppliedUndone { id: string; kind: AppliedChangeLine["kind"]; count: number; kept?: number }
export const undoRulesApplied = (id: string) => invoke<AppliedUndone>("rules_applied_undo", { id });
export const undoRulesSkillUpdate = (id: string) => invoke<SkillUpdateTaken>("rules_setup_undo_update", { id });

/** One held skill's text (its SKILL.md unless `file` names another). */
export interface HeldSkillRead {
  name: string;
  description: string | null;
  store: HeldSkill["store"];
  scope: HeldSkillScope;
  file: string;
  text: string;
  files: { path: string; readable: boolean }[];
  set_aside?: { count: number; at: number; newest?: RulesSkillProposal };
}
export const readHeldSkill = (name: string, file?: string) =>
  invoke<HeldSkillRead>("rules_setup_read_held_skill", { name, ...(file ? { file } : {}) });
export const previewRulesAdoption = () => invoke<RulesAdoptionPlan>("rules_setup_adopt_preview");
export const adoptRulesSetup = (token: string) => invoke<RulesSyncReport>("rules_setup_adopt", { token });
export const undoBringInRules = (previousVersion: string) => invoke<unknown>("rules_setup_undo_bring_in", { previousVersion });
export const previewUseSharedAgain = (tool: string) => invoke<RulesAdoptionPlan>("rules_setup_use_shared_again_preview", { tool });
export const applySharedRulesAgain = (tool: string, token: string) => invoke<RulesSyncReport>("rules_setup_use_shared_again", { tool, token });
export const restoreRulesSetup = () => invoke<RulesSyncReport>("rules_setup_restore");
export const syncRulesSetup = () => invoke<RulesSyncReport>("rules_setup_sync");
export const getRulesSkillUpdates = () => invoke<AdoptedSkillUpdate[]>("rules_setup_skill_updates");
export const previewRulesReview = (decision: PullbackDecision) => invoke<PullbackPreview>("rules_setup_review_preview", { decision });
export const applyRulesReview = (decision: PullbackDecision) => invoke<RulesSyncReport>("rules_setup_review", { decision });

export async function listSkillSuggestions(): Promise<SkillSuggestion[]> {
  return invoke("list_skill_suggestions");
}

export async function applySkillSuggestion(suggestionId: string): Promise<SkillSuggestionActionResponse> {
  return invoke("apply_skill_suggestion", { suggestionId });
}

export async function dismissSkillSuggestion(suggestionId: string): Promise<SkillSuggestionActionResponse> {
  return invoke("dismiss_skill_suggestion", { suggestionId });
}

export async function undoSkillSuggestion(suggestionId: string): Promise<SkillSuggestionActionResponse> {
  return invoke("undo_skill_suggestion", { suggestionId });
}

export async function listSkillBorrowRecords(space: string): Promise<SkillBorrowRecord[]> {
  return invoke("list_skill_borrow_records", { space });
}

// ── Sharing a Space or one page with people ───────────────────────────

export type SharedKind = "space" | "page" | "library";

/** A member of a shared Space or page. `id` only tells members apart. */
export interface SharedMember {
  id: string;
  name: string;
}

export interface SharedSyncCounts {
  exported: number;
  applied: number;
  conflicts: number;
  skipped: number;
  held_back?: number;
  /** The library's new pages left for the next pass. */
  waiting?: number;
}

export interface SharedSyncRun {
  at: string;
  counts: SharedSyncCounts;
  /** Why nothing was read or written: the folder is missing. */
  paused?: string | null;
  error?: string | null;
  /** Library only: why pages the folder archives were left alone. */
  held_back?: string | null;
}

/** One computer of a synced library. */
export interface SharedDevice {
  id: string;
  name: string;
}

/** How this Wenlan shares a Space (`target` = its name) or a page (`target`
 *  = its id). */
export interface SharedStatus {
  kind: SharedKind;
  target: string;
  folder: string;
  /** The team server this Space syncs through (its address), or null for a
   *  cloud-folder share. */
  host?: string | null;
  /** The team the Space belongs to, once its server has said. */
  team?: TeamInfo | null;
  /** This person may read the Space but not change it on the server. */
  read_only?: boolean;
  /** This computer hosts the Space for a team. */
  hosted?: boolean;
  member_id: string;
  member_name: string;
  members: SharedMember[];
  last?: SharedSyncRun | null;
  /** Library only: the library's computers, the main one and this one. */
  devices?: SharedDevice[];
  main_device?: string | null;
  this_device?: string | null;
  reading_copy_error?: string | null;
  /** Pages a pass running now has gone through, of all it goes through. */
  progress?: { done: number; total: number } | null;
  /** Library only: what does not come along, or has not reached this computer yet. */
  not_synced?: NotSynced[];
}

/** One thing that is not the same on the person's computers, and why. */
export interface NotSynced {
  kind: "picture" | "rules" | "skill";
  /** A file, a skill, or which rules: `shared`, `tool-<tool>`, `when-<name>`; none for all that came from another computer. */
  name?: string;
  why: "too_large" | "no_room" | "not_from_wenlan" | "looks_like_key" | "hidden_characters" | "not_text" | "unsupported" | "needs_answer" | "not_written" | "all_gone" | "differs";
}

/** What a folder shares, before joining it. */
export interface SharedFolder {
  kind: SharedKind;
  name: string;
  page_id?: string | null;
  members: SharedMember[];
  /** Set when the library there and the one here never met: the person says yes before they come together. */
  two_libraries?: TwoLibraries;
}

/** How much a library holds. */
export interface LibraryHolds {
  pages: number;
  /** Archived pages. They travel too. */
  archived: number;
  memories: number;
  rules: number;
  skills: number;
  /** It holds something, also when none of these numbers count it. */
  something: boolean;
  /** Some of its files cannot be read yet, so there is more than this. */
  arriving: boolean;
}

export interface TwoLibraries {
  /** The id of the one there. A yes counts for this one only. */
  library: string;
  here: LibraryHolds;
  there: LibraryHolds;
}

export async function listShares(): Promise<SharedStatus[]> {
  const response = await invoke<{ shares: SharedStatus[] }>("list_shares");
  return response.shares;
}

export async function shareSpace(space: string, folder: string): Promise<SharedSyncCounts> {
  return invoke("share_space", { space, folder });
}

// ── Team server ───────────────────────────────────────────────────────

export type TeamAccess = "write" | "read";

export interface TeamSpaceAccess {
  space: string;
  access: TeamAccess;
  /** A hosted Space's id on the server, kept when it is renamed; never shown. */
  id?: string;
}

/** A person on the team server. `id` only tells people apart; never show it. */
export interface TeamMember {
  id: string;
  name: string;
  spaces: TeamSpaceAccess[];
  added_at: string;
  removed_at?: string | null;
  /** "owner" for the person who manages the team from their own computer
   *  (a server nobody sits at); left out for everyone else. */
  role?: TeamRole;
  /** The owner made them an admin: they decide the changes teammates offer
   *  to the team's rules. Left out when not, and by an older server. */
  admin?: boolean;
  /** How they sign in. Left out for someone who has only a key, and by an
   *  older server. */
  sign_in?: TeamMemberSignIn | null;
  /** Everything open to the whole team, besides `spaces`. Left out for
   *  someone without it, and by an older server. */
  library_access?: TeamAccess | null;
}

/** How a member signs in, as the owner sees it: never a whole email. */
export interface TeamMemberSignIn {
  /** Providers with an account linked ("google", "github"). */
  providers?: string[];
  /** An invite is open and nobody has used it yet. */
  invited?: boolean;
  /** An account used the invite and waits for the owner: its email, already
   *  masked by the server (`e***@studio.io`). */
  waiting_email?: string | null;
  /** How many AI tools they have connected. Left out when none. */
  tools?: number;
}

/** One of a member's AI tools: its name and when it was added, never the key. */
export interface TeamToolKey {
  id: string;
  name: string;
  created_at: string;
}

/** The team a server is for: the same id and name for everyone on it.
 *  `name` is missing until the owner names the team. */
export interface TeamInfo {
  id: string;
  name?: string | null;
}

export type TeamRole = "owner" | "member";

export interface TeamStatus {
  /** The team this computer hosts; missing before it hosts anything. */
  team?: TeamInfo | null;
  members: TeamMember[];
  /** Spaces this computer hosts for the team. */
  spaces: string[];
  /** Hosted Spaces every member has, now and when added later. */
  everyone?: TeamSpaceAccess[];
  /** Where the team listener listens; null when it is off. */
  listening?: string | null;
  /** The address put in invite links. */
  url?: string | null;
  /** Addresses others can likely reach this computer at (Tailscale first). */
  suggested_urls?: string[];
  /** Set when this is the team server elsewhere that this person owns and
   *  manages from here: that server's address. This computer hosts nothing. */
  remote?: string | null;
  /** This server signs people in with Google or GitHub. Left out by an older
   *  server. */
  sign_in?: boolean;
}

/** One team this computer has joined, even when no legacy Space is synced. */
export interface TeamMembershipInfo {
  url: string;
  team?: TeamInfo | null;
  owner?: boolean;
  /** The team's owner made this person an admin, as the server last said. */
  admin?: boolean;
  library_spaces?: TeamSpaceAccess[];
  /** The server no longer accepts this person's link. */
  link_ended?: boolean;
}

/** A member and the key shown this once: show only `join_code`. */
export interface TeamMemberKey {
  member: TeamMember;
  key: string;
  join_code?: string | null;
}

export interface TeamJoinResponse {
  url: string;
  me: {
    member_id: string;
    name: string;
    spaces: TeamSpaceAccess[];
    /** Team-only library Spaces open to them: read through the team
     *  server, not synced to this computer. Left out when none. */
    library_spaces?: TeamSpaceAccess[];
    team?: TeamInfo | null;
    role?: TeamRole;
  };
}

export type TeamItemKind = "page" | "memory";
export type TeamAuthorship = "human" | "ai";

export interface TeamText {
  title: string;
  body: string;
}

export interface TeamOriginal {
  kind: TeamItemKind;
  id: string;
  revision: number;
}

export interface TeamDraftOriginal {
  original: TeamOriginal;
  text: TeamText;
}

export interface TeamDraft {
  item: TeamDraftOriginal;
  sources: TeamDraftOriginal[];
  omitted_sources: boolean;
  authorship: TeamAuthorship | null;
  /** Whether this computer's team takes cited memories; absent means no. */
  memories_shareable?: boolean;
}

export interface TeamPublication {
  kind: TeamItemKind;
  title: string;
  body: string;
  authorship: TeamAuthorship | null;
  space_id: string | null;
  item_id: string | null;
  expected_revision: number | null;
  memories: TeamText[];
  private_source: boolean;
  brief: boolean;
}

export interface TeamGroup {
  id: string;
  name: string;
  restricted: boolean;
}

export interface TeamPerson {
  id: string;
  name: string;
  owner: boolean;
}

export interface TeamAudience {
  now: TeamPerson[];
  later: string;
}

export interface TeamPublicationPreview {
  id: string;
  team: TeamInfo;
  space: TeamGroup | null;
  audience: TeamAudience;
  draft: TeamPublication;
  /** The team already has exactly this text here; publishing sends nothing. */
  unchanged?: boolean;
}

export interface TeamPublicationReceipt {
  team_id: string;
  item_id: string;
  revision: number;
  memory_ids: string[];
}

export type TeamTerminalReply =
  | { result: "preview"; preview: TeamPublicationPreview }
  | { result: "published"; receipt: TeamPublicationReceipt }
  | { result: "space"; space: TeamGroup; rules_note?: string }
  | { result: "done" };

export async function teamLibraryDraft(kind: TeamItemKind, id: string): Promise<TeamDraft> {
  return invoke("team_library_draft", { kind, id });
}

export interface TeamSentPlace {
  item_id: string;
  team: TeamInfo;
  space: TeamGroup | null;
  published_at: string | null;
}

export interface TeamSent {
  places: TeamSentPlace[];
}

/** Where this computer's owner sent one personal page or memory on its team. */
export async function teamLibrarySent(kind: TeamItemKind, id: string): Promise<TeamSent> {
  return invoke("team_library_sent", { kind, id });
}

export async function teamLibrarySpaces(): Promise<TeamGroup[]> {
  return invoke("team_library_spaces");
}

export async function teamLibraryPreview(draft: TeamPublication, originals: TeamOriginal[]): Promise<TeamTerminalReply> {
  return invoke("team_library_preview", { draft, originals });
}

export async function teamLibraryPublish(previewId: string): Promise<TeamTerminalReply> {
  return invoke("team_library_publish", { previewId });
}

export async function teamLibraryCreateSpace(name: string, restricted: boolean): Promise<TeamTerminalReply> {
  return invoke("team_library_create_space", { name, restricted });
}

export interface TeamItem {
  team_id: string;
  item_id: string;
  kind: TeamItemKind;
  revision: number;
  space_id: string | null;
  title: string;
  body: string;
  contributor: TeamPerson | null;
  authorship: "human" | "ai" | null;
  publisher: TeamPerson | null;
  last_editor: TeamPerson | null;
  published_at: string | null;
}

export interface TeamPageSummary {
  id: string;
  title: string;
  space: string | null;
  published_by: TeamPerson | null;
  published_at: string | null;
}

export interface TeamPageRead {
  id: string;
  title: string;
  body: string;
  space: string | null;
  published_by: TeamPerson | null;
  published_at: string | null;
  read_only: boolean;
}

export interface TeamLibrarySpace {
  space: TeamGroup;
  pages: TeamPageSummary[];
}

export type JoinedTeamLibraryState =
  | { state: "ready"; spaces: TeamLibrarySpace[]; team_pages?: TeamPageSummary[]; truncated?: boolean }
  /** Reason "link_ended": the server no longer accepts this person's link; only a new one helps. */
  | { state: "unreachable"; reason: string };

export interface JoinedTeamLibrary {
  team: TeamInfo | null;
  library: JoinedTeamLibraryState;
}

export interface JoinedTeamLibraries {
  teams: JoinedTeamLibrary[];
}

export interface TeamPageMemoryCitation {
  kind: "memory";
  memory: TeamItem;
}

export interface TeamPrivateCitation {
  kind: "private_source";
  label: string;
}

export interface TeamPageSources {
  page_id: string;
  sources: Array<TeamPageMemoryCitation | TeamPrivateCitation>;
}

export type JoinedTeamPage =
  | { state: "ready"; page: TeamPageRead; sources: TeamPageSources }
  | { state: "not_shared" }
  | { state: "unreachable"; reason: string };

/** Lists every joined team's read-only library for the member app. */
export async function teamJoinedLibrary(): Promise<JoinedTeamLibraries> {
  return invoke("team_joined_library");
}

/** Reads one joined team page and its privacy-filtered citations. */
export async function teamJoinedPage(teamId: string, pageId: string): Promise<JoinedTeamPage> {
  return invoke("team_joined_page", { teamId, pageId });
}

/** The team-wide Rules page's name on the team host (`rulesync_team::SPACE`). */
export const TEAM_RULES_EVERYONE = "everyone";

/** `GET /api/team/rules/shared`: the approved text of each Rules page this
 *  team host keeps, the team-wide page first. Never a change still waiting. */
/** What sharing one of the person's own rules again would replace in the
 *  team's copy there (`wenlan_types::team::TeamRuleReplace`): `text` is the
 *  person's rule as read, `diff` the change from the team's copy to it, and
 *  `undoes` the teammates' accepted changes it would drop, oldest first. */
export interface TeamRuleReplace { heading: string; text: string; diff: string; undoes?: { author_name?: string | null; accepted_at: string }[] }
export interface TeamRulesShared { team: string; scopes: { space: string; markdown: string; head: string | null; /** A version there is not on this computer yet; a change there is refused. */ unreadable?: boolean;
  /** The person's own rules this page has with other text: what sharing each again replaces. */ replacing?: TeamRuleReplace[];
  /** The rules on this page the owner or an admin locked (UX-RULE-SHARE-8); a rule the team's list of locks holds twice is here once per copy. */ locked?: TeamRuleLock[];
  /** Locks the team still keeps on this page that do not hold: teammates receive those rules as ordinary ones. */ inactive?: TeamRuleLock[] }[];
  /** The team's list of locked rules could not be read: no lock is shown, and Lock and Unlock are refused. */ locks_unreadable?: boolean }
/** `replaced`: a share put the person's text in place of the team's rule of
 *  that name ("Updated"), so taking it back is not its Undo. */
export interface TeamRulesDecision { space: string; accepted: boolean; note?: string | null; replaced?: boolean }

/** A share or take-back the daemon refused. `code` names the case (for
 *  example `already_shared` or `decide_first`) so the screen can say it in
 *  the person's language; `message` is the daemon's own sentence. */
export class TeamRulesShareError extends Error {
  readonly code: string | null;
  constructor(message: string, code: string | null) {
    super(message);
    this.name = "TeamRulesShareError";
    this.code = code;
  }
}

/** The daemon's `{ "error", "code" }` answer, wherever the app or the web
 *  build put it in the thrown text. */
function teamRulesShareError(error: unknown): unknown {
  const text = error instanceof Error ? error.message : typeof error === "string" ? error : "";
  const start = text.indexOf("{");
  if (start < 0) return error;
  try {
    const body = JSON.parse(text.slice(start)) as { error?: unknown; code?: unknown };
    if (typeof body.error !== "string") return error;
    return new TeamRulesShareError(body.error, typeof body.code === "string" ? body.code : null);
  } catch {
    return error;
  }
}

async function teamRulesCall<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(command, args);
  } catch (error) {
    throw teamRulesShareError(error);
  }
}

export async function teamRulesShared(): Promise<TeamRulesShared> { return teamRulesCall("team_rules_shared"); }
/** Shares one `##` group of the person's own rules onto the team's Rules:
 *  proposed and accepted at once, on their one yes. `head` is the page's
 *  version from the read the person decided on; the daemon refuses
 *  (`changed`) once the page moved on. `text` is the rule's text as the
 *  tile the person shared from showed it; the daemon refuses
 *  (`rule_changed`) when the rule no longer reads so. */
export async function teamRulesShare(space: string, heading: string, head: string | null, text: string): Promise<TeamRulesDecision> { return teamRulesCall("team_rules_share", { space, heading, head, text }); }
/** Takes a shared group back off the team's Rules; `head` as for sharing. */
export async function teamRulesUnshare(space: string, heading: string, head: string | null): Promise<TeamRulesDecision> { return teamRulesCall("team_rules_unshare", { space, heading, head }); }

/** Why a team rule is locked: only for safety or for permissions. */
export type TeamLockReason = TeamRuleLock["reason"];
/** What a lock or an unlock did (`wenlan_types::team::TeamRuleLockAnswer`). */
export interface TeamRuleLockAnswer { space: string; heading: string; locked: boolean; reason?: TeamLockReason | null; unchanged?: boolean; note?: string | null; team?: string | null; at?: string | null;
  /** Why it was locked just before this change; left out when it was not. */ was?: TeamLockReason | null }
/** Locks one `##` rule on a team's Rules page, for safety or permissions,
 *  as the person: on the team this computer hosts (no `team`), or, as its
 *  owner or an admin, on a team hosted elsewhere (`team` is its name or
 *  address). `head` is the page's approved version the person read; the
 *  daemon refuses (`stale`) once the page moved on. `seen` is the lock the
 *  person saw: when it was set, or `""` for none; the team server refuses
 *  (`changed_since`) when the lock is no longer like that (UX-RULE-SHARE-8). */
export async function teamRulesLock(space: string, heading: string, reason: TeamLockReason, head: string, team: string | null, seen: string): Promise<TeamRuleLockAnswer> { return teamRulesCall("team_rules_lock", { space, heading, reason, head, team, undo: seen }); }
/** Takes the lock off one team rule, as the person; `team` and `seen` as
 *  for locking. `copies`, only on the team's host: when each copy was set
 *  of a rule the team's list of locks holds more than once. */
export async function teamRulesUnlock(space: string, heading: string, team: string | null, seen: string, copies?: readonly string[]): Promise<TeamRuleLockAnswer> { return teamRulesCall("team_rules_unlock", { space, heading, team, undo: seen, copies: copies ?? [] }); }

/** One group of rules a change to a team Rules page changes
 *  (`wenlan_types::team::TeamRuleGroupChange`): before and after, `""` for a
 *  group it adds or takes away. */
export interface TeamRuleGroupChange { heading?: string | null; before: string; after: string }
/** A change waiting on one of the Rules pages this team host keeps
 *  (`wenlan_types::team::TeamRulesHostProposal`): a teammate's offer, or the
 *  owner's own change made on this computer (`by_owner`). */
export interface TeamRulesHostProposal {
  id: string;
  /** `everyone` for the team-wide page, else the team Space's name. */
  space: string;
  author: string;
  /** The member's recorded name; absent when no person is recorded. */
  author_name?: string | null;
  /** The member's AI tool sent it (the member says so). */
  by_ai_tool?: boolean;
  /** The person deciding wrote it: the host owner's own change, or an
   *  admin's own offer; still theirs to accept. */
  by_owner?: boolean;
  /** The page's Rules changed after it was offered: it can only be set aside. */
  stale?: boolean;
  changes?: TeamRuleGroupChange[];
  /** The team's name, on a computer that decides for a team hosted
   *  elsewhere (an admin's, or the owner's own). */
  team?: string | null;
  markdown: string;
  base: string;
  proposed_at: string;
}
/** The changes waiting on this team host's Rules pages, and on those of a
 *  team hosted elsewhere whose owner or admin this person is. Person only. */
export async function teamRulesProposals(): Promise<TeamRulesHostProposal[]> { return teamRulesCall("team_rules_proposals"); }
/** Accepts (`accept`) or sets aside one waiting change, as the person.
 *  The daemon answers `wenlan_types::team::TeamRulesHostDecision`, which has
 *  the same fields as `TeamRulesDecision`; `note` says when an accepted
 *  change did not reach the tool files it goes to. */
export async function teamRulesDecide(id: string, accept: boolean): Promise<TeamRulesDecision> { return teamRulesCall("team_rules_decide", { id, accept }); }

/** `GET /api/team/skills/shared` on the computer that hosts a team: the
 *  skills its owner shares with the team, and where (UX-SKILL-SHARE-1). */
export interface TeamSkillsShared {
  team: string;
  skills: TeamSkillsSharedRow[];
  /** Changes teammates (or the owner) offer to a shared skill, waiting for
   *  the owner's answer (UX-SKILL-SHARE-4). */
  offers?: TeamSkillHostOffer[];
}
/** One file a skill offer changes (`wenlan_types::team::TeamSkillFileChange`):
 *  `""` before for a file it adds, `""` after for one it takes away. */
export interface TeamSkillFileChange { path: string; before: string; after: string }
/** A change waiting on a skill this team host shares
 *  (`wenlan_types::team::TeamSkillHostOffer`). */
export interface TeamSkillHostOffer {
  id: string;
  name: string;
  /** `everyone` (Everywhere) or the team Space's name. */
  space: string;
  author_name?: string | null;
  /** The member's AI tool sent it (the member says so). */
  by_ai_tool?: boolean;
  /** The owner's own change, still the owner's to accept. */
  by_owner?: boolean;
  /** The team's copy changed after it was offered: it can only be set aside. */
  stale?: boolean;
  /** The skill is no longer shared: no files to compare, only Not now. */
  not_shared?: boolean;
  offered_at: string;
  changes: TeamSkillFileChange[];
}
/** What the owner's answer to a skill offer did. */
export interface TeamSkillOfferDecision { name: string; space: string; accepted: boolean }
/** Accepts (`accept`) or sets aside one offered skill change, as the person. */
export async function teamSkillsDecide(id: string, accept: boolean): Promise<TeamSkillOfferDecision> { return teamRulesCall("team_skills_decide", { id, accept }); }
export interface TeamSkillsSharedRow {
  name: string;
  /** `everyone` (Everywhere) or the team Space's name. */
  space: string;
  revision: string;
  approved_at?: string | null;
  /** The owner's own copy changed outside Wenlan since it was shared. */
  changed_since_shared?: boolean;
  /** The owner no longer holds a skill of this name. */
  not_held?: boolean;
  /** The team's copy is a teammate's change the owner accepted and has not
   *  replaced since: it differs from the owner's own skill, and sharing
   *  again replaces it only with `replace`. */
  teammate_change?: TeamSkillTeammateChange | null;
}
/** Whose accepted change the team's copy holds (`wenlan_types::team::TeamSkillTeammateChange`). */
export interface TeamSkillTeammateChange { author_name?: string | null; by_ai_tool?: boolean; accepted_at: string }
/** What a skill share or stop did: `shared`, `updated`, `unchanged` or `stopped`. */
export interface TeamSkillShareAnswer { name: string; space: string; outcome: string }
/** Person only; a refusal is a `TeamRulesShareError` with its code. */
export async function teamSkillsShared(): Promise<TeamSkillsShared> { return teamRulesCall("team_skills_shared"); }
/** Shares one of the person's own skills with the team, Everywhere
 *  (`everyone`) or in one team Space; again, it sends their current copy.
 *  `replace`: the person said yes to replacing a team's copy that holds a
 *  teammate's accepted change (refused as `teammate_change` without it). */
export async function teamSkillsShare(name: string, space: string, replace = false): Promise<TeamSkillShareAnswer> { return teamRulesCall("team_skills_share", replace ? { name, space, replace } : { name, space }); }
/** Stops sharing one skill with the team. */
export async function teamSkillsUnshare(name: string): Promise<TeamSkillShareAnswer> { return teamRulesCall("team_skills_unshare", { name }); }

/** Where a team's received Rules page applies (`wenlan_types::team::TeamRulesPlace`). */
export type TeamRulesPlace =
  | { kind: "everywhere" }
  | { kind: "project"; space: string; repository: "not_linked" | "here" | "not_here" };

/** `GET /api/team/rules/received` on a teammate's computer: the team Rules
 *  it last received from each team it is on. Person only. */
export interface TeamRulesReceived {
  teams: TeamRulesReceivedTeam[];
  /** This computer hosts a team: it receives nothing from its own team. */
  hosts_team?: boolean;
  /** Tool sync is off here, so no team rules reach the AI tools. */
  tool_sync_off?: boolean;
}
export interface TeamRulesReceivedTeam {
  /** The team's name; absent until the server named it. */
  team?: string | null;
  /** The team server's address, which names the team to the switch. */
  url: string;
  fetched_at?: string | null;
  reachable: boolean;
  /** This computer has not asked the server yet, so `reachable` says nothing. */
  not_asked?: boolean;
  /** The link this computer joined with stopped working (UX-TEAM-MEMBER-8). */
  link_ended?: boolean;
  /** `locked`: the rule groups the team locked on that page (UX-RULE-SHARE-9). */
  scopes: { place: TeamRulesPlace; markdown: string; approved_at?: string | null; locked?: TeamRuleLock[];
    /** The approved version received: the owner or an admin locks on it from here (UX-RULE-SHARE-8). */ revision?: string | null;
    /** Locks that do not hold on this page, listed only for the team's owner or an admin. */ inactive?: TeamRuleLock[] }[];
  refused?: { place: TeamRulesPlace; reason: "key_like" | "too_large" }[];
  /** The person switched this team's Everywhere rules off on this computer. */
  everywhere_off?: boolean;
  /** The skills the team's owner shared (UX-SKILL-SHARE-2). */
  skills?: TeamRulesReceivedSkill[];
  /** Shared skills this computer did not keep, never by name. */
  refused_skills?: { place: TeamRulesPlace; reason: TeamSkillRefusal }[];
}
/** Why a received team skill is not put where it applies
 *  (`wenlan_types::team::TeamSkillHeld`). */
export type TeamSkillHeld = "yours_used" | "same_name" | "folder_unreadable";
/** Why a received team skill was not kept (`wenlan_types::team::TeamSkillRefusal`). */
export type TeamSkillRefusal = "key_like" | "not_text" | "place_full";
/** One skill a team's owner shared that this computer received
 *  (`wenlan_types::team::TeamRulesReceivedSkill`). */
export interface TeamRulesReceivedSkill {
  name: string;
  place: TeamRulesPlace;
  /** Absent when nothing holds it back. */
  held?: TeamSkillHeld | null;
  description?: string | null;
  /** Its SKILL.md text. */
  text?: string | null;
  approved_at?: string | null;
}
/** What `PUT /api/team/rules/everywhere` changed. */
/** A rule group a team locked, by its `##` heading: why, who and when
 *  (UX-RULE-SHARE-9). It is written last in the AI tools' files, wins over
 *  the person's own rules and stays on with the team's rules off. */
export interface TeamRuleLock { heading: string; reason: "safety" | "permissions"; by?: string | null; at: string }

/** `locked_stay`: how many of the team's Everywhere rules are locked and stay on either way. */
export interface TeamRulesEverywhereAnswer { team?: string | null; url: string; on: boolean; tool_sync_off?: boolean; locked_stay?: number }

export async function teamRulesReceived(): Promise<TeamRulesReceived> { return invoke("team_rules_received"); }
/** Keeps one team's Everywhere rules in this computer's AI tools (`on`) or
 *  out of them; person only. `team` is the team's name or address. The next
 *  sync adds or takes out the team's part. */
export async function teamRulesEverywhere(team: string, on: boolean): Promise<TeamRulesEverywhereAnswer> { return invoke("team_rules_everywhere", { team, on }); }

export async function teamStatus(): Promise<TeamStatus> {
  return invoke("team_status");
}

/** Lists the team memberships remembered on this computer. */
export async function teamMemberships(): Promise<TeamMembershipInfo[]> {
  return invoke("team_memberships");
}

export async function teamRename(name: string): Promise<TeamInfo> {
  return invoke("team_rename", { name });
}

export async function teamAddMember(name: string, spaces: TeamSpaceAccess[], url?: string): Promise<TeamMemberKey> {
  return invoke("team_add_member", { name, spaces, url: url ?? null });
}

export async function teamUpdateMember(id: string, update: { name?: string; spaces?: TeamSpaceAccess[] }): Promise<TeamMember> {
  return invoke("team_update_member", { id, name: update.name ?? null, spaces: update.spaces ?? null });
}

/** Makes a member an admin of the team, or an ordinary member again; the
 *  daemon takes it only from the person. */
export async function teamSetAdmin(id: string, admin: boolean): Promise<TeamMember> {
  return invoke("team_set_admin", { id, admin });
}

export async function teamRemoveMember(id: string): Promise<TeamMember> {
  return invoke("team_remove_member", { id });
}

export async function teamNewMemberKey(id: string, url?: string): Promise<TeamMemberKey> {
  return invoke("team_new_member_key", { id, url: url ?? null });
}

/** A member made by an invite, and the link to give them, shown this once. */
export interface TeamInviteLink {
  member: TeamMember;
  link: string;
}

/** Invites someone who signs in with their own Google or GitHub account.
 *  With an `email`, only an account with that address may use the link. */
export async function teamInvite(name: string, email?: string, spaces: TeamSpaceAccess[] = []): Promise<TeamInviteLink> {
  return invoke("team_invite", { name, email: email ?? null, spaces });
}

/** A new sign-in invite link for a member; the old one stops working. */
export async function teamNewInviteLink(id: string): Promise<TeamInviteLink> {
  return invoke("team_new_invite_link", { id });
}

/** Lets in the account that is waiting on a member's invite. */
export async function teamApproveMember(id: string): Promise<TeamMember> {
  return invoke("team_approve_member", { id });
}

/** A member's account was taken over: every sign-in, AI tool key and linked
 *  account ends, and a new key is made (in the answer, shown once). */
export async function teamMemberCompromised(id: string, url?: string): Promise<TeamMemberKey> {
  return invoke("team_member_compromised", { id, url: url ?? null });
}

/** A member's AI tools, for the owner. */
export async function teamMemberTools(id: string): Promise<TeamToolKey[]> {
  return invoke("team_member_tools", { id });
}

/** Removes one of a member's AI tools; it stops at its next request.
 *  Resolves to the tools left. */
export async function teamRemoveMemberTool(id: string, key: string): Promise<TeamToolKey[]> {
  return invoke("team_remove_member_tool", { id, key });
}

/** Who has a hosted Space without being added one by one: every member
 *  ("read" or "write"), or only those added ("nobody"). */
export async function teamSetEveryone(space: string, everyone: TeamAccess | "nobody"): Promise<void> {
  await invoke("team_host_space", { space, everyone });
}

export async function teamJoin(code: string, key?: string): Promise<TeamJoinResponse> {
  return invoke("team_join", { code, key: key ?? null });
}

/** Makes this computer the team's server: names the team and its owner
 *  (the person here) and turns the team listener on, now and after every
 *  restart. `url` is the address put in invite links. */
export async function teamStart(name: string, person: string, url?: string): Promise<TeamStatus> {
  return invoke("team_start", { name, person, url: url ?? null });
}

/** On Windows, whether other computers get through Windows Firewall to
 *  this computer's team listener; `null` elsewhere (nothing in the way). */
export interface TeamFirewall {
  program: string;
  open: boolean;
  public_network: boolean;
}

export async function teamFirewall(): Promise<TeamFirewall | null> {
  return invoke("team_firewall");
}

/** Lets teammates through Windows Firewall: Windows asks its administrator
 *  once. Rejects with "declined" when the person says no. */
export async function teamFirewallAllow(wall: TeamFirewall): Promise<void> {
  await invoke("team_firewall_allow", { program: wall.program, publicNetwork: wall.public_network });
}

/** Turns the team listener off; the team, its people and Spaces stay. */
export async function teamStop(): Promise<TeamStatus> {
  return invoke("team_stop");
}

/** Keeps the team an invite link is for on this computer, even before any
 *  Space is open to this person. */
export async function teamRememberMembership(code: string): Promise<TeamJoinResponse["me"]> {
  return invoke("team_remember_membership", { code });
}

/** Forgets the team whose server is at `url` (this person left it). */
export async function teamForgetMembership(url: string): Promise<void> {
  await invoke("team_forget_membership", { url });
}

/** Join one of the team server's Spaces into the local Space `localSpace`
 *  (made when it is missing). */
export async function joinTeamSpace(localSpace: string, code: string, serverSpace: string): Promise<SharedSyncCounts> {
  return invoke("join_team_space", { localSpace, code, serverSpace });
}

export async function sharePage(id: string, folder: string): Promise<SharedSyncCounts> {
  return invoke("share_page", { id, folder });
}

export async function stopSharingSpace(space: string): Promise<void> {
  await invoke("stop_sharing_space", { space });
}

export async function stopSharingPage(id: string): Promise<void> {
  await invoke("stop_sharing_page", { id });
}

/** Syncs the whole library with `folder`; `memberId` joins the library the
 *  folder already holds as this person's other computer. `bringTogether` is
 *  the library of `SharedFolder.two_libraries` the person said yes to. */
export async function shareLibrary(folder: string, memberId?: string | null, bringTogether: string | null = null): Promise<SharedSyncCounts> {
  return invoke("share_library", { folder, memberId: memberId ?? null, bringTogether });
}

export async function stopSharingLibrary(): Promise<void> {
  await invoke("stop_sharing_library");
}

export async function setLibraryMainDevice(deviceId: string): Promise<SharedStatus> {
  return invoke("set_library_main_device", { deviceId });
}

/** Where syncing goes when the person turns it on: this computer's Google
 *  Drive (else iCloud Drive), with a library already there taken first.
 *  `folder` is null when the computer has neither. */
export interface SuggestedLibraryFolder {
  folder: string | null;
  cloud: "google_drive" | "icloud" | null;
}

export async function suggestLibraryFolder(): Promise<SuggestedLibraryFolder> {
  return invoke("suggest_library_folder");
}

export async function lookInSharedFolder(folder: string): Promise<SharedFolder | null> {
  const response = await invoke<{ shared: SharedFolder | null }>("look_in_shared_folder", { folder });
  return response.shared;
}

/** What is at a folder path typed on the owner's web build (no folder dialog
 *  there). The daemon answers the person only; `path` is the full path with
 *  `~` expanded, or null when nothing is there. */
export interface FolderCheck {
  exists: boolean;
  is_dir: boolean;
  path: string | null;
  readable: boolean;
}

export function checkFolder(path: string): Promise<FolderCheck> {
  return invoke<FolderCheck>("check_folder", { path });
}

export async function revealSharedFolder(folder: string): Promise<void> {
  await invoke("reveal_shared_folder", { folder });
}

/** One active item of a Space Brief: a line of work home lists under "what
 *  you're working on" until things have a record of their own. `added_at` is
 *  in seconds. */
export interface WorkingOnItem {
  space: string;
  id: string;
  text: string;
  added_at: number;
}

/** Active Brief items across the Spaces the person kept, newest first. */
export async function listWorkingOn(): Promise<WorkingOnItem[]> {
  return invoke("list_working_on");
}

/** One Space's Brief as its page shows it (docs/ux/spec.md, UX-SPACE-1):
 *  where the work stands and what is in progress, newest first, each in the
 *  night's plain line, or the first sentence the AI wrote (`raw`) until the
 *  night writes one. `handed_off_at` is in seconds. */
export interface SpaceBriefView {
  summary: string | null;
  handed_off_at: number | null;
  active: { id: string; line: string; raw: boolean; filled_by_wenlan: boolean }[];
}

/** Null when the Space has no Brief, or nothing in it to show. */
export async function getSpaceBrief(name: string): Promise<SpaceBriefView | null> {
  return invoke("get_space_brief", { name });
}

/** One thing (一件事): a line of work that conversations are sorted into
 *  (docs/ux/spec.md, UX-THING-1). Times are in seconds. */
export interface ThingSummary {
  id: string;
  /** Null until the AI or the person names it. */
  title: string | null;
  /** Who gave the current title: the AI names new things, the person can rename. */
  title_by: "ai" | "person";
  /** One line on where the work stands, as the grouping model wrote it for
   *  the whole thing, else its newest conversation's, else its Brief item text. */
  status_line: string | null;
  spaces: string[];
  last_activity_at: number;
  /** Nothing new for a week, hidden, or a Brief item an AI tool wrote: left
   *  out of "what you're working on" (UX-HOME-6), still
   *  found by search, back on its own with the next conversation (UX-HOME-5).
   *  Absent from an older daemon. */
  quiet?: boolean;
  /** Unix seconds: the newest night that steeped what it settled into
   *  long-term memory and was not taken back (UX-CHAT-5). */
  dreamed_at?: number;
}

export interface ThingSession {
  id: string;
  tool: string;
  title: string | null;
  last_write_at: number;
}

export interface ThingPage {
  id: string;
  title: string;
  /** Whether its conversations wrote the page or read it. */
  via: "wrote" | "read";
  at: number;
}

/** A point its conversations saved: what the thing has worked out so far. */
export interface ThingMemory {
  source_id: string;
  title: string;
  memory_type?: string | null;
  space?: string | null;
  created_at: number;
}

export interface ThingDetail extends ThingSummary {
  sessions: ThingSession[];
  pages: ThingPage[];
  /** Newest first. Older daemons leave it out. */
  memories?: ThingMemory[];
  /** What its nights tidied that can be taken back one at a time
   *  (UX-GRAPH-7), by the memory that stands now. */
  tidied?: ThingTidy[];
  /** Things the AI thinks are the same goal, waiting for the person
   *  (UX-THING-3). Older daemons leave it out. */
  merge_proposals?: { id: string; title: string | null }[];
  /** The newest night that steeped this thing's points, not taken back. */
  dream?: {
    at: number;
    decided: number;
    open: number;
    fresh?: string[];
    /** What the work has come to, written by that night from the standing
     *  points: the page's first paragraph (UX-VIEW-6). Each sentence names
     *  the memories it rests on. Older daemons leave it out. */
    conclusion?: { text: string; points: string[] }[];
  };
  /** Points steeped from it that are still open. */
  open_points?: string[];
  /** Its conversations a night cannot read: the transcript was gone, or the
   *  AI tool keeps none Wenlan can read. */
  unread?: number;
  /** The tools those came from, each once. */
  unread_tools?: string[];
  /** Its conversations due for reading that wait because the latest night
   *  had no AI model. */
  waiting?: number;
  /** Codex is installed, but Wenlan could not make sure it stays out of files. */
  codex_refused?: boolean;
}

/** Where a point on a thing's map stands; apart from its kind, since an
 *  option can be decided or dropped. */
export type ThingMapState = "open" | "decided" | "dropped";

/** One point on a thing's map (docs/ux/spec.md, UX-VIEW-7). `kind` is an open
 *  set the AI picks (question, option, reason, topic, ...); a kind this app
 *  does not know shows as a plain point. */
export interface ThingMapNode {
  id: string;
  /** Null only for the root. */
  parent_id: string | null;
  rank: number;
  kind: string;
  state?: ThingMapState | null;
  label: string;
  by: "you" | "ai" | "local";
  sources: { session_id: string; from?: number | null; to?: number | null; memory_id?: string | null }[];
}

/** A change the AI or Wenlan's model asked for on a point the person wrote
 *  (UX-WHO-2), waiting for them. */
export interface ThingMapProposal {
  id: string;
  by: "ai" | "local";
  change: { op: string; id?: string; label?: string | null; state?: ThingMapState | null };
  created_at: number;
}

export interface ThingMap {
  thing_id: string;
  /** 0 until something writes the map. */
  revision: number;
  nodes: ThingMapNode[];
  edges: { from: string; to: string; kind: string }[];
  proposals?: ThingMapProposal[];
}

/** Things with recent activity first. Empty until things have their own record. */
export async function listThings(): Promise<ThingSummary[]> {
  return invoke("list_things");
}

/** A point a night wrote for a thing that still stands (UX-CHAT-5).
 *  `memory_id` is the memory's `source_id`; `created_at` is Unix seconds. */
export interface ThingNightPoint {
  memory_id: string;
  title: string;
  decided: boolean;
  created_at: number;
}

/** A live thing and the points its nights wrote, oldest point first. */
export interface ThingNightPoints {
  thing_id: string;
  title: string | null;
  spaces: string[];
  /** Off home's "what you're working on" (the same `quiet` as ThingSummary). */
  quiet?: boolean;
  points: ThingNightPoint[];
  /** What its newest night did on the big map (UX-GRAPH-5); absent when its
   *  nights were all taken back, and from older daemons. */
  last_night?: ThingLastNight;
}

/** One night of a thing on the big map: when it ran (Unix seconds), the
 *  points it wrote (memory `source_id`s) and the topics it connected them to. */
export interface ThingLastNight {
  at: number;
  written: string[];
  linked: { memory_id: string; entity_id: string }[];
  /** Memories an AI wrote that the night tidied (UX-GRAPH-7): the one that
   *  stands now, and the ones it took the place of, hidden and kept. */
  tidied?: NightTidied[];
}

/** One tidy on a thing's page: the memory that stands now and the text it
 *  took the place of (UX-GRAPH-7). */
export interface ThingTidy {
  kind: NightTidied["kind"];
  memory_id: string;
  replaced: { source_id: string; text: string }[];
}

/** One tidy a night made (UX-GRAPH-7). */
export interface NightTidied {
  kind: "merge" | "replace" | "update";
  memory_id: string;
  replaced: string[];
  /** What those said, in the same order, for Replay; absent from older daemons. */
  said?: string[];
}

/** Every thing with night points, for the big map. */
export async function listThingNightPoints(): Promise<ThingNightPoints[]> {
  return invoke("list_thing_night_points");
}

export async function getThing(id: string): Promise<ThingDetail> {
  return invoke("get_thing", { id });
}

export async function getThingMap(id: string): Promise<ThingMap> {
  return invoke("get_thing_map", { id });
}

/** The person answers a proposal on a thing's map (UX-WHO-2). */
export async function answerThingMapProposal(
  id: string,
  revision: number,
  proposalId: string,
  accept: boolean,
): Promise<ThingMap> {
  return invoke("answer_thing_map_proposal", { id, revision, proposalId, accept });
}

/** One thing someone said in a conversation (UX-FIND-2). `at` is Unix seconds. */
export interface ConversationLine {
  speaker: "you" | "ai";
  text: string;
  at?: number | null;
}

/** A sentence search found in a conversation, with the line before and after. */
export interface ConversationHit {
  session_id: string;
  tool: string;
  title?: string | null;
  thing_id?: string | null;
  thing_title?: string | null;
  index: number;
  line: ConversationLine;
  before?: ConversationLine | null;
  after?: ConversationLine | null;
}

export interface ConversationLines {
  session_id: string;
  tool: string;
  title?: string | null;
  thing_id?: string | null;
  thing_title?: string | null;
  /** Where `lines` starts in the conversation; a long one returns only its newest lines. */
  first_index?: number;
  lines: ConversationLine[];
}

/** Sentences from AI conversations with every search word, newest conversation first (UX-FIND-1). */
export async function searchConversations(query: string, limit = 5): Promise<ConversationHit[]> {
  return invoke("search_conversations", { query, limit });
}

/** The whole conversation, oldest line first, for "show all" (UX-FIND-2). */
export async function getConversationLines(sessionId: string): Promise<ConversationLines> {
  return invoke("get_conversation_lines", { sessionId });
}

/** One line a memory came from, with the line before and after it (UX-WHO-6). */
export interface SaidLine {
  index: number;
  line: ConversationLine;
  before?: ConversationLine | null;
  after?: ConversationLine | null;
}

/**
 * The lines of its conversation a memory came from; empty when none says the
 * same thing. `kept` lines are the copy the AI tool sent when it saved the
 * memory, because the conversation itself can't be read (a web chat): they
 * open nothing further, and `session_id` may be missing.
 */
export interface MemorySaid {
  session_id?: string | null;
  tool: string;
  kept?: boolean;
  title?: string | null;
  thing_id?: string | null;
  thing_title?: string | null;
  lines: SaidLine[];
}

/** Rejects when the memory has neither a conversation Wenlan can read nor kept lines (UX-WHO-6). */
export async function getMemorySaid(sourceId: string): Promise<MemorySaid> {
  return invoke("get_memory_said", { sourceId });
}

export async function renameThing(id: string, title: string): Promise<ThingSummary> {
  return invoke("rename_thing", { id, title });
}

/** Take a thing off "what you're working on" until its next conversation (UX-HOME-5). */
export async function hideThing(id: string): Promise<ThingSummary> {
  return invoke("hide_thing", { id });
}

/** Answer "these two look like one thing" on a thing's page (UX-THING-3):
 *  merge `otherId` into `id`, or keep them apart so it is not asked again. */
export async function undoThingTidy(id: string, memoryId: string): Promise<ThingSummary> {
  return invoke("undo_thing_tidy", { id, memoryId });
}

export async function undoThingDream(id: string): Promise<ThingSummary> {
  return invoke("undo_thing_dream", { id });
}

/** The one-time pass over old memories (UX-GRAPH-7), while it stands. */
export interface OldMemoryPass {
  /** When it ran, unix seconds. */
  at: number;
  /** Later copies hidden behind an earlier one. */
  merged: number;
  /** Memories about a passed date said again in the past tense. */
  updated: number;
  expired: number;
  confirmed: number;
  filed: number;
}

/** The pass over old memories, or null when it never ran or was taken back. */
export async function getOldMemoryPass(): Promise<OldMemoryPass | null> {
  return invoke("get_old_memory_pass");
}

/** Take the whole pass over old memories back. */
export async function undoOldMemoryPass(): Promise<OldMemoryPass | null> {
  return invoke("undo_old_memory_pass");
}

/** Where one pass over AI tools' memory put each memory it read. */
export interface AiMemoryCounts {
  read: number;
  sensitive: number;
  not_knowledge: number;
  already: number;
  added: number;
  conflicts: number;
  undecided: number;
  updated: number;
  removed: number;
  waiting: number;
}

/** Following AI tools' memory, while it is on. */
export interface AiMemoryFollow {
  /** When the person turned it on, unix seconds. */
  at: number;
  last_at: number;
  counts: AiMemoryCounts;
  by_tool: { tool: string; memories: number }[];
  /** For each tool, what the last read left waiting for a model: not read yet. */
  waiting_by_tool?: { tool: string; memories: number }[];
  /** For each tool, what following brought in that Undo for it takes back. */
  brought_in?: { tool: string; memories: number }[];
  /** Tools the person stopped following; the others still are. */
  stopped?: string[];
}

export interface AiMemoryStatus {
  /** Memories on hold until the person decides. */
  held?: number;
  /** Memories each AI tool keeps on this computer. */
  found: { tool: string; memories: number }[];
  /** A model to read them with is set up. */
  ready: boolean;
  /** Codex is installed, but Wenlan could not make sure it stays out of files. */
  codex_refused?: boolean;
  import: AiMemoryFollow | null;
  /** Why following, though on, cannot read the tools now, and what to do. */
  problem?: string;
  /** The tools are being read now (or right after the read already running). */
  reading?: boolean;
  /** The person turned it off: it stays off until they turn it on again.
   *  With `import` null and this unset nobody decided, and it starts by
   *  itself once background AI is ready and a tool keeps memories here. */
  off?: boolean;
  /** What the person has not been told yet about what came in by itself. */
  notice?: AiMemoryNotice | null;
}

/** What the person is told once after following brought something in. */
export interface AiMemoryNotice {
  memories: number;
  /** The tools they came from, as named to the person. */
  tools: string[];
  /** More are waiting to be read, or being read now. */
  more?: boolean;
  text: string;
  how: string;
}

/** What AI tools remember on this computer, and following, if it is on. */
export async function getAiMemoryImport(): Promise<AiMemoryStatus> {
  return invoke("get_ai_memory_import");
}

/** Asks whether this window is the one that tells the person, once, what
 *  came in by itself: the notice comes back to one asker only. */
export async function tellAiMemoryImport(): Promise<{ notice: AiMemoryNotice | null }> {
  return invoke("tell_ai_memory_import");
}

/** Turn following AI tools' memory on again (it is on by itself until the
 *  person turns it off); a pass runs now. */
export async function startAiMemoryImport(): Promise<AiMemoryFollow> {
  return invoke("start_ai_memory_import");
}

/** Turn following off: what it brought in and nobody edited is taken back. */
export async function stopAiMemoryImport(): Promise<{ undone: AiMemoryFollow | null }> {
  return invoke("stop_ai_memory_import");
}

/** Undo for one tool: what following brought in from it is taken back, and
 *  that tool is no longer followed; the others still are. */
export async function undoAiMemoryTool(tool: string): Promise<{ tool: string; taken_back: number; import: AiMemoryFollow | null }> {
  return invoke("undo_ai_memory_tool", { tool });
}

/** Follow a tool the person stopped following again; it is read in the background, now or right after a pass already running. */
export async function followAiMemoryTool(tool: string): Promise<AiMemoryFollow> {
  return invoke("follow_ai_memory_tool", { tool });
}

/** Take back the whole night on the big map (UX-GRAPH-5): every thing whose
 *  newest night ran at or after `since` (Unix seconds, local midnight). */
export async function undoNights(since: number): Promise<{ things: number; points: number }> {
  return invoke("undo_nights", { since });
}

export async function answerThingMerge(id: string, otherId: string, merge: boolean): Promise<ThingSummary> {
  return invoke("answer_thing_merge", { id, otherId, merge });
}

/** Move a conversation out of one thing into another, or into a new thing
 *  named `newTitle`, in one step (UX-THING-1). Its other things stay. */
export async function moveSessionThing(
  sessionId: string,
  fromThingId: string,
  target: { thingId: string } | { newTitle: string },
): Promise<ThingSummary> {
  return invoke("move_session_thing", {
    sessionId,
    fromThingId,
    toThingId: "thingId" in target ? target.thingId : null,
    newTitle: "newTitle" in target ? target.newTitle : null,
  });
}

export async function getSpace(name: string): Promise<Space | null> {
  return invoke("get_space", { name });
}

export async function createSpace(
  name: string,
  description?: string,
): Promise<Space> {
  return invoke("create_space", { name, description: description ?? null });
}

export async function updateSpace(
  name: string,
  newName: string,
  description?: string,
): Promise<Space> {
  return invoke("update_space", { name, newName, description: description ?? null });
}

export async function deleteSpace(name: string): Promise<void> {
  return invoke("delete_space", { name });
}

// ── A Space bound to a git repository ──────────────────────────────────
// Mirrors `wenlan_types::repo_wiki`. The daemon writes the Space's code
// pages into a folder of the repository and opens a pull request.

export type RepoWikiAgent = "claude" | "codex" | "cursor" | "copilot";

/** Where the daily update runs: this computer, or GitHub Actions. */
export type RepoWikiRunner = "computer" | "github";

export interface RepoWikiDaily {
  enabled: boolean;
  /** Local hour, 0 to 23, after which the day's update starts. */
  hour: number;
  agent: RepoWikiAgent;
  runs_on?: RepoWikiRunner;
}

export type RepoWikiPublishStatus =
  | "no_changes"
  | "pr_opened"
  | "pr_updated"
  | "pushed"
  | "nothing_to_publish";

export interface RepoWikiPublishResult {
  status: RepoWikiPublishStatus;
  pages: number;
  left_out: number;
  waiting: number;
  branch?: string | null;
  pr_url?: string | null;
  compare_url?: string | null;
  /** Doc fixes in this update's pull request. */
  doc_fixes?: number;
  /** Wiki pages edited in the repository and taken back into Wenlan. */
  taken_back?: number;
  /** Wiki pages changed in the repository while Wenlan changed them too: they wait as a revision card. */
  kept?: number;
  /** Unix seconds. */
  at: number;
}

export type RepoDocFixState = "pending" | "in_pr" | "dismissed";

export interface RepoDocCode {
  path: string;
  line_start: number;
  line_end: number;
}

/** A sentence of one of the repository's own docs the code no longer agrees with. */
export interface RepoDocFix {
  id: string;
  path: string;
  old_text: string;
  new_text: string;
  reason: string;
  code?: RepoDocCode[];
  /** For a fix from a page the doc follows: the page's line it rests on. */
  page?: { page_id: string; version: number; quote: string } | null;
  state: RepoDocFixState;
  /** Unix seconds. */
  found_at: number;
}

export interface RepoDocCheck {
  /** Unix seconds. */
  at: number;
  docs: number;
}

export interface RepoWikiBinding {
  space: string;
  repo_root: string;
  folder: string;
  remote_url?: string | null;
  daily?: RepoWikiDaily | null;
  last_publish?: RepoWikiPublishResult | null;
  last_daily_run?: string | null;
  doc_fixes?: RepoDocFix[];
  doc_check?: RepoDocCheck | null;
  /** Wiki page files the repository keeps as people wrote them, reported once. */
  kept_edits?: string[];
}

export interface RepoDocsReply {
  fix?: RepoDocFix | null;
  open: number;
}

export interface RepoWikiCandidate {
  repo_root: string;
  pages: number;
  remote_url?: string | null;
}

export interface RepoWikiSuggestion {
  candidates: RepoWikiCandidate[];
}

export async function getRepoWiki(space: string): Promise<RepoWikiBinding | null> {
  return invoke("get_repo_wiki", { space });
}

export async function suggestRepoWiki(space: string): Promise<RepoWikiSuggestion> {
  return invoke("suggest_repo_wiki", { space });
}

/** Bind `space` to the repository holding `repoRoot`, or change its folder or
 *  daily update. Leaving `daily` out keeps the current daily setting. */
export async function bindRepoWiki(
  space: string,
  repoRoot: string,
  folder?: string,
  daily?: RepoWikiDaily,
): Promise<RepoWikiBinding> {
  return invoke("bind_repo_wiki", {
    space,
    repoRoot,
    folder: folder ?? null,
    daily: daily ?? null,
  });
}

export async function unbindRepoWiki(space: string): Promise<void> {
  return invoke("unbind_repo_wiki", { space });
}

/** Put the current pages into the repository; no AI rewrites anything. */
export async function publishRepoWiki(space: string): Promise<RepoWikiPublishResult> {
  return invoke("publish_repo_wiki", { space });
}

/** Decline a doc fix: it leaves the pull request on the next update. */
export async function dismissRepoDocFix(space: string, id: string): Promise<RepoDocsReply> {
  return invoke("dismiss_repo_doc_fix", { space, id });
}

/** Where the daily workflow file stands in the repository. */
export type RepoWikiWorkflowState = "in_repo" | "in_pr" | "missing";

export interface RepoWikiGithubRun {
  /** RFC 3339. */
  at: string;
  url: string;
  status: string;
  conclusion?: string | null;
  pr_url?: string | null;
}

/** What a daily update on GitHub still needs, and how it last went. */
export interface RepoWikiGithubStatus {
  /** `owner/name`; absent when `origin` is not on GitHub. */
  repo?: string | null;
  gh_ready: boolean;
  workflow: RepoWikiWorkflowState;
  secret?: boolean | null;
  can_open_prs?: boolean | null;
  last_run?: RepoWikiGithubRun | null;
  actions_url?: string | null;
}

export type RepoWikiGithubRequest =
  | { action: "claude_token" }
  | { action: "api_key"; key: string }
  | { action: "allow_pull_requests" };

export async function getRepoWikiGithub(space: string): Promise<RepoWikiGithubStatus> {
  return invoke("get_repo_wiki_github", { space });
}

export async function setupRepoWikiGithub(
  space: string,
  request: RepoWikiGithubRequest,
): Promise<RepoWikiGithubStatus> {
  return invoke("setup_repo_wiki_github", { space, request });
}

export interface MoveSpaceResponse {
  affected: number;
}

export async function moveSpace(from: string, to: string): Promise<MoveSpaceResponse> {
  return invoke("move_space", { from, to });
}

export async function confirmSpace(name: string): Promise<void> {
  return invoke("confirm_space", { name });
}

/** The person's own order for the sidebar's Spaces and folders, kept with the
 *  library. Rows are `space:<id>` or `folder:<top-level path>`; `shown` is null
 *  until the person first arranges the list; `inside` is a folder's path and
 *  the names of the folders in it. */
export interface SidebarOrder { shown: string[] | null; more: string[]; inside: Record<string, string[]>; }
export function getSidebarOrder(): Promise<SidebarOrder> {
  return invoke("get_sidebar_order");
}
/** One change to the About you page; `by` is missing for the person's own. */
export interface AboutYouChange { id: string; at: number; by?: string | null; added?: string[]; removed?: string[]; }
/** The person's page of facts about themself (`USER.md`), not a page of the library. */
export interface AboutYou { text: string; lines: string[]; version: string; last_change?: AboutYouChange | null; untold?: AboutYouChange[]; }
export interface AboutYouChanged { page: AboutYou; change?: AboutYouChange | null; told: string; }
export function getAboutYou(): Promise<AboutYou> {
  return invoke("get_about_you");
}
/** `base` is the text the edit started from; Wenlan merges what changed
    since. The same `id` sent again is saved once. */
export function saveAboutYou(text: string, base: string, id: string): Promise<AboutYouChanged> {
  return invoke("save_about_you", { text, base, id });
}
export function undoAboutYou(id: string): Promise<AboutYouChanged> {
  return invoke("undo_about_you", { id });
}
export function setSidebarOrder(order: SidebarOrder): Promise<SidebarOrder> {
  return invoke("set_sidebar_order", { order });
}

export async function reorderSpace(name: string, newOrder: number): Promise<void> {
  return invoke("reorder_space", { name, newOrder });
}

export async function toggleSpaceStarred(name: string): Promise<boolean> {
  return invoke("toggle_space_starred", { name });
}

export async function setDocumentSpace(
  source: string,
  sourceId: string,
  spaceId: string,
): Promise<void> {
  return invoke("set_document_space", { source, sourceId, spaceId });
}

// ── Session Snapshots ───────────────────────────────────────────────────

export interface SessionSnapshot {
  id: string;
  activity_id: string;
  started_at: number;
  ended_at: number;
  primary_apps: string[];
  summary: string;
  tags: string[];
  capture_count: number;
}

export async function getSessionSnapshots(limit?: number): Promise<SessionSnapshot[]> {
  return invoke("get_session_snapshots", { limit: limit ?? 10 });
}

export interface SnapshotCapture {
  source_id: string;
  app_name: string;
  window_title: string;
  timestamp: number;
  source: string;
}

export async function getSnapshotCaptures(snapshotId: string): Promise<SnapshotCapture[]> {
  return invoke("get_snapshot_captures", { snapshotId });
}

export interface SnapshotCaptureWithContent {
  source_id: string;
  app_name: string;
  window_title: string;
  timestamp: number;
  source: string;
  content: string;
  summary: string | null;
}

export async function getSnapshotCapturesWithContent(snapshotId: string): Promise<SnapshotCaptureWithContent[]> {
  return invoke("get_snapshot_captures_with_content", { snapshotId });
}

export async function deleteSnapshot(snapshotId: string): Promise<void> {
  return invoke("delete_snapshot", { snapshotId });
}

// ── Memory Facets ───────────────────────────────────────────────────

export type MemoryType = 'identity' | 'preference' | 'decision' | 'lesson' | 'gotcha' | 'fact';

export interface MemoryFacet {
  type: MemoryType;
  label: string;
  color: string;
  description: string;
}

export const MEMORY_FACETS: MemoryFacet[] = [
  { type: 'identity', label: 'Identity', color: 'indigo', description: 'Who you are, always injected into context' },
  { type: 'preference', label: 'Preference', color: 'orange', description: 'How you like things done, always injected' },
  { type: 'decision', label: 'Decision', color: 'amber', description: 'Choices made with rationale and tradeoffs' },
  { type: 'lesson', label: 'Lesson', color: 'emerald', description: 'Positive learnings to reuse later' },
  { type: 'gotcha', label: 'Gotcha', color: 'red', description: 'Traps, failures, and warnings to avoid' },
  { type: 'fact', label: 'Fact', color: 'zinc', description: 'Durable knowledge, standard hybrid search' },
];

// Canonical memory-type colors aligned with Wenlan's --mem-accent-* palette:
//   identity  -> indigo  (--mem-accent-indigo: depth, foundational)
//   preference -> orange (--mem-accent-warm: personal, warm)
//   decision  -> amber   (--mem-accent-amber: weight, decisive)
//   lesson    -> emerald (--mem-accent-sage: reusable learning)
//   gotcha    -> red     (warning, avoid)
//   fact      -> zinc    (neutral, informational)
//   goal      -> emerald (legacy rows only)
export const FACET_COLORS: Record<string, string> = {
  identity: "bg-indigo-500/20 text-indigo-700 dark:text-indigo-400 border-indigo-500/30",
  preference: "bg-orange-500/20 text-orange-700 dark:text-orange-400 border-orange-500/30",
  decision: "bg-amber-500/20 text-amber-700 dark:text-amber-400 border-amber-500/30",
  lesson: "bg-emerald-500/20 text-emerald-700 dark:text-emerald-400 border-emerald-500/30",
  gotcha: "bg-red-500/20 text-red-700 dark:text-red-400 border-red-500/30",
  fact: "bg-zinc-500/20 text-zinc-700 dark:text-zinc-400 border-zinc-500/30",
  goal: "bg-emerald-500/20 text-emerald-700 dark:text-emerald-400 border-emerald-500/30",
};

// One agent-slug prettifier for every surface (list row, card, detail).
export const AGENT_DISPLAY: Record<string, string> = KNOWN_CLIENT_DISPLAY_NAMES;

export function agentDisplayName(slug: string | null | undefined): string | null {
  if (!slug) return null;
  return resolveAgentDisplayName(slug);
}

export type StabilityTier = "protected" | "standard" | "ephemeral";

export const STABILITY_TIERS: Record<string, StabilityTier> = {
  identity: "protected",
  preference: "protected",
  fact: "standard",
  decision: "standard",
  lesson: "standard",
  gotcha: "standard",
  goal: "protected",
};

export interface PendingRevision {
  source_id: string;
  content: string;
  source_agent: string | null;
}

/**
 * What a staged revision proposes to rewrite. The daemon resolves this; never
 * infer it from an id prefix or from `source_agent`.
 *
 * `target_source_id` is a `memories.source_id` for `"memory"` and a `pages.id`
 * for `"page"`. Both are accepted and dismissed through the same two verbs, but
 * the "before" side of the diff comes from a different read
 * (`getMemoryDetail` vs `getPage`).
 */
export type RevisionTargetKind = "memory" | "page";

export interface PendingRevisionItem {
  target_source_id: string;
  revision_source_id: string;
  revision_content: string;
  source_agent: string | null;
  last_modified: number;
  target_kind: RevisionTargetKind;
  /** Why a page revision card needs review: "authored", "locked",
   * "background", "owned" or "maybe_owned". Absent when the daemon cannot say (memory revisions, old cards). */
  review_reason?: string | null;
  /** With review_reason "follows": the title of the page this locked page follows. */
  follows_title?: string | null;
  /** The shared Space member whose change this card is ("shared_ai:<id>" or
   * "shared_person:<id>"). Absent for cards made on this computer. */
  edited_by?: string | null;
}

export interface RevisionAcceptResponse {
  target_source_id: string;
  revision_source_id: string;
  wrote: boolean;
  /** Tools whose rule file this accept left as it is: each needs review first (UX-SKILL-39). */
  skipped_tools?: SkippedTool[];
}

export interface RevisionDismissResponse {
  target_source_id: string;
  /** False: rejecting a card writes nothing to the page or memory. */
  wrote: boolean;
  dismissed?: boolean;
}

export interface ContradictionDismissResponse {
  source_id: string;
  wrote: boolean;
}

export interface MemoryVersionItem {
  source_id: string;
  title: string;
  content: string;
  memory_type: string | null;
  confirmed: boolean;
  supersedes: string | null;
  last_modified: number;
}

export interface MemoryRevisionEntry {
  source_id: string;
  depth: number;
  title: string;
  content_preview: string;
  last_modified: number;
  source_agent?: string | null;
  supersede_mode?: string | null;
  delta_summary?: string | null;
}

export interface ListMemoryRevisionsResponse {
  current_source_id: string;
  chain_depth: number;
  entries: MemoryRevisionEntry[];
}

export interface PageChangelogEntry {
  version: number;
  at: number;
  edited_by: string;
  delta_summary?: string | null;
  incoming_source_ids?: string[] | null;
  citations_summary?: string | null;
  /** The agent behind an `agent_refresh` write (the `x-agent-name` header). */
  agent?: string | null;
  /** Numeric twin of `delta_summary`; absent on entries written before them. */
  char_delta?: number | null;
  sources_added?: number | null;
  sources_removed?: number | null;
  /** For a version taken from a shared folder: the version edited here at the same time that lost to it. */
  concurrent_with?: number | null;
  /** The person's own words when they asked the AI tool for this change (`edited_by` is `person_asked`). */
  person_asked?: string | null;
  /** The earlier version this one put back. */
  restored_from?: number | null;
  /** The whole page text at this version, with `includeText` (UX-HIST-2). */
  text?: string | null;
}

export type PageHistoryKind = "person_edit" | "ai_edit" | "source_update" | "archived" | "restored";

/** The page a `source_update` history item is about. */
export interface PageHistorySource {
  page_id: string;
  title: string;
  /** The version the source got. */
  version: number;
  /** The source version this page was last checked against. */
  relied_on_version: number;
  /** True while this page has not been checked against `version` yet. */
  pending: boolean;
  /** The source's text at `version`, with `includeText`. */
  text?: string | null;
}

/** One change in a page's one history (UX-HIST-1), newest first. */
export interface PageHistoryItem {
  kind: PageHistoryKind;
  /** Unix seconds. */
  at: number;
  version?: number | null;
  edited_by?: string | null;
  agent?: string | null;
  delta_summary?: string | null;
  /** The page text after an edit, with `includeText`. */
  text?: string | null;
  source?: PageHistorySource | null;
  changed_sentences?: number | null;
  /** The person's own words when they asked the AI tool for this change. */
  person_asked?: string | null;
  /** The earlier version this one put back. */
  restored_from?: number | null;
  /** Your saves listed as one change (UX-HIST-3): the run's first version; `version` is its last. */
  first_version?: number | null;
}

export interface ListPageRevisionsResponse {
  page_id: string;
  current_version: number;
  user_edited: boolean;
  stale_reason?: string | null;
  entries: PageChangelogEntry[];
  /** The page's one history: your edits, the AI's, and new versions of the pages it relies on. */
  history?: PageHistoryItem[];
}

// ── Memory Page ─────────────────────────────────────────────────────

/** Lifecycle state of an entity: `detected` entities are the automatic index
 * the system grows and prunes itself; `established` entities have earned
 * substance and appear in the Wiki; `archived` entities stay resolvable so a
 * recurring mention does not mint a duplicate. */
export type EntityStatus = "detected" | "established" | "archived";

export interface Entity {
  id: string;
  name: string;
  entity_type: string;
  domain: string | null;
  space?: string | null;
  source_agent: string | null;
  confidence: number | null;
  confirmed: boolean;
  created_at: number;
  updated_at: number;
  /** Former names it absorbed by a merge or an alias (lowercase). Older daemons leave it out. */
  aliases?: string[];
  /** Number of memories linked to this entity. Zero for a freshly detected entity. */
  memory_count: number;
  status: EntityStatus;
  /** How the entity became established: "manual", "auto:memories",
   * "auto:citation", or null while detected or archived-before-established. */
  established_by: string | null;
}

/** `POST /api/memory/entities` (legacy list) and `POST /api/memory/entities/query`
 * filter. Every field is optional; `limit`/`offset` are ignored by the legacy route. */
export interface ListEntitiesRequest {
  entity_type?: string;
  space?: string;
  status?: EntityStatus;
  /** Inclusive lower bound on linked-memory count. */
  min_memories?: number;
  /** Inclusive upper bound on linked-memory count. */
  max_memories?: number;
  /** Case-insensitive substring match on name and aliases. */
  query?: string;
  /** Page size for `/query`; default 100, clamped to 1000. */
  limit?: number;
  offset?: number;
}

export interface ListEntitiesResponse {
  entities: Entity[];
  total: number;
}

/** Which entities a bulk archive/restore acts on: explicit `ids`, or every
 * entity matching `filter` (whose `limit`/`offset` are ignored). Exactly one
 * must be present. */
export interface EntitySelection {
  ids?: string[];
  filter?: ListEntitiesRequest;
}

export interface ArchiveEntitiesRequest extends EntitySelection {
  dry_run: boolean;
}

export interface RestoreEntitiesRequest extends EntitySelection {
  dry_run: boolean;
}

export interface EntityBulkResponse {
  count: number;
  entity_ids: string[];
  dry_run: boolean;
}

export interface Observation {
  id: string;
  entity_id: string;
  content: string;
  source_agent: string | null;
  confidence: number | null;
  confirmed: boolean;
  created_at: number;
}

export interface RelationWithEntity {
  id: string;
  relation_type: string;
  direction: string;
  entity_id: string;
  entity_name: string;
  entity_type: string;
  source_agent: string | null;
  created_at: number;
}

export interface EntityDetail {
  entity: Entity;
  observations: Observation[];
  relations: RelationWithEntity[];
}

export interface EntitySearchResult {
  entity: Entity;
  distance: number;
}

/** A relation edge from the bulk graph read: both endpoints by id. */
export interface GraphRelation {
  id: string;
  from_entity: string;
  to_entity: string;
  relation_type: string;
  source_agent: string | null;
  created_at: number;
}

/** A memory drawn as a graph node. */
export interface GraphMemoryNode {
  source_id: string;
  title: string;
  memory_type: string | null;
  space: string | null;
  confirmed: boolean;
  last_modified: number;
}

/** A memory-to-entity link, drawn as an edge. */
export interface GraphMemoryLink {
  memory_id: string;
  entity_id: string;
}

/** A wiki page drawn as a graph node. Entity shadow pages are not wiki pages
 *  and never appear here — the entity itself is already the node. The daemon
 *  sends no community for a page (neither store can answer it honestly); the
 *  map derives one by inheritance, see cartography.ts. */
export interface GraphPageNode {
  id: string;
  title: string;
  space: string | null;
  creation_kind: string;
  entity_id: string | null;
  /** RFC 3339, as `pages.last_modified` stores it. */
  last_modified: string;
}

/** One endpoint of a page link: which collection to look the id up in. */
export interface GraphRef {
  kind: "page" | "entity" | "memory";
  id: string;
}

/** A typed edge with a page on at least one end. */
export interface GraphPageLink {
  from: GraphRef;
  to: GraphRef;
  link_type: "wikilink" | "about" | "cites";
}

/**
 * The whole knowledge graph for the current space scope in one read. Replaces
 * the per-entity detail fan-out the Graph view used to do, which could only
 * afford the first 20 entities.
 */
export interface KnowledgeGraph {
  entities: Entity[];
  relations: GraphRelation[];
  memories: GraphMemoryNode[];
  memory_links: GraphMemoryLink[];
  pages: GraphPageNode[];
  page_links: GraphPageLink[];
}

export interface MemoryItem {
  on_hold?: string | null;
  source_id: string;
  title: string;
  content: string;
  summary: string | null;
  source_text?: string | null;
  memory_type: string | null;
  domain: string | null;
  space?: string | null;
  source_agent: string | null;
  confidence: number | null;
  confirmed: boolean;
  stability?: "new" | "learned" | "confirmed";
  pinned: boolean;
  supersedes: string | null;
  last_modified: number;
  chunk_count: number;
  entity_id?: string | null;
  quality?: string | null;
  is_recap?: boolean;
  enrichment_status?: string;
  supersede_mode?: string;
  /**
   * True when an `'archive'`-mode superseder replaced this memory. The row stays
   * listed — `'archive'` keeps the predecessor visible but muted — and the UI
   * fades and labels it. Distinct from `supersede_mode`, which is this row's
   * behaviour toward the rows *it* supersedes.
   */
  is_archived?: boolean;
  pending_revision?: boolean;
  merged_from?: string[] | null;
  /** The AI conversation that wrote this memory (`ses_...`), when one did. */
  session_id?: string | null;
  /**
   * True for an imported chat turn: the conversation's original text, not a
   * fact, preference, identity or decision the person holds (UX-ADD-4).
   */
  conversation_text?: boolean;
  structured_fields?: string | null;  // JSON string from Rust
  retrieval_cue?: string | null;
  access_count?: number;
  version?: number;
  changelog?: Array<{
    version: number;
    at: number;
    delta: string;
    source_agent?: string | null;
    incoming_source_id?: string | null;
  }>;
}

export interface DomainInfo {
  name: string;
  count: number;
}

export interface TypeBreakdown {
  memory_type: string;
  count: number;
}

export interface MemoryStats {
  total: number;
  new_today: number;
  confirmed: number;
  domains: DomainInfo[];
  by_type?: TypeBreakdown[];
  entity_linked?: number;
  enrichment_pending?: number;
  /** Memories first saved today; absent from an older daemon. */
  saved_today?: number;
}

// ── Pages ───────────────────────────────────────────────────────────

export interface PdfCitationTarget {
  attachment_key: string;
  pdf_digest: string;
  page: number;
  quote: string;
}

export interface PageCitation {
  historical?: boolean;
  pdf_target?: PdfCitationTarget;
  occurrence: number;
  marker: number;
  source_kind: "memory" | "external_url" | "external_file" | "authored";
  locator: string;
  score: number;
  /** "verified" only after a model read the source and found the words that back the sentence. */
  status: "verified" | "unverified" | "unevaluated";
  scope: "sentence" | "paragraph";
  /** The model that read the source. Absent when none did; "unread/…" when none could settle it. */
  checked_by?: string;
}

/**
 * Both M5 truth axes for one page. Only ever present when this `Page` came
 * back from an explicit-browse call (`listPagesExplicitBrowse`,
 * `getPage(id, "explicit")`) against a daemon
 * whose truth cutover has begun — see `useTruthStatus`. `supported` and
 * `human_reviewed` are independent axes; neither implies the other, and
 * neither is the same thing as `Page.review_status` above (a pre-existing,
 * separate distillation-faithfulness signal).
 */
export interface PageTruth {
  supported: boolean;
  /** Three-state support. Older daemons omit it; read it through `pageSupport`. */
  support?: "supported" | "unsupported" | "unevaluated" | "unknown";
  human_reviewed: boolean;
}

/** The support axis in three states. A daemon that predates `support`, or a
 * word this build does not know, reads as unevaluated: never as a verdict. */
export function pageSupport(truth: PageTruth): "supported" | "unsupported" | "unevaluated" {
  if (truth.support === "supported" || truth.support === "unsupported" || truth.support === "unevaluated") return truth.support;
  return truth.supported ? "supported" : "unevaluated";
}

/** Where the daemon stands on the M5 truth cutover. See `useTruthStatus`. */
export interface TruthStatus {
  cutover_generation: number;
  contract_version: number;
}

export interface Page {
  /** Live Markdown projection filename, relative to the daemon knowledge root.
   * null means no verified file; absent on older daemon versions. */
  storage_path?: string | null;
  /** Initial draft destination. Active pages are located by storage_path. */
  folder_path?: string | null;
  projection_status?: string | null;
  projection_error?: string | null;
  id: string;
  title: string;
  summary: string | null;
  content: string;
  entity_id: string | null;
  domain: string | null;
  space?: string | null;
  source_memory_ids: string[];
  version: number;
  status: string;
  /** How this Page entered the inventory. Missing on older daemon versions. */
  creation_kind?: string | null;
  /** Trust state for an already-persisted Page; distinct from page candidates. */
  review_status?: string | null;
  created_at: string;
  last_compiled: string;
  last_modified: string;
  // Staleness tracking (added in migration 40)
  sources_updated_count?: number;
  stale_reason?: string | null;
  /**
   * Why the last automatic re-synthesis of this stale page was discarded
   * (today: the citation verification gate). Set only while the page is
   * blocked; the daemon clears it on every successful write and on new
   * source changes. Missing on older daemon versions (migration 127).
   */
  refresh_blocked_reason?: string | null;
  selection_impacts?: { reason: "selection_removed" | "disconnected" | "unknown"; titles: string[]; unavailable: boolean }[];
  /** Readable historical memories on a detail read. Never page inputs. */
  detached_memory_ids?: string[];
  user_edited?: boolean;
  /** Who wrote the page's last version (`page_history.edited_by`), such as
   *  `shared_person:<member>` for another member of a shared Space. */
  last_edited_by?: string | null;
  /** When the person last edited the page, unix seconds; null or missing when
   *  no recent edit is theirs. */
  human_edited_at?: number | null;
  /** Review lock: machine writes wait as revision cards. Omitted while false. */
  review_required?: boolean;
  /**
   * The notes this note relies on, in any state. Present on a page read, absent
   * when the note relies on nothing and on every inventory/list entry.
   */
  basis?: BasisRef[];
  /**
   * The lines of code this note relies on, in any state. Present on a page
   * read, absent when the note relies on no code and on every list entry.
   */
  code_basis?: CodeBasisRef[];
  citations?: PageCitation[];
  /**
   * Both M5 truth axes, present only when this page was fetched via an
   * explicit-browse call and the daemon's truth cutover is live. Absent
   * (not `null`) on every automatic/background read by daemon contract.
   */
  truth?: PageTruth | null;
}

export interface RenamePageResponse {
  id: string;
  title: string;
  version: number;
  /** Other pages in the same Space whose [[links]] now name the new title. */
  links_updated?: number;
  /** Pages set to "Ask me first" whose link update waits for review. */
  links_pending_review?: number;
  /** Pages that still link by the old title. */
  links_not_updated?: number;
}

export async function renamePage(
  id: string,
  title: string,
  expectedVersion: number,
): Promise<RenamePageResponse> {
  return invoke("rename_page", { id, title, expectedVersion });
}

export interface RestorePageResponse {
  id: string;
  title: string;
  version: number;
  status: "active";
  projection_status: "synced" | "pending" | "hidden" | "not_configured";
  projection_error?: string;
  /** Restored under a new title: pages whose [[links]] now name it, as for a rename. */
  links_updated?: number;
  /** Pages set to "Ask me first" whose link update waits for review. */
  links_pending_review?: number;
  /** Pages that still link by the old title. */
  links_not_updated?: number;
}

/** Why the daemon refused a restore. Switch on this, never on the text. */
export type RestorePageErrorCode =
  | "page_version_conflict"
  | "page_title_taken"
  | "page_not_archived"
  | "page_title_fixed"
  | "page_not_restorable";

const RESTORE_PAGE_ERROR_CODES: readonly RestorePageErrorCode[] = [
  "page_version_conflict",
  "page_title_taken",
  "page_not_archived",
  "page_title_fixed",
  "page_not_restorable",
];

export class RestorePageApiError extends Error {
  readonly name = "RestorePageApiError";

  constructor(
    message: string,
    readonly code: RestorePageErrorCode,
    readonly currentVersion?: number,
  ) {
    super(message);
  }
}

export function parseRestorePageError(error: unknown): RestorePageApiError | null {
  const text = pageDraftErrorText(error);
  const objectStart = text.indexOf("{");
  if (objectStart < 0) return null;
  let payload: unknown;
  try {
    payload = JSON.parse(text.slice(objectStart));
  } catch {
    return null;
  }
  if (typeof payload !== "object" || payload === null) return null;
  const code = Reflect.get(payload, "code");
  if (!RESTORE_PAGE_ERROR_CODES.includes(code as RestorePageErrorCode)) return null;
  const message = Reflect.get(payload, "error");
  const currentVersion = Reflect.get(payload, "current_version");
  return new RestorePageApiError(
    typeof message === "string" && message.trim() !== "" ? message : text,
    code as RestorePageErrorCode,
    typeof currentVersion === "number" ? currentVersion : undefined,
  );
}

/** Restore an archived page as the same page. A refusal rejects with a
 * {@link RestorePageApiError}; anything else rejects unchanged. */
export async function restorePage(
  id: string,
  expectedVersion: number,
  title?: string,
): Promise<RestorePageResponse> {
  try {
    return await invoke<RestorePageResponse>("restore_page", { id, expectedVersion, title });
  } catch (error) {
    throw parseRestorePageError(error) ?? error;
  }
}

/** `kept_by`: the Space, team, linked vault or section (Rules, Skills) whose own folder this is, so it is not renamed here. */
export interface KnowledgeFolder { path: string; parent_path: string; name: string; kept_by?: "space" | "team" | "vault" | "section"; kept_name?: string; }
export interface KnowledgeFoldersResponse { folders: KnowledgeFolder[]; truncated: boolean; }
export function knowledgeFoldersList(): Promise<KnowledgeFoldersResponse> {
  return invoke("knowledge_folders_list");
}
export function knowledgeFolderCreate(parentPath: string, name: string): Promise<{ path: string }> {
  return invoke("knowledge_folder_create", { parentPath, name });
}
export function knowledgeFolderRename(path: string, name: string): Promise<{ path: string }> {
  return invoke("knowledge_folder_rename", { path, name });
}
/** Deletes a folder. One that holds pages stays, and `ask_about` names them;
 * `drafts` of those are still being written and would stay, outside the folder.
 * `shownPages` is the person's yes to exactly the ones named. */
export function knowledgeFolderDelete(path: string, shownPages?: string[]): Promise<{ path: string; archived_pages: number; ask_about?: string[]; drafts?: number }> {
  return invoke("knowledge_folder_delete", { path, shownPages });
}
export function pageMove(id: string, expectedStoragePath: string, folderPath: string, operationId: string): Promise<{ storage_path: string }> {
  return invoke("page_move", { id, expectedStoragePath, folderPath, operationId });
}
export function pageSetSpace(id: string, space: string | null, expectedVersion: number): Promise<{ version: number }> {
  return invoke("page_set_space", { id, space, expectedVersion });
}

export interface CreatePageInput {
  title: string;
  content: string;
  space: string | null;
}

export interface CreatePageResponse {
  id: string;
  attached_to?: string | null;
  warnings: string[];
}

export interface PageDraftSnapshotInput {
  title: string;
  content: string;
  space: string | null;
}

export interface PageDraftWriteInput extends PageDraftSnapshotInput {
  clientDraftId: string;
  folderPath?: string;
}

export interface UpdatePageDraftInput extends PageDraftSnapshotInput {
  id: string;
  expectedVersion: number;
}

export interface PageDraftVersionInput {
  id: string;
  expectedVersion: number;
}

export type PageDraftErrorCode =
  | "draft_version_conflict"
  | "page_title_conflict"
  | "page_draft_not_found"
  | "page_draft_id_conflict";

type PageDraftErrorPayload = {
  code: PageDraftErrorCode;
  error?: string;
  current_version?: number;
  existing_page_id?: string;
  existing_page_title?: string;
};

export class PageDraftApiError extends Error {
  readonly name = "PageDraftApiError";

  constructor(
    message: string,
    readonly code: PageDraftErrorCode,
    readonly currentVersion?: number,
    readonly existingPageId?: string,
    readonly existingPageTitle?: string,
  ) {
    super(message);
  }
}

function pageDraftErrorText(error: unknown): string {
  if (typeof error === "string") return error;
  if (
    typeof error === "object"
    && error !== null
    && typeof Reflect.get(error, "message") === "string"
  ) {
    return Reflect.get(error, "message") as string;
  }
  return String(error);
}

/**
 * The daemon's own sentence out of a rejected Tauri command.
 *
 * A rejected command carries a formatted string, not an Error:
 * `HTTP POST /api/... returned 409 Conflict: {"error":"..."}` (app/src/api.rs
 * `post_empty`). The URL and the status are ours; the part worth showing a
 * person is the `error` field of the JSON body the daemon sent, which is where
 * a route explains what it refused and what it did instead. Returns null when
 * the rejection carries no daemon body, so callers keep their own wording for
 * transport failures.
 */
export function daemonErrorMessage(error: unknown): string | null {
  const message = daemonErrorField(error, "error");
  return message !== null && message.trim() !== "" ? message : null;
}

/** The stable `code` a daemon refusal carries beside its English `error`
 * text, for a screen to word in the person's own language. */
export function daemonErrorCode(error: unknown): string | null {
  return daemonErrorField(error, "code");
}

function daemonErrorField(error: unknown, field: "error" | "code"): string | null {
  const value = daemonErrorValue(error, field);
  return typeof value === "string" ? value : null;
}

export function daemonErrorValue(error: unknown, field: string): unknown {
  const text = pageDraftErrorText(error);
  const objectStart = text.indexOf("{");
  if (objectStart < 0) return null;
  let payload: unknown;
  try {
    payload = JSON.parse(text.slice(objectStart));
  } catch {
    return null;
  }
  if (typeof payload !== "object" || payload === null) return null;
  return Reflect.get(payload, field);
}

/** The daemon's refusal of a Bring in Undo because the rules changed after
 * Bring in (`perform_bring_in_undo`). Nothing was undone. */
export const BRING_IN_UNDO_STALE = "Rules changed since Bring in.";

/** True when the daemon refused a Bring in Undo because the rules changed
 * since Bring in, and only then; any other failure is a general one. */
export function isBringInUndoStale(error: unknown): boolean {
  return daemonErrorMessage(error)?.startsWith(BRING_IN_UNDO_STALE) ?? false;
}

/** True when the daemon refused a page revision card because the page moved
 * past the version the card was proposed on. The daemon has already discarded
 * the card; it can never apply. */
export function isPageRevisionOutdated(error: unknown): boolean {
  return daemonErrorMessage(error)?.startsWith("page_revision_outdated") ?? false;
}

/** True when the daemon refused a page revision card because a newer
 * proposal for the same page replaced it. Nothing was applied; the newer card
 * is in the queue instead, so the old one can never be accepted. */
export function isPageRevisionReplaced(error: unknown): boolean {
  return daemonErrorMessage(error)?.startsWith("page_revision_replaced") ?? false;
}

/** True when the daemon refused a page revision card because a page the
 * change relied on (a basis) was archived, deleted or moved since. The daemon
 * has already discarded the card and left the page unchanged. */
export function isPageRevisionBasisRefused(error: unknown): boolean {
  return daemonErrorMessage(error)?.startsWith("page_revision_basis_refused") ?? false;
}

/** The daemon's guard when a page delete is refused because the row belongs
 * to an entity: `{"error": "This page belongs to the entity '<name>'. Archive
 * or delete it from Entities", "entity_id": "..."}`. Isolated here so the
 * payload shape can move without touching the callers that render it. Returns
 * null for any other rejection (transport failure, a plain-string error, or a
 * daemon body with no `entity_id`). */
export interface EntityGuardError {
  readonly message: string;
  readonly entityId: string;
}

export function parseEntityGuardError(error: unknown): EntityGuardError | null {
  const text = pageDraftErrorText(error);
  const objectStart = text.indexOf("{");
  if (objectStart < 0) return null;
  let payload: unknown;
  try {
    payload = JSON.parse(text.slice(objectStart));
  } catch {
    return null;
  }
  if (typeof payload !== "object" || payload === null) return null;
  const entityId = Reflect.get(payload, "entity_id");
  if (typeof entityId !== "string" || entityId.trim() === "") return null;
  const message = Reflect.get(payload, "error");
  return {
    message: typeof message === "string" && message.trim() !== "" ? message : text,
    entityId,
  };
}

function parsePageDraftError(error: unknown): PageDraftApiError | null {
  const message = pageDraftErrorText(error);
  const objectStart = message.indexOf("{");
  if (objectStart < 0) return null;

  let payload: PageDraftErrorPayload;
  try {
    payload = JSON.parse(message.slice(objectStart)) as PageDraftErrorPayload;
  } catch {
    return null;
  }
  if (
    payload.code !== "draft_version_conflict"
    && payload.code !== "page_title_conflict"
    && payload.code !== "page_draft_not_found"
    && payload.code !== "page_draft_id_conflict"
  ) {
    return null;
  }
  return new PageDraftApiError(
    payload.error ?? message,
    payload.code,
    payload.current_version,
    payload.existing_page_id,
    payload.existing_page_title,
  );
}

async function invokePageDraft<T>(
  command: string,
  args: Record<string, unknown>,
): Promise<T> {
  try {
    return await invoke<T>(command, args);
  } catch (error) {
    throw parsePageDraftError(error) ?? error;
  }
}

/** @deprecated Use {@link Page} instead. Kept for gradual migration. */
export type Concept = Page;

export interface PageSource {
  page_id: string;
  memory_source_id: string;
  linked_at: number;
  link_reason?: string | null;
}

/** @deprecated Use {@link PageSource} instead. Kept for gradual migration. */
export type ConceptSource = PageSource;

export interface PageSourceWithMemory {
  source: PageSource;
  memory: MemoryItem | null;
  replacement?: { source_id: string; title: string } | null;
  reference?: { title: string } | null;
}

/** @deprecated Use {@link PageSourceWithMemory} instead. Kept for gradual migration. */
export type ConceptSourceWithMemory = PageSourceWithMemory;

export interface PageLinkOutbound {
  label: string;
  target_page_id: string | null;
  target_title?: string | null;
}

export interface PageLinkInbound {
  source_page_id: string;
  /** The link text in the source page; it names this page. */
  label: string;
  /** Title of the page that links here. */
  source_title?: string | null;
}

export interface PageLinksResponse {
  outbound: PageLinkOutbound[];
  inbound: PageLinkInbound[];
}

export interface OrphanLink {
  label: string;
  count: number;
}

export interface OrphanLinksResponse {
  min_count: number;
  orphan_labels: OrphanLink[];
}

export interface DistillReviewResponse {
  pages_created: number;
  clusters_found?: number | null;
  hint?: string | null;
  scoped: boolean;
  created_ids: string[];
  pending: DistillPendingCluster[];
  stale_pages: DistillStalePage[];
  stale_truncated: boolean;
  /** True number of out-of-date pages; `stale_pages` may list fewer when the daemon bounds the list. */
  stale_total?: number | null;
  orphan_topics: DistillOrphanTopic[];
}

export interface DistillPendingCluster {
  source_ids: string[];
  contents: string[];
  entity_id?: string | null;
  entity_name?: string | null;
  space?: string | null;
  estimated_tokens: number;
  centroid_embedding?: number[] | null;
  existing_page_id?: string | null;
  existing_page_title?: string | null;
  new_memory_count?: number | null;
}

export interface DistillStalePage {
  page_id: string;
  title: string;
  summary?: string | null;
  source_memory_ids: string[];
  sources_updated_count?: number | null;
  stale_reason?: string | null;
  user_edited?: boolean | null;
}

export interface DistillOrphanTopic {
  label: string;
  count: number;
}

export interface PageRedistillResponse {
  status: "ok" | "skipped" | string;
  updated: boolean;
  /**
   * "Update from sources" on a note that relies on other notes stages a preview
   * card instead of writing: `gated` with the card to review.
   */
  gated?: boolean;
  revision_card_id?: string | null;
  /** Suggestions filed beside the person's own sentences. */
  suggested?: number;
  /** The note already says what its sources say; nothing was staged. */
  unchanged?: boolean;
  hint?: string | null;
  /**
   * Why the page is still outdated, or why the daemon discarded a rebuild,
   * rather than finding nothing to do.
   */
  reason?: string | null;
}

export async function getPageSources(
  pageId: string,
): Promise<PageSourceWithMemory[]> {
  const sources = await invoke<PageSourceWithMemory[]>("get_page_sources", { pageId });
  return sources.map((source) => ({
    ...source,
    memory: source.memory ? withDomain(source.memory) : null,
  }));
}

/** @deprecated Use {@link getPageSources} instead. */
export async function getConceptSources(
  conceptId: string,
): Promise<PageSourceWithMemory[]> {
  return getPageSources(conceptId);
}

/** The AI's staged change to one of the person's sentences (UX-WHO-2). */
export interface SentenceProposal {
  id: string;
  page_id: string;
  version: number;
  sentence_hash: string;
  /** The sentence as it read when proposed. */
  before: string;
  /** The proposed text; empty proposes deleting the sentence. */
  after: string;
  why?: string | null;
  actor: { kind: string; name: string; agent?: string | null };
  ts: number;
  status: "pending" | "accepted" | "rejected";
}

/** Why a sentence is weakly backed (UX-WHO-4). */
export type WeakReason = "no_citation" | "unsupported" | "stale" | "disproven";

/** One citation on a sentence, with the source version it cited. */
export interface SentenceCitation {
  occurrence: number;
  marker: number;
  source_kind: string;
  locator: string;
  /** `verified`, `unverified`, or `unevaluated`. */
  status: string;
  cited_version?: number;
  current_version?: number;
  stale?: boolean;
  disproven?: boolean;
}

export interface PageSentence {
  idx: number;
  text: string;
  hash: string;
  author: "person" | "ai" | "unknown" | "original";
  /** Yours: written, edited or accepted by you. A machine write can't change it. */
  protected: boolean;
  accepted?: boolean;
  citations?: SentenceCitation[];
  evidence?: "verified" | "unverified" | "unevaluated" | "none";
  weak?: WeakReason[];
  /** You said 「不對」 about it and it has not changed since. */
  flagged?: boolean;
  proposals?: string[];
  /** Another member of a shared Space wrote it: `shared_person:<member>` or
   *  `shared_ai:<member>`. */
  shared_by?: string;
  /** The AI tool that wrote it (`claude-code`), where its name was kept. */
  writer_tool?: string;
}

/** The page's newest AI write, for "AI updated N sentences" and its Undo. */
export interface LastAiUpdate {
  /** The page version that write produced; what an undo takes. */
  version: number;
  /** Sentences that write added, changed or removed. */
  changed_sentences: number;
  /** Unix seconds. */
  at: number;
  /** What that write did to each sentence, in page order. */
  changes?: SentenceChange[];
  /** The AI made the page with that write: nothing earlier to undo to. */
  created_page?: boolean;
}

/** One sentence an AI write added, changed or removed. */
export interface SentenceChange {
  kind: "changed" | "added" | "removed";
  /** The sentence's hash as that write left it; null for removed. A hash no
   *  longer in the sentences list means the sentence changed again since. */
  hash: string | null;
  /** Its text before that write; null for added. */
  before: string | null;
}

export interface PageSentencesResponse {
  page_id: string;
  version: number;
  ai_edits: "propose" | "locked";
  sentences: PageSentence[];
  proposals: SentenceProposal[];
  last_ai_update?: LastAiUpdate | null;
}

export interface SentenceRevertResponse {
  page_id: string;
  /** The page's version after the undo; unchanged when nothing was put back. */
  version: number;
  /** Sentences put back as they were before that AI write. */
  reverted: number;
  /** Sentences that write changed but that changed again since; left as they are. */
  skipped: number;
}

export async function getPageSentences(pageId: string): Promise<PageSentencesResponse> {
  return invoke("get_page_sentences", { pageId });
}

export async function acceptSentenceProposal(
  pageId: string,
  proposalId: string,
): Promise<{ proposal: SentenceProposal; version: number }> {
  return invoke("accept_sentence_proposal", { pageId, proposalId });
}

/** The person undoes one AI write's sentence changes (UX-WHO-2). */
/** Recheck only this sentence against its sources' current versions (UX-WHO-4). */
export async function recheckPageSentence(pageId: string, sentenceHash: string) {
  return invoke<{ page_id: string; version: number; sentence: PageSentence }>("recheck_page_sentence", {
    pageId,
    sentenceHash,
  });
}

export async function revertPageSentences(pageId: string, version: number): Promise<SentenceRevertResponse> {
  return invoke("revert_page_sentences", { pageId, version });
}

export async function rejectSentenceProposal(
  pageId: string,
  proposalId: string,
): Promise<{ proposal: SentenceProposal }> {
  return invoke("reject_sentence_proposal", { pageId, proposalId });
}

export async function getPageLinks(pageId: string): Promise<PageLinksResponse> {
  return invoke("get_page_links", { pageId });
}

export interface PageReviewRequiredResponse {
  page_id: string;
  review_required: boolean;
}

export async function setPageReviewRequired(
  pageId: string,
  required: boolean,
): Promise<PageReviewRequiredResponse> {
  return invoke("set_page_review_required", { pageId, required });
}

// ── Note bases (a note that relies on other notes) ───────────────────

/** `ok` is current; the rest need a look or have nothing to compare with. */
export type BasisState =
  | "ok"
  | "pending"
  | "archived"
  | "deleted"
  | "unavailable";

export interface BasisRef {
  page_id: string;
  /** Live title; the last known one once deleted; empty when not visible. */
  title: string;
  state: BasisState;
  from_version: number;
  /** Absent once the basis is deleted. */
  to_version?: number | null;
  /** Every change since the last check was a small edit. */
  minor_only?: boolean;
}

export interface BasisDiffEdit {
  version: number;
  edited_by: string;
  /** Unix seconds. */
  at: number;
  minor: boolean;
  delta_summary: string;
  /** The agent behind an `agent_refresh` edit; absent for other writers. */
  agent?: string | null;
}

export interface BasisDiff {
  from_version: number;
  to_version: number;
  from_content: string;
  to_content: string;
  edits: BasisDiffEdit[];
}

export type BasisDiffResult =
  | { outcome: "available"; diff: BasisDiff }
  | { outcome: "unavailable"; reason: string; message: string };

export type BasisConfirmResult =
  | { outcome: "confirmed"; basis: BasisRef }
  | { outcome: "conflict"; message: string };

export interface BasisPendingCiter {
  page_id: string;
  title: string;
  minor_only: boolean;
}

export interface BasisPendingEntry {
  basis_page_id: string;
  title: string;
  changed_version?: number | null;
  state: BasisState;
  citers: BasisPendingCiter[];
}

/** Use `basisPageId` as a source of `pageId`, at the version it is now. */
export async function markPageBasis(
  pageId: string,
  basisPageId: string,
): Promise<BasisRef> {
  return invoke("mark_page_basis", { pageId, basisPageId });
}

export async function unmarkPageBasis(
  pageId: string,
  basisPageId: string,
): Promise<{ removed: boolean }> {
  return invoke("unmark_page_basis", { pageId, basisPageId });
}

/** "No impact": `version` is the one the person looked at. */
export async function confirmPageBasis(
  pageId: string,
  basisPageId: string,
  version: number,
): Promise<BasisConfirmResult> {
  return invoke("confirm_page_basis", { pageId, basisPageId, version });
}

export async function getPageBasisDiff(
  pageId: string,
  basisPageId: string,
): Promise<BasisDiffResult> {
  return invoke("get_page_basis_diff", { pageId, basisPageId });
}

/** Every changed source with the notes waiting on it; `space` narrows it. */
export async function listBasisPending(
  space: string | null = null,
): Promise<BasisPendingEntry[]> {
  return invoke("list_basis_pending", { space });
}

// ── Code bases (a note that relies on lines of code) ─────────────────

/**
 * `ok`: the lines read as they did. `moved`: the same lines at other numbers
 * (the span here is already the new one). `pending`: the lines changed.
 * `unavailable`: the file or repository is gone (see `reason`).
 */
export type CodeBasisState = "ok" | "moved" | "pending" | "unavailable";

/**
 * Why a row is `unavailable`, or, for a `pending` row, `lines_not_found`: the
 * lines are no longer in the file at all. `file_deleted` means git saw the
 * file deleted; steep then updates the page and stops relying on it.
 */
export type CodeBasisUnavailableReason =
  | "file_missing"
  | "file_deleted"
  | "repo_missing"
  | "outside_repo"
  | "unreadable"
  | "too_large"
  | "lines_not_found"
  /** Pending: lines were added inside a stretch the page relies on. */
  | "lines_added";

export interface CodeBasisRef {
  /** Absolute. */
  repo_root: string;
  /** Relative to `repo_root`, `/` separated. */
  path: string;
  /** 1-based, inclusive. */
  line_start: number;
  line_end: number;
  state: CodeBasisState;
  /** Unix seconds when the lines were first seen changed; only while pending. */
  changed_at?: number | null;
  /** Why the code is unavailable, or that a changed row's lines are lost. */
  reason?: CodeBasisUnavailableReason | null;
  /** What the background check concluded about a pending row: `"stale"` or `"needs_human"`. */
  ai_verdict?: string;
  /** One sentence from that check, in the note's language. */
  explanation?: string;
}

/** Which row of a note is meant: the span the row has now. */
export interface CodeBasisLocator {
  repo_root: string;
  path: string;
  line_start: number;
  line_end: number;
}

/** The locator of a row, with exactly the four fields the daemon accepts. */
export function codeBasisLocator(row: CodeBasisLocator): CodeBasisLocator {
  return {
    repo_root: row.repo_root,
    path: row.path,
    line_start: row.line_start,
    line_end: row.line_end,
  };
}

export type CodeBasisConfirmResult =
  | { outcome: "confirmed"; code_basis: CodeBasisRef }
  | { outcome: "conflict"; message: string };

export interface CodeBasisPendingEntry {
  page_id: string;
  title: string;
  /** The note's pending and unavailable code bases. */
  pending: CodeBasisRef[];
}

/** A code basis' lines as cited and as they read now, read by the daemon. */
export interface CodeBasisLines {
  /**
   * The row's own lines in the file as it was when the note last cited or
   * confirmed them; null when that version is not in git.
   */
  cited: string[] | null;
  /** The line number `cited` starts at in that version. */
  cited_start?: number | null;
  /** The file now, from the row's first line to its last plus `extra`; null when it cannot be read. */
  now: string[] | null;
}

/** Notes whose code changed or went missing; `space` narrows it. */
export async function listCodeBasisPending(
  space: string | null = null,
): Promise<CodeBasisPendingEntry[]> {
  return invoke("list_code_basis_pending", { space });
}

/** "No impact": the lines as they read now are accounted for. */
export async function confirmPageCodeBasis(
  pageId: string,
  locator: CodeBasisLocator,
): Promise<CodeBasisConfirmResult> {
  return invoke("confirm_page_code_basis", { pageId, locator: codeBasisLocator(locator) });
}

export async function removePageCodeBasis(
  pageId: string,
  locator: CodeBasisLocator,
): Promise<{ removed: boolean }> {
  return invoke("remove_page_code_basis", { pageId, locator: codeBasisLocator(locator) });
}

export type PageFileState = "ok" | "changed" | "missing" | "not_here" | "unreadable" | "stopped";

/** A card on another page that names the same original. */
export interface PageFileUse {
  page_id: string;
  title: string;
  /** That card's title. */
  card: string;
  /** What that page says came of it, such as `Picked: calmer`. */
  said?: string;
}

/** One original file a page's material card names, as it is on this computer now. */
export interface PageFile {
  /** The card's title. */
  card: string;
  /** The path exactly as the page writes it. */
  path: string;
  kind: "image" | "video" | "audio" | "folder" | "other";
  state: PageFileState;
  /** Files of a changed folder that changed or are gone, by name. */
  changed_files?: string[];
  /** Files that came into a folder since then and that the page does not name. */
  new_files?: string[];
  /** Other pages with a card for it. */
  also_in?: PageFileUse[];
  /** Why the version was dropped; `on` is absent when this page's own card says so. */
  dropped?: { reason: string; picked?: string; on?: PageFileUse };
  /** What this page says came of it. */
  said?: string;
  /** How many files of a very big folder are not followed. */
  not_checked?: number;
}

export async function listPageFiles(pageId: string): Promise<PageFile[]> {
  return (await invoke<{ files: PageFile[] }>("list_page_files", { pageId })).files;
}

/** The card still holds for the file as it is now, or it is not followed any more. */
export async function settlePageFile(pageId: string, path: string, action: "fine" | "stop"): Promise<PageFile> {
  return invoke("settle_page_file", { pageId, path, action });
}

/** Where a missing original is now, best match first; with `at`, that place when a file is there. */
export async function findPageFile(pageId: string, path: string, at: string | null = null): Promise<string[]> {
  return (await invoke<{ found: string[] }>("find_page_file", { pageId, path, at })).found;
}

/** What the webview can load for an original, or null; `name` picks one file of a folder. */
export async function showPageFile(pageId: string, path: string, name: string | null = null): Promise<string | null> {
  return invoke("show_page_file", { pageId, path, name });
}

/**
 * A code basis' lines then and now, for the before and after view. The daemon
 * reads them, so a browser sees the same view as the app; `extra` lines past
 * the row's end come along on the "now" side.
 */
export async function getPageCodeBasisLines(
  pageId: string,
  locator: CodeBasisLocator,
  extra: number,
): Promise<CodeBasisLines> {
  return invoke("get_page_code_basis_lines", { pageId, locator: codeBasisLocator(locator), extra });
}

export async function listOrphanLinks(minCount?: number): Promise<OrphanLinksResponse> {
  return invoke("list_orphan_links", { minCount: minCount ?? null });
}

export async function distillReview(): Promise<DistillReviewResponse> {
  return invoke("distill_review");
}

export async function redistillPage(pageId: string): Promise<PageRedistillResponse> {
  return invoke("redistill_page", { pageId });
}

/** One piece of material no page uses yet: an imported note, chat or file,
 *  or something an AI tool saved. Mirrors `wenlan_types::SteepNewItem`. */
export interface NewMaterialItem {
  item_id: string;
  kind: "capture" | "note" | "chat" | "file" | string;
  title: string;
  snippet: string;
  space?: string | null;
  chars: number;
  last_modified: number;
  /** An AI tool claimed it and is writing a page from it now. */
  held?: boolean;
}

export interface NewMaterialList {
  items: NewMaterialItem[];
  total: number;
  next_cursor?: string | null;
  /** How many of `total` are of each kind. Missing on older daemons. */
  kinds?: Record<string, number>;
  /** How many of `total` an AI tool is writing from now. */
  held?: number;
}

/** What `/wenlan steep` would write pages from (`GET /api/steep/new`). */
export async function listNewMaterial(): Promise<NewMaterialList> {
  return invoke("list_new_material");
}

/** One item of a group Automatic set aside. Mirrors `wenlan_types::SteepSetAsideItem`. */
export interface SetAsideItem {
  /** The id a claim's `item_ids` take. */
  item_id: string;
  title: string;
  kind: "capture" | "note" | "chat" | "file" | string;
  space?: string | null;
}

/** The global shortcuts the OS granted this session, and the ones it refused.
 *  Mirrors `global_shortcuts::GlobalShortcutStatus`. */
export interface GlobalShortcutStatus {
  active: { id: string; accelerator: string }[];
  unavailable: { id: string; accelerator: string; error: string }[];
}

export async function globalShortcutStatus(): Promise<GlobalShortcutStatus> {
  return invoke("global_shortcut_status");
}

/** A group of waiting material Automatic tried to write a page from and set
 *  aside. Mirrors `wenlan_types::SteepSetAsideGroup`. */
export interface SetAsideGroup {
  /** The topic the writer named, or the item's title for a single item. */
  name: string;
  reason: "sources_did_not_match" | "too_short" | "other" | string;
  items: SetAsideItem[];
  /** Unix seconds. */
  set_aside_at: number;
  /** Carried over from the first record, which kept no reason: one "from before" line. */
  from_before?: boolean;
}

export interface SetAsideList {
  groups: SetAsideGroup[];
}

/** What Automatic set aside instead of writing (`GET /api/steep/new/set-aside`),
 *  newest first. */
export async function listSetAsideMaterial(): Promise<SetAsideList> {
  return invoke("list_set_aside_material");
}

/** Give set-aside items back so Automatic tries them again
 *  (`POST /api/steep/new/set-aside/release`). */
export async function releaseSetAsideMaterial(itemIds: string[]): Promise<{ released: number }> {
  return invoke("release_set_aside_material", { itemIds });
}

// ── Profiles & Agent Connections ─────────────────────────────────────

export interface Profile {
  id: string;
  name: string;
  display_name: string | null;
  email: string | null;
  bio: string | null;
  avatar_path: string | null;
  created_at: number;
  updated_at: number;
}

export interface AgentConnection {
  id: string;
  /** Canonical technical ID (lowercase, hyphen-case). Matches `x-agent-name`. */
  name: string;
  /** Human-readable name shown in UI. Falls back to KNOWN_CLIENT_DISPLAY_NAMES → name. */
  display_name: string | null;
  agent_type: string;
  description: string | null;
  enabled: boolean;
  trust_level: string;
  last_seen_at: number | null;
  memory_count: number;
  created_at: number;
  updated_at: number;
}

// Knowledge Graph

export async function createEntity(
  name: string,
  entityType: string,
  domain?: string,
): Promise<string> {
  return invoke("create_entity_cmd", {
    name,
    entityType,
    domain: domain ?? null,
  });
}

export async function listEntities(
  entityType?: string,
  domain?: string,
): Promise<Entity[]> {
  const entities = await invoke<Entity[]>("list_entities_cmd", {
    entityType: entityType ?? null,
    domain: domain ?? null,
  });
  return withDomainArray(entities);
}

export async function searchEntities(
  query: string,
  limit?: number,
): Promise<EntitySearchResult[]> {
  const results = await invoke<EntitySearchResult[]>("search_entities_cmd", {
    query,
    limit: limit ?? null,
  });
  return results.map((result) => ({
    ...result,
    entity: withDomain(result.entity),
  }));
}

export async function getKnowledgeGraph(): Promise<KnowledgeGraph> {
  const graph = await invoke<KnowledgeGraph>("get_knowledge_graph_cmd");
  return { ...graph, entities: withDomainArray(graph.entities) };
}

export async function getEntityDetail(entityId: string): Promise<EntityDetail> {
  const detail = await invoke<EntityDetail>("get_entity_detail_cmd", { entityId });
  return { ...detail, entity: withDomain(detail.entity) };
}

export async function updateObservation(observationId: string, content: string): Promise<void> {
  return invoke("update_observation_cmd", { observationId, content });
}

export async function deleteObservation(observationId: string): Promise<void> {
  return invoke("delete_observation_cmd", { observationId });
}

export async function addObservation(
  entityId: string,
  content: string,
  sourceAgent?: string,
  confidence?: number,
): Promise<string> {
  return invoke("add_observation_cmd", {
    entityId,
    content,
    sourceAgent: sourceAgent ?? null,
    confidence: confidence ?? null,
  });
}

export async function deleteEntity(entityId: string): Promise<void> {
  return invoke("delete_entity_cmd", { entityId });
}

export async function confirmEntity(entityId: string, confirmed: boolean): Promise<void> {
  return invoke("confirm_entity_cmd", { entityId, confirmed });
}

/** Changes a topic's canonical entity type and refreshes its contextual identity. */
export async function changeEntityType(entityId: string, entityType: string): Promise<void> {
  return invoke("change_entity_type_cmd", { entityId, entityType });
}

/** Filtered, paged entity list backing the Entities view (tabs, search, type
 * and memory-count chips). */
export async function queryEntities(
  filter: ListEntitiesRequest,
): Promise<ListEntitiesResponse> {
  const result = await invoke<ListEntitiesResponse>("query_entities_cmd", { filter });
  return { ...result, entities: withDomainArray(result.entities) };
}

/** Archives every entity in `req.ids`, or every entity matching `req.filter`
 * when `ids` is absent. `req.dry_run` previews the count without mutating. */
export async function archiveEntities(
  req: ArchiveEntitiesRequest,
): Promise<EntityBulkResponse> {
  return invoke("archive_entities_cmd", { req });
}

/** Exact inverse of {@link archiveEntities} for the selected archived entities. */
export async function restoreEntities(
  req: RestoreEntitiesRequest,
): Promise<EntityBulkResponse> {
  return invoke("restore_entities_cmd", { req });
}

export async function confirmObservation(observationId: string, confirmed: boolean): Promise<void> {
  return invoke("confirm_observation_cmd", { observationId, confirmed });
}

// Store Memory

export interface StoreMemoryRequest {
  content: string;
  memory_type?: string;
  domain?: string;
  source_agent?: string;
  title?: string;
  tags?: string[];
  confidence?: number;
  supersedes?: string;
  structured_fields?: Record<string, string>;
  retrieval_cue?: string;
}

export interface StoreMemoryResponse {
  source_id: string;
  warnings?: string[];
  /**
   * Background-enrichment state. `"pending"` when the daemon will enrich
   * asynchronously, `"paused"` when a selected model cannot run, and `"off"`
   * when background AI organization is disabled.
   */
  enrichment?: "pending" | "not_needed" | string;
  /**
   * Prose nudge the caller agent can relay verbatim. Empty when enrichment
   * is not_needed.
   */
  hint?: string;
}

export async function storeMemory(req: StoreMemoryRequest): Promise<StoreMemoryResponse> {
  return invoke("store_memory", { req });
}

// Memories

export interface AiMemorySources {
  tools: { tool: string; tool_name: string; folder: string; only: number }[];
  memories: Record<string, string[]>;
  both: number;
  held: number;
  left_out: { reason: string; notes: number }[];
  /** Most memories first (UX-MEM-11). */
  projects?: AiMemoryProject[];
  /** Why no project is sorted into topics by itself now (UX-MEM-12). */
  topics_wait?: MemoryTopicProblem | null;
  /** Codex is installed, but Wenlan could not make sure it stays out of files. */
  codex_refused?: boolean;
  /** Work folders did not answer in time: names may be wrong or out of date (UX-MEM-11). */
  folders_unread?: boolean;
  /** Folders the system held back: some names are a guess (UX-MEM-11). */
  held_folders?: string[];
}

export type MemoryProject = { named: string } | "codex_chats" | "no_project";

export type MemoryTopic = { named: string } | "not_filed_yet";

export interface AiMemoryGroup {
  count: number;
  held: number;
  both: number;
  only: Record<string, number>;
  newest: { source_id: string; line: string; held: boolean }[];
}

export type AiMemoryTopic = AiMemoryGroup & { topic: MemoryTopic };

export interface AiMemoryProject extends AiMemoryGroup {
  project: MemoryProject;
  tools: string[];
  /** Once the project is sorted (UX-MEM-12). */
  topics?: AiMemoryTopic[];
  /** A sort that runs now, or could not finish. */
  sort?: MemoryTopicSort;
}

export interface MemoryTopicSort {
  done: number;
  total: number;
  problem?: MemoryTopicProblem | null;
}

export type MemoryTopicProblem = "no_model" | "no_answer" | "not_saved" | "on_demand" | "too_few";

export type ToolNoteState =
  | { state: "whole"; text: string }
  | { state: "changed" | "gone" | "refused" };

export type MemoryNote = {
  tool: string;
  tool_name: string;
  file: string;
  state: ToolNoteState;
  copied: boolean;
};

export async function getAiMemorySources(): Promise<AiMemorySources> {
  return invoke("get_ai_memory_sources");
}

export async function sortMemoryTopics(project: MemoryProject): Promise<MemoryTopicSort> {
  return invoke("sort_memory_topics", { project });
}

export async function getMemoryNotes(sourceId: string): Promise<{ notes: MemoryNote[] }> {
  return invoke("get_memory_notes", { sourceId });
}

export async function listMemoriesRich(
  domain?: string,
  memoryType?: string,
  confirmed?: boolean,
  limit?: number,
  held?: boolean,
  notedBy?: "several" | { only: string },
  project?: MemoryProject,
  topic?: MemoryTopic,
): Promise<MemoryItem[]> {
  const memories = await invoke<MemoryItem[]>("list_memories_cmd", {
    domain: domain ?? null,
    memoryType: memoryType ?? null,
    confirmed: confirmed ?? null,
    limit: limit ?? null,
    held: held ?? null,
    ...(notedBy !== undefined ? { notedBy } : {}),
    ...(project !== undefined ? { project } : {}),
    ...(topic !== undefined ? { topic } : {}),
  });
  return withDomainArray(memories);
}

export async function getMemoryDetail(sourceId: string): Promise<MemoryItem | null> {
  const memory = await invoke<MemoryItem | null>("get_memory_detail", { sourceId });
  return memory ? withDomain(memory) : null;
}

export interface EnrichmentStepStatus {
  step: string;
  status: string;
  error?: string | null;
  attempts: number;
}

export interface EnrichmentStatusResponse {
  source_id: string;
  summary: string;
  steps: EnrichmentStepStatus[];
}

export async function getEnrichmentStatus(
  sourceId: string,
): Promise<EnrichmentStatusResponse> {
  return invoke("get_enrichment_status", { sourceId });
}

/** Batch-fetch multiple memories by source_id in one round trip. Missing ids are silently omitted. */
export async function listMemoriesByIds(ids: string[]): Promise<MemoryItem[]> {
  if (ids.length === 0) return [];
  const memories = await invoke<MemoryItem[]>("list_memories_by_ids", { ids });
  return withDomainArray(memories);
}

export async function getMemoryStats(): Promise<MemoryStats> {
  return invoke("get_memory_stats_cmd");
}

export interface TopMemory {
  source_id: string;
  content: string;
  memory_type: string | null;
  domain: string | null;
  times_retrieved: number;
}

export interface HomeStats {
  total: number;
  new_today: number;
  confirmed: number;
  total_ingested: number;
  active_insights: number;
  distilled_today: number;
  distilled_all: number;
  sources_archived: number;
  times_served_today: number;
  words_saved_today: number;
  times_served_week: number;
  words_saved_week: number;
  times_served_all: number;
  words_saved_all: number;
  corrections_active: number;
  top_memories: TopMemory[];
}

export async function getHomeStats(): Promise<HomeStats> {
  return invoke("get_home_stats");
}

export async function updateMemory(
  sourceId: string,
  content?: string,
  domain?: string,
  confirmed?: boolean,
  memoryType?: MemoryType,
  expectedContent?: string,
): Promise<void> {
  return invoke("update_memory_cmd", {
    sourceId,
    content: content ?? null,
    domain: domain ?? null,
    confirmed: confirmed ?? null,
    memoryType: memoryType ?? null,
    ...(expectedContent === undefined ? {} : { expectedContent }),
  });
}

export async function reclassifyMemory(
  sourceId: string,
  memoryType: MemoryType,
): Promise<string> {
  return invoke("reclassify_memory_cmd", { sourceId, memoryType });
}

export async function getVersionChain(
  sourceId: string,
): Promise<MemoryVersionItem[]> {
  return invoke("get_version_chain_cmd", { sourceId });
}

/** One AI conversation a write came from. Times are Unix seconds. */
export interface AgentSession {
  id: string;
  tool: string;
  external_id: string;
  title?: string | null;
  cwd?: string | null;
  repo_root?: string | null;
  repo_remote?: string | null;
  repo_branch?: string | null;
  repo_commit?: string | null;
  /** Where the tool keeps the transcript. Never shown; only its presence matters. */
  transcript_path?: string | null;
  space?: string | null;
  first_write_at: number;
  last_write_at: number;
}

export interface SessionMemoryEntry {
  source_id: string;
  title: string;
  memory_type?: string | null;
  space?: string | null;
  created_at: number;
}

export interface SessionPageEntry {
  id: string;
  title: string;
  version: number;
  edited_at: number;
}

export interface SessionHandoffEntry {
  space: string;
  brief_version: number;
  summary: string;
  created_at: number;
}

/** `recall`: a memory search (label is the query). `brief`: a Space Brief read (label is the Space). `read_page`: a note read in full (label is the note id). */
export type SessionReadKind = "recall" | "brief" | "read_page" | "recall_page";

export interface SessionReadEntry {
  kind: SessionReadKind;
  label: string;
  /** The note's title, for `read_page` only. */
  title?: string | null;
  created_at: number;
}

/** A note that cites a memory the conversation wrote, without the conversation having written the note. */
export interface SessionCitedByEntry {
  id: string;
  title: string;
  cited_at: number;
}

export interface SessionDetail {
  session: AgentSession;
  memories: SessionMemoryEntry[];
  pages: SessionPageEntry[];
  handoffs: SessionHandoffEntry[];
  /** What the conversation looked up, newest first (at most 10). Absent from older daemons. */
  reads?: SessionReadEntry[];
  /** How many lookups there are in all, which can exceed `reads.length`. */
  reads_total?: number;
  /** Notes that later used a memory this conversation wrote. */
  cited_by?: SessionCitedByEntry[];
  /** The transcript file named by `session.transcript_path` is still on this machine. */
  transcript_available?: boolean;
}

/** `wrote`: the conversation wrote a version of the note. `source`: it wrote a memory the note cites. */
export type PageSessionVia = "wrote" | "source";

export interface PageSessionEntry {
  session: AgentSession;
  via: PageSessionVia;
}

/** The conversation and what it left behind; null when it is not visible here. */
export async function getSessionDetail(sessionId: string): Promise<SessionDetail | null> {
  return invoke("get_session_detail", { sessionId });
}

/** Where a page that keeps an original came from (UX-ART-2). */
export interface PageOriginal {
  page_id: string;
  /** The AI tool: `claude`, `chatgpt`, or a session's tool such as `claude-code`. */
  vendor: string;
  conversation_id: string;
  /** Where the conversation opens in the tool's own app; empty when it has none. */
  conversation_url: string;
  artifact_id: string;
  kind: string;
  title?: string;
  file_path: string;
  /** Unix seconds. */
  written_at?: number;
  imported_at: number;
  /** The newest version, when a later one replaced this one. */
  newer?: OriginalVersion;
  /** The versions this one replaced, newest first. */
  older?: OriginalVersion[];
}

/** One version of a kept original. */
export interface OriginalVersion {
  page_id: string;
  title: string;
  /** Unix seconds. */
  kept_at: number;
}

/** Null for a page that does not keep an original. */
export async function getPageOriginal(pageId: string): Promise<PageOriginal | null> {
  return (await invoke<PageOriginal | null>("get_page_original", { pageId })) ?? null;
}

/** A page's look: an HTML layout an AI tool drew for it (UX-LOOK-1..6). */
export interface PageLook {
  id: number;
  html: string;
  api: number;
  /** Unix seconds. */
  kept_at: number;
  session?: string;
  /** The last error the app saw showing it, so the AI can fix it. */
  last_error?: string;
}

export interface PageLookVersion {
  id: number;
  /** Unix seconds. */
  kept_at: number;
  /** When it last stopped being shown, unix milliseconds; absent while it is showing, and for a version kept before that was recorded. */
  shown_until?: number;
  session?: string;
  active: boolean;
  bytes: number;
}

export interface PageLookResponse {
  look: PageLook | null;
  versions: PageLookVersion[];
}

/** `window.wenlan` for a look, without its two functions. */
export interface LookData {
  api: number;
  page: {
    id: string;
    title: string;
    space: string;
    created: string;
    modified: string;
    text: string;
    html: string;
    sections: LookSection[];
    links: { title: string; id: string | null }[];
    /** Pictures in the pages folder; `url` is filled in by the app (UX-LOOK-8). */
    images?: { src: string; alt: string; url?: string }[];
    /** The original files the page names, filled in by the app (UX-LOOK-11). */
    files?: { name: string; path: string; kind: PageFile["kind"]; state: PageFileState; said: string; url: string }[];
  };
  space: {
    name: string;
    pages: { id: string; title: string; created: string; modified: string; summary: string }[];
    more: boolean;
  };
  theme: { mode: string };
  /** Only in the home screen's look (UX-LOOK-10). */
  home?: LookHomeData;
}

/** `window.wenlan.home`: the person's Spaces and pages, changed last first. */
export interface LookHomeData {
  spaces: { name: string; description: string; starred: boolean; modified: string }[];
  pages: { id: string; title: string; space: string; created: string; modified: string; summary: string }[];
  more: boolean;
}

export interface LookSection {
  heading: string;
  level: number;
  text: string;
  html: string;
  items: { text: string; done: boolean | null }[];
  tables: { columns: string[]; rows: string[][] }[];
}

export async function getPageLook(pageId: string): Promise<PageLookResponse> {
  return (await invoke<PageLookResponse | null>("get_page_look", { pageId })) ?? { look: null, versions: [] };
}

export async function getPageLookData(pageId: string): Promise<LookData> {
  return invoke("get_page_look_data", { pageId });
}

/** Takes the look off; every version stays. Resolves to the version that was active. */
export async function removePageLook(pageId: string): Promise<number | null> {
  const response = await invoke<{ removed_id?: number | null }>("remove_page_look", { pageId });
  return response?.removed_id ?? null;
}

/** Puts a version back; without `version`, the one shown most recently that is not active. */
export async function restorePageLook(pageId: string, version?: number | null): Promise<void> {
  await invoke("restore_page_look", { pageId, version: version ?? null });
}

/** Tells the AI-facing record what went wrong while showing the look. */
export async function reportPageLookError(pageId: string, message: string): Promise<void> {
  await invoke("report_page_look_error", { pageId, message });
}

export async function getPageSessions(pageId: string): Promise<PageSessionEntry[]> {
  const response = await invoke<{ sessions?: PageSessionEntry[] }>("get_page_sessions", { pageId });
  return response?.sessions ?? [];
}

export async function getMemoryRevisions(
  sourceId: string,
): Promise<ListMemoryRevisionsResponse> {
  return invoke("get_memory_revisions", { sourceId });
}

/** `includeText` adds each version's whole text, so a change can be opened (UX-HIST-2). */
export async function getPageRevisions(
  pageId: string,
  includeText = false,
): Promise<ListPageRevisionsResponse> {
  return invoke("get_page_revisions", { pageId, includeText });
}

/** One stored page version, from the per-version list of recent changes. */
export interface PageVersionChange {
  page_id: string;
  title: string;
  version: number;
  /** Unix seconds. */
  at: number;
  edited_by: string;
  /** Your saves listed as one change (UX-HIST-3): the run's first version; `version` is its last. */
  first_version?: number;
  /** For such a run: when its first save was made. */
  first_at?: number;
}

/** Your own page saves, newest first, from every Space; a run of saves is one entry. */
export async function listRecentVersionChanges(limit: number): Promise<PageVersionChange[]> {
  return invoke("list_recent_version_changes", { limit });
}

/** One stored version's whole text; null where none is kept. */
export async function getPageVersion(pageId: string, version: number): Promise<string | null> {
  const answer = await invoke<{ text?: string | null }>("get_page_version", { page_id: pageId, version });
  return answer.text ?? null;
}

export async function listPendingRevisions(limit?: number): Promise<PendingRevisionItem[]> {
  return invoke("list_pending_revisions", { limit: limit ?? null });
}

export interface RevisionAcceptEdit {
  expected_content: string;
  content: string;
}

export async function acceptPendingRevision(sourceId: string, edit?: RevisionAcceptEdit): Promise<RevisionAcceptResponse> {
  return invoke("accept_pending_revision", { sourceId, ...(edit ? { edit } : {}) });
}

export async function dismissPendingRevision(sourceId: string): Promise<RevisionDismissResponse> {
  return invoke("dismiss_pending_revision", { sourceId });
}

export async function dismissContradiction(sourceId: string): Promise<ContradictionDismissResponse> {
  return invoke("dismiss_contradiction", { sourceId });
}

export async function confirmMemory(sourceId: string, confirmed: boolean = true): Promise<void> {
  return invoke("confirm_memory", { sourceId, confirmed });
}

/** Delete permanently by default. A held decision can instead forget the memory. */
export async function deleteMemory(sourceId: string, permanent?: boolean): Promise<void> {
  return invoke("delete_memory", { sourceId, ...(permanent === undefined ? {} : { permanent }) });
}

export async function restoreMemory(sourceId: string): Promise<void> {
  return invoke("restore_memory", { sourceId });
}

export async function getPendingRevision(sourceId: string): Promise<PendingRevision | null> {
  return invoke("get_pending_revision", { sourceId });
}

// ===== Refinery Queue =====

export type ProposalAction =
  | "research_dispute"
  | "entity_merge"
  | "relation_conflict"
  | "detect_contradiction"
  | "suggest_entity"
  | "dedup_merge"
  | "page_merge"
  | "cross_space_discovery"
  | "page_keep_or_archive"
  | "lint_repair_review"
  | "vocab_promote"
  | "unknown";

export type RefinementPayload =
  | { action: "research_dispute"; dispute: ResearchDispute; payload_digest: string; space: string }
  | {
      action: "entity_merge";
      existing_id: string;
      new_id: string;
      similarity: number;
    }
  | {
      action: "relation_conflict";
      existing_id: string;
      new_id: string;
      from: string;
      to: string;
      old_type: string;
      new_type: string;
    }
  | { action: "detect_contradiction" }
  | { action: "suggest_entity"; name_hint?: string | null }
  | { action: "dedup_merge" }
  | {
      action: "page_merge";
      left_page_id: string;
      right_page_id: string;
      /** Page names, filled in by the daemon so a card needs no per-page fetch. */
      left_title?: string | null;
      right_title?: string | null;
      source_overlap: number;
      source_overlap_ratio: number;
    }
  | {
      action: "cross_space_discovery";
      memory_count: number;
      spaces: string[];
    }
  | {
      action: "page_keep_or_archive";
      page_id: string;
      page_title?: string | null;
      source_count: number;
      allowed_actions?: Array<"accept" | "dismiss" | "pick_space">;
    }
  | {
      action: "lint_repair_review";
      check_id: string;
      occurrence_digest: string;
      owner_binding_digest: string;
      issue: string;
      choices: string[];
      suggested_research_queries: string[];
    }
  | { action: "vocab_promote"; kind: string; old_value: string; category?: string | null };

export interface RefinementProposalSummary {
  id: string;
  action: ProposalAction;
  source_ids: string[];
  payload?: RefinementPayload | null;
  confidence: number;
  created_at: string;
}

export interface ListRefinementsResponse {
  proposals: RefinementProposalSummary[];
}

export interface AcceptRefinementResponse {
  id: string;
  action_applied: string;
}

export interface RejectRefinementResponse {
  id: string;
}

/** The queue lists what a person decides. `includeFound` adds the housekeeping
 * Wenlan found and did not apply (duplicate merges, new terms, source repair),
 * which Activity shows. */
export async function listRefinements(limit?: number, includeFound = false): Promise<ListRefinementsResponse> {
  return invoke("list_refinements", { limit: limit ?? null, includeFound });
}

export async function acceptRefinement(id: string, space?: string): Promise<AcceptRefinementResponse> {
  return invoke("accept_refinement", { id, space });
}

export async function rejectRefinement(id: string, space?: string): Promise<RejectRefinementResponse> {
  return invoke("reject_refinement", { id, space });
}

// ===== Pages =====

/**
 * `intent: "explicit"` marks this as a human-initiated wiki browse, so a
 * daemon with a live truth cutover attaches `Page.truth`
 * (`crates/wenlan-core/src/truth_manifest.rs`: `GET /api/pages/{id}` is a
 * NamedPage route). Pass it only for a page a person navigated to — a
 * background poll or an agent-driven read must stay `"automatic"` (the
 * default), since the daemon durably records every explicit call.
 */
export async function getPage(
  id: string,
  intent: "automatic" | "explicit" = "automatic",
): Promise<Page | null> {
  const command = intent === "explicit" ? "get_page_explicit_browse" : "get_page";
  const page = await invoke<Page | null>(command, { id });
  return page ? withDomain(page) : null;
}

/** Explicit-browse sibling of {@link getPage}, for call sites that always browse. */
export async function getPageExplicitBrowse(id: string): Promise<Page | null> {
  return getPage(id, "explicit");
}

/**
 * Where the daemon stands on the M5 truth cutover. `null` on a daemon that
 * predates the field or has not begun the cutover — read both as "not live"
 * (`crates/wenlan-types/src/responses.rs::TruthStatus::cutover_live`). This
 * is itself an automatic read: cutover state is not page prose, so it
 * carries no explicit-browse marker. See `useTruthStatus`.
 */
export async function getTruthStatus(): Promise<TruthStatus | null> {
  return invoke<TruthStatus | null>("get_truth_status");
}

/**
 * What the daemon answered when asked to mark a page human-reviewed.
 *
 * Every variant but `applied` is a refusal the user is told something
 * different about, which is why this is a tagged union rather than a boolean
 * plus an error string. Binding spec:
 * `docs/plans/2026-07-27-m5-presence-threat-model.md` in the daemon repo.
 */
export type PageReviewOutcome =
  /** The mark landed. A retry of one that already succeeded arrives here too. */
  | { kind: "applied"; reviewed_page_version: number }
  /** The page changed after it was read, so the approval is about text nobody
   *  is looking at any more. Reload and ask again. */
  | { kind: "stale" }
  /** The capability's sixty seconds ran out in flight. Clicking again mints a
   *  fresh one, so this one is worth retrying as-is. */
  | { kind: "expired" }
  /** The capability did not verify, or named a page the daemon does not have. */
  | { kind: "invalid" }
  /** Its one-shot nonce was already spent. */
  | { kind: "replayed" }
  /** The daemon cannot check presence at all — the install secret is missing
   *  or unreadable. Not a licence to proceed. */
  | { kind: "unavailable" }
  /** This daemon has no review route; it predates the endpoint. */
  | { kind: "unsupported" };

/**
 * Marks a page human-reviewed.
 *
 * `content` is the body the caller actually rendered. It is not decoration:
 * the Tauri backend hashes it and binds the presence capability to that exact
 * text, so passing anything other than what the human read either fails as
 * `stale` or, worse, attributes their approval to content they never saw.
 *
 * The capability itself is minted and submitted entirely inside the Rust
 * backend and never crosses this boundary in either direction (threat model
 * T1) — which is why this takes a page and its content, and not a token.
 */
export async function reviewPage(id: string, content: string): Promise<PageReviewOutcome> {
  return invoke<PageReviewOutcome>("review_page", { pageId: id, content });
}

/** Whether a review can succeed, and when it cannot, which fact stops it. */
export type PageReviewAvailability =
  /** Both the daemon and this build can carry it through. */
  | "ready"
  /** No review route on this daemon — too old, or unreachable. Fixable by
   *  upgrading, so the copy points there. */
  | "daemon_unsupported"
  /** This build cannot mint a capability on any daemon (owner-only secret
   *  protection is Unix-only today), so upgrading the daemon would not help
   *  and the copy must not suggest it. */
  | "platform_unsupported";

export async function pageReviewSupported(): Promise<PageReviewAvailability> {
  return invoke<PageReviewAvailability>("page_review_supported");
}

export async function createPage(input: CreatePageInput): Promise<CreatePageResponse> {
  const normalizedSpace = input.space?.trim() || null;
  const result = await invoke<Omit<CreatePageResponse, "warnings"> & { warnings?: string[] }>("create_page", {
    title: input.title.trim(),
    content: input.content.trim(),
    space: normalizedSpace,
  });
  return { ...result, warnings: result.warnings ?? [] };
}

export async function createPageDraft(input: PageDraftWriteInput): Promise<Page> {
  const page = await invokePageDraft<Page>("create_page_draft", {
    clientDraftId: input.clientDraftId,
    ...(input.folderPath !== undefined ? { folderPath: input.folderPath } : {}),
    title: input.title,
    content: input.content,
    space: input.space?.trim() || null,
  });
  return withDomain(page);
}

export async function updatePageDraft(input: UpdatePageDraftInput): Promise<Page> {
  const page = await invokePageDraft<Page>("update_page_draft", {
    id: input.id,
    expectedVersion: input.expectedVersion,
    title: input.title,
    content: input.content,
    space: input.space?.trim() || null,
  });
  return withDomain(page);
}

export async function publishPageDraft(input: PageDraftVersionInput): Promise<Page> {
  const page = await invokePageDraft<Page>("publish_page_draft", {
    id: input.id,
    expectedVersion: input.expectedVersion,
  });
  return withDomain(page);
}

export async function discardPageDraft(input: PageDraftVersionInput): Promise<void> {
  await invokePageDraft<void>("discard_page_draft", {
    id: input.id,
    expectedVersion: input.expectedVersion,
  });
}

/** @deprecated Use {@link getPage} instead. */
export async function getConcept(id: string): Promise<Page | null> {
  return getPage(id);
}

export interface UpdatePageInput {
  id: string;
  content: string;
  expectedVersion: number;
  callerId: "wenlan-app";
  operationId: string;
  /** Also confirm one basis of this note, if it is still at `version`. */
  confirmBasis?: { basis_page_id: string; version: number };
  /** The earlier version this save puts back; `content` is that version's text. */
  restoredFrom?: number;
}

export type UpdatePageFailureKind =
  | "not_found"
  | "auth_required"
  | "payload_too_large"
  | "validation"
  | "rate_limited"
  | "server"
  | "other";

export type BasisConfirmOutcome = "confirmed" | "moved_on" | "not_saved";

export type UpdatePageOutcome =
  | { outcome: "saved"; basisConfirm?: BasisConfirmOutcome; skippedTools?: SkippedTool[]; sourcesPutBack?: UndoFixSourceReport }
  | {
      outcome: "upgrade_required";
      reportedVersion: string;
      requiredFloor: string;
    }
  | { outcome: "conflict"; message: string }
  | {
      outcome: "failure";
      kind: UpdatePageFailureKind;
      status: number;
      message: string;
    };

export async function updatePage(
  input: UpdatePageInput,
): Promise<UpdatePageOutcome> {
  return invoke("update_page", { ...input });
}

export interface FixPageRangeInput {
  /** The tool the box named; the daemon asks no other. */
  tool?: FixTool | null;
  expectedVersion: number;
  /** UTF-8 byte offsets into the page's stored Markdown. */
  start: number;
  end: number;
  text: string;
  note: string;
}

export interface FixPageRangeResult {
  version: number;
  replacement: string;
  /** The tool that made the fix, from a daemon that says. */
  tool?: string | null;
}

/** Why a fix was refused: the daemon's code and plain sentence. */
export class FixPageRangeError extends Error {
  constructor(
    message: string,
    readonly code: string,
    readonly currentVersion?: number,
    /** The tool that was asked, when the daemon says. */
    readonly tool?: FixTool | null,
  ) {
    super(message);
  }
}

/** Fix now: the person's AI tool rewrites one selected stretch. A
 * refusal rejects with a {@link FixPageRangeError}. */
export async function fixPageRange(
  id: string,
  input: FixPageRangeInput,
): Promise<FixPageRangeResult> {
  try {
    return await invoke<FixPageRangeResult>("fix_page_range", {
      id,
      tool: input.tool ?? null,
      request: {
        expected_version: input.expectedVersion,
        start: input.start,
        end: input.end,
        text: input.text,
        note: input.note,
      },
    });
  } catch (error) {
    const text = pageDraftErrorText(error);
    const at = text.indexOf("{");
    if (at >= 0) {
      try {
        const payload: unknown = JSON.parse(text.slice(at));
        const code = typeof payload === "object" && payload !== null ? Reflect.get(payload, "code") : undefined;
        if (typeof code === "string" && code.startsWith("fix_")) {
          const message = Reflect.get(payload as object, "error");
          const current = Reflect.get(payload as object, "current_version");
          const tool = Reflect.get(payload as object, "tool");
          throw new FixPageRangeError(
            typeof message === "string" ? message : text,
            code,
            typeof current === "number" ? current : undefined,
            // Absent from a Wenlan before it: not known which tool.
            tool === "claude-code" || tool === "codex" ? tool : tool === null ? null : undefined,
          );
        }
      } catch (parsed) {
        if (parsed instanceof FixPageRangeError) throw parsed;
      }
    }
    // The daemon did answer, without a Fix now code: a refusal, not a lost
    // connection. An answer that could not be read may still be a saved fix.
    const status = typeof error === "object" && error !== null ? Reflect.get(error, "status") : undefined;
    if (typeof status === "number" || /returned \d{3}/.test(text)) throw new FixPageRangeError(text, "other");
    throw error;
  }
}

export interface FixSourceItem {
  kind: "memory" | "page";
  id: string;
  title: string;
  /** Why it was left as it is: `original` (the person's own file, an import,
   * an old chat), `locked`, `shared`, `unsure`, `never_said_it`; after an
   * Undo, `changed_since`, or `stopped` when Wenlan stopped during the fix. */
  why?: string | null;
}

/** What Fix now did to the sources of a fixed sentence. */
export interface FixSourceReport {
  corrected: FixSourceItem[];
  left: FixSourceItem[];
  /** Other pages that may say the old thing too; they are checked next. */
  pages_to_check: FixSourceItem[];
  /** The fixed page's version, when correcting its source moved it on. */
  page_version?: number | null;
}

/** Fix now, second half: correct the memory or page the fixed sentence came from. */
export async function fixPageSource(
  id: string,
  input: { tool?: FixTool | null; version: number; start: number; was: string; now: string; note: string },
): Promise<FixSourceReport> {
  const { tool, ...request } = input;
  return invoke<FixSourceReport>("fix_page_source", { id, tool: tool ?? null, request });
}

/** Puts back what {@link fixPageSource} corrected for the fix that made
 * `version`; answers what it could not put back. */
export interface UndoFixSourceReport {
  left: FixSourceItem[];
  /** The fix was stopped halfway: `left` may not be all, even when empty. */
  left_may_be_incomplete?: boolean;
}

/** @deprecated Use {@link updatePage} instead. */
export async function updateConcept(
  input: UpdatePageInput,
): Promise<UpdatePageOutcome> {
  return updatePage(input);
}

export type PageEditorDiagnosticInput =
  | {
      event: "daemon_floor_blocked";
      reportedVersion: string | null;
      requiredFloor: string;
    }
  | {
      event: "editor_fallback";
      reason: "load" | "construction";
    };

export async function recordPageEditorDiagnostic(
  input: PageEditorDiagnosticInput,
): Promise<void> {
  return invoke("record_page_editor_diagnostic", { ...input });
}

export async function deletePage(id: string): Promise<void> {
  return invoke("delete_page", { id });
}

/** @deprecated Use {@link deletePage} instead. */
export async function deleteConcept(id: string): Promise<void> {
  return deletePage(id);
}

export async function archivePage(id: string): Promise<void> {
  return invoke("archive_page", { id });
}

/** @deprecated Use {@link archivePage} instead. */
export async function archiveConcept(id: string): Promise<void> {
  return archivePage(id);
}

export async function searchPages(
  query: string,
  limit?: number,
): Promise<Page[]> {
  const pages = await invoke<Page[]>("search_pages", { query, limit: limit ?? 5 });
  return withDomainArray(pages);
}

/** @deprecated Use {@link searchPages} instead. */
export async function searchConcepts(
  query: string,
  limit?: number,
): Promise<Page[]> {
  return searchPages(query, limit);
}

export async function listPages(
  status?: string,
  domain?: string,
  limit?: number,
  offset?: number,
): Promise<Page[]> {
  const pages = await invoke<Page[]>("list_pages", { status, domain, limit, offset });
  return withDomainArray(pages);
}

/** @deprecated Use {@link listPages} instead. */
export async function listConcepts(
  status?: string,
  domain?: string,
  limit?: number,
  offset?: number,
): Promise<Page[]> {
  return listPages(status, domain, limit, offset);
}

/**
 * Explicit-browse sibling of {@link listPages}: same request, marked as a
 * human-initiated wiki browse so the daemon attaches `Page.truth` on each
 * result entry when its cutover is live.
 */
export async function listPagesExplicitBrowse(
  status?: string,
  domain?: string,
  limit?: number,
  offset?: number,
): Promise<Page[]> {
  const pages = await invoke<Page[]>("list_pages_explicit_browse", { status, domain, limit, offset });
  return withDomainArray(pages);
}

// ── Home delta feed ────────────────────────────────────────────────────

export interface RetrievalEvent {
  timestamp_ms: number;
  agent_name: string;
  query?: string | null;
  page_titles: string[];
  /** Stable page IDs corresponding 1:1 with page_titles. Empty on legacy events. */
  page_ids: string[];
  memory_snippets: string[];
}

export type PageChangeKind = "created" | "revised" | "merged" | "archived" | "restored";

/** @deprecated Use {@link PageChangeKind} instead. */
export type ConceptChangeKind = PageChangeKind;

export interface PageChange {
  page_id: string;
  title: string;
  change_kind: PageChangeKind;
  changed_at_ms: number;
  /** Who wrote the change: `human`, an agent, `shared_person:<member>`, ... */
  edited_by?: string | null;
  /** Sentences that change added, changed or removed. Absent for a new page. */
  changed_sentences?: number | null;
  /** The AI tool behind an `agent_refresh` change. */
  agent?: string | null;
}

/** @deprecated Use {@link PageChange} instead. */
export type ConceptChange = PageChange;

export async function listRecentRetrievals(limit?: number): Promise<RetrievalEvent[]> {
  return invoke<RetrievalEvent[]>("list_recent_retrievals", { limit: limit ?? 10 });
}

/** The newest page changes, newest first. With `space`, only that Space's pages. */
export async function listRecentChanges(limit?: number, space?: string): Promise<PageChange[]> {
  return invoke<PageChange[]>("list_recent_changes", { limit: limit ?? 10, space: space ?? null });
}

export type ActivityKind = "concept" | "memory";

// Discriminated-union — matches Rust's internally-tagged serde enum.
export type ActivityBadge =
  | { kind: "new" }
  | { kind: "revised" }
  | { kind: "refined" }
  | { kind: "growing"; added: number }
  | { kind: "needs_review" }
  | { kind: "none" };

export interface RecentActivityItem {
  kind: ActivityKind;
  id: string;
  title: string;
  snippet: string | null;
  timestamp_ms: number;
  badge: ActivityBadge;
}

export async function listRecentMemories(
  limit: number,
  sinceMs?: number,
): Promise<RecentActivityItem[]> {
  return invoke<RecentActivityItem[]>("list_recent_memories", {
    limit,
    sinceMs: sinceMs ?? null,
  });
}

export async function listUnconfirmedMemories(
  limit: number = 6,
): Promise<RecentActivityItem[]> {
  return invoke<RecentActivityItem[]>("list_unconfirmed_memories", { limit });
}

export async function listRecentPages(
  limit: number,
  sinceMs?: number,
): Promise<RecentActivityItem[]> {
  return invoke<RecentActivityItem[]>("list_recent_pages", {
    limit,
    sinceMs: sinceMs ?? null,
  });
}

/** @deprecated Use {@link listRecentPages} instead. */
export async function listRecentConcepts(
  limit: number,
  sinceMs?: number,
): Promise<RecentActivityItem[]> {
  return listRecentPages(limit, sinceMs);
}

export interface ExportStats {
  exported: number;
  skipped: number;
  failed: number;
}

export interface ExportPageResponse {
  path: string;
}

export async function exportPagesToObsidian(
  vaultPath: string,
): Promise<ExportStats> {
  return invoke("export_pages_to_obsidian", { vaultPath });
}

/** @deprecated Use {@link exportPagesToObsidian} instead. */
export async function exportConceptsToObsidian(
  vaultPath: string,
): Promise<ExportStats> {
  return exportPagesToObsidian(vaultPath);
}

export async function exportPageToObsidian(
  pageId: string,
  vaultPath: string,
): Promise<ExportPageResponse> {
  return invoke("export_page_to_obsidian", { pageId, vaultPath });
}

/** @deprecated Use {@link exportPageToObsidian} instead. */
export async function exportConceptToObsidian(
  conceptId: string,
  vaultPath: string,
): Promise<ExportPageResponse> {
  return exportPageToObsidian(conceptId, vaultPath);
}

/**
 * The typed rejection `export_pages_as_okf` returns, before sending anything,
 * when the background service predates OKF export (app/src/search.rs
 * `OKF_EXPORT_ERROR_DAEMON_TOO_OLD`). Such a service would write an Obsidian
 * export into the folder and still report success.
 */
export const OKF_EXPORT_ERROR_DAEMON_TOO_OLD = "okf-export:daemon-too-old";

export function isOkfExportDaemonTooOld(error: unknown): boolean {
  const text = error instanceof Error ? error.message : error;
  return text === OKF_EXPORT_ERROR_DAEMON_TOO_OLD;
}

/**
 * Write every page, across all Spaces, as an OKF v0.2 bundle into `targetDir`
 * (an absolute folder path). The daemon decides whether the folder is safe to
 * write: a non-empty folder that is not an earlier Wenlan OKF export, or a
 * truth cutover in progress, rejects with a 409 whose sentence
 * {@link daemonErrorMessage} extracts. A service too old to write OKF rejects
 * with {@link OKF_EXPORT_ERROR_DAEMON_TOO_OLD} instead.
 */
export async function exportPagesAsOkf(targetDir: string): Promise<ExportStats> {
  return invoke("export_pages_as_okf", { targetDir });
}

// ===== Knowledge Directory =====

export async function getKnowledgePath(): Promise<string> {
  return invoke("get_knowledge_path");
}

export interface KnowledgePathInfo {
  path: string;
  /** A folder the person picked; the pages move there when the daemon restarts. */
  pending_path?: string;
  /** Why the last move stopped. The pages stayed at `path`. */
  move_error?: string;
}

export async function getKnowledgePathInfo(): Promise<KnowledgePathInfo> {
  return invoke("get_knowledge_path_info");
}

/** Ask for the pages folder to move to `path` at the daemon's next start. */
export async function setKnowledgePath(path: string): Promise<KnowledgePathInfo> {
  return invoke("set_knowledge_path", { path });
}

/** Notes a linked vault keeps on one side after many went from the other. */
export interface KeptNotes {
  notes: string[];
  /** When the latest of them went, in seconds since the epoch. */
  since: number;
}

export interface LinkedVault {
  path: string;
  folder: string;
  /** May the AI change its notes directly? Absent until the person answers, which counts as no. */
  ai_edits?: boolean;
  /** When it was linked, in seconds since the epoch. */
  linked_at?: number;
  /** Notes gone from the vault whose pages were kept, because many went at once. */
  kept_pages?: KeptNotes;
  /** Notes whose pages are gone, kept in the vault for the same reason. */
  kept_notes?: KeptNotes;
  /** Notes Git left a conflict in, which wait until the person settles it. */
  conflicts?: KeptNotes;
  /** Its GitHub repository, when the person connected it. */
  github?: GithubFolderStatus;
}

/** Why a connected folder waits for the person; `why` is the daemon's code. */
export interface GithubFolderProblem {
  why: string;
  count?: number;
  on_github?: boolean;
  files?: string[];
  file?: string;
  said?: string;
  /** For `two_libraries`. */
  library?: string;
  here?: LibraryHolds;
  there?: LibraryHolds;
}

/** Where a connected folder stands. */
export interface GithubFolderStatus {
  /** `owner/name` on GitHub. */
  repository: string;
  state: "not_yet" | "synced" | "later" | "stopped";
  problem?: GithubFolderProblem;
  /** Second versions of files both sides had changed, while they are there. */
  kept_both?: string[];
  synced_at?: number;
}

/** How many files may go on each side, because that many went on the other. */
export interface MayDelete {
  in_folder?: number;
  on_github?: number;
}

/** A linked folder that belongs to a repository on GitHub, connected or not. */
export interface FolderOnGithub {
  path: string;
  repository: string;
}

/** The person's GitHub sign-in. It never holds a token. */
export interface GithubSignIn {
  state: "signed_out" | "waiting" | "signed_in" | "sign_in_again";
  login?: string;
  /** The name the person gave on GitHub, if any. */
  name?: string;
  /** Their picture there, as a `data:` address. */
  picture?: string;
  /** While waiting: the short code, and the GitHub page to type it on. */
  code?: string;
  open?: string;
  /** While waiting: seconds to leave between two checks. */
  check_every?: number;
  /** Why the last code did not work. */
  problem?: "code_expired" | "declined" | "refused";
}

export interface LinkedVaults {
  vaults: LinkedVault[];
  /** After a link: how many notes its first copy brought into the Wiki. */
  notes_added?: number;
}

/** Link an Obsidian vault into the Wiki as a folder of pages you edit directly. */
export async function linkObsidianVault(path: string): Promise<LinkedVaults> {
  return invoke("link_obsidian_vault", { path });
}

/** The Obsidian vaults linked into the Wiki. */
export async function listLinkedVaults(): Promise<LinkedVaults> {
  return invoke("list_linked_vaults");
}

/** Answer "may the AI change this vault's notes directly?" (asked once). */
export async function setLinkedVaultAiEdits(path: string, allow: boolean): Promise<LinkedVaults> {
  return invoke("set_linked_vault_ai_edits", { path, allow });
}

/** The linked folders that belong to a repository on GitHub. */
export async function listFoldersOnGithub(): Promise<FolderOnGithub[]> {
  const answer = await invoke<{ folders: FolderOnGithub[] }>("list_folders_on_github");
  return answer.folders;
}

/** Keep a linked folder the same as its GitHub repository, or stop. */
export async function connectFolderToGithub(path: string, on: boolean): Promise<LinkedVaults> {
  return invoke("connect_folder_to_github", { path, on });
}

/**
 * Look at a connected folder now; the first time can take minutes.
 * `mayDelete` is what the person said may go although it is many.
 */
export async function syncFolderWithGithub(path: string, mayDelete: MayDelete = {}): Promise<LinkedVaults> {
  return invoke("sync_folder_with_github", { path, mayDelete });
}

/** Who is signed in to GitHub. */
export async function githubSignIn(): Promise<GithubSignIn> {
  return invoke("github_sign_in");
}

/** A new short code to type on GitHub. */
export async function githubSignInStart(): Promise<GithubSignIn> {
  return invoke("github_sign_in_start");
}

/** Whether the code was used yet. */
export async function githubSignInCheck(): Promise<GithubSignIn> {
  return invoke("github_sign_in_check");
}

/** Forget the sign-in on this computer. */
export async function githubSignOut(): Promise<GithubSignIn> {
  return invoke("github_sign_out");
}

/** Where the library is kept on GitHub, and where it could be. */
export interface LibraryOnGithub {
  /** `owner/wenlan`, or the one the person's other computers use. */
  suggested?: string;
  /** GitHub's page that makes that repository, filled in. */
  create: string;
  /** GitHub's page where the person lets Wenlan use it. */
  allow: string;
  library?: GithubFolderStatus;
  /** Bringing both sides together the first time, which can take minutes.
   *  With a `problem`, GitHub did not answer and it is tried again by itself. */
  starting?: boolean;
  /** The folder the library syncs through instead. */
  other_folder?: string;
  /** Why the repository just asked for could not be used. */
  problem?: GithubFolderProblem;
}

export async function libraryOnGithub(): Promise<LibraryOnGithub> {
  return invoke("library_on_github");
}

/** Keep the library in this private repository. The first time can take
 *  minutes, and goes on without anyone waiting for it. `bringTogether` is the
 *  library of the problem `two_libraries` the person said yes to. */
export async function keepLibraryOnGithub(repository: string, bringTogether: string | null = null): Promise<LibraryOnGithub> {
  return invoke("keep_library_on_github", { repository, bringTogether });
}

/** Look at the library's repository now. */
export async function syncLibraryWithGithub(mayDelete: MayDelete = {}): Promise<LibraryOnGithub> {
  return invoke("sync_library_with_github", { mayDelete });
}

/** One computer signed in to the person's Wenlan account. */
export interface AccountComputer {
  /** The id the library's folder knows it by too. */
  id: string;
  name: string;
  here: boolean;
  seen_at: number;
}

/** The person's Wenlan account, as it stood at the last look. */
export interface WenlanAccount {
  /** `off`: this Wenlan has no account service to ask. */
  state: "off" | "signed_out" | "signed_in" | "removed_elsewhere" | "sign_in_again";
  sign_ins: { provider: string; login: string }[];
  /** Where the library is, as `github:alex/wenlan`. */
  library?: string;
  computers: AccountComputer[];
}

export async function wenlanAccount(): Promise<WenlanAccount> {
  return invoke("wenlan_account");
}

/** Sign another computer out. Its pages stay there. */
export async function removeAccountComputer(id: string): Promise<WenlanAccount> {
  return invoke("remove_account_computer", { id });
}

/** Sign in to it again, once its own sign-in here ran out. */
export async function signInToAccount(): Promise<WenlanAccount> {
  return invoke("sign_in_to_account");
}

/** Delete what the account's service knows, and sign out here. */
export async function deleteAccount(): Promise<WenlanAccount> {
  return invoke("delete_account");
}

/** Restart the daemon so it moves the pages folder. Rejects with a typed restart error. */
export async function restartDaemonToMovePages(): Promise<string> {
  return invoke("restart_daemon_to_move_pages");
}

// ===== The person's own vault notes =====

/** Whether AI may change one of the person's notes. Never is the default. */
export type AiChanges = "ask_first" | "never";

/** The setting at one vault-relative path and where it comes from. */
export interface NoteAiChanges {
  /** `""` is the vault, a folder ends with `/`. */
  path: string;
  value: AiChanges;
  from: "file" | "folder" | "vault" | "default" | "pdf";
}

/** A change an AI proposed to a note; nothing is written until accepted. */
export interface NoteProposal {
  id: string;
  source_id: string;
  path: string;
  content: string;
  reason: string;
  agent: string;
  created_at: number;
  base_hash: string;
}

export async function getNoteAiChanges(sourceId: string, path: string): Promise<NoteAiChanges> {
  return invoke("get_note_ai_changes", { sourceId, path });
}

/** `value: null` clears the setting at `path`, so the folder or vault one applies. */
export async function setNoteAiChanges(sourceId: string, path: string, value: AiChanges | null): Promise<NoteAiChanges> {
  return invoke("set_note_ai_changes", { sourceId, path, value });
}

export async function listNoteProposals(sourceId?: string): Promise<NoteProposal[]> {
  return invoke("list_note_proposals", { sourceId: sourceId ?? null });
}

export async function getNoteProposal(id: string): Promise<{ proposal: NoteProposal; current: string }> {
  return invoke("get_note_proposal", { id });
}

export async function acceptNoteProposal(id: string): Promise<{ file: string }> {
  return invoke("accept_note_proposal", { id });
}

export async function dismissNoteProposal(id: string): Promise<void> {
  return invoke("dismiss_note_proposal", { id });
}

export async function countKnowledgeFiles(): Promise<number> {
  return invoke("count_knowledge_files");
}

// ===== Page attachments =====

/** A file copied into the pages folder's `_attachments/`. */
export interface AttachedFile {
  /** Root-relative link target, `_attachments/<name>`. */
  path: string;
  absolute_path: string;
  kind: "image" | "video" | "audio";
  bytes: number;
  /** The Markdown line that shows the file in a page. */
  markdown: string;
  created: boolean;
}

/** The folder of files shown in pages; the webview may load files from it. */
export async function pageAttachmentsDir(): Promise<string> {
  return invoke("page_attachments_dir");
}

/** Where an Obsidian embed's file is, found anywhere in the pages folder;
 *  with the page it is on, a file in that page's own folder wins. Null when no
 *  image, video or sound by that name exists. The app lets the webview load that one
 *  file. */
export async function resolvePageEmbed(name: string, pageId?: string | null): Promise<string | null> {
  return invoke("resolve_page_embed", { name, pageId: pageId ?? null });
}

/** Copy a file on this computer into the pages folder. */
export async function attachFileToPage(path: string, alt?: string): Promise<AttachedFile> {
  return invoke("attach_file_to_page", { path, alt: alt ?? null });
}

/** Copy pasted or dropped file bytes into the pages folder. */
export async function attachBytesToPage(name: string, bytes: Uint8Array): Promise<AttachedFile> {
  return invoke("attach_bytes_to_page", bytes, {
    headers: { "x-file-name": encodeURIComponent(name) },
  });
}

/** Download an image by its web address and copy it into the pages folder. */
export async function attachImageUrlToPage(url: string): Promise<AttachedFile> {
  return invoke("attach_image_url_to_page", { url });
}

// ===== Profile =====

export async function getProfile(): Promise<Profile | null> {
  return invoke<Profile | null>("get_profile");
}

export async function updateProfile(
  id: string,
  name?: string,
  displayName?: string,
  email?: string,
  bio?: string,
  avatarPath?: string,
): Promise<void> {
  return invoke("update_profile", {
    id,
    name: name ?? null,
    display_name: displayName ?? null,
    email: email ?? null,
    bio: bio ?? null,
    avatar_path: avatarPath ?? null,
  });
}

// ===== Agents =====

export async function listAgents(): Promise<AgentConnection[]> {
  return invoke<AgentConnection[]>("list_agents");
}

export async function getAgent(name: string): Promise<AgentConnection | null> {
  return invoke<AgentConnection | null>("get_agent", { name });
}

export async function updateAgent(
  name: string,
  updates: {
    agentType?: string;
    description?: string;
    enabled?: boolean;
    trustLevel?: string;
    /** Pass empty string to clear the display_name. */
    displayName?: string;
  },
): Promise<void> {
  return invoke("update_agent", {
    name,
    agent_type: updates.agentType ?? null,
    description: updates.description ?? null,
    enabled: updates.enabled ?? null,
    trust_level: updates.trustLevel ?? null,
    display_name: updates.displayName ?? null,
  });
}

export async function deleteAgent(name: string): Promise<void> {
  return invoke("delete_agent", { name });
}

// ===== Pin / Unpin =====

export async function pinMemory(sourceId: string): Promise<void> {
  return invoke("pin_memory", { sourceId });
}

export async function unpinMemory(sourceId: string): Promise<void> {
  return invoke("unpin_memory", { sourceId });
}

export async function listPinnedMemories(): Promise<MemoryItem[]> {
  const memories = await invoke<MemoryItem[]>("list_pinned_memories");
  return withDomainArray(memories);
}

// ===== Import =====

export interface ImportResult {
  imported: number;
  skipped: number;
  /** Every line counted in `skipped`, with why. */
  skipped_lines?: { text: string; reason: "too_short" | "heading" | "repeated" | "already_saved" | "empty" }[];
  breakdown: Record<string, number>;
  entities_created: number;
  observations_added: number;
  relations_created: number;
  batch_id: string;
}

export async function importMemories(
  source: string,
  content: string,
  label?: string,
  chunk?: { batchId: string; chunkIndex: number; chunkTotal: number },
): Promise<ImportResult> {
  return invoke("import_memories_cmd", {
    source,
    content,
    label: label ?? null,
    batchId: chunk?.batchId ?? null,
    chunkIndex: chunk?.chunkIndex ?? null,
    chunkTotal: chunk?.chunkTotal ?? null,
  });
}

// ===== Import batches (honest phased progress) =====
//
// One import is a batch: the client generates a batch id up front, uploads the
// parsed memories in chunks, and then reads live row counts back through
// `import_batch_status_cmd`. `done`/`total` are rows, never elapsed time.
// `distill` never reports a usable `total` (always 0): render it as a live
// count, never as a bar.

export type ImportPhase = "ingest" | "store" | "detect" | "enrich" | "link" | "distill";

export type ImportPhaseState = "pending" | "running" | "complete" | "failed";

export interface ImportPhaseStatus {
  phase: ImportPhase;
  state: ImportPhaseState;
  /** Units finished — memories for every phase except `distill`, which counts pages. */
  done: number;
  /** Units expected. 0 means not yet known: render as waiting, never as 0%. */
  total: number;
  /** Units that failed and will not be retried. */
  failed: number;
}

export interface ImportBatchStatus {
  batch_id: string;
  /** The `import_source` the memories were written with (chatgpt, claude, other). */
  source: string;
  started_at: number;
  updated_at: number;
  /** Import requests received so far for this batch. */
  chunks_received: number;
  memories_imported: number;
  memories_skipped: number;
  /** Entities this batch's memories link to, by lifecycle state. */
  entities_detected: number;
  entities_established: number;
  pages_distilled: number;
  phases: ImportPhaseStatus[];
  /** Every background phase has settled (complete or failed). */
  complete: boolean;
  space?: string | null;
}

export interface ActiveImportBatchesResponse {
  batches: ImportBatchStatus[];
}

/** Memories per `import_memories_cmd` call. n memories produce ceil(n/500) calls. */
export const IMPORT_CHUNK_SIZE = 500;

export async function getImportBatchStatus(batchId: string): Promise<ImportBatchStatus> {
  return invoke("import_batch_status_cmd", { batchId });
}

export async function getActiveImportBatches(): Promise<ActiveImportBatchesResponse> {
  return invoke("active_import_batches_cmd");
}

// ===== Chat Export Import =====

export interface ImportChatExportResponse {
  import_id: string;
  vendor: string;
  conversations_total: number;
  conversations_new: number;
  /** Chats imported before that went on since and got their new messages. */
  conversations_updated?: number;
  conversations_unreadable?: number;
  conversations_skipped_existing: number;
  conversations_left_out?: number;
  /** Chats whose files could not all be kept; their text is in. */
  originals_failed?: number;
  memories_stored: number;
}

export async function importChatExport(
  path: string,
): Promise<ImportChatExportResponse> {
  return invoke<ImportChatExportResponse>("import_chat_export", { path });
}

/** The browser's way: it has the file itself, not a path. */
export async function importChatExportFile(file: File): Promise<ImportChatExportResponse> {
  return invoke<ImportChatExportResponse>("import_chat_export_file", { file });
}

export async function saveTempFile(bytes: Uint8Array, filename: string): Promise<string> {
  return invoke<string>("save_temp_file", { bytes: Array.from(bytes), filename });
}

/** User-facing labels for import pipeline stages. Reusable across any UI
 *  that references import state (settings, home, notifications, etc.). */
export const IMPORT_STAGE_LABELS: Record<string, string> = {
  parsing: "Reading archive",
  stage_a: "Importing conversations",
  stage_b: "Classifying and extracting entities",
  done: "Complete",
  error: "Failed",
};

/** Get a user-facing label for an import stage. Falls back to the raw value. */
export function importStageLabel(stage: string): string {
  return IMPORT_STAGE_LABELS[stage] ?? stage;
}

export interface PendingImport {
  id: string;
  vendor: string;
  stage: string;
  source_path: string;
  processed_conversations: number;
  total_conversations: number | null;
}

export async function listPendingImports(): Promise<PendingImport[]> {
  return invoke<PendingImport[]>("list_pending_imports");
}

// ===== Avatar =====

export async function setAvatar(sourcePath: string): Promise<string> {
  return invoke("set_avatar", { sourcePath });
}

export async function getAvatarDataUrl(): Promise<string | null> {
  return invoke<string | null>("get_avatar_data_url");
}

export async function removeAvatar(): Promise<void> {
  return invoke("remove_avatar");
}

// ===== Setup Wizard =====

// `Reading` and its predicates live in ./reading, NOT here: component
// tests mock this whole module, and a rule about failed measurements must
// not vanish with the mock. The type is re-exported so wire consumers can
// keep importing it from one place (types are erased, so the re-export
// survives `vi.mock`).
export type { Reading } from "./reading";
import type { Reading } from "./reading";

/** How a client is present on this machine. `detected` is the superset
 *  ("installed" or "config_only"); this says which. `config_only` means no
 *  program was found at any known location, only the client's config or home
 *  folder: a leftover, or a program installed somewhere unusual. */
export type McpInstallState =
  | { kind: "installed" }
  | { kind: "config_only" }
  | { kind: "not_found" }
  | { kind: "unreadable"; error: string };

export type McpRepairReason =
  | "command_missing"
  | "command_not_found"
  | "command_not_runnable"
  | "args_invalid"
  // The daemon can add a more specific diagnostic without making an older
  // frontend fail to recognize that the row needs the generic repair flow.
  | (string & {});

/** Whether the raw `wenlan` entry in the client's own config would launch.
 *  `needs_repair` is fixed by the existing `write_mcp_config` command. */
export type McpEntryHealth =
  | { kind: "no_entry" }
  | { kind: "healthy" }
  | { kind: "needs_repair"; reason: McpRepairReason; detail: string }
  | { kind: "unreadable"; error: string };

export interface McpClient {
  name: string;
  client_type: string;
  /** Null when the directory this client's config hangs off could not be
   *  determined — there is no path to show, and no honest placeholder. */
  config_path: string | null;
  detected: Reading;
  already_configured: Reading;
  /** The file half of `already_configured`: a raw `wenlan`/`origin` entry. */
  has_raw_entry: Reading;
  /** Both a `wenlan` AND a legacy `origin` raw entry. */
  has_raw_duplicate: Reading;
  /** The plugin half of `already_configured`. */
  has_plugin: Reading;
  /** Optional until every mock supplies it; the app always sends it. */
  install_state?: McpInstallState;
  /** Optional until every mock supplies it; the app always sends it. */
  entry_health?: McpEntryHealth;
  /** Whether Wenlan's skills are in this tool's skills folder. `null` for a
   *  tool without one (the plugin clients, Claude Desktop, Muse Code). */
  has_skills?: Reading | null;
}

export async function shouldShowWizard(): Promise<boolean> {
  return invoke("should_show_wizard");
}

/** This machine's config file says setup finished. Answers without the daemon. */
export async function localSetupCompleted(): Promise<boolean> {
  return invoke("local_setup_completed");
}

export async function getSetupCompleted(): Promise<boolean> {
  return invoke("get_setup_completed");
}

export async function setSetupCompleted(completed: boolean): Promise<void> {
  return invoke("set_setup_completed", { completed });
}

export async function detectMcpClients(): Promise<McpClient[]> {
  return invoke("detect_mcp_clients_cmd");
}

/** Writes the raw `wenlan` MCP entry into `clientType`'s config file.
 *
 *  RESOLVES WITH the resolver inputs that could NOT be determined while the
 *  command it wrote was chosen. An empty array is itself a measurement — every
 *  input was read. A non-empty one means the write went through off a search
 *  that never built some of its candidates, and the caller must say so rather
 *  than render a plain success. This used to resolve with `void`, so the two
 *  were the same event to every caller (round 6, D3's boundary defect). */
export async function writeMcpConfig(clientType: string): Promise<UndeterminedInput[]> {
  return invoke("write_mcp_config", { clientType });
}

/** Removes the raw `wenlan`/legacy `origin` MCP entry from `clientType`'s
 *  config file — the Diagnostics fix for a double registration (a plugin plus
 *  a raw entry). Leaves sibling servers and unrelated config intact. Rejects
 *  with a plain error if the file is missing or has no such entry. */
/** Turns Wenlan off for one AI tool: a plugin tool loses its plugin, any
 *  tool loses a raw entry it has; something already off is not an error. */
export async function disconnectClient(clientType: string): Promise<void> {
  return invoke("disconnect_client", { clientType });
}

export async function removeRawMcpEntry(clientType: string): Promise<void> {
  return invoke("remove_raw_mcp_entry", { clientType });
}

/** Removes ONLY the legacy `origin` MCP entry from `clientType`'s config,
 *  keeping the live `wenlan` entry — the Diagnostics fix for a raw+raw
 *  duplicate (both `wenlan` and `origin` present, on a no-plugin client).
 *  Unlike removeRawMcpEntry, it never drops `wenlan`. Rejects with a plain
 *  error if the file is missing or has no `origin` entry. */
export async function removeLegacyMcpEntry(clientType: string): Promise<void> {
  return invoke("remove_legacy_mcp_entry", { clientType });
}

export interface WenlanMcpEntry {
  command: string;
  args: string[];
}

/** The entry, plus the resolver inputs that could not be determined while
 *  choosing it. Kept as a wrapper rather than extra fields on
 *  `WenlanMcpEntry`, because that shape is written verbatim into the user's
 *  client config file and must stay exactly `{command, args}`. */
export interface WenlanMcpEntryReport {
  entry: WenlanMcpEntry;
  /** Empty means every input was read. Non-empty means this command was
   *  chosen by a search that did not cover the paths it looks like it
   *  covered — indistinguishable from a complete search before round 6. */
  undetermined: UndeterminedInput[];
}

/** Returns the `wenlan` MCP server entry (command + args) with real values —
 *  either a resolved local binary path (dev) or `npx -y wenlan-mcp` (prod) —
 *  together with anything the search could not determine. */
export async function getWenlanMcpEntry(): Promise<WenlanMcpEntryReport> {
  return invoke("get_wenlan_mcp_entry");
}

export type PluginInstallClientType = "claude_code" | "codex_cli";

/** Installs the Wenlan plugin for `clientType` (marketplace add, then
 *  plugin install/add) by shelling out to that client's CLI — never writes
 *  a raw MCP entry (`~/.claude.json` or `[mcp_servers.wenlan]`), since the
 *  plugin registers its own MCP server. Idempotent: resolves if the
 *  marketplace or plugin is already present. Rejects with a plain error
 *  message ("Claude Code CLI not found" / "Codex CLI not found", a step
 *  failure, or "unsupported client type") — callers must not block the
 *  wizard on that rejection. */
export async function installClientPlugin(clientType: PluginInstallClientType): Promise<void> {
  return invoke("install_client_plugin", { clientType });
}

/** Copies Wenlan's skills (the `wenlan` front door plus brief, capture,
 *  recall and handoff) into `clientType`'s own skills folder. Only for a tool
 *  whose `has_skills` is not null. Refuses, writing nothing, when a skill
 *  folder of the same name exists that Wenlan did not put there. Resolves with
 *  the skills folder it wrote to. */
export async function installClientSkills(clientType: string): Promise<string> {
  return invoke("install_client_skills", { clientType });
}

/** Tell the daemon the user connected `clientType` when setup found it already
 *  configured (so neither a config write nor a plugin install ran). Resolves
 *  to whether the daemon accepted the row; false for an unknown client or a
 *  daemon that is down or slow. Best-effort: it never rejects on those. */
export async function registerConnectedAgent(clientType: string): Promise<boolean> {
  return invoke("register_connected_agent", { clientType });
}

// ===== Wire State (real, resolved wiring — wizard progress + Diagnostics) =====

/** Whether the daemon this app spawned sits in the app's kill-on-close job
 *  object — i.e. whether a hard kill of the app really ends it. `unbound`
 *  carries why the binding failed; `not_supported` is a platform without job
 *  objects. */
export type JobBinding =
  | { state: "bound" }
  | { state: "unbound"; reason: string }
  | { state: "not_supported" };

/** What `stop_sidecar` established about the daemon it was asked to stop.
 *  `ended` is the only outcome that means the guarantee held; an identity that
 *  could not be captured lands on `could_not_measure`, never on `ended`. */
export type SidecarStopOutcome =
  | { outcome: "no_sidecar" }
  | { outcome: "ended" }
  | { outcome: "still_running"; reason: string }
  | { outcome: "could_not_measure"; reason: string };

export interface DaemonWire {
  base_url: string;
  reachable: boolean;
  version: string | null;
  error: string | null;
  /** `null`/absent means this app owns no sidecar (a service holds the daemon,
   *  or it exited). It is never a stand-in for `{ state: "bound" }`. */
  sidecar_job_binding?: JobBinding | null;
  /** True when this app started a sidecar without being able to measure
   *  whether launchd already owned the daemon — two daemons are then possible
   *  for a reason nothing else on this surface would show. */
  sidecar_spawned_on_unknown_owner: boolean;
  /** Outcome of the most recent sidecar stop, or `null` if the app has not
   *  tried to stop one in this process. `null` is not `ended`. */
  last_sidecar_stop?: SidecarStopOutcome | null;
}

/** What a `wenlan-mcp` candidate path turned out to be. `absent` is the only
 *  measured absence; `unreadable` is a failed look and must never be read as
 *  one. `not_a_file` is a directory (or similar) squatting on the name, and
 *  `not_executable` is a real file that cannot be a program — empty, or (on
 *  Unix) with no execute bit. Both of those are MEASURED negatives, same
 *  standing as `absent`. */
export type CandidateProbe =
  | { kind: "file" }
  | { kind: "not_a_file" }
  | { kind: "not_executable"; reason: string }
  | { kind: "absent" }
  | { kind: "unreadable"; error: string };

export interface BinaryCandidate {
  path: string;
  /** The measurement. There is deliberately no `exists: boolean` beside it:
   *  that boolean answered `false` for "absent", for "a directory squats on
   *  the name" and for "the OS refused to look", and every reader that took it
   *  inherited the conflation this trail exists to remove. Match on `kind`. */
  state: CandidateProbe;
  source: "WENLAN_MCP_DEV_BIN" | "installed" | "bundled" | "cargo";
}

/** A candidate the OS would not answer about, with its error. */
export interface UnreadableCandidate {
  path: string;
  error: string;
}

export interface BinaryWire {
  /** The command setup would write — or `null` when the binary search could
   *  not be completed, in which case setup writes NOTHING and leaves the
   *  user's existing config alone. Render the null; there is no honest
   *  placeholder, because no command was chosen. */
  command: string | null;
  args: string[];
  /** Set exactly when `command` is null: why nothing could be resolved.
   *  `unreadable` is candidate PATHS the OS refused to answer about. */
  unresolved?: {
    message: string;
    unreadable: UnreadableCandidate[];
  };
  /** Inputs the candidate paths hang off that could not be determined at all,
   *  so those candidates were never built and have NO entry in `candidates`.
   *  A short `candidates` list is therefore not evidence the search was short —
   *  read this for that.
   *
   *  Sits beside `command`, NOT inside `unresolved`, and that placement is the
   *  point: it used to be reachable only when `command` was null, which made an
   *  undetermined input impossible to report on a search that FOUND something —
   *  exactly when it is invisible, because the command reads as a complete
   *  answer. Non-empty beside a command means "this command was chosen, and
   *  these inputs were never read". */
  undetermined: UndeterminedInput[];
  candidates: BinaryCandidate[];
}

/** An input the candidate paths hang off that could not be determined — the
 *  home directory, the app's own directory, `WENLAN_MCP_DEV_BIN`. `blocked`
 *  names the candidate sources that were never probed because of it. */
export interface UndeterminedInput {
  input: string;
  blocked: string;
  error: string;
}

export interface ClientWire {
  client_type: string;
  name: string;
  /** Three-valued — see [`Reading`]. A client the app could not look at is
   *  NOT a client that is absent, and this card is the one surface whose
   *  whole job is telling a user which of the two they are looking at. */
  detected: Reading;
  /** Null when the config directory could not be determined. */
  config_path: string | null;
  has_raw_entry: Reading;
  /** Config holds BOTH a `wenlan` and a legacy `origin` raw entry — the
   *  raw+raw duplicate. For a no-plugin client (Cursor, Gemini CLI) this is
   *  the only signal of a duplicate, and it routes to `removeLegacyMcpEntry`,
   *  which removes only `origin`. */
  has_raw_duplicate: Reading;
  has_plugin: Reading;
  /** `unknown` is the route for a client whose detection or plugin state could
   *  not be read: there is no instruction to give, and naming one would be an
   *  instruction derived from a failed measurement. */
  route: "plugin" | "config" | "skip" | "unknown";
}

export interface WireState {
  daemon: DaemonWire;
  mcp_binary: BinaryWire;
  clients: ClientWire[];
}

/** The real, resolved wiring of Wenlan on this machine: daemon
 *  reachability, the `wenlan-mcp` binary that would actually be written into
 *  a client config (with the full candidate trail — missing paths included,
 *  never silently dropped), and per-client MCP routing. Never rejects on a
 *  down daemon (`daemon.reachable: false` instead). */
export async function getWireState(): Promise<WireState> {
  return invoke("wire_state");
}

/** Outcome of an on-demand daemon start. Discriminated by `status`: the daemon
 *  was already up (`already_running`), launchd owns it (`launchd_managed`), we
 *  spawned it (`started`), or we could not (`failed`, with a reason to show). */
export type DaemonStartResult =
  | { status: "started" }
  | { status: "already_running" }
  | { status: "launchd_managed" }
  | { status: "failed"; message: string };

/** Start the wenlan-server sidecar if nothing already serves it — the healing
 *  action behind Diagnostics' daemon-down state. Guarded app-side: a live port
 *  or a launchd-managed daemon is never double-spawned. */
export async function startDaemonSidecar(): Promise<DaemonStartResult> {
  return invoke("start_daemon_sidecar");
}

/** Startup's LaunchAgent preflight state, read without waiting for the daemon.
 *  A terminal failure lets first-run UI explain the required app restart while
 *  ordinary cold starts continue through the daemon-backed boot gate. */
export type StartupPreflightStatus = "pending" | "ready" | "failed";

export async function getStartupPreflightStatus(): Promise<StartupPreflightStatus> {
  return invoke("get_startup_preflight_status");
}

// ===== Onboarding Journey Milestones =====

export type MilestoneId =
  | "intelligence-ready"
  | "first-memory"
  | "first-recall"
  | "first-concept"
  | "graph-alive"
  | "second-agent";

export interface MilestoneRecord {
  id: MilestoneId;
  first_triggered_at: number;
  acknowledged_at: number | null;
  payload: Record<string, unknown> | null;
}

export async function listOnboardingMilestones(): Promise<MilestoneRecord[]> {
  return invoke("list_onboarding_milestones");
}

export async function acknowledgeOnboardingMilestone(id: MilestoneId): Promise<void> {
  return invoke("acknowledge_onboarding_milestone", { id });
}

export async function resetOnboardingMilestones(): Promise<void> {
  return invoke("reset_onboarding_milestones");
}

// ===== Briefing & Contradictions =====

export interface BriefingResponse {
  content: string;
  new_today: number;
  primary_agent: string | null;
  generated_at: number;
  is_stale: boolean;
}

export interface ContradictionItem {
  id: string;
  new_content: string;
  existing_content: string;
  new_source_id: string;
  existing_source_id: string;
}

export async function getBriefing(): Promise<BriefingResponse> {
  return invoke("get_briefing");
}

export async function getPendingContradictions(): Promise<ContradictionItem[]> {
  return invoke("get_pending_contradictions");
}

// ===== Profile Narrative =====

export interface NarrativeResponse {
  content: string;
  generated_at: number;
  is_stale: boolean;
  memory_count: number;
}

export async function getProfileNarrative(): Promise<NarrativeResponse> {
  return invoke("get_profile_narrative");
}

export async function regenerateNarrative(): Promise<NarrativeResponse> {
  return invoke("regenerate_narrative");
}

// ===== Agent Activity =====

export interface AgentActivityItem {
  id: number;
  timestamp: number;
  agent_name: string;
  action: string;
  memory_ids: string | null;
  query: string | null;
  detail: string | null;
  memory_titles: string[];
  /** Links that the daemon could resolve when it listed this activity. */
  opens?: { kind: "memory" | "page"; id: string; title: string }[];
}

export async function listAgentActivity(
  limit?: number,
  agentName?: string,
  since?: number,
  only?: "changes" | "reads",
  /** Only these Spaces' events; undefined lists the whole library, an empty list none. */
  spaces?: readonly string[],
): Promise<AgentActivityItem[]> {
  return invoke("list_agent_activity", {
    limit: limit ?? 50,
    agentName: agentName ?? null,
    since: since ?? null,
    // Leaves reads, or changes, out before the limit, so one never pushes the other out.
    changesOnly: only === "changes" || null,
    readsOnly: only === "reads" || null,
    spaces: spaces ?? null,
  });
}

// ── Remote Access ──────────────────────────────────────────────────

export type RemoteAccessStatus =
  | { status: "off"; reason?: "sidecar_missing" | "scratch_data_directory" }
  | { status: "starting"; retry_reason?: "authorization_rejected" }
  | { status: "connected"; tunnel_url: string | null; relay_url: string | null }
  | { status: "error"; error: string; pending_stop?: true };

export async function toggleRemoteAccess(
  enabled: boolean,
  expectedRevision?: string,
): Promise<RemoteAccessStatus> {
  return invoke<RemoteAccessStatus>("toggle_remote_access", { enabled, expectedRevision: expectedRevision ?? null });
}

export async function reconnectRemoteAccess(expectedRevision: string): Promise<RemoteAccessStatus> {
  return invoke<RemoteAccessStatus>("reconnect_remote_access", { expectedRevision });
}

export interface RemoteAccessProfile {
  revision: string;
  space: string;
  enabled: boolean;
  disconnect_pending: boolean;
  credential_expires_at: number | null;
}

export async function getRemoteAccessProfile(): Promise<RemoteAccessProfile | null> {
  return invoke<RemoteAccessProfile | null>("get_remote_access_profile");
}

/** What Web access shares: every Space plus everything not in one, or one Space. */
export type RemoteScope = { kind: "wholeLibrary" } | { kind: "space"; name: string };

export async function configureRemoteAccess(scope: RemoteScope, expectedRevision?: string): Promise<RemoteAccessProfile> {
  return invoke<RemoteAccessProfile>("configure_remote_access", { scope, expectedRevision: expectedRevision ?? null });
}

export async function getRemoteAccessStatus(): Promise<RemoteAccessStatus> {
  return invoke<RemoteAccessStatus>("get_remote_access_status");
}

export interface RemotePairing {
  pairingId: string;
  clientId: string;
  resource: string;
  scopes: string[];
  expiresAt: number;
  /** Fields the relay added later. Absent from an older relay. */
  clientName?: string | null;
  redirectHost?: string | null;
  knownClient?: boolean;
}

/** What an allowed app may do: search and read, or also add, edit and delete. */
export type RemoteAccess = "query" | "write";

export type RemoteGrantEndReason = 'revoked' | 'reset' | 'expired' | 'replaced';

export interface RemoteGrant {
  id: string;
  clientId: string;
  space: string;
  createdAt: number;
  expiresAt: number;
  status: 'active' | 'inactive';
  cleanupPending: boolean;
  /** Fields the relay added later. Absent from an older relay. */
  clientName?: string | null;
  redirectHost?: string | null;
  knownClient?: boolean;
  lastUsedAt?: number | null;
  /** Only on an inactive grant. An unknown reason arrives as "other". */
  endReason?: RemoteGrantEndReason | 'other' | null;
  /** A relay that predates the choice sends nothing, which means "query". */
  access?: RemoteAccess;
  /** Came through the Muse directory, so it never reaches personal rules or skills. */
  directory?: boolean;
}

export interface RemoteGrantPage { items: RemoteGrant[]; cursor: string | null }
export interface RemoteGrantRevocation { revoked: boolean; cleanupPending: boolean }

export async function inspectRemotePairing(expectedRevision: string, pairingId: string): Promise<RemotePairing> {
  return invoke("inspect_remote_pairing", { expectedRevision, pairingId });
}
/** Finds a pending request from the short code the browser page shows. */
export async function lookupRemotePairing(expectedRevision: string, code: string): Promise<RemotePairing> {
  return invoke("lookup_remote_pairing", { expectedRevision, code });
}
/** Tells the browser the person declined, so it stops waiting. */
export async function denyRemotePairing(expectedRevision: string, pairingId: string): Promise<void> {
  return invoke("deny_remote_pairing", { expectedRevision, pairingId });
}
/** `access` is the person's choice in the dialog; search only unless they chose write. */
export async function approveRemotePairing(expectedRevision: string, inspected: RemotePairing, access: RemoteAccess = "query"): Promise<void> {
  return invoke("approve_remote_pairing", { expectedRevision, inspected, access });
}
export async function listRemoteGrants(expectedRevision: string, cursor: string | null = null): Promise<RemoteGrantPage> {
  return invoke("list_remote_grants", { expectedRevision, cursor });
}
export async function revokeRemoteGrant(expectedRevision: string, grantId: string): Promise<RemoteGrantRevocation> {
  return invoke("revoke_remote_grant", { expectedRevision, grantId });
}
/** Takes the pairing code from the last `wenlan://pair` link, if one is waiting. */
export async function takeRemotePairingLink(): Promise<string | null> {
  return invoke("take_remote_pairing_link");
}

/** What a wenlan://page/{id} or wenlan://memory/{id} link asked to open. */
export type OpenLinkTarget =
  | { kind: "page"; pageId: string }
  | { kind: "memory"; memoryId: string }
  | { kind: "thing"; thingId: string };

/**
 * The page or memory link that opened the app or arrived since, handed out
 * once. AI tools print these links next to an in-chat reminder or a page.
 */
export async function takeOpenLink(): Promise<OpenLinkTarget | null> {
  return invoke("take_open_link");
}

/**
 * Native check that the protected local backend answers and that the relay
 * reports this app's own connection as live.
 */
export interface RemoteConnectionTest {
  ok: boolean;
  latency_ms: number | null;
  error: string | null;
}

/** Does not prove a ChatGPT/Claude OAuth conversation or a tool call. */
export async function testRemoteMcpConnection(): Promise<RemoteConnectionTest> {
  return invoke<RemoteConnectionTest>("test_remote_mcp_connection");
}

/** Gives this computer a fresh 90-day key. Apps connected before must connect again. */
export async function renewRemoteAccess(expectedRevision: string): Promise<RemoteAccessStatus> {
  return invoke<RemoteAccessStatus>("renew_remote_access", { expectedRevision });
}

/** Why Web access stopped on its own. The wire carries a kind, never copy. */
export interface RemoteAccessNotice {
  kind: "stopped" | "expired";
}

/** Takes the pending notice, if any. A notice is returned once. */
export async function takeRemoteAccessNotice(): Promise<RemoteAccessNotice | null> {
  return invoke<RemoteAccessNotice | null>("take_remote_access_notice");
}

// ── Nurturing Garden ────────────────────────────────────────────────

export async function getNurtureCards(limit?: number, domain?: string): Promise<MemoryItem[]> {
  const memories = await invoke<MemoryItem[]>("get_nurture_cards_cmd", {
    limit: limit ?? 3,
    domain: domain ?? null,
  });
  return withDomainArray(memories);
}

export async function setStability(sourceId: string, stability: "new" | "learned" | "confirmed"): Promise<void> {
  return invoke("set_stability_cmd", { sourceId, stability });
}

export async function correctMemory(sourceId: string, correctionPrompt: string): Promise<string> {
  return invoke("correct_memory_cmd", { sourceId, correctionPrompt });
}

// ── Decision Log ───────────────────────────────────────────────────

export async function listDecisions(
  domain?: string,
  limit?: number,
): Promise<MemoryItem[]> {
  const memories = await invoke<MemoryItem[]>("list_decisions_cmd", {
    domain: domain ?? null,
    limit: limit ?? null,
  });
  return withDomainArray(memories);
}

export async function listDecisionDomains(): Promise<string[]> {
  return invoke("list_decision_domains_cmd", {});
}

// ── Lifecycle / Run-at-login ───────────────────────────────────────

export async function isRunAtLoginEnabled(): Promise<boolean> {
  return invoke("is_run_at_login_enabled");
}

export async function setRunAtLogin(enabled: boolean): Promise<void> {
  return invoke("set_run_at_login", { enabled });
}

// ── Product telemetry consent ─────────────────────────────────────────

/** Daemon-owned, opt-in product telemetry status. */
export interface TelemetryStatus {
  enabled: boolean;
  available: boolean;
  pending_operations: number;
}

export async function getTelemetryStatus(): Promise<TelemetryStatus> {
  return invoke<TelemetryStatus>("get_telemetry_status");
}

export async function setTelemetryEnabled(enabled: boolean): Promise<TelemetryStatus> {
  return invoke<TelemetryStatus>("set_telemetry_enabled", { enabled });
}

export type OpenIn = "auto" | "app" | "web";

/** Where the menu bar panel opens; null means Automatic on older configs. */
export async function getOpenIn(): Promise<OpenIn | null> {
  return invoke<OpenIn | null>("get_open_in");
}

export async function setOpenIn(openIn: OpenIn): Promise<void> {
  return invoke("set_open_in", { openIn });
}

export async function quitWenlanFull(): Promise<void> {
  return invoke("quit_wenlan_full");
}

export async function acknowledgeGuardedQuitRequest(
  requestId: number,
  deliveryId: number,
): Promise<boolean> {
  return invoke("acknowledge_guarded_quit_request", { requestId, deliveryId });
}

export async function cancelGuardedQuitRequest(
  requestId: number,
  deliveryId: number,
): Promise<boolean> {
  return invoke("cancel_guarded_quit_request", { requestId, deliveryId });
}

// ── Page map ─────────────────────────────────────────────────────────
// Wire shapes hand-mirrored from `crates/wenlan-types/src/page_map.rs`, which
// is the daemon's own contract and now lives in this workspace. The Rust bridge
// speaks `serde_json::Value` so it can hand the frontend whatever the daemon
// sent (see the note in app/src/api.rs), which makes these interfaces the only
// typing the UI gets — keep them in step with that file field for field.

// "outline" never reaches the daemon: it marks an item the app drew from the
// page body (see lib/pageMap/pageLines.ts).
export type PageMapRefKind = "memory" | "entity" | "page" | "section" | "idea" | "outline";
export type PageMapStatus = "suggested" | "active" | "dismissed";

export interface PageMapNode {
  id: string;
  parent_id: string | null; // null only for the root
  rank: number;
  ref_kind: PageMapRefKind;
  ref_id: string;
  label: string | null; // null = render from the backing object
  status: PageMapStatus;
  pinned: boolean;
  placed: boolean;
  collapsed: boolean;
  x: number | null;
  y: number | null;
  width: number | null;
  height: number | null;
  ref_state: "live" | "dangling";
}

export interface PageMapEdge {
  id: string;
  from_node: string;
  to_node: string;
  kind: "link" | "suggested";
  label: string | null;
  status: PageMapStatus;
}

export interface PageMapViewport {
  x: number;
  y: number;
  zoom: number;
}

export interface PageMap {
  page_id: string;
  revision: number;
  map_schema: number;
  /** Missing on runtimes before independent idea nodes were introduced. */
  independent_ideas?: boolean;
  viewport?: PageMapViewport | null; // omitted by the daemon when unset
  nodes: PageMapNode[];
  edges: PageMapEdge[];
  /** The page's own headings and items, read live. Older daemons omit it. */
  outline?: PageOutlineNode[];
  /** The page version `outline` was read from; an edit on the map lands on it. */
  page_version?: number;
}

/** One line of the page drawn on its map: a heading, or an item under one. */
export interface PageOutlineNode {
  id: string;
  parent_id: string | null; // null = directly under the page
  kind: "heading" | "item";
  label: string;
  text: string;
  anchor?: string;
  /** Zero-based line of the page body behind this node, when one line is. */
  line?: number;
  /** `[[links]]` written in this node, resolved by the daemon. */
  links?: PageOutlineLink[];
}

/** A `[[link]]` of the page body, as the daemon resolved it. */
export interface PageOutlineLink {
  /** The link as written (no alias, no heading): the key the daemon resolved. */
  target: string;
  /** The title to show. */
  title: string;
  /** The page it reaches; absent when it reaches no page the reader can see. */
  page_id?: string;
  /** The target's Space name, only when it is not this page's Space. */
  space?: string;
  /** The item's whole text is this one link. */
  whole_line?: boolean;
}

export interface PageMapNodeMutation {
  revision: number;
  node: PageMapNode;
}

export interface PageMapLayoutPosition {
  node_id: string;
  x: number;
  y: number;
  width: number;
  height: number;
  collapsed: boolean;
}

export interface PageMapApiError {
  status: number;
  message: string;
}

/** Decodes the `{"status":N,"error":"..."}` payload page-map commands reject
 *  with. Returns null for transport/parse failures, which callers treat as a
 *  generic error. */
export function asPageMapApiError(e: unknown): PageMapApiError | null {
  if (typeof e !== "string") return null;
  try {
    const parsed = JSON.parse(e);
    if (parsed && typeof parsed.status === "number") {
      return { status: parsed.status, message: String(parsed.error ?? "") };
    }
  } catch {
    // not JSON — transport/parse failure, treat as a generic error
  }
  return null;
}

export async function getPageMap(pageId: string): Promise<PageMap> {
  return invoke("get_page_map", { pageId });
}

export async function improvePageMap(pageId: string): Promise<PageMap> {
  return invoke("improve_page_map", { pageId });
}

export async function createPageMapNode(
  pageId: string,
  body: {
    base_revision: number;
    parent_id?: string | null;
    ref_kind: PageMapRefKind;
    ref_id: string;
    label?: string | null;
  },
): Promise<PageMapNodeMutation> {
  return invoke("create_page_map_node", { pageId, body });
}

export async function patchPageMapNode(
  pageId: string,
  nodeId: string,
  body: {
    base_revision: number;
    label?: string | null;
    pinned?: boolean;
    status?: PageMapStatus;
    rank?: number;
    parent_id?: string;
  },
): Promise<PageMapNodeMutation> {
  return invoke("patch_page_map_node", { pageId, nodeId, body });
}

export async function deletePageMapNode(
  pageId: string,
  nodeId: string,
  body: { base_revision: number },
): Promise<PageMapNodeMutation> {
  return invoke("delete_page_map_node", { pageId, nodeId, body });
}

export async function putPageMapLayout(
  pageId: string,
  body: {
    base_revision: number;
    viewport?: PageMapViewport | null;
    positions: PageMapLayoutPosition[];
  },
): Promise<PageMap> {
  return invoke("put_page_map_layout", { pageId, body });
}

// ── Communities (M6 cartography) ────────────────────────────────────────
// Wire shapes hand-mirrored from `crates/wenlan-types/src/communities.rs`
// (`community-read-v1`): the community read routes are merged to the daemon
// but the pinned wenlan-types release predates the crate module — same
// situation as the page-map types above.

export const COMMUNITY_READ_SCHEMA_VERSION = "community-read-v1";

export interface CommunitySummary {
  community_id: string;
  space: string;
  display_name: string | null;
  member_count: number;
  published_generation: number;
  algo_version: string;
  projection_version: string;
}

/** The daemon's resolved read scope, mirrored from app/src/api.rs
 *  `CommunityScope`: `{kind:"space", name}` for a registered Space, or
 *  `{kind:"global"|"uncategorized"}` with no name at all. */
export interface CommunityScope {
  kind: string;
  name?: string | null;
}

export interface CommunityListResponse {
  schema_version: string;
  scope?: CommunityScope | null;
  communities: CommunitySummary[];
  next_cursor: string | null;
}

export interface CommunityMember {
  space: string;
  node_id: string;
  node_kind: string;
  community_id: string;
  published_generation: number;
  attachment: string;
}

export interface CommunityMemberCursor {
  space: string;
  node_id: string;
}

export interface CommunityMembersResponse {
  schema_version: string;
  scope?: CommunityScope | null;
  members: CommunityMember[];
  next_cursor: CommunityMemberCursor | null;
}

export interface CommunityApiError {
  status: number;
  message: string;
}

/** Decodes the `{"status":N,"error":"..."}` payload community commands
 *  reject with (same envelope as `asPageMapApiError`). Returns null for
 *  transport/parse failures, which callers treat as a generic error. */
export function asCommunityApiError(e: unknown): CommunityApiError | null {
  if (typeof e !== "string") return null;
  try {
    const parsed = JSON.parse(e);
    if (parsed && typeof parsed.status === "number") {
      return { status: parsed.status, message: String(parsed.error ?? "") };
    }
  } catch {
    // not JSON — transport/parse failure, treat as a generic error
  }
  return null;
}

export async function listCommunities(
  space: string,
  cursor?: string | null,
  limit?: number,
): Promise<CommunityListResponse> {
  return invoke("list_communities", { space, cursor: cursor ?? null, limit: limit ?? null });
}

export async function listCommunityMembers(
  space: string,
  cursor?: CommunityMemberCursor | null,
  limit?: number,
): Promise<CommunityMembersResponse> {
  return invoke("list_community_members", { space, cursor: cursor ?? null, limit: limit ?? null });
}

// ── Custom themes ──────────────────────────────────────────────────
// The daemon owns theme files and every check (`wenlan_core::theme`); these
// mirror `wenlan_types::theme`.

export type ThemeBase = "dark" | "light";
export type ThemeBackgroundPlacement = "sidebar" | "window";
export type ThemeStickerCorner = "bottom-right" | "bottom-left" | "top-right";

export interface ThemeProblem {
  field: string;
  message: string;
}

export interface ThemeFile {
  schema: number;
  name: string;
  base: ThemeBase;
  author?: string;
  colors: Record<string, string>;
  fonts: { heading?: string; body?: string; mono?: string };
  radius?: number;
  images: {
    background?: { file: string; placement: ThemeBackgroundPlacement; opacity: number };
    sticker?: { file: string; corner: ThemeStickerCorner; size: number };
  };
  advanced: Record<string, string>;
}

export interface ThemeSummary {
  id: string;
  name?: string;
  base?: ThemeBase;
  author?: string;
  problems: ThemeProblem[];
  /** Resolved `background`, `sidebar`, `text` and `accent` for the card thumbnail. */
  swatch?: Record<string, string>;
}

export interface ThemeList {
  themes_dir: string;
  active?: string;
  themes: ThemeSummary[];
  allowed_fonts: string[];
}

export interface ActiveTheme {
  id?: string;
  name?: string;
  base?: ThemeBase;
  revision: string;
  tokens: Record<string, string>;
  background?: { path: string; placement: ThemeBackgroundPlacement; opacity: number };
  sticker?: { path: string; corner: ThemeStickerCorner; size: number };
  problems: ThemeProblem[];
}

export interface ThemeDetail {
  id: string;
  theme: ThemeFile;
  problems: ThemeProblem[];
}

export interface ThemeCheck {
  id: string;
  ok: boolean;
  problems: ThemeProblem[];
  tokens?: Record<string, string>;
}

/** A save the daemon refused comes back as its problems, not as an error. */
export type ThemeWriteOutcome<T> =
  | { status: "ok"; value: T }
  | { status: "refused"; problems: ThemeProblem[] };

export async function listThemes(): Promise<ThemeList> {
  return invoke<ThemeList>("list_themes");
}

export async function getActiveTheme(): Promise<ActiveTheme> {
  return invoke<ActiveTheme>("get_active_theme");
}

export async function getThemeDetail(id: string): Promise<ThemeDetail> {
  return invoke<ThemeDetail>("get_theme", { id });
}

export async function createTheme(name: string, base: ThemeBase): Promise<ThemeWriteOutcome<ThemeDetail>> {
  return invoke<ThemeWriteOutcome<ThemeDetail>>("create_theme", { name, base });
}

export async function saveTheme(id: string, theme: ThemeFile): Promise<ThemeWriteOutcome<ThemeDetail>> {
  return invoke<ThemeWriteOutcome<ThemeDetail>>("save_theme", { id, theme });
}

export async function checkThemeDraft(id: string, theme: ThemeFile): Promise<ThemeCheck> {
  return invoke<ThemeCheck>("check_theme_draft", { id, theme });
}

/** Choose a custom theme, or `null` for the built-in look. */
export async function setActiveTheme(id: string | null): Promise<ThemeWriteOutcome<ActiveTheme>> {
  return invoke<ThemeWriteOutcome<ActiveTheme>>("set_active_theme", { id });
}

/** The active theme's checked background or sticker, as a `data:` URL. */
export async function getActiveThemeImage(kind: "background" | "sticker"): Promise<string | null> {
  return invoke<string | null>("active_theme_image", { kind });
}

/** Copy a picked image into the theme's folder; returns the file name to save. */
export async function importThemeImage(
  id: string,
  kind: "background" | "sticker",
  source: string,
): Promise<string> {
  return invoke<string>("import_theme_image", { id, kind, source });
}

/** One image in a theme's folder, as a `data:` URL, for the editor. */
export async function getThemeImage(id: string, file: string, kind: "background" | "sticker"): Promise<string> {
  return invoke<string>("theme_image", { id, file, kind });
}

export async function openThemesFolder(): Promise<void> {
  return invoke("open_themes_folder");
}
// Original Zotero attachments are read through the daemon's scoped cache.
export interface ZoteroPdfAnnotation {
  key: string;
  attachment_key: string;
  page_index: number;
  rects: [number, number, number, number][];
  text: string;
  comment: string;
  color: string;
}

export interface ZoteroDocument {
  historical?: boolean;
  annotations?: ZoteroPdfAnnotation[];
  source_url?: string;
  registered_source_id?: string;
  source_id: string;
  title: string;
  attachments: { key: string; title: string; available: boolean; pdf_digest?: string }[];
  bibtex: string;
  warnings: string[];
}

export function getZoteroDocument(sourceId: string, space?: string, attachmentKey?: string, expectedDigest?: string, allowRetained?: boolean): Promise<ZoteroDocument> {
  return invoke("get_zotero_document", { sourceId, space, attachmentKey, expectedDigest, allowRetained });
}

export async function readZoteroPdf(sourceId: string, attachmentKey: string, space?: string, expectedDigest?: string, allowRetained?: boolean): Promise<Uint8Array> {
  const bytes = await invoke<ArrayBuffer | number[]>("read_zotero_pdf", { sourceId, attachmentKey, space, expectedDigest, allowRetained });
  return new Uint8Array(bytes);
}

export type ResearchDisputeKind = "opposing_claims" | "incomparable_conditions" | "different_definitions" | "insufficient_evidence";
export type ResearchDisputeDecision = "confirm_difference" | "not_comparable" | "correct_interpretation" | "defer" | "close";
export interface ResearchDisputeEvidence { source: string; source_id: string; source_digest: string; quote: string; pdf_target?: PdfCitationTarget | null }
export interface ResearchDispute { space_id: string; kind: ResearchDisputeKind; conditions: string; reason: string; evidence: ResearchDisputeEvidence[] }
export interface ResearchDisputeSourceState { source: string; source_id: string; expected_digest: string; current_digest: string | null; expected_pdf_digest: string | null; current_pdf_digest: string | null; state: "unchanged" | "changed" | "unavailable" }
export interface ResearchDisputeDecisionEvent { decision: ResearchDisputeDecision; reason: string; actor: string; decided_at: number; source_states: ResearchDisputeSourceState[] }
export interface ResearchDisputeView { space: string; id: string; status: string; dispute: ResearchDispute; payload_digest: string; source_states: ResearchDisputeSourceState[]; decisions: ResearchDisputeDecisionEvent[] }
export async function getResearchDispute(space: string,id: string): Promise<ResearchDisputeView> { return invoke("get_research_dispute",{space,id}); }
export async function decideResearchDispute(space: string,id: string,expectedPayloadDigest: string,decision: ResearchDisputeDecision,reason: string): Promise<ResearchDisputeView> { return invoke("decide_research_dispute",{space,id,expectedPayloadDigest,decision,reason}); }

// ── Skills from skills.sh ───────────────────────────────────────────────
// Search, safety checks and installs of other people's skills
// (`app/src/skill_registry_commands.rs`). Failing skills never come back.

export type SkillVerdict = "pass" | "warn" | "fail";
export type SkillScope = { kind: "all" } | { kind: "space"; name: string };

export interface SkillSearchRow {
  source: string;
  skillId: string;
  name: string;
  installs: number;
  verdict: SkillVerdict;
}

export interface SkillSearchResponse {
  via: "skills.sh" | "wenlan.app";
  rows: SkillSearchRow[];
}

export interface SkillAuditLine {
  provider: string;
  status: string;
  summary: string;
}

export interface SkillPreview {
  source: string;
  skillId: string;
  commit: string;
  repoPath: string;
  name: string | null;
  description: string | null;
  /** `cut`: the file is longer than `text`, so not all of it is shown.
   *  `marked`: how many characters of the file would not show on a screen;
   *  each is written out in `text` as `<U+XXXX>`. */
  files: { path: string; text: string | null; cut?: boolean; marked?: number }[];
  runnable: string[];
  safety: { verdict: SkillVerdict; audits: SkillAuditLine[] };
  sourceUrl: string;
  skillsShUrl: string;
  installedAs: string | null;
  /** Why Wenlan will refuse to install this skill: it holds text that
   *  cannot be shown as it is. Absent only from an older daemon's answer;
   *  the daemon and the desktop app both refuse such an install themselves. */
  cannotInstall?: string | null;
}

export interface InstalledSkill {
  name: string;
  source: string;
  skillId: string;
  repoPath: string;
  commit: string;
  hash: string;
  verdict: SkillVerdict;
  scope: SkillScope;
  description: string | null;
  installedAt: number;
  updatedAt: number;
  additions: string;
}

export interface SkillInstallResult {
  skill: Omit<InstalledSkill, "additions">;
  tools: string[];
  skipped: string[];
}

export interface SkillUpdateOutcome {
  name: string;
  outcome: "updated" | "needs_look" | "unchanged";
}

export async function searchSkillRegistry(query: string): Promise<SkillSearchResponse> {
  return invoke("skills_search", { query });
}

export async function previewSkill(source: string, skillId: string): Promise<SkillPreview> {
  return invoke("skills_preview", { source, skillId });
}

export async function installSkill(preview: Pick<SkillPreview, "source" | "skillId" | "commit" | "repoPath">, scope: SkillScope): Promise<SkillInstallResult> {
  return invoke("skills_install", { source: preview.source, skillId: preview.skillId, commit: preview.commit, repoPath: preview.repoPath, scope });
}

export async function listInstalledSkills(): Promise<InstalledSkill[]> {
  return invoke("skills_installed");
}

export async function setSkillAdditions(name: string, text: string): Promise<SkillInstallResult> {
  return invoke("skills_set_additions", { name, text });
}

export async function setSkillScope(name: string, scope: SkillScope): Promise<SkillInstallResult> {
  return invoke("skills_set_scope", { name, scope });
}

/** What removing a skill did (UX-SKILL-42). */
export interface SkillRemoveResult {
  removed: string;
  /** Names the Undo; a skill Wenlan keeps no copy of has none. */
  undoId?: string;
  /** The tools whose changed copy stayed, by display name. */
  kept?: string[];
  /** Exact source folders set aside for Undo. */
  folders?: string[];
}

export interface SkillRemovePreview {
  /** Every exact source folder the matching removal will take. */
  folders: string[];
  /** At least one folder is the shared `.agents/skills` source. */
  shared: boolean;
}

/** Read the exact folders before asking someone to remove a skill. */
export async function previewSkillRemoval(name: string, tool?: string): Promise<SkillRemovePreview> {
  return invoke("skills_remove_preview", tool ? { name, tool } : { name });
}

/** Remove only the exact folders shown by `previewSkillRemoval`. */
export async function removeSkill(name: string, tool: string | undefined, shared: boolean, expectedFolders?: string[]): Promise<SkillRemoveResult> {
  return invoke("skills_remove", { name, ...(tool ? { tool } : {}), shared, ...(expectedFolders !== undefined ? { expectedFolders } : {}) });
}

export async function refreshInstalledSkills(): Promise<SkillUpdateOutcome[]> {
  return invoke("skills_refresh");
}

/** `source` of a skill taken in from an AI tool folder on this computer. */
export const LOCAL_SKILL_SOURCE = "local";

export interface LocalSkill {
  name: string;
  path: string;
  description: string | null;
  /** The AI tool whose folder holds it, by its rules target id, when known. */
  tool?: string | null;
  /** It has more files or bytes than Wenlan takes in, so it stays in its tool. */
  tooLarge?: boolean;
}

export interface LocalSkillImport {
  imported: string[];
  /** [name, reason] for each skill that could not be taken in. */
  failed: [string, string][];
  /** For each skill taken in, the tools whose folder holds it now. */
  nowIn?: Record<string, string[]>;
}

/** Skills already in this computer's AI tool folders that Wenlan does not hold yet. */
export async function scanLocalSkills(): Promise<LocalSkill[]> {
  return invoke("skills_scan_local");
}

/** Copy these skills into Wenlan; the originals are left as they are. */
export async function importLocalSkills(names: string[]): Promise<LocalSkillImport> {
  return invoke("skills_import_local", { names });
}

/** Copy a held skill to the other managed tools and report only verified deliveries. */
export interface SkillShareResult { name: string; tools: string[]; onlyTool?: string }
export interface SkillAutoShareReceipt extends SkillShareResult {
  onlyToolId: string;
  onlyTool: string;
  complete: boolean;
  reason?: string;
}
export const shareSkillAcrossTools = (name: string) => invoke<SkillShareResult>("rules_setup_share_skill", { name });

/** Undo a held-skill share and remember the source tool as Keep-only. */
export interface SkillShareUndoResult { name: string; keptOnlyToolId: string; keptOnlyTool: string }
export const undoSkillShare = (name: string) => invoke<SkillShareUndoResult>("rules_setup_undo_share_skill", { name });
export const dismissSkillShare = (name: string) => invoke<void>("rules_setup_dismiss_share_skill", { name });
