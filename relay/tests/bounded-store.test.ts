// SPDX-License-Identifier: Apache-2.0
import assert from 'node:assert/strict';
import test from 'node:test';
import { boundedStore, CAPACITY_KEY, RECOVERY_CAPACITY_KEY, AUTHORITY_VALUE_BYTES, AuthorityCapacityError } from '../src/bounded-store.ts';
import { maintainAuthority } from '../src/cleanup.ts';
import { prepareReverseDevice } from '../src/reverse-devices.ts';
import { revokeDevice, type DeviceRecord } from '../src/devices.ts';
import { MemoryStore } from './fixtures/memory-store.ts';

test('capacity rejects a whole transaction, not just its final insert', async () => {
  const raw = new MemoryStore();
  const store = boundedStore(raw, 2);
  await store.transaction(tx => tx.put('existing', { enabled: true }));
  await assert.rejects(store.transaction(async tx => {
    await tx.put('existing', { enabled: false });
    await tx.put('device:new', {});
    await tx.put('connector:new', {});
  }), AuthorityCapacityError);
  assert.equal(raw.data.get(CAPACITY_KEY), 1);
  assert.deepEqual(raw.data.get('existing'), { enabled: true });
  assert.equal(raw.data.has('device:new'), false);
  assert.equal(raw.data.has('connector:new'), false);
});

test('full capacity permits reads, revocation updates, cleanup and replacement', async () => {
  const raw = new MemoryStore();
  const store = boundedStore(raw, 1);
  await store.transaction(tx => tx.put('device:old', { enabled: true }));
  await store.transaction(async tx => {
    assert.deepEqual(await tx.get('device:old'), { enabled: true });
    await tx.put('device:old', { enabled: false });
    await tx.put('maintenance:cursor', { after: '', hadRecords: true });
  });
  assert.equal(raw.data.get(CAPACITY_KEY), 1);
  await store.transaction(async tx => {
    await tx.put('device:new', {});
    assert.equal(await tx.delete('device:old'), true);
    assert.equal(await tx.delete('missing'), false);
  });
  assert.equal(raw.data.get(CAPACITY_KEY), 1);
  await store.transaction(tx => tx.delete('device:new'));
  assert.equal(raw.data.get(CAPACITY_KEY), 0);
});

test('repeated and concurrent operations on one key count its final existence once', async () => {
  const raw = new MemoryStore();
  const store = boundedStore(raw, 1);
  await store.transaction(async tx => {
    await Promise.all([tx.put('same', 1), tx.put('same', 2)]);
    await tx.delete('same');
    await tx.put('same', 3);
  });
  assert.equal(raw.data.get(CAPACITY_KEY), 1);
  assert.equal(raw.data.get('same'), 3);
  const results = await Promise.allSettled(Array.from({ length: 12 }, (_, n) =>
    store.transaction(tx => tx.put(`other:${n}`, {}))));
  assert(results.every(result => result.status === 'rejected' && result.reason instanceof AuthorityCapacityError));
  assert.equal(raw.data.size, 4);
});

test('bootstrap counts unknown records in bounded pages; restart uses durable count', async () => {
  const raw = new MemoryStore();
  for (let n = 0; n < 260; n++) raw.data.set(`unknown:${n.toString().padStart(3, '0')}`, {});
  raw.data.set('maintenance:cursor', { after: '' });
  const store = boundedStore(raw, 261);
  await store.transaction(tx => tx.put('device:new', {}));
  assert.equal(raw.data.get(CAPACITY_KEY), 261);
  const restarted = boundedStore(raw, 261);
  await assert.rejects(restarted.transaction(tx => tx.put('extra', {})), AuthorityCapacityError);
  assert(raw.data.has('unknown:259'));
});

test('missing or invalid accounting cannot silently admit an oversized legacy store', async () => {
  const raw = new MemoryStore();
  raw.data.set('old:1', {});
  raw.data.set('old:2', {});
  await assert.rejects(boundedStore(raw, 1).transaction(tx => tx.get('old:1')), AuthorityCapacityError);
  assert.equal(raw.data.has(CAPACITY_KEY), false);
  for (const invalid of [-1, 1.5, NaN, '2', 3]) {
    raw.data.set(CAPACITY_KEY, invalid);
    await assert.rejects(boundedStore(raw, 2).transaction(tx => tx.put('new', {})), AuthorityCapacityError);
    assert.equal(raw.data.has('new'), false);
  }
});

