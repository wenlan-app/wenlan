// SPDX-License-Identifier: Apache-2.0
import { HttpFailure } from '../requests.ts';

export interface GithubApp {
  GITHUB_CLIENT_ID: string;
  GITHUB_CLIENT_SECRET: string;
}

/** Who signed in, as the provider says. */
export interface Identity {
  provider: 'github';
  subject: string;
  login: string;
}

/** Whose token this is. GitHub answers only for a token made for Wenlan's own
 * app, so one the person gave another app opens nothing here. The token is
 * used for this one question and kept nowhere.
 */
export async function githubIdentity(app: GithubApp, token: string): Promise<Identity> {
  let response;
  let answer;
  try {
    response = await fetch(`https://api.github.com/applications/${app.GITHUB_CLIENT_ID}/token`, {
      method: 'POST',
      redirect: 'manual',
      signal: AbortSignal.timeout(10_000),
      headers: {
        accept: 'application/vnd.github+json',
        authorization: `Basic ${btoa(`${app.GITHUB_CLIENT_ID}:${app.GITHUB_CLIENT_SECRET}`)}`,
        'content-type': 'application/json',
        'user-agent': 'wenlan-account',
        'x-github-api-version': '2022-11-28',
      },
      body: JSON.stringify({ access_token: token }),
    });
    if (response.status === 200) answer = await response.json() as GithubAnswer;
  } catch { throw new HttpFailure(503, 'provider_away'); }
  if (response.status === 404) throw new HttpFailure(401, 'not_accepted');
  const { app: made, user } = answer ?? {};
  if (made?.client_id !== app.GITHUB_CLIENT_ID || !Number.isSafeInteger(user?.id)
    || typeof user?.login !== 'string' || !/^[A-Za-z0-9_-]{1,100}$/.test(user.login)) {
    throw new HttpFailure(503, 'provider_away');
  }
  return { provider: 'github', subject: String(user.id), login: user.login };
}

interface GithubAnswer {
  app?: { client_id?: unknown };
  user?: { id?: number; login?: unknown } | null;
}
