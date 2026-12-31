// SPDX-License-Identifier: Apache-2.0

/** Reserved Space value meaning the whole library: every Space plus content in
 * none. It travels as an ordinary string; only allowedRpc and display code
 * give it meaning.
 */
export const WHOLE_LIBRARY_SPACE = '*';

/** The OAuth adapter must obtain this from verified tokens, never request JSON. */
export interface QueryGrant {
  subject: string;
  connectorId: string;
  space: string;
  generation: number;
  scopes: readonly string[];
  expiresAt: number;
  /** The client's display name from its grant record (the allowlisted
   * product name, else the consent-time redirect host; see
   * client-identity.ts `displayName`). Never the self-declared DCR name or
   * anything in the request.
   */
  app?: string | null;
  /** The grant came in through the Muse directory's own host (worker.ts),
   * never from who the client is: the token's audience is that host's
   * resource, checked exactly before this is set, and the grant's receipt
   * must agree. A directory grant is held to its own surface: the six reads
   * always, the eight writes only when the person chose write. The same
   * Muse account on the relay's own host is an ordinary connection and
   * keeps everything the person consented to, rules and skills included.
   */
  muse?: boolean;
}

/** Read fresh from the authoritative store on every request, including DELETE. */
export interface ConnectorRoute {
  id: string;
  subject: string;
  space: string;
  generation: number;
  enabled: boolean;
  expiresAt: number;
  tunnelOrigin?: string;
  reverseConnectionId?: string;
  backendToken: string;
  /** The narrower surfaces the build named in `/connector-info` when this
   * route was last verified (enrollment, refresh, or a reverse socket
   * activating), never anything a client claimed. Absent on a route stored
   * before the relay kept them, empty for a build that names none; either
   * way a surface gate refuses it until the device verifies again.
   */
  surfaces?: string[];
}

export interface ReverseQueryRequest {
  method: string;
  headers: Headers;
  body?: Uint8Array<ArrayBuffer>;
  signal: AbortSignal;
}

export interface ProxyOptions {
  publicOrigin: string;
  loadRoute: (id: string) => Promise<ConnectorRoute | null>;
  fetch?: typeof globalThis.fetch;
  fetchReverse?: (connectionId: string, request: ReverseQueryRequest, deviceId: string) => Promise<Response>;
  now?: () => number;
  authorize?: (route: ConnectorRoute) => Promise<boolean>;
  /** Whether the OAuth grant itself (device, generation, consent, token) is
   * still current. Splits a dead grant (401, re-run OAuth) from an offline
   * device (503) and from a request-scoped denial (403).
   */
  grantActive?: (route: ConnectorRoute) => Promise<boolean>;
  /** Whether this grant belongs to a ChatGPT connection, read from the grant's
   * own record. Asked only for the card button's call; absent means no.
   */
  chatGptGrant?: () => Promise<boolean>;
}

export const QUERY_SCOPE = 'wenlan:query';
export const WRITE_SCOPE = 'wenlan:write';
/** Header telling the local MCP side this grant may write. Only forwardQuery
 * sets it; it is never in REQUEST_HEADERS, so a client cannot supply it.
 */
export const ACCESS_HEADER = 'x-wenlan-access';
/** Header naming the web app on a whole-library write grant, for the cards
 * its rule and skill suggestions make. Only forwardQuery sets it, from the
 * grant record; it is never in REQUEST_HEADERS, so a client cannot supply it.
 */
export const APP_HEADER = 'x-wenlan-app';
/** Header naming the narrower surface a request belongs to. Only forwardQuery
 * sets it, only for a grant from the Muse directory host, and it is never in
 * REQUEST_HEADERS, so a client cannot supply or remove it. It is its own
 * header, not the app name, on purpose: a person's own Muse connection on
 * the relay host is also named "Muse" in APP_HEADER, and the local side
 * must never read that name as the directory's boundary.
 */
export const SURFACE_HEADER = 'x-wenlan-surface';
export const MUSE_SURFACE_VALUE = 'muse-directory';
/** The app name forwarded for this grant, or null. A name the local side
 * would refuse (empty, over 64 characters, not printable ASCII) is left out,
 * so the suggestion is refused for lack of a verified name.
 */