test('record bytes and accounting metadata are guarded on both insertion and update', async () => {
  const raw = new MemoryStore();
  const store = boundedStore(raw, 2);
  await store.transaction(tx => tx.put('device', 'small'));
  for (const value of ['x'.repeat(AUTHORITY_VALUE_BYTES), '\u4e2d'.repeat(AUTHORITY_VALUE_BYTES / 2), undefined]) {
    await assert.rejects(store.transaction(tx => tx.put('device', value)), AuthorityCapacityError);
    assert.equal(raw.data.get('device'), 'small');
  }
  await assert.rejects(store.transaction(tx => tx.put(CAPACITY_KEY, 0)), AuthorityCapacityError);
  await assert.rejects(store.transaction(tx => tx.delete(CAPACITY_KEY)), AuthorityCapacityError);
  assert.equal(raw.data.get(CAPACITY_KEY), 1);
});

test('recovery receipts use a separate bounded budget from authority records', async () => {
  const raw = new MemoryStore();
  const store = boundedStore(raw, 1, 2);
  await store.transaction(tx => tx.put('device:active', { enabled: true }));
  await store.transaction(tx => tx.put('device:expired-one', { enabled: false, expiredPendingReverse: true }));
  await store.transaction(tx => tx.put('device:expired-two', { enabled: false, expiredPendingReverse: true }));
  await assert.rejects(store.transaction(tx => tx.put('device:expired-three', {
    enabled: false, expiredPendingReverse: true,
  })), AuthorityCapacityError);
  await assert.rejects(store.transaction(tx => tx.put('other:authority', {})), AuthorityCapacityError);
  assert.equal(raw.data.get('device:active')?.enabled, true);
  assert.equal(raw.data.get('device:expired-one')?.expiredPendingReverse, true);
  assert.equal(raw.data.get('device:expired-two')?.expiredPendingReverse, true);
  assert.equal(raw.data.has('device:expired-three'), false);
  assert.equal(raw.data.has('other:authority'), false);
});

test('cleanup moves an abandoned enrollment without changing either budget', async () => {
  const raw = new MemoryStore();
  const store = boundedStore(raw, 1, 1);
  const now = 1_800_000_000_000;
  await store.transaction(tx => tx.put('authority:existing', { enabled: true }));
  const credential = await prepareReverseDevice(store, { backendToken: 'b'.repeat(43), space: 'review' }, () => now);
  assert(credential);
  assert.equal(raw.data.get(CAPACITY_KEY), 1);
  assert.equal(raw.data.get(RECOVERY_CAPACITY_KEY), 1);
  await maintainAuthority(store, async () => {}, credential.pendingUntil);
  assert.equal(raw.data.get(CAPACITY_KEY), 1);
  assert.equal(raw.data.get(RECOVERY_CAPACITY_KEY), 1);
  assert.equal((raw.data.get(`device:${credential.id}`) as { expiredPendingReverse?: boolean }).expiredPendingReverse, true);

});

test('reverse enrollment reserves recovery capacity before cleanup and can retry after it frees', async () => {
  const raw = new MemoryStore();
  const store = boundedStore(raw, 1, 1);
  const now = 1_800_000_000_000;
  const candidate = { backendToken: 'b'.repeat(43), space: 'review' };
  await store.transaction(tx => tx.put('authority:full', { enabled: true }));
  const first = await prepareReverseDevice(store, candidate, () => now);
  assert(first);
  await assert.rejects(prepareReverseDevice(store, candidate, () => now), AuthorityCapacityError);
  assert.equal(raw.data.get(CAPACITY_KEY), 1);
  assert.equal(raw.data.get(RECOVERY_CAPACITY_KEY), 1);

  const sweep = await maintainAuthority(store, async () => {}, first.pendingUntil);
  assert.equal(sweep.more, true);
  assert.equal((raw.data.get(`device:${first.id}`) as DeviceRecord).expiredPendingReverse, true);
  assert.equal(raw.data.get(CAPACITY_KEY), 1);
  assert.equal(raw.data.get(RECOVERY_CAPACITY_KEY), 1);

  assert.equal(await revokeDevice(store, first.id, first.managementToken, () => now + 1), true);
  const retry = await prepareReverseDevice(store, candidate, () => now + 2);
  assert(retry);
  assert.equal(raw.data.get(CAPACITY_KEY), 1);
  assert.equal(raw.data.get(RECOVERY_CAPACITY_KEY), 1);
});
