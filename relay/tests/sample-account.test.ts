// SPDX-License-Identifier: Apache-2.0
import assert from 'node:assert/strict';
import test from 'node:test';
import { approveSamplePairing, extendSampleDevice, issueSampleAccount, MAX_ACCOUNT_TTL_MS, MAX_SAMPLE_ACCOUNTS, parseSampleAccount, parseSampleAccounts, prepareNewDeviceSampleAccount, sampleWriteGrant } from '../src/sample-account.ts';
import { authenticateDevice, deviceKey, enrollDevice, refreshDevice, revokeDevice, rotateDeviceCredential } from '../src/devices.ts';
import { beginPairing, cancelPairing, consumePairing, connectorKey, type PairingStore } from '../src/pairing.ts';
import { MemoryStore } from './fixtures/memory-store.ts';
import { authorizationGrantActive, authorizationGrantEnd, claimAuthorizationGrant, replaceClientAuthorization } from '../src/grants.ts';

const resource = 'https://wenlan-relay.example/mcp';
const candidate = { tunnelOrigin: 'https://synthetic.trycloudflare.com', backendToken: 'b'.repeat(64), space: 'atlas-review' };
const now = 1000;
const clock = () => now;
const backend = (space = candidate.space) => (async (_input: unknown, init?: RequestInit) =>
  new Headers(init?.headers).has('authorization')
    ? Response.json({ contract_version: 1, server: 'wenlan-mcp', tool_profile: 'query-only', authentication: 'bearer', space })
    : new Response(null, { status: 401 })) as typeof fetch;

test('offline preparation uses fresh enrollment but still requires live matching authority', async () => {
  const { store, device, input } = await setup();
  const options = { username: 'reviewer', resource, space: candidate.space };
  const prepared = await prepareNewDeviceSampleAccount(device, options, clock);
  assert.ok(prepared);
  assert.equal(prepared.account.generation, 0);
  // The reviewer login keeps its own 30-day cap inside the longer device credential.
  assert.equal(prepared.account.expiresAt, Math.min(device.expiresAt, now + 30 * 86_400_000));
  assert.notEqual(prepared.password, device.managementToken);
  const login = { ...input, password: prepared.password };
  const forged = await prepareNewDeviceSampleAccount({ ...device, managementToken: 'f'.repeat(64) }, options, clock);
  assert.ok(forged, 'offline preparation does not claim remote authentication');
  const before = JSON.stringify([...store.data]);
  assert.equal(await approveSamplePairing(store, forged.account, { ...login, password: forged.password }, clock), false);
  assert.equal(JSON.stringify([...store.data]), before);
  assert.equal(await approveSamplePairing(store, prepared.account, login, clock), true);
});

test('offline preparation rejects malformed enrollment and bounds expiry without reviving changed devices', async () => {
  const { store, device, input } = await setup();
  const options = { username: 'reviewer', resource, space: candidate.space };
  for (const enrollment of [null, [], {}, { ...device, extra: true }, { ...device, managementToken: 'short' },
    { ...device, expiresAt: now }, { ...device, expiresAt: NaN }, { ...device, id: '' }]) {
    assert.equal(await prepareNewDeviceSampleAccount(enrollment, options, clock), null);
  }
  for (const delta of [{ space: '' }, { space: ' padded ' }, { username: '' }, { resource: 'http://local/mcp' }]) {
    assert.equal(await prepareNewDeviceSampleAccount(device, { ...options, ...delta }, clock), null);
  }
  const capped = await prepareNewDeviceSampleAccount({ ...device, expiresAt: now + 90 * 86_400_000 }, options, clock);
  assert.equal(capped?.account.expiresAt, now + 30 * 86_400_000);
  await refreshDevice(store, device.id, device.managementToken, { ...candidate, space: 'changed' }, { fetch: backend('changed'), clock });
  const stale = await prepareNewDeviceSampleAccount(device, { ...options, space: 'changed' }, clock);
  assert.ok(stale);
  assert.equal(await approveSamplePairing(store, stale.account, { ...input, space: 'changed', password: stale.password }, clock), false);
  await revokeDevice(store, device.id, device.managementToken, clock);
  assert.equal(await approveSamplePairing(store, stale.account, { ...input, space: 'changed', password: stale.password }, clock), false);
});