export function grantAppName(grant: QueryGrant): string | null {
  // A directory grant names no app: its surface rides SURFACE_HEADER, and
  // no suggestion card there needs a name.
  if (grant.muse === true) return null;
  if (!isWriteGrant(grant) || grant.space !== WHOLE_LIBRARY_SPACE) return null;
  const app = grant.app;
  return typeof app === 'string' && /^[\x20-\x7e]{1,64}$/.test(app) && app.trim() === app
    ? app : null;
}
/** Read-only tools any grant may call. Must match the MCP server's query-only profile. */
export const QUERY_TOOLS = new Set(['brief', 'recall', 'get_page_sources', 'read_space_rules']);
/** Extra tools a write grant may call, beyond QUERY_TOOLS. */
export const WEB_WRITE_TOOLS = new Set(['report_space_rule_use', 'read_page', 'list_pages', 'capture', 'write_page', 'rename_page', 'forget', 'delete_page', 'update_brief', 'handoff']);
/** Read and suggest changes to the owner's own rules and skills, and their "About you" page, only for a whole-library write grant. */
export const OWNER_TOOLS = new Set(['about_you', 'read_personal_rules', 'propose_personal_rules', 'read_skill', 'save_skill', 'withdraw_skill']);
/** The owner's answer to a waiting rule change, only for a whole-library write
 * grant. `ask_to_sync_rules` puts the question in front of the person;
 * `answer_rule_plan` is the card's button. The MCP server counts a yes only
 * from the host's own prompt or the button's tagged call; the relay passes
 * the call through unchanged.
 */
export const OWNER_ANSWER_TOOLS = new Set(['ask_to_sync_rules', 'answer_rule_plan']);
/** The card button's tag is ChatGPT's, and any caller can write it. So the
 * button's call is forwarded only for a ChatGPT connection, whose token only
 * OpenAI's servers hold; every other client is refused it.
 */
export const CARD_BUTTON_TOOL = 'answer_rule_plan';
/** The reads every Muse grant may call. With MUSE_WRITE_TOOLS this is the
 * single-Space web surface (QUERY_TOOLS plus WEB_WRITE_TOOLS, fourteen
 * tools) and nothing else: a Muse grant never reaches the owner's personal
 * rules, skills or "About you" page, or the card button, even on a
 * whole-library write grant where another client gets all twenty-two. The
 * Space a grant reaches is still the one the person consented to; this
 * bounds the tools, not the Space. Page reads are named here rather than in
 * QUERY_TOOLS, so no query grant already consented to on another client is
 * widened.
 *
 * The relay refuses every other call; listing the same tools, and serving
 * them without the instructions a local connection is given, is the local
 * side's Muse profile, because the relay forwards tools/list unchanged. It
 * tells the profiles apart by SURFACE_HEADER plus ACCESS_HEADER:
 * `muse-directory` with no access header is these six, with `write` it is
 * all fourteen. No other value writes.
 */
export const MUSE_READ_TOOLS = new Set(['brief', 'recall', 'get_page_sources', 'read_space_rules', 'list_pages', 'read_page']);
/** What a Muse grant may change, and only a write grant: memories, pages,
 * the Brief and a handoff, deleting included, plus recording that a Space
 * rule changed a plan. `report_space_rule_use` is here because it records
 * something; if the local profile drops it, it leaves this set in the same
 * change, or the relay would forward a call the daemon refuses.
 */
export const MUSE_WRITE_TOOLS = new Set(['report_space_rule_use', 'capture', 'write_page', 'rename_page', 'forget', 'delete_page', 'update_brief', 'handoff']);
/** Names the Muse surface a session or offline snapshot belongs to, so one
 * opened under another surface (before Muse could write, or under the
 * other access) is never reused for this one.
 */
export const museSurface = (grant: Pick<QueryGrant, 'scopes'>) =>
  isWriteGrant(grant) ? 'muse-write' : 'muse-read';
