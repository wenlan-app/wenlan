// SPDX-License-Identifier: Apache-2.0
import { hashSecret, randomSecret } from '../secrets.ts';
import type { Identity } from './github.ts';

const DAY_MS = 24 * 60 * 60 * 1000;
/** A computer that was not used this long signs in again. */
export const SESSION_MS = 180 * DAY_MS;
/** More than anyone has. The one unused longest gives way. */
const MOST_DEVICES = 50;

/** The computer a request comes from. */
export interface Here { account: string; device: string }
/** Why a session opens nothing: the person ended it on purpose, or it is old,
 * replaced or never was one. Only the first is a reason to stop syncing. */
export type Over = 'removed' | 'signed_out';

export interface AccountView {
  sign_ins: { provider: string; login: string }[];
  library: string | null;
  computers: { id: string; name: string; here: boolean; seen_at: number }[];
}

export class Accounts {
  constructor(private db: D1Database, private now = Date.now()) {}

  /** Find or make the account of this identity, and sign this computer in to
   * it. All of it happens or none; signing in twice at once makes one account.
   */
  async signIn(who: Identity, device: { id: string; name: string }): Promise<{ session: string; here: Here }> {
    const session = randomSecret();
    const mine = 'SELECT account_id FROM identities WHERE provider = ?1 AND subject = ?2';
    const added = crypto.randomUUID();
    const results = await this.db.batch<{ account_id: string }>([
      this.db.prepare(`INSERT INTO accounts (id) SELECT ?3 WHERE NOT EXISTS (${mine})`)
        .bind(who.provider, who.subject, added),
      this.db.prepare(`INSERT INTO identities (provider, subject, account_id, login) VALUES (?1, ?2, ?3, ?4)
        ON CONFLICT (provider, subject) DO UPDATE SET login = excluded.login`)
        .bind(who.provider, who.subject, added, who.login),
      this.db.prepare(`INSERT INTO devices (account_id, id, name, session_hash, seen_at)
        SELECT account_id, ?3, ?4, ?5, ?6 FROM identities WHERE provider = ?1 AND subject = ?2
        ON CONFLICT (account_id, id) DO UPDATE SET
          name = excluded.name, session_hash = excluded.session_hash, seen_at = excluded.seen_at
        RETURNING account_id`)
        .bind(who.provider, who.subject, device.id, device.name, await hashSecret(session), this.now),
      this.db.prepare(`DELETE FROM devices WHERE account_id = (${mine}) AND (seen_at <= ?3 OR id NOT IN (
        SELECT id FROM devices WHERE account_id = (${mine}) ORDER BY seen_at DESC, id = ?4 DESC LIMIT ?5))`)
        .bind(who.provider, who.subject, this.now - SESSION_MS, device.id, MOST_DEVICES),
      this.forgetEnded(),
    ]);
    return { session, here: { account: results[2].results[0].account_id, device: device.id } };
  }

  /** Whose session this is, or why it is nobody's. */
  async whoIs(session: string): Promise<Here | Over> {
    const hash = await hashSecret(session);
    const found = await this.db.prepare(
      'SELECT account_id, id, seen_at FROM devices WHERE session_hash = ?1 AND seen_at > ?2')
      .bind(hash, this.now - SESSION_MS)
      .first<{ account_id: string; id: string; seen_at: number }>();
    if (!found) {
      const ended = await this.db.prepare('SELECT 1 FROM ended WHERE session_hash = ?1').bind(hash).first();
      return ended ? 'removed' : 'signed_out';
    }
    if (found.seen_at < this.now - DAY_MS) {
      await this.db.prepare('UPDATE devices SET seen_at = ?3 WHERE account_id = ?1 AND id = ?2')
        .bind(found.account_id, found.id, this.now).run();
    }
    return { account: found.account_id, device: found.id };
  }

  async view(here: Here): Promise<AccountView> {
    const ask = (sql: string) => this.db.prepare(sql).bind(here.account);
    const [account, identities, devices] = await this.db.batch<any>([
      ask('SELECT library FROM accounts WHERE id = ?1'),
      ask('SELECT provider, login FROM identities WHERE account_id = ?1 ORDER BY provider'),
      this.db.prepare('SELECT id, name, seen_at FROM devices WHERE account_id = ?1 AND seen_at > ?2 ORDER BY name, id')
        .bind(here.account, this.now - SESSION_MS),
    ]);
    return {
      sign_ins: identities.results,
      library: account.results[0]?.library ?? null,
      computers: devices.results.map(device => ({ ...device, here: device.id === here.device })),
    };
  }

  /** False when it opens another account, or this one has a sign-in of that
   * kind already. Two accounts are never joined.
   */
  async addIdentity(here: Here, who: Identity): Promise<boolean> {
    const [, owned] = await this.db.batch([
      this.db.prepare(`INSERT INTO identities (provider, subject, account_id, login)
        SELECT ?1, ?2, id, ?4 FROM accounts WHERE id = ?3 ON CONFLICT DO NOTHING`)
        .bind(who.provider, who.subject, here.account, who.login),
      this.db.prepare('SELECT 1 FROM identities WHERE provider = ?1 AND subject = ?2 AND account_id = ?3')
        .bind(who.provider, who.subject, here.account),
    ]);
    return owned.results.length > 0;
  }

  /** Never the last one: nobody could sign in to the account again. */
  async removeIdentity(here: Here, provider: string): Promise<boolean> {
    return this.changed(`DELETE FROM identities WHERE account_id = ?1 AND provider = ?2
      AND (SELECT COUNT(*) FROM identities WHERE account_id = ?1) > 1`, here.account, provider);
  }

  async setLibrary(here: Here, library: string | null): Promise<void> {
    await this.changed('UPDATE accounts SET library = ?2 WHERE id = ?1', here.account, library);
  }

  async signOut(here: Here): Promise<void> {
    await this.changed('DELETE FROM devices WHERE account_id = ?1 AND id = ?2', here.account, here.device);
  }

  /** Sign a computer out from another one, which it is told. */
  async removeDevice(here: Here, device: string): Promise<boolean> {
    return this.end('devices WHERE account_id = ?1 AND id = ?2', 'devices WHERE account_id = ?1 AND id = ?2',
      here.account, device);
  }

  /** The rest goes with it: see the tables. Every computer is told. */
  async remove(here: Here): Promise<void> {
    await this.end('devices WHERE account_id = ?1', 'accounts WHERE id = ?1', here.account);
  }

  /** Delete `what`, and remember the sessions of `whose` as ended on purpose
   * for as long as one could have lasted. */
  private async end(whose: string, what: string, ...values: string[]): Promise<boolean> {
    const [, , deleted] = await this.db.batch([
      this.forgetEnded(),
      this.db.prepare(`INSERT OR IGNORE INTO ended (session_hash, at) SELECT session_hash, ${this.now} FROM ${whose}`)
        .bind(...values),
      this.db.prepare(`DELETE FROM ${what}`).bind(...values),
    ]);
    return deleted.meta.changes > 0;
  }

  private forgetEnded(): D1PreparedStatement {
    return this.db.prepare('DELETE FROM ended WHERE at <= ?1').bind(this.now - SESSION_MS);
  }

  private async changed(sql: string, ...values: (string | null)[]): Promise<boolean> {
    const { meta } = await this.db.prepare(sql).bind(...values).run();
    return meta.changes > 0;
  }
}