async function setup() {
  const store = new MemoryStore();
  const device = await enrollDevice(store, candidate, { fetch: backend(), clock });
  assert.ok(device);
  const before = JSON.stringify([...store.data]);
  const issued = await issueSampleAccount(store, device.id, device.managementToken,
    { username: 'reviewer', resource, expiresAt: 50_000 }, clock);
  assert.ok(issued);
  assert.equal(JSON.stringify([...store.data]), before, 'provisioning must not enroll or alter devices');
  const pair = await beginPairing(store, { authorizationId: 'a'.repeat(64), clientId: 'synthetic-client',
    resource, scopes: ['wenlan:query'] }, resource, now);
  return { store, device, issued, pair, input: { username: issued.account.username, password: issued.password,
    pairingId: pair.pairingId, browserSecret: pair.browserSecret, approved: true,
    clientId: 'synthetic-client', resource, space: candidate.space, access: 'query' } };
}

test('generated sample credentials are separate and approve only a live consented pairing', async () => {
  const { store, device, issued, pair, input } = await setup();
  assert.match(issued.password, /^[a-f0-9]{64}$/);
  assert.notEqual(issued.password, device.managementToken);
  assert.notEqual(issued.password, candidate.backendToken);
  assert(!JSON.stringify(issued.account).includes(issued.password));
  assert(!JSON.stringify([...store.data]).includes(issued.password));
  assert.equal(await authenticateDevice(store, device.id, issued.password, clock), null);
  assert.equal(await consumePairing(store, pair.pairingId, pair.browserSecret, clock), null);
  assert.equal(await approveSamplePairing(store, issued.account, input, clock), true);
  const consumed = await consumePairing(store, pair.pairingId, pair.browserSecret, clock);
  assert.equal(consumed?.grant.connectorId, device.id);
  assert.equal(consumed?.grant.space, candidate.space);
  assert.deepEqual(consumed?.grant.scopes, ['wenlan:query']);
  assert.equal(consumed?.clientId, input.clientId);
  assert.equal(await approveSamplePairing(store, issued.account, input, clock), false);
  assert.equal(await consumePairing(store, pair.pairingId, pair.browserSecret, clock), null);
});

test('only an operator-made write account grants writing, and only as shown', async () => {
  const { store, device, pair, input } = await setup();
  const issued = await issueSampleAccount(store, device.id, device.managementToken,
    { username: 'reviewer', resource, expiresAt: 50_000, access: 'write' }, clock);
  assert.equal(issued?.account.access, 'write');
  const login = { ...input, password: issued!.password };
  assert.equal(await approveSamplePairing(store, issued!.account, login, clock), false, 'the page showed search only');
  assert.equal(await approveSamplePairing(store, issued!.account, { ...login, access: 'write' }, clock), true);
  const consumed = await consumePairing(store, pair.pairingId, pair.browserSecret, clock);
  assert.deepEqual(consumed?.grant.scopes, ['wenlan:query', 'wenlan:write']);
  assert.equal(consumed?.grant.space, candidate.space);
  const prepared = await prepareNewDeviceSampleAccount(device, { username: 'reviewer', resource, space: '*', access: 'write' }, clock);
  assert.equal(prepared?.account.access, 'write');
});

test('wrong login, cookie, consent and scope cannot mutate a pairing', async () => {
  const { store, issued, input } = await setup();
  const before = JSON.stringify([...store.data]);
  for (const delta of [
    { username: 'other' }, { password: 'c'.repeat(64) }, { password: 'short-password' },
    { password: issued.account.passwordHash }, { approved: false },
    { browserSecret: 'd'.repeat(64) }, { pairingId: 'e'.repeat(64) },
    { clientId: 'other-client' }, { space: 'private' }, { resource: 'https://other.example/mcp' },
    { access: 'write' }, { access: '' },
  ]) {
    assert.equal(await approveSamplePairing(store, issued.account, { ...input, ...delta }, clock), false);
    assert.equal(JSON.stringify([...store.data]), before);
  }
  assert.equal(await approveSamplePairing(store, { ...issued.account, username: 'renamed' }, input, clock), false);
  assert.equal(await approveSamplePairing(store, issued.account, input, clock), true);
});

