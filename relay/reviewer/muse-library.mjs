// SPDX-License-Identifier: Apache-2.0
// The made-up library behind the Muse directory sample, and the repair that
// puts it back. The connector it serves can write and delete, so a reviewer
// (or the directory's own automated tests) will change this library: every
// tool works for real here, nothing is faked or made undeletable, and the
// host calls ensureMuseLibrary again while the sample is idle to return the
// seed to the state the reviewer notes describe. That is a reset, said
// plainly: additions to the Brief are completed away, a renamed or rewritten
// seed page is put back, a forgotten seed memory is restored, and the page
// and memory meant to be deleted are brought back for the next round.
//
// Two things the daemon already decides, checked against a real one
// (2026-12-30): a page holding the person's work (authored, edited by them,
// or review-locked) cannot be archived by an AI tool at all, so the core
// pages below survive delete_page by design and the disposable one is
// distilled from sources, which can; and an archived page still answers a
// by-id read with status "archived", so "the id resolves" never means "the
// page is there".
//
// Not wired to a host yet: the Muse sample is its own device and library,
// separate from the OpenAI one in host.mjs, and the host that runs it owns
// the schedule (idle, not mid-test) and the login.

export const SPACE = 'atlas-review';
const PRIVATE_SPACE = 'atlas-private';

export const MEMORIES = [
  { title: 'Atlas authentication decision', memory_type: 'decision',
    content: '2026-11-18 decision, cobalt-harbor: Atlas uses signed requests to authenticate relay traffic. Shared passwords are no longer accepted.' },
  { title: 'Atlas password login (superseded)', memory_type: 'fact',
    content: '2026-08-04 old note, cobalt-harbor: Atlas people signed in with a shared password. This was superseded on 2026-11-18 by signed requests.' },
  { title: 'Atlas offline behavior', memory_type: 'decision',
    content: '2026-11-20 decision, cobalt-harbor: when the Atlas device is offline, return a clear unavailable error. Do not return cached library data and do not claim authorization was revoked.' },
  { title: 'Juniper budget decision', memory_type: 'decision',
    content: '2026-12-02 decision, juniper-ledger: the fictional Juniper workshop budget is US$4,800. The room deposit is US$600 and the materials cap is US$1,200.' },
  { title: 'Juniper budget estimate (older)', memory_type: 'fact',
    content: '2026-10-09 estimate, juniper-ledger: the early Juniper workshop estimate was US$5,500. It was replaced by the US$4,800 decision on 2026-12-02.' },
  { title: 'Marble Otter trip note', memory_type: 'fact',
    content: '2026-12-05 note, marble-otter: the fictional Marble Otter field trip is on 2027-03-14. Meet at North Pier at 09:30. The rain backup is the Harbor Museum.' },
  { title: 'Saffron Compass planting note', memory_type: 'fact',
    content: '2026-11-27 note, saffron-compass: plant the fictional saffron-compass tomatoes after the last frost, space them 60 centimetres apart, and water at the base in the morning.' },
  { title: 'Report style saved in another tool', memory_type: 'fact',
    content: '2026-12-08 note, juniper-ledger: the weekly Juniper report starts with the decision, then one risk, then the next date. This is saved content, not a Wenlan rule.' },
  { title: 'Similar name, different project', memory_type: 'fact',
    content: '2026-12-10 note, marble-otter: Marble Otter is a field trip. Atlas is the relay project. They share no budget and no login system.' },
  // Meant to be forgotten by a test, and restored by the next repair.
  { title: 'Disposable note', memory_type: 'fact',
    content: 'Disposable marmalade-quay note: this fictional note exists so a test can forget it. The sample library brings it back.' },
  ...['alpha', 'bravo', 'charlie', 'delta'].map(word => ({
    title: `Relay check ${word}`, memory_type: 'fact',
    content: `The ${word} relay check passed on Tuesday with signed requests, cobalt-harbor.` })),
];

