// Place: a private GitHub repository, read only.
import { Problem } from '../library.js';
export function github({ repository, branch = 'main', key, get = (...a) => fetch(...a) }) {
  const ask = async (path, accept) => {
    const r = await get(`https://api.github.com/repos/${repository}${path}`, { headers: { authorization: `Bearer ${key}`, accept, 'user-agent': 'wenlan-online', 'x-github-api-version': '2022-11-28' }, signal: AbortSignal.timeout(20_000) });
    if (r.status === 403 && r.headers.get('x-ratelimit-remaining') === '0') throw new Problem('GitHub asks Wenlan to wait a while. Try again later.');
    if ([401, 403, 404].includes(r.status)) throw new Problem('GitHub no longer lets Wenlan read this library. Turn online access on again in Wenlan.');
    if (!r.ok) throw new Error(`GitHub answered ${r.status}`);
    return r;
  };
  return {
    latest: async () => (await (await ask(`/commits/${branch}`, 'application/vnd.github.sha')).text()).trim(),
    snapshot: async mark => (await ask(`/tarball/${mark}`, 'application/vnd.github+json')).body,
  };
}
