// SPDX-License-Identifier: AGPL-3.0-only
// Live browser backend: maps Tauri invoke() commands to the daemon's HTTP API.
// Dev preview uses /daemon through Vite; the shipped web build is same-origin.

import { daemonMeetsFloor } from "../lib/daemonVersion";
import type { RenamePageResponse, RestorePageResponse } from "../lib/tauri";
import { archiveFixturePage, restoreFixturePage } from "../../e2e/tauriMock/pageRestore";
import { readableBriefSummary, readableBriefText } from "../components/memory/space-detail/briefText";
import { isWebBuild } from "./runtime";
import { MEMBER_THEME_COMMANDS } from "./memberThemes";
import { isTeamMemberMode, readTeamKey, resetTeamMe, teamCallAllowed, TeamCallUnavailable, teamCredential, TEAM_GATE_PREFIX } from "./team";
import { isTrayHost, TRAY_HOST_HANDLERS } from "./trayHost";

declare const __WENLAN_SOURCE_PREVIEW__: boolean;
const sourcePreviewEnabled = () => isWebBuild()
  || (typeof __WENLAN_SOURCE_PREVIEW__ !== "undefined" && __WENLAN_SOURCE_PREVIEW__);
const requireSourcePreview = () => {
  if (!sourcePreviewEnabled()) throw new Error("Live page writes require an explicitly isolated daemon");
};
type Args = Record<string, unknown> | undefined;
const PAGE_EDIT_DAEMON_FLOOR = "0.14.1";
// app/src/search.rs `OKF_EXPORT_DAEMON_FLOOR` and its typed rejection.
const OKF_EXPORT_DAEMON_FLOOR = "0.18.9";
const OKF_EXPORT_ERROR_DAEMON_TOO_OLD = "okf-export:daemon-too-old";

// The client fixtures below carry `Reading`s, not booleans (app/ui/lib/tauri.ts).
// Spelling them out inline five times per row buries the fixture, so they get
// names — the point of the type is that a reader must SEE which of the three
// a field holds, and `YES`/`NO` keep that visible.
const YES = { kind: "yes" } as const;
const NO = { kind: "no" } as const;

class HttpError extends Error {
  status: number;
  body: string;
  constructor(status: number, msg: string, body: string) {
    super(msg);
    this.status = status;
    this.body = body;
  }
}

// The person key (`wenlan_types::person_key`). The daemon believes the
// person marker below only next to it, or next to a browser session token it
// handed out. The page `wenlan open` opened carries such a token once in a
// meta tag, never the key itself; it is kept for this tab only, taken out of
// the page and the address, and ends when Wenlan stops. That same answer
// gives the browser an HttpOnly cookie that keeps it connected, so later
// pages at the same address count as the person too, until the key changes.
// A tab opened some other way has neither: the person's own actions are
// refused there, and `askPersonHere` lets the page say to open it from
// Wenlan instead (there are no accounts here).
export const PERSON_SESSION_META = "wenlan-person-session";
export const PERSON_KEY_HEADER = "x-wenlan-person-key";
const PERSON_KEY_STORE = "wenlan-person-key";

export function takePersonKeyFromPage(): void {
  if (typeof document === "undefined") return;
  const meta = document.querySelector<HTMLMetaElement>(`meta[name="${PERSON_SESSION_META}"]`);
  const key = meta?.content ?? "";
  meta?.remove();
  if (/^[0-9a-f]{64}$/.test(key)) {
    try {
      sessionStorage.setItem(PERSON_KEY_STORE, key);
    } catch {
      // No storage: this page simply cannot act as the person.
    }
  }
  const url = new URL(window.location.href);
  if (url.searchParams.has("pass")) {
    url.searchParams.delete("pass");
    window.history.replaceState(window.history.state, "", url.toString());
  }
}

export function readPersonKey(): string | null {
  try {
    return sessionStorage.getItem(PERSON_KEY_STORE);
  } catch {
    return null;
  }
}

if (isWebBuild()) takePersonKeyFromPage();

async function http(
  method: string,
  path: string,
  body?: unknown,
  extraHeaders?: Record<string, string>,
  finishAfterLeaving = false,
): Promise<any> {
  const team = isTeamMemberMode();
  const route = path.split("?")[0];
  if (!team && (
    route === "/api/pages" ||
    route.startsWith("/api/pages/") ||
    route.startsWith("/api/distill/") ||
    (route.startsWith("/api/memory/") && ["/update-page", "/pin", "/unpin"].some(tail => route.endsWith(tail))) ||
    (route.startsWith("/api/spaces/") && (route.includes("/move-to/") ||
      ["/wiki/suggest", "/wiki/publish", "/wiki/docs"].some(tail => route.endsWith(tail)) ||
      (method === "DELETE" && !route.endsWith("/wiki/repo")))) ||
    (route === "/api/knowledge/folders" && method === "GET") ||
    // A waiting page change is kept as a memory.
    (method === "GET" && (route.startsWith("/api/memory/") || route.startsWith("/api/chunks/"))) ||
    ["/api/memory/graph", "/api/activities", "/api/brief", "/api/distill", "/api/steep/new", "/api/changes/untold", "/api/retrievals/recent", "/api/source-annotations", "/api/shared", "/api/shared/folder", "/api/indexed-files", "/api/refinery/queue", "/api/trust/scan",
      "/api/knowledge/folders/rename", "/api/knowledge/folders/delete"].includes(route) ||
    (route === "/api/attachments/resolve" && path.includes("page_id="))
  )) extraHeaders = { ...extraHeaders, ...AS_PERSON };
  const personKey = !team && extraHeaders?.["x-wenlan-caller"] === "person" ? readPersonKey() : null;
  if (team && !teamCallAllowed(method, path)) throw new TeamCallUnavailable(`${method} ${path.split("?")[0]}`);
  // A member signed in with a browser session sends the cookie; with no key
  // in this browser the cookie is all there is.
  const key = team && teamCredential() !== "browser" ? readTeamKey() : null;
  const base = team ? TEAM_GATE_PREFIX : isWebBuild() ? "" : "/daemon";
  const noStore = team || path === "/api/team/joined/library" || path.startsWith("/api/team/joined/");
  const text = body !== undefined ? JSON.stringify(body) : undefined;
  const bytes = finishAfterLeaving && text !== undefined ? new TextEncoder().encode(text).length : 0;
  const keptAlive = bytes > 0 && keptAliveBytes + bytes <= KEPT_ALIVE_BYTES;
  if (keptAlive) keptAliveBytes += bytes;
  const res = await fetch(`${base}${path}`, {
    method,
    headers: {
      ...(body !== undefined ? { "content-type": "application/json" } : undefined),
      // The gate builds a new call from the member its key names; headers
      // meant for the local daemon would only be dropped there.
      ...(team ? (key ? { Authorization: `Bearer ${key}` } : undefined) : extraHeaders),
      ...(personKey ? { [PERSON_KEY_HEADER]: personKey } : undefined),
    },
    ...(team ? { credentials: key ? ("omit" as const) : ("same-origin" as const) } : undefined),
    ...(noStore ? { cache: "no-store" as const } : undefined),
    ...(keptAlive ? { keepalive: true } : undefined),
    body: text,
  }).finally(() => { if (keptAlive) keptAliveBytes -= bytes; });
  const answer = await res.text();
  // A session that ended: who this browser is has to be asked again.
  if (team && res.status === 401) resetTeamMe();
  if (!res.ok) {
    throw new HttpError(
      res.status,
      answer || `${method} ${path} → ${res.status}`,
      answer,
    );
  }
  const parsed = answer ? JSON.parse(answer) : null;
  return team ? withSpacePaths(parsed) : parsed;
}

/**
 * The daemon gives members a `space_path` built from the Space, folder,
 * and page ID. Put it where the file tree reads a page's place.
 */
function withSpacePaths(value: any): any {
  if (Array.isArray(value)) return value.map(withSpacePaths);
  if (!value || typeof value !== "object") return value;
  const out: Record<string, unknown> = {};
  for (const [key, item] of Object.entries(value)) {
    if (key === "space_path") continue;
    out[key] = withSpacePaths(item);
  }
  if ("space_path" in value) out.storage_path = value.space_path ?? null;
  return out;
}
/** A browser finishes at most 64 KB for a tab that is gone, over all requests
 *  still on their way, and refuses more outright. */
const KEPT_ALIVE_BYTES = 60_000;
let keptAliveBytes = 0;
/** What someone typed: it still arrives when the tab closes right after. */
const saveTyped = (method: "POST" | "PUT", p: string, b: unknown, headers?: Record<string, string>) =>
  http(method, p, b, headers, true);
const get = (p: string, headers?: Record<string, string>) => http("GET", p, undefined, headers);
const post = (p: string, b: unknown = {}, headers?: Record<string, string>) => http("POST", p, b, headers);
const put = (p: string, b: unknown = {}, headers?: Record<string, string>) => http("PUT", p, b, headers);
const del = (p: string, headers?: Record<string, string>) => http("DELETE", p, undefined, headers);
// The marker app/src/api.rs sends on the person's own gestures: deleting and
// archiving, accepting a revision card, answering a sentence or map proposal,
// and correcting a thing (`wenlan_types::requests::CALLER_HEADER`). Without it
// the daemon treats the caller as an AI tool: it archives instead of deleting,
// refuses to remove a page the person wrote, and refuses those answers. It
// counts only with the person key, which `http` adds when this page has it.
const AS_PERSON = { "x-wenlan-caller": "person" };
const patch = (p: string, b: unknown = {}, headers?: Record<string, string>) =>
  http("PATCH", p, b, headers);

/**
 * Whether this tab counts as the person (`GET /api/person/here`), asked the
 * way the person's own actions are, so the session token goes along. Only
 * the owner's web build asks; any failure is "don't know" (`null`).
 */
export async function askPersonHere(): Promise<boolean | null> {
  try {
    const answer = await get("/api/person/here", AS_PERSON);
    return typeof answer?.person === "boolean" ? answer.person : null;
  } catch {
    return null;
  }
}

// M5 truth axes: the same two-header marker app/src/api.rs attaches on its
// `*_explicit_browse` client methods. Only ever pass this to a route the
// daemon manifest marks Collection or NamedPage (`GET /api/pages`,
// `POST /api/pages/search`, `GET /api/pages/{id}`) — the daemon records
// every marked call, so a preview handler must not send it on an automatic
// read masquerading as a browse.
const EXPLICIT_BROWSE_HEADERS = {
  "x-wenlan-truth-contract": "1",
  "x-wenlan-reader-intent": "explicit",
};

const enc = encodeURIComponent;

function teamError(operation: string, error: unknown): Error {
  console.warn(`[team] ${operation} failed:`, error);
  if (error instanceof HttpError && error.status === 403) return new Error("team_not_allowed");
  if (operation === "create space" && error instanceof HttpError && error.status === 409) return new Error("team_space_taken");
  if (error instanceof HttpError && (error.status === 404 || error.status === 409)) return new Error("team_page_changed");
  return new Error("team_unavailable");
}

function teamRequest<T>(operation: string, request: Promise<T>): Promise<T> {
  return request.catch((error: unknown) => { throw teamError(operation, error); });
}

// app/src/themes.rs folds a 422 refusal into `{ status: "refused", problems }`.
async function themeWrite(call: () => Promise<any>): Promise<any> {
  try {
    return { status: "ok", value: await call() };
  } catch (error) {
    if (error instanceof HttpError && error.status === 422) {
      try {
        return { status: "refused", problems: JSON.parse(error.body).problems ?? [] };
      } catch {
        // fall through
      }
    }
    throw error;
  }
}

/** Where the daemon serves a picture or video a page shows. */
export function pageFileUrl(name: string, pageId?: string): string {
  return `/api/attachments/file${qs({ name, page_id: pageId })}`;
}

// Media elements cannot send the person key. Keep streaming ordinary files
// by URL and read a stopped page's media with the key in a header only.
async function pageMediaUrl(path: string): Promise<string | null> {
  if (isTeamMemberMode()) return path;
  // A tab opened by its address has no key, only the cookie, which counts
  // with the person mark and so cannot ride on a media element either.
  const key = readPersonKey();
  const probe = await fetch(path, { method: "HEAD", cache: "no-store" });
  if (probe.ok) return path;
  if (probe.status !== 403 && probe.status !== 404) return null;
  const response = await fetch(path, {
    headers: key ? { ...AS_PERSON, [PERSON_KEY_HEADER]: key } : AS_PERSON,
    cache: "no-store",
    redirect: "error",
  });
  if (!response.ok) return null;
  const url = URL.createObjectURL(await response.blob());
  window.addEventListener("pagehide", () => URL.revokeObjectURL(url), { once: true });
  return url;
}

/** `MAX_IMPORT_ZIP_SIZE` in the daemon's import_routes.rs. */
const MAX_CHAT_EXPORT_BYTES = 512 * 1024 * 1024;

/** Send one file's bytes as they are, however big. */
async function sendFile(path: string, file: Blob): Promise<any> {
  if (isTeamMemberMode()) throw new TeamCallUnavailable(`POST ${path.split("?")[0]}`);
  const res = await fetch(path, {
    method: "POST",
    headers: { "content-type": "application/octet-stream" },
    body: file,
  });
  const text = await res.text();
  if (!res.ok) throw new HttpError(res.status, text || `HTTP ${res.status}`, text);
  return JSON.parse(text);
}

async function fileDataUrl(path: string): Promise<string | null> {
  const res = await fetch(`/@fs${path}`);
  if (!res.ok) return null;
  const blob = await res.blob();
  return new Promise((resolve) => {
    const reader = new FileReader();
    reader.onload = () => resolve(typeof reader.result === "string" ? reader.result : null);
    reader.onerror = () => resolve(null);
    reader.readAsDataURL(blob);
  });
}
const pageUpdateErrorMessage = (
  error: HttpError,
  fallback: string,
): string => {
  try {
    const body = JSON.parse(error.body) as { error?: unknown };
    return typeof body.error === "string" && body.error.trim()
      ? body.error
      : fallback;
  } catch {
    return fallback;
  }
};

// A refusal's own sentence (`{"error": "..."}`) instead of the status line,
// so the screen can say why the daemon said no.
async function daemonSentence<T>(call: () => Promise<T>): Promise<T> {
  try {
    return await call();
  } catch (error) {
    if (error instanceof HttpError) throw new Error(pageUpdateErrorMessage(error, error.message));
    throw error;
  }
}

const pageUpdateFailureKind = (
  status: number,
):
  | "not_found"
  | "auth_required"
  | "payload_too_large"
  | "validation"
  | "rate_limited"
  | "server"
  | "other" => {
  if (status === 404) return "not_found";
  if (status === 401 || status === 403) return "auth_required";
  if (status === 413) return "payload_too_large";
  if (status === 400 || status === 422) return "validation";
  if (status === 429) return "rate_limited";
  if (status >= 500) return "server";
  return "other";
};

const qs = (obj: Record<string, unknown>) => {
  const parts = Object.entries(obj)
    .filter(([, v]) => v !== undefined && v !== null)
    .map(([k, v]) => `${k}=${enc(String(v))}`);
  return parts.length ? `?${parts.join("&")}` : "";
};

// --- on-device model download simulation ---
// Real hf-hub downloads take minutes; the wizard's "setting up" row only
// needs to prove the honest state machine (running -> cached, loaded set)
// plays out, so this compresses it to ~25s. Module-level so `get_on_device_model`
// and `on_device_model_download_bytes` (a separate poll) can both read it.
const MODEL_DOWNLOAD_DURATION_MS = 25_000;
// The real Qwen3-4B GGUF blob size in bytes (hf-hub `.part` file), used to cap
// the simulated byte ramp just under the real total rather than at a round number.
const MODEL_BLOB_BYTES = 2_497_281_120;
let downloadStartedAt: number | null = null;
// Memory the preview pretends this computer has; `?ram=` overrides it.
const PREVIEW_TOTAL_RAM_GB = Number(new URLSearchParams(globalThis.location?.search ?? "").get("ram")) || 64;
// A model already downloaded and in use before the preview starts (`?inuse=`);
// none by default, like a first run.
const PREVIEW_IN_USE_MODEL = new URLSearchParams(globalThis.location?.search ?? "").get("inuse");
let downloadingModelId: string | null = null;

// --- setup wizard: daemon row probe memory (store_memory / get_memory_detail /
// delete_memory) ---
// The wizard's runtime row proves the write path by storing a probe memory,
// reading it straight back, and deleting it. Proxying store_memory to the
// real daemon (as this used to) meant every open of the wizard in a pixel
// review left a REAL memory in the maintainer's live knowledge base — seven
// of these leaked in before this was caught. Same precedent as `add_source`
// below: synthesize instead of mutating production data. Keyed by the
// synthesized id so get_memory_detail/delete_memory can find their own
// probes while still falling through to the live daemon for every other
// (real) memory id the rest of the app might ask about.
const PREVIEW_PROBES = new Map<string, unknown>();
let previewProbeSeq = 0;
const PREVIEW_AUTHORED_PAGES = new Map<string, Record<string, unknown>>();
type PreviewPageUpdateRequest = {
  readonly id: string;
  readonly content: string;
  readonly expectedVersion: number;
};
const PREVIEW_PAGE_UPDATE_RECEIPTS = new Map<
  string,
  { readonly input: PreviewPageUpdateRequest; readonly outcome: { outcome: "saved" } }
