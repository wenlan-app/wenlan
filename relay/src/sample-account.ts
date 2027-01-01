// SPDX-License-Identifier: Apache-2.0
import { authenticatedDeviceTransaction, CREDENTIAL_TTL_MS, deviceKey, type DeviceRecord } from './devices.ts';
import { approvePairing, browserPairingView, connectorKey, type DeviceIdentity, type PairingStore, type WebAccess } from './pairing.ts';
import type { ConnectorRoute } from './proxy.ts';
import { hashSecret, randomSecret, sameHash, validSecret } from './secrets.ts';

/** A login prepared without a lifetime keeps the old short one. A directory
 * that tests a listing for as long as it stays listed needs longer, so the
 * operator may ask for up to about a year, explicitly, and renew the binding
 * before it ends. The account still only ever reaches its one made-up device.
 */
const DEFAULT_ACCOUNT_TTL_MS = 30 * 24 * 60 * 60 * 1000;
export const MAX_ACCOUNT_TTL_MS = 370 * 24 * 60 * 60 * 1000;
const usernamePattern = /^[a-z0-9][a-z0-9_-]{2,63}$/;
const digestPattern = /^[a-f0-9]{64}$/;

/** Operator-owned binding for a preprovisioned synthetic library. Never accept
 * this object from a login request or publish it in a response/config asset.
 */
export interface SampleAccount {
  username: string;
  passwordHash: string;
  deviceId: string;
  managementHash: string;
  generation: number;
  space: string;
  resource: string;
  expiresAt: number;
  /** What a reviewer may do. Absent means search only; the operator chooses write. */
  access?: WebAccess;
}

export function sampleAccess(account: SampleAccount): WebAccess {
  return account.access === 'write' ? 'write' : 'query';
}

function validResource(value: unknown): value is string {
  if (typeof value !== 'string' || value.length > 2048) return false;
  try {
    const url = new URL(value);
    return url.protocol === 'https:' && url.href === `${url.origin}/mcp` && value === url.href;
  } catch { return false; }
}

export function parseSampleAccount(value: unknown): SampleAccount | null {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return null;
  const account = value as Record<string, unknown>;
  if (Object.keys(account).filter(key => key !== 'access').sort().join(',') !== 'deviceId,expiresAt,generation,managementHash,passwordHash,resource,space,username'
    || ('access' in account && account.access !== 'query' && account.access !== 'write')
    || typeof account.username !== 'string' || !usernamePattern.test(account.username)
    || typeof account.passwordHash !== 'string' || !digestPattern.test(account.passwordHash)
    || typeof account.managementHash !== 'string' || !digestPattern.test(account.managementHash)
    || typeof account.deviceId !== 'string' || !validSecret(account.deviceId)
    || typeof account.generation !== 'number' || !Number.isSafeInteger(account.generation) || account.generation < 0
    || typeof account.space !== 'string' || !account.space.trim() || account.space.length > 256
    || !validResource(account.resource)
    || typeof account.expiresAt !== 'number' || !Number.isSafeInteger(account.expiresAt) || account.expiresAt <= 0) return null;
  return { username: account.username, passwordHash: account.passwordHash,
    deviceId: account.deviceId, managementHash: account.managementHash,
    generation: account.generation, space: account.space,
    resource: account.resource, expiresAt: account.expiresAt,
    ...(account.access === 'write' ? { access: 'write' as const } : {}) };
}

/** Reviewers for different directories never share a login: one directory's
 * revocation, rotation or automated tests must not take another's down.
 * The binding is one account, as before, or a list of them. Every account in
 * a list shares one Space, access and resource, because the sign-in page
 * shows that consent before it knows which username will be typed; devices
 * may differ, so directories can also get separate made-up libraries.
 * Usernames are unique and one malformed account refuses the whole list,
 * rather than silently dropping a reviewer.
 */
export const MAX_SAMPLE_ACCOUNTS = 8;

export function parseSampleAccounts(value: unknown): SampleAccount[] | null {
  if (!Array.isArray(value)) {
    const account = parseSampleAccount(value);
    return account ? [account] : null;
  }
  if (value.length < 1 || value.length > MAX_SAMPLE_ACCOUNTS) return null;
  const accounts = value.map(parseSampleAccount);
  if (accounts.some(account => account === null)) return null;
  const list = accounts as SampleAccount[];
  if (new Set(list.map(account => account.username)).size !== list.length) return null;
  const [first] = list;
  return list.every(account => account.space === first.space && account.resource === first.resource
    && sampleAccess(account) === sampleAccess(first)) ? list : null;
}

function passwordDigest(username: string, password: string) {
  return hashSecret(`wenlan-sample-account-v1\0${username}\0${password}`);
}

/** Offline operator preparation from a fresh POST /devices response. This
 * creates configuration, not authority: generation zero and the credential
 * hash must still match the live device at every sample login. Never use a
 * rotated or scope-changed device, or infer that its data is synthetic.
 */
