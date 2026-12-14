// SPDX-License-Identifier: Apache-2.0
import type { PairingStore, Transaction } from './pairing.ts';

export const AUTHORITY_RECORD_LIMIT = 8192;
export const RECOVERY_RECEIPT_LIMIT = 8192;
export const AUTHORITY_VALUE_BYTES = 32 * 1024;
export const CAPACITY_KEY = 'maintenance:capacity:authority';
export const RECOVERY_CAPACITY_KEY = 'maintenance:capacity:recovery';
export const RECOVERY_LIMIT_KEY = 'maintenance:capacity:recovery-limit';
const LEGACY_CAPACITY_KEY = 'maintenance:capacity';
const CURSOR_KEY = 'maintenance:cursor';
const metadata = new Set([CAPACITY_KEY, RECOVERY_CAPACITY_KEY, RECOVERY_LIMIT_KEY, LEGACY_CAPACITY_KEY, CURSOR_KEY]);
const protectedMetadata = new Set([CAPACITY_KEY, RECOVERY_CAPACITY_KEY, RECOVERY_LIMIT_KEY, LEGACY_CAPACITY_KEY]);
const counted = (key: string) => !metadata.has(key);
const recoveryRecord = (key: string, value: unknown) => key.startsWith('device:')
  && !!value && typeof value === 'object'
  && ((value as { pendingReverse?: unknown }).pendingReverse !== undefined
    || (value as { expiredPendingReverse?: unknown }).expiredPendingReverse === true);

export class AuthorityCapacityError extends Error {
  constructor() { super('Authority capacity unavailable'); }
}

/** Count normal authority and reverse-enrollment recovery records independently.
 * Pending enrollments reserve a receipt slot at admission and retain it through
 * expiry, so cleanup cannot exhaust or strand normal authority capacity.
 */
export function boundedStore(
  source: PairingStore, limit = AUTHORITY_RECORD_LIMIT, recoveryLimit = RECOVERY_RECEIPT_LIMIT,
): PairingStore {
  if (!Number.isSafeInteger(limit) || limit < 1 || limit > AUTHORITY_RECORD_LIMIT
    || !Number.isSafeInteger(recoveryLimit) || recoveryLimit < 1 || recoveryLimit > RECOVERY_RECEIPT_LIMIT) {
    throw new Error('Invalid authority limit');
  }
  return {
    transaction: operation => source.transaction(async tx => {
      let authorityCount = await tx.get<number>(CAPACITY_KEY);
      let recoveryCount = await tx.get<number>(RECOVERY_CAPACITY_KEY);
      if (authorityCount === undefined && recoveryCount === undefined) {
        // Reclassify existing records once. This also migrates the legacy
        // combined counter without trusting it to distinguish receipt records.
        authorityCount = 0;
        recoveryCount = 0;
        let after: string | undefined;
        while (true) {
          const entries = await tx.list({ prefix: '', limit: 128, ...(after ? { startAfter: after } : {}) });
          for (const [key, value] of entries) {
            if (!counted(key)) continue;
            if (recoveryRecord(key, value)) recoveryCount++;
            else authorityCount++;
          }
          if (authorityCount > limit || recoveryCount > recoveryLimit) throw new AuthorityCapacityError();
          if (entries.size < 128) break;
          after = [...entries.keys()].at(-1)!;
        }
        await tx.put(CAPACITY_KEY, authorityCount);
        await tx.put(RECOVERY_CAPACITY_KEY, recoveryCount);
        await tx.put(RECOVERY_LIMIT_KEY, recoveryLimit);
      } else if (authorityCount === undefined || recoveryCount === undefined) {
        throw new AuthorityCapacityError();
      }
      let savedRecoveryLimit = await tx.get<number>(RECOVERY_LIMIT_KEY);
      if (savedRecoveryLimit === undefined) {
        // Upgrade records from the first split-counter schema, which did not
        // persist the configured receipt limit alongside its count.
        savedRecoveryLimit = recoveryLimit;
        await tx.put(RECOVERY_LIMIT_KEY, savedRecoveryLimit);
      }
      if (!Number.isSafeInteger(authorityCount) || authorityCount < 0 || authorityCount > limit
        || !Number.isSafeInteger(recoveryCount) || recoveryCount < 0 || recoveryCount > recoveryLimit
        || savedRecoveryLimit !== recoveryLimit) {
        throw new AuthorityCapacityError();
      }
      const baseline = new Map<string, Promise<unknown>>();
      const track = (key: string) => {
        if (protectedMetadata.has(key)) throw new AuthorityCapacityError();
        if (counted(key) && !baseline.has(key)) baseline.set(key, tx.get(key));
      };
      const bounded: Transaction = {
        get: key => tx.get(key),
        list: options => tx.list(options),
        put: async (key, value) => {
          const encoded = JSON.stringify(value);
          if (encoded === undefined || new TextEncoder().encode(encoded).byteLength > AUTHORITY_VALUE_BYTES) {
            throw new AuthorityCapacityError();
          }
          track(key);
          if (baseline.has(key)) await baseline.get(key);
          await tx.put(key, value);
        },
        delete: async key => {
          track(key);
          if (baseline.has(key)) await baseline.get(key);
          return tx.delete(key);
        },
      };
      const result = await operation(bounded);
      let nextAuthority = authorityCount;
      let nextRecovery = recoveryCount;
      for (const [key, existed] of baseline) {
        const before = await existed;
        const after = await tx.get(key);
        nextAuthority += Number(after !== undefined && !recoveryRecord(key, after))
          - Number(before !== undefined && !recoveryRecord(key, before));
        nextRecovery += Number(after !== undefined && recoveryRecord(key, after))
          - Number(before !== undefined && recoveryRecord(key, before));
      }
      // Check both final budgets before committing either counter. Throwing
      // rolls back every write, including partial device/session pairs.
      if (!Number.isSafeInteger(nextAuthority) || nextAuthority < 0 || nextAuthority > limit
        || !Number.isSafeInteger(nextRecovery) || nextRecovery < 0 || nextRecovery > recoveryLimit) {
        throw new AuthorityCapacityError();
      }
      if (nextAuthority !== authorityCount) await tx.put(CAPACITY_KEY, nextAuthority);
      if (nextRecovery !== recoveryCount) await tx.put(RECOVERY_CAPACITY_KEY, nextRecovery);
      return result;
    }),
  };
}