/** What a desktop build must name in `/connector-info` `surfaces` before a
 * Muse grant of each access may reach it at all. The relay refusing calls
 * is not enough on an older build: it forwards `initialize` and
 * `tools/list` unchanged, so that build would still list the owner's
 * twenty-two tools and hand Muse the instructions a local connection is
 * given. A build that names the surface serves the six or the fourteen and
 * nothing else; one that names neither, or only the other access, is
 * refused before anything is forwarded. These strings are the local side's
 * (`CAPABILITIES` in its Muse surface); earlier drafts' names, which read
 * the boundary off the app name instead of SURFACE_HEADER, are deliberately
 * not accepted.
 */
export const MUSE_READONLY_SURFACE = 'muse-directory-readonly-v1';
export const MUSE_READWRITE_SURFACE = 'muse-directory-readwrite-v1';
export const MUSE_UPDATE_TEXT = 'This Wenlan app is too old to serve Muse. Update Wenlan on that computer, then try again. This does not mean your authorization was revoked.';
/** Whether the route's last verification named the Muse surface this grant
 * needs. Only asked for a Muse grant; every other client keeps the surface
 * the person consented to, old build included.
 */
export const routeServesMuse = (route: Pick<ConnectorRoute, 'surfaces'>, grant: Pick<QueryGrant, 'scopes'>) =>
  Array.isArray(route.surfaces)
    && route.surfaces.includes(isWriteGrant(grant) ? MUSE_READWRITE_SURFACE : MUSE_READONLY_SURFACE);
const REQUEST_HEADERS = ['accept', 'content-type', 'mcp-session-id', 'mcp-protocol-version', 'last-event-id'];
const RESPONSE_HEADERS = ['content-type', 'mcp-session-id', 'mcp-protocol-version'];
const MAX_BODY_BYTES = 64 * 1024;
const BODY_TIMEOUT_MS = 10_000;
const UPSTREAM_TIMEOUT_MS = 30_000;
const AUTH_RECHECK_MS = 1000;
const AUTH_READ_TIMEOUT_MS = 2000;
const MAX_RESPONSE_BYTES = 2 * 1024 * 1024;
const SSE_KEEPALIVE = new TextEncoder().encode(': wenlan keepalive\n\n');

function failure(status: number, error: string): Response {
  return Response.json({ error }, { status, headers: { 'cache-control': 'no-store' } });
}

export function tunnelOrigin(value: string): string | null {
  try {
    const url = new URL(value);
    // Keep the existing quick-tunnel transport, with an actual hostname check.
    if (url.protocol !== 'https:' || url.port || url.username || url.password
      || url.pathname !== '/' || url.search || url.hash
      || !/^[a-z0-9](?:[a-z0-9-]*[a-z0-9])?\.trycloudflare\.com$/.test(url.hostname)) return null;
    return url.origin;
  } catch {
    return null;
  }
}

/** Preserve existing tunnel session hashes; reverse connections have their own
 * binding so a replacement socket cannot inherit a prior MCP session.
 */
export function connectorBinding(route: ConnectorRoute): string {
  const binding: unknown[] = [route.id, route.tunnelOrigin, route.backendToken, route.generation];
  if (route.reverseConnectionId !== undefined) binding.push('reverse', route.reverseConnectionId);
  // A build that gains or loses a surface is not the backend a session
  // opened against, so its sessions retire instead of carrying over.
  if (route.surfaces !== undefined) binding.push('surfaces', route.surfaces);
  return JSON.stringify(binding);
}

function validGrant(grant: QueryGrant | null, now: number): grant is QueryGrant {
  return !!grant && typeof grant.subject === 'string' && !!grant.subject
    && typeof grant.connectorId === 'string' && !!grant.connectorId
    && typeof grant.space === 'string' && !!grant.space.trim()
    && Number.isSafeInteger(grant.generation) && grant.generation >= 0
    && Number.isFinite(grant.expiresAt) && grant.expiresAt > now
    && Array.isArray(grant.scopes) && grant.scopes.includes(QUERY_SCOPE);
}

/** A write grant also carries wenlan:write; every grant needs wenlan:query. */
export const isWriteGrant = (grant: Pick<QueryGrant, 'scopes'>) => grant.scopes.includes(WRITE_SCOPE);

/** 401 that sends an MCP client back through OAuth discovery. */
export function authorizationChallenge(origin: string): Response {
  return new Response(null, { status: 401, headers: {
    'cache-control': 'no-store',
    'www-authenticate': `Bearer resource_metadata="${origin}/.well-known/oauth-protected-resource/mcp", error="invalid_token", scope="wenlan:query"`,
  } });
}