test('provisioning requires live device ownership and bounded account lifetime', async () => {
  const { store, device } = await setup();
  const options = { username: 'reviewer', resource, expiresAt: 50_000 };
  assert.equal(await issueSampleAccount(store, device.id, candidate.backendToken, options, clock), null);
  for (const delta of [
    { username: '' }, { username: 'reviewer@example.com' }, { expiresAt: now },
    { expiresAt: NaN }, { expiresAt: now + MAX_ACCOUNT_TTL_MS + 1 },
    { resource: 'http://wenlan-relay.example/mcp' },
    { resource: 'https://user:secret@wenlan-relay.example/mcp' },
    { resource: `${resource}?token=secret` }, { resource: `${resource}#ignored` },
  ]) assert.equal(await issueSampleAccount(store, device.id, device.managementToken, { ...options, ...delta }, clock), null);
  assert.equal(await issueSampleAccount(store, device.id, device.managementToken,
    { ...options, expiresAt: 86_405_000 }, () => 86_401_001), null);
  store.data.set(connectorKey(device.id), { ...store.data.get(connectorKey(device.id)) as object, expiresAt: Infinity });
  assert.equal(await issueSampleAccount(store, device.id, device.managementToken, options, clock), null);
});

test('malformed or disabled account bindings fail closed', async () => {
  const { store, issued, input } = await setup();
  for (const value of [undefined, null, [], 'account', {}, { ...issued.account, extra: true },
    { ...issued.account, access: 'admin' }, { ...issued.account, access: undefined },
    { ...issued.account, passwordHash: 'not-a-digest' }, { ...issued.account, generation: -1 },
    { ...issued.account, generation: 0.5 }, { ...issued.account, space: '' },
    { ...issued.account, expiresAt: Infinity }, { ...issued.account, resource: 'https://elsewhere.example/not-mcp' }]) {
    assert.equal(parseSampleAccount(value), null);
    assert.equal(await approveSamplePairing(store, value, input, clock), false);
  }
  assert.equal(await approveSamplePairing(store, { ...issued.account, expiresAt: now }, input, clock), false);
});

test('revocation, rotation, route expiry and scope change invalidate sample authority', async t => {
  for (const action of ['revoke', 'rotate', 'scope', 'expired', 'other-device'] as const) {
    await t.test(action, async () => {
      const { store, device, issued, input } = await setup();
      if (action === 'revoke') await revokeDevice(store, device.id, device.managementToken, clock);
      if (action === 'rotate') await rotateDeviceCredential(store, device.id, device.managementToken, clock);
      if (action === 'scope') await refreshDevice(store, device.id, device.managementToken,
        { ...candidate, space: 'private' }, { fetch: backend('private'), clock });
      if (action === 'expired') store.data.set(connectorKey(device.id),
        { ...store.data.get(connectorKey(device.id)) as object, expiresAt: now });
      if (action === 'other-device') {
        const other = await enrollDevice(store, candidate, { fetch: backend(), clock });
        assert.ok(other);
        issued.account.deviceId = other.id;
      }
      assert.equal(await approveSamplePairing(store, issued.account, input, clock), false);
    });
  }
});

test('same-boundary tunnel renewal preserves sample login without granting management', async () => {
  const { store, device, issued, input } = await setup();
  assert.equal(await refreshDevice(store, device.id, device.managementToken,
    { ...candidate, tunnelOrigin: 'https://replacement.trycloudflare.com' }, { fetch: backend(), clock }), true);
  assert.equal(await approveSamplePairing(store, issued.account, input, clock), true);
  assert.equal(await revokeDevice(store, device.id, issued.password, clock), false);
});

