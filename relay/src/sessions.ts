// SPDX-License-Identifier: Apache-2.0
import type { PairingStore } from './pairing.ts';
import { authorizationChallenge, authorizationRead, connectorBinding, forwardQuery, LocalDeviceUnavailableResponse, museSurface, readQueryBody, routeDenial, routeServesMuse, routeDenialResponse, type ConnectorRoute, type ProxyOptions, type QueryGrant } from './proxy.ts';
import { hashSecret, randomSecret, validSecret } from './secrets.ts';
import { OFFLINE_SESSION_MS, offlineAnswer, offlineInitialize, parseRpc, snapshotFits, readSnapshot, rememberResult, type Rpc } from './offline-sessions.ts';

/** Supplied only by the verified OAuth token summary; stable across refresh. */
export interface SessionIdentity { grantId: string; clientId: string }
export interface SessionRecord {
  id: string;
  owner: string;
  route: string;
  backendId: string;
  expiresAt: number;
  active: boolean;
  /** Minted by the relay while the device was away: no backend session. */
  offline?: true;
}
const key = (id: string) => `mcp-session:${id}`;
class RouteDenied extends Error {}
const MAX_SESSION_MS = 24 * 60 * 60 * 1000;
const error = (status: number, message: string) => Response.json({ error: message }, {
  status, headers: { 'cache-control': 'no-store' },
});

/** Stateful HTTP boundary above the query proxy. Neither raw backend IDs nor
 * IDs minted for a different OAuth grant may select a backend session.
 */