/** 'offline' when the route still matches the grant but its lease lapsed (the
 * device has not checked in); 'revoked' when the device, Space or generation
 * no longer match. Null when the route allows the grant.
 */
export function routeDenial(route: ConnectorRoute | null | undefined, grant: QueryGrant, now: number): 'offline' | 'revoked' | null {
  if (!route || route.enabled !== true || route.id !== grant.connectorId || route.subject !== grant.subject
    || route.space !== grant.space || route.generation !== grant.generation) return 'revoked';
  return Number.isFinite(route.expiresAt) && route.expiresAt > now ? null : 'offline';
}

/** Response for a route that does not allow the grant. An offline device with
 * a still-current grant gets the friendly 503; anything else re-runs OAuth.
 */
export async function routeDenialResponse(
  kind: 'offline' | 'revoked', route: ConnectorRoute | null | undefined, options: ProxyOptions,
): Promise<Response> {
  if (kind === 'revoked') return authorizationChallenge(options.publicOrigin);
  try {
    if (route && options.grantActive && !await authorizationRead(() => options.grantActive!(route))) {
      return authorizationChallenge(options.publicOrigin);
    }
  } catch { return failure(503, 'Connector unavailable'); }
  return failure(503, TOOL_UNAVAILABLE_TEXT);
}

/** After options.authorize refused: 401 when the grant itself is dead,
 * otherwise the request-scoped 403.
 */
async function authorizeDenialResponse(route: ConnectorRoute, options: ProxyOptions): Promise<Response> {
  try {
    if (options.grantActive && !await authorizationRead(() => options.grantActive!(route))) {
      return authorizationChallenge(options.publicOrigin);
    }
  } catch { return failure(503, 'Connector unavailable'); }
  return failure(403, 'Connection is not authorized');
}

function routeAllows(route: ConnectorRoute | null, grant: QueryGrant, now: number): route is ConnectorRoute {
  return !!route && route.enabled === true && route.id === grant.connectorId && route.subject === grant.subject
    && route.space === grant.space && route.generation === grant.generation
    && Number.isFinite(route.expiresAt) && route.expiresAt > now;
}

export async function authorizationRead<T>(operation: () => Promise<T>): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    return await Promise.race([operation(), new Promise<never>((_, reject) => {
      timer = setTimeout(() => reject(new Error('Authorization read timed out')), AUTH_READ_TIMEOUT_MS);
    })]);
  } finally { clearTimeout(timer); }
}

const loadRoute = (options: ProxyOptions, id: string) => authorizationRead(() => options.loadRoute(id));

/** Watches the request while headers are pending and while a response is idle.
 * Every delivered chunk also gets a fresh authorization check. Ownership of
 * timers and upstream cancellation transfers to the wrapped response body.
 */