>();
const PREVIEW_DELETED_PAGE_IDS = new Set<string>();
const PREVIEW_SPACE_OVERRIDES = new Map<string, Record<string, unknown>>();
const PREVIEW_REMOVED_SPACE_NAMES = new Set<string>();
type PreviewPageDraftCreateRequest = {
  readonly title: string;
  readonly content: string;
  readonly space: string | null;
};
const PREVIEW_PAGE_DRAFT_CREATE_REQUESTS =
  new Map<string, PreviewPageDraftCreateRequest | null>();
let previewAuthoredPageSeq = 0;
const PAGE_BATCH_SIZE = 500;
const CLIENT_PAGE_DRAFT_ID =
  /^page_[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;
const SOURCES_BLOCK_START = "<!-- origin:sources:start -->";
const SOURCES_BLOCK_END = "<!-- origin:sources:end -->";

function canonicalizePageBody(body: string): string {
  const start = body.indexOf(SOURCES_BLOCK_START);
  if (start < 0) return body.trimEnd();
  const afterStart = start + SOURCES_BLOCK_START.length;
  const relativeEnd = body.slice(afterStart).indexOf(SOURCES_BLOCK_END);
  if (relativeEnd < 0) return body.trimEnd();
  const end = afterStart + relativeEnd + SOURCES_BLOCK_END.length;
  const head = body.slice(0, start).trimEnd();
  const tail = body.slice(end).trimStart();
  return (tail ? `${head}\n\n${tail}` : head).trimEnd();
}

function sanitizeIngressContent(content: string): string {
  return canonicalizePageBody(content)
    .replaceAll(SOURCES_BLOCK_START, "")
    .replaceAll(SOURCES_BLOCK_END, "")
    .trimEnd();
}

function generatedDraftTitle(content: string): string {
  for (const line of content.split(/\r?\n/u)) {
    let title = line.replace(/[\u0000-\u001f\u007f-\u009f]/gu, " ")
      .replace(/^\p{White_Space}+|\p{White_Space}+$/gu, "");
    const heading = /^(#{1,6})(?=\p{White_Space})/u.exec(title);
    if (heading) title = title.slice(heading[0].length);
    title = title.split(/\p{White_Space}+/u).filter(Boolean).join(" ");
    if (title) return Array.from(title).slice(0, 80).join("");
  }
  return "Untitled note";
}

function normalizedSpace(value: unknown): string | null {
  return typeof value === "string" && value.trim().length > 0
    ? value.trim()
    : null;
}

function spaceRows(wire: any): Record<string, unknown>[] {
  const rows = Array.isArray(wire)
    ? wire
    : Array.isArray(wire?.spaces)
      ? wire.spaces
      : [];
  return rows.filter(
    (candidate: unknown): candidate is Record<string, unknown> =>
      candidate !== null && typeof candidate === "object",
  );
}

async function listPreviewSpaces(): Promise<Record<string, unknown>[]> {
  const remote = spaceRows(await get("/api/spaces")).filter((candidate) => {
    const name = typeof candidate.name === "string" ? candidate.name : "";
    return !PREVIEW_REMOVED_SPACE_NAMES.has(name)
      && !PREVIEW_SPACE_OVERRIDES.has(name);
  });
  return [...remote, ...PREVIEW_SPACE_OVERRIDES.values()].map((space) => ({ ...space }));
}

async function registeredPreviewDraftSpace(value: unknown): Promise<string | null> {
  const space = normalizedSpace(value);
  if (!space) return null;
  const spaces = await listPreviewSpaces();
  const registered = spaces.some(
    (candidate) =>
      candidate
      && typeof candidate === "object"
      && Reflect.get(candidate, "name") === space,
  );
  if (!registered) {
    throw new Error(`Space ${JSON.stringify(space)} is not registered`);
  }
  return space;
}

function nextPreviewTimestamp(previous: unknown): string {
  const previousMs = typeof previous === "string" ? Date.parse(previous) : Number.NaN;
  return new Date(Math.max(
    Date.now(),
    Number.isFinite(previousMs) ? previousMs + 1 : 0,
  )).toISOString();
}

function previewPage(
  id: string,
  title: string,
  content: string,
  space: string | null,
  status: "active" | "draft",
): Record<string, unknown> {
  const timestamp = new Date().toISOString();
  return {
    id,
    title,
    summary: null,
    content,
    entity_id: null,
    domain: space,
    space,
    source_memory_ids: [],
    version: 1,
    status,
    created_at: timestamp,
    last_compiled: timestamp,
    last_modified: timestamp,
    creation_kind: "authored",
    review_status: "unconfirmed",
    user_edited: true,
  };
}

/** Match app/src/search.rs DraftPageResponse::into_page without hiding a
 * missing/malformed daemon response behind a browser-only page. */
function pageFromDraftResponse(response: any): Record<string, unknown> {
  if (!response?.page || typeof response.page !== "object") {
    throw new Error("Daemon returned an invalid Page draft response");
  }
  const page = { ...response.page, folder_path: response.folder_path ?? "" };
  if (response.projection_status != null) {
    Object.assign(page, {
      projection_status: response.projection_status,
      storage_path: response.storage_path ?? null,
      projection_error: response.projection_error ?? null,
    });
  }
  return page;
}

function previewDraft(id: unknown): Record<string, unknown> {
  const draft = PREVIEW_AUTHORED_PAGES.get(String(id));
  if (!draft || draft.status !== "draft") {
    throw new Error(JSON.stringify({
      code: "page_draft_not_found",
      error: "Page draft not found",
    }));
  }
  return draft;
}

function assertPreviewDraftVersion(
  draft: Record<string, unknown>,
  expectedVersion: unknown,
): void {
  if (draft.version !== expectedVersion) {
    throw new Error(JSON.stringify({
      code: "draft_version_conflict",
      error: "Page draft changed since it was loaded",
      current_version: draft.version,
    }));
  }
}

function samePreviewPageScope(
  page: Record<string, unknown>,
  title: string,
  space: string | null,
): boolean {
  const pageTitle = String(page.title ?? "").trim().toLowerCase();
  return page.status === "active"
    && pageTitle === title.trim().toLowerCase()
    && normalizedSpace(page.space) === space;
}

/** The daemon's pages from `start` on, up to `count` of them (all by default). */
async function listRemotePages(
  status: string,
  domain: string | null,
  headers?: Record<string, string>,
  start = 0,
  count = Infinity,
): Promise<Record<string, unknown>[]> {
  const pages: Record<string, unknown>[] = [];
  const seenIds = new Set<string>();
  const maxBatch = isTeamMemberMode() ? 200 : PAGE_BATCH_SIZE;
  let offset = start;

  while (true) {
    const batchSize = Math.min(maxBatch, count - pages.length);
    if (batchSize <= 0) return pages;
    const wire = await get(
      `/api/pages${qs({ status, domain, limit: batchSize, offset })}`,
      headers,
    );
    const batch = (Array.isArray(wire?.pages) ? wire.pages : wire) as unknown;
    if (!Array.isArray(batch)) return pages;

    let added = 0;
    for (const page of batch) {
      if (!page || typeof page !== "object") continue;
      const id = String(Reflect.get(page, "id") ?? "");
      if (!id || seenIds.has(id)) continue;
      seenIds.add(id);
      pages.push(page as Record<string, unknown>);
      added += 1;
    }
    if (batch.length < batchSize || added === 0) return pages;
    offset += batch.length;
  }
}

function downloadComplete(): boolean {
  return downloadStartedAt !== null && Date.now() - downloadStartedAt >= MODEL_DOWNLOAD_DURATION_MS;
}

async function listPagesVia(a: any, headers?: Record<string, string>): Promise<unknown> {
  const status = typeof a?.status === "string" ? a.status : "active";
  const domain = normalizedSpace(a?.domain);
  const local = [...PREVIEW_AUTHORED_PAGES.values()].filter((page) => {
    const statusMatches = page.status === status;
    const domainMatches = !domain || page.domain === domain || page.space === domain;
    return statusMatches && domainMatches;
  });
  const offset = typeof a?.offset === "number" ? a.offset : 0;
  const limit = typeof a?.limit === "number" ? a.limit : undefined;
  // Only preview pages shift the daemon's paging. Without any, ask for just the
  // wanted part: a caller reading a big library part by part would otherwise
  // load all of it again for each part.
  if (local.length === 0) return listRemotePages(status, domain, headers, offset, limit);
  const remote = await listRemotePages(status, domain, headers);
  const localIds = new Set(local.map((page) => page.id));
  const combined = [...local, ...remote.filter((page) => !localIds.has(page.id))];
  return combined.slice(offset, limit === undefined ? undefined : offset + limit);
}

function searchPagesVia(a: any, headers?: Record<string, string>): Promise<unknown> {
  return post(
    "/api/pages/search",
    { query: a.query, limit: a.limit ?? null, page_type: null },
    headers,
  ).then((r) => r.pages ?? r);
}

/**
 * The page object of a `GET /api/pages/{id}` answer, with the lists that
 * ride beside it (the pages and code it relies on, selection impacts)
 * folded in, as the desktop app's `page_from_wire` does. A field the page
 * already carries wins.
 */
export function pageFromWire(wire: any): unknown {
  const page = wire?.page;
  if (!page || typeof page !== "object") return null;
  const folded: Record<string, unknown> = { ...page };
  for (const key of ["selection_impacts", "basis", "code_basis"]) {
    if (wire[key] != null && folded[key] === undefined) folded[key] = wire[key];
  }
  return folded;
}

async function getPageVia(a: any, headers?: Record<string, string>): Promise<unknown> {
  const id = String(a.id);
  const previewPage = PREVIEW_AUTHORED_PAGES.get(id);
  if (previewPage) return previewPage;
  if (PREVIEW_DELETED_PAGE_IDS.has(id)) return null;
  try {
    const wire = await get(`/api/pages/${enc(a.id)}`, headers);
    return pageFromWire(wire);
  } catch (e) {
    if (e instanceof HttpError && e.status === 404) return null;
    throw e;
  }
}

// Source repair approval validates Rust's canonical manifest digest in Tauri.
// This general browser preview must fail explicitly instead of falling through
// to null or issuing an unvalidated write against its configured daemon.
const nativeRepairRequired = async (): Promise<never> => {
  throw new Error("Source repair requires the native Wenlan app.");
};

// Remote pairing/grants in the LIVE path: these Tauri commands are native to
// the desktop backend (relay profile store, pairing ceremony) with no daemon
// HTTP route, so the browser preview cannot perform them. Reads with an
// honest empty answer live in DEFAULTS below; anything that would mutate
// state or complete a security ceremony fails explicitly instead of
// reporting a fabricated success.
const nativeRemoteAccessRequired = async (): Promise<never> => {
  throw new Error("Remote access pairing and grants require the native Wenlan app.");
};

// Exported (not just module-local) so the parity test below can read the
// covered-command key sets without re-parsing this file.
export const HANDLERS: Record<string, (a: any) => Promise<unknown>> = {
  get_research_rules: a => { requireSourcePreview(); return get(`/api/research/rules${qs({space:a.space})}`); },
  save_research_rules: a => { requireSourcePreview(); return post("/api/research/rules",a.request); },
  list_research_runs: a => { requireSourcePreview(); return get(`/api/research/runs${qs({space:a.space})}`); },
  create_research_run: a => { requireSourcePreview(); return post("/api/research/runs",a.request); },
  get_research_run: a => { requireSourcePreview(); return get(`/api/research/runs/${enc(a.id)}${qs({space:a.space})}`); },
  update_research_run: a => { requireSourcePreview(); return post(`/api/research/runs/${enc(a.id)}`,a.request); },
  get_research_classification_decisions: a => { requireSourcePreview(); return get(`/api/research/classifications${qs({space:a.space,source:a.source,source_id:a.sourceId})}`); },
  propose_research_classifications: a => { requireSourcePreview(); return post("/api/research/classifications",a.request); },
  accept_research_classification: a => { requireSourcePreview(); return post(`/api/refinery/queue/${enc(a.id)}/accept${qs({space:a.space})}`,{action:"classification_edit",changes:a.changes}); },
  merge_research_tags: a => { requireSourcePreview(); return post("/api/research/merge-tags",a.request); },
  get_source_lifecycle: a => { requireSourcePreview(); return get(`/api/research/source-lifecycle${qs({space:a.space,source:a.source,source_id:a.sourceId})}`); },
  set_source_lifecycle: a => { requireSourcePreview(); return post("/api/research/source-lifecycle",a.request); },
  resolve_source_reference: a => { requireSourcePreview(); return get(`/api/research/source-lifecycle/reference${qs({space:a.space,locator:a.locator})}`); },
  capture_page_export: a => { requireSourcePreview(); return post(`/api/pages/${enc(a.pageId)}/export-capture`,{space:a.space}); },
  list_page_export_versions: a => { requireSourcePreview(); return get(`/api/pages/${enc(a.pageId)}/export-versions${qs({space:a.space})}`); },
  get_page_export_bundle: a => { requireSourcePreview(); return get(`/api/pages/${enc(a.pageId)}/export-bundles/${enc(a.bundleId)}${qs({space:a.space})}`); },
  // Native log collection has no equivalent in a browser. Never return null as
  // if a diagnostic report had been gathered successfully.
  problem_report: async () => { throw new Error("Problem reports require the native app's local diagnostics"); },
  get_research_dispute: a => { requireSourcePreview(); return get(`/api/research/disputes/${enc(a.id)}${qs({space:a.space})}`); },
  decide_research_dispute: a => { requireSourcePreview(); return post(`/api/research/disputes/${enc(a.id)}/decision`, {space:a.space,expected_payload_digest:a.expectedPayloadDigest,decision:a.decision,reason:a.reason}); },
  get_zotero_disconnect_preview: a => { requireSourcePreview(); return get(`/api/zotero/sources/${enc(a.id)}/disconnect-preview`); },
  list_zotero_items: a => { requireSourcePreview(); return get(`/api/zotero/items${qs({collection_key:a.collectionKey,expected_server_id:a.expectedServerId})}`); },
  list_zotero_collections: () => { requireSourcePreview(); return get("/api/zotero/collections"); },
  add_zotero_source: (a) => { requireSourcePreview(); return post("/api/zotero/sources", { collection_key: a.collectionKey, expected_server_id: a.expectedServerId, space: a.space, item_keys: a.itemKeys }); },
  get_zotero_document: (a) => { requireSourcePreview(); return get(`/api/zotero/documents${qs({source_id:a.sourceId,space:a.space,attachment_key:a.attachmentKey,expected_digest:a.expectedDigest,allow_retained:a.allowRetained})}`); },
  read_zotero_pdf: async (a) => {
    requireSourcePreview();
    const response = await fetch(`${isWebBuild() ? "" : "/daemon"}/api/zotero/pdf${qs({source_id:a.sourceId,attachment_key:a.attachmentKey,space:a.space,expected_digest:a.expectedDigest,allow_retained:a.allowRetained})}`);
    if (!response.ok) throw new Error(`Could not read saved PDF: ${response.status}`);
    return response.arrayBuffer();
  },
  list_registered_sources: () => sourcePreviewEnabled() ? get("/api/sources") : Promise.resolve([]),
  remove_source: (a) => {
    requireSourcePreview();
    const preview = a.expectedZoteroPreview;
    if (preview != null && (preview.identity?.registration_id !== a.id || !Number.isSafeInteger(preview.revision) || preview.revision < 0 || typeof preview.identity_digest !== "string" || !/^[0-9a-f]{64}$/i.test(preview.identity_digest))) {
      throw new Error("Zotero disconnect preview does not match this connection");
    }
    return del(`/api/sources/${enc(a.id)}${preview == null ? "" : qs({expected_revision:preview.revision,expected_identity:preview.identity_digest})}`);
  },

  repair_lint: nativeRepairRequired,
  repair_prepare: nativeRepairRequired,
  repair_prepare_current: nativeRepairRequired,
  repair_validate_manifest: nativeRepairRequired,
  repair_apply: nativeRepairRequired,
  repair_verify: nativeRepairRequired,
  repair_plan: nativeRepairRequired,
  repair_plan_entries: nativeRepairRequired,
  repair_recovery: nativeRepairRequired,
  repair_resume_runtime: nativeRepairRequired,
  repair_operation_status: nativeRepairRequired,
  repair_cancel: nativeRepairRequired,
  repair_prepare_operation: nativeRepairRequired,
  repair_prepare_operation_status: nativeRepairRequired,
  repair_prepare_operation_cancel: nativeRepairRequired,

  // --- remote pairing/grants (native-only; see nativeRemoteAccessRequired) ---
  configure_remote_access: nativeRemoteAccessRequired,
  reconnect_remote_access: nativeRemoteAccessRequired,
  inspect_remote_pairing: nativeRemoteAccessRequired,
  approve_remote_pairing: nativeRemoteAccessRequired,
  lookup_remote_pairing: nativeRemoteAccessRequired,
  deny_remote_pairing: nativeRemoteAccessRequired,
  renew_remote_access: nativeRemoteAccessRequired,
  revoke_remote_grant: nativeRemoteAccessRequired,

  // --- import ---
  // The import view is the one screen whose whole point is what happens
  // after the request lands, so a null stub is not a stand-in for it: the
  // view reads `.imported` off the response and throws. These three go to
  // the daemon so the preview can drive a real batch and poll its phases.
  import_memories_cmd: (a) =>
    post("/api/import/memories", {
      source: a?.source,
      content: a?.content,
      label: a?.label ?? null,
      batch_id: a?.batchId ?? null,
      chunk_index: a?.chunkIndex ?? null,
      chunk_total: a?.chunkTotal ?? null,
    }),
  import_batch_status_cmd: (a) =>
    get(`/api/import/batches/${encodeURIComponent(String(a?.batchId ?? ""))}/status`),
  active_import_batches_cmd: () => get("/api/import/batches/active"),
  daemon_version: () =>
    get("/api/health").then((response) => String(response?.version ?? "")),
  // Preview has no app bundle to compare against, so the status reports the
  // live daemon version on both sides: matched, never a banner. Restart
  // resolves with the live version for the same reason.
  daemon_version_status: () =>
    get("/api/health").then((response) => {
      const daemon = String(response?.version ?? "");
      return { daemon, app: daemon, matched: true, owner: "sidecar", program: null };
    }),
  restart_daemon: () =>
    get("/api/health").then((response) => String(response?.version ?? "")),
  knowledge_folders_list: () => get("/api/knowledge/folders"),
  knowledge_folder_create: (a) =>
    post("/api/knowledge/folders", {
      parent_path: a.parentPath,
      name: a.name,
      // A member's folders start with their Space's name; the gate checks
      // they may edit that Space.
      ...(isTeamMemberMode() ? { space: String(a.parentPath ?? "").split("/")[0] } : undefined),
    }),
  knowledge_folder_rename: (a) =>
    post("/api/knowledge/folders/rename", { path: a.path, name: a.name }),
  knowledge_folder_delete: (a) =>
    post("/api/knowledge/folders/delete", { path: a.path, ask_first: !a.shownPages, archive_pages: !!a.shownPages, shown_pages: a.shownPages }, AS_PERSON),
  // --- pages (mirrors search.rs exactly) ---
  get_page: (a) => getPageVia(a),
  // M5 truth axes: same lookup, marked as a human-initiated wiki browse so
  // the daemon attaches `Page.truth` once its cutover is live. Only
  // PageDetail (a page a person navigated to) calls this — see
  // app/src/search.rs::get_page_explicit_browse.
  get_page_explicit_browse: (a) => getPageVia(a, EXPLICIT_BROWSE_HEADERS),
  // --- sharing with people (mirrors search.rs) ---
  list_shares: () => get("/api/shared"),
  share_space: (a) => post(`/api/spaces/${enc(String(a.space))}/shared/sync`, { folder: String(a.folder) }),
  team_status: () => get("/api/team"),
  team_rules_shared: () => get("/api/team/rules/shared", AS_PERSON),
  team_rules_share: (a) => post("/api/team/rules/share", { space: a.space, heading: a.heading, head: a.head ?? null, text: a.text }, AS_PERSON),
  team_rules_unshare: (a) => post("/api/team/rules/unshare", { space: a.space, heading: a.heading, head: a.head ?? null }, AS_PERSON),
  team_rules_lock: (a) => post("/api/team/rules/locks", { space: a.space, heading: a.heading, reason: a.reason, head: a.head, ...(a.team ? { team: a.team } : {}), undo: a.undo }, AS_PERSON),
  team_rules_unlock: (a) => post("/api/team/rules/unlock", { space: a.space, heading: a.heading, ...(a.team ? { team: a.team } : {}), undo: a.undo, ...(Array.isArray(a.copies) && a.copies.length > 0 ? { copies: a.copies } : {}) }, AS_PERSON),
  team_rules_received: () => get("/api/team/rules/received", AS_PERSON),
  team_rules_proposals: () => post("/api/team/rules/proposals", {}, AS_PERSON),
  team_rules_decide: (a) => post(`/api/team/rules/proposals/${enc(String(a.id))}/decision`, { accept: a.accept === true }, AS_PERSON),
  team_rules_everywhere: (a) => http("PUT", "/api/team/rules/everywhere", { team: a.team, on: a.on }, AS_PERSON),
  team_skills_shared: () => get("/api/team/skills/shared", AS_PERSON),
  team_skills_decide: (a) => post(`/api/team/skills/offers/${enc(String(a.id))}/decision`, { accept: a.accept === true }, AS_PERSON),
  team_skills_share: (a) => post("/api/team/skills/share", a.replace === true ? { name: a.name, space: a.space, replace: true } : { name: a.name, space: a.space }, AS_PERSON),
  team_skills_unshare: (a) => post("/api/team/skills/unshare", { name: a.name }, AS_PERSON),
  team_memberships: () => get("/api/team/membership", AS_PERSON),
  team_library_spaces: () => teamRequest("spaces", get("/api/team/library/spaces", AS_PERSON)),
  team_library_sent: (a) => teamRequest(
    "sent",
    get(`/api/team/library/sent?kind=${enc(String(a.kind))}&id=${enc(String(a.id))}`, AS_PERSON),
  ),
  team_library_draft: (a) => teamRequest(
    "draft",
    get(`/api/team/library/draft?kind=${enc(String(a.kind))}&id=${enc(String(a.id))}`, AS_PERSON),
  ),
  team_library_preview: (a) => teamRequest(
    "preview",
    post("/api/team/library/terminal", { action: "preview", draft: a.draft, originals: a.originals }, AS_PERSON),
  ),
  team_library_publish: (a) => teamRequest(
    "publish",
    post("/api/team/library/terminal", { action: "publish", preview_id: String(a.previewId) }, AS_PERSON),
  ),
  team_library_create_space: (a) => teamRequest(
    "create space",
    post("/api/team/library/terminal", { action: "create_space", name: String(a.name), restricted: Boolean(a.restricted) }, AS_PERSON),
  ),
  team_rename: (a) => http("PUT", "/api/team", { name: String(a.name) }, AS_PERSON),
  team_add_member: (a) => post("/api/team/members", { name: String(a.name), spaces: a.spaces ?? [], url: a.url ?? undefined }, AS_PERSON),
  team_update_member: (a) => http("PUT", `/api/team/members/${enc(String(a.id))}`, { name: a.name ?? undefined, spaces: a.spaces ?? undefined }, AS_PERSON),
  team_remove_member: (a) => http("DELETE", `/api/team/members/${enc(String(a.id))}`, undefined, AS_PERSON),
  team_set_admin: (a) => http("PUT", `/api/team/members/${enc(String(a.id))}/admin`, { admin: a.admin === true }, AS_PERSON),
  team_new_member_key: (a) => post(`/api/team/members/${enc(String(a.id))}/key${a.url ? `?url=${encodeURIComponent(String(a.url))}` : ""}`, {}, AS_PERSON),
  team_invite: (a) => post("/api/team/invites", { name: String(a.name), email: a.email ?? undefined, spaces: a.spaces ?? [] }, AS_PERSON),
  team_new_invite_link: (a) => post(`/api/team/members/${enc(String(a.id))}/invite`, {}, AS_PERSON),
  team_approve_member: (a) => post(`/api/team/members/${enc(String(a.id))}/approve`, {}, AS_PERSON),
  team_member_compromised: (a) => post(`/api/team/members/${enc(String(a.id))}/compromised${a.url ? `?url=${encodeURIComponent(String(a.url))}` : ""}`, {}, AS_PERSON),
  team_member_tools: (a) => get(`/api/team/members/${enc(String(a.id))}/keys`),
  team_remove_member_tool: (a) => http("DELETE", `/api/team/members/${enc(String(a.id))}/keys/${enc(String(a.key))}`, undefined, AS_PERSON),
  team_host_space: (a) => post("/api/team/spaces", { space: String(a.space), ...(a.everyone ? { everyone: a.everyone } : {}) }, AS_PERSON),
  team_joined_library: () => get("/api/team/joined/library", AS_PERSON),
  team_joined_page: (a) => get(`/api/team/joined/${enc(String(a.teamId))}/pages/${enc(String(a.pageId))}`, AS_PERSON),
  team_join: (a) => post("/api/team/join", { code: String(a.code), key: a.key ?? undefined }),
  team_start: (a) => post("/api/team/start", { name: String(a.name), person: String(a.person), url: a.url ?? undefined }, AS_PERSON),
  team_stop: () => post("/api/team/stop", {}, AS_PERSON),
  team_firewall: () => get("/api/team/firewall"),
  // Windows' administrator prompt has no browser stand-in.
  team_firewall_allow: () => Promise.reject(new Error("declined")),
  team_remember_membership: (a) => post("/api/team/membership", { code: String(a.code) }, AS_PERSON),
  team_forget_membership: (a) => http("DELETE", `/api/team/membership?url=${encodeURIComponent(String(a.url))}`, undefined, AS_PERSON),
  join_team_space: (a) => post(`/api/spaces/${enc(String(a.localSpace))}/shared/sync`, { folder: "", member_name: null, member_id: null, host: { code: String(a.code), key: null, space: String(a.serverSpace) } }, AS_PERSON),
  share_page: (a) => post(`/api/pages/${enc(String(a.id))}/shared/sync`, { folder: String(a.folder) }),
  stop_sharing_space: (a) => http("DELETE", `/api/spaces/${enc(String(a.space))}/shared`, undefined, AS_PERSON),
  share_library: (a) =>
    post("/api/library/shared/sync", {
      folder: String(a.folder),
      member_id: a.memberId ?? null,
      bring_together: a.bringTogether ?? null,
    }, AS_PERSON),
  stop_sharing_library: () => del("/api/library/shared", AS_PERSON),
  set_library_main_device: (a) =>
    post("/api/library/shared/main", { device_id: String(a.deviceId) }),
  stop_sharing_page: (a) => del(`/api/pages/${enc(String(a.id))}/shared`),
  look_in_shared_folder: (a) => post("/api/shared/folder", { folder: String(a.folder) }, AS_PERSON),
  // The browser has no folder dialog, so the owner's web build types a path
  // and this checks it (`GET /api/fs/folder-check`, person only). The app
  // uses its native dialog and has no such command.
  check_folder: (a) => get(`/api/fs/folder-check?path=${enc(String(a?.path ?? ""))}`, AS_PERSON),
  // The browser cannot look for a cloud drive; a harness may name one.
  suggest_library_folder: async () => {
    const folder = (globalThis as { __WENLAN_PREVIEW_SUGGESTED_FOLDER?: unknown }).__WENLAN_PREVIEW_SUGGESTED_FOLDER;
    return typeof folder === "string" ? { folder, cloud: "google_drive" } : { folder: null, cloud: null };
  },
  // The browser has no Finder; the folder path is shown in the box instead.
  reveal_shared_folder: async () => undefined,
  // Fix now is the person's own ask: the daemon takes it only with the
  // person marker and this tab's key or session. Its refusal body (a `fix_`
  // code) is the error message, so the page can say why.
  // The tool the box named rides along, so the daemon never asks another.
  fix_page_range: (a) =>
    post(
      `/api/pages/${enc(String(a.id))}/fix${a.tool === "claude-code" || a.tool === "codex" ? `?tool=${a.tool}` : ""}`,
      a.request,
      AS_PERSON,
    ),
  fix_page_source: (a) =>
    post(
      `/api/pages/${enc(String(a.id))}/fix/source${a.tool === "claude-code" || a.tool === "codex" ? `?tool=${a.tool}` : ""}`,
      a.request,
      AS_PERSON,
    ),
  // As the app's command: `held-back` for none because Codex failed its self-test.
  get_fix_tool: () => get("/api/status")
    .then((r) => r?.fix_tool === "none" && r?.fix_codex_held_back ? "held-back" : r?.fix_tool ?? null),
  rename_page: (a): Promise<RenamePageResponse> =>
    post(`/api/pages/${enc(String(a.id))}/rename`, {
      title: String(a.title),
      expected_version: Number(a.expectedVersion),
    }),
  restore_page: async (a): Promise<RestorePageResponse> => {
    const id = String(a.id);
    const local = PREVIEW_AUTHORED_PAGES.get(id);
    if (local) {
      const restored = restoreFixturePage(local, [...PREVIEW_AUTHORED_PAGES.values()], a.expectedVersion, a.title);
      PREVIEW_AUTHORED_PAGES.set(id, restored.page);
      return restored.response;
    }
    return post(`/api/pages/${enc(id)}/restore`, {
      expected_version: a.expectedVersion,
      title: a.title ?? null,
    }, EXPLICIT_BROWSE_HEADERS);
  },
  page_set_space: (a) =>
    post(`/api/pages/${enc(String(a.id))}/space`, { space: a.space, expected_version: a.expectedVersion }),
  page_move: (a) => {
    if (PREVIEW_AUTHORED_PAGES.has(String(a.id))) {
      return Promise.reject(new Error(
        "Moving a preview-authored Page is unavailable because preview cannot move its local file.",
      ));
    }
    return post(`/api/pages/${enc(String(a.id))}/move`, {
      expected_storage_path: a.expectedStoragePath,
      folder_path: a.folderPath,
      operation_id: a.operationId,
    });
  },
  create_page: (a) => {
    const title = String(a?.title ?? "").trim();
    const content = String(a?.content ?? "").trim();
    const space = normalizedSpace(a?.space);
    if (!title || !content) return Promise.reject(new Error("Title and content are required"));
    if (sourcePreviewEnabled()) {
      requireSourcePreview();
      return post("/api/pages", {
        title,
        content,
        summary: null,
        entity_id: null,
        space,
        source_memory_ids: [],
        creation_kind: "authored",
        workspace: null,
      });
    }
    const id = `preview-authored-page-${previewAuthoredPageSeq++}`;
    PREVIEW_AUTHORED_PAGES.set(id, previewPage(id, title, content, space, "active"));
    return Promise.resolve({ id, attached_to: null, warnings: [] });
  },
  create_page_draft: async (a) => {
    const id = typeof a?.clientDraftId === "string" ? a.clientDraftId : "";
    if (!CLIENT_PAGE_DRAFT_ID.test(id)) {
      throw new Error(JSON.stringify({
        error: "Page draft id must use the page_<uuid-v4> format",
      }));
    }
    const title = String(a?.title ?? "");
    const content = String(a?.content ?? "");
    if (!title.trim() && !sanitizeIngressContent(content).trim()) {
      throw new Error(JSON.stringify({
        code: "invalid_page_draft",
        error: "A Page draft needs a title or content",
      }));
    }
    const requestedSpace = normalizedSpace(a?.space);
    if (sourcePreviewEnabled()) {
      requireSourcePreview();
      const response = await saveTyped("POST", "/api/pages/drafts", {
        draft_id: id,
        title,
        content,
        space: requestedSpace,
        ...(a?.folderPath !== undefined ? { folder_path: a.folderPath } : {}),
      });
      return pageFromDraftResponse(response);
    }
    const existing = PREVIEW_AUTHORED_PAGES.get(id);
    if (existing) {
      const request = PREVIEW_PAGE_DRAFT_CREATE_REQUESTS.get(id);
      if (
        existing.status === "draft"
        && request !== null
        && request !== undefined
        && request.title === title
        && request.content === content
        && request.space === requestedSpace
      ) {
        return { ...existing };
      }
      throw new Error(JSON.stringify({
        code: "page_draft_id_conflict",
        error: "Page draft id already belongs to another Page",
      }));
    }
    if (PREVIEW_PAGE_DRAFT_CREATE_REQUESTS.has(id)) {
      throw new Error(JSON.stringify({
        code: "page_draft_id_conflict",
        error: "Page draft id was already used",
      }));
    }
    const space = await registeredPreviewDraftSpace(a?.space);
    const draft = previewPage(
      id,
      title,
      content,
      space,
      "draft",
    );
    PREVIEW_AUTHORED_PAGES.set(id, draft);
    PREVIEW_PAGE_DRAFT_CREATE_REQUESTS.set(id, { title, content, space });
    return { ...draft };
  },
  update_page_draft: async (a) => {
    if (sourcePreviewEnabled()) {
      requireSourcePreview();
      const response = await saveTyped("PUT", `/api/pages/drafts/${enc(String(a?.id ?? ""))}`, {
        expected_version: a?.expectedVersion,
        title: a?.title,
        content: a?.content,
        space: normalizedSpace(a?.space),
      });
      return pageFromDraftResponse(response);
    }
    const draft = previewDraft(a?.id);
    const title = String(a?.title ?? "");
    const content = String(a?.content ?? "");
    if (!title.trim() && !sanitizeIngressContent(content).trim()) {
      throw new Error(JSON.stringify({
        code: "invalid_page_draft",
        error: "A Page draft needs a title or content",
      }));
    }
    const requestedSpace = normalizedSpace(a?.space);
    if (
      typeof a?.expectedVersion === "number"
      && draft.version === a.expectedVersion + 1
      && draft.title === title
      && draft.content === content
      && draft.space === requestedSpace
      && draft.domain === requestedSpace
    ) {
      return { ...draft };
    }
    assertPreviewDraftVersion(draft, a?.expectedVersion);
    const space = await registeredPreviewDraftSpace(a?.space);
    const updated = {
      ...draft,
      title,
      content,
      domain: space,
      space,
      version: Number(draft.version) + 1,
      last_modified: new Date().toISOString(),
    };
    PREVIEW_AUTHORED_PAGES.set(String(a.id), updated);
    return { ...updated };
  },
  publish_page_draft: async (a) => {
    const id = String(a?.id);
    const expectedVersion = a?.expectedVersion;
    if (sourcePreviewEnabled()) {
      requireSourcePreview();
      const response = await post(`/api/pages/drafts/${enc(id)}/publish`, { expected_version: expectedVersion });
      return pageFromDraftResponse(response);
    }
    const publishedReplay = PREVIEW_AUTHORED_PAGES.get(id);
    if (
      publishedReplay?.status === "active"
      && typeof expectedVersion === "number"
      && publishedReplay.version === expectedVersion + 1
    ) {
      return { ...publishedReplay };
    }
    if (
      publishedReplay
      && publishedReplay.version !== expectedVersion
    ) {
      assertPreviewDraftVersion(publishedReplay, expectedVersion);
    }
    if (publishedReplay?.status === "active") {
      throw new Error(`Page ${id} is not a draft`);
    }
    const draft = previewDraft(id);
    assertPreviewDraftVersion(draft, expectedVersion);
    const suppliedTitle = String(draft.title ?? "").trim();
    const content = sanitizeIngressContent(String(draft.content ?? ""));
    const generatedTitle = suppliedTitle.length === 0;
    if (generatedTitle && !content.trim()) {
      return Promise.reject(new Error(JSON.stringify({
        code: "invalid_page_draft",
        error: "A Page draft needs a title or content",
      })));
    }
    let title = generatedTitle ? generatedDraftTitle(content) : suppliedTitle;
    const space = normalizedSpace(draft.space);
    const remotePages = await listRemotePages("active", space);
    const activePages = [...PREVIEW_AUTHORED_PAGES.values(), ...remotePages];
    if (generatedTitle) {
      const occupiedTitles = new Set(activePages
        .filter((page) => page.id !== draft.id && page.status === "active" && normalizedSpace(page.space) === space)
        .map((page) => String(page.title ?? "").trim().toLowerCase()));
      const base = title;
      let suffix = 2;
      while (occupiedTitles.has(title.toLowerCase())) title = `${base} (${suffix++})`;
    } else {
      const conflict = activePages.find((page) => page.id !== draft.id && samePreviewPageScope(page, title, space));
      if (conflict) {
        return Promise.reject(new Error(JSON.stringify({
          code: "page_title_conflict",
          error: "A Page with this title already exists",
          existing_page_id: conflict.id,
          existing_page_title: conflict.title,
        })));
      }
    }
    const published = {
      ...draft,
      title,
      content,
      status: "active",
      review_status: "unconfirmed",
      version: Number(draft.version) + 1,
      last_compiled: new Date().toISOString(),
      last_modified: new Date().toISOString(),
    };
    PREVIEW_AUTHORED_PAGES.set(String(a.id), published);
    return Promise.resolve({ ...published });
  },
  discard_page_draft: (a) => {
    if (sourcePreviewEnabled()) {
      requireSourcePreview();
      return http("DELETE", `/api/pages/drafts/${enc(String(a?.id ?? ""))}`, { expected_version: a?.expectedVersion })
        .then((response) => {
          if (response?.status !== "deleted") throw new Error("discard_page_draft returned unexpected status");
          return null;
        });
    }
    const draft = previewDraft(a?.id);
    assertPreviewDraftVersion(draft, a?.expectedVersion);
    const id = String(a.id);
    PREVIEW_AUTHORED_PAGES.delete(id);
    PREVIEW_DELETED_PAGE_IDS.add(id);
    PREVIEW_PAGE_DRAFT_CREATE_REQUESTS.set(id, null);
    return Promise.resolve(null);
  },
  list_pages: (a) => listPagesVia(a),
  // M5 truth axes: PagesOverview is the one deliberate wiki-browse screen,
  // so it — and only it — calls these two marked siblings. Everything else
  // that lists pages (sidebar recents, the home feed, space counts) stays on
  // the automatic handlers above; see the `SpaceList.tsx` polling note in
  // crates/wenlan-core/src/truth_contract.rs for why that split matters.
  list_pages_explicit_browse: (a) => listPagesVia(a, EXPLICIT_BROWSE_HEADERS),
  search_pages: (a) => searchPagesVia(a),
  get_truth_status: () =>
    get("/api/status").then((r) => r?.truth ?? null),
  list_recent_pages: (a) =>
    get(`/api/pages/recent${qs({ limit: a?.limit, since_ms: a?.sinceMs })}`).then(
      (r) => r.pages ?? r,
    ),
  // A member's browser names the Space in the query: the gate drops the
  // header, and a header cannot carry a Space named in Chinese.
  list_recent_changes: (a) =>
    get(
      `/api/pages/recent-changes${qs({ limit: a?.limit, space: isTeamMemberMode() ? a?.space : undefined })}`,
      a?.space ? { "x-wenlan-space": a.space } : undefined,
    ).then((r) => r.changes ?? r),
  // An answer without `changes` is one entry per page: no versions to show.
  list_recent_version_changes: (a) =>
    get(`/api/pages/recent-changes${qs({ limit: a?.limit, per_version: true, person_only: true })}`).then((r) => r.changes ?? []),
  get_page_sources: (a) => get(`/api/pages/${enc(a.pageId)}/sources?links=true`).then((r) => r?.sources ?? r),
  get_page_links: (a) => get(`/api/pages/${enc(a.pageId)}/links`),
  get_page_sessions: (a) => get(`/api/pages/${enc(a.pageId)}/sessions`),
  get_page_original: (a) => get(`/api/pages/${enc(a.pageId)}/original`).catch((error) => {
    if (error instanceof HttpError && error.status === 404) return null;
    throw error;
  }),
  get_page_look: (a) => get(`/api/pages/${enc(a.pageId)}/look`).catch((error) => {
    if (error instanceof HttpError && error.status === 404) return { look: null, versions: [] };
    throw error;
  }),
  get_page_look_data: (a) => get(`/api/pages/${enc(a.pageId)}/look/data`),
  remove_page_look: (a) => del(`/api/pages/${enc(a.pageId)}/look`),
  restore_page_look: (a) => post(`/api/pages/${enc(a.pageId)}/look/restore`, { id: a.version ?? null }),
  report_page_look_error: (a) => post(`/api/pages/${enc(a.pageId)}/look/error`, { message: a.message }),
  get_session_detail: (a) => get(`/api/sessions/${enc(a.sessionId)}`, AS_PERSON),
  set_page_review_required: (a) =>
    put(`/api/pages/${enc(a.pageId)}/review-required`, { required: a.required }, AS_PERSON),
  get_page_sentences: (a) => get(`/api/pages/${enc(a.pageId)}/sentences`),
  accept_sentence_proposal: (a) =>
    post(`/api/pages/${enc(a.pageId)}/sentences/proposals/${enc(a.proposalId)}/accept`, {}, AS_PERSON),
  reject_sentence_proposal: (a) =>
    post(`/api/pages/${enc(a.pageId)}/sentences/proposals/${enc(a.proposalId)}/reject`, {}, AS_PERSON),
  revert_page_sentences: (a) =>
    post(`/api/pages/${enc(a.pageId)}/sentences/revert`, { version: a.version }, AS_PERSON),
  flag_page_sentence: (a) =>
    post(`/api/pages/${enc(a.pageId)}/sentences/flag`, {
      sentence_hash: a.sentenceHash,
      ...(a.askAi ? { ask_ai: true } : {}),
      ...(a.why ? { why: a.why } : {}),
    }, AS_PERSON),
  recheck_page_sentence: (a) =>
    post(`/api/pages/${enc(a.pageId)}/sentences/recheck`, { sentence_hash: a.sentenceHash }),
  get_source_annotation: (a) => get(`/api/source-annotations${qs({
    source: a?.source,
    source_id: a?.sourceId,
    space: a?.space,
  })}`),
  update_source_annotation: (a) => post("/api/source-annotations", a?.req),

  // Page map (Canvas) — mirrors WenlanClient::page_map_call in app/src/api.rs.
  // The node DELETE carries a JSON body (base_revision), so it cannot use the
  // `del()` helper, which sends none.
  get_page_map: (a) => get(`/api/pages/${enc(a.pageId)}/map`),
  improve_page_map: (a) => post(`/api/pages/${enc(a.pageId)}/map/improve`, {}),
  create_page_map_node: (a) => post(`/api/pages/${enc(a.pageId)}/map/nodes`, a.body),
  patch_page_map_node: (a) =>
    http("PATCH", `/api/pages/${enc(a.pageId)}/map/nodes/${enc(a.nodeId)}`, a.body),
  delete_page_map_node: (a) =>
    http("DELETE", `/api/pages/${enc(a.pageId)}/map/nodes/${enc(a.nodeId)}`, a.body),
  put_page_map_layout: (a) => put(`/api/pages/${enc(a.pageId)}/map/layout`, a.body),

  // Communities (M6 cartography) — mirrors WenlanClient::list_communities /
  // list_community_members in app/src/api.rs.
  list_communities: (a) =>
    get(`/api/communities${qs({ space: a.space, cursor: a.cursor, limit: a.limit })}`),
  list_community_members: (a) => {
    const cursor = a.cursor as { space: string; node_id: string } | null | undefined;
    return get(
      `/api/communities/members${qs({
        space: a.space,
        cursor_space: cursor?.space,
        cursor_node_id: cursor?.node_id,
        limit: a.limit,
      })}`,
    );
  },
  // Note bases. Mirrors the WenlanClient methods in app/src/api.rs: marking
  // reads the basis' current version first, and the 409 answers of confirm
  // and diff come back as outcomes rather than errors.
  mark_page_basis: async (a) => {
    const basis = await get(`/api/pages/${enc(a.basisPageId)}`, EXPLICIT_BROWSE_HEADERS);
    return put(`/api/pages/${enc(a.pageId)}/basis/${enc(a.basisPageId)}`, {
      version: basis?.page?.version,
    });
  },
  unmark_page_basis: (a) => del(`/api/pages/${enc(a.pageId)}/basis/${enc(a.basisPageId)}`),
  confirm_page_basis: async (a) => {
    try {
      const basis = await post(
        `/api/pages/${enc(a.pageId)}/basis/${enc(a.basisPageId)}/confirm`,
        { version: a.version },
      );
      return { outcome: "confirmed", basis };
    } catch (error) {
      if (error instanceof HttpError && error.status === 409) {
        return { outcome: "conflict", message: error.message };
      }
      throw error;
    }
  },
  get_page_basis_diff: async (a) => {
    try {
      const diff = await get(`/api/pages/${enc(a.pageId)}/basis/${enc(a.basisPageId)}/diff`);
      return { outcome: "available", diff };
    } catch (error) {
      if (error instanceof HttpError && error.status === 409) {
        let reason = "unavailable";
        try {
          reason = JSON.parse(error.body)?.reason ?? reason;
        } catch {
          // keep the generic reason
        }
        return { outcome: "unavailable", reason, message: error.message };
      }
      throw error;
    }
  },
  list_basis_pending: (a) => get(`/api/pages/basis-pending${qs({ space: a?.space })}`),
  // Code bases (a note that relies on lines of code). Mirrors the WenlanClient
  // methods in app/src/api.rs: the DELETE carries the locator as a JSON body,
  // and a 409 on confirm comes back as an outcome rather than an error.
  list_code_basis_pending: (a) => post(`/api/pages/code-basis/recheck${qs({ space: a?.space })}`),
  confirm_page_code_basis: async (a) => {
    try {
      const codeBasis = await post(`/api/pages/${enc(a.pageId)}/code-basis/confirm`, a.locator);
      return { outcome: "confirmed", code_basis: codeBasis };
    } catch (error) {
      if (error instanceof HttpError && error.status === 409) {
        return { outcome: "conflict", message: error.message };
      }
      throw error;
    }
  },
  remove_page_code_basis: (a) => http("DELETE", `/api/pages/${enc(a.pageId)}/code-basis`, a.locator),
  get_page_code_basis_lines: (a) => post(`/api/pages/${enc(a.pageId)}/code-basis/lines`, { locator: a.locator, extra: a.extra }),
  // The original files a page names.
  list_page_files: (a) => get(`/api/pages/${enc(a.pageId)}/files`),
  settle_page_file: (a) => post(`/api/pages/${enc(a.pageId)}/files`, { path: a.path, action: a.action }),
  find_page_file: (a) => post(`/api/pages/${enc(a.pageId)}/files/find`, { path: a.path, ...(a.at ? { at: a.at } : {}) }),
  show_page_file: (a) => pageMediaUrl(`/api/pages/${enc(a.pageId)}/files/show${qs({ path: a.path, name: a.name })}`),
  get_page_revisions: (a) => get(`/api/pages/${enc(a.pageId)}/revisions${a.includeText ? "?include=text" : ""}`),
  get_page_version: (a) => get(`/api/pages/${enc(a.page_id)}/revisions?include=text&version=${enc(a.version)}`),
  redistill_page: (a) => post(`/api/distill/${enc(a.pageId)}`, {}),
  // Mirrors app/src/search.rs `export_pages_okf_checked`: an older daemon
  // gets no export request, and no Space header means every Space.
  export_pages_as_okf: async (a) => {
    const health = await get("/api/health");
    if (!daemonMeetsFloor(String(health?.version ?? ""), OKF_EXPORT_DAEMON_FLOOR)) {
      throw OKF_EXPORT_ERROR_DAEMON_TOO_OLD;
    }
    return post("/api/pages/export", { vault_path: a.targetDir, format: "okf" });
  },
  update_page: async (a) => {
    // The web build comes from the daemon it saves to, so it is never too old.
    // Asking first would also cost the save of a tab that is closing.
    if (!isWebBuild()) {
      const health = await get("/api/health");
      const reportedVersion = String(health?.version ?? "");
      if (!daemonMeetsFloor(reportedVersion, PAGE_EDIT_DAEMON_FLOOR)) {
        return {
          outcome: "upgrade_required",
          reportedVersion,
          requiredFloor: PAGE_EDIT_DAEMON_FLOOR,
        };
      }
    }

    const id = String(a.id);
    const local = PREVIEW_AUTHORED_PAGES.get(id);
    if (local?.status === "active") {
      const input: PreviewPageUpdateRequest = {
        id,
        content: String(a.content),
        expectedVersion: Number(a.expectedVersion),
      };
      const receiptKey = `${String(a.callerId)}\u0000${String(a.operationId)}`;
      const receipt = PREVIEW_PAGE_UPDATE_RECEIPTS.get(receiptKey);
      if (receipt) {
        const sameRequest =
          receipt.input.id === input.id
          && receipt.input.content === input.content
          && receipt.input.expectedVersion === input.expectedVersion;
        return sameRequest
          ? structuredClone(receipt.outcome)
          : {
              outcome: "conflict",
              message:
                "operation identity was already used for different page content",
            };
      }
      if (Number(local.version) !== input.expectedVersion) {
        return {
          outcome: "conflict",
          message: "This page changed elsewhere.",
        };
      }
      PREVIEW_AUTHORED_PAGES.set(id, {
        ...local,
        content: input.content,
        version: Number(local.version) + 1,
        last_modified: new Date().toISOString(),
      });
      const outcome = { outcome: "saved" } as const;
      PREVIEW_PAGE_UPDATE_RECEIPTS.set(receiptKey, {
        input: structuredClone(input),
        outcome: structuredClone(outcome),
      });
      return outcome;
    }
    try {
      const response = await saveTyped("POST", `/api/memory/${enc(a.id)}/update-page`, {
        content: a.content,
        source_memory_ids: [],
        expected_version: a.expectedVersion,
        caller_id: a.callerId,
        operation_id: a.operationId,
        ...(a.minor ? { minor: true } : undefined),
        ...(a.confirmBasis ? { confirm_basis: a.confirmBasis } : undefined),
        ...(a.restoredFrom ? { restored_from: a.restoredFrom } : undefined),
      });
      if (!response?.ok) {
        return {
          outcome: "failure",
          kind: "other",
          status: 200,
          message: "Daemon did not confirm the page update.",
        };
      }
      return { outcome: "saved", ...(response.basis_confirm ? { basisConfirm: response.basis_confirm } : {}), ...(response.sources_put_back ? { sourcesPutBack: response.sources_put_back } : {}) };
    } catch (error) {
      if (!(error instanceof HttpError)) throw error;
      if (error.status === 409) {
        let sourcesPutBack;
        try { const body = JSON.parse(error.body); if (Array.isArray(body.left)) sourcesPutBack = body; } catch { /* The conflict has no source report. */ }
        return {
          outcome: "conflict",
          ...(sourcesPutBack ? { sourcesPutBack } : {}),
          message: pageUpdateErrorMessage(
            error,
            "This page changed elsewhere.",
          ),
        };
      }
      return {
        outcome: "failure",
        kind: pageUpdateFailureKind(error.status),
        status: error.status,
        message: pageUpdateErrorMessage(error, error.message),
      };
    }
  },
  delete_page: (a) => {
    const id = String(a.id);
    if (PREVIEW_AUTHORED_PAGES.has(id)) {
      PREVIEW_AUTHORED_PAGES.delete(id);
      PREVIEW_DELETED_PAGE_IDS.add(id);
      return Promise.resolve(null);
    }
    return http("DELETE", `/api/pages/${enc(id)}?permanent=true`, undefined, AS_PERSON);
  },
  archive_page: (a) => {
    const id = String(a.id);
    const local = PREVIEW_AUTHORED_PAGES.get(id);
    if (local) {
      PREVIEW_AUTHORED_PAGES.set(id, archiveFixturePage(local));
      return Promise.resolve(null);
    }
    return http("POST", `/api/pages/${enc(id)}/archive`, undefined, AS_PERSON);
  },
  list_orphan_links: (a) => get(`/api/pages/orphan-links${qs({ min_count: a?.minCount })}`),

  // --- memories ---
  list_recent_memories: (a) =>
    get(`/api/memory/recent${qs({ limit: a?.limit, since_ms: a?.sinceMs })}`).then(
      (r) => r.memories ?? r,
    ),
  get_memory_detail: (a) => {
    const sourceId = a.sourceId as string;
    if (PREVIEW_PROBES.has(sourceId)) return Promise.resolve(PREVIEW_PROBES.get(sourceId));
    return get(`/api/memory/${enc(sourceId)}/detail`).then((r) => r?.memory ?? null, (error) => {
      if (error instanceof HttpError && error.status === 404) return null;
      throw error;
    });
  },
  list_memories_by_ids: (a) =>
    get(`/api/memory/by-ids?ids=${(a.ids as string[]).map(enc).join(",")}`).then(
      (r) => r.memories ?? r,
    ),
  get_ai_memory_sources: () => get("/api/memory/noted-by", AS_PERSON),
  sort_memory_topics: (a) => post("/api/memory/sort-topics", { project: a.project }, AS_PERSON),
  get_memory_notes: (a) => get(`/api/memory/${enc(String(a.sourceId))}/notes`, AS_PERSON),
  list_memories_cmd: (a) =>
    post("/api/memory/list", {
      memory_type: a?.memoryType ?? null,
      space: a?.domain ?? null,
      limit: a?.limit ?? 200,
      confirmed: a?.confirmed ?? null,
      held: a?.held ?? false,
      ...(a?.notedBy != null ? { noted_by: a.notedBy } : {}),
      ...(a?.project != null ? { project: a.project } : {}),
      ...(a?.topic != null ? { topic: a.topic } : {}),
    }, a?.notedBy != null || a?.project != null ? AS_PERSON : undefined).then((r) =>
      (r.memories ?? []).map((info: any) => ({
        supersedes: null,
        entity_id: null,
        quality: null,
        is_recap: String(info.source_id ?? "").startsWith("recap_"),
        enrichment_status: "raw",
        supersede_mode: "hide",
        structured_fields: null,
        retrieval_cue: null,
        source_text: null,
        access_count: 0,
        version: 1,
        changelog: null,
        pending_revision: false,
        merged_from: null,
        ...info,
        confirmed: info.confirmed ?? false,
      })),
    ),
  list_pinned_memories: () => get("/api/memory/pinned").then((r) => r.memories ?? r),
  list_unconfirmed_memories: (a) =>
    get(`/api/memory/unconfirmed${qs({ limit: a?.limit ?? 50 })}`).then((r) => r.memories ?? r),
  get_memory_stats_cmd: () => get("/api/memory/stats").then((r) => r.stats),
  get_memory_revisions: (a) => get(`/api/memory/${enc(a.sourceId)}/revisions`),
  get_version_chain_cmd: (a) => get(`/api/memory/${enc(a.sourceId)}/versions`).then((r) => r.versions),
  // As the person: their own search also finds memories on hold (UX-MEM-7).
  search: (a) =>
    post("/api/search", { query: a.query, limit: a?.limit ?? 20 }, AS_PERSON).then((r) => r.results ?? []),

  // --- entities / knowledge ---
  list_entities_cmd: (a) =>
    post("/api/memory/entities/list", { limit: a?.limit ?? 100 }).then((r) => r.entities ?? r),
  search_entities_cmd: (a) =>
    post("/api/memory/entities/search", { query: a.query }).then((r) => r.entities ?? r.results ?? r),
  get_entity_detail_cmd: (a) => get(`/api/memory/entities/${enc(a.entityId)}`),
  change_entity_type_cmd: (a) =>
    put(`/api/memory/entities/${enc(a.entityId)}/type`, {
      entity_type: a.entityType,
    }).then(() => undefined),
  query_entities_cmd: (a) => post("/api/memory/entities/query", a.filter),
  archive_entities_cmd: (a) => post("/api/memory/entities/archive", a.req),
  restore_entities_cmd: (a) => post("/api/memory/entities/restore", a.req),
  get_knowledge_graph_cmd: () => get("/api/memory/graph"),
  get_knowledge_path: () => get("/api/knowledge/path").then((r) => r.path),
  get_knowledge_path_info: () => get("/api/knowledge/path"),
  set_knowledge_path: (a) => post("/api/knowledge/path", { path: a?.path }),
  link_obsidian_vault: (a) => post("/api/linked-vaults", { path: a?.path }),
  list_linked_vaults: () => get("/api/linked-vaults"),
  set_linked_vault_ai_edits: (a) => post("/api/linked-vaults/ai-edits", { path: a?.path, allow: a?.allow }, AS_PERSON),
  list_folders_on_github: () => get("/api/linked-vaults/github"),
  connect_folder_to_github: (a) => post("/api/linked-vaults/github", { path: a?.path, on: a?.on }, AS_PERSON),
  sync_folder_with_github: (a) => post("/api/linked-vaults/github/sync", { path: a?.path, may_delete: a?.mayDelete }, AS_PERSON),
  github_sign_in: () => get("/api/github/sign-in", AS_PERSON),
  github_sign_in_start: () => post("/api/github/sign-in/start", {}, AS_PERSON),
  github_sign_in_check: () => post("/api/github/sign-in/check", {}, AS_PERSON),
  github_sign_out: () => post("/api/github/sign-out", {}, AS_PERSON),
  library_on_github: () => get("/api/library/github", AS_PERSON),
  keep_library_on_github: (a) => post("/api/library/github", { repository: a?.repository, bring_together: a?.bringTogether ?? null }, AS_PERSON),
  sync_library_with_github: (a) => post("/api/library/github/sync", { may_delete: a?.mayDelete }, AS_PERSON),
  wenlan_account: () => get("/api/account", AS_PERSON),
  remove_account_computer: (a) => del(`/api/account/computers/${encodeURIComponent(String(a?.id))}`, AS_PERSON),
  sign_in_to_account: () => post("/api/account", undefined, AS_PERSON),
  delete_account: () => del("/api/account", AS_PERSON),
  // The browser preview cannot restart the daemon: the move waits for a restart by hand.
  restart_daemon_to_move_pages: async (): Promise<never> => {
    throw "daemon-restart:isolated";
  },
  get_note_ai_changes: (a) =>
    get(`/api/sources/${enc(a.sourceId)}/ai-changes?path=${enc(a.path)}`),
  // --- custom themes (mirrors app/src/themes.rs) ---
  list_themes: () => get("/api/themes"),
  get_active_theme: () => get("/api/themes/active"),
  get_theme: (a) => get(`/api/themes/${enc(String(a.id))}`),
  create_theme: (a) => themeWrite(() => post("/api/themes", { name: a.name, base: a.base })),
  save_theme: (a) => themeWrite(() => put(`/api/themes/${enc(String(a.id))}`, a.theme)),
  check_theme_draft: (a) => post("/api/themes/check", { id: a.id, theme: a.theme }),
  set_active_theme: (a) => themeWrite(() => put("/api/themes/active", { id: a.id ?? null })),
  // The browser cannot read files; Vite serves the scratch data folder under
  // /@fs when it sits inside the workspace, which is how preview shows images.
  active_theme_image: async (a) => {
    const active = await get("/api/themes/active");
    const path = a.kind === "background" ? active.background?.path : active.sticker?.path;
    return path ? fileDataUrl(path) : null;
  },
  theme_image: async (a) => {
    const list = await get("/api/themes");
    return fileDataUrl(`${list.themes_dir}/${String(a.id)}/${String(a.file)}`);
  },
  // No file picker or Finder in a browser preview.
  import_theme_image: async () => {
    throw new Error("not_an_image");
  },
  open_themes_folder: async () => null,
  set_note_ai_changes: (a) =>
    http(
      "PUT",
      `/api/sources/${enc(a.sourceId)}/ai-changes`,
      { path: a.path, value: a.value ?? null },
      AS_PERSON,
    ),
  list_note_proposals: async (a) =>
    (await get(a?.sourceId ? `/api/notes/proposals?source_id=${enc(a.sourceId)}` : "/api/notes/proposals")).proposals,
  get_note_proposal: (a) => get(`/api/notes/proposals/${enc(a.id)}`),
  accept_note_proposal: (a) =>
    http("POST", `/api/notes/proposals/${enc(a.id)}/accept`, undefined, AS_PERSON),
  dismiss_note_proposal: async (a) => {
    await http("DELETE", `/api/notes/proposals/${enc(a.id)}`, undefined, AS_PERSON);
  },
  count_knowledge_files: () => get("/api/knowledge/count").then((r) => r.total ?? r.count ?? 0),
  // Images, videos and sounds in pages. The daemon copies a file it can read by path;
  // WEB_HANDLERS sends pasted bytes instead.
  page_attachments_dir: () =>
    get("/api/knowledge/path").then((r) => (r?.path ? `${String(r.path).replace(/\/+$/, "")}/_attachments` : null)),
  // An `![[name]]` embed: the daemon finds the file anywhere in the pages folder.
  resolve_page_embed: (a) =>
    get(`/api/attachments/resolve?name=${enc(String(a?.name ?? ""))}${a?.pageId ? `&page_id=${enc(String(a.pageId))}` : ""}`)
      .then((r) => (typeof r?.path === "string" && r.path ? r.path : null))
      .catch(() => null),
  attach_file_to_page: (a) => post("/api/attachments", { source_path: a?.path, alt: a?.alt ?? null }),
  attach_bytes_to_page: async (): Promise<never> => {
    throw new Error("Pasting pictures, videos and sounds requires the native Wenlan app.");
  },
  attach_image_url_to_page: async (): Promise<never> => {
    throw new Error("Pasting web images requires the native Wenlan app.");
  },
  // Preview must not bring real chats in; WEB_HANDLERS sends the ZIP.
  import_chat_export_file: async (): Promise<never> => {
    throw new Error("Preview does not import chats. Use Wenlan in the browser or the app.");
  },

  // Saving a pasted link as a source (PageDetail). Mirrors app/src/api.rs:
  // a create-only ingest fails closed on 409 instead of replacing the page.
  fetch_webpage: (a) => post("/api/webpage/fetch", { url: a?.url }),
  ingest_webpage: async (a) => {
    const req = a?.req ?? {};
    if (!req.create_only) return post("/api/ingest/webpage", req);
    try {
      return await post("/api/ingest/webpage/create", req);
    } catch (e) {
      if (e instanceof HttpError && e.status === 409) throw new Error("WEBPAGE_ALREADY_EXISTS");
      throw e;
    }
  },
  list_indexed_files: (a) =>
    get(`/api/indexed-files${a?.space ? qs({ space: a.space }) : ""}`).then((r) => r?.files ?? []),
  get_chunks: (a) =>
    get(`/api/${a?.source === "webpage" ? "webpage-chunks" : "chunks"}/${enc(String(a?.sourceId ?? ""))}${a?.space ? qs({ space: a.space }) : ""}`),
  delete_file_chunks: (a) =>
    del(`/api/documents/${enc(String(a?.source ?? ""))}/${enc(String(a?.sourceId ?? ""))}`, AS_PERSON).then(() => undefined),

  // --- home / profile / spaces / misc ---
  get_home_stats: () => get("/api/home-stats"),
  get_briefing: () => get("/api/briefing"),
  get_space_brief: async (a) => {
    // Mirrors app/src/search.rs get_space_brief: the Brief, said in the
    // night's plain lines where it has written them.
    const name = String(a?.name ?? "");
    const read = await post("/api/brief", { space: name }) as { brief?: { last_session_summary: string; last_handoff_at?: number | null; active: { id: string; text: string; added_at: number; filled_by_wenlan?: boolean }[] } | null };
    const brief = read?.brief;
    if (!brief) return null;
    const plain = await (get(`/api/brief/plain${qs({ space: name })}`) as Promise<{ summary?: string | null; lines?: Record<string, string>; fallback?: Record<string, string> }>).catch(() => ({} as { summary?: string | null; lines?: Record<string, string>; fallback?: Record<string, string> }));
    // The daemon cleans every line it serves (night lines and the cut words
    // of items without one); the page shows them as given. Only what this
    // side makes itself (an older daemon, no plain view) is cleaned here.
    const active = [...brief.active].sort((x, y) => y.added_at - x.added_at).map(item => ({ id: item.id, line: plain.lines?.[item.id] ?? plain.fallback?.[item.id] ?? (readableBriefText(item.text, true) || item.text), raw: !plain.lines?.[item.id], filled_by_wenlan: item.filled_by_wenlan ?? false }));
    const summary = plain.summary ?? (brief.last_session_summary.trim() ? readableBriefSummary(brief.last_session_summary.trim()) : null);
    if (!summary && active.length === 0) return null;
    return { summary, handed_off_at: brief.last_handoff_at ?? null, active };
  },
  get_profile: () => get("/api/profile"),
  get_profile_narrative: () => get("/api/profile/narrative"),
  list_spaces: () => listPreviewSpaces(),
  get_space: async (a) => (await listPreviewSpaces()).find(space => space.name === a.name) ?? null,
  get_skills_from_library_enabled: () =>
    get("/api/config").then((config) => config?.skills_from_library === true),
  get_weekly_rules_enabled: () =>
    get("/api/config").then((config) => config?.weekly_rules_enabled === true),
  list_space_rules_suggestions: () =>
    get("/api/skills/spaces/suggestions", AS_PERSON),
  accept_space_rules: (a) => {
    requireSourcePreview();
    return http("POST", `/api/skills/spaces/${enc(String(a.spaceId))}/accept${a.thisSpaceOnly === true ? "?this_space_only=true" : ""}`, undefined, AS_PERSON);
  },
  decline_space_rules: (a) => {
    requireSourcePreview();
    return http("POST", `/api/skills/spaces/${enc(String(a.spaceId))}/decline${a.thisSpaceOnly === true ? "?this_space_only=true" : ""}`, undefined, AS_PERSON);
  },
  refresh_skills: () => {
    requireSourcePreview();
    return http("POST", "/api/skills/refresh");
  },
  undo_space_rules: (a) => {
    requireSourcePreview();
    return http("POST", `/api/skills/spaces/${enc(String(a.spaceId))}/undo`, undefined, AS_PERSON);
  },
  list_skill_suggestions: () => get("/api/skills/suggestions?with_applied=true", AS_PERSON),
  apply_skill_suggestion: (a) => {
    requireSourcePreview();
    return http("POST", `/api/skills/suggestions/${enc(String(a.suggestionId))}/apply`, undefined, AS_PERSON);
  },
  dismiss_skill_suggestion: (a) => {
    requireSourcePreview();
    return http("POST", `/api/skills/suggestions/${enc(String(a.suggestionId))}/dismiss`, undefined, AS_PERSON);
  },
  undo_skill_suggestion: (a) => {
    requireSourcePreview();
    return http("POST", `/api/skills/suggestions/${enc(String(a.suggestionId))}/undo`, undefined, AS_PERSON);
  },
  get_rules_delivery: () => get("/api/skills/delivery", AS_PERSON),
  rules_setup_status: () => get("/api/rules/setup/status", AS_PERSON),
  // Adoption verifies the desktop's canonical local tool home against the daemon.
  rules_setup_adopt_preview: async () => { throw unsupportedWebCommand("rules_setup_adopt_preview"); },
  rules_setup_adopt: async () => { throw unsupportedWebCommand("rules_setup_adopt"); },
  rules_setup_undo_bring_in: (a) => post(`/api/rules/personal/history/${enc(String(a.previousVersion))}/undo-bring-in`, {}, AS_PERSON),
  rules_setup_use_shared_again_preview: async () => { throw unsupportedWebCommand("rules_setup_use_shared_again_preview"); },
  rules_setup_use_shared_again: async () => { throw unsupportedWebCommand("rules_setup_use_shared_again"); },
  rules_setup_restore: () => post("/api/rules/setup/restore", {}, AS_PERSON),
  rules_setup_sync: () => post("/api/rules/setup/sync", {}, AS_PERSON),
  rules_setup_skill_updates: () => post("/api/rules/setup/skill-updates", {}, AS_PERSON),
  rules_setup_review_list: () => get("/api/rules/setup/review?with_also=true", AS_PERSON),
  rules_setup_personal_overview: () => get("/api/rules/personal/overview", AS_PERSON),
  rules_setup_held_skills: () => get("/api/rules/personal/skills", AS_PERSON),
  rules_setup_share_skill: (a) => post("/api/skills/registry/share", { name: a.name }, AS_PERSON),
  rules_setup_undo_share_skill: (a) => post("/api/skills/registry/share/undo", { name: a.name }, AS_PERSON),
  rules_setup_dismiss_share_skill: (a) => post("/api/skills/registry/share/dismiss", { name: a.name }, AS_PERSON),
  rules_setup_skill_review: (a) => post("/api/skills/registry/review", a.request, AS_PERSON),
  rules_setup_settings_apply: (a) => post("/api/rules/setup/settings/apply", { token: a.token }, AS_PERSON),
  rules_setup_dismiss_update: (a) => post("/api/rules/setup/review/dismiss-update", { id: a.id }, AS_PERSON),
  rules_setup_update_plan: (a) => post("/api/rules/setup/review/update-plan", { id: a.id }, AS_PERSON),
  rules_setup_take_update: (a) => post("/api/rules/setup/review/take-update", { id: a.id, token: a.token }, AS_PERSON),
  rules_applied_undo: (a) => post(`/api/rules/personal/applied/${enc(String(a.id))}/undo`, {}, AS_PERSON),
  rules_setup_undo_update: (a) => post("/api/rules/setup/review/undo-update", { id: a.id }, AS_PERSON),
  rules_setup_read_held_skill: (a) => post("/api/rules/personal/skills/read", a.file ? { name: a.name, file: a.file } : { name: a.name }, AS_PERSON),
  // One personal-rule plan, applied only as the person (the daemon checks it).
  rules_setup_apply_personal_plan: (a) => post("/api/rules/personal/apply", { plan_id: a.planId, with_also: a.withAlso === true, ...(a.expectedPlan ? { expected_plan: a.expectedPlan } : {}) }, AS_PERSON),
  // The person declines the one-time move of page rules; nothing is moved.
  rules_setup_decline_page_merge: (a) => post("/api/rules/personal/merge-pages", { plan_id: a.planId }, AS_PERSON),
  rules_setup_review_preview: (a) => post("/api/rules/setup/review/preview", a.decision, AS_PERSON),
  rules_setup_review: (a) => post("/api/rules/setup/review", a.decision, AS_PERSON),
  get_space_rules: (a) => get(`/api/skills/rules${qs({ space: a.space })}`, AS_PERSON),
  list_skill_borrow_records: (a) =>
    get(`/api/skills/record${qs({ space: a.space })}`),
  // The person pressed Remove on a saved rule (UX-SKILL-14): no quoted
  // words, the press is the ask.
  remove_saved_rule: (a) => {
    requireSourcePreview();
    return daemonSentence(() => post(`/api/skills/rules/${enc(String(a.id))}/remove`, { person_asked: "" }, AS_PERSON));
  },
  // Skills from skills.sh (UX-SKILL-12, UX-SKILL-13). Reading is open;
  // installing, taking in and removing go as the person, and the daemon
  // refuses them from a team member or while it listens beyond this computer.
  skills_search: (a) => daemonSentence(() => get(`/api/skills/registry/search${qs({ q: a.query })}`)),
  skills_preview: (a) => daemonSentence(() => get(`/api/skills/registry/preview${qs({ source: a.source, skillId: a.skillId })}`)),
  skills_installed: () => get("/api/skills/registry/installed").then((r) => r?.skills ?? []),
  skills_scan_local: () => get("/api/skills/registry/local").then((r) => r?.skills ?? []),
  // The daemon has no route that looks for an author's new version.
  skills_refresh: async () => [],
  skills_import_local: (a) => {
    requireSourcePreview();
    return daemonSentence(() => post("/api/skills/registry/import", { names: a.names }, AS_PERSON));
  },
  skills_install: (a) => {
    requireSourcePreview();
    return daemonSentence(() => post("/api/skills/registry/install", {
      source: a.source, skillId: a.skillId, commit: a.commit, repoPath: a.repoPath, scope: a.scope,
    }, AS_PERSON));
  },
  skills_remove: (a) => {
    requireSourcePreview();
    return daemonSentence(() => post("/api/skills/registry/remove", { name: a.name, ...(a.tool ? { tool: a.tool } : {}), shared: a.shared === true, ...(Array.isArray(a.expectedFolders) ? { expectedFolders: a.expectedFolders } : {}) }, AS_PERSON));
  },
  skills_remove_preview: (a) => {
    requireSourcePreview();
    return daemonSentence(() => post("/api/skills/registry/remove/preview", { name: a.name, ...(a.tool ? { tool: a.tool } : {}) }, AS_PERSON));
  },
  create_space: (a) => { requireSourcePreview(); return post("/api/spaces", { name: a.name, description: a.description }); },
  delete_space: (a) => http("DELETE", `/api/spaces/${encodeURIComponent(a.name)}`, undefined, AS_PERSON).then(() => undefined),
  confirm_space: (a) => post(`/api/spaces/${encodeURIComponent(a.name)}/confirm`, {}).then(() => undefined),
  get_about_you: () => get("/api/about-you", AS_PERSON),
  save_about_you: (a) => saveTyped("PUT", "/api/about-you", { text: a.text, base: a.base, id: a.id }, AS_PERSON),
  undo_about_you: (a) => post("/api/about-you/undo", { id: a.id }, AS_PERSON),
  get_sidebar_order: () => get("/api/sidebar/order"),
  set_sidebar_order: (a) => put("/api/sidebar/order", a.order),
  reorder_space: (a) => post("/api/spaces/reorder", { name: a.name, new_order: a.newOrder }).then(() => undefined),
  toggle_space_starred: async (a) => Boolean((await post(`/api/spaces/${encodeURIComponent(a.name)}/star`, {})).starred),
  patch_document_tag: (a) => { requireSourcePreview(); return post(`/api/documents/${enc(a.sourceId)}/tags`, { source: a.source, tag: a.tag, action: a.action }); },
  // Mirrors the app's list_working_on: active Brief items across kept Spaces.
  list_working_on: async () => {
    const spaces = (await listPreviewSpaces()).filter((space) => space.suggested !== true);
    const items: Record<string, unknown>[] = [];
    for (const space of spaces) {
      const response = await post("/api/brief", { space: space.name }).catch(() => null);
      const brief = response?.brief;
      for (const item of Array.isArray(brief?.active) ? brief.active : []) {
        items.push({ space: brief.space, id: item.id, text: item.text, added_at: item.added_at });
      }
    }
    return items.sort((a, b) => Number(b.added_at) - Number(a.added_at) || String(a.id).localeCompare(String(b.id)));
  },
  // Things (一件事). An older daemon without the route has none yet, so home
  // falls back to Brief items.
  list_things: () => get("/api/things").then((r) => r?.things ?? []).catch(() => []),
  list_thing_night_points: () => get("/api/things/points").then((r) => r?.things ?? []).catch(() => []),
  get_thing: (a) => get(`/api/things/${enc(String(a?.id ?? ""))}`, AS_PERSON),
  get_thing_map: (a) => get(`/api/things/${enc(String(a?.id ?? ""))}/map`),
  // Conversation words (UX-FIND-1/2). An older daemon has no route: no hits.
  search_conversations: (a) =>
    get(`/api/conversations/search?q=${enc(String(a?.query ?? ""))}&limit=${Number(a?.limit ?? 5)}`, AS_PERSON)
      .then((r) => r?.hits ?? []).catch(() => []),
  get_conversation_lines: (a) => get(`/api/sessions/${enc(String(a?.sessionId ?? ""))}/lines`, AS_PERSON),
  get_memory_said: (a) => get(`/api/memories/${enc(String(a?.sourceId ?? ""))}/said`, AS_PERSON),
  rename_thing: (a) =>
    patch(`/api/things/${enc(String(a?.id ?? ""))}`, { title: a?.title }, AS_PERSON),
  hide_thing: (a) => post(`/api/things/${enc(String(a?.id ?? ""))}/hide`, {}, AS_PERSON),
  answer_thing_merge: (a) =>
    post(`/api/things/${enc(String(a?.id ?? ""))}/${a?.merge ? "merge" : "keep-apart"}`, {
      other_thing_id: a?.otherId,
    }, AS_PERSON),
  undo_thing_dream: (a) =>
    post(`/api/things/${enc(String(a?.id ?? ""))}/dream/undo`, {}, AS_PERSON),
  undo_nights: (a) =>
    post("/api/things/nights/undo", { since: Number(a?.since ?? 0) }, AS_PERSON),
  undo_thing_tidy: (a) =>
    post(`/api/things/${enc(String(a?.id ?? ""))}/tidy/${enc(String(a?.memoryId ?? ""))}/undo`, {}, AS_PERSON),
  get_old_memory_pass: () => get("/api/things/old-pass").then((r) => r?.pass ?? null),
  undo_old_memory_pass: () => post("/api/things/old-pass/undo", {}, AS_PERSON).then((r) => r?.pass ?? null),
  get_ai_memory_import: () => get("/api/import/ai-memory"),
  start_ai_memory_import: () => post("/api/import/ai-memory", {}, AS_PERSON),
  stop_ai_memory_import: () => post("/api/import/ai-memory/undo", {}, AS_PERSON),
  undo_ai_memory_tool: (a) => post("/api/import/ai-memory/undo-tool", { tool: a.tool }, AS_PERSON),
  follow_ai_memory_tool: (a) => post("/api/import/ai-memory/follow-tool", { tool: a.tool }, AS_PERSON),
  tell_ai_memory_import: () => post("/api/import/ai-memory/told", {}),
  answer_thing_map_proposal: (a) => post(`/api/things/${enc(String(a?.id ?? ""))}/map/ops`, {
    expected_revision: Number(a?.revision ?? 0),
    ops: [{ op: a?.accept ? "accept" : "reject", proposal_id: String(a?.proposalId ?? "") }],
  }, AS_PERSON),
  move_session_thing: (a) => post(`/api/sessions/${enc(String(a?.sessionId ?? ""))}/things/move`, {
    from_thing_id: a?.fromThingId,
    ...(a?.toThingId == null ? {} : { to_thing_id: a.toThingId }),
    ...(a?.newTitle == null ? {} : { new_title: a.newTitle }),
  }, AS_PERSON),
  // A Space bound to a git repository. The daemon runs git and gh itself, so
  // the preview passes these straight through.
  get_repo_wiki: (a) => get(`/api/spaces/${enc(String(a?.space ?? ""))}/wiki/repo`),
  suggest_repo_wiki: (a) => get(`/api/spaces/${enc(String(a?.space ?? ""))}/wiki/suggest`),
  bind_repo_wiki: (a) => put(`/api/spaces/${enc(String(a?.space ?? ""))}/wiki/repo`, {
    repo_root: a?.repoRoot,
    ...(a?.folder == null ? {} : { folder: a.folder }),
    ...(a?.daily == null ? {} : { daily: a.daily }),
  }),
  unbind_repo_wiki: (a) => del(`/api/spaces/${enc(String(a?.space ?? ""))}/wiki/repo`).then(() => null),
  publish_repo_wiki: (a) => post(`/api/spaces/${enc(String(a?.space ?? ""))}/wiki/publish`),
  dismiss_repo_doc_fix: (a) => post(`/api/spaces/${enc(String(a?.space ?? ""))}/wiki/docs`, {
    action: "dismiss",
    id: a?.id,
  }),
  get_repo_wiki_github: (a) => get(`/api/spaces/${enc(String(a?.space ?? ""))}/wiki/github`),
  setup_repo_wiki_github: (a) => post(`/api/spaces/${enc(String(a?.space ?? ""))}/wiki/github`, a?.request),
  update_space: async (a) => {
    const name = normalizedSpace(a?.name);
    const newName = normalizedSpace(a?.newName);
    if (!name || !newName) throw new Error("A Space name is required");
    if (isWebBuild()) {
      return http("PUT", `/api/spaces/${enc(name)}`, {
        new_name: newName,
        description: typeof a?.description === "string" ? a.description : null,
      }, AS_PERSON);
    }
    const spaces = await listPreviewSpaces();
    const current = spaces.find((space) => space.name === name);
    if (!current) throw new Error(`Space ${JSON.stringify(name)} is not registered`);
    if (name !== newName && spaces.some((space) => space.name === newName)) {
      throw new Error(`Space ${JSON.stringify(newName)} already exists`);
    }

    const updated = {
      ...current,
      name: newName,
      description: typeof a?.description === "string"
        ? a.description
        : null,
    };
    if (name !== newName) {
      PREVIEW_REMOVED_SPACE_NAMES.add(name);
      PREVIEW_SPACE_OVERRIDES.delete(name);
      for (const [id, page] of PREVIEW_AUTHORED_PAGES) {
        if (page.space !== name && page.domain !== name) continue;
        const draft = page.status === "draft";
        PREVIEW_AUTHORED_PAGES.set(id, {
          ...page,
          space: page.space === name ? newName : page.space,
          domain: page.domain === name ? newName : page.domain,
          version: draft ? Number(page.version) + 1 : page.version,
          last_modified: draft
            ? nextPreviewTimestamp(page.last_modified)
            : page.last_modified,
        });
      }
    }
    PREVIEW_SPACE_OVERRIDES.set(newName, updated);
    return { ...updated };
  },
  get_capture_stats: () => get("/api/capture-stats").then((r) => r.stats ?? r),
  // TagData shape: the UI reads both r.tags and r.document_tags — no unwrap.
  list_all_tags: () => get("/api/tags"),
  list_agents: () => get("/api/agents"),
  list_agent_activity: (a) => {
    // Each Space name is encoded on its own so the daemon splits on the literal commas.
    const spaces = Array.isArray(a?.spaces) ? `&spaces=${a.spaces.map(enc).join(",")}` : "";
    return get(`/api/activities${qs({ limit: a?.limit ?? 50, changes_only: a?.changesOnly ? "true" : undefined, reads_only: a?.readsOnly ? "true" : undefined })}${spaces}`)
      // An older daemon ignores `spaces` and lists the whole library: show none.
      .then((r) => (spaces && !Array.isArray(r?.spaces) ? [] : r.activities ?? r));
  },
  list_activities: (a) =>
    get(`/api/activities${qs({ limit: a?.limit ?? 50 })}`).then((r) => r.activities ?? r),
  list_recent_retrievals: (a) => get(`/api/retrievals/recent${qs({ limit: a?.limit ?? 20 })}`),
  list_pending_revisions: (a) =>
    get(`/api/memory/pending-revisions${qs({ limit: a?.limit })}`).then((r) => r.revisions ?? r),
  get_pending_contradictions: () =>
    get("/api/memory/contradictions").then((r) => r.contradictions ?? r),
  get_nurture_cards_cmd: () => get("/api/memory/nurture").then((r) => r.cards ?? r),
  list_refinements: a => get(`/api/refinery/queue${qs({include_found:a?.includeFound ? "true" : undefined})}`),
  // Review-only pass: POST /api/distill with an empty body never creates pages.
  distill_review: () => post("/api/distill", {}),
  list_new_material: () => get("/api/steep/new?limit=200"),
  list_set_aside_material: () => get("/api/steep/new/set-aside"),
  release_set_aside_material: (a) => post("/api/steep/new/set-aside/release", { item_ids: a?.itemIds ?? [] }),
  accept_pending_revision: (a) =>
    http("POST", `/api/memory/revision/${enc(a.sourceId)}/accept`, a.edit, AS_PERSON),
  dismiss_pending_revision: (a) =>
    post(`/api/memory/revision/${enc(a.sourceId)}/dismiss`, undefined, AS_PERSON),
  accept_refinement: (a) => post(`/api/refinery/queue/${enc(a.id)}/accept`),
  reject_refinement: (a) => post(`/api/refinery/queue/${enc(a.id)}/reject`),
  list_decisions_cmd: () => get("/api/decisions?limit=200").then((r) => r.decisions ?? r),
  list_decision_domains_cmd: () => get("/api/decisions/domains").then((r) => r.domains ?? r),
  pin_memory: (a) => post(`/api/memory/${enc(a.sourceId)}/pin`),
  unpin_memory: (a) => post(`/api/memory/${enc(a.sourceId)}/unpin`),
  // The person's own click: a preference is confirmed by them, not a tool.
  confirm_memory: (a) => post(`/api/memory/confirm/${enc(a.sourceId)}`, { confirmed: true }, AS_PERSON),
  // The wizard's runtime row stores a probe memory, reads it straight back,
  // then deletes it — proving the write path exists for the row to render at
  // all. This USED to proxy to the real daemon on the theory that "the
  // wizard deletes its own probe immediately, so it's harmless" — but the
  // delete is best-effort (and, before this fix, silently swallowed on
  // failure), so a slow/failed cleanup left a REAL "Wenlan setup check"
  // memory behind in the maintainer's own knowledge base. Seven leaked in
  // this way. Same precedent as `add_source` below: synthesize a probe
  // (PREVIEW_PROBES, above) instead of writing anything real. See
  // get_memory_detail and delete_memory above/below for the other two legs
  // of this same round trip.
  store_memory: (a) => {
    const req = (a.req ?? {}) as { content?: string; source_agent?: string };
    const sourceId = `preview-probe-${previewProbeSeq++}`;
    const memory = {
      source_id: sourceId,
      title: (req.content ?? "Preview probe memory").slice(0, 60),
      content: req.content ?? "",
      summary: null,
      memory_type: null,
      domain: null,
      source_agent: req.source_agent ?? null,
      confidence: null,
      confirmed: false,
      pinned: false,
      supersedes: null,
      last_modified: Date.now(),
      chunk_count: 0,
    };
    PREVIEW_PROBES.set(sourceId, memory);
    return Promise.resolve({ source_id: sourceId, enrichment: "not_needed", hint: "" });
  },
  delete_memory: (a) => {
    const sourceId = a.sourceId as string;
    if (PREVIEW_PROBES.has(sourceId)) {
      PREVIEW_PROBES.delete(sourceId);
      return Promise.resolve({ deleted: true });
    }
    return http(
      "DELETE",
      `/api/memory/delete/${enc(sourceId)}${a.permanent === false ? "" : "?permanent=true"}`,
      undefined,
      AS_PERSON,
    ).then((reply) => {
      if (a.permanent === false && !(reply?.deleted && reply?.restorable)) {
        throw new Error("Could not forget this memory.");
      }
      return reply;
    });
  },
  restore_memory: (a) =>
    post(`/api/memory/restore/${enc(a.sourceId)}`, {}, AS_PERSON).then((reply) => {
      if (!reply?.restored) throw new Error("Could not restore this memory.");
    }),
  update_memory_cmd: (a) =>
    saveTyped("PUT", `/api/memory/${enc(a.sourceId)}/update`, {
      content: a.content, expected_content: a.expectedContent, confirmed: a.confirmed,
    }, AS_PERSON),
  get_activity: () => get("/api/activity"),
  list_onboarding_milestones: () =>
    get("/api/onboarding/milestones").then((r) => r.milestones ?? r),

  // --- setup wizard: import row (RegisteredSource / SyncStats shapes,
  // app/ui/lib/tauri.ts) — synthesized rather than proxied to the real daemon,
  // since a preview click-through must not register a real source or ingest
  // real files into the maintainer's local database. ---
  add_source: (a) =>
    Promise.resolve({
      id: `preview-source-${enc(a.path)}`,
      source_type: a.sourceType,
      path: a.path,
      status: a.followChanges === false ? "Paused" : "Active",
      last_sync: null,
      file_count: 0,
      memory_count: 0,
    }),
  set_source_follow_changes: (a) =>
    Promise.resolve({
      id: a.id,
      source_type: "directory",
      path: "",
      status: a.followChanges ? "Active" : "Paused",
      last_sync: null,
      file_count: 0,
      memory_count: 0,
    }),
  sync_registered_source: (a) =>
    sourcePreviewEnabled() && String(a?.id).startsWith("zotero-") ? post(`/api/sources/${enc(a.id)}/sync`) : Promise.resolve({
      files_found: 12,
      ingested: 12,
      skipped: 0,
      errors: 0,
    }),

  // --- setup wizard: on-device model row (OnDeviceModelResponse shape,
  // app/ui/lib/tauri.ts). Dynamic, not a DEFAULTS literal: the download-progress
  // state below has to be visible through here for the ramp to render at all
  // — see MODEL_DOWNLOAD_DURATION_MS above. ---
  download_on_device_model: async (a) => {
    downloadStartedAt = Date.now();
    downloadingModelId = String(a.modelId);
    await new Promise((resolve) => setTimeout(resolve, MODEL_DOWNLOAD_DURATION_MS));
  },
  get_on_device_model: async () => {
    const complete = downloadComplete();
    // With `?inuse=` only that model is on disk; otherwise every model reads as
    // cached, as the setup wizard's download-ramp review expects.
    const cachedFor = (id: string) =>
      id === downloadingModelId ? complete : PREVIEW_IN_USE_MODEL ? id === PREVIEW_IN_USE_MODEL : true;
    // Mirrors crates/wenlan-core/src/on_device_models.rs (MODELS plus the
    // fit / shortlist rules) for PREVIEW_TOTAL_RAM_GB.
    const catalog = [
      { id: "qwen3-4b", display_name: "Qwen 3 4B", param_count: "4B", ram_required_gb: 3, file_size_gb: 2.5 },
      { id: "gemma4-e4b", display_name: "Gemma 4 E4B", param_count: "4B", ram_required_gb: 6, file_size_gb: 5.0 },
      { id: "qwen3.5-9b", display_name: "Qwen 3.5 9B", param_count: "9B", ram_required_gb: 6, file_size_gb: 5.5 },
      { id: "gemma4-12b", display_name: "Gemma 4 12B", param_count: "12B", ram_required_gb: 9, file_size_gb: 7.1 },
      { id: "qwen3.8-27b", display_name: "Qwen 3.8 27B", param_count: "27B", ram_required_gb: 19, file_size_gb: 16.5 },
      { id: "gemma4-31b", display_name: "Gemma 4 31B", param_count: "31B", ram_required_gb: 21, file_size_gb: 18.3 },
      { id: "qwen3.6-35b-a3b", display_name: "Qwen 3.6 35B-A3B", param_count: "35B", ram_required_gb: 24, file_size_gb: 22.1 },
    ];
    const ram = PREVIEW_TOTAL_RAM_GB;
    const fits = (m: (typeof catalog)[number]) => m.ram_required_gb <= ram * 0.8;
    // A Mac (unified memory, plenty of disk): the three largest that fit.
    const shortlist = new Set(catalog.filter(fits).slice(-3).map((m) => m.id));
    return {
      loaded: complete ? downloadingModelId : PREVIEW_IN_USE_MODEL,
      selected: downloadingModelId ?? PREVIEW_IN_USE_MODEL,
      total_ram_gb: ram,
      models: catalog.map((m) => ({
        ...m,
        cached: cachedFor(m.id),
        fits: fits(m),
        may_be_slow: false,
        no_disk_space: false,
        shortlisted: shortlist.has(m.id),
      })),
    };
  },
  // The byte count an in-flight hf-hub download has written so far (stats
  // `~/.cache/huggingface/hub/models--*/blobs/<etag>.part`), or null when
  // nothing is downloading. Ramps so a progress bar has something to show;
  // reaches the cap right around when the download above resolves.
  on_device_model_download_bytes: async () => {
    if (downloadStartedAt === null) return null;
    const elapsedSeconds = (Date.now() - downloadStartedAt) / 1000;
    return Math.min(elapsedSeconds * 100e6, MODEL_BLOB_BYTES);
  },
  // Feature detection against the real daemon: the live 0.13.2 daemon has no
  // routing endpoint and 404s, which maps to null (LEGACY mode) — exactly what
  // WenlanClient::get_resolved_routing does. A newer daemon returns the object.
  get_resolved_routing: async () => {
    try {
      return await get("/api/config/routing");
    } catch (e) {
      if (e instanceof HttpError && e.status === 404) return null;
      throw e;
    }
  },
  set_source_pin: (a) =>
    put("/api/config", {
      ...(a?.everydaySource != null ? { everyday_source: a.everydaySource } : {}),
      ...(a?.synthesisSource != null ? { synthesis_source: a.synthesisSource } : {}),
    }).then(() => undefined),
  get_background_ai_enabled: async () => {
    const value = (await get("/api/config")).background_ai_enabled;
    if (value == null) return true; // Legacy daemon behavior matches Tauri.
    if (typeof value !== "boolean") throw new Error("Invalid background AI setting");
    return value;
  },
  get_pages_in_chat: async () => {
    const value = (await get("/api/config")).pages_in_chat;
    return typeof value === "boolean" ? value : null;
  },
  set_pages_in_chat: async (a) => {
    if (typeof a?.on !== "boolean") throw new Error("Invalid pages in chat setting");
    const updated = await put("/api/config", { pages_in_chat: a.on });
    if (updated?.pages_in_chat !== a.on) throw new Error("The daemon does not support this setting yet");
  },
  get_pages_in_chat_beside_model: async () => {
    const value = (await get("/api/config")).pages_in_chat_beside_model;
    return typeof value === "boolean" ? value : null;
  },
  set_pages_in_chat_beside_model: async (a) => {
    if (typeof a?.on !== "boolean") throw new Error("Invalid pages in chat setting");
    const updated = await put("/api/config", { pages_in_chat_beside_model: a.on });
    if (updated?.pages_in_chat_beside_model !== a.on) throw new Error("The daemon does not support this setting yet");
  },
  get_space_folders: async () => {
    const value = (await get("/api/config")).space_folders;
    return typeof value === "boolean" ? value : null;
  },
  set_skills_from_library: async (a) => {
    if (typeof a?.on !== "boolean") throw new Error("Invalid how-I-work setting");
    const updated = await put("/api/config", { skills_from_library: a.on });
    if (updated?.skills_from_library !== a.on) throw new Error("The daemon does not support the how-I-work setting yet");
  },
  set_weekly_rules: async (a) => {
    if (typeof a?.on !== "boolean") throw new Error("Invalid weekly rules setting");
    const updated = await put("/api/config", { weekly_rules_enabled: a.on });
    if (updated?.weekly_rules_enabled !== a.on) throw new Error("The daemon does not support the weekly rules setting yet");
  },
  set_space_folders: async (a) => {
    if (typeof a?.on !== "boolean") throw new Error("Invalid Space folders setting");
    const updated = await put("/api/config", { space_folders: a.on });
    if (updated?.space_folders !== a.on) throw new Error("The daemon does not support Space folders yet");
  },
  set_ui_language: (a) => put("/api/config", { ui_language: String(a?.language ?? "") }).then(() => undefined),
  set_background_ai_enabled: async (a) => {
    if (typeof a?.enabled !== "boolean") throw new Error("Invalid background AI setting");
    const updated = await put("/api/config", { background_ai_enabled: a.enabled });
    if (updated?.background_ai_enabled !== a.enabled) {
      throw new Error("The daemon does not support the background AI setting yet");
    }
  },
};

// App-local commands (no daemon route) → static defaults that route the UI
// to the main screen and render panels empty rather than crashing.
export const DEFAULTS: Record<string, unknown> = {
  // Adding files copies them into the app's uploads folder; preview has none,
  // so a pick adds nothing and no document offers to delete its file.
  upload_source_files: { added: [], already: [], skipped: [], chatExports: [] },
  uploads_folder: "",
  delete_uploaded_file: null,
  disconnect_client: null,
  should_show_wizard: false,
  local_setup_completed: false,
  // Preview has no native LaunchAgent preflight. Its local app startup is
  // ready, so keep the dedicated native repair state out of this surface.
  get_startup_preflight_status: "ready",
  get_setup_completed: true,
  // Telemetry is not exercised by the fixture harness. Keep its response
  // shaped like the daemon contract while remaining unavailable rather than
  // implying that preview can collect or send usage data.
  get_telemetry_status: { enabled: false, available: false, pending_operations: 0 },
  set_telemetry_enabled: { enabled: false, available: false, pending_operations: 0 },
  get_open_in: null,
  // Only the desktop app holds global shortcuts.
  global_shortcut_status: { active: [], unavailable: [] },
  set_open_in: null,
  // Shapes below mirror app/ui/lib/tauri.ts exactly. A stub that returns null or the
  // wrong keys where the Rust command returns a struct doesn't just render empty —
  // it white-screens the step (RemoteAccessPanel reads status.status unguarded).
  set_traffic_lights_visible: null,
  set_editor_composing: null,
  // No wenlan://pair link can reach a browser preview.
  take_remote_pairing_link: null,
  // Nor a wenlan://page or wenlan://memory link.
  take_open_link: null,
  // Web access never runs in a browser preview, so it cannot stop on its own.
  take_remote_access_notice: null,
  set_setup_completed: null,
  is_run_at_login_enabled: false,
  list_watch_paths: [],
  list_sources: [],
  list_registered_sources: [],
  list_unreadable_files: [],
  list_pending_imports: [],
  get_index_status: {
    indexing: false,
    total_chunks: 0,
    watched_paths: 0,
    last_indexed: null,
  },
  get_api_key: null,
  get_model_choice: [null, null],
  get_external_llm: [null, null],
  get_system_info: null,
  get_remote_access_status: { status: "off" },
  // No relay profile exists in a browser preview (the native-only mutations
  // are explicit errors in HANDLERS above); null is the real contract
  // (tauri.ts types this `RemoteAccessProfile | null`), so the panel renders
  // its off state instead of a fabricated profile.
  get_remote_access_profile: null,
  // Unreachable while status is off and no credential is issued, and there is
  // no relay to page through here; the empty RemoteGrantPage keeps the shape
  // without claiming any grant was read.
  list_remote_grants: { items: [], cursor: null },
  // A deterministic spread of installed plugin clients, configured raw
  // entries, a repair row, detected clients, and one absent client so the
  // Connections layout can be pixel-reviewed without the maintainer's daemon.
  detect_mcp_clients_cmd: [
    { name: "Claude Code", client_type: "claude_code", config_path: "~/.claude.json", detected: YES, already_configured: YES, has_raw_entry: NO, has_raw_duplicate: NO, has_plugin: YES },
    { name: "ChatGPT / Codex", client_type: "codex_cli", config_path: "~/.codex/config.toml", detected: YES, already_configured: YES, has_raw_entry: NO, has_raw_duplicate: NO, has_plugin: YES },
    { name: "Kimi", client_type: "kimi_desktop", config_path: "~/Library/Application Support/kimi-desktop/daimon-share/daimon/runtime/kimi-code/home/mcp.json", detected: YES, already_configured: YES, has_raw_entry: YES, has_raw_duplicate: NO, has_plugin: NO, entry_health: { kind: "needs_repair", reason: "command_not_preferred", detail: "preview-only non-preferred command" } },
    { name: "Cursor", client_type: "cursor", config_path: "~/.cursor/mcp.json", detected: YES, already_configured: YES, has_raw_entry: YES, has_raw_duplicate: NO, has_plugin: NO },
    { name: "Claude Desktop", client_type: "claude_desktop", config_path: "~/Library/Application Support/Claude/claude_desktop_config.json", detected: YES, already_configured: YES, has_raw_entry: YES, has_raw_duplicate: NO, has_plugin: NO },
    { name: "OpenCode", client_type: "opencode", config_path: "~/.config/opencode/opencode.json", detected: YES, already_configured: YES, has_raw_entry: YES, has_raw_duplicate: NO, has_plugin: NO },
    { name: "Gemini CLI", client_type: "gemini_cli", config_path: "~/.gemini/settings.json", detected: YES, already_configured: YES, has_raw_entry: YES, has_raw_duplicate: NO, has_plugin: NO },
    { name: "Kimi Code", client_type: "kimi_code", config_path: "~/.kimi-code/mcp.json", detected: YES, already_configured: NO, has_raw_entry: NO, has_raw_duplicate: NO, has_plugin: NO },
    { name: "GitHub Copilot CLI", client_type: "copilot_cli", config_path: "~/.copilot/mcp-config.json", detected: YES, already_configured: NO, has_raw_entry: NO, has_raw_duplicate: NO, has_plugin: NO },
    { name: "VS Code", client_type: "vscode", config_path: "~/Library/Application Support/Code/User/mcp.json", detected: YES, already_configured: NO, has_raw_entry: NO, has_raw_duplicate: NO, has_plugin: NO },
    { name: "Antigravity", client_type: "antigravity", config_path: "~/.gemini/config/mcp_config.json", detected: YES, already_configured: NO, has_raw_entry: NO, has_raw_duplicate: NO, has_plugin: NO },
    { name: "Muse Code", client_type: "muse_code", config_path: "~/.config/muse/settings.json", detected: YES, already_configured: NO, has_raw_entry: NO, has_raw_duplicate: NO, has_plugin: NO },
    { name: "Kiro", client_type: "kiro", config_path: "~/.kiro/settings/mcp.json", detected: YES, already_configured: NO, has_raw_entry: NO, has_raw_duplicate: NO, has_plugin: NO },
    { name: "Windsurf", client_type: "windsurf", config_path: "~/.codeium/windsurf/mcp_config.json", detected: NO, already_configured: NO, has_raw_entry: NO, has_raw_duplicate: NO, has_plugin: NO },
  ],
  // WireState (app/ui/lib/tauri.ts) — the "setting up" step's daemon row reads
  // `wire.daemon.reachable` unguarded (app/src/wire_state.rs never returns
  // null, so the frontend never null-checks it either); a stub that omits
  // the field crashes the step instead of rendering it. `mcp_binary` and
  // `clients` mirror a resolved five-client diagnostic sample: an installed
  // binary (plus the rest of app/src/mcp_config.rs's candidate trail, missing
  // paths included per wire_state.rs's own docs), routed the way
  // app/src/wire_state.rs's `route_for` actually routes them
  // (`claude_code`/`codex_cli` always to "plugin", the rest to "config"
  // unless already configured).
  wire_state: {
    daemon: {
      base_url: "http://127.0.0.1:7878",
      reachable: true,
      version: "0.12.0",
      error: null,
    },
    mcp_binary: {
      command: "/Users/preview/.wenlan/bin/wenlan-mcp",
      args: [],
      candidates: [
        { path: "/Users/preview/.wenlan/bin/wenlan-mcp", state: { kind: "file" }, source: "installed" },
        { path: "/Applications/Wenlan.app/Contents/MacOS/wenlan-mcp", state: { kind: "absent" }, source: "bundled" },
        { path: "/Users/preview/.cargo/bin/wenlan-mcp", state: { kind: "absent" }, source: "cargo" },
      ],
    },
    clients: [
      // Cursor carries the raw+raw duplicate (both wenlan and legacy origin,
      // no plugin path) — verbatim the real ~/.cursor/mcp.json shape on this
      // machine, so the Diagnostics "remove the old entry" warnbox is
      // pixel-reviewable in preview.
      { client_type: "cursor", name: "Cursor", detected: YES, config_path: "~/.cursor/mcp.json", has_raw_entry: YES, has_raw_duplicate: YES, has_plugin: NO, route: "config" },
      { client_type: "claude_desktop", name: "Claude Desktop", detected: YES, config_path: "~/Library/Application Support/Claude/claude_desktop_config.json", has_raw_entry: NO, has_raw_duplicate: NO, has_plugin: NO, route: "config" },
      { client_type: "gemini_cli", name: "Gemini CLI", detected: YES, config_path: "~/.gemini/settings.json", has_raw_entry: NO, has_raw_duplicate: NO, has_plugin: NO, route: "config" },
      { client_type: "codex_cli", name: "ChatGPT / Codex", detected: YES, config_path: "~/.codex/config.toml", has_raw_entry: NO, has_raw_duplicate: NO, has_plugin: YES, route: "plugin" },
      { client_type: "claude_code", name: "Claude Code", detected: YES, config_path: "~/.claude.json", has_raw_entry: NO, has_raw_duplicate: NO, has_plugin: NO, route: "plugin" },
    ],
  },
  get_wenlan_mcp_entry: null,
  get_avatar_data_url: null,
  get_session_snapshots: [],
  get_skip_apps: [],
  get_skip_title_patterns: [],
  suggest_tags: [],
  record_page_editor_diagnostic: null,
  // Both review commands are fixtures rather than daemon reads. Readiness was
  // briefly a live `/api/status` call, which made the Review action's state in
  // preview depend on whether the developer happened to have a current daemon
  // running — so the surface designers look at changed shape under them for
  // reasons that had nothing to do with the design. Submitting is a fixture for
  // the stronger reason that it cannot be done truthfully here at all: a real
  // review needs a minted capability, and preview has no Tauri backend to mint
  // one. Nothing is submitted; this is the success affordance, not a success.
  page_review_supported: "ready",
  review_page: { kind: "applied", reviewed_page_version: 1 },
  acknowledge_guarded_quit_request: true,
  cancel_guarded_quit_request: true,
  quit_wenlan_full: null,
  // Preview's daemon is reachable (wire_state above), so a Start would find it up.
  start_daemon_sidecar: { status: "already_running" },
};

const PREVIEW_ONLY_HANDLERS = new Set([
  "add_source", "approve_remote_pairing", "attach_bytes_to_page",
  "attach_image_url_to_page", "configure_remote_access", "deny_remote_pairing",
  "import_theme_image", "inspect_remote_pairing", "lookup_remote_pairing",
  "open_themes_folder", "problem_report", "reconnect_remote_access",
  "renew_remote_access", "repair_apply", "repair_cancel", "repair_lint",
  "repair_operation_status", "repair_plan", "repair_plan_entries", "repair_prepare",
  "repair_prepare_current", "repair_prepare_operation", "repair_prepare_operation_cancel",
  "repair_prepare_operation_status", "repair_recovery", "repair_resume_runtime",
  "repair_validate_manifest", "repair_verify", "restart_daemon_to_move_pages",
  "reveal_shared_folder", "revoke_remote_grant", "set_source_follow_changes",
  "store_memory", "suggest_library_folder", "sync_registered_source",
  "team_firewall_allow",
]);

const NATIVE_ONLY_COMMANDS = new Set([
  "acknowledge_guarded_quit_request", "cancel_guarded_quit_request", "daemon_version_status",
  "dismiss_quick_capture", "get_startup_preflight_status", "is_run_at_login_enabled",
  "local_setup_completed", "open_quick_capture", "position_quick_capture",
  "quit_wenlan_full", "restart_daemon", "restart_daemon_to_move_pages", "set_editor_composing",
  "set_run_at_login", "set_traffic_lights_visible", "start_daemon_sidecar", "take_open_link",
  "take_remote_pairing_link", "active_theme_image", "add_source", "add_watch_path",
  "attach_file_to_page", "attach_image_url_to_page", "connect_source",
  "delete_uploaded_file", "detect_obsidian_vaults", "disconnect_source", "get_avatar_data_url",
  "get_index_status", "get_system_info", "import_chat_export", "import_theme_image",
  "list_external_models", "list_sources", "list_watch_paths", "open_file", "open_search_result",
  "open_themes_folder", "open_tool_with_prompt", "problem_report",
  "read_source_dir", "read_text_file", "reindex",
  "remove_avatar", "remove_watch_path", "reveal_shared_folder", "save_temp_file",
  "set_avatar", "set_source_follow_changes", "suggest_library_folder", "sync_source", "theme_image",
  "upload_source_files", "uploads_folder", "detect_mcp_clients_cmd", "disconnect_client",
  "get_wenlan_mcp_entry", "install_client_plugin", "install_client_skills", "remove_legacy_mcp_entry",
  // The daemon has no route for a skill's additions or its scope.
  "skills_set_additions", "skills_set_scope",
  "remove_raw_mcp_entry", "wire_state", "write_mcp_config", "approve_remote_pairing",
  "configure_remote_access", "deny_remote_pairing", "get_remote_access_profile",
  "get_remote_access_status", "inspect_remote_pairing", "list_remote_grants", "lookup_remote_pairing",
  "reconnect_remote_access", "renew_remote_access", "revoke_remote_grant", "take_remote_access_notice",
  "test_remote_mcp_connection", "toggle_remote_access", "page_review_supported", "review_page",
  "repair_apply", "repair_cancel", "repair_lint", "repair_operation_status", "repair_plan",
  "repair_plan_entries", "repair_prepare", "repair_prepare_current", "repair_prepare_operation",
  "repair_prepare_operation_cancel", "repair_prepare_operation_status", "repair_recovery",
  "repair_resume_runtime", "repair_validate_manifest", "repair_verify",
]);

/**
 * The owner's web build reaches the daemon for these, where preview keeps the
 * DEFAULTS fixture or simulation above: a preview click-through must not sync a
 * real source or change real consent, the owner's own web page must. Each one
 * mirrors the Tauri command in app/src (same arguments, same answer).
 */
const optional = (value: unknown) => (value === undefined ? null : value);
export const WEB_HANDLERS: Record<string, (a: any) => Promise<unknown>> = {
  // A browser has bytes, not paths: they go up as they are, and a page's
  // pictures come back from the daemon by the name the page gives them.
  attach_bytes_to_page: (a) =>
    daemonSentence(() => sendFile(`/api/attachments/upload${qs({ name: a.name })}`, new Blob([a.bytes]))),
  import_chat_export_file: async (a) => {
    // The daemon refuses it too, but closes the connection mid-send, which a
    // browser reports as a failed connection.
    if (a.file.size > MAX_CHAT_EXPORT_BYTES) throw new Error("This file is too big. The most Wenlan takes here is 512 MB.");
    return daemonSentence(() => sendFile(`/api/import/chat-export/upload${qs({ name: a.file.name })}`, a.file));
  },
  page_attachments_dir: async () => (isTeamMemberMode() ? null : "_attachments"),
  resolve_page_embed: async (a) => {
    const name = String(a?.name ?? "");
    const pageId = a?.pageId ? String(a.pageId) : undefined;
    const found = await get(`/api/attachments/resolve${qs({ name, page_id: pageId })}`).catch(() => null);
    if (!found?.path) return null;
    const path = pageFileUrl(name, pageId);
    return pageId ? pageMediaUrl(path) : path;
  },
  // The model on this computer and the Anthropic key go through the daemon,
  // as the app's commands do. The daemon never hands a key back, so a saved
  // one shows as dots; the download has no byte count to read from a browser.
  get_on_device_model: () => get("/api/on-device-model"),
  download_on_device_model: async (a) => { await post("/api/on-device-model/download", { model_id: a.modelId }); },
  on_device_model_download_bytes: async () => null,
  // Web access: see it and stop it. Turning it on pairs an app, which only
  // the app on this computer does.
  // The daemon says "retrying" while it reconnects; the app shows that as starting.
  get_remote_access_status: async () => {
    const status = await get("/api/remote-link/status", AS_PERSON);
    return status?.status === "retrying" ? { status: "starting", retry_reason: status.retry_reason } : status;
  },
  toggle_remote_access: async (a) => {
    if (a.enabled) throw unsupportedWebCommand("toggle_remote_access");
    return post("/api/remote-link/stop", {}, AS_PERSON);
  },
  get_api_key: async () => ((await get("/api/setup/status")).anthropic_key_configured ? "••••••••" : null),
  set_api_key: async (a) => {
    const key = String(a.key ?? "").trim();
    await (key ? put("/api/setup/anthropic-key", { api_key: key }) : del("/api/setup/anthropic-key"));
  },
  quick_capture: async (a) => {
    const req = a.req as { content: string; title?: string; tags?: string[]; domain?: string; memory_type?: string };
    const firstLine = req.content.split(/\r?\n/).map((line) => line.trim()).find(Boolean) ?? "Untitled";
    const chars = Array.from(firstLine);
    const title = req.title ?? (chars.length > 60 ? `${chars.slice(0, 60).join("")}...` : firstLine);
    const metadata: Record<string, string> = { capture_source: "manual" };
    if (req.tags) metadata.tags = req.tags.join(",");
    if (req.domain) metadata.domain = req.domain;
    if (req.memory_type) metadata.memory_type = req.memory_type;
    const response: { chunks_created?: unknown } = await post("/api/ingest/memory", {
      source: "memory", source_id: `manual_${crypto.randomUUID()}`, title,
      content: req.content, tags: req.tags, metadata,
    });
    if (typeof response.chunks_created !== "number") throw new Error("Invalid capture response");
    return response.chunks_created;
  },
  // app/src/search.rs `update_profile`: the profile id is not sent.
  update_profile: (a) =>
    put("/api/profile", {
      name: optional(a?.name),
      display_name: optional(a?.display_name),
      email: optional(a?.email),
      bio: optional(a?.bio),
      avatar_path: optional(a?.avatar_path),
    }).then(() => undefined),
  // app/src/telemetry.rs
  get_telemetry_status: () => get("/api/telemetry"),
  set_telemetry_enabled: (a) => {
    if (typeof a?.enabled !== "boolean") return Promise.reject(new Error("Invalid telemetry setting"));
    return put("/api/telemetry", { enabled: a.enabled });
  },
  // The panel setting is shared by the desktop app and owner web build.
  get_open_in: async () => {
    const value = (await get("/api/config")).open_in ?? null;
    if (value !== null && value !== "auto" && value !== "app" && value !== "web") {
      throw new Error("Invalid menu bar panel setting");
    }
    return value;
  },
  set_open_in: async (a) => {
    if (a?.openIn !== "auto" && a?.openIn !== "app" && a?.openIn !== "web") {
      throw new Error("Invalid menu bar panel setting");
    }
    await put("/api/config", { open_in: a.openIn });
  },
  // app/src/search.rs `get_setup_completed` / `set_setup_completed`
  get_setup_completed: () => get("/api/setup/status").then((r) => r?.setup_completed === true),
  set_setup_completed: (a) => {
    if (typeof a?.completed !== "boolean") return Promise.reject(new Error("Invalid setup setting"));
    return put("/api/config", { setup_completed: a.completed }).then(() => undefined);
  },
  // app/src/search.rs `update_agent` / `delete_agent`
  // Turning a tool on or off, renaming and removing it are the person's alone.
  update_agent: (a) =>
    put(`/api/agents/${enc(String(a?.name ?? ""))}`, {
      agent_type: optional(a?.agent_type),
      description: optional(a?.description),
      enabled: optional(a?.enabled),
      trust_level: optional(a?.trust_level),
      display_name: optional(a?.display_name),
    }, AS_PERSON).then(() => undefined),
  delete_agent: (a) => del(`/api/agents/${enc(String(a?.name ?? ""))}`, AS_PERSON).then(() => undefined),
  // app/src/search.rs `list_registered_sources`: the daemon's sources (the
  // app also lists folders only its own config file remembers).
  list_registered_sources: () => get("/api/sources"),
  // app/src/search.rs `list_pending_imports`
  list_pending_imports: () => get("/api/import/state"),
  // app/src/search.rs `sync_registered_source`: every source syncs through the daemon.
  // app/src/search.rs `list_unreadable_files`
  list_unreadable_files: (a) => get(`/api/sources/${enc(String(a?.id ?? ""))}/unreadable-files`),
  sync_registered_source: (a) =>
    post(`/api/sources/${enc(String(a?.id ?? ""))}/sync`).then((stats) => ({
      files_found: stats?.files_found ?? 0,
      ingested: stats?.ingested ?? 0,
      skipped: stats?.skipped ?? 0,
      errors: stats?.errors ?? 0,
      error_detail: stats?.error_detail ?? null,
      skipped_files: stats?.skipped_files ?? [],
      left_out: stats?.left_out,
      queued_files: stats?.queued_files,
    })),
};

function unsupportedWebCommand(command: string): Error {
  return new Error(`“${command}” is available only in the Wenlan desktop app.`);
}

/**
 * Team-member mode answers these here, as empty, so the screen shows nothing
 * instead of a "could not load" message for a part a member does not have.
 */
const TEAM_LOCAL_ANSWERS: Record<string, () => unknown> = {
  list_shares: () => [],
  // Only the team's own computer knows what it sent.
  team_library_sent: () => ({ places: [] }),
  // A page's links can name pages in Spaces the member cannot open, so the
  // gate has no row for them; the page shows none instead of an error.
  get_page_links: () => ({ outbound: [], inbound: [] }),
  // Search finds pages only: memories, topics and conversations are the owner's.
  search: () => [],
  search_entities_cmd: () => [],
  search_conversations: () => [],
};

export async function liveInvoke(cmd: string, args?: Args): Promise<unknown> {
  if (isWebBuild() && Object.prototype.hasOwnProperty.call(TRAY_HOST_HANDLERS, cmd)) {
    if (!isTrayHost()) throw unsupportedWebCommand(cmd);
    return TRAY_HOST_HANDLERS[cmd](args);
  }
  if (isTeamMemberMode() && cmd in TEAM_LOCAL_ANSWERS) return TEAM_LOCAL_ANSWERS[cmd]();
  // A member's custom themes live in this browser only; no server call.
  if (isTeamMemberMode() && cmd in MEMBER_THEME_COMMANDS) return MEMBER_THEME_COMMANDS[cmd](args ?? {});
  if (isWebBuild() && cmd in WEB_HANDLERS) {
    try {
      return await WEB_HANDLERS[cmd](args);
    } catch (e) {
      if (!(e instanceof TeamCallUnavailable)) console.warn(`[web] ${cmd} failed:`, e);
      throw e;
    }
  }
  if (isWebBuild() && (NATIVE_ONLY_COMMANDS.has(cmd) || PREVIEW_ONLY_HANDLERS.has(cmd) || cmd in DEFAULTS)) {
    throw unsupportedWebCommand(cmd);
  }
  const handler = HANDLERS[cmd];
  if (handler) {
    try {
      return await handler(args);
    } catch (e) {
      if (!(e instanceof TeamCallUnavailable)) console.warn(`[preview:live] ${cmd} failed:`, e);
      throw e;
    }
  }
  if (cmd in DEFAULTS) return DEFAULTS[cmd];
  if (isWebBuild()) throw unsupportedWebCommand(cmd);
  console.warn(`[preview:live] unmapped invoke: ${cmd}`, args);
  return null;
}