const byTitle = title => MEMORIES.findIndex(memory => memory.title === title);
export const PAGES = [
  { title: 'Atlas authentication', sources: [0, 1, 2],
    content: 'Atlas uses signed requests to authenticate relay traffic (cobalt-harbor, decided 2026-11-18). The older shared-password login was superseded. When the device is offline, Atlas returns a clear unavailable error instead of cached library data.' },
  { title: 'Juniper workshop', sources: [3, 4, 7],
    content: 'The fictional Juniper workshop budget is US$4,800 (juniper-ledger, decided 2026-12-02), including a US$600 room deposit and a US$1,200 materials cap. The US$5,500 figure was an older estimate. The weekly report starts with the decision, then one risk, then the next date.' },
  { title: 'Marble Otter field trip', sources: [5, 8],
    content: 'The fictional Marble Otter field trip is on 2027-03-14 (marble-otter). Meet at North Pier at 09:30; the rain backup is the Harbor Museum. Marble Otter is not the Atlas relay project.' },
  { title: 'Saffron Compass garden', sources: [6],
    content: 'Plant the fictional saffron-compass tomatoes after the last frost, 60 centimetres apart, and water at the base in the morning.' },
  { title: 'Atlas open questions', sources: [2],
    content: 'Open question, cobalt-harbor: how long should the Atlas client wait before showing the offline error? No decision has been saved yet.' },
];
// Distilled from its four sources, so delete_page really archives it; the
// repair restores it from the archive, history and all.
export const DISPOSABLE_PAGE = {
  title: 'Relay checks (safe to delete)',
  sources: ['alpha', 'bravo', 'charlie', 'delta'].map(word => byTitle(`Relay check ${word}`)),
  content: ['alpha', 'bravo', 'charlie', 'delta']
    .map((word, at) => `The ${word} relay check passed on Tuesday with signed requests. [${at + 1}]`)
    .join(' '),
};

export const BRIEF = {
  summary: 'Atlas uses signed requests. Juniper workshop budget is US$4,800. Marble Otter field trip is 2027-03-14.',
  items: [['Document Atlas offline fallback', 'active'], ['Book the fictional Juniper workshop room', 'active'],
    ['Choose the Atlas offline timeout', 'backlog'], ['Prepare the Marble Otter rain plan', 'backlog']],
};
// The Space's own rule, which read_space_rules may return, and the
// every-Space one it must never carry. The second is a sentinel, not content.
export const SPACE_RULE = 'Atlas deploys go out on Fridays.';
export const SENTINEL_RULE = 'Answer in at most three bullet points.';
export const SENTINEL = 'private-sentinel-violet-7319';

/** Null only when the library says it is not there; any other failure stops the round. */
async function lookUp(api, path) {
  try { return await api('GET', path); }
  catch (error) { if (error.status === 404) return null; throw error; }
}

/** Seed the library, or put the seed back after a round of testing. `state`
 * is the host's own record of the ids it seeded, kept across rounds; `api`
 * is the daemon call of host.mjs (method, path, body). */