function responseLease(request: Request, grant: QueryGrant, route: ConnectorRoute, options: ProxyOptions, now: number) {
  const revoked = new AbortController();
  const lifetime = Math.max(1, Math.min(UPSTREAM_TIMEOUT_MS, grant.expiresAt - now, route.expiresAt - now));
  const signal = AbortSignal.any([request.signal, revoked.signal, AbortSignal.timeout(lifetime)]);
  let stopped = false;
  let onAuthorizedTick: (() => void) | undefined;
  let timer: ReturnType<typeof setTimeout> | undefined;
  function stop() {
    stopped = true;
    onAuthorizedTick = undefined;
    clearTimeout(timer);
    signal.removeEventListener('abort', stop);
  }
  async function check() {
    try {
      await authorizationRead(async () => {
        if (signal.aborted) throw new Error('Aborted');
        const current = await options.loadRoute(grant.connectorId);
        const checkedAt = (options.now ?? Date.now)();
        if (signal.aborted || !validGrant(grant, checkedAt) || !routeAllows(current, grant, checkedAt)
          || current.tunnelOrigin !== route.tunnelOrigin || current.backendToken !== route.backendToken
          || current.reverseConnectionId !== route.reverseConnectionId
          || (grant.muse === true && !routeServesMuse(current, grant))) {
          throw new Error('Authorization changed');
        }
        if (options.authorize && !await options.authorize(current)) throw new Error('Authorization changed');
        if (signal.aborted) throw new Error('Aborted');
      });
    } catch {
      revoked.abort();
      throw new Error('Connector stream unavailable');
    }
  }
  async function watch() {
    if (stopped || signal.aborted) return;
    try { await check(); onAuthorizedTick?.(); } catch { revoked.abort(); return; }
    if (!stopped && !signal.aborted) timer = setTimeout(watch, AUTH_RECHECK_MS);
  }
  signal.addEventListener('abort', stop, { once: true });
  if (!signal.aborted) timer = setTimeout(watch, AUTH_RECHECK_MS);

  function wrap(body: ReadableStream<Uint8Array>, sse: boolean): ReadableStream<Uint8Array> {
    const reader = body.getReader();
    let ended = false;
    let bytes = 0;
    let tail = '';
    let eventBoundary = true;
    let controller: ReadableStreamDefaultController<Uint8Array>;
    function cleanup() {
      ended = true;
      signal.removeEventListener('abort', abort);
      stop();
    }
    function abort() {
      if (ended) return;
      cleanup();
      controller.error(new Error('Connector stream unavailable'));
      revoked.abort();
      void cancelReader();
    }
    async function cancelReader() {
      await reader.cancel().catch(() => {});
      reader.releaseLock();
    }
    return new ReadableStream<Uint8Array>({
      start(value) {
        controller = value;
        // A small SSE comment lets idle downstream disconnects reach workerd.
        // Never splice it into a field/event, buffer without demand, or skip auth.
        if (sse) onAuthorizedTick = () => {
          if (ended || !eventBoundary || (controller.desiredSize ?? 0) <= 0) return;
          bytes += SSE_KEEPALIVE.byteLength;
          if (bytes > MAX_RESPONSE_BYTES) { abort(); return; }
          controller.enqueue(SSE_KEEPALIVE);
        };
        signal.addEventListener('abort', abort, { once: true });
        if (signal.aborted) abort();
      },
      async pull() {
        if (ended) return;
        try {
          const next = await reader.read();
          if (ended) return;
          if (next.done) {
            cleanup();
            controller.close();
            reader.releaseLock();
            return;
          }
          bytes += next.value.byteLength;
          if (bytes > MAX_RESPONSE_BYTES) { abort(); return; }
          await check();
          if (!ended) {
            if (sse && next.value.byteLength) {
              // Only the last four bytes are needed; undecided/partial CR
              // boundaries stay silent rather than changing upstream framing.
              const suffix = next.value.subarray(Math.max(0, next.value.byteLength - 4));
              tail = (tail + String.fromCharCode(...suffix)).slice(-4);
              eventBoundary = tail.endsWith('\n\n') || tail.endsWith('\r\n\r\n');
            }
            controller.enqueue(next.value);
          }
        } catch { abort(); }
      },
      async cancel() {
        if (ended) return;
        cleanup();
        revoked.abort();
        await cancelReader();
      },
    });
  }
  return { signal, check, wrap, stop };
}

