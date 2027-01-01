// SPDX-License-Identifier: Apache-2.0
// Keeps an AI tool connected while the local device is away. MCP clients
// treat a failed `initialize` as a broken connector and ask the person to
// reconnect, even though nothing about the sign-in changed. With the last
// handshake and tool list this grant saw while the device was online, the
// relay can open a session itself: listing works, and each tool call
// answers that the device is away. When the device comes back on a new
// connection, the session's route binding no longer matches, the client
// gets the usual 404 for a stale session and starts a fresh, online one.
import type { PairingStore } from './pairing.ts';
import { isWriteGrant, MUSE_READ_TOOLS, MUSE_WRITE_TOOLS, museSurface, TOOL_UNAVAILABLE_TEXT, type QueryGrant } from './proxy.ts';
import { hashSecret } from './secrets.ts';

export interface OfflineSnapshot {
  initialize?: unknown;
  /** The protocol version the client asked for when `initialize` was saved. */
  requested?: string;
  tools?: unknown;
  expiresAt: number;
}
export interface Rpc { method: string; id?: string | number; protocolVersion?: string; cursor?: boolean }

/** A device away this long since its last online handshake is not mimicked. */
export const SNAPSHOT_MS = 30 * 24 * 60 * 60 * 1000;
/** Offline sessions stay short so a transient outage on an unchanged route
 * cannot pin a client to canned answers for long. */
export const OFFLINE_SESSION_MS = 5 * 60 * 1000;
export const SNAPSHOT_PREFIX = 'mcp-offline:';
const MAX_PART_BYTES = 96 * 1024;
const MAX_SCAN_CHARS = 256 * 1024;

/** One snapshot per grant scope: device, Space, generation, access and app
 * all change which tools a session is offered. */
export async function snapshotKey(grant: QueryGrant): Promise<string> {
  const scope: unknown[] = [grant.subject, grant.connectorId, grant.space,
    grant.generation, isWriteGrant(grant) ? 'write' : 'query', grant.app ?? null];
  // A list remembered under another Muse surface must never replay.
  if (grant.muse === true) scope.push(museSurface(grant));
  return SNAPSHOT_PREFIX + await hashSecret(JSON.stringify(scope));
}

export function parseRpc(body: Uint8Array | undefined): Rpc | null {
  if (!body) return null;
  try {
    const rpc = JSON.parse(new TextDecoder('utf-8', { fatal: true, ignoreBOM: false }).decode(body));
    if (!rpc || Array.isArray(rpc) || rpc.jsonrpc !== '2.0' || typeof rpc.method !== 'string') return null;
    const extra = {
      ...(typeof rpc.params?.protocolVersion === 'string' ? { protocolVersion: rpc.params.protocolVersion } : {}),
      ...(typeof rpc.params?.cursor === 'string' ? { cursor: true } : {}),
    };
    if (rpc.id === undefined) return { method: rpc.method, ...extra };
    if (typeof rpc.id === 'string' || (typeof rpc.id === 'number' && Number.isSafeInteger(rpc.id))) {
      return { method: rpc.method, id: rpc.id, ...extra };
    }
    return null;
  } catch {
    return null;
  }
}

/** A remembered Muse list may only name tools this grant may call. The key
 * already separates the surfaces, but a list remembered before the relay
 * gated the build -- an older desktop listing the owner's twenty-two under
 * this very key -- must not replay just because the device is away. One
 * name outside the surface, or a list that is not plainly a tool list,
 * retires the whole snapshot rather than trimming it into a list no build
 * ever served.
 */
function museListFits(tools: unknown, grant: QueryGrant): boolean {
  const list = (tools as { tools?: unknown } | null)?.tools;
  return Array.isArray(list) && list.every(tool => {
    const name = (tool as { name?: unknown } | null)?.name;
    return typeof name === 'string'
      && (MUSE_READ_TOOLS.has(name) || (isWriteGrant(grant) && MUSE_WRITE_TOOLS.has(name)));
  });
}

export async function readSnapshot(store: PairingStore, grant: QueryGrant, now: number): Promise<OfflineSnapshot | null> {
  const key = await snapshotKey(grant);
  const saved = await store.transaction(tx => tx.get<OfflineSnapshot>(key));
  if (!saved || saved.expiresAt <= now || saved.initialize === undefined || saved.tools === undefined) return null;
  return grant.muse === true && !museListFits(saved.tools, grant) ? null : saved;
}

/** What a stored or replayed `initialize` carries in place of the connection's
 * own instructions, which may hold the person's private text and are never kept. */
export const OFFLINE_INSTRUCTIONS_TEXT =
  "The person's computer is offline, so this connection's instructions and tools are not available right now; try again when it is back.";

/** The copy of an `initialize` result that is safe to keep or replay. */
function withoutInstructions(result: unknown): unknown {
  if (!result || typeof result !== 'object' || !('instructions' in result)) return result;
  return { ...result, instructions: OFFLINE_INSTRUCTIONS_TEXT };
}