test('state changes after login authentication cannot race pairing approval', async t => {
  for (const action of ['revoke', 'rotate', 'scope', 'cancel', 'expire'] as const) await t.test(action, async () => {
    const { store, device, issued, input } = await setup();
    let transactions = 0;
    let time = now;
    const racing: PairingStore = {
      async transaction(operation) {
        transactions++;
        if (transactions === 3) {
          if (action === 'revoke') await revokeDevice(store, device.id, device.managementToken, () => time);
          if (action === 'rotate') await rotateDeviceCredential(store, device.id, device.managementToken, () => time);
          if (action === 'scope') await refreshDevice(store, device.id, device.managementToken,
            { ...candidate, space: 'private' }, { fetch: backend('private'), clock: () => time });
          if (action === 'cancel') await cancelPairing(store, input.pairingId, input.browserSecret, time);
          if (action === 'expire') time = issued.account.expiresAt;
        }
        return store.transaction(operation);
      },
    };
    assert.equal(await approveSamplePairing(racing, issued.account, input, () => time), false);
    assert.equal(transactions, 3, 'interleave between identity read and the approval write');
    assert.equal(await consumePairing(store, input.pairingId, input.browserSecret, () => time), null);
  });
});

test('one pairing cannot be approved concurrently twice', async () => {
  const { store, issued, input } = await setup();
  const results = await Promise.all([
    approveSamplePairing(store, issued.account, input, clock),
    approveSamplePairing(store, issued.account, input, clock),
  ]);
  assert.deepEqual(results.sort(), [false, true]);
});

test('a list of reviewer logins shares one consent shape, or enables none', async () => {
  const { device } = await setup();
  const options = { username: 'reviewer', resource, space: candidate.space, access: 'write' as const };
  const one = (await prepareNewDeviceSampleAccount(device, options, clock))!;
  const two = (await prepareNewDeviceSampleAccount(device, { ...options, username: 'muse-review' }, clock))!;
  // One account, as already deployed, keeps working unchanged.
  assert.deepEqual(parseSampleAccounts(one.account), [one.account]);
  assert.deepEqual(parseSampleAccounts([one.account, two.account]), [one.account, two.account]);
  // A separate made-up device is fine; a different consent shape is not,
  // because the page shows one Space and access before a username is typed.
  assert.ok(parseSampleAccounts([one.account, { ...two.account, deviceId: 'd'.repeat(64), generation: 3 }]));
  for (const changed of [{ space: 'other' }, { resource: 'https://other.example/mcp' },
    { username: 'reviewer' }, { passwordHash: 'nope' }, { extra: true }]) {
    assert.equal(parseSampleAccounts([one.account, { ...two.account, ...changed }]), null, JSON.stringify(changed));
  }
  const { access: _write, ...query } = two.account;
  assert.equal(parseSampleAccounts([one.account, query]), null, 'mixed access');
  assert.equal(parseSampleAccounts([]), null);
  assert.equal(parseSampleAccounts('reviewer'), null);
  const many = Array.from({ length: MAX_SAMPLE_ACCOUNTS + 1 }, (_, index) =>
    ({ ...one.account, username: `reviewer-${index}` }));
  assert.equal(parseSampleAccounts(many), null);
  assert.equal(parseSampleAccounts(many.slice(1))?.length, MAX_SAMPLE_ACCOUNTS);
});

test('a reviewer login lives 30 days by default, or about a year when asked', async () => {
  const { store, device } = await setup();
  const options = { username: 'reviewer', resource, space: candidate.space };
  const long = await prepareNewDeviceSampleAccount(device,
    { ...options, expiresAt: now + MAX_ACCOUNT_TTL_MS }, clock);
  assert.equal(long?.account.expiresAt, now + MAX_ACCOUNT_TTL_MS,
    'an explicit lifetime may outlive the enrollment credential');
  for (const expiresAt of [now, now - 1, NaN, now + MAX_ACCOUNT_TTL_MS + 1, now + 0.5]) {
    assert.equal(await prepareNewDeviceSampleAccount(device, { ...options, expiresAt }, clock), null, String(expiresAt));
  }
  const issued = await issueSampleAccount(store, device.id, device.managementToken,
    { username: 'muse-review', resource, expiresAt: now + MAX_ACCOUNT_TTL_MS }, clock);
  assert.equal(issued?.account.expiresAt, now + MAX_ACCOUNT_TTL_MS);
});