export async function forwardSessionQuery(
  request: Request, grant: QueryGrant, identity: SessionIdentity,
  store: PairingStore, options: ProxyOptions,
): Promise<Response> {
  const now = options.now ?? Date.now;
  if (!identity.grantId || !identity.clientId || !Number.isFinite(grant.expiresAt) || grant.expiresAt <= now()) {
    return error(401, 'Authorization required');
  }
  let initializing = false;
  let body: Uint8Array<ArrayBuffer> | undefined;
  let rpc: Rpc | null = null;
  if (request.method === 'POST') {
    try {
      body = await readQueryBody(request);
      initializing = JSON.parse(new TextDecoder('utf-8', { fatal: true, ignoreBOM: false }).decode(body))?.method === 'initialize';
    } catch { return error(400, 'Invalid MCP request'); }
    rpc = parseRpc(body);
  }
  const id = request.headers.get('mcp-session-id');
  if (initializing && id !== null) return error(400, 'Initialize without a session');
  if (!initializing && id === null) return error(400, 'MCP session required');
  if (id !== null && !validSecret(id)) return error(404, 'MCP session unavailable');
  // A Muse session was bound to the profile it opened under; naming the
  // surface here retires one from before it, or from the other access,
  // instead of reusing it.
  const ownerScope: unknown[] = [identity.grantId, identity.clientId,
    grant.subject, grant.connectorId, grant.space, grant.generation];
  if (grant.muse === true) ownerScope.push(museSurface(grant));
  const owner = await hashSecret(JSON.stringify(ownerScope));
  let session: SessionRecord | undefined;
  let routeHash = '';
  let liveRoute: ConnectorRoute | undefined;
  const ownedSession = (record: SessionRecord | undefined) => !!record && record.active && record.owner === owner
    && record.route === routeHash && record.expiresAt > now();
  const deactivate = () => authorizationRead(() => store.transaction(async tx => {
    const current = session ? await tx.get<SessionRecord>(key(session.id)) : undefined;
    if (current?.owner === owner) await tx.put(key(current.id), { ...current, active: false });
  }));
  // Answers for a session the relay opened while the device was away.
  const offline = async (route: ConnectorRoute) => {
    if (request.method === 'DELETE') {
      try { await deactivate(); } catch { return error(503, 'Connector unavailable'); }
      return new Response(null, { status: 200, headers: { 'cache-control': 'no-store' } });
    }
    // A revoked grant's access token can outlive the revocation briefly.
    const active = options.grantActive ?? options.authorize;
    try {
      if (active && !await authorizationRead(() => active(route))) return authorizationChallenge(options.publicOrigin);
    } catch { return error(503, 'Connector unavailable'); }
    if (request.method !== 'POST') return error(405, 'Method not allowed');
    if (!rpc) return error(400, 'Invalid MCP request');
    let snapshot = null;
    try { snapshot = await authorizationRead(() => readSnapshot(store, grant, now())); } catch { /* answer without it */ }
    return offlineAnswer(rpc, snapshot);
  };
  // Opens a relay-held session instead of failing the handshake, when this
  // grant has an online handshake and tool list to show. Null otherwise.
  const openOffline = async (route: ConnectorRoute | null | undefined): Promise<Response | null> => {
    if (!initializing || rpc?.id === undefined) return null;
    // A build the relay would refuse online gets no held session either:
    // its remembered list is exactly what the surface gate exists to keep
    // from Muse, and being away does not change that.
    if (grant.muse === true && (!route || !routeServesMuse(route, grant))) return null;
    try {
      const snapshot = await authorizationRead(() => readSnapshot(store, grant, now()));
      if (!snapshot || !snapshotFits(snapshot, rpc)) return null;
      const candidate: SessionRecord = { id: randomSecret(), owner, route: routeHash, backendId: '',
        expiresAt: now() + OFFLINE_SESSION_MS, active: true, offline: true };
      const stored = await authorizationRead(() => store.transaction(async tx => {
        if (await tx.get(key(candidate.id))) return false;
        await tx.put(key(candidate.id), candidate);
        return true;
      }));
      return stored ? offlineInitialize(rpc.id, snapshot, candidate.id) : null;
    } catch { return null; }
  };
  let denial: { kind: 'offline' | 'revoked'; route: ConnectorRoute | null } | undefined;
  try {
    const route = await authorizationRead(() => options.loadRoute(grant.connectorId));
    const kind = routeDenial(route, grant, now());
    if (kind) denial = { kind, route };
    if (!route || denial) throw new RouteDenied();
    liveRoute = route;
    // Backend restart/credential changes cannot silently rebind an old session.
    routeHash = await hashSecret(connectorBinding(route));
    if (id) {
      session = await authorizationRead(() => store.transaction(tx => tx.get<SessionRecord>(key(id))));
      if (!ownedSession(session)) return error(404, 'MCP session unavailable');
    }
  } catch (failure) {
    if (failure instanceof RouteDenied && denial?.kind === 'offline') {
      // The device's lease lapsed but the grant may still be current.
      try {
        if (denial.route) routeHash = await hashSecret(connectorBinding(denial.route));
        if (id) {
          session = await authorizationRead(() => store.transaction(tx => tx.get<SessionRecord>(key(id))));
          if (session?.offline && ownedSession(session) && denial.route) return offline(denial.route);
        }
      } catch { return error(503, 'Connector unavailable'); }
      const refused = await routeDenialResponse(denial.kind, denial.route,
        { ...options, grantActive: options.grantActive ?? options.authorize });
      if (refused.status !== 503) return refused;
      if (id) {
        // A fresh handshake helps only when a held session can be opened.
        let snapshot = null;
        try { snapshot = await authorizationRead(() => readSnapshot(store, grant, now())); } catch { /* keep the refusal */ }
        if (!snapshot) return refused;
        await refused.body?.cancel().catch(() => {});
        return error(404, 'MCP session unavailable');
      }
      const opened = await openOffline(denial.route);
      if (!opened) return refused;
      await refused.body?.cancel().catch(() => {});
      return opened;
    }
    if (failure instanceof RouteDenied && denial) {
      // The grant check runs without a session: a dead grant re-runs OAuth.
      return routeDenialResponse(denial.kind, denial.route,
        { ...options, grantActive: options.grantActive ?? options.authorize });
    }
    return error(503, 'Connector unavailable');
  }
  if (session?.offline) return offline(liveRoute!);
  const headers = new Headers(request.headers);
  headers.delete('mcp-session-id');
  if (session) headers.set('mcp-session-id', session.backendId);
  const forwarded = new Request(request.url, { method: request.method, headers, body, signal: request.signal });
  const authorize = async (route: ConnectorRoute) => {
    if (await hashSecret(connectorBinding(route)) !== routeHash) return false;
    if (options.authorize && !await options.authorize(route)) return false;
    if (!session) return initializing;
    const current = await store.transaction(tx => tx.get<SessionRecord>(key(session!.id)));
    return !!current && current.active && current.owner === owner && current.route === routeHash
      && current.backendId === session.backendId && current.expiresAt > now();
  };
  const response = await forwardQuery(forwarded, grant, { ...options, authorize,
    grantActive: options.grantActive ?? options.authorize });
  if (response instanceof LocalDeviceUnavailableResponse) {
    const opened = await openOffline(liveRoute);
    if (!opened) return response;
    await response.body?.cancel().catch(() => {});
    return opened;
  }
  if (!response.ok) {
    if (response.status === 404 && session) {
      try { await deactivate(); } catch { return error(503, 'Connector unavailable'); }
    }
    return response;
  }
  const backendId = response.headers.get('mcp-session-id');
  try {
    if (initializing) {
      if (!backendId || !/^[\x21-\x7e]{1,256}$/.test(backendId)) throw new Error('Invalid backend session');
      const candidate: SessionRecord = { id: randomSecret(), owner, route: routeHash, backendId,
        expiresAt: now() + MAX_SESSION_MS, active: true };
      const reverseKey = `mcp-session-owner:${await hashSecret(JSON.stringify([routeHash, backendId]))}`;
      const accepted = await authorizationRead(() => store.transaction(async tx => {
        const priorId = await tx.get<string>(reverseKey);
        const prior = priorId ? await tx.get<SessionRecord>(key(priorId)) : undefined;
        if (prior?.active && prior.expiresAt > now()) return false;
        if (await tx.get(key(candidate.id))) return false;
        await tx.put(key(candidate.id), candidate);
        await tx.put(reverseKey, candidate.id);
        return true;
      }));
      if (!accepted) throw new Error('Backend session already claimed');
      session = candidate;
    } else if (backendId !== null && backendId !== session!.backendId) {
      throw new Error('Backend changed session');
    }
    if (request.method === 'DELETE') {
      await response.body?.cancel();
      await deactivate();
    }
    const resultHeaders = new Headers(response.headers);
    resultHeaders.delete('mcp-session-id');
    if (initializing) resultHeaders.set('mcp-session-id', session!.id);
    const body = request.method === 'DELETE' ? null : rememberResult(response, rpc, store, grant, now()).body;
    return new Response(body, { status: response.status, headers: resultHeaders });
  } catch {
    await response.body?.cancel().catch(() => {});
    return error(502, 'Connector unavailable');
  }
}