export async function prepareNewDeviceSampleAccount(
  enrollment: unknown,
  options: { username: string; resource: string; space: string; access?: WebAccess; expiresAt?: number }, clock = Date.now,
): Promise<{ account: SampleAccount; password: string } | null> {
  if (!enrollment || typeof enrollment !== 'object' || Array.isArray(enrollment)) return null;
  const record = enrollment as Record<string, unknown>;
  const { username, resource, space, access } = options;
  const now = clock();
  if (Object.keys(record).sort().join(',') !== 'expiresAt,id,managementToken'
    || typeof record.id !== 'string' || !validSecret(record.id)
    || typeof record.managementToken !== 'string' || !validSecret(record.managementToken)
    || typeof record.expiresAt !== 'number' || !Number.isSafeInteger(record.expiresAt) || record.expiresAt <= now
    || typeof username !== 'string' || !usernamePattern.test(username) || !validResource(resource)
    || typeof space !== 'string' || !space.trim() || space.trim() !== space || space.length > 256
    || !Number.isSafeInteger(now) || now <= 0
    // An explicit lifetime may outlive the enrollment credential: the device
    // is extended in bounded steps while the login lives (extendSampleDevice),
    // and a login whose device has lapsed approves nothing.
    || (options.expiresAt !== undefined && (!Number.isSafeInteger(options.expiresAt)
      || options.expiresAt <= now || options.expiresAt > now + MAX_ACCOUNT_TTL_MS))) return null;
  const password = randomSecret();
  const account = parseSampleAccount({ username, resource, space, ...(access === undefined ? {} : { access }),
    deviceId: record.id, managementHash: await hashSecret(record.managementToken), generation: 0,
    passwordHash: await passwordDigest(username, password),
    expiresAt: options.expiresAt ?? Math.min(record.expiresAt, now + DEFAULT_ACCOUNT_TTL_MS) });
  return account ? { account, password } : null;
}

/** Offline/operator provisioning only; no HTTP route exposes this operation.
 * The operator must verify that this is a dedicated synthetic-data device.
 * A 256-bit random password is distinct from the management/backend secrets;
 * its hash is for this generated-secret scheme, not human-chosen passwords.
 */
export async function issueSampleAccount(
  store: PairingStore, deviceId: string, managementToken: string,
  options: { username: string; resource: string; expiresAt: number; access?: WebAccess }, clock = Date.now,
): Promise<{ account: SampleAccount; password: string } | null> {
  const { username, resource, expiresAt, access } = options;
  if (typeof username !== 'string' || !usernamePattern.test(username) || !validResource(resource)
    || !validSecret(deviceId) || !validSecret(managementToken)
    || !Number.isSafeInteger(expiresAt) || expiresAt <= clock()
    || expiresAt > clock() + MAX_ACCOUNT_TTL_MS) return null;
  const password = randomSecret();
  const passwordHash = await passwordDigest(username, password);
  const managementHash = await hashSecret(managementToken);
  return authenticatedDeviceTransaction(store, deviceId, managementToken, async (tx, identity) => {
    const route = await tx.get<ConnectorRoute>(connectorKey(deviceId));
    if (!route || !Number.isFinite(route.expiresAt) || route.expiresAt <= clock() || expiresAt <= clock()) return null;
    const account = parseSampleAccount({ username, passwordHash, deviceId, managementHash,
      generation: identity.generation, space: route.space, resource, expiresAt,
      ...(access === undefined ? {} : { access }) });
    return account ? { account, password } : null;
  }, clock);
}

/** Authenticates only a sample-library pairing, never device management or MCP.
 * HTTP must additionally enforce same-origin/CSRF, bounded input and rate limits.
 * Every invocation still needs a live browser pairing and explicit consent.
 */
export async function approveSamplePairing(
  store: PairingStore, configuredAccount: unknown,
  input: { username: string; password: string; pairingId: string; browserSecret: string;
    approved: boolean; clientId: string; resource: string; space: string; access: string },
  clock = Date.now,
): Promise<boolean> {
  const account = parseSampleAccount(configuredAccount);
  const attempt = { ...input };
  if (!account || account.expiresAt <= clock() || attempt.approved !== true
    || typeof attempt.username !== 'string' || !usernamePattern.test(attempt.username)
    || attempt.username !== account.username
    || typeof attempt.password !== 'string' || !digestPattern.test(attempt.password)
    || attempt.resource !== account.resource || attempt.space !== account.space
    // The reviewer consents to exactly what the page showed.
    || attempt.access !== sampleAccess(account)) return false;
  const digest = await passwordDigest(attempt.username, attempt.password);
  if (!sameHash(digest, account.passwordHash)) return false;
  const view = await browserPairingView(store, attempt.pairingId, attempt.browserSecret, clock);
  if (!view || view.status !== 'pending' || view.clientId !== attempt.clientId) return false;
  const identity = await store.transaction(async tx => {
    const device = await tx.get<DeviceRecord>(`device:${account.deviceId}`);
    const route = await tx.get<ConnectorRoute>(connectorKey(account.deviceId));
    const now = clock();
    if (account.expiresAt <= now || !device || !route || device.enabled !== true || route.enabled !== true
      || device.id !== account.deviceId || route.id !== account.deviceId || device.subject !== route.subject
      || !device.subject || typeof device.credentialHash !== 'string'
      || !Number.isSafeInteger(device.revision) || device.revision < 0
      || !sameHash(device.credentialHash, account.managementHash)
      || !Number.isFinite(device.expiresAt) || device.expiresAt <= now
      || !Number.isFinite(route.expiresAt) || route.expiresAt <= now
      || route.generation !== account.generation || route.space !== account.space) return null;
    return { id: device.id, subject: device.subject, generation: route.generation,
      credentialExpiresAt: Math.min(device.expiresAt, account.expiresAt) } satisfies DeviceIdentity;
  });
  // Existing approval rechecks route generation, scope, revocation and expiry
  // in its write transaction, including changes after the credential read.
  return identity ? approvePairing(store, attempt.pairingId, identity, {
    clientId: attempt.clientId, resource: attempt.resource, space: attempt.space, access: sampleAccess(account),
  }, clock) : false;
}