test('extending a made-up device keeps its credential, generation and grants', async () => {
  const { store, device } = await setup();
  const day = 86_400_000;
  const prepared = (await prepareNewDeviceSampleAccount(device,
    { username: 'muse-review', resource, space: candidate.space, expiresAt: now + MAX_ACCOUNT_TTL_MS }, clock))!.account;
  // The grant below runs on the real clock, so the login does too.
  const account = { ...prepared, expiresAt: Date.now() + MAX_ACCOUNT_TTL_MS };
  // A grant claimed against this device, with the credential about to lapse:
  // the device is what caps it, and extension is what un-caps it.
  const grant = { subject: device.id, connectorId: device.id, space: candidate.space, generation: 0 };
  const identity = { grantId: 'grant-sample', clientId: 'client-sample' };
  await replaceClientAuthorization(store, device.id, identity.clientId, 'e'.repeat(64));
  assert.equal(await claimAuthorizationGrant(store, identity, grant, 'e'.repeat(64)), true);
  const soon = Date.now() + day;
  await store.transaction(async tx => {
    const record = (await tx.get<Record<string, unknown>>(deviceKey(device.id)))!;
    await tx.put(deviceKey(device.id), { ...record, expiresAt: soon });
  });
  assert.equal(await authorizationGrantEnd(store, identity, grant), soon);
  const extended = await extendSampleDevice(store, [[account]], device.id, device.managementToken);
  assert.ok(extended && extended.expiresAt > soon + 80 * day, 'a bounded 90-day step from now');
  assert.ok(extended.expiresAt <= Date.now() + 90 * day);
  assert.equal(await authorizationGrantActive(store, identity, grant), true);
  assert.ok((await authorizationGrantEnd(store, identity, grant))! > soon + 80 * day,
    'the grant keeps its own cap instead of dying with the credential');
  // Same credential, same generation: the login and every grant still match.
  const live = await authenticateDevice(store, device.id, device.managementToken);
  assert.equal(live?.generation, 0);
  assert.equal(live?.credentialExpiresAt, extended.expiresAt);
  // Idempotent at the same moment, and never past the login that pins it.
  assert.deepEqual(await extendSampleDevice(store, [[account]], device.id, device.managementToken,
    () => extended.expiresAt - 90 * day), extended);
  const short = { ...account, expiresAt: extended.expiresAt + 10 * day };
  assert.deepEqual(await extendSampleDevice(store, [[short]], device.id, device.managementToken,
    () => extended.expiresAt - day), { expiresAt: short.expiresAt }, 'capped by the login');
  assert.deepEqual(await extendSampleDevice(store, [[{ ...account, expiresAt: extended.expiresAt + day }]],
    device.id, device.managementToken, () => extended.expiresAt), { expiresAt: short.expiresAt },
    'a shorter login never shrinks the credential');
  // One library, a login on each host: the longer one decides, in any order.
  for (const lists of [[[short], [account]], [[account], [short]]]) {
    assert.ok((await extendSampleDevice(store, lists, device.id, device.managementToken,
      () => extended.expiresAt - day))!.expiresAt > short.expiresAt);
  }
});