export async function readQueryBody(request: Request): Promise<Uint8Array<ArrayBuffer>> {
  const length = request.headers.get('content-length');
  if (length !== null && (!/^\d+$/.test(length) || Number(length) > MAX_BODY_BYTES)) throw new Error('size');
  if (!request.body) throw new Error('body');
  const reader = request.body.getReader();
  const deadline = AbortSignal.any([request.signal, AbortSignal.timeout(BODY_TIMEOUT_MS)]);
  const cancel = () => { void reader.cancel().catch(() => {}); };
  deadline.addEventListener('abort', cancel, { once: true });
  const chunks: Uint8Array[] = [];
  let size = 0;
  try {
    while (true) {
      if (deadline.aborted) throw new Error('aborted');
      const { value, done } = await reader.read();
      if (deadline.aborted) throw new Error('aborted');
      if (done) break;
      size += value.byteLength;
      if (size > MAX_BODY_BYTES) throw new Error('size');
      chunks.push(value);
    }
  } catch (error) {
    await reader.cancel().catch(() => {});
    throw error;
  } finally {
    deadline.removeEventListener('abort', cancel);
    reader.releaseLock();
  }
  const bytes = new Uint8Array(size);
  let offset = 0;
  for (const chunk of chunks) {
    bytes.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return bytes;
}

/** The card page the MCP server serves for its write tools (MCP Apps). */
export const UPDATED_CARD_URI = 'ui://wenlan/updated.html';

export const TOOL_UNAVAILABLE_TEXT = 'Wenlan could not reach your local device. Make sure Wenlan is running and the device is online, then try again. This does not mean your authorization was revoked.';

/** An already allowed request, never a notification or malformed RPC id. */
function unavailableRpc(bytes: Uint8Array): { id: string | number; tool: boolean } | null {
  try {
    const rpc = JSON.parse(new TextDecoder('utf-8', { fatal: true, ignoreBOM: false }).decode(bytes));
    if (!rpc || Array.isArray(rpc) || rpc.jsonrpc !== '2.0') return null;
    if (!['tools/call', 'initialize', 'tools/list', 'ping', 'resources/list', 'resources/read'].includes(rpc.method)) return null;
    if (typeof rpc.id === 'string' || (typeof rpc.id === 'number' && Number.isSafeInteger(rpc.id))) {
      return { id: rpc.id, tool: rpc.method === 'tools/call' };
    }
    return null;
  } catch {
    return null;
  }
}

/** Internal provenance, not a client/upstream header. An initialization error
 * must reach the client without minting a successful MCP session.
 */
export class LocalDeviceUnavailableResponse extends Response {
  constructor(id: string | number) {
    super(JSON.stringify({ jsonrpc: '2.0', id,
      error: { code: -32000, message: TOOL_UNAVAILABLE_TEXT } }), {
      status: 200, headers: { 'content-type': 'application/json', 'cache-control': 'no-store' },
    });
  }
}

/** Recoverable tool result for an unreachable device. Carries only the
 * caller's RPC id and safe user text: no credentials, hostnames, paths,
 * raw exception details, or WWW-Authenticate.
 */
function toolUnavailable(id: string | number): Response {
  return Response.json({ jsonrpc: '2.0', id, result: { content: [{ type: 'text', text: TOOL_UNAVAILABLE_TEXT }], isError: true } },
    { status: 200, headers: { 'cache-control': 'no-store' } });
}

/** Reads that only a write grant (or Muse) may call today. They are not in
 * QUERY_TOOLS, because moving them there would widen every query grant
 * already consented to; they are named here only so reading a page does not
 * spend the hourly write budget.
 */
const PAGE_READ_TOOLS = new Set(['read_page', 'list_pages']);

/** True for a tools/call that can change the library: what the separate
 * per-grant write limit counts. Query tools and page reads never count, an
 * unknown name does (it is refused later, but guessing names is not free),
 * and anything unparseable is not a write call.
 */
export function isWriteToolCall(bytes: Uint8Array): boolean {
  try {
    const rpc = JSON.parse(new TextDecoder('utf-8', { fatal: true, ignoreBOM: false }).decode(bytes));
    return !!rpc && !Array.isArray(rpc) && rpc.method === 'tools/call'
      && typeof rpc.params?.name === 'string' && !QUERY_TOOLS.has(rpc.params.name)
      && !PAGE_READ_TOOLS.has(rpc.params.name);
  } catch {
    return false;
  }
}

/** The tool a tools/call names, or null for anything else. */
function toolCallName(bytes: Uint8Array): string | null {
  try {
    const rpc = JSON.parse(new TextDecoder('utf-8', { fatal: true, ignoreBOM: false }).decode(bytes));
    return rpc?.method === 'tools/call' && typeof rpc.params?.name === 'string' ? rpc.params.name : null;
  } catch {
    return null;
  }
}

function allowedRpc(bytes: Uint8Array, space: string, write = false, muse = false): boolean {
  try {
    const rpc = JSON.parse(new TextDecoder('utf-8', { fatal: true, ignoreBOM: false }).decode(bytes));
    if (!rpc || Array.isArray(rpc) || rpc.jsonrpc !== '2.0') return false;
    if (['initialize', 'notifications/initialized', 'ping', 'tools/list', 'resources/list'].includes(rpc.method)) return true;
    // The one resource is the fixed "Wenlan · N things updated" card page: it
    // holds no library data, and the result data comes with the tool call.
    // The card page is another app's widget; Muse reads no resources.
    if (rpc.method === 'resources/read') return !muse && rpc.params?.uri === UPDATED_CARD_URI;
    const name = rpc.params?.name;
    const owner = write && space === WHOLE_LIBRARY_SPACE && (OWNER_TOOLS.has(name) || OWNER_ANSWER_TOOLS.has(name));
    const allowed = muse ? MUSE_READ_TOOLS.has(name) || (write && MUSE_WRITE_TOOLS.has(name))
      : QUERY_TOOLS.has(name) || (write && WEB_WRITE_TOOLS.has(name)) || owner;
    if (rpc.method !== 'tools/call' || !allowed) return false;
    const args = rpc.params.arguments ?? {};
    if (!args || typeof args !== 'object' || Array.isArray(args)) return false;
    for (const key of ['space', 'domain']) {
      if (!(key in args)) continue;
      // A whole-library grant lets the model narrow to any Space it names; null
      // is an unset optional argument, which the MCP server reads as no Space.
      if (space === WHOLE_LIBRARY_SPACE
        ? typeof args[key] !== 'string' && args[key] !== null
        : args[key] !== space) return false;
    }
    return true;
  } catch {
    return false;
  }
}

/** Only a positive answer from the grant's record counts; a missing check or a failed read is a no. */
async function chatGptCaller(options: ProxyOptions): Promise<boolean> {
  if (!options.chatGptGrant) return false;
  try { return await options.chatGptGrant() === true; } catch { return false; }
}

/** Policy boundary after OAuth verification; not a standalone auth server. */
export async function forwardQuery(
  request: Request, grant: QueryGrant | null, options: ProxyOptions,
): Promise<Response> {
  const now = (options.now ?? Date.now)();
  if (!validGrant(grant, now)) return failure(401, 'Authorization required');
  const url = new URL(request.url);
  if (url.origin !== options.publicOrigin || url.pathname !== '/mcp' || url.search) return failure(404, 'Not found');
  if (!['POST', 'GET', 'DELETE'].includes(request.method)) return failure(405, 'Method not allowed');

  let body: Uint8Array<ArrayBuffer> | undefined;
  if (request.method === 'POST') {
    if (request.headers.get('content-type')?.split(';')[0].trim().toLowerCase() !== 'application/json') {
      return failure(415, 'JSON required');
    }
    try {
      body = await readQueryBody(request);
    } catch {
      return failure(413, 'Invalid or oversized request body');
    }
    if (!allowedRpc(body, grant.space, isWriteGrant(grant), grant.muse === true)) return failure(403, 'Operation is not authorized');
    if (toolCallName(body) === CARD_BUTTON_TOOL && !await chatGptCaller(options)) {
      return failure(403, 'Operation is not authorized');
    }
  }

  // Check revocation after reading the body, not against a pre-upload snapshot.
  let route: ConnectorRoute | null;
  try {
    route = await loadRoute(options, grant.connectorId);
  } catch {
    return failure(503, 'Connector unavailable');
  }
  const dispatchTime = (options.now ?? Date.now)();
  if (!validGrant(grant, dispatchTime)) return failure(401, 'Authorization required');
  const denied = routeDenial(route, grant, dispatchTime);
  if (denied) return routeDenialResponse(denied, route, options);
  try {
    if (options.authorize && !await authorizationRead(() => options.authorize!(route!))) {
      return authorizeDenialResponse(route!, options);
    }
  } catch { return failure(503, 'Connector unavailable'); }
  const authorizedAt = (options.now ?? Date.now)();
  if (!validGrant(grant, authorizedAt)) return failure(401, 'Authorization required');
  const lapsed = routeDenial(route, grant, authorizedAt);
  if (lapsed || !routeAllows(route, grant, authorizedAt)) return routeDenialResponse(lapsed ?? 'revoked', route, options);
  // Before anything is forwarded, handshake and tool list included: an
  // older build would answer those with the owner's tools and instructions,
  // which refusing calls afterwards cannot take back. A plain refusal, not
  // the device-away answer, so no held offline session opens on it either.
  if (grant.muse === true && !routeServesMuse(route, grant)) return failure(503, MUSE_UPDATE_TEXT);
  const reverseId = route.reverseConnectionId;
  const origin = typeof route.tunnelOrigin === 'string' ? tunnelOrigin(route.tunnelOrigin) : null;
  const reverse = typeof reverseId === 'string' && /^[A-Za-z0-9_-]{32,128}$/.test(reverseId)
    && route.tunnelOrigin === undefined && !!options.fetchReverse;
  const tunnel = origin !== null && reverseId === undefined;
  // Match the local token verifier's bounded header-safe credential contract.
  if ((!reverse && !tunnel) || !/^[A-Za-z0-9_-]{32,128}$/.test(route.backendToken)) {
    return failure(503, 'Connector unavailable');
  }

  const headers = new Headers();
  for (const name of REQUEST_HEADERS) {
    const value = request.headers.get(name);
    if (value !== null) headers.set(name, value);
  }
  // Never forward the client's OAuth bearer, cookies or identity/Space headers.
  headers.set('authorization', `Bearer ${route.backendToken}`);
  // Set from the verified grant only; a client-supplied value was never copied.
  // Only a grant the person consented to write carries it, Muse included:
  // without this header the local side serves every grant read-only, so a
  // missing, unknown or stripped value can never turn a read into a write.
  // Which writes a Muse write grant may call is allowedRpc above, not this.
  if (isWriteGrant(grant)) headers.set(ACCESS_HEADER, 'write');
  const app = grantAppName(grant);
  if (app !== null) headers.set(APP_HEADER, app);
  // The one note the local side needs to serve the directory's surface,
  // set from the verified grant only; a client-supplied value was never copied.
  if (grant.muse === true) headers.set(SURFACE_HEADER, MUSE_SURFACE_VALUE);
  const lease = responseLease(request, grant, route, options, authorizedAt);
  let upstream: Response;
  try {
    const upstreamRequest = {
      method: request.method,
      headers,
      body,
      signal: lease.signal,
    };
    upstream = reverse
      ? await options.fetchReverse!(reverseId!, upstreamRequest, route.id)
      : await (options.fetch ?? globalThis.fetch)(`${origin}/mcp`, { ...upstreamRequest, redirect: 'manual' });
  } catch {
    // Narrow: only an upstream transport rejection before a response is
    // received. A current lease check still runs first, so revocation,
    // expiry, session changes, aborts, deadlines and store failures stay
    // fail-closed transport errors instead of a recoverable MCP response.
    const rpc = request.method === 'POST' && body !== undefined ? unavailableRpc(body) : null;
    if (rpc === null) {
      lease.stop();
      return failure(502, 'Connector unavailable');
    }
    try {
      await lease.check();
    } catch {
      lease.stop();
      return failure(502, 'Connector unavailable');
    }
    lease.stop();
    return rpc.tool ? toolUnavailable(rpc.id) : new LocalDeviceUnavailableResponse(rpc.id);
  }
  try {
    if (!upstream.ok) {
      lease.stop();
      await upstream.body?.cancel();
      if ([400, 404, 405].includes(upstream.status)) return failure(upstream.status, 'MCP request unavailable');
      return failure(502, 'Connector unavailable');
    }
    try { await lease.check(); } catch {
      await upstream.body?.cancel();
      throw new Error('Authorization changed');
    }
    const size = upstream.headers.get('content-length');
    if (size !== null && (!/^\d+$/.test(size) || Number(size) > MAX_RESPONSE_BYTES)) {
      lease.stop();
      await upstream.body?.cancel();
      return failure(502, 'Connector unavailable');
    }
    const responseHeaders = new Headers({ 'cache-control': 'no-store', 'x-accel-buffering': 'no' });
    for (const name of RESPONSE_HEADERS) {
      const value = upstream.headers.get(name);
      if (value !== null) responseHeaders.set(name, value);
    }
    const sse = upstream.headers.get('content-type')?.split(';', 1)[0].trim().toLowerCase() === 'text/event-stream';
    const responseBody = upstream.body ? lease.wrap(upstream.body, sse) : null;
    if (!responseBody) lease.stop();
    return new Response(responseBody, { status: upstream.status, headers: responseHeaders });
  } catch {
    lease.stop();
    return failure(502, 'Connector unavailable');
  }
}