async function saveSnapshotPart(
  store: PairingStore, grant: QueryGrant, part: 'initialize' | 'tools', result: unknown, now: number, requested?: string,
) {
  if (part === 'tools' && result && typeof result === 'object' && 'nextCursor' in result) {
    // Only the first page is kept; never offer a cursor the relay cannot follow.
    const { nextCursor: _ignored, ...first } = result as Record<string, unknown>;
    result = first;
  }
  if (part === 'initialize') result = withoutInstructions(result);
  if (new TextEncoder().encode(JSON.stringify(result)).byteLength > MAX_PART_BYTES) return;
  const key = await snapshotKey(grant);
  await store.transaction(async tx => {
    const current = await tx.get<OfflineSnapshot>(key);
    const base = current && current.expiresAt > now ? current : { expiresAt: 0 };
    const extra = part === 'initialize' ? { requested } : {};
    await tx.put(key, { ...base, [part]: result, ...extra, expiresAt: now + SNAPSHOT_MS } satisfies OfflineSnapshot);
  });
}

/** Passes an online response through unchanged while remembering the result
 * of the matching `initialize` or first-page `tools/list` reply (plain JSON
 * or SSE). Remembering is best effort: the save is not awaited, so it never
 * fails or holds back the reply. */
export function rememberResult(
  response: Response, rpc: Rpc | null, store: PairingStore, grant: QueryGrant, now: number,
): Response {
  const part = rpc?.method === 'initialize' ? 'initialize' : rpc?.method === 'tools/list' && !rpc.cursor ? 'tools' : null;
  if (!part || rpc!.id === undefined || !response.body) return response;
  const id = rpc!.id;
  const decoder = new TextDecoder();
  let text = '';
  let done = false;
  const consider = (json: string) => {
    if (done) return;
    try {
      const message = JSON.parse(json);
      if (message?.jsonrpc === '2.0' && message.id === id && message.result && typeof message.result === 'object') {
        done = true;
        saveSnapshotPart(store, grant, part, message.result, now, rpc!.protocolVersion).catch(() => {});
      }
    } catch { /* not the reply, or not stored */ }
  };
  const scan = (final: boolean) => {
    if (done || text.length > MAX_SCAN_CHARS) return;
    const events = text.replace(/\r\n/g, '\n').split('\n\n');
    const complete = final ? events : events.slice(0, -1);
    for (const event of complete) {
      const data = event.split('\n').filter(line => line.startsWith('data:'))
        .map(line => line.slice(5).replace(/^ /, '')).join('\n');
      if (data) consider(data);
      else if (final && event.trim().startsWith('{')) consider(event);
    }
  };
  const body = response.body.pipeThrough(new TransformStream<Uint8Array, Uint8Array>({
    transform(chunk, controller) {
      controller.enqueue(chunk);
      if (done || text.length > MAX_SCAN_CHARS) return;
      text += decoder.decode(chunk, { stream: true });
      scan(false);
    },
    flush() {
      if (done || text.length > MAX_SCAN_CHARS) return;
      text += decoder.decode();
      scan(true);
    },
  }));
  return new Response(body, { status: response.status, statusText: response.statusText, headers: response.headers });
}

const json = (body: unknown, headers: Record<string, string> = {}) => Response.json(body,
  { status: 200, headers: { 'cache-control': 'no-store', ...headers } });

export const offlineInitialize = (id: string | number, snapshot: OfflineSnapshot, session: string) =>
  json({ jsonrpc: '2.0', id, result: withoutInstructions(snapshot.initialize) }, { 'mcp-session-id': session });

/** A remembered handshake only stands in for a client asking the same version. */
export const snapshotFits = (snapshot: OfflineSnapshot, rpc: Rpc) => rpc.protocolVersion !== undefined
  && (snapshot.requested === rpc.protocolVersion
    || (snapshot.initialize as { protocolVersion?: unknown } | null)?.protocolVersion === rpc.protocolVersion);

/** The relay's answer to a POST on an offline session (sessions.ts handles
 * GET, DELETE and the grant check before this). */
export function offlineAnswer(rpc: Rpc, snapshot: OfflineSnapshot | null): Response {
  if (rpc.id === undefined) return new Response(null, { status: 202, headers: { 'cache-control': 'no-store' } });
  if (rpc.method === 'ping') return json({ jsonrpc: '2.0', id: rpc.id, result: {} });
  if (rpc.method === 'tools/list' && rpc.cursor) return json({ jsonrpc: '2.0', id: rpc.id, result: { tools: [] } });
  if (rpc.method === 'tools/list' && snapshot) return json({ jsonrpc: '2.0', id: rpc.id, result: snapshot.tools });
  if (rpc.method === 'tools/call') {
    return json({ jsonrpc: '2.0', id: rpc.id, result: { content: [{ type: 'text', text: TOOL_UNAVAILABLE_TEXT }], isError: true } });
  }
  return json({ jsonrpc: '2.0', id: rpc.id, error: { code: -32000, message: TOOL_UNAVAILABLE_TEXT } });
}