test('no other device can be extended, and a lapsed one cannot be revived', async () => {
  const { store, device } = await setup();
  const day = 86_400_000;
  const account = (await prepareNewDeviceSampleAccount(device,
    { username: 'muse-review', resource, space: candidate.space, expiresAt: now + MAX_ACCOUNT_TTL_MS }, clock))!.account;
  const at = (time: number) => () => time;
  // A person's real device is in no sample binding.
  const real = await enrollDevice(store, { ...candidate, tunnelOrigin: 'https://real.trycloudflare.com' },
    { fetch: backend(), clock });
  assert.ok(real);
  assert.equal(await extendSampleDevice(store, [[account]], real.id, real.managementToken, clock), null);
  assert.equal(await extendSampleDevice(store, [], device.id, device.managementToken, clock), null);
  assert.equal(await extendSampleDevice(store, ['nope', null], device.id, device.managementToken, clock), null);
  assert.equal(await extendSampleDevice(store, [[account]], device.id, 'f'.repeat(64), clock), null);
  assert.equal(await extendSampleDevice(store, [[account]], device.id, candidate.backendToken, clock), null);
  // A binding that no longer matches the live device pins nothing.
  for (const changed of [{ generation: 1 }, { space: 'other' }, { managementHash: 'a'.repeat(64) },
    { expiresAt: now + day }]) {
    assert.equal(await extendSampleDevice(store, [[{ ...account, ...changed }]], device.id,
      device.managementToken, at(now + 2 * day)), null, JSON.stringify(changed));
  }
  // After the wall there is nothing to extend; rotation ends the binding too.
  assert.equal(await extendSampleDevice(store, [[account]], device.id, device.managementToken,
    at(device.expiresAt)), null);
  const rotated = await rotateDeviceCredential(store, device.id, device.managementToken, clock);
  assert.ok(rotated);
  assert.equal(await extendSampleDevice(store, [[account]], device.id, rotated.managementToken, clock), null);
});

test('only a grant still pinned to a made-up write library is a sample write grant', async () => {
  const { store, device } = await setup();
  const day = 86_400_000;
  const prepared = (await prepareNewDeviceSampleAccount(device,
    { username: 'muse-review', resource, space: candidate.space, access: 'write',
      expiresAt: now + MAX_ACCOUNT_TTL_MS }, clock))!.account;
  const grant = { connectorId: device.id, space: candidate.space, generation: 0 };
  assert.equal(await sampleWriteGrant(store, [prepared], grant, clock), true);
  // A person's real device is in no sample binding, however it is described.
  const real = await enrollDevice(store, { ...candidate, tunnelOrigin: 'https://real.trycloudflare.com' },
    { fetch: backend(), clock });
  assert.ok(real);
  assert.equal(await sampleWriteGrant(store, [prepared],
    { connectorId: real.id, space: candidate.space, generation: 0 }, clock), false);
  // Nor is this device under another Space, generation or configuration.
  for (const [accounts, as, at] of [
    [[prepared], { ...grant, space: 'other' }, clock],
    [[prepared], { ...grant, space: '*' }, clock],
    [[prepared], { ...grant, generation: 1 }, clock],
    [[prepared], { ...grant, connectorId: 'f'.repeat(64) }, clock],
    [[], grant, clock],
    ['nope', grant, clock],
    [undefined, grant, clock],
    // A search-only login buys no write room, and a lapsed one pins nothing.
    [[Object.fromEntries(Object.entries(prepared).filter(([key]) => key !== 'access'))], grant, clock],
    [[prepared], grant, () => prepared.expiresAt],
    [[{ ...prepared, managementHash: 'a'.repeat(64) }], grant, clock],
    [[{ ...prepared, generation: 1 }], grant, clock],
  ] as Array<[unknown, typeof grant, () => number]>) {
    assert.equal(await sampleWriteGrant(store, accounts, as, at), false, JSON.stringify([accounts, as]));
  }
  assert.equal(await sampleWriteGrant(store, [prepared], grant, () => now + day), true);
  // Rotation and revocation end it, as they end the login itself.
  const rotated = await rotateDeviceCredential(store, device.id, device.managementToken, clock);
  assert.ok(rotated);
  assert.equal(await sampleWriteGrant(store, [prepared], grant, clock), false);
  const second = await setup();
  const login = (await prepareNewDeviceSampleAccount(second.device,
    { username: 'muse-review', resource, space: candidate.space, access: 'write' }, clock))!.account;
  const secondGrant = { connectorId: second.device.id, space: candidate.space, generation: 0 };
  assert.equal(await sampleWriteGrant(second.store, [login], secondGrant, clock), true);
  await revokeDevice(second.store, second.device.id, second.device.managementToken, clock);
  assert.equal(await sampleWriteGrant(second.store, [login], secondGrant, clock), false);
});