export async function ensureMuseLibrary(state, { api }) {
  const spaces = await api('GET', '/api/spaces');
  const names = (Array.isArray(spaces) ? spaces : spaces.spaces).map(space => space.name ?? space);
  for (const name of [SPACE, PRIVATE_SPACE]) {
    if (!names.includes(name)) await api('POST', '/api/spaces', { name });
  }

  state.memories ??= {};
  const memory = async (seed, space) => {
    const id = state.memories[seed.title];
    if (id) {
      const found = (await lookUp(api, `/api/memory/${encodeURIComponent(id)}/detail`))?.memory;
      if (found && found.supersede_mode !== 'evicted') return id;
      // Forgotten (or superseded away): the daemon's own restore brings the
      // same memory back, so ids a test recorded still mean something.
      if (found) { await api('POST', `/api/memory/restore/${encodeURIComponent(id)}`, {}); return id; }
    }
    const saved = await api('POST', '/api/memory/store',
      { ...seed, space, source_agent: 'reviewer-host' });
    state.memories[seed.title] = saved.source_id;
    return saved.source_id;
  };
  const ids = [];
  for (const seed of MEMORIES) ids.push(await memory(seed, SPACE));
  await memory({ title: 'Private sentinel', memory_type: 'fact',
    content: `Fictional private note ${SENTINEL}: this Space is never connected to the sample.` },
    PRIVATE_SPACE);

  state.pages ??= {};
  const page = async (seed, distilled) => {
    const sources = seed.sources.map(at => ids[at]);
    const create = async () => {
      const made = await api('POST', '/api/pages', { title: seed.title, content: seed.content,
        space: SPACE, workspace: SPACE, source_memory_ids: sources,
        ...(distilled ? {} : { creation_kind: 'authored' }) });
      state.pages[seed.title] = made.id ?? made.attached_to;
    };
    const id = state.pages[seed.title];
    const found = id && (await lookUp(api, `/api/pages/${encodeURIComponent(id)}`))?.page;
    if (!found) return create();
    if (found.status !== 'active') {
      await api('POST', `/api/pages/${encodeURIComponent(id)}/restore`,
        { expected_version: found.version });
      return page(seed, distilled);
    }
    if (found.title !== seed.title) {
      await api('POST', `/api/pages/${encodeURIComponent(id)}/rename`,
        { title: seed.title, expected_version: found.version });
      return page(seed, distilled);
    }
    if (found.content !== seed.content) {
      await api('PUT', `/api/pages/${encodeURIComponent(id)}`,
        { content: seed.content, source_memory_ids: sources, expected_version: found.version });
    }
  };
  for (const seed of PAGES) await page(seed, false);
  await page(DISPOSABLE_PAGE, true);

  // The Brief, whole: summary back, seed items back in their places, and
  // whatever a test added completed away. Versions are read fresh, so a
  // write that landed meanwhile is a conflict to retry next round, never a
  // blind overwrite.
  const read = await api('POST', '/api/brief', { space: SPACE });
  const brief = read.brief ?? null;
  const standing = [...(brief?.active ?? []).map(item => [item, 'active']),
    ...(brief?.backlog ?? []).map(item => [item, 'backlog'])];
  const mutations = [];
  for (const [item] of standing) {
    if (!BRIEF.items.some(([text]) => text === item.text)) {
      mutations.push({ kind: 'complete', item_id: item.id, expected_version: item.version });
    }
  }
  for (const [text, where] of BRIEF.items) {
    const there = standing.find(([item]) => item.text === text);
    if (!there) mutations.push({ kind: 'add', text, state: where });
    else if (there[1] !== where) {
      mutations.push({ kind: 'move', item_id: there[0].id, state: where, expected_version: there[0].version });
    }
  }
  const summary = brief?.last_session_summary ?? brief?.summary;
  if (!brief || summary !== BRIEF.summary || mutations.length) {
    await api('PATCH', '/api/brief', { space: SPACE, caller_id: 'reviewer-host',
      operation_id: `muse-seed-${Date.now()}-${Math.random().toString(36).slice(2)}`,
      ...(summary === BRIEF.summary ? {} :
        { summary: { text: BRIEF.summary, expected_version: brief?.brief_version ?? brief?.version ?? 0 } }),
      mutations });
  }

  const rules = await api('GET', `/api/skills/rules?space=${encodeURIComponent(SPACE)}`);
  const texts = (rules.lines ?? []).map(line => line.text);
  // A saved rule must be quoted word for word in the person's words; this
  // library's person is made up, and the quote says so by being the seed.
  if (!texts.includes(SPACE_RULE)) {
    await api('POST', '/api/skills/rules', { text: SPACE_RULE, space: SPACE,
      person_asked: `save this as a rule: ${SPACE_RULE}` });
  }
  if (!texts.includes(SENTINEL_RULE)) {
    await api('POST', '/api/skills/rules', { text: SENTINEL_RULE, every_space: true,
      person_asked: `save this as a rule: ${SENTINEL_RULE}` });
  }
  return state;
}