/** Keeps a made-up reviewer device alive without rotating it. Rotation is
 * the only other way past the 90-day credential wall, and it bumps the
 * generation, which ends every grant and the sample binding itself — exactly
 * what a directory running automated tests for the life of a listing cannot
 * survive. This extends only the credential's end, in the same 90-day steps
 * an enrollment gets, never past the longest live login pinned to this
 * device, and leaves the credential, generation, route and grants untouched.
 *
 * There is no general switch: the caller must hold the device's own
 * management credential, and a configured sample login must still match the
 * live device, generation and Space. A person's real device is in no sample
 * binding, so it can never take this path, and an already-lapsed credential
 * cannot be revived. Grants keep their own 90-day cap; what this buys is
 * that signing in again still works.
 */
export async function extendSampleDevice(
  store: PairingStore, configuredLists: unknown[], deviceId: string, managementToken: string,
  clock = Date.now,
): Promise<{ expiresAt: number } | null> {
  const accounts = configuredLists.flatMap(list => parseSampleAccounts(list) ?? []);
  if (!accounts.length) return null;
  return authenticatedDeviceTransaction(store, deviceId, managementToken, async tx => {
    const device = await tx.get<DeviceRecord>(deviceKey(deviceId));
    const route = await tx.get<ConnectorRoute>(connectorKey(deviceId));
    const now = clock();
    if (!device || !route || !Number.isSafeInteger(now) || now <= 0) return null;
    const pinned = pinnedAccounts(accounts, device, route, now);
    if (!pinned.length) return null;
    const ceiling = Math.max(...pinned.map(account => account.expiresAt));
    const expiresAt = Math.max(device.expiresAt, Math.min(ceiling, now + CREDENTIAL_TTL_MS));
    if (expiresAt === device.expiresAt) return { expiresAt };
    const revision = device.revision + 1;
    if (!Number.isSafeInteger(revision)) return null;
    await tx.put(deviceKey(deviceId), { ...device, revision, expiresAt });
    return { expiresAt };
  }, clock);
}

/** The live logins still pinned to this device as it stands now: same device,
 * generation and Space, and the credential the operator prepared them from.
 * A rotated, scope-changed or lapsed binding pins nothing.
 */
function pinnedAccounts(accounts: SampleAccount[], device: DeviceRecord, route: ConnectorRoute, now: number) {
  return accounts.filter(account => account.deviceId === device.id
    && account.generation === route.generation && account.space === route.space
    && sameHash(device.credentialHash, account.managementHash) && account.expiresAt > now);
}

/** Whether a verified grant reaches a made-up reviewer library the operator
 * prepared to write. The grant's own device, Space and generation must still
 * be pinned by a live write login, checked against the live device, so a
 * person's real device, a rotated or scope-changed sample, a lapsed login
 * and a search-only one all answer no. Nothing in a request can claim it:
 * the grant comes from the verified token and the logins from the operator's
 * configuration. It says which library a grant reaches, not how it signed
 * in, so the operator pairing to their own made-up device counts too; the
 * only thing it may buy is room inside that made-up library.
 */
export async function sampleWriteGrant(
  store: PairingStore, configuredAccounts: unknown,
  grant: { connectorId: string; space: string; generation: number }, clock = Date.now,
): Promise<boolean> {
  const accounts = parseSampleAccounts(configuredAccounts);
  if (!accounts || !validSecret(grant.connectorId)) return false;
  return store.transaction(async tx => {
    const device = await tx.get<DeviceRecord>(deviceKey(grant.connectorId));
    const route = await tx.get<ConnectorRoute>(connectorKey(grant.connectorId));
    const now = clock();
    if (!device || !route || device.enabled !== true || route.enabled !== true
      || device.id !== grant.connectorId || route.id !== grant.connectorId
      || route.space !== grant.space || route.generation !== grant.generation
      || !Number.isSafeInteger(now) || now <= 0) return false;
    return pinnedAccounts(accounts, device, route, now)
      .some(account => sampleAccess(account) === 'write');
  });
}
