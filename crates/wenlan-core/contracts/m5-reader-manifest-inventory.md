# M5 Stage 0 — reader manifest, generated inventory

Date: 2026-07-27. Binding for M5 PR-B. This is the enumeration half of
`2026-07-27-m5-reader-manifest.md`; read that file for the rules, this one for
the set.

**Generated from the merge base (`5ba8a3b4`), not hand-written.** Every row
traces to a `.route()` call, a `#[tool(` declaration, or a `Commands` variant.

**Amended for PR #399.** The three `/api/spaces/default` routes landed on `main`
after this file was generated, so the original 162 was correct at `5ba8a3b4` and
stale by the time PR-B cut its branch. They were not found by re-reading this
file -- `TrackedRouter`'s coverage assert failed the first time it ran, which is
the whole point of keeping the enforcement in the router rather than in a
second scan. Current count: 167.

## Three wrong counts before this one

Recorded because the corrections are the only reason to trust the fourth:

| Claim | Wrong because |
|---|---|
| 151 | scanned a hand-picked file list (`router.rs`, `repair_routes.rs`), missing `lint_routes.rs`; single-line regex truncated chained method routers spanning lines |
| 163 | fixed both of those, then counted a route registered **inside a `#[cfg(test)]` block** in `routes.rs` — its handler was an inline closure, which is why the adapter cell read `move` |
| **162** | correct at the merge base: paren-balanced parse, every file, test modules stripped |

Current ownership after the first six R5 registration slices and the first
four handler-movement slices is 60 in `router.rs`, 13 in `routes.rs`, 2 in
`brief_routes.rs`, 6 in
`community_routes.rs`, 4 in `ingest_routes.rs`, 3 in `import_routes.rs`, 4 in
`source_routes.rs`, 10 in `config_routes.rs`, 3 in `refinery_routes.rs`, 3 in
`knowledge_routes.rs`, 3 in `onboarding_routes.rs`, 10 in
`page_map_routes.rs`, 14 in `entity_graph_routes.rs`, 13 in `spaces_routes.rs`,
5 in `indexed_files_routes.rs`, 6 in `profile_agents_routes.rs`, 1 in
`websocket.rs`, 5 in `repair_routes.rs`, and 2 in `lint_routes.rs`.

Two rules follow, and both are now part of the contract:

- **enumerate by pattern over the whole crate**, never over a hand-picked file
  list;
- **strip `#[cfg(test)]` modules**, or the manifest classifies fixtures as
  production surface.

A garbage adapter cell (`move`) was the visible symptom of the third error. The
adapter column is an enforcement address, so PR-B's test rejects any value that
does not resolve to a function.

## How `page_bearing` is determined

Four independent tests; **any** one yields `yes`.

1. **Response fields.** The handler's return type is resolved and scanned
   transitively (depth 6) for prose-carrying names — `title`, `summary`,
   `content`, `excerpt`, `markdown`, `prose`, `body`, `text`, `snippet`,
   `label`, `description` — as **substrings**, not whole words.
2. **Opacity.** `serde_json::Value`, a bare `Response`, or `&'static str` says
   nothing about the payload, so it counts as page-bearing.
3. **Effects.** A route that writes page prose to a destination is page-bearing
   even when its response carries none. `POST /api/pages/export` and
   `POST /api/pages/{id}/export` return only `ExportStats` and write full page
   prose into the user's Obsidian vault.
4. ~~**The error arm.**~~ **Withdrawn as a `page_bearing` test** — see below.
   159 of 162 handlers return
   `Result<_, ServerError>`, and **every** `ServerError` variant carries a
   free-form `String` (`server/error.rs:11`). D4's stale-base save conflict is exactly
   where an implementer helpfully writes `current version: <title>`. That risk
   is real; making it a per-route classification is what was wrong.

Tests 1 and 2 inspect the Ok path only. Test 3 was added because the most
consequential page reader in the product exposes nothing through its response.

**Test 4 was wrong as stated, and the table did not obey it.** If a free-form
`ServerError` arm made a route page-bearing, 159 of 162 routes would be
page-bearing; the table says 77. `POST /api/import/memories` and the bulk-delete
route return `Result<_, ServerError>` and are marked `no`. A rule the data
contradicts is not a rule.

The error arm is a **real leak and the wrong axis**. It is not a property of any
individual route — it is one cross-cutting invariant with a single enforcement
point at the error-serialization seam: no `ServerError` body may contain a
provisional page's title or prose, enforced once, for every route including
routes added later. That is both stronger than classifying 159 rows and far less
to maintain. `page_bearing` returns to meaning what it says: does the **Ok**
path, or a write effect, carry page prose.

Two false-negative classes found in test 1 and fixed:

- **`label` is a page title by another name.** `PageLinkOutbound.label`,
  `PageLinkInbound.label`, `OrphanLink.label`, `PageMapNode.label` all carry
  human-readable page names. A scan keyed on `title` misses every one.
- **Word-boundary matching misses compound fields.** `\bsummary\b` does not
  match `delta_summary` (`PageChangelogEntry`), because `_` is a word character.

The scan is deliberately **over-inclusive**. A row may be demoted to
`page_bearing = no` only by a written reason recorded here, never by tightening
the pattern.

### Recorded demotions

Thirty-five were recorded; **twenty-one still stand.** Two were reversed at
pre-merge review and twelve more by the provenance re-audit, both below. One of
the survivors — `GET /ws/updates` — is the only row where `no` overrides an
opaque return type; the rest are transparent handlers traced to their data
source.

- **`GET /ws/updates`.** The handler returns a bare `Response` (the upgrade), so
  test 2 flags it. But the messages it can carry are a closed enum:
  `WsServerMessage` (`websocket.rs:41`) has exactly three variants — index
  progress, ingest completion, and an error string — and no page field exists on
  any of them. The evidence is stronger than the return type, which describes
  only the protocol upgrade.

An earlier draft made this route the headline example of a page-bearing reader
nobody had noticed. That was wrong, and the correction is why demotions cite a
type rather than an intuition.

#### Source-traced demotions (2026-07-28)

The scan of section "How `page_bearing` was determined" matched on response
*field names*, so a route returning any `title`/`content`/`summary` field was
marked `yes` regardless of where those bytes came from. Thirty-four rows were
demoted here on 2026-07-28; pre-merge review then returned two of them to
page-bearing and the provenance re-audit returned twelve more (both reversal
sections below), leaving **20**. The two pending-revision readers followed on
2026-12-31, leaving **18**. Each remaining bullet was traced from handler
to the SQL or core function it actually reads, and cites the data-source line
rather than the response type.

**RETRACTED 2026-07-28 — the original cross-cutting claim was false.** An
earlier revision of this section asserted that "no production code path writes
page prose into `memories`," backed by a name-based SQL scan. Pre-merge review
disproved it by reading the code: `stage_page_revision_card`
(`post_write.rs:3090`) builds `RawDocument { title: "Revision: {page.title}",
content: <full new page body>, pending_revision: true }` and upserts it into
`memories` (`post_write.rs:3123`, `:3141`). The scan missed it because the
function names no page table in a SQL literal — it copies prose through a Rust
struct. **A name-based scan cannot establish provenance, and no future revision
of this document should reinstate that claim on scan evidence.**

What actually holds up the memories-backed demotions is narrower and has to be
checked per row: the revision card is written with `pending_revision = 1`, and
the ordinary memory readers filter it out. `list_memories_scoped`
(`db.rs:28545`) and `get_memories_by_source_ids_scoped` (`db.rs:28834`) both
carry `AND pending_revision = 0`. The two pending-revision readers return the
card itself, so they are page-bearing. So a demotion is sound only where the reader carries that
filter — **the question is the provenance of the bytes, not the name of the
table.**

`GET /api/chunks/{source_id}` is where that distinction bit: `get_chunks_scoped`
(`db.rs:27287`) conditions on `source_id` and `source IN ('memory','file')` with
no `pending_revision` filter, so given a revision-card id it returns the page
title and full body. It is now page-bearing.

Audit status, stated plainly: this section listed 32 source-traced demotions and
`GET /ws/updates` carries a 33rd, demoted higher up for a different reason. All
**33** were re-checked under the provenance question on 2026-07-28. **Twelve
were wrong and are reversed below; 21 stood**, 18 of them still listed here. The
twelve failed the same way: asking which table the handler reads returns
`memories`, which is true and decides nothing, because `stage_page_revision_card`
(`post_write.rs:3060`) writes a full copy of a human-owned page *into* `memories`,
and `dismiss_pending_revision` (`db.rs:35386`) used to leave that copy behind
with `pending_revision = 0` — the one column the surviving demotions lean on.
The "26 under-audited" follow-up this paragraph used to carry is closed.

- **`GET /api/agents`.** `list_agents` (`db.rs:34274`) selects `FROM
  agent_connections`. No join, no page read.
- **`GET /api/agents/{name}`.** `get_agent` (`db.rs:34252`) selects `FROM
  agent_connections WHERE name = ?1`.
- **`PUT /api/agents/{name}`.** `update_agent` (`db.rs:34295`) writes
  `agent_connections`, then the handler re-reads through `get_agent`
  (`db.rs:34252`).
- **`GET /api/config`.** `load_config` (`config.rs:180`) is a
  `std::fs::read_to_string` of `config.json` — no DB at all. The
  `skip_title_patterns` field that the field-name scan matched is a list of
  capture-skip window-title globs (`config.rs:30`, `config.rs:49`), not page
  titles.
- **`PUT /api/config`.** Same file-backed source; the handler returns
  `config_to_response(&cfg)` (`config_routes.rs:15`, `config_routes.rs:116`).
- **`GET /api/decisions`.** `list_memories_scoped` (`db.rs:28498`) reads
  `memories` joined to `enrichment_steps`.
- **`GET /api/memory/rejections`.** `handle_get_rejections`
  (`memory_routes.rs:1404`) calls `get_rejections` (`db.rs:41112`), which
  selects `FROM rejected_memories`.
- **`GET /api/memory/{source_id}/enrichment-status`.**
  `get_enrichment_status_scoped` (`db.rs:32439`) composes `get_enrichment_steps`
  (`db.rs:32611`) and `get_enrichment_summary` (`db.rs:32640`), both over
  `enrichment_steps`.
- **`GET /api/profile/narrative`.** Served from `get_cached_narrative`
  (`db.rs:36575`, `FROM narrative_cache`) or generated by `generate_narrative`
  (`narrative.rs:122`) over `get_memories_for_narrative` (`db.rs:36514`).
- **`POST /api/profile/narrative/regenerate`.** Same path, forced regeneration
  (`profile_narrative_routes.rs:63`).
- **`GET /api/snapshots`.** `get_recent_snapshots` (`db.rs:36328`) selects `FROM
  session_snapshots`.
- **`GET /api/snapshots/{id}/captures`.** `get_captures_for_snapshot_scoped`
  (`db.rs:36138`) joins `capture_refs` to `memories`.
- **`GET /api/snapshots/{id}/captures-with-content`.**
  `get_snapshot_captures_with_content_scoped` (`db.rs:36277`) composes
  `db.rs:36138`, `db.rs:27061`, and `get_snapshot_capture_content`
  (`db.rs:36236`, `FROM memories`).
- **`GET /api/spaces`.** `list_spaces` (`db.rs:19226`) selects `FROM spaces`
  with COUNT subqueries over `memories` and `entities`.
- **`POST /api/spaces`.** `create_space` (`db.rs:19317`) reads only `SELECT
  MAX(sort_order) FROM spaces` before inserting.
- **`GET /api/spaces/default`.** `get_default_space` (`space_context.rs:73`)
  resolves through `get_space_by_id` (`space_context.rs:35`), a `spaces` read.
- **`PUT /api/spaces/default`.** `set_default_space` (`space_context.rs:106`)
  returns `get_space_by_id` (`space_context.rs:35`).
- **`PUT /api/spaces/{name}`.** `update_space` (`db.rs:19374`) does touch
  `pages`, but its only page statement (`db.rs:19428`-`db.rs:19446`) is a
  scope-rename cascade that writes space/workspace/version/last_modified and
  selects nothing back; the response is `get_space(new_name)` (`db.rs:19265`).

#### Demotions reversed (2026-07-28, pre-merge review)

Two rows demoted above were wrong and are now page-bearing. Both were missed
the same way: the demotion asked which table the handler reads, when the
question that decides disclosure is where the bytes in that table came from.

- **`GET /api/activities` → `yes`.** `agent_activity.detail` carries page
  titles verbatim, written at three sites — `post_write.rs:2078`
  (`write_document_source_page_impl`), `:2163` (`replace_source_page_impl`),
  and `:2918` (`create_page_impl`) — each as
  `format!("title={title}, sources={}", …)` into `log_agent_activity`. The
  column is selected straight back out (`db.rs:40866`, `:40967`), lands in
  `AgentActivityRow.detail` (`db.rs:40905`, `:41016`), and is returned by
  `handle_list_activities` (`server/activity_tag_routes.rs:31`). The original
  demotion cited "the only title source is `SELECT DISTINCT title FROM
  memories`" — true of the `memory_titles` field, but it overlooked the
  `detail` column selected by that same statement.
- **`GET /api/chunks/{source_id}` → `yes`.** See the retraction above:
  `get_chunks_scoped` (`db.rs:27287`) has no `pending_revision` filter, so a
  revision-card id returns the staged page title and full body.

Both were found by reading, not by driving a live daemon. The cheapest
confirmation at the wire, if wanted: create a page with a sentinel title, then
`GET /api/activities` and grep the body for it; and capture a
`revision_card_id` from a gated page write, then `GET /api/chunks/{that_id}`.

#### Demotions reversed (2026-07-28, provenance re-audit)

Twelve more. The pair above were found one at a time; this pass put the
provenance question to all thirty-three demoted rows at once and got the same
answer twelve times. One row is the whole mechanism:
`stage_page_revision_card` (`post_write.rs:3060`) copies a human-owned page into
`memories` as `title = "Revision: {page.title}"` (`post_write.rs:3088`),
`content` **and** `source_text` set to the full new page body
(`post_write.rs:3096`, `:3107`), `memory_type = "fact"`,
`source_agent = "page_write"`, `confirmed = false`, `stability = "new"`,
`supersedes = page.id`, `pending_revision = true` (`post_write.rs:3098`-`:3105`).
Every reader below reads `memories`, and none of them knows that row is a page.

**A second producer of these same two columns exists, added later (task #7,
2026-08-23) and out of scope for this audit's line-by-line pointers below.**
An ordinary agent correction also sets `supersedes` and `pending_revision =
true`, from `memory_routes.rs`'s store handler, whenever the storing agent's
`trust_level` is not `"full"`. Unlike the page card above, it is not a
synthetic copy of anything — the row IS the memory the agent captured. The
Tier A/B split below still applies to it the same way: a reader with no
`pending_revision` filter exposes the *proposed correction text* before a
human accepts it, same as it would expose a staged page card's body. This
file's line-number pointers were accurate at the 2026-07-27/28 audit date and
are not maintained against later drift; do not trust them for the current
source tree.

Two things end the exposure, and both are narrower than the demotions assumed.
Accept consumes the card: `accept_pending_revision_with_knowledge_path`
(`post_write.rs:4174`) resolves it, and `try_update_page_content` deletes it in
the same transaction as the page write (`db.rs:43284`, `db.rs:43320`). Dismiss
did not — it fell straight through to `db.dismiss_pending_revision`
(`db.rs:35386`), whose statement is `UPDATE memories SET pending_revision = 0,
supersedes = NULL` under the comment "Unstage, not delete" (`db.rs:35405`). A
dismissed page card therefore became a permanent, ordinary, retrievable memory
carrying a full copy of the page's prose — with `pending_revision = 0`, the exact
column the Tier B readers below trust. **This PR closes that asymmetry:**
`dismiss_pending_revision` (`post_write.rs:4211`) now resolves the page card
first and deletes it (`post_write.rs:4216`-`:4217`), mirroring accept, while a
memory card keeps unstage semantics — `resolve_page_revision_card` returns
`None` unless `structured_fields` says `revision_kind = "page_write"` and
`target_kind = "page"` (`post_write.rs:4027`-`:4031`). The fix is forward-only.
Cards dismissed by an older binary are already ordinary rows in a live database,
and nothing in this PR goes back for them.

All twelve are `marker_shape: none` and stay that way. They are page-bearing on
the automatic path; no marker can widen them.

**Tier A — the staged card is enough, with no user action at all.** These
readers carry no `pending_revision` filter, so a card is exposed from the moment
it is staged.

- **`GET /api/memory/nurture` → `yes`.** `handle_get_nurture_cards`
  (`server/memory_routes.rs:1380`) → `get_nurture_cards_scoped`
  (`db.rs:35061`). The `WHERE` is `source='memory' AND stability='new' AND
  COALESCE(is_recap,0)=0` plus the superseder clause
  (`db.rs:35090`-`db.rs:35093`) — no `pending_revision` filter — and
  `ORDER BY c.pending_revision DESC` (`db.rs:35096`) sorts staged cards
  **first**. It selects `c.title`, `c.content` and `c.source_text`, so the queue
  meant for reviewing captures returns the whole page body, top of the list.
- **`GET /api/memory/recent` → `yes`.** `handle_recent_memories`
  (`server/memory_routes.rs:1751`) → `list_recent_memories_scoped`
  (`db.rs:40319`). Its `WHERE` is `source='memory' AND chunk_index=0` plus a
  `supersede_mode` exclusion, no `pending_revision`. `RecentActivityItem.title`
  is the card title verbatim and `snippet` falls back to the first 100 chars of
  content (`db.rs:40432`).
- **`GET /api/memory/unconfirmed` → `yes`.**
  `handle_list_unconfirmed_memories` (`server/memory_routes.rs:1774`) →
  `list_unconfirmed_memories_scoped` (`db.rs:40479`). It filters
  `(confirmed = 0 OR confirmed IS NULL)` (`db.rs:40501`), which a staged card
  satisfies by construction (`post_write.rs:3102`), and carries no
  `pending_revision` filter. Same title-plus-100-chars payload.
- **`GET /api/indexed-files` → `yes`.** `handle_list_indexed_files`
  (`server/indexed_files_routes.rs:29`) → `list_indexed_files_scoped`
  (`db.rs:27061`), whose only condition is `source != 'episode'`
  (`db.rs:27065`). Narrowest of the twelve: `content` is hard-coded empty
  (`db.rs:27109`), so what leaks is `MAX(title)` — the page's title, which this
  manifest already treats as page prose ("`label` is a page title by another
  name").
- **`GET /api/briefing` → `yes`.** `handle_get_briefing`
  (`server/briefing_routes.rs:14`) → `generate_briefing_scoped`
  (`briefing.rs:181`) → `get_recent_memories_for_briefing_scoped`
  (`db.rs:36873`) / `get_recent_memories_for_briefing` (`db.rs:36834`). Neither
  filters `pending_revision`; both select `title, content` whole. The title
  reaches the wire through `titles_fallback` (`briefing.rs:64`), and on the LLM
  path the full body becomes the prompt — the same off-machine hop the
  re-distillation section records.
- **`GET /api/memory/{id}/revisions` → `yes`.** `handle_get_memory_revisions`
  (`server/memory_revision_routes.rs:83`) → `walk_supersede_chain_scoped`
  (`db.rs:48696`). The recursive CTE anchors on `source_id = ?1` with no
  `pending_revision` filter and returns `memory.title` plus
  `substr(memory.content, 1, 200)` (`db.rs:48758`-`db.rs:48759`) as
  `MemoryRevisionEntry.title` / `.content_preview`
  (`wenlan-types/src/responses.rs:704`, `:705`). Hand it the card id and it
  answers.
- **`GET /api/memory/{id}/versions` → `yes`.** `handle_get_version_chain`
  (`server/memory_routes.rs:1427`) → `get_version_chain_scoped`
  (`db.rs:33928`). No `pending_revision` filter, and the per-item statement
  selects `MAX(title), MAX(content)` into `MemoryVersionItem.title` / `.content`
  (`wenlan-types/src/memory.rs:154`, `:155`) — the full body, not a preview.

**Tier B — one dismiss.** These do carry `AND pending_revision = 0`, which
stops a *staged* card and not a dismissed one, because dismiss set that column
to 0.

- **`POST /api/memory/list` → `yes`.** `handle_list_memories`
  (`server/memory_routes.rs:1058`) → `list_filtered_confirmed_scoped`
  (`db.rs:29220`), which pushes `pending_revision = 0` at `db.rs:29274`. The
  handler forwards `req.confirmed` unchanged (`server/memory_routes.rs:1075`),
  so a request that omits the field applies no confirmed filter and the row
  comes back with `MAX(title)` and `MAX(content)`.
- **`GET /api/memory/by-ids` → `yes`.** `handle_get_memories_by_ids`
  (`server/memory_detail_routes.rs:63`) → `get_memories_by_source_ids_scoped`
  (`db.rs:28822`), first condition `pending_revision = 0` (`db.rs:28834`). It
  returns `title`, the concatenated `content` and `source_text` — two full
  copies of the page body per row.
- **`GET /api/memory/{id}/detail` → `yes`.** `handle_get_memory_detail`
  (`server/memory_detail_routes.rs:38`) → `get_memory_detail_scoped`
  (`db.rs:28811`), a one-id call into that same reader. Same filter, same
  payload.

**Tier B+ — a dismiss and one further ordinary action.** The dismiss clears
`pending_revision`; a second, unremarkable step clears what is left.

- **`GET /api/memory/pinned` → `yes`.** `handle_list_pinned_memories`
  (`server/pinned_memory_routes.rs:20`) → `list_pinned_memories_scoped`
  (`db.rs:33092`), which is `list_memories_scoped(scope, None, None, Some(true),
  100)` (`db.rs:33096`). `pending_revision = 0` (`db.rs:28545`) stops the staged
  card; after a dismiss the surviving gate is `pinned = true`. Pinned, the row
  carries `title`, `content` and `source_text`.
- **`GET /api/home-stats` → `yes`, and its gate is not the one the tier name
  suggests.** `handle_get_home_stats` (`server/memory_routes.rs:1152`) →
  `get_home_stats_scoped` (`db.rs:33631`) / `get_home_stats` (`db.rs:33276`).
  Neither carries a `pending_revision` filter anywhere. `TopMemory.content` is
  `SUBSTR(c.content, 1, 200)` joined through `access_log` (`db.rs:33546`,
  `db.rs:33731`) with an all-time `access_count > 0` fallback (`db.rs:33582`,
  `db.rs:33775`), so the card must have been *retrieved* to appear at all.
  Search is what holds it back — the hybrid path excludes
  `pending_revision != 0` (`db.rs:21724`) — so the access count stays at zero
  until a dismiss makes the row searchable. The reachable sequence is still
  dismiss-then-retrieve; the column doing the work is `access_log`, not
  `pending_revision`.

Found by reading, like the pair above. The cheapest confirmation at the wire:
stage a card against a page with a sentinel title (a gated page write returns
its `revision_card_id`), then `GET /api/memory/nurture` and grep the body for
the sentinel; dismiss that card and repeat against
`GET /api/memory/{card_id}/detail`.

#### Corrected evidence on kept rows (2026-07-28)

Two rows kept `page_bearing = yes` — the right verdict — while citing evidence
that does not carry it. A row whose evidence names the wrong field looks
demotable the moment that field is refactored away, so the cell is load-bearing
even when the verdict does not move.

- **`GET /api/memory/entities/{entity_id}`** — **DEMOTED in the ceremony PR.**
  Its evidence moved twice and was wrong both times. It was `Observation.content`
  (a knowledge-graph string, not page prose, so it never justified the verdict),
  then `Entity.name = pages.title (M3)` on the observation that under the M3
  entity reader cutover `get_entity_detail_scoped` (`db/scoped_entities.rs:116`)
  selects `p.title` from `pages` through `entity_page_map` and returns it as the
  entity's `name`.

  That second reading is accurate about *which table is read* and stops one step
  short of *where the bytes came from*. `update_entity_shadow_page`
  (`db.rs:9952`) maintains the shadow with
  `title = (SELECT name FROM entities WHERE id = ?1)` — the arrow runs
  entity → page. So `p.title` is not independently-authored page prose; it is
  the entity's own name arriving by a longer road. The cutover branch selects
  `p.title, p.entity_type, p.confidence, p.entity_confirmed` and no page body at
  all, observations and relations come from their own tables, and the cutover is
  per-consumer and default-OFF, so the live path reads `entities.name` outright.

  Gating this would lock a door that is not a door and leave the manifest
  asserting a leak that does not exist. Generalized as
  "a scan cannot establish provenance": which table a query reads is not the
  same question as where the bytes originated.
- **`POST /api/repairs/apply`**, now `RepairTarget.label_key`. The receipt
  flattens to `RepairTarget::PageLink { source_page_id, label_key, scope }`
  (`wenlan-types/src/repair.rs:1701`), and a wikilink label is a page title
  under another name. A scan over response *types* cannot see this; only
  following the flatten does.

## Class is always `automatic`; `explicit` is per-call

An earlier version classified routes `explicit` when the path named a page.
Live app code disproves it: `SpaceList.tsx:76` polls `listPages(...)` every 10 s
for sidebar counts, and `HomePage.tsx:75` polls `listRecentChanges(3)` every
30 s. **Reader intent is a property of the call, not the route.**

So no route earns `explicit` from its path. `explicit` exists only as a
**per-call human-intent marker** that the server records, and which binds to the
page IDs the call names (companion §4).

## `marker_shape` — what a marker may do, per route

A boolean `marker_eligible` was the wrong column. It was set `yes` for every
page-bearing HTTP route, which made `POST /api/context`, `POST /api/search`,
and both export routes marker-eligible — the three shapes D3 excludes
unconditionally. Universal eligibility moves the mixed-caller hole instead of
closing it: an agent that transmits the marker on `/api/context` contaminates
exactly the automatic context D3's first sentence protects.

The column is now three-valued and **fail-closed by construction**: `none`
unless a route is on the allowlist below. A route added tomorrow is `none` until
someone deliberately gives it a shape.

| Shape | What the marker grants | Routes |
|---|---|---|
| `none` | nothing — **the request is refused**, not silently downgraded | everything not listed below (161 of 167) |
| `collection` | provisional **entries**: page ID + title + both axes per item, never prose | `GET /api/pages`, `POST /api/pages/search` |
| `named_page` | full prose for the page named in the path, both axes | `GET /api/pages/{id}`, `.../links`, `.../map`, `.../revisions`, `.../sources` |

`/api/pages/orphan-links` was on the `collection` list for one draft and does
not belong there. Its items are `OrphanLink { label, count }`
(`wenlan-types/src/responses.rs:1128`) — no page ID and no truth axes. The
carve-out is **conditional** on rendering both axes per item; a shape that
cannot carry them cannot receive the grant. An entry surfacing without its state
is the unearned trust this rung exists to prevent, so the route is `none` and
its labels stay excluded like any other embedded other-page title. The general
rule: **a route qualifies for `collection` only if its item type can carry a
page identity and both axes.**

**PR-C applied that rule to the two rows it had not been applied to.**
`GET /api/pages/recent` and `GET /api/pages/recent-changes` carried
`collection` while their item types fail the same test `orphan-links` failed:
`RecentActivityItem` (`wenlan-types/src/memory.rs:444`) has a prose `snippet`
and neither axis, and `PageChange` (`:415`) is a bare page ID, title, kind and
timestamp. Nothing over-exposed — both adapters are Full-only, so a provisional
page was already dropped rather than reduced — which is exactly what made it
worth fixing now: the shape promised a carve-out the wire types cannot honour,
and the trap was the next person to "fix" the adapters to keep that promise,
reducing a page into a struct with nowhere to put the axes. Both are `none`
until those types grow them. Tooth:
`truth_guard_test.rs::the_recent_feeds_refuse_a_marker_they_cannot_honour`.

Refusing on `none` rather than ignoring is deliberate. An ignored marker is a
wiring mistake that behaves correctly today and silently wrong after a refactor;
a refused one fails loudly at the first integration test.

### Two gates, and only one of them is cooperative

The previous draft said eligibility is "enforced client-side by a test on each
surface," which is another way of saying the server does not enforce it. Split
the concern and one half becomes hard:

| Gate | Question | Enforcement |
|---|---|---|
| **route shape** | may a marker do anything here, and what? | **server-side and hard.** No client cooperation. `none` refuses. |
| **marker authenticity** | did a human actually gesture? | **cooperative-tier.** The daemon is loopback and unauthenticated (artifact 5 §1); it cannot tell a forged marker from a real one. |

The first gate closes the *bulk* path: a cooperative agent that forges the
marker and claims to be the app still cannot pull provisional prose out of
`/api/context`, `/api/search`, or an export, because those routes refuse the
marker regardless of caller.

**It does not bound total exposure, and an earlier draft claimed it did.** The
two shapes compose: a forging agent calls a `collection` route to enumerate
provisional page IDs, then calls `named_page` once per ID, and reconstructs the
corpus a page at a time into its own prompt. "Bounded to a page the caller named
by ID" is true per call and worthless in aggregate, because the caller can name
every ID it just discovered.

That composition is not a new hole, and this is the honest place to say so: it
requires **forging the marker**, which artifact 5 §1 already concedes as out of
scope (T11, hostile same-user). Nothing at cooperative tier can prevent it —
the daemon has no signal that separates a forged marker from a real one, so any
"prevention" claim here would be theatre.

What the gates actually buy, stated without inflation:

| Against | Effect |
|---|---|
| a careless integration (an MCP tool wired to send the marker) | **prevented** — per-surface rule, plus every automatic-context and export route refuses regardless |
| an accidental bulk leak (one `/api/context` call returning provisional prose) | **prevented** — shape gate, no cooperation needed |
| a deliberately forging agent enumerating then fetching | **not prevented.** Conceded at T11. Made *visible*: every marked call is recorded with caller identity, the page IDs it named, and a timestamp, so page-at-a-time extraction is an auditable pattern rather than an invisible one |

Under the boolean column, the third row was invisible *and* the first two were
unprotected. The gain is real; the bound is not.

### Per-surface transmission is the cooperative half

| Surface | May transmit | Why |
|---|---|---|
| HTTP, from an interactive client | on shaped routes only | a human gesture can exist |
| MCP tools | **never** | no human gesture; the agent is the caller |
| internal readers | **never** | no caller to gesture |
| non-interactive CLI subcommands | **never** | scripted, not browsed |

A surface that transmits anyway is a failing test on that surface. That gate is
soft, and saying so plainly is what cooperative-tier means. It is also no longer
load-bearing: the shape gate holds even when this one is bypassed.

## HTTP — all 405 registered `(method, path, handler)` triples

73 page-bearing, 124 not.

| Method | Path | Builder | Page-bearing | Class | Marker-shape | Adapter | Evidence |
|---|---|---|---|---|---|---|---|
| `GET` | `/api/about-you` | main | no | not_applicable | `none` | — | the person's own USER.md facts and changes to it; no Page records |
| `PUT` | `/api/about-you` | main | no | not_applicable | `none` | — | the person's own USER.md facts and changes to it; no Page records |
| `POST` | `/api/about-you/change` | main | no | not_applicable | `none` | — | the person's own USER.md facts and changes to it; no Page records |
| `POST` | `/api/about-you/undo` | main | no | not_applicable | `none` | — | the person's own USER.md facts and changes to it; no Page records |
| `GET` | `/api/account` | main | no | not_applicable | `none` | — | AccountStatus: person only; how the person signs in, where the library is and their computers' names; never the session, no page text |
| `POST` | `/api/account` | main | no | not_applicable | `none` | — | AccountStatus: person only; how the person signs in, where the library is and their computers' names; never the session, no page text |
| `DELETE` | `/api/account` | main | no | not_applicable | `none` | — | AccountStatus: person only; how the person signs in, where the library is and their computers' names; never the session, no page text |
| `DELETE` | `/api/account/computers/{id}` | main | no | not_applicable | `none` | — | AccountStatus: person only; how the person signs in, where the library is and their computers' names; never the session, no page text |
| `GET` | `/api/activity` | main | no | not_applicable | `none` | — | no prose fields |
| `GET` | `/api/trust/scan` | main | yes | automatic | `none` | `handle_trust_scan` | DamagedPage.excerpt, PageRef.title |
| `POST` | `/api/pages/{id}/citations/requeue` | main | no | not_applicable | `none` | — | no prose fields |
| `GET` | `/api/activities` | main | yes | automatic | `none` | `handle_list_activities` | AgentActivityRow.detail = title={page.title} |
| `GET` | `/api/agents` | main | no | not_applicable | `none` | — | DEMOTED — proof in the inventory doc |
| `POST` | `/api/agents` | main | no | not_applicable | `none` | — | AgentResponse carries no page prose |
| `DELETE` | `/api/agents/{name}` | main | yes | automatic | `none` | `handle_delete_agent` | opaque response type — fail-closed |
| `GET` | `/api/agents/{name}` | main | no | not_applicable | `none` | — | DEMOTED — proof in the inventory doc |
| `PUT` | `/api/agents/{name}` | main | no | not_applicable | `none` | — | DEMOTED — proof in the inventory doc |
| `GET` | `/api/ambient/status` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/ambient/sweep` | main | no | not_applicable | `none` | — | no prose fields |
| `PATCH` | `/api/brief` | main | no | not_applicable | `none` | — | BriefUpdateReceipt carries no page prose |
| `POST` | `/api/handoff` | main | no | not_applicable | `none` | — | HandoffReceipt carries no page prose |
| `POST` | `/api/brief` | main | yes | automatic | `none` | `handle_read_brief` | Brief.last_session_summary, BriefItem.text, SearchResult.content |
| `GET` | `/api/brief/history` | main | no | not_applicable | `none` | — | Brief update log: Brief text only, no page prose |
| `GET` | `/api/brief/history/{version}` | main | no | not_applicable | `none` | — | past Brief snapshot: Brief text only, no page prose |
| `GET` | `/api/brief/plain` | main | no | not_applicable | `none` | — | BriefPlainView: plain lines rewritten from Brief text, no page prose |
| `GET` | `/api/briefing` | main | yes | automatic | `none` | `handle_get_briefing` | BriefingResponse.content = revision-card titles |
| `GET` | `/api/capture-stats` | main | yes | automatic | `none` | `handle_capture_stats` | opaque response type — fail-closed |
| `POST` | `/api/chunks/delete-bulk` | main | no | not_applicable | `none` | — | no prose fields |
| `DELETE` | `/api/chunks/time-range` | main | no | not_applicable | `none` | — | no prose fields |
| `PUT` | `/api/chunks/{id}/update` | main | no | not_applicable | `none` | — | no prose fields |
| `GET` | `/api/chunks/{source_id}` | main | yes | automatic | `none` | `handle_get_chunks` | MemoryDetail.title/content via revision card |
| `GET` | `/api/webpage-chunks/{source_id}` | main | yes | automatic | `none` | `handle_get_webpage_chunks` | MemoryDetail.title/content from exact-kind scoped saved webpage passages |
| `GET` | `/api/communities` | main | no | not_applicable | `none` | — | no prose fields |
| `GET` | `/api/communities/members` | main | no | not_applicable | `none` | — | no prose fields |
| `GET` | `/api/config` | main | no | not_applicable | `none` | — | DEMOTED — proof in the inventory doc |
| `PUT` | `/api/config` | main | no | not_applicable | `none` | — | DEMOTED — proof in the inventory doc |
| `GET` | `/api/config/routing` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/check` | main | yes | automatic | `none` | `handle_check` | SourcePageRef.title of the page citing a decision |
| `POST` | `/api/check/context` | main | yes | automatic | `none` | `handle_check_context` | SourcePageRef.title of the page citing a decision |
| `POST` | `/api/context` | main | yes | automatic | `none` | `handle_context` | ChatContextResponse.context, KnowledgeContext.graph_context, Searc |
| `GET` | `/api/decisions` | main | no | not_applicable | `none` | — | DEMOTED — proof in the inventory doc |
| `GET` | `/api/decisions/domains` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/distill` | main | yes | automatic | `none` | `handle_distill` | opaque response type — fail-closed |
| `POST` | `/api/distill/{page_id}` | main | yes | automatic | `none` | `handle_redistill` | opaque response type — fail-closed |
| `POST` | `/api/documents/{source_id}/space` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/documents/{source_id}/tags` | main | no | not_applicable | `none` | — | no prose fields |
| `PUT` | `/api/documents/{source_id}/tags` | main | no | not_applicable | `none` | — | no prose fields |
| `DELETE` | `/api/documents/{source}/{source_id}` | main | no | not_applicable | `none` | — | no prose fields |
| `GET` | `/api/health` | main | no | not_applicable | `none` | — | no prose fields |
| `GET` | `/api/health` | repair | no | not_applicable | `none` | — | no prose fields |
| `GET` | `/api/home-stats` | main | yes | automatic | `none` | `handle_get_home_stats` | TopMemory.content via dismissed revision card |
| `GET` | `/api/import/batches/active` | main | no | not_applicable | `none` | — | no prose fields |
| `GET` | `/api/import/batches/{batch_id}/status` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/import/chat-export` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/import/chat-export/upload` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/import/memories` | main | no | not_applicable | `none` | — | no prose fields |
| `GET` | `/api/import/state` | main | no | not_applicable | `none` | — | no prose fields |
| `GET` | `/api/indexed-files` | main | yes | automatic | `none` | `handle_list_indexed_files` | IndexedFileInfo.title via revision card |
| `POST` | `/api/ingest/memory` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/ingest/text` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/ingest/webpage` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/webpage/fetch` | main | no | not_applicable | `none` | handle_fetch_webpage | untrusted external website text only; no stored Page/Memory reads |
| `POST` | `/api/ingest/webpage/create` | main | no | not_applicable | `none` | — | no prose fields |
| `GET` | `/api/knowledge/folders` | main | yes | automatic | `none` | `handle_list_knowledge_folders` | physical folders or authorized page ancestors |
| `POST` | `/api/knowledge/folders` | main | no | not_applicable | `none` | — | creates a physical directory without page prose |
| `POST` | `/api/knowledge/folders/rename` | main | no | not_applicable | `none` | — | renames a physical directory without page prose |
| `POST` | `/api/knowledge/folders/delete` | main | no | not_applicable | `none` | — | archives a folder's pages and removes the empty directory; no page prose |
| `POST` | `/api/pages/{id}/move` | main | yes | automatic | `none` | `handle_move_page` | EFFECT: moves an authorized live page projection |
| `GET` | `/api/knowledge/count` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/attachments` | main | no | not_applicable | `none` | — | copies one media file; returns its path and a Markdown line |
| `GET` | `/api/attachments/resolve` | main | no | not_applicable | `none` | — | path receipt only: the media file one embed names, no prose; a named page is checked visible under the truth view first |
| `GET` | `/api/attachments/file` | main | no | not_applicable | `none` | — | one image or video file, no prose; a named page is checked visible under the truth view first |
| `POST` | `/api/attachments/upload` | main | no | not_applicable | `none` | — | keeps one sent media file; returns its path and a Markdown line |
| `GET` | `/api/knowledge/path` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/knowledge/path` | main | no | not_applicable | `none` | — | asks to move the pages folder; returns folder paths only |
| `GET` | `/api/linked-vaults` | main | no | not_applicable | `none` | — | linked vault folders only |
| `POST` | `/api/linked-vaults` | main | no | not_applicable | `none` | — | links a vault; returns vault folders and a count only |
| `DELETE` | `/api/linked-vaults` | main | no | not_applicable | `none` | — | unlinks a vault; returns vault folders only |
| `POST` | `/api/linked-vaults/ai-edits` | main | no | not_applicable | `none` | — | locks or unlocks a vault's pages; returns vault folders only |
| `GET` | `/api/linked-vaults/github` | main | no | not_applicable | `none` | — | linked folders that belong to a GitHub repository, and its name; no page text |
| `POST` | `/api/linked-vaults/github` | main | no | not_applicable | `none` | — | LinkedVaultsResponse: person only; linked folders, their GitHub repository and why syncing stopped, which can name files; no page text |
| `POST` | `/api/linked-vaults/github/sync` | main | no | not_applicable | `none` | — | LinkedVaultsResponse: person only; linked folders, their GitHub repository and why syncing stopped, which can name files; no page text |
| `GET` | `/api/library/github` | main | no | not_applicable | `none` | — | LibraryOnGithub: person only; the library's repository on GitHub, a folder name and why syncing stopped, which can name files; never a token, no page text |
| `POST` | `/api/library/github` | main | no | not_applicable | `none` | — | LibraryOnGithub: person only; the library's repository on GitHub, a folder name and why syncing stopped, which can name files; never a token, no page text |
| `POST` | `/api/library/github/sync` | main | no | not_applicable | `none` | — | LibraryOnGithub: person only; the library's repository on GitHub, a folder name and why syncing stopped, which can name files; never a token, no page text |
| `GET` | `/api/lint` | main + repair | yes | automatic | `none` | `handle_lint` | LintAgentRecord.excerpt, LintAgentRecord.source_excerpt, LintCheck |
| `POST` | `/api/lint` | main + repair | yes | automatic | `none` | `handle_lint_submission` | LintAgentRecord.excerpt, LintAgentRecord.source_excerpt, LintCheck |
| `POST` | `/api/llm/test` | main | no | not_applicable | `none` | — | no prose fields |
| `GET` | `/api/memory/by-ids` | main | yes | automatic | `none` | `handle_get_memories_by_ids` | MemoryItem.title/content via dismissed card |
| `POST` | `/api/memory/confirm/{source_id}` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/memory/contradiction/{source_id}/dismiss` | main | no | not_applicable | `none` | — | no prose fields |
| `DELETE` | `/api/memory/delete/{source_id}` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/memory/entities` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/memory/entities/archive` | main | no | not_applicable | `none` | — | counts and ids only |
| `POST` | `/api/memory/entities/list` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/memory/entities/query` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/memory/entities/restore` | main | no | not_applicable | `none` | — | counts and ids only |
| `POST` | `/api/memory/entities/search` | main | no | not_applicable | `none` | — | no prose fields |
| `GET` | `/api/memory/entities/{entity_id}` | main | no | not_applicable | `none` | — | entity name, not page prose — see demotion note |
| `POST` | `/api/memory/entities/{entity_id}/observations` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/memory/entities/{id}/aliases` | main | no | not_applicable | `none` | — | no prose fields |
| `PUT` | `/api/memory/entities/{id}/confirm` | main | no | not_applicable | `none` | — | no prose fields |
| `PUT` | `/api/memory/entities/{id}/type` | main | no | not_applicable | `none` | — | updates entity type metadata only |
| `DELETE` | `/api/memory/entities/{id}/delete` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/memory/entities/{id}/merge` | main | no | not_applicable | `none` | — | no prose fields |
| `GET` | `/api/memory/graph` | main | yes | automatic | `none` | `handle_get_knowledge_graph` | GraphPageNode.title, GraphMemoryNode.title via dismissed card |
| `POST` | `/api/memory/link-entity` | main | yes | automatic | `none` | `handle_link_entity` | opaque response type — fail-closed |
| `POST` | `/api/memory/list` | main | yes | automatic | `none` | `handle_list_memories` | IndexedFileInfo.title/content via dismissed card |
| `GET` | `/api/memory/nurture` | main | yes | automatic | `none` | `handle_get_nurture_cards` | MemoryItem.title/content via staged revision card |
| `POST` | `/api/memory/observations` | main | no | not_applicable | `none` | — | no prose fields |
| `DELETE` | `/api/memory/observations/{id}` | main | no | not_applicable | `none` | — | no prose fields |
| `PUT` | `/api/memory/observations/{id}` | main | no | not_applicable | `none` | — | no prose fields |
| `PUT` | `/api/memory/observations/{id}/confirm` | main | no | not_applicable | `none` | — | no prose fields |
| `GET` | `/api/memory/pending-revision/{source_id}` | main | yes | automatic | `none` | `handle_get_pending_revision` | a waiting page change holds the page title and body; refused by its id |
| `GET` | `/api/memory/pending-revisions` | main | yes | automatic | `none` | `handle_list_pending_revisions` | waiting page changes hold page titles and bodies; stopped pages left out |
| `GET` | `/api/memory/pinned` | main | yes | automatic | `none` | `handle_list_pinned_memories` | MemoryItem.title/content via dismissed pinned card |
| `GET` | `/api/memory/recent` | main | yes | automatic | `none` | `handle_recent_memories` | RecentActivityItem.title/snippet via revision card |
| `POST` | `/api/memory/reclassify/{source_id}` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/memory/restore/{source_id}` | main | no | not_applicable | `none` | — | no prose fields |
| `GET` | `/api/memory/rejections` | main | no | not_applicable | `none` | — | DEMOTED — proof in the inventory doc |
| `POST` | `/api/memory/relations` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/memory/relations/preserve` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/memory/revision/{id}/accept` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/memory/revision/{id}/dismiss` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/memory/search` | main | yes | automatic | `none` | `handle_search_memory` | SearchResult.content, SearchResult.content_hash, SearchResult.last |
| `GET` | `/api/memory/stats` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/memory/store` | main | no | not_applicable | `none` | — | no prose fields |
| `GET` | `/api/memory/unconfirmed` | main | yes | automatic | `none` | `handle_list_unconfirmed_memories` | RecentActivityItem.title/snippet via revision card |
| `POST` | `/api/memory/{id}/correct` | main | yes | automatic | `none` | `handle_correct_memory` | opaque response type — fail-closed |
| `GET` | `/api/memory/{id}/detail` | main | yes | automatic | `none` | `handle_get_memory_detail` | MemoryItem.title/content via dismissed card |
| `GET` | `/api/memory/{id}/whole` | main | yes | automatic | `none` | `handle_get_memory_whole` | scoped MemoryItem and original tool note |
| `GET` | `/api/memory/{id}/notes` | main | yes | automatic | `none` | `handle_get_memory_notes` | original tool notes |
| `GET` | `/api/memory/noted-by` | main | no | not_applicable | `none` | — | counts and ids only |
| `GET` | `/api/memory/{id}/detail` | repair | yes | automatic | `none` | `handle_get_repair_memory_detail` | exact durable pending repair target memory |
| `POST` | `/api/memory/{id}/pin` | main | no | not_applicable | `none` | — | no prose fields |
| `GET` | `/api/memory/{id}/revisions` | main | yes | automatic | `none` | `handle_get_memory_revisions` | MemoryRevisionEntry.title/content_preview via card |
| `PUT` | `/api/memory/{id}/stability` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/memory/{id}/unpin` | main | no | not_applicable | `none` | — | no prose fields |
| `PUT` | `/api/memory/{id}/update` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/memory/{id}/update-page` | main | no | not_applicable | `none` | — | no prose fields |
| `GET` | `/api/memory/{id}/versions` | main | yes | automatic | `none` | `handle_get_version_chain` | MemoryVersionItem.title/content via revision card |
| `GET` | `/api/memory/{source_id}/enrichment-status` | main | no | not_applicable | `none` | — | DEMOTED — proof in the inventory doc |
| `GET` | `/api/on-device-model` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/on-device-model/download` | main | no | not_applicable | `none` | — | no prose fields |
| `GET` | `/api/onboarding/milestones` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/onboarding/milestones/{id}/acknowledge` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/onboarding/reset` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/outbox/drain` | main | no | not_applicable | `none` | — | drain report only |
| `GET` | `/api/outbox/status` | main | no | not_applicable | `none` | — | outbox counts only |
| `GET` | `/api/pages` | main | yes | automatic | **`collection`** | `handle_list_pages` | opaque response type — fail-closed |
| `GET` | `/api/pages/odd` | main | yes | automatic | `none` | `handle_odd_pages` | OddPage.title |
| `POST` | `/api/pages` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/pages/drafts` | main | yes | automatic | `none` | `handle_create_page_draft` | PageDraftResponse.page — filter_page on the echoed page |
| `DELETE` | `/api/pages/drafts/{id}` | main | no | not_applicable | `none` | — | no prose fields |
| `PUT` | `/api/pages/drafts/{id}` | main | yes | automatic | `none` | `handle_update_page_draft` | PageDraftResponse.page — filter_page on the echoed page |
| `POST` | `/api/pages/drafts/{id}/publish` | main | yes | automatic | `none` | `handle_publish_page_draft` | PageDraftResponse.page — filter_page on the echoed page |
| `POST` | `/api/pages/export` | main | yes | automatic | `none` | `handle_export_pages` | EFFECT: writes page prose to the requested vault |
| `GET` | `/api/pages/orphan-links` | main | yes | automatic | `none` | `handle_list_orphan_links` | OrphanLink.label, OrphanLinksResponse.orphan_labels |
| `GET` | `/api/pages/recent` | main | yes | automatic | `none` | `handle_recent_pages` | RecentActivityItem.snippet, RecentActivityItem.title; NOT Collection — carries prose and no axes |
| `GET` | `/api/changes/untold` | main | yes | automatic | `none` | `handle_untold` | UntoldPage.{title,text}; pages short of Full are dropped, carries no axes |
| `POST` | `/api/changes/told` | main | no | not_applicable | `none` | — | the mark of what a card showed; codes and times, no Page records |
| `GET` | `/api/pages/recent-changes` | main | yes | automatic | `none` | `handle_recent_page_changes` | PageChange.title; NOT Collection — carries no axes |
| `POST` | `/api/pages/search` | main | yes | automatic | **`collection`** | `handle_search_pages` | opaque response type — fail-closed |
| `DELETE` | `/api/pages/{id}` | main | yes | automatic | `none` | `handle_delete_page` | opaque response type — fail-closed |
| `GET` | `/api/pages/{id}` | main | yes | automatic | **`named_page`** | `handle_get_page` | opaque response type — fail-closed |
| `GET` | `/api/pages/{id}` | repair | yes | automatic | **`named_page`** | `handle_get_repair_page` | exact durable pending repair target page |
| `PUT` | `/api/pages/{id}` | main | no | not_applicable | `none` | — | no prose fields |
| `GET` | `/api/pages/basis-pending` | main | yes | automatic | `none` | `handle_basis_pending` | BasisPendingEntry.title, BasisPendingCiterRef.title: visible_ids filter on citers and bases |
| `GET` | `/api/pages/{id}/basis/{basis_id}/diff` | main | yes | automatic | `none` | `handle_basis_diff` | BasisDiffResponse.from_content, BasisDiffResponse.to_content: require_pair_visible before any read |
| `PUT` | `/api/pages/{id}/basis/{basis_id}` | main | yes | automatic | `none` | `handle_mark_basis` | BasisRef.title: visible_ids under the mutation grant |
| `POST` | `/api/pages/{id}/basis/{basis_id}/confirm` | main | yes | automatic | `none` | `handle_confirm_basis` | BasisRef.title: visible_ids under the mutation grant |
| `DELETE` | `/api/pages/{id}/basis/{basis_id}` | main | no | not_applicable | `none` | — | receipt only: removed flag, no prose |
| `GET` | `/api/pages/{id}/original` | main | no | not_applicable | `none` | — | provenance only: vendor, conversation id and URL, artifact id, kind and title, kept file path; no page prose; visible_ids under the truth view before the read |
| `GET` | `/api/pages/{id}/look` | main | no | not_applicable | `none` | — | the AI-drawn HTML and its version list only; saving refuses HTML that copies the page's text; visible_ids under the truth view before the read |
| `PUT` | `/api/pages/{id}/look` | main | no | not_applicable | `none` | — | receipt only: page id, look id and whether it was new; a refusal names a rule, never page text |
| `DELETE` | `/api/pages/{id}/look` | main | no | not_applicable | `none` | — | receipt only: page id and the removed look id |
| `POST` | `/api/pages/{id}/look/restore` | main | no | not_applicable | `none` | — | receipt only: page id and look id |
| `POST` | `/api/pages/{id}/look/error` | main | no | not_applicable | `none` | — | receipt only: whether the error was recorded |
| `GET` | `/api/pages/{id}/look/data` | main | yes | automatic | `none` | handle_get_page_look_data | LookData page text, sections and html, and the Space's page titles and summaries: visible_ids under the truth view before any read, links and Space pages filtered the same way |
| `POST` | `/api/originals` | main | no | not_applicable | `none` | — | keeps one session original; returns its page id and title only, no page prose |
| `GET` | `/api/pages/{id}/sentences` | main | yes | automatic | `none` | `handle_get_page_sentences` | PageSentence.text, SentenceProposal.before, SentenceProposal.after: require_visible_page under the truth view before any read |
| `POST` | `/api/pages/{id}/sentences/propose` | main | yes | automatic | `none` | `handle_propose_sentence` | SentenceProposal.before, SentenceProposal.after: require_visible_page under the mutation grant |
| `POST` | `/api/pages/{id}/sentences/proposals/{proposal_id}/accept` | main | yes | automatic | `none` | `handle_accept_sentence_proposal` | SentenceProposal.before, SentenceProposal.after: require_visible_page under the mutation grant |
| `POST` | `/api/pages/{id}/sentences/proposals/{proposal_id}/reject` | main | yes | automatic | `none` | `handle_reject_sentence_proposal` | SentenceProposal.before, SentenceProposal.after: require_visible_page under the mutation grant |
| `POST` | `/api/pages/{id}/sentences/flag` | main | no | not_applicable | `none` | — | receipt only: page id, version, sentence hash and history seq, no prose |
| `POST` | `/api/pages/{id}/sentences/revert` | main | no | not_applicable | `none` | — | receipt only: page id, new version, reverted and skipped counts, no prose |
| `POST` | `/api/pages/{id}/sentences/recheck` | main | yes | automatic | `none` | `handle_recheck_sentence` | PageSentence.text: require_visible_page under the truth view before the recheck reads it |
| `POST` | `/api/pages/code-basis/recheck` | main | yes | automatic | `none` | `handle_code_basis_recheck` | CodeBasisRecheckEntry.title: visible_ids filter on the notes |
| `POST` | `/api/pages/{id}/code-basis/cited` | main | no | not_applicable | `none` | — | git blob id of the cited file, read from the stored row: no note prose; require_page_visible before the read |
| `POST` | `/api/pages/{id}/code-basis/lines` | main | no | not_applicable | `none` | — | the cited code lines then and now, from files the note already relies on: no note prose; require_page_visible before the read |
| `GET` | `/api/pages/{id}/files` | main | **yes** | automatic | `none` | `handle_page_files` | PageFile.also_in, PageFile.dropped: titles, card names and one line of other pages, after visible_ids; the page itself is checked visible first |
| `POST` | `/api/pages/{id}/files` | main | no | not_applicable | `none` | — | receipt only: the card title, path and state of one original file |
| `POST` | `/api/pages/{id}/files/find` | main | no | not_applicable | `none` | — | file paths only: where a missing original is now |
| `GET` | `/api/pages/{id}/files/show` | main | no | not_applicable | `none` | — | one picture, video or sound the page names, no prose; the page is checked visible first |
| `GET` | `/api/steep/worklist` | main | yes | automatic | `none` | `handle_steep_worklist` | SteepWorkItem.title: visible_ids filter on the waiting notes before list and count |
| `POST` | `/api/steep/claim` | main | yes | automatic | `none` | `handle_steep_claim` | SteepClaimResponse.current_content, SteepSource.text: visible_ids on the one note before the claim reads it |
| `GET` | `/api/steep/sentences` | main | no | not_applicable | `none` | — | SentenceCheck: a state and two counts only, no memory or page text |
| `POST` | `/api/steep/sentences/next` | main | yes | automatic | `none` | `handle_next` | AiMemoryQuestion.text: one page's sentences and CheckedPage.title; settle_page opens only a page page_write_permit grants (full to an unmarked reader) |
| `POST` | `/api/steep/commit` | main | no | not_applicable | `none` | — | receipt only: outcome, card id and citation counts, no prose; the token was issued by a visibility-checked claim |
| `GET` | `/api/steep/new` | main | no | not_applicable | `none` | — | SteepNewItem.title/snippet: memory rows no note cites, staged revisions left out (distillation_row_is_reviewed); page_titles: titles only, filtered to the caller's scope; no page prose |
| `POST` | `/api/steep/new/claim` | main | no | not_applicable | `none` | — | SteepSource.text and SteepOrganizeTask.prompt: the same uncited, reviewed memory rows as /api/steep/new; link_targets and existing_page: titles only; no page prose |
| `POST` | `/api/steep/new/organize` | main | no | not_applicable | `none` | — | receipt only: organize counts and the titles of notes the claim's note may link, filtered to the claim's Space; no page prose |
| `POST` | `/api/steep/new/links` | main | no | not_applicable | `none` | — | titles only: the notes the claim's note may link and the one note on its subject, filtered to the claim's Space; no page prose |
| `POST` | `/api/steep/new/tasks` | main | no | not_applicable | `none` | — | SteepOrganizeTask.prompt: the same uncited, reviewed memory rows as /api/steep/new/claim, for a claim made in the caller's scope; no page prose |
| `GET` | `/api/steep/new/set-aside` | main | no | not_applicable | `none` | — | SteepSetAsideItem.title: the same uncited, reviewed memory rows as /api/steep/new, filtered to the caller's scope; group name: the topic Automatic's writer named; no page prose |
| `POST` | `/api/steep/new/set-aside/release` | main | no | not_applicable | `none` | — | receipt only: how many set-aside items in the caller's scope were given back |
| `GET` | `/api/team` | main | no | not_applicable | `none` | — | status only: team member names, their Spaces and access, the hosted Space names and the team listener address; no key, no page text |
| `PUT` | `/api/team` | main | no | not_applicable | `none` | — | receipt only: the team's id and the name its owner gave it; no page text |
| `POST` | `/api/team/members` | main | no | not_applicable | `none` | — | receipt only: the member just added and their new key, shown once; no page text |
| `PUT` | `/api/team/members/{id}` | main | no | not_applicable | `none` | — | receipt only: the member's name and Spaces; no page text |
| `DELETE` | `/api/team/members/{id}` | main | no | not_applicable | `none` | — | receipt only: the removed member's name and Spaces; no page text |
| `POST` | `/api/team/members/{id}/key` | main | no | not_applicable | `none` | — | receipt only: the member and their new key, shown once; no page text |
| `POST` | `/api/team/invites` | main | no | not_applicable | `none` | — | receipt only: the invited member and their one-time sign-in link, shown once; no page text |
| `POST` | `/api/team/members/{id}/invite` | main | no | not_applicable | `none` | — | receipt only: the member and their new one-time sign-in link, shown once; no page text |
| `POST` | `/api/team/members/{id}/approve` | main | no | not_applicable | `none` | — | receipt only: the member as the owner's list shows them; no page text |
| `POST` | `/api/team/members/{id}/compromised` | main | no | not_applicable | `none` | — | receipt only: the member and their new key, shown once; no page text |
| `PUT` | `/api/team/members/{id}/admin` | main | no | not_applicable | `none` | — | receipt only: the member's name, Spaces and whether they are an admin; no page text |
| `POST` | `/api/team/ai-tool/question` | main | no | not_applicable | `none` | — | team member and Space grants for the owner's question box; no Page records |
| `POST` | `/api/team/ai-tool/answer` | main | no | not_applicable | `none` | — | one team change and a one-time invite reply; no Page records |
| `GET` | `/api/team/members/{id}/keys` | main | no | not_applicable | `none` | — | status only: the names and dates of a member's AI tools, for the owner; never a key, no page text |
| `DELETE` | `/api/team/members/{id}/keys/{key}` | main | no | not_applicable | `none` | — | receipt only: the member's AI tools left, names and dates; never a key, no page text |
| `GET` | `/api/team/my-tools` | main | no | not_applicable | `none` | — | status only: this person's AI tools on each team they joined, names and dates; never a key, no page text |
| `DELETE` | `/api/team/my-tools/{id}` | main | no | not_applicable | `none` | — | receipt only: the AI tools left on that team, names and dates; never a key, no page text |
| `POST` | `/api/team/spaces` | main | no | not_applicable | `none` | — | receipt only: counts of the first sync pass of the Space hosted for the team; page files go to the folder, not the response |
| `POST` | `/api/team/library/terminal` | main | yes | automatic | `none` | `terminal` | The person-key-gated review echoes the caller's exact supplied draft and verifies original revisions without returning their stored content. |
| `GET` | `/api/team/joined/library` | main | yes | automatic | `none` | `handle_joined_library` | JoinedTeamLibraries contains remote team page titles and publisher metadata; unreachable teams carry only a typed reason. |
| `GET` | `/api/team/joined/{team_id}/pages/{page_id}` | main | yes | automatic | `none` | `handle_joined_page` | JoinedTeamPage contains the selected team page body and server-filtered sources; private citations carry no source text. |
| `GET` | `/api/team/library/draft` | main | yes | automatic | `none` | `draft` | The person-key-gated draft contains the selected personal page or memory text and its reviewable cited personal sources. |
| `POST` | `/api/team/rules/offer` | main | yes | automatic | `none` | `shared_space::offer_team_rules` | receipt for a teammate's offer to a team's Rules; an out-of-date offer carries the page's received text now |
| `POST` | `/api/team/rules/offer/{id}/withdraw` | main | no | not_applicable | `none` | — | receipt for taking back a teammate's own offer to a team's Rules; no rule text |
| `PUT` | `/api/team/rules/everywhere` | main | no | not_applicable | `none` | — | status only: the team's name and address and whether its Everywhere rules are on here; no rule text |
| `GET` | `/api/team/rules/received` | main | yes | automatic | `none` | `shared_space::received_rules_at` | team Rules pages this teammate's computer received, with where each applies |
| `GET` | `/api/team/rules/shared` | main | yes | automatic | `none` | `rulesync_team::host_shared_rules` | approved text of the team host's own Rules pages, team-wide and per Space, and for each of the person's own rules a page has with other text, that text and the change sharing it again makes |
| `POST` | `/api/team/rules/share` | main | no | not_applicable | `none` | — | receipt for sharing one group of the person's rules onto the team host's Rules |
| `POST` | `/api/team/rules/unshare` | main | no | not_applicable | `none` | — | receipt for taking a shared group back off the team host's Rules |
| `POST` | `/api/team/rules/locks` | main | no | not_applicable | `none` | — | receipt for locking one rule group on a team Rules page: its heading, the reason and whether it is locked; no page text |
| `POST` | `/api/team/rules/unlock` | main | no | not_applicable | `none` | — | receipt for taking the lock off one rule group on a team Rules page: its heading and whether it is locked; no page text |
| `GET` | `/api/team/skills/shared` | main | no | not_applicable | `none` | — | names, places and versions of the skills the team host's owner shares, and teammates' offered skill files waiting for a decision; no page text |
| `POST` | `/api/team/skills/share` | main | no | not_applicable | `none` | — | receipt for sharing one of the person's skills with the team the host keeps |
| `POST` | `/api/team/skills/unshare` | main | no | not_applicable | `none` | — | receipt for stopping sharing one skill with the team the host keeps |
| `POST` | `/api/team/skills/offer` | main | no | not_applicable | `none` | — | receipt for a teammate's offer of a change to a shared skill; an out-of-date offer carries the team's received skill files now, not page text |
| `POST` | `/api/team/skills/offer/{id}/withdraw` | main | no | not_applicable | `none` | — | receipt for taking back a teammate's own skill offer; no skill text |
| `POST` | `/api/team/skills/offers/{id}/decision` | main | no | not_applicable | `none` | — | the team host owner's Accept or Not now on a teammate's skill offer: name, place and outcome; no skill text |
| `POST` | `/api/team/rules/proposals` | main | yes | automatic | `none` | `rulesync_team::host_proposals` | pending authored versions of the team host's own Rules pages, team-wide and per Space; on an admin's or remote owner's computer, those its team server lists for them (shared_space::governed_proposals) |
| `POST` | `/api/team/rules/propose` | main | no | not_applicable | `none` | — | proposal identifier from authoring the team host's Rules |
| `POST` | `/api/team/rules/proposals/{id}/decision` | main | no | not_applicable | `none` | — | receipt for the team host's Rules version decision, or the team server's for an admin's or remote owner's decision |
| `GET` | `/api/team/library/sent` | main | no | not_applicable | `none` | `sent` | The person-key-gated read names the team, Space and send time of the owner's own team copies of one personal item, without page text. |
| `GET` | `/api/team/library/reach` | main | no | not_applicable | `none` | `reach` | The person-key-gated read lists the hosted team-library Spaces by their public names and, for each member, the names of the ones they may use and whether they can edit them, without page text. |
| `GET` | `/api/team/library/spaces` | main | no | not_applicable | `none` | `spaces` | The person-key-gated read lists hosted team-library Spaces by their public names and group settings, without page text. |
| `POST` | `/api/team/join` | main | no | not_applicable | `none` | — | status only: the team server's address, this member's id and name and the Space names they may use; no page text |
| `POST` | `/api/team/start` | main | no | not_applicable | `none` | — | status only: the team now started on this computer, its member names and Spaces, the team listener address and the address in invite links; no key, no page text |
| `POST` | `/api/team/stop` | main | no | not_applicable | `none` | — | status only: the team with its listener now off, its member names and Spaces; no key, no page text |
| `GET` | `/api/team/firewall` | main | no | not_applicable | `none` | — | status only: this server's program path and whether Windows Firewall lets other computers reach it; no page text |
| `GET` | `/api/team/membership` | main | no | not_applicable | `none` | — | status only: the addresses of the team servers this computer joined, each team's id and name, and whether this person owns it; no key, no page text |
| `POST` | `/api/team/membership` | main | no | not_applicable | `none` | — | receipt only: who the invite link's key belongs to on its team, their Spaces and role; no page text |
| `DELETE` | `/api/team/membership` | main | no | not_applicable | `none` | — | receipt only: that the team was forgotten here; no page text |
| `POST` | `/api/steep/new/commit` | main | no | not_applicable | `none` | — | receipt only: outcome, new note id and title, citation counts; the token was issued by a Space-scoped claim |
| `POST` | `/api/pages/{id}/code-basis/confirm` | main | no | not_applicable | `none` | — | receipt only: CodeBasisRef carries file path, lines and state, no note prose |
| `DELETE` | `/api/pages/{id}/code-basis` | main | no | not_applicable | `none` | — | receipt only: removed flag, no prose |
| `POST` | `/api/sessions` | main | no | not_applicable | `none` | — | AgentSession carries no page prose |
| `GET` | `/api/sessions/{id}` | main | yes | automatic | `none` | `handle_get_session` | SessionPageEntry.title |
| `POST` | `/api/sessions/{id}/things/move` | main | no | not_applicable | `none` | — | ThingSummary: thing title, Brief status line and Space names, no page prose |
| `POST` | `/api/sessions/{id}/saved-in` | main | no | not_applicable | `none` | — | SavedInResponse: thing id, thing title and an app link, no page prose |
| `GET` | `/api/things` | main | no | not_applicable | `none` | — | ThingSummary: thing title, Brief status line and Space names, no page prose |
| `GET` | `/api/things/points` | main | no | not_applicable | `none` | — | ThingNightPointsResponse: thing titles and Space names, memory ids and titles, no page prose |
| `GET` | `/api/things/{id}` | main | yes | automatic | `none` | `handle_get_thing` | ThingPageEntry.title |
| `GET` | `/api/things/{id}/map` | main | no | not_applicable | `none` | — | ThingMapResponse: point labels written for the map and conversation ids, no page prose |
| `GET` | `/api/conversations/search` | main | no | not_applicable | `none` | — | ConversationSearchResponse: sentences from AI tool transcripts with conversation and thing titles, no page prose |
| `GET` | `/api/sessions/{id}/lines` | main | no | not_applicable | `none` | — | ConversationLinesResponse: one AI tool transcript's lines with its conversation and thing titles, no page prose |
| `GET` | `/api/sidebar/order` | main | no | not_applicable | `none` | — | no prose fields |
| `PUT` | `/api/sidebar/order` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/skills/refresh` | main | no | not_applicable | `none` | — | SkillsRefreshResponse contains counts only |
| `GET` | `/api/skills/rules` | main | yes | automatic | `none` | `handle_read_rules` | approved Space rule lines and source page titles; only accepted, eligible rules are returned |
| `GET` | `/api/skills/delivery` | main | no | not_applicable | `none` | — | RulesDeliveryResponse: AI tool names, file paths, states, a time and a count; no rule or page text |
| `GET` | `/api/skills/registry/proposals` | main | no | not_applicable | `none` | — | proposal previews of personal tool files |
| `GET` | `/api/skills/spaces/suggestions` | main | yes | automatic | `none` | `handle_space_suggestions` | candidate rule lines and Space names awaiting person acceptance |
| `POST` | `/api/skills/spaces/{id}/accept` | main | no | not_applicable | `none` | — | person acceptance receipt contains status and rules page id only |
| `POST` | `/api/skills/spaces/{id}/decline` | main | no | not_applicable | `none` | — | person decline receipt contains status only |
| `POST` | `/api/skills/spaces/{id}/undo` | main | no | not_applicable | `none` | — | nightly undo receipt contains status and rules page id only |
| `GET` | `/api/skills/suggestions` | main | yes | automatic | `none` | `handle_suggestions` | SkillSuggestion carries a library-derived line and its generated source Page title |
| `POST` | `/api/skills/suggestions/{id}/apply` | main | yes | automatic | `none` | `handle_apply_suggestion` | SkillSuggestionActionResponse returns the library-derived suggestion and source Page title |
| `POST` | `/api/skills/suggestions/{id}/dismiss` | main | yes | automatic | `none` | `handle_dismiss_suggestion` | SkillSuggestionActionResponse returns the library-derived suggestion and source Page title |
| `POST` | `/api/skills/suggestions/{id}/undo` | main | yes | automatic | `none` | `handle_undo_suggestion` | SkillSuggestionActionResponse returns the library-derived suggestion and source Page title |
| `GET` | `/api/skills/record` | main | yes | automatic | `none` | `handle_record` | Space-filtered SkillBorrowRecord carries source page titles and rule ids |
| `POST` | `/api/skills/record` | main | no | not_applicable | `none` | — | self-report receipt contains a boolean and rule id only |
| `POST` | `/api/skills/rules` | main | no | not_applicable | `none` | — | SaveRuleResponse: a receipt for the rule the caller just sent (status, rule id, the saved-rules page's id and title, where it was saved from, the names of the AI tools it reached); no other page text |
| `POST` | `/api/skills/rules/{id}/remove` | main | no | not_applicable | `none` | — | RemoveRuleResponse: status, the rule id the caller sent and the saved-rules page's id and title, the names of the AI tools it reached; never the rule's text |
| `GET` | `/api/skills/registry/search` | main | no | not_applicable | `none` | — | SkillSearchResponse: skills.sh results and their safety verdicts; no library text |
| `GET` | `/api/skills/registry/preview` | main | no | not_applicable | `none` | — | SkillPreview: another author's skill files fetched from GitHub; no library text |
| `GET` | `/api/skills/registry/installed` | main | no | not_applicable | `none` | — | InstalledSkillsResponse: SKILL.md folders Wenlan holds and the person's own additions; no Page prose |
| `GET` | `/api/skills/registry/local` | main | no | not_applicable | `none` | — | LocalSkillsResponse: names, folders and descriptions of skills in AI tool folders; no Page prose |
| `POST` | `/api/skills/registry/import` | main | no | not_applicable | `none` | — | SkillImportResult: skill names, the names of the tools that hold them and refusal reasons only |
| `POST` | `/api/skills/registry/share` | main | no | not_applicable | `none` | — | SkillShareResult: skill name and names of tools receiving it; no skill text or Page prose |
| `POST` | `/api/skills/registry/share/undo` | main | no | not_applicable | `none` | — | SkillShareUndoResult: skill name and original tool only; no skill text or Page prose |
| `POST` | `/api/skills/registry/share/dismiss` | main | no | not_applicable | `none` | — | Unit response: no skill text or Page prose |
| `POST` | `/api/skills/registry/install` | main | no | not_applicable | `none` | — | SkillInstallResult: the installed skill's record and the folders it was copied to |
| `POST` | `/api/skills/registry/remove` | main | no | not_applicable | `none` | — | SkillRemoveResponse: removed skill name, exact folders moved out of tool homes and undo id when available; no library text |
| `POST` | `/api/skills/registry/remove/preview` | main | no | not_applicable | `none` | `handle_registry_remove_preview` | SkillRemovePreview: exact tool folders for taken-in or tool-only removal; person only, no library text |
| `POST` | `/api/person/browser-pass` | main | no | not_applicable | `none` | — | BrowserPassResponse: a one-time pass for wenlan open; never the person key, no page text |
| `GET` | `/api/person/here` | main | no | not_applicable | `none` | — | PersonHereResponse: whether the asking tab counts as the person; a yes or no, no page text |
| `GET` | `/api/fs/folder-check` | main | no | not_applicable | `none` | — | FolderCheckResponse: whether a typed path is there and is a folder, and its full path; person only, no page text |
| `GET` | `/api/github/sign-in` | main | no | not_applicable | `none` | — | GithubSignInStatus: person only; the sign-in's state, the GitHub name and a waiting short code; never a token, no page text |
| `POST` | `/api/github/sign-in/check` | main | no | not_applicable | `none` | — | GithubSignInStatus: person only; the sign-in's state, the GitHub name and a waiting short code; never a token, no page text |
| `POST` | `/api/github/sign-in/start` | main | no | not_applicable | `none` | — | GithubSignInStatus: person only; the sign-in's state, the GitHub name and a waiting short code; never a token, no page text |
| `POST` | `/api/github/sign-out` | main | no | not_applicable | `none` | — | GithubSignInStatus: person only; the sign-in's state, the GitHub name and a waiting short code; never a token, no page text |
| `GET` | `/api/memories/{source_id}/said` | main | no | not_applicable | `none` | — | MemorySaidResponse: the transcript lines one memory came from with its conversation and thing titles, no page prose |
| `POST` | `/api/things/{id}/map/ops` | main | no | not_applicable | `none` | — | ThingMapOpsResponse: point labels written for the map and conversation ids, no page prose |
| `PATCH` | `/api/things/{id}` | main | no | not_applicable | `none` | — | ThingSummary: thing title, Brief status line and Space names, no page prose |
| `POST` | `/api/things/{id}/hide` | main | no | not_applicable | `none` | — | ThingSummary: thing title, Brief status line and Space names, no page prose |
| `POST` | `/api/things/{id}/merge` | main | no | not_applicable | `none` | — | ThingSummary: thing title, Brief status line and Space names, no page prose |
| `POST` | `/api/things/{id}/keep-apart` | main | no | not_applicable | `none` | — | ThingSummary: thing title, Brief status line and Space names, no page prose |
| `POST` | `/api/things/{id}/dream/undo` | main | no | not_applicable | `none` | — | ThingSummary: thing title, Brief status line and Space names, no page prose |
| `POST` | `/api/things/{id}/tidy/{memory_id}/undo` | main | no | not_applicable | `none` | — | ThingSummary: thing title, Brief status line and Space names, no page prose |
| `POST` | `/api/things/nights/undo` | main | no | not_applicable | `none` | — | NightsUndo: two counts only, no page prose |
| `POST` | `/api/things/points/connect` | main | no | not_applicable | `none` | — | NightLinksBackfill: counts only, no page prose |
| `POST` | `/api/things/points/connect/undo` | main | no | not_applicable | `none` | — | NightLinksBackfillUndo: a count only, no page prose |
| `GET` | `/api/things/old-pass` | main | no | not_applicable | `none` | — | OldMemoryPassResponse: a time and counts only, no page prose |
| `POST` | `/api/things/old-pass` | main | no | not_applicable | `none` | — | OldMemoryPass: a time and counts only, no page prose |
| `POST` | `/api/things/old-pass/undo` | main | no | not_applicable | `none` | — | OldMemoryPassResponse: a time and counts only, no page prose |
| `GET` | `/api/import/ai-memory` | main | no | not_applicable | `none` | — | AiMemoryImportStatus: counts and a time only, no memory or page text |
| `POST` | `/api/import/ai-memory` | main | no | not_applicable | `none` | — | AiMemoryImportSummary: counts and a time only, no memory or page text |
| `POST` | `/api/import/ai-memory/undo` | main | no | not_applicable | `none` | — | AiMemoryImportUndo: counts and a time only, no memory or page text |
| `POST` | `/api/import/ai-memory/undo-tool` | main | no | not_applicable | `none` | — | AiMemoryToolUndo: a tool name, counts and a time only, no memory or page text |
| `POST` | `/api/import/ai-memory/follow-tool` | main | no | not_applicable | `none` | — | AiMemoryImportSummary: counts and a time only, no memory or page text |
| `POST` | `/api/import/ai-memory/told` | main | no | not_applicable | `none` | — | AiMemoryTold: a count, tool names and Wenlan's own fixed notice words only, no memory or page text |
| `GET` | `/api/import/ai-memory/session` | main | no | not_applicable | `none` | — | AiMemorySession: a state and a count only, no memory or page text |
| `POST` | `/api/import/ai-memory/session/next` | main | no | not_applicable | `none` | — | AiMemoryQuestion.text: the AI tools' own notes and the memory and document rows near them; pages are left out of a pass a conversation answers; no page prose |
| `POST` | `/api/memory/sort-topics` | main | no | not_applicable | `none` | — | MemoryTopicSort: counts and a reason code only, no memory or page text |
| `GET` | `/api/pages/{id}/sessions` | main | yes | automatic | `none` | `handle_get_page_sessions` | names the page; AgentSession carries no page prose |
| `POST` | `/api/pages/{id}/archive` | main | yes | automatic | `none` | `handle_archive_page` | opaque response type — fail-closed |
| `POST` | `/api/pages/{id}/rename` | main | yes | automatic | `none` | `handle_rename_page` | title metadata — echoes only the caller's title; projection retains automatic page_write_permit |
| `POST` | `/api/pages/{id}/restore` | main | yes | automatic | **`named_page`** | `handle_restore_page` | scoped title receipt after named-page truth filter; projection retains automatic page_write_permit |
| `POST` | `/api/pages/{id}/restore-version` | main | yes | automatic | **`named_page`** | `handle_restore_page_version` | PageWriteResponse held-back sentences of one page after the named-page truth filter, like its revisions; the write itself goes through the normal page write path |
| `POST` | `/api/pages/{id}/fix` | main | yes | automatic | **`named_page`** | `handle_fix_page_range` | the rewritten stretch of one page after the named-page truth filter, like restore-version; the write itself goes through the normal page write path |
| `POST` | `/api/pages/{id}/fix/source` | main | yes | automatic | **`named_page`** | `handle_fix_page_source` | titles of the sources of one page and of the pages that use them, after the named-page truth filter, for the person at this computer only |
| `POST` | `/api/pages/{id}/fix/source/undo` | main | yes | automatic | **`named_page`** | `handle_undo_fix_page_source` | titles of the sources of one page and of the pages that use them, after the named-page truth filter, for the person at this computer only |
| `POST` | `/api/pages/{id}/space` | main | yes | automatic | **`named_page`** | `handle_set_page_space` | Space receipt and source positions after named-page truth filter; projection retains automatic page_write_permit |
| `POST` | `/api/pages/{id}/export` | main | yes | automatic | `none` | `handle_export_page` | EFFECT: writes page prose to the requested vault |
| `GET` | `/api/pages/{id}/links` | main | yes | automatic | **`named_page`** | `handle_get_page_links` | PageLinkInbound.label, PageLinkOutbound.label |
| `DELETE` | `/api/pages/{id}/map` | main | yes | automatic | `none` | `handle_reset_page_map` | opaque response type — fail-closed |
| `GET` | `/api/pages/{id}/map` | main | yes | automatic | `none` | `handle_get_page_map` | PageMapEdge.label, PageMapNode.label — refuses, see page-map note |
| `POST` | `/api/pages/{id}/map/edges` | main | yes | automatic | `none` | `handle_create_map_edge` | PageMapEdge.label |
| `DELETE` | `/api/pages/{id}/map/edges/{edge_id}` | main | yes | automatic | `none` | `handle_delete_map_edge` | PageMapEdge.label |
| `PATCH` | `/api/pages/{id}/map/edges/{edge_id}` | main | yes | automatic | `none` | `handle_patch_map_edge` | PageMapEdge.label |
| `POST` | `/api/pages/{id}/map/improve` | main | yes | automatic | `none` | `handle_improve_page_map` | PageMapEdge.label, PageMapNode.label |
| `PUT` | `/api/pages/{id}/map/layout` | main | yes | automatic | `none` | `handle_put_page_map_layout` | PageMapEdge.label, PageMapNode.label |
| `POST` | `/api/pages/{id}/map/nodes` | main | yes | automatic | `none` | `handle_create_map_node` | PageMapNode.label |
| `DELETE` | `/api/pages/{id}/map/nodes/{node_id}` | main | yes | automatic | `none` | `handle_delete_map_node` | PageMapNode.label |
| `PATCH` | `/api/pages/{id}/map/nodes/{node_id}` | main | yes | automatic | `none` | `handle_patch_map_node` | PageMapNode.label |
| `POST` | `/api/pages/{id}/review` | main | no | not_applicable | `none` | — | receipt only: version, content digest, nonce digest — no prose |
| `PUT` | `/api/pages/{id}/review-required` | main | no | not_applicable | `none` | — | flag receipt only: page id and review_required — no prose |
| `GET` | `/api/pages/{id}/revisions` | main | yes | automatic | **`named_page`** | `handle_get_page_revisions` | PageChangelogEntry.citations_summary, PageChangelogEntry.delta_sum |
| `GET` | `/api/pages/{id}/sources` | main | yes | automatic | **`named_page`** | `handle_get_page_sources` | MemoryItem.content, MemoryItem.source_text, MemoryItem.summary, Me |
| `GET` | `/api/palace/layout` | main | no | not_applicable | `none` | — | layout positions and the person's own labels and notes; no page prose |
| `PUT` | `/api/palace/layout` | main | no | not_applicable | `none` | — | layout positions and the person's own labels and notes; no page prose |
| `POST` | `/api/palace/layout/revert` | main | no | not_applicable | `none` | — | layout positions and the person's own labels and notes; no page prose |
| `GET` | `/api/profile` | main | no | not_applicable | `none` | — | no prose fields |
| `PUT` | `/api/profile` | main | no | not_applicable | `none` | — | no prose fields |
| `GET` | `/api/profile/narrative` | main | no | not_applicable | `none` | — | DEMOTED — proof in the inventory doc |
| `POST` | `/api/profile/narrative/regenerate` | main | no | not_applicable | `none` | — | DEMOTED — proof in the inventory doc |
| `GET` | `/api/refinery/queue` | main | yes | automatic | `none` | `handle_list_refinements` | proposal rows name pages by title; stopped pages left out |
| `GET` | `/api/refinery/queue` | repair | no | not_applicable | `none` | `handle_list_repair_queue` | validated durable repair review row only |
| `POST` | `/api/refinery/queue/{id}/accept` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/refinery/queue/{id}/reject` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/repairs/apply` | main + repair | yes | automatic | `none` | `handle_apply` | RepairTarget.label_key |
| `POST` | `/api/repairs/status` | main + repair | yes | automatic | `none` | `handle_status` | RepairTarget.label_key |
| `POST` | `/api/repairs/cancel` | main + repair | yes | automatic | `none` | `handle_cancel` | RepairTarget.label_key |
| `POST` | `/api/repairs/plan` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/repairs/plan-current` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/repairs/plan/entries` | main | yes | automatic | `none` | `handle_plan_entries` | RepairMutation.after_title, RepairMutation.before_title, RepairSys |
| `POST` | `/api/repairs/prepare` | main | yes | automatic | `none` | `handle_prepare` | RepairMutation.after_title, RepairMutation.before_title, RepairTar |
| `POST` | `/api/repairs/prepare-current` | main | yes | automatic | `none` | `handle_prepare_current` | RepairMutation.after_title, RepairMutation.before_title, RepairTar |
| `POST` | `/api/repairs/prepare-operation` | main | yes | automatic | `none` | `handle_prepare_operation` | RepairMutation.after_title, RepairMutation.before_title, RepairTar |
| `POST` | `/api/repairs/prepare-operation/status` | main + repair | yes | automatic | `none` | `handle_prepare_status` | RepairMutation.after_title, RepairMutation.before_title, RepairTar |
| `POST` | `/api/repairs/prepare-operation/cancel` | main + repair | yes | automatic | `none` | `handle_prepare_cancel` | RepairMutation.after_title, RepairMutation.before_title, RepairTar |
| `GET` | `/api/repairs/recovery/{review_id}` | main + repair | yes | automatic | `none` | `handle_get_repair_recovery` | RepairManifest and optional RepairApplyReceipt |
| `POST` | `/api/repairs/verify` | main + repair | no | not_applicable | `none` | — | no prose fields |
| `GET` | `/api/repairs/runtime` | main + repair | no | not_applicable | `none` | — | process identity and lifecycle flags only |
| `POST` | `/api/repairs/runtime/resume` | main + repair | no | not_applicable | `none` | — | process identity and lifecycle flags only |
| `GET` | `/api/retrievals/recent` | main | yes | automatic | `none` | `handle_recent_retrievals` | RetrievalEvent.memory_snippets, RetrievalEvent.page_titles |
| `POST` | `/api/search` | main | yes | automatic | `none` | `handle_search` | SearchResult.content, SearchResult.content_hash, SearchResult.last |
| `DELETE` | `/api/setup/anthropic-key` | main | no | not_applicable | `none` | — | no prose fields |
| `PUT` | `/api/setup/anthropic-key` | main | no | not_applicable | `none` | — | no prose fields |
| `GET` | `/api/setup/status` | main + repair | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/shutdown` | main | yes | automatic | `none` | `handle_shutdown` | opaque response type — fail-closed |
| `GET` | `/api/snapshots` | main | no | not_applicable | `none` | — | DEMOTED — proof in the inventory doc |
| `GET` | `/api/snapshots/{id}/captures` | main | no | not_applicable | `none` | — | DEMOTED — proof in the inventory doc |
| `GET` | `/api/snapshots/{id}/captures-with-content` | main | no | not_applicable | `none` | — | DEMOTED — proof in the inventory doc |
| `POST` | `/api/snapshots/{id}/delete` | main | no | not_applicable | `none` | — | no prose fields |
| `GET` | `/api/research/rules` | main | no | not_applicable | `none` | — | OrganizeRules contains rule text and revision, no Page prose |
| `POST` | `/api/research/rules` | main | no | not_applicable | `none` | — | OrganizeRules contains rule text and revision, no Page prose |
| `GET` | `/api/research/runs` | main | no | not_applicable | `none` | — | ResearchRunsResponse contains coverage, rule snapshots and bare Page IDs/versions, no Page prose |
| `POST` | `/api/research/runs` | main | no | not_applicable | `none` | — | OrganizeRun contains coverage, rule snapshots and bare Page IDs/versions, no Page prose |
| `GET` | `/api/research/runs/{id}` | main | no | not_applicable | `none` | — | OrganizeRun contains coverage, rule snapshots and bare Page IDs/versions, no Page prose |
| `POST` | `/api/research/runs/{id}` | main | no | not_applicable | `none` | — | OrganizeRun contains coverage, rule snapshots and bare Page IDs/versions, no Page prose |
| `POST` | `/api/research/runs/{id}/read-source` | main | no | not_applicable | `none` | — | Exact selected indexed Source text with immutable run generation and server-served Unicode-prefix receipt; no Page prose |
| `GET` | `/api/research/classifications` | main | no | not_applicable | `none` | — | SourceClassificationDecisions contains tag decisions only |
| `POST` | `/api/research/classifications` | main | no | not_applicable | `none` | — | ClassificationProposalResult contains proposal ID and created flag only |
| `POST` | `/api/research/merge-tags` | main | no | not_applicable | `none` | — | MergeResearchTagsResponse contains updated count only |
| `GET` | `/api/zotero/items` | main | no | not_applicable | `none` | — | local Zotero top-level article selection metadata; no page prose |
| `POST` | `/api/pages/{id}/export-capture` | main | yes | automatic | `none` | `page_export_routes::capture` | immutable export bundle Page prose is scoped, incarnation-fenced and Full-only under automatic visibility |
| `GET` | `/api/pages/{id}/export-versions` | main | yes | automatic | `none` | `page_export_routes::versions` | immutable export bundle Page prose is scoped, incarnation-fenced and Full-only under automatic visibility |
| `GET` | `/api/pages/{id}/export-bundles/{bundle_id}` | main | yes | automatic | `none` | `page_export_routes::bundle` | immutable export bundle Page prose is scoped, incarnation-fenced and Full-only under automatic visibility |
| `GET` | `/api/source-annotations` | main | yes | automatic | `none` | `handle_get_source_annotation` | SourceAnnotation.pages includes only active scoped Pages visible under the request grant |
| `POST` | `/api/source-annotations` | main | yes | automatic | `none` | `handle_update_source_annotation` | SourceAnnotation.pages includes only active scoped Pages visible under the request grant |
| `GET` | `/api/sources` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/sources` | main | no | not_applicable | `none` | — | no prose fields |
| `DELETE` | `/api/sources/{id}` | main | no | not_applicable | `none` | — | no prose fields |
| `PATCH` | `/api/sources/{id}` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/sources/{id}/sync` | main | no | not_applicable | `none` | — | no prose fields |
| `GET` | `/api/sources/{id}/unreadable-files` | main | no | not_applicable | `none` | — | file paths and a skip reason; no prose |
| `GET` | `/api/sources/{id}/ai-changes` | main | no | not_applicable | `none` | — | one note setting; no prose |
| `PUT` | `/api/sources/{id}/ai-changes` | main | no | not_applicable | `none` | — | sets one note setting; no prose |
| `GET` | `/api/notes/proposals` | main | no | not_applicable | `none` | — | the person's note text, not page prose |
| `POST` | `/api/notes/proposals` | main | no | not_applicable | `none` | — | records an AI's note change; not page prose |
| `GET` | `/api/notes/proposals/{id}` | main | no | not_applicable | `none` | — | the person's note text, not page prose |
| `DELETE` | `/api/notes/proposals/{id}` | main | no | not_applicable | `none` | — | drops a note proposal |
| `POST` | `/api/notes/proposals/{id}/accept` | main | no | not_applicable | `none` | — | writes the person's note; returns its path |
| `GET` | `/api/spaces` | main | no | not_applicable | `none` | — | DEMOTED — proof in the inventory doc |
| `POST` | `/api/spaces` | main | no | not_applicable | `none` | — | DEMOTED — proof in the inventory doc |
| `DELETE` | `/api/spaces/default` | main | no | not_applicable | `none` | — | no prose fields |
| `GET` | `/api/spaces/default` | main | no | not_applicable | `none` | — | DEMOTED — proof in the inventory doc |
| `PUT` | `/api/spaces/default` | main | no | not_applicable | `none` | — | DEMOTED — proof in the inventory doc |
| `POST` | `/api/spaces/reorder` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/spaces/{from}/move-to/{to}` | main | yes | automatic | `none` | `handle_move_space` | opaque response type — fail-closed |
| `DELETE` | `/api/spaces/{name}` | main | yes | automatic | `none` | `handle_delete_space` | opaque response type — fail-closed |
| `PUT` | `/api/spaces/{name}` | main | no | not_applicable | `none` | — | DEMOTED — proof in the inventory doc |
| `POST` | `/api/spaces/{name}/confirm` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/spaces/{name}/pin` | main | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/spaces/{name}/shared/sync` | main | no | not_applicable | `none` | — | receipt only: counts of page versions written to and taken from the shared folder; page files go to the folder, not the response |
| `GET` | `/api/spaces/{name}/shared` | main | no | not_applicable | `none` | — | status only: the shared folder, the member names and the last sync pass (when, counts, why it is paused); no page text |
| `DELETE` | `/api/spaces/{name}/shared` | main | no | not_applicable | `none` | — | receipt only: stops sharing the Space from here; {ok: true} |
| `POST` | `/api/pages/{id}/shared/sync` | main | no | not_applicable | `none` | — | receipt only: counts of page versions of one page written to and taken from its shared folder; page files go to the folder, not the response |
| `GET` | `/api/pages/{id}/shared` | main | no | not_applicable | `none` | — | status only: one page's shared folder, member names and last sync pass; no page text |
| `DELETE` | `/api/pages/{id}/shared` | main | no | not_applicable | `none` | — | receipt only: stops sharing one page from here; {ok: true} |
| `POST` | `/api/library/shared/sync` | main | no | not_applicable | `none` | — | receipt only: counts of page versions of the whole library written to and taken from its shared folder; page files go to the folder, not the response |
| `POST` | `/api/library/shared/main` | main | no | not_applicable | `none` | — | status only: makes one of the library's computers the main one; returns the library's folder, computer names and last sync pass; no page text |
| `GET` | `/api/library/shared` | main | no | not_applicable | `none` | — | status only: the library's shared folder, member names and last sync pass; no page text |
| `DELETE` | `/api/library/shared` | main | no | not_applicable | `none` | — | receipt only: stops sharing the library from here; {ok: true} |
| `GET` | `/api/shared` | main | no | not_applicable | `none` | — | status only: every shared Space name or page id with its folder, member names and last sync pass; no page text |
| `POST` | `/api/shared/folder` | main | no | not_applicable | `none` | — | status only: what a folder's space.json says it shares (a Space name or a page title and id) and member names; no page text |
| `POST` | `/api/spaces/{name}/star` | main | yes | automatic | `none` | `handle_toggle_space_starred` | opaque response type — fail-closed |
| `POST` | `/api/spaces/{name}/wiki/docs` | main | no | not_applicable | `none` | — | receipt only: the doc fix just recorded or declined (repository file text, not page text) and the open count |
| `GET` | `/api/rules/setup/status` | main | no | not_applicable | `none` | — | read-only local tool setup and pending reviews for the authenticated person |
| `POST` | `/api/rules/setup/adopt` | main | no | not_applicable | `none` | — | local tool setup receipt with relative paths and local file diffs |
| `POST` | `/api/rules/setup/adopt/preview` | main | no | not_applicable | `none` | — | read-only local adoption plan for the authenticated person |
| `POST` | `/api/rules/setup/use-shared-again` | main | no | not_applicable | `none` | — | local tool setup receipt for one tool's rule file |
| `POST` | `/api/rules/setup/use-shared-again/preview` | main | no | not_applicable | `none` | — | read-only plan for one tool's rule file for the authenticated person |
| `POST` | `/api/rules/setup/share` | main | no | not_applicable | `none` | — | local tool setup receipt with relative paths and local file diffs |
| `POST` | `/api/rules/setup/share/preview` | main | no | not_applicable | `none` | — | read-only local sharing plan for the authenticated person |
| `POST` | `/api/rules/setup/checkout` | main | no | not_applicable | `none` | — | checkout-specific rules receipt and private output path |
| `POST` | `/api/rules/setup/restore` | main | no | not_applicable | `none` | — | local tool setup restoration receipt |
| `POST` | `/api/rules/setup/skill-updates` | main | no | not_applicable | `none` | — | release metadata for personally adopted tools, no page text |
| `GET` | `/api/rules/setup/shared-edits` | main | no | not_applicable | `none` | — | local shared rule edit confirmation list |
| `POST` | `/api/rules/setup/shared-edits/decide` | main | no | not_applicable | `none` | — | personal confirmation of local shared rule edit |
| `GET` | `/api/rules/setup/review` | main | yes | automatic | `none` | review_list::list | private review queue can contain a preview of eligible page rules |
| `POST` | `/api/rules/setup/review/dismiss-update` | main | no | not_applicable | `none` | — | dismisses a local release notice without changing a page |
| `POST` | `/api/rules/setup/review/update-plan` | main | no | not_applicable | `none` | — | shows what a skill's new version changes in the tool folders |
| `POST` | `/api/rules/setup/review/take-update` | main | no | not_applicable | `none` | — | writes an adopted skill's new version to the tool folders |
| `POST` | `/api/rules/setup/review/undo-update` | main | no | not_applicable | `none` | — | puts back the version a skill update replaced in the tool folders |
| `POST` | `/api/rules/setup/review` | main | no | not_applicable | `none` | — | local tool setup review receipt with local file diffs |
| `POST` | `/api/rules/setup/review/preview` | main | no | not_applicable | `none` | — | local tool setup review preview with local file diffs and destination permissions |
| `POST` | `/api/rules/setup/settings/apply` | main | no | not_applicable | `none` | — | local settings write receipt |
| `POST` | `/api/rules/setup/settings/preview` | main | no | not_applicable | `none` | — | settings plan contains safe local settings additions |
| `POST` | `/api/rules/setup/sync` | main | no | not_applicable | `none` | — | local tool setup receipt with local file diffs |
| `POST` | `/api/rules/personal/show` | main | no | not_applicable | `none` | — | local personal master text and line origins; no Page records |
| `POST` | `/api/rules/personal/propose` | main | no | not_applicable | `none` | — | local personal master and submitted rule edit preview; no Page records |
| `POST` | `/api/rules/web/suggest` | main | no | not_applicable | `none` | — | receipt for a web app's rule or skill suggestion card; no Page records |
| `POST` | `/api/rules/web/withdraw` | main | no | not_applicable | `none` | — | names of a web app's own waiting skill suggestions taken back; no Page records |
| `GET` | `/api/rules/personal/overview` | main | no | not_applicable | `none` | — | local shared rules and each tool's own lines, read-only; no Page records |
| `GET` | `/api/rules/personal/skills` | main | no | not_applicable | `none` | — | held skill names, descriptions, scope and file lists, read-only; no Page records |
| `POST` | `/api/rules/personal/skills/read` | main | no | not_applicable | `none` | — | one held skill's SKILL.md or text file, read-only; no Page records |
| `GET` | `/api/rules/personal/merge-pages` | main | yes | automatic | `none` | merge_preview | private preview of approved every-Space rules through the eligible page reader |
| `POST` | `/api/rules/personal/merge-pages` | main | no | not_applicable | `none` | — | person declines the local move offer; response contains no page text |
| `GET` | `/api/rules/personal/plan/{id}` | main | yes | automatic | `none` | personal_rules::plan | private in-memory preview can contain an eligible page's rules |
| `POST` | `/api/rules/personal/apply` | main | no | not_applicable | `none` | — | person-confirmed local personal rule version; no Page records |
| `GET` | `/api/rules/personal/ai-tool/waiting` | main | no | not_applicable | `none` | — | waiting page-move offer ids, rule counts, tool names and fingerprints for the local AI tool; no page text |
| `POST` | `/api/rules/personal/ai-tool/answer` | main | no | not_applicable | `none` | — | person-answered local personal rule version summary relayed by the AI tool; no Page records |
| `POST` | `/api/rules/personal/ai-tool/undo` | main | no | not_applicable | `none` | — | whether the AI tool's own rule or skill change was taken back; no Page records |
| `GET` | `/api/rules/review/ai-tool/waiting` | main | no | not_applicable | `none` | — | local rule review cards for the AI tool's question box; no Page records |
| `POST` | `/api/rules/review/ai-tool/answer` | main | no | not_applicable | `none` | — | receipt for a rule review answered in the AI tool's question box; no Page records |
| `GET` | `/api/rules/personal/applied` | main | no | not_applicable | `none` | — | local record of rule changes Wenlan made by itself; no Page records |
| `POST` | `/api/rules/personal/applied/{id}/undo` | main | no | not_applicable | `none` | — | takes back a rule change Wenlan made by itself; no Page records |
| `GET` | `/api/rules/personal/history` | main | no | not_applicable | `none` | — | local personal rule version summaries; no Page records |
| `GET` | `/api/rules/personal/history/{id}` | main | no | not_applicable | `none` | — | local personal rule history snapshot; no Page records |
| `POST` | `/api/rules/personal/history/{id}/propose` | main | no | not_applicable | `none` | — | local personal rule restore preview; no Page records |
| `POST` | `/api/rules/personal/history/{id}/undo-bring-in` | main | no | not_applicable | `none` | — | person-only Bring in Undo returns the restored personal rule version; no Page records |
| `POST` | `/api/skills/registry/review` | main | no | not_applicable | `none` | — | receipt for a personal skill proposal decision |
| `GET` | `/api/skills/registry/ai-tool/waiting` | main | no | not_applicable | `none` | — | waiting AI-proposed personal skill files, tool names and delivery tokens for the local AI tool's question box; no Page records |
| `POST` | `/api/skills/registry/ai-tool/answer` | main | no | not_applicable | `none` | — | receipt for a personal skill proposal the person accepted in the AI tool's question box |
| `POST` | `/api/skills/registry/save` | main | no | not_applicable | `none` | — | saved skill or pending proposal from uploaded tool files |
| `POST` | `/api/skills/registry/withdraw` | main | no | not_applicable | `none` | — | names of an AI tool's own waiting skill suggestions taken back; no Page records |
| `GET` | `/api/remote-link/status` | main | no | not_applicable | `none` | — | RemoteLinkStatus: fixed lifecycle status and retry counters only; no profile or credential data |
| `POST` | `/api/remote-link/reload` | main | no | not_applicable | `none` | — | RemoteLinkStatus: person-key-gated lifecycle command; fixed status only |
| `POST` | `/api/remote-link/stop` | main | no | not_applicable | `none` | — | RemoteLinkStatus: person-key-gated lifecycle command; fixed status only |
| `POST` | `/api/remote-link/test` | main | no | not_applicable | `none` | — | RemoteLinkTestResponse: live relay/backend connectivity result with fixed error enum |
| `POST` | `/api/remote-link/notice/take` | main | no | not_applicable | `none` | — | RemoteLinkNotice: one-shot stopped/expired category only |
| `POST` | `/api/spaces/{name}/wiki/rules/proposals/{id}/accept` | main | no | not_applicable | `none` | — | receipt of a reviewed repository file change |
| `POST` | `/api/spaces/{name}/wiki/rules/proposals/{id}/dismiss` | main | no | not_applicable | `none` | — | receipt of a reviewed repository file change |
| `POST` | `/api/spaces/{name}/wiki/rules/proposals` | main | no | not_applicable | `none` | — | proposal diffs from repository files bound to the selected Space |
| `POST` | `/api/spaces/{name}/wiki/rules/team` | main | no | not_applicable | `none` | — | one team layer ID selected for the bound repository |
| `POST` | `/api/spaces/{name}/wiki/shared-rules/proposals/{id}/decision` | main | no | not_applicable | `none` | — | receipt for the hosted Rules version decision |
| `POST` | `/api/spaces/{name}/wiki/shared-rules/proposals` | main | yes | automatic | `none` | rulesync_team::local_space_proposals | pending authored versions of the shared Rules page |
| `POST` | `/api/spaces/{name}/wiki/shared-rules/propose` | main | no | not_applicable | `none` | — | proposal identifier from authoring hosted Rules |
| `POST` | `/api/spaces/{name}/wiki/github` | main | no | not_applicable | `none` | — | setup receipt only: which GitHub settings the repository has (booleans), the workflow state and the last run's links; a token is never returned |
| `POST` | `/api/spaces/{name}/wiki/publish` | main | no | not_applicable | `none` | — | receipt only: status, page counts, branch and links; page files go to the bound repository, not the response |
| `DELETE` | `/api/spaces/{name}/wiki/repo` | main | no | not_applicable | `none` | — | receipt only: removed flag, no prose |
| `GET` | `/api/spaces/{name}/wiki/github` | main | no | not_applicable | `none` | — | setup status only: which GitHub settings the repository has (booleans), the workflow state and the last run's links, no prose |
| `GET` | `/api/spaces/{name}/wiki/repo` | main | no | not_applicable | `none` | — | binding only: repository path, folder, daily setting, last publish receipt and doc fixes (text of the user's own repository files, not page text) |
| `GET` | `/api/spaces/{name}/wiki/suggest` | main | no | not_applicable | `none` | — | candidates only: repository paths, page counts and remote URLs, no prose |
| `PUT` | `/api/spaces/{name}/wiki/repo` | main | no | not_applicable | `none` | — | binding only: repository path, folder, daily setting, last publish receipt and doc fixes (text of the user's own repository files, not page text) |
| `POST` | `/api/spaces/{name}/wiki/run` | main | no | not_applicable | `none` | — | receipt only: started flag, no prose |
| `GET` | `/api/status` | main | no | not_applicable | `none` | — | no prose fields |
| `GET` | `/api/status` | repair | no | not_applicable | `none` | — | no prose fields |
| `POST` | `/api/steep` | main | no | not_applicable | `none` | — | no prose fields |
| `GET` | `/api/telemetry` | main | no | not_applicable | `none` | — | anonymous local consent/status counters only |
| `PUT` | `/api/telemetry` | main | no | not_applicable | `none` | — | anonymous local consent/status counters only |
| `GET` | `/api/themes` | main | no | not_applicable | `none` | — | local appearance settings from the themes folder; no memory or page content |
| `POST` | `/api/themes` | main | no | not_applicable | `none` | — | local appearance settings from the themes folder; no memory or page content |
| `GET` | `/api/themes/active` | main | no | not_applicable | `none` | — | local appearance settings from the themes folder; no memory or page content |
| `PUT` | `/api/themes/active` | main | no | not_applicable | `none` | — | local appearance settings from the themes folder; no memory or page content |
| `POST` | `/api/themes/check` | main | no | not_applicable | `none` | — | local appearance settings from the themes folder; no memory or page content |
| `GET` | `/api/themes/{id}` | main | no | not_applicable | `none` | — | local appearance settings from the themes folder; no memory or page content |
| `PUT` | `/api/themes/{id}` | main | no | not_applicable | `none` | — | local appearance settings from the themes folder; no memory or page content |
| `GET` | `/api/suggest-tags` | main | no | not_applicable | `none` | — | no prose fields |
| `GET` | `/api/tags` | main | no | not_applicable | `none` | — | no prose fields |
| `DELETE` | `/api/tags/{name}` | main | no | not_applicable | `none` | — | no prose fields |
| `GET` | `/ws/updates` | main | no | not_applicable | `none` | — | DEMOTED — proof in the inventory doc |
| `GET` | `/api/zotero/collections` | main | no | not_applicable | `none` | — | local Zotero collection names and counts; no page prose |
| `POST` | `/api/zotero/sources` | main | no | not_applicable | `none` | — | registers one Zotero collection; returns source metadata |
| `GET` | `/api/zotero/documents` | main | no | not_applicable | `none` | — | Zotero bibliographic metadata and attachment links; no Wenlan page prose |
| `GET` | `/api/zotero/pdf` | main | no | not_applicable | `none` | — | cached original Zotero PDF bytes; not page prose |
| `GET` | `/api/research/disputes/{id}` | main | no | not_applicable | `none` | — | Dispute contains original Source quotes and human decisions, no Page prose |
| `GET` | `/api/research/source-lifecycle` | main | no | not_applicable | `none` | — | scoped retained-source status/history and affected page identities; no page prose |
| `GET` | `/api/research/source-lifecycle/reference` | main | no | not_applicable | `none` | — | scoped retained-document locator resolution metadata; no page prose |
| `GET` | `/api/zotero/pdf-page` | main | no | not_applicable | `none` | — | bounded original PDF page extraction; not page prose |
| `GET` | `/api/zotero/sources/{id}/disconnect-preview` | main | no | not_applicable | `none` | — | exact retained Zotero registration identity, canonical source IDs and affected Page IDs; no page prose |
| `POST` | `/api/research/disputes` | main | no | not_applicable | `none` | — | Dispute proposal identity only, no Page prose |
| `POST` | `/api/research/disputes/{id}/decision` | main | no | not_applicable | `none` | — | Dispute contains original Source quotes and human decisions, no Page prose |
| `POST` | `/api/research/source-lifecycle` | main | no | not_applicable | `none` | — | explicit retained-source status change and affected identities; no page prose |

## MCP — all 64 `#[tool(` declarations

From `crates/wenlan-mcp/src/tools.rs` **in this tree**. An earlier draft listed
`search_pages`, `get_page`, `get_page_links`, `list_pages_recent`, and
`list_nurture`; none exist here. Those came from a *running* MCP server's
advertised list — a different build. A manifest is a contract about source, and
an installed binary is not evidence about the code being changed.

MCP responses are assembled per tool rather than returned as one typed struct,
so the response scan does not apply: every tool is page-bearing by default and
must be demoted individually with a recorded reason. **Every MCP tool is
`marker_shape = none`.**

| Tool | Page-bearing | Class | Marker-shape | Adapter |
|---|---|---|---|---|
| `propose_research_dispute` | no | not_applicable | `none` | dispute proposal receipt over file/webpage evidence |
| `propose_source_classifications` | no | not_applicable | `none` | classification proposal ID and created flag |
| `read_organize_run` | no | not_applicable | `none` | frozen rules, file/webpage identities and run progress; no Page prose |
| `read_research_dispute` | no | not_applicable | `none` | file/webpage quotes and explicit dispute decisions; no Page prose |
| `update_organize_run` | no | not_applicable | `none` | run progress receipt; no Page prose |
| `create_folder` | no | not_applicable | `none` | — |
| `rename_folder` | no | not_applicable | `none` | — |
| `delete_folder` | no | not_applicable | `none` | — |
| `get_page_links` | yes | automatic | `none` | tool handler |
| `list_entities` | no | not_applicable | `none` | — |
| `list_folders` | yes | automatic | `none` | tool handler |
| `move_page` | yes | automatic | `none` | tool handler |
| `read_entity` | no | not_applicable | `none` | — |
| `about_you` | no | not_applicable | `none` | the person's own USER.md facts; no Page records |
| `accept_refinement` | yes | automatic | `none` | tool handler |
| `accept_revision` | yes | automatic | `none` | tool handler |
| `attach_file` | yes | automatic | `none` | tool handler |
| `keep_original` | yes | automatic | `none` | tool handler |
| `brief` | yes | automatic | `none` | tool handler |
| `capture` | yes | automatic | `none` | tool handler |
| `check_reply` | yes | automatic | `none` | tool handler |
| `confirm_memory` | yes | automatic | `none` | tool handler |
| `create_entity` | yes | automatic | `none` | tool handler |
| `create_relation` | yes | automatic | `none` | tool handler |
| `delete_page` | yes | automatic | `none` | tool handler |
| `dismiss_revision` | yes | automatic | `none` | tool handler |
| `distill` | yes | automatic | `none` | tool handler |
| `doc_fix` | no | not_applicable | `none` | — |
| `forget` | yes | automatic | `none` | tool handler |
| `get_memory_revisions` | yes | automatic | `none` | tool handler |
| `get_page_revisions` | yes | automatic | `none` | tool handler |
| `get_page_sources` | yes | automatic | `none` | tool handler |
| `lint` | yes | automatic | `none` | tool handler |
| `lint_repair_apply` | yes | automatic | `none` | tool handler |
| `lint_repair_prepare` | yes | automatic | `none` | tool handler |
| `lint_repair_verify` | yes | automatic | `none` | tool handler |
| `list_pages` | yes | automatic | `none` | tool handler |
| `list_pending` | yes | automatic | `none` | tool handler |
| `list_pending_imports` | yes | automatic | `none` | tool handler |
| `list_pending_revisions` | yes | automatic | `none` | tool handler |
| `list_refinements` | yes | automatic | `none` | tool handler |
| `list_rejections` | yes | automatic | `none` | tool handler |
| `page_basis` | yes | automatic | `none` | tool handler |
| `page_code_basis` | yes | automatic | `none` | tool handler |
| `page_files` | **yes** | automatic | `none` | tool handler |
| `propose_note_change` | no | not_applicable | `none` | — |
| `read_memory` | yes | automatic | `none` | tool handler |
| `read_page` | yes | automatic | `none` | tool handler |
| `read_page_look` | yes | automatic | `none` | tool handler |
| `recall` | yes | automatic | `none` | tool handler |
| `reject_refinement` | yes | automatic | `none` | tool handler |
| `rename_page` | yes | automatic | `none` | tool handler |
| `restore_page_version` | yes | automatic | `none` | tool handler |
| `save_source` | yes | automatic | `none` | tool handler |
| `set_page_look` | yes | automatic | `none` | tool handler |
| `set_page_space` | yes | automatic | `none` | tool handler |
| `steep` | yes | automatic | `none` | tool handler |
| `theme` | no | not_applicable | `none` | — |
| `thing_map` | no | not_applicable | `none` | — |
| `handoff` | yes | automatic | `none` | tool handler |
| `update_brief` | yes | automatic | `none` | tool handler |
| `write_page` | yes | automatic | `none` | tool handler |
| `read_source` | no | not_applicable | `none` | exact file or webpage text; rejects page sources |
| `read_space_rules` | yes | automatic | `none` | tool handler |
| `read_personal_rules` | no | not_applicable | `none` | local personal master; no Page records |
| `read_skill` | no | not_applicable | `none` | held personal, saved and passed registry skills; no Page records |
| `offer_team_rule_change` | yes | automatic | `none` | POST /api/team/rules/offer uses shared_space::offer_team_rules; an out-of-date offer carries the page's received text now |
| `offer_team_skill_change` | no | not_applicable | `none` | POST /api/team/skills/offer; an out-of-date offer carries the team's received skill files now, not page text |
| `propose_personal_rules` | yes | automatic | `none` | GET /api/rules/personal/merge-pages uses the eligible page reader |
| `save_skill` | no | not_applicable | `none` | proposal receipt and preview of the submitted skill files; no Page prose |
| `withdraw_skill` | no | not_applicable | `none` | names of the AI tool's own waiting skill suggestions taken back; no Page prose |
| `report_space_rule_use` | no | not_applicable | `none` | structured rule id and fixed changed_plan outcome only; no Page prose |
| `list_skills` | no | not_applicable | `none` | held SKILL.md folders: names, scope, source and safety verdict; no Page prose |
| `search_skills` | no | not_applicable | `none` | skills.sh results and safety verdicts; no library text |
| `ask_to_sync_rules` | no | not_applicable | `none` | waiting page-move offer: rule count and tool names; no page text |
| `ask_to_change_team` | no | not_applicable | `none` | the owner's team question and answer, with invite links sent to the clipboard; no Page records |
| `answer_rule_plan` | no | not_applicable | `none` | fixed outcome text for the person's answer; no page text |
| `card_click` | no | not_applicable | `none` | fixed outcome text for a click on the card's link; no page text |
| `card_undo` | no | not_applicable | `none` | fixed outcome text for a press of the card's Undo, plus the item's own name; no page text |
| `show_changes` | no | not_applicable | `none` | counts only; the card repeats what this connection's own writes returned |
| `ai_memory` | no | not_applicable | `none` | status of what the AI tools remember, and fixed outcome text for the person's turn off or take back; no page text |
| `decide_held_memory` | no | not_applicable | `none` | held memories shown to the person in the host's own prompt, and fixed outcome text for their answer; no page text |
| `add_rule` | no | not_applicable | `none` | receipt for the rule the tool just sent: status, rule id, the saved-rules page's title and where it was saved from; no other page text |
| `remove_rule` | no | not_applicable | `none` | receipt: status, the rule id sent and the saved-rules page's title; never the rule's text |

## CLI — all 37 `Commands` variants

From `crates/wenlan-cli/src/main.rs`. `Connect`, `Brief`, and `Handoff` are
tuple variants, easy to miss when scanning for brace-shaped variants. The CLI
renders daemon responses, so it inherits the daemon's classification and adds
the projection-directory reader.

| Subcommand | Page-bearing | Class | Marker-shape | Adapter |
|---|---|---|---|---|
| `wenlan about-you` | no | not_applicable | `none` | the person's own USER.md facts; no Page records |
| `wenlan status` | yes | automatic | `none` | subcommand renderer |
| `wenlan open` | yes | automatic | `none` | opens embedded browser UI |
| `wenlan setup` | yes | automatic | `none` | subcommand renderer |
| `wenlan init` | yes | automatic | `none` | subcommand renderer |
| `wenlan start` | yes | automatic | `none` | subcommand renderer |
| `wenlan stop` | yes | automatic | `none` | subcommand renderer |
| `wenlan tool` | yes | automatic | `none` | subcommand renderer |
| `wenlan background` | yes | automatic | `none` | subcommand renderer |
| `wenlan backup` | no | not_applicable | `none` | subcommand renderer |
| `wenlan restart` | yes | automatic | `none` | subcommand renderer |
| `wenlan doctor` | yes | automatic | `none` | subcommand renderer |
| `wenlan lint` | yes | automatic | `none` | subcommand renderer |
| `wenlan models` | yes | automatic | `none` | subcommand renderer |
| `wenlan keys` | yes | automatic | `none` | subcommand renderer |
| `wenlan steep` | yes | automatic | `none` | subcommand renderer |
| `wenlan connect` | yes | automatic | `none` | subcommand renderer |
| `wenlan recall` | yes | automatic | `none` | subcommand renderer |
| `wenlan brief` | yes | automatic | `none` | subcommand renderer |
| `wenlan handoff` | yes | automatic | `none` | subcommand renderer |
| `wenlan rules` | yes | automatic | `none` | subcommand renderer |
| `wenlan skills` | yes | automatic | `none` | subcommand renderer |
| `wenlan pages` | yes | automatic | **`collection` + `named_page`** | enforce_projection_directory_invariant |
| `wenlan github` | no | not_applicable | `none` | subcommand renderer |
| `wenlan account` | no | not_applicable | `none` | subcommand renderer |
| `wenlan sources` | yes | automatic | `none` | subcommand renderer |
| `wenlan capture` | yes | automatic | `none` | subcommand renderer |
| `wenlan memories` | yes | automatic | `none` | subcommand renderer |
| `wenlan curate` | yes | automatic | `none` | subcommand renderer |
| `wenlan undo` | yes | automatic | `none` | subcommand renderer |
| `wenlan fix` | yes | automatic | `none` | subcommand renderer |
| `wenlan activity` | yes | automatic | `none` | subcommand renderer |
| `wenlan agents` | yes | automatic | `none` | subcommand renderer |
| `wenlan spaces` | yes | automatic | `none` | subcommand renderer |
| `wenlan outbox` | yes | automatic | `none` | subcommand renderer |
| `wenlan entities` | yes | automatic | `none` | subcommand renderer |
| `wenlan export` | yes | automatic | `none` | subcommand renderer |
| `wenlan repo` | yes | automatic | `none` | subcommand renderer |
| `wenlan team` | yes | automatic | `none` | subcommand renderer |
| `wenlan login` | yes | automatic | `none` | subcommand renderer |
| `wenlan sweep` | yes | automatic | `none` | subcommand renderer |
| `wenlan follow` | yes | automatic | `none` | subcommand renderer |
| `wenlan unfollow` | yes | automatic | `none` | subcommand renderer |
| `wenlan follows` | yes | automatic | `none` | subcommand renderer |

## Projection, export, internal

| Surface | Page-bearing | Class | Marker-shape | Adapter |
|---|---|---|---|---|
| legacy Markdown projection directory | yes | n/a | `none` | `projection_directory_invariant` (companion §5) |
| `POST /api/pages/export`, `/api/pages/{id}/export` | yes | automatic | `none` | in the HTTP table; effect-based |

Both rows are effect-based: neither returns page prose, and both write it. The
internal helper readers are enumerated in full below rather than described as
categories.

## Internal readers — enumerated by a committed generator

Four drafts of this section were wrong in four different ways, and the sequence
is worth more than any of the numbers. The fourth is the one to read: it was
produced by a committed generator, which is the fix for the first three, and it
was still wrong — because nothing checked the generator.

| Draft | Claim | Why it was wrong |
|---|---|---|
| 1 | four categories, enumeration deferred to PR-B | the categories named modules that hold no page reader at all |
| 2 | 76 call sites | bodies delimited by the next `fn` match, so neighbours merged; `pages` and prose matched anywhere in the body, so `list_tags_scoped` and `tally` counted |
| 3 | 54 SQL-bearing definitions | correct as far as it went, and **the wrong set** — see below |
| 4 | 186 readers / 28 exposure, from `scripts/m5-reader-sweep.py` | the generator's `#[cfg(test)]` stripper armed its brace scan on `#[cfg(test)] mod foo;` — an attribute over an item that never opens a brace — and blanked forward to the next unrelated `{`, hiding real code from the sweep |
| 5 | this one, 191 / 22, from the same script with a self-check | the number is whatever the script prints, and the script now proves it can see |

**Draft 4's error is the one that matters most**, because it was invisible.
Drafts 1-3 were wrong in ways a careful reader could argue with; draft 4 was
wrong in a way no reader could see, because the generator silently deleted the
code before counting it. What it hid was not incidental: five HTTP route
handlers, `handle_update_page` and `handle_refresh_page` among them — the page
prose write path, exactly what the manifest governs. A generator is only as
trustworthy as its input filter, and that filter had no check. It has one now
(`python3 scripts/m5-reader-sweep.py --self-test`, also run by `--check`), asserting both that a
`#[cfg(test)] mod foo;` does not swallow the code after it and that a real
`#[cfg(test)]` block still gets stripped. The exposure count also fell 28 → 22
because a name-keyed caller scan was reporting each function's own definition
line as an external caller of itself.

**Draft 3's error is the instructive one.** SQL-bearing definitions are where
page prose is *materialized*, not where it is *read*. `get_page_inner` is
private (`db.rs:41739`); the reader the governing spec asks for is the citation
backfill that calls `get_page` and hands `page.content` to the LLM
(`citations.rs:423`). A manifest of sources answers a question nobody asked.
"An executable manifest from actual callers" (`kg-m5-goal-prompt.md:118`) means
the callers.

The generator therefore expands the SQL layer through a **transitive caller
closure**, and reports the depth so the layers stay distinguishable rather than
being flattened into one number:

| Depth | What it is |
|---|---|
| 0 | SQL-bearing definitions — where prose is materialized |
| 1 | wrapper layer — `get_page` over `get_page_inner` |
| 2 | consumers — what the spec asks for |
| 3 | outer consumers — route handlers and orchestration |

The committed contract is an ordered, multiplicity-preserving list, not a set
of source coordinates. A reader is identified as
`short/path.rs::function[#ordinal]`; the ordinal appears only when the same file
contains more than one production function with that name. External callers
use the same locator for the uniquely enclosing brace-matched function. The
contract records depth, visibility, name ambiguity, exposure, sorted callers,
and all sorted stable predecessor locators (`via`). Source lines remain in `--json` and
failure diagnostics, but never enter the generated block, so a comment or blank
line cannot rewrite the inventory. A relevant callsite with no unique enclosing
function fails closed instead of disappearing from caller/exposure accounting.

Counts are deliberately absent here. They lived in this table until the M5
endpoints landed, went stale the same day, and sat wrong beside a generated
block that was right. `--check` prints the live figures — rows per depth, plus
how many are exposure paths (`pub` and called from outside `wenlan-core`).
Name-ambiguous rows are excluded from the exposure set rather than given caller
edges a name scan cannot attribute.

### What this enumeration is not

- **Not LSP-resolved.** Edges come from name matching, which over-matches on
  generic names and under-matches through trait dispatch and re-exports. PR-B
  re-resolves with the language server and re-runs this generator, asserting
  exact row equality (including duplicate multiplicity) and the partition.
- **Not depth-unbounded.** The closure stops at depth 3. A consumer four hops
  from the SQL is not listed. Depth is a stated parameter of the generator
  (`DEPTH_TITLES`), not a claim that nothing lies past it. It was 2 until a
  four-name chain — `handle_review_page` over `review_page_with_presence` over
  `review_in_txn` over the `pages` SELECT — left the endpoint itself off the
  list. Raising it added 75 rows, 29 of them in `wenlan-server`, and 23 of those
  are handlers registered on a route (checked against
  `route_registry/handler_manifest.txt`), so the gap was a class rather than one
  route. Those tallies were measured once, when the cap was raised; re-derive
  them from `--json` rather than trusting them later.
- **Not a safety property.** Internal-only means no *current* caller crosses the
  crate boundary, which one `pub` re-export changes.
- **Not associated-const aware (known gap, 2026-08-05).** The scan
  (`m5-reader-sweep.py` `sweep()`, ~line 465) walks each function's
  brace-matched body only, so a SQL literal defined in an associated const at
  impl level -- outside any function body -- is invisible to the predicate.
  `db.rs::EDGE_GROUNDING_CANDIDATE_SCAN_SQL` is such a const: it now contains
  `JOIN pages` plus title projections, making its consumer
  `db.rs::edge_grounding_candidates` a genuine depth-0 page-bearing reader
  that this inventory is missing. Not fixed here -- the predicate would need
  to also walk associated-const initializers.

Every row is `marker_shape = none`. There is no caller to gesture.

### The differential check that proved nothing

An earlier commit added two independently written `#[cfg(test)]` strippers and
recorded that both returned 76. They shared the same broken body delimitation,
so they confirmed the bug in stereo. **A differential oracle that varies the
wrong dimension is not evidence** — it is a second reading of the same mistake,
carrying the authority of agreement.

<!-- m5-reader-sweep:begin -->

### Depth 0 — SQL-bearing definitions

| Reader | Visibility | Ambiguous | Exposure | External callers | Reaches prose via |
|---|---|---|---|---|---|
| `core/db.rs::adopt_unsourced_fact_on` | `private` | no | no | — | — |
| `core/db.rs::append_page_snapshot_on` | `private` | no | no | — | — |
| `core/db.rs::backfill_page_embeddings` | `pub` | no | **yes** | `server/main/runtime.rs::load_embedding_model_in_background` | — |
| `core/db.rs::commit_entity_enrichment_at_version_with_link_receipt` | `private` | no | no | — | — |
| `core/db.rs::entity_name_candidates` | `pub` | no | **yes** | `server/memory_routes.rs::create_entity_in_scope`, `server/memory_routes.rs::plan_capture_entity` | — |
| `core/db.rs::entity_row_browse_predicate` | `pub(crate)` | no | no | — | — |
| `core/db.rs::entity_shadow_page_owner_on_conn` | `private` | no | no | — | — |
| `core/db.rs::find_active_page_id_by_title` | `pub` | no | no | — | — |
| `core/db.rs::find_matching_page` | `pub` | no | no | — | — |
| `core/db.rs::find_matching_page_with_policy` | `private` | no | no | — | — |
| `core/db.rs::find_stale_archived_pages` | `pub` | no | **yes** | `server/cmd_backfill.rs::run` | — |
| `core/db.rs::find_unique_active_page_id_by_title_scoped` | `pub` | no | no | — | — |
| `core/db.rs::folded_title_owners_by_scope_on_conn` | `private` | no | no | — | — |
| `core/db.rs::get_entity_detail` | `pub` | no | **yes** | `server/entity_graph_routes.rs::handle_create_entity` | — |
| `core/db.rs::get_entity_name_type` | `pub` | no | **yes** | `server/page_map_routes.rs::compute_ref_state` | — |
| `core/db.rs::get_observations_for_entities` | `pub` | no | no | — | — |
| `core/db.rs::get_page_by_entity` | `pub` | no | no | — | — |
| `core/db.rs::get_page_on` | `private` | no | no | — | — |
| `core/db.rs::get_pages_for_memory` | `pub` | no | no | — | — |
| `core/db.rs::get_stale_page_after` | `pub` | no | no | — | — |
| `core/db.rs::insert_page_with_kind_inner` | `private` | no | no | — | — |
| `core/db.rs::legacy_overview_placeholder_candidates` | `private` | no | no | — | — |
| `core/db.rs::list_active_page_titles_scoped` | `pub` | no | no | — | — |
| `core/db.rs::list_entities` | `pub` | yes | no | — | — |
| `core/db.rs::list_pages_by_space` | `pub` | no | **yes** | `server/page_look_routes.rs::handle_get_page_look_data`, `server/skill_grow.rs::accept_space`, `server/skill_grow.rs::pages_for_space`, `server/spaces_routes.rs::handle_delete_space` | — |
| `core/db.rs::list_pages_inner` | `private` | no | no | — | — |
| `core/db.rs::list_pages_stale` | `pub` | no | no | — | — |
| `core/db.rs::list_pending_revisions` | `pub` | yes | no | — | — |
| `core/db.rs::list_pending_revisions_scoped` | `pub` | no | **yes** | `server/activity_routes.rs::add_review_waiting`, `server/memory_revision_routes.rs::handle_list_pending_revisions`, `server/memory_routes.rs::handle_dismiss_revision` | — |
| `core/db.rs::list_recent_changes` | `pub` | no | no | — | — |
| `core/db.rs::list_recent_pages_with_badges` | `pub` | no | no | — | — |
| `core/db.rs::list_recent_retrievals` | `pub` | no | no | — | — |
| `core/db.rs::list_recent_retrievals_scoped` | `pub` | no | **yes** | `server/routes.rs::handle_recent_retrievals` | — |
| `core/db.rs::list_relevant_active_page_titles` | `pub` | no | no | — | — |
| `core/db.rs::list_stale_pages_for` | `pub` | no | **yes** | `server/routes.rs::handle_distill_inner` | — |
| `core/db.rs::literal_orphan_keys` | `private` | no | no | — | — |
| `core/db.rs::load_page_source_index` | `pub` | no | **yes** | `server/routes.rs::handle_distill_inner` | — |
| `core/db.rs::merge_entities_in_scope` | `pub` | no | **yes** | `server/entity_graph_routes.rs::handle_merge_entity` | — |
| `core/db.rs::migrate_89_page_kind_fold` | `private` | no | no | — | — |
| `core/db.rs::oldest_active_page` | `pub` | no | no | — | — |
| `core/db.rs::page_merge_row` | `private` | no | no | — | — |
| `core/db.rs::page_titles_by_id` | `pub` | no | **yes** | `server/page_routes.rs::handle_get_page_links`, `server/refinery_routes.rs::handle_list_refinements` | — |
| `core/db.rs::query_distillation_ann_neighbors` | `private` | no | no | — | — |
| `core/db.rs::query_distillation_seed_slice` | `private` | no | no | — | — |
| `core/db.rs::query_distillation_staging_pool` | `private` | no | no | — | — |
| `core/db.rs::read_entity_page` | `private` | no | no | — | — |
| `core/db.rs::rebind_source_page_in_transaction` | `private` | no | no | — | — |
| `core/db.rs::resolve_activity_opens` | `private` | no | no | — | — |
| `core/db.rs::resolve_entity_by_name` | `pub` | no | no | — | — |
| `core/db.rs::run_migrations_up_to` | `pub(crate)` | no | no | — | — |
| `core/db.rs::search_entities_by_embedding` | `private` | no | no | — | — |
| `core/db.rs::search_entities_by_name` | `pub` | no | no | — | — |
| `core/db.rs::search_memory_with_cue` | `private` | no | no | — | — |
| `core/db.rs::top_memory_entity_hubs` | `pub` | no | no | — | — |
| `core/db/chat_turns.rs::chat_turn_report` | `pub` | no | no | — | — |
| `core/db/citation_provenance.rs::page_on` | `private` | no | no | — | — |
| `core/db/citation_sources.rs::read_page_on` | `private` | no | no | — | — |
| `core/db/citing_pages.rs::pages_citing_memories` | `pub` | no | **yes** | `server/memory_routes.rs::pages_citing_top_memories` | — |
| `core/db/claim_derivation.rs::derive_leased_page_claims` | `pub(super)` | no | no | — | — |
| `core/db/claim_derivation.rs::evaluate_support_on` | `private` | no | no | — | — |
| `core/db/claim_derivation.rs::load_linked_memory_chunks` | `private` | no | no | — | — |
| `core/db/claim_derivation.rs::page_text_is_cut_off` | `private` | no | no | — | — |
| `core/db/entity_alias_sources.rs::detach_entity_alias` | `pub` | no | no | — | — |
| `core/db/entity_alias_sources.rs::record_auto_alias_on` | `pub(super)` | no | no | — | — |
| `core/db/export_reads.rs::export_page_rows` | `pub(crate)` | no | no | — | — |
| `core/db/kg_quality_diagnostics.rs::list_contradiction_observation_counts` | `pub(crate)` | no | no | — | — |
| `core/db/kg_quality_duplicate_candidates.rs::duplicate_name_groups_for_merge_candidates` | `pub(crate)` | no | no | — | — |
| `core/db/kg_quality_duplicate_candidates.rs::entities_for_minhash_merge_candidates` | `pub(crate)` | no | no | — | — |
| `core/db/kg_quality_embedding_refresh.rs::stale_entity_embedding_candidates_for_refresh` | `pub(crate)` | no | no | — | — |
| `core/db/maintenance_duplicate_reads.rs::scan_near_duplicate_slice` | `pub(crate)` | no | no | — | — |
| `core/db/maintenance_retro_scan.rs::scan_automatic_retro_stub_slice` | `pub(crate)` | no | no | — | — |
| `core/db/member_sync.rs::visible_pages` | `private` | no | no | — | — |
| `core/db/night_links.rs::offerable_topics` | `private` | no | no | — | — |
| `core/db/originals.rs::latest_original_titled` | `pub` | no | no | — | — |
| `core/db/originals.rs::originals_replacing` | `pub` | no | no | — | — |
| `core/db/page_basis.rs::linked_changed` | `pub` | no | **yes** | `server/page_routes.rs::page_related_notes` | — |
| `core/db/page_basis.rs::list_basis_context` | `pub` | no | no | — | — |
| `core/db/page_basis.rs::list_basis_pending` | `pub` | no | no | — | — |
| `core/db/page_basis.rs::load_facts` | `private` | no | no | — | — |
| `core/db/page_chunks.rs::refresh_page_chunks_batch` | `pub` | no | **yes** | `server/main/runtime.rs::refresh_page_chunks_in_background` | — |
| `core/db/page_drafts.rs::publish_page_draft_in` | `private` | no | no | — | — |
| `core/db/page_export.rs::state_on` | `private` | no | no | — | — |
| `core/db/page_files.rs::other_card_pages` | `pub` | no | **yes** | `server/page_files_routes.rs::handle_page_files` | — |
| `core/db/page_map_independent.rs::migrate_134_page_map_ideas` | `pub(crate)` | no | no | — | — |
| `core/db/page_rename.rs::commit_page_title_rename` | `pub(crate)` | no | no | — | — |
| `core/db/page_rename.rs::page_for_title_rename_on_connection` | `private` | no | no | — | — |
| `core/db/page_restore.rs::archived_row` | `private` | no | no | — | — |
| `core/db/page_restore.rs::restore_page_in_transaction` | `private` | no | no | — | — |
| `core/db/page_space_move.rs::movable_row` | `private` | no | no | — | — |
| `core/db/page_space_move.rs::set_page_space_in_transaction` | `private` | no | no | — | — |
| `core/db/page_summary_backfill.rs::backfill_page_summaries` | `pub` | no | **yes** | `server/main/startup.rs::prepare_startup_state` | — |
| `core/db/page_summary_backfill.rs::summary_follows_body` | `pub(super)` | no | no | — | — |
| `core/db/presence_review.rs::page_binding` | `private` | no | no | — | — |
| `core/db/rebuild_writes.rs::rebuild_page_links` | `pub` | no | no | — | — |
| `core/db/repair_deterministic.rs::apply_deterministic_repair_cas` | `pub` | no | no | — | — |
| `core/db/repair_page_rename.rs::page_on_connection` | `private` | no | no | — | — |
| `core/db/repair_page_rename.rs::rename_page_title_cas_inner` | `pub(crate)` | no | no | — | — |
| `core/db/scoped_entities.rs::get_entity_detail_scoped` | `pub` | no | **yes** | `server/entity_graph_routes.rs::handle_create_relation_preserving`, `server/entity_graph_routes.rs::handle_get_entity_detail` | — |
| `core/db/scoped_entities.rs::get_observations_for_entities_scoped` | `pub(super)` | no | no | — | — |
| `core/db/scoped_entities.rs::list_entities_scoped` | `pub` | no | **yes** | `server/entity_graph_routes.rs::handle_list_entities` | — |
| `core/db/scoped_entities.rs::page_graph_rows` | `private` | no | no | — | — |
| `core/db/scoped_entities.rs::query_entities_scoped` | `pub` | no | **yes** | `server/entity_graph_routes.rs::handle_query_entities` | — |
| `core/db/scoped_entities.rs::search_entities_by_vector_scoped` | `pub` | no | **yes** | `server/entity_graph_routes.rs::handle_search_entities` | — |
| `core/db/scoped_pages.rs::get_page_history_at_scoped` | `pub` | no | **yes** | `server/page_routes.rs::handle_get_page_revisions` | — |
| `core/db/scoped_pages.rs::get_page_outbound_links_scoped` | `pub` | no | **yes** | `server/page_look_routes.rs::handle_get_page_look_data`, `server/page_map_routes.rs::resolve_outline_links`, `server/page_routes.rs::handle_get_page_links` | — |
| `core/db/scoped_pages.rs::list_recent_page_changes` | `private` | no | no | — | — |
| `core/db/scoped_pages.rs::list_recent_version_changes_scoped` | `pub` | no | **yes** | `server/routes.rs::handle_recent_page_changes` | — |
| `core/db/scoped_pages.rs::list_shared_page_history` | `pub` | no | **yes** | `server/page_routes.rs::handle_update_page` | — |
| `core/db/scoped_pages.rs::pages_containing_text_inner` | `private` | no | no | — | — |
| `core/db/scoped_pages.rs::pages_titled` | `pub` | no | **yes** | `server/page_routes.rs::handle_search_pages` | — |
| `core/db/scoped_pages.rs::shared_folder_pages` | `pub` | no | **yes** | `server/team_library_routes.rs::migrate`, `server/team_routes.rs::hosted_folder_pages` | — |
| `core/db/scoped_pages.rs::shared_page_stay_token` | `pub(crate)` | no | no | — | — |
| `core/db/sentence_history.rs::cited_source_state_on` | `pub(super)` | no | no | — | — |
| `core/db/sentence_history.rs::stamp_page_citations` | `pub(super)` | no | no | — | — |
| `core/db/sessions.rs::get_session_detail` | `pub` | no | **yes** | `server/session_routes.rs::handle_get_session` | — |
| `core/db/source_correction.rs::pages_using_page` | `pub(crate)` | no | no | — | — |
| `core/db/source_lines.rs::note_lines_on` | `pub(super)` | no | no | — | — |
| `core/db/steep.rs::list_source_check_pages` | `pub(crate)` | no | no | — | — |
| `core/db/steep.rs::list_steep_code_pages` | `pub(crate)` | no | no | — | — |
| `core/db/steep.rs::list_steep_pages` | `pub(crate)` | no | no | — | — |
| `core/db/steep_new.rs::entity_page_titles` | `pub(crate)` | no | no | — | — |
| `core/db/steep_new.rs::notes_about_entity` | `pub(crate)` | no | no | — | — |
| `core/db/steep_new.rs::notes_citing_where` | `private` | no | no | — | — |
| `core/db/steep_new.rs::notes_sharing_entities` | `pub(crate)` | no | no | — | — |
| `core/db/steep_new.rs::notes_titled` | `pub(crate)` | no | no | — | — |
| `core/db/steep_new.rs::recent_notes` | `pub(crate)` | no | no | — | — |
| `core/db/trust_scan.rs::scan_pages` | `private` | yes | no | — | — |
| `core/db/trust_scan.rs::trust_scan_previous_versions` | `pub` | no | no | — | — |
| `core/db/truth_exposure.rs::conflict_identity_snapshot` | `pub` | no | **yes** | `server/page_routes.rs::visible_conflict_identity` | — |
| `core/db/truth_exposure.rs::page_truth_states_on_conn` | `pub(super)` | no | no | — | — |
| `core/db/truth_exposure.rs::require_space_pages` | `pub` | no | **yes** | `server/repo_wiki_routes.rs::handle_publish`, `server/repo_wiki_routes.rs::handle_run_now`, `server/spaces_routes.rs::handle_delete_space`, `server/spaces_routes.rs::handle_move_space`, `server/spaces_routes.rs::handle_update_space` | — |
| `core/db/truth_exposure.rs::stopped_activity_titles` | `pub(crate)` | no | no | — | — |
| `core/db/truth_exposure.rs::stopped_page_count` | `pub` | no | **yes** | `server/activity_tag_routes.rs::handle_list_activities`, `server/memory_routes.rs::handle_search_memory_inner`, `server/memory_routes.rs::pages_citing_top_memories`, `server/page_look_routes.rs::handle_get_page_look_data`, `server/page_look_routes.rs::home_look_data`, `server/page_routes.rs::handle_export_pages`, `server/page_routes.rs::handle_search_pages`, `server/page_routes.rs::hosted_page_candidates`, `server/routes.rs::handle_recent_page_changes`, `server/routes.rs::handle_recent_pages`, `server/untold_routes.rs::handle_untold` | — |
| `core/db/truth_exposure.rs::stopped_pages` | `pub` | no | **yes** | `server/page_look_routes.rs::handle_get_page_look_data`, `server/page_look_routes.rs::home_look_data`, `server/page_map_routes.rs::build_map_response`, `server/sentence_check.rs::handle_waiting`, `server/spaces_routes.rs::handle_shared_list`, `server/truth_guard.rs::keep_open`, `server/truth_guard.rs::require_pages` | — |
| `core/lint/deep.rs::observation_duplicates` | `private` | no | no | — | — |
| `core/lint/deep.rs::page_body_result` | `private` | no | no | — | — |
| `core/lint/deep.rs::page_duplicates` | `private` | no | no | — | — |
| `core/lint/kg/query.rs::entity_integrity` | `private` | no | no | — | — |
| `core/lint/kg/query.rs::observation_integrity` | `private` | no | no | — | — |
| `core/lint/kg/query/aggregate.rs::advisory_metrics` | `pub(super)` | no | no | — | — |
| `core/lint/pages/db_checks.rs::load_rows` | `private` | yes | no | — | — |
| `core/lint/pages/link_checks/orphans.rs::load` | `pub(super)` | yes | no | — | — |
| `core/lint/semantic_candidates.rs::load_entities` | `private` | no | no | — | — |
| `core/lint/semantic_candidates.rs::load_pages` | `private` | yes | no | — | — |
| `core/lint/serving/query.rs::load` | `pub(super)` | yes | no | — | — |
| `core/repair.rs::capture_rename_page_row_on_snapshot` | `private` | no | no | — | — |
| `core/repair.rs::prepare_rename_page_title` | `private` | no | no | — | — |
| `core/repair.rs::projection_page_receipt_sql` | `private` | no | no | — | — |
| `core/repair.rs::validate_rename_page_title_collision_on_connection` | `pub(crate)` | no | no | — | — |
| `core/repair.rs::validate_rename_page_title_collision_on_snapshot` | `private` | no | no | — | — |
| `core/repair_plan/deterministic.rs::renamed_page_title_still_actionable` | `private` | no | no | — | — |
| `core/repair_plan/deterministic.rs::resolve_duplicate_page_titles` | `private` | no | no | — | — |
| `core/repair_plan/deterministic.rs::resolve_orphan_links` | `private` | no | no | — | — |
| `core/repair_plan/deterministic.rs::resolve_source_pages` | `private` | no | no | — | — |

### Depth 1 — wrapper layer

| Reader | Visibility | Ambiguous | Exposure | External callers | Reaches prose via |
|---|---|---|---|---|---|
| `core/chat_check.rs::decision_source` | `private` | no | no | — | `core/db.rs::get_pages_for_memory` |
| `core/chat_import/originals.rs::newest_version_of` | `private` | no | no | — | `core/db/originals.rs::latest_original_titled`, `core/db/originals.rs::originals_replacing` |
| `core/chat_import/originals.rs::page_original` | `pub` | no | **yes** | `server/original_routes.rs::handle_get_page_original` | `core/db/originals.rs::originals_replacing` |
| `core/code_basis.rs::recheck_code_basis_for_reader` | `pub` | no | **yes** | `server/brief_routes.rs::code_basis_pending_for`, `server/code_basis_routes.rs::handle_code_basis_recheck` | `core/db/truth_exposure.rs::stopped_pages` |
| `core/contradiction_fix.rs::waiting_for_reader` | `pub` | no | **yes** | `server/sentence_check.rs::left` | `core/db.rs::list_stale_pages_for`, `core/db/truth_exposure.rs::stopped_pages` |
| `core/db.rs::accept_page_merge` | `pub` | no | no | — | `core/db.rs::page_merge_row` |
| `core/db.rs::add_entity_alias_in_scope` | `pub` | no | **yes** | `server/entity_graph_routes.rs::handle_add_entity_alias` | `core/db.rs::read_entity_page` |
| `core/db.rs::add_observation_dedup` | `pub` | no | no | — | `core/db.rs::adopt_unsourced_fact_on` |
| `core/db.rs::append_page_history_with_minor` | `private` | no | no | — | `core/db.rs::append_page_snapshot_on` |
| `core/db.rs::apply_entity_extraction` | `pub` | no | no | — | `core/db.rs::commit_entity_enrichment_at_version_with_link_receipt` |
| `core/db.rs::apply_entity_extraction_scoped` | `pub` | no | no | — | `core/db.rs::commit_entity_enrichment_at_version_with_link_receipt` |
| `core/db.rs::augment_with_graph_gated` | `private` | no | no | — | `core/db/scoped_entities.rs::get_observations_for_entities_scoped`, `core/db/scoped_entities.rs::search_entities_by_vector_scoped` |
| `core/db.rs::augment_with_graph_seeded_scoped` | `private` | no | no | — | `core/db/scoped_entities.rs::get_observations_for_entities_scoped` |
| `core/db.rs::entity_row_browse_fence` | `pub(crate)` | no | no | — | `core/db.rs::entity_row_browse_predicate` |
| `core/db.rs::entity_shadow_page_owner` | `pub` | no | **yes** | `server/page_routes.rs::reject_entity_page_mutation` | `core/db.rs::entity_shadow_page_owner_on_conn` |
| `core/db.rs::find_best_overlapping_page` | `pub` | no | no | — | `core/db.rs::load_page_source_index` |
| `core/db.rs::find_cross_space_distillation_cluster_slice` | `pub` | no | no | — | `core/db.rs::query_distillation_ann_neighbors`, `core/db.rs::query_distillation_seed_slice` |
| `core/db.rs::find_distillation_clusters_scoped` | `pub` | no | no | — | `core/db.rs::query_distillation_staging_pool` |
| `core/db.rs::find_growable_page_scoped` | `pub(crate)` | no | no | — | `core/db.rs::find_matching_page_with_policy` |
| `core/db.rs::find_matching_page_scoped` | `pub` | no | no | — | `core/db.rs::find_matching_page_with_policy` |
| `core/db.rs::find_page_to_grow_scoped` | `pub(crate)` | no | no | — | `core/db.rs::find_matching_page_with_policy` |
| `core/db.rs::folded_title_owners_by_scope` | `pub(crate)` | no | no | — | `core/db.rs::folded_title_owners_by_scope_on_conn` |
| `core/db.rs::get_page_inner` | `private` | no | no | — | `core/db.rs::get_page_on` |
| `core/db.rs::insert_document_source_page_at_hash` | `pub(crate)` | no | no | — | `core/db.rs::insert_page_with_kind_inner` |
| `core/db.rs::insert_page_with_basis` | `pub(crate)` | no | no | — | `core/db.rs::insert_page_with_kind_inner` |
| `core/db.rs::insert_page_with_kind` | `pub(crate)` | no | no | — | `core/db.rs::insert_page_with_kind_inner` |
| `core/db.rs::list_active_page_titles` | `pub` | no | no | — | `core/db.rs::list_active_page_titles_scoped` |
| `core/db.rs::list_agent_activity_in_scopes_with` | `pub(crate)` | no | no | — | `core/db.rs::resolve_activity_opens` |
| `core/db.rs::list_agent_activity_unscoped` | `private` | no | no | — | `core/db.rs::resolve_activity_opens` |
| `core/db.rs::list_pages` | `pub` | no | **yes** | `server/main/startup.rs::prepare_startup_state`, `server/page_look_routes.rs::home_look_data` | `core/db.rs::list_pages_inner` |
| `core/db.rs::list_pages_browse` | `pub` | no | no | — | `core/db.rs::list_pages_inner` |
| `core/db.rs::list_stale_pages_scoped` | `pub` | no | no | — | `core/db.rs::list_stale_pages_for` |
| `core/db.rs::mark_pages_depending_on_memory_sources_except` | `private` | no | no | — | `core/db/source_lines.rs::note_lines_on` |
| `core/db.rs::merge_entities` | `pub` | no | no | — | `core/db.rs::merge_entities_in_scope` |
| `core/db.rs::merge_entities_preview_in_scope` | `pub` | no | **yes** | `server/entity_graph_routes.rs::handle_merge_entity` | `core/db.rs::read_entity_page` |
| `core/db.rs::minhash_resolve_candidate` | `pub` | no | no | — | `core/db.rs::get_entity_name_type` |
| `core/db.rs::prepare_entity_enrichment` | `private` | no | no | — | `core/db.rs::search_entities_by_embedding` |
| `core/db.rs::rebind_source_id_inner` | `private` | no | no | — | `core/db.rs::rebind_source_page_in_transaction` |
| `core/db.rs::reject_entity_shadow_page_on_conn` | `private` | no | no | — | `core/db.rs::entity_shadow_page_owner_on_conn` |
| `core/db.rs::resolve_or_create_entity` | `pub` | no | no | — | `core/db.rs::search_entities_by_name` |
| `core/db.rs::resolve_orphan_page_links` | `pub` | no | **yes** | `server/routes.rs::handle_distill_inner` | `core/db.rs::folded_title_owners_by_scope_on_conn`, `core/db.rs::literal_orphan_keys` |
| `core/db.rs::retire_empty_overview` | `private` | no | no | — | `core/db.rs::legacy_overview_placeholder_candidates` |
| `core/db.rs::run_migrations` | `pub` | no | no | — | `core/db.rs::run_migrations_up_to` |
| `core/db.rs::search_entities_by_vector` | `pub` | no | no | — | `core/db.rs::search_entities_by_embedding` |
| `core/db.rs::search_memory` | `pub` | no | **yes** | `server/ai_memory_import.rs::candidates`, `server/brief_routes.rs::handle_read_brief`, `server/memory_routes.rs::handle_search_memory_inner`, `server/routes.rs::handle_search_inner` | `core/db.rs::search_memory_with_cue` |
| `core/db.rs::search_memory_expanded` | `pub` | no | no | — | `core/db.rs::search_memory_with_cue` |
| `core/db.rs::search_memory_for` | `pub` | no | **yes** | `server/memory_routes.rs::handle_search_memory_inner` | `core/db.rs::search_memory_with_cue` |
| `core/db.rs::search_memory_temporal` | `pub` | no | no | — | `core/db.rs::search_memory_with_cue` |
| `core/db.rs::search_pages_inner` | `private` | no | no | — | `core/db/truth_exposure.rs::stopped_page_count` |
| `core/db.rs::set_page_citations` | `pub` | no | **yes** | `server/rulesync_routes/personal_rules/tests/applied.rs::ai_page` | `core/db/sentence_history.rs::stamp_page_citations` |
| `core/db.rs::set_page_citations_with_changelog` | `pub` | no | no | — | `core/db/sentence_history.rs::stamp_page_citations` |
| `core/db.rs::set_page_citations_with_changelog_at_version` | `pub` | no | no | — | `core/db/sentence_history.rs::stamp_page_citations` |
| `core/db.rs::try_update_page_content` | `private` | no | no | — | `core/db/page_summary_backfill.rs::summary_follows_body`, `core/db/sentence_history.rs::stamp_page_citations` |
| `core/db/citation_provenance.rs::capture_kind_on` | `private` | no | no | — | `core/db/citation_provenance.rs::page_on` |
| `core/db/citation_provenance.rs::follow_renamed_source_on` | `pub(super)` | yes | no | — | `core/db/citation_provenance.rs::page_on` |
| `core/db/citation_provenance.rs::once_said#2` | `pub(crate)` | yes | no | — | `core/db/citation_provenance.rs::page_on` |
| `core/db/citation_provenance.rs::preserved_on` | `private` | no | no | — | `core/db/citation_provenance.rs::page_on` |
| `core/db/citation_provenance.rs::restore_member_projection_on` | `pub(super)` | no | no | — | `core/db/citation_provenance.rs::page_on` |
| `core/db/citation_provenance.rs::retain_refresh_citations_on` | `pub(super)` | no | no | — | `core/db/citation_provenance.rs::page_on` |
| `core/db/citation_provenance.rs::source_lifecycle` | `pub` | no | **yes** | `server/source_lifecycle_routes.rs::read` | `core/db/citation_provenance.rs::page_on` |
| `core/db/citation_sources.rs::citation_page_source` | `pub(crate)` | no | no | — | `core/db/citation_sources.rs::read_page_on` |
| `core/db/citation_sources.rs::guard_on` | `pub(super)` | no | no | — | `core/db/citation_sources.rs::read_page_on` |
| `core/db/claim_derivation.rs::evaluate_page_support` | `pub` | no | no | — | `core/db/claim_derivation.rs::evaluate_support_on` |
| `core/db/claim_derivation.rs::finalize_page_support` | `pub` | no | no | — | `core/db/claim_derivation.rs::evaluate_support_on` |
| `core/db/claim_derivation.rs::reconcile_supported_pages` | `pub` | no | **yes** | `server/main/runtime.rs::register_optional_runtime_workers` | `core/db/claim_derivation.rs::evaluate_support_on` |
| `core/db/claim_derivation.rs::run_leased_page_linked_truth_promotion` | `pub(super)` | no | no | — | `core/db/claim_derivation.rs::derive_leased_page_claims`, `core/db/claim_derivation.rs::load_linked_memory_chunks`, `core/db/claim_derivation.rs::page_text_is_cut_off` |
| `core/db/entity_alias_sources.rs::add_auto_alias` | `pub(super)` | no | no | — | `core/db/entity_alias_sources.rs::record_auto_alias_on` |
| `core/db/linked_pages.rs::linked_pages_for_hits` | `pub` | no | **yes** | `server/memory_routes.rs::handle_search_memory_inner` | `core/db/scoped_pages.rs::get_page_outbound_links_scoped` |
| `core/db/member_sync.rs::append_history` | `private` | yes | no | — | `core/db.rs::append_page_snapshot_on` |
| `core/db/member_sync.rs::apply_page` | `private` | no | no | — | `core/db/page_summary_backfill.rs::summary_follows_body` |
| `core/db/member_sync.rs::publish_current_review` | `pub(crate)` | no | no | — | `core/db.rs::get_page_on` |
| `core/db/member_sync.rs::read_page` | `private` | yes | no | — | `core/db.rs::get_page_on` |
| `core/db/member_sync.rs::take_lock` | `pub(crate)` | no | no | — | `core/db.rs::get_page_on` |
| `core/db/member_sync.rs::write` | `pub(crate)` | yes | no | — | `core/db.rs::get_page_on` |
| `core/db/member_sync.rs::write_checked` | `private` | no | no | — | `core/db.rs::get_page_on`, `core/db/member_sync.rs::visible_pages` |
| `core/db/night_links.rs::night_topics` | `pub` | no | **yes** | `server/things_intake.rs::connect_old_night_points`, `server/things_intake.rs::dream_with` | `core/db/night_links.rs::offerable_topics` |
| `core/db/page_basis.rs::apply_card_mark` | `private` | no | no | — | `core/db/page_basis.rs::load_facts` |
| `core/db/page_basis.rs::basis_diff_in_scope` | `pub` | no | **yes** | `server/page_basis_routes.rs::handle_basis_diff` | `core/db/page_basis.rs::load_facts` |
| `core/db/page_basis.rs::check_basis_candidates` | `pub` | no | **yes** | `server/page_routes.rs::handle_create_page_inner` | `core/db/page_basis.rs::load_facts` |
| `core/db/page_basis.rs::confirm_page_basis_on_conn` | `pub(super)` | no | no | — | `core/db/page_basis.rs::load_facts` |
| `core/db/page_basis.rs::confirm_snapshot_entry_on_conn` | `private` | no | no | — | `core/db/page_basis.rs::load_facts` |
| `core/db/page_basis.rs::list_basis_pending_in_scope` | `pub` | no | **yes** | `server/activity_routes.rs::add_review_waiting`, `server/page_basis_routes.rs::handle_basis_pending` | `core/db/page_basis.rs::list_basis_pending` |
| `core/db/page_basis.rs::mark_page_basis_on_conn` | `pub(super)` | no | no | — | `core/db/page_basis.rs::load_facts` |
| `core/db/page_basis.rs::prepare_staged_basis_marks` | `pub` | no | **yes** | `server/page_routes.rs::handle_refresh_page_inner` | `core/db/page_basis.rs::load_facts` |
| `core/db/page_basis.rs::refresh_rows` | `private` | no | no | — | `core/db/page_basis.rs::load_facts` |
| `core/db/page_drafts.rs::publish_page_draft_scoped` | `pub` | no | **yes** | `server/page_routes.rs::handle_publish_page_draft` | `core/db/page_drafts.rs::publish_page_draft_in` |
| `core/db/page_drafts.rs::publish_shared_page_draft` | `pub(crate)` | no | no | — | `core/db/page_drafts.rs::publish_page_draft_in` |
| `core/db/page_export.rs::authorize_on` | `private` | no | no | — | `core/db/truth_exposure.rs::page_truth_states_on_conn` |
| `core/db/page_export.rs::capture_on` | `pub(super)` | yes | no | — | `core/db/page_export.rs::state_on` |
| `core/db/page_export.rs::capture_page_export` | `pub` | no | **yes** | `server/page_export_routes.rs::capture` | `core/db/page_export.rs::state_on` |
| `core/db/page_export.rs::capture_pending_on` | `pub(super)` | no | no | — | `core/db/page_export.rs::state_on` |
| `core/db/page_export.rs::page_export_bundle` | `pub` | no | **yes** | `server/page_export_routes.rs::bundle` | `core/db/page_export.rs::state_on` |
| `core/db/page_export.rs::page_export_versions` | `pub` | no | **yes** | `server/page_export_routes.rs::versions` | `core/db/page_export.rs::state_on` |
| `core/db/page_export.rs::saved_citations_on` | `pub(super)` | no | no | — | `core/db/page_export.rs::state_on` |
| `core/db/page_rename.rs::rename_page` | `pub` | yes | no | — | `core/db/page_rename.rs::commit_page_title_rename` |
| `core/db/page_restore.rs::commit_page_restore` | `pub(crate)` | no | no | — | `core/db/page_restore.rs::restore_page_in_transaction` |
| `core/db/page_space_move.rs::set_page_space` | `pub` | yes | no | — | `core/db/page_space_move.rs::set_page_space_in_transaction` |
| `core/db/presence_review.rs::review_in_txn` | `private` | no | no | — | `core/db/presence_review.rs::page_binding` |
| `core/db/repair_page_rename.rs::rename_page_projection_matches_post` | `private` | no | no | — | `core/db/repair_page_rename.rs::page_on_connection` |
| `core/db/scoped_entities.rs::get_knowledge_graph_scoped` | `pub` | no | **yes** | `server/entity_graph_routes.rs::handle_get_knowledge_graph` | `core/db/scoped_entities.rs::list_entities_scoped`, `core/db/scoped_entities.rs::page_graph_rows` |
| `core/db/scoped_entities.rs::get_page_graph_scoped` | `pub` | no | **yes** | `server/entity_graph_routes.rs::handle_get_knowledge_graph` | `core/db/scoped_entities.rs::page_graph_rows` |
| `core/db/scoped_pages.rs::list_recent_changes_scoped` | `pub` | no | **yes** | `server/routes.rs::handle_recent_page_changes` | `core/db/scoped_pages.rs::list_recent_page_changes` |
| `core/db/scoped_pages.rs::list_recent_page_activity` | `private` | no | no | — | `core/db.rs::list_recent_pages_with_badges`, `core/db/scoped_pages.rs::list_shared_page_history` |
| `core/db/scoped_pages.rs::list_recent_shared_page_changes` | `pub` | no | **yes** | `server/routes.rs::handle_recent_page_changes` | `core/db/scoped_pages.rs::list_recent_page_changes` |
| `core/db/scoped_pages.rs::member_can_read_page_version` | `pub` | no | **yes** | `server/page_basis_routes.rs::handle_mark_basis`, `server/page_basis_routes.rs::refs_for_visible_pages`, `server/page_basis_routes.rs::require_basis_visible` | `core/db/scoped_pages.rs::list_shared_page_history` |
| `core/db/scoped_pages.rs::pages_containing_text` | `pub` | no | **yes** | `server/page_routes.rs::handle_search_pages` | `core/db/scoped_pages.rs::pages_containing_text_inner` |
| `core/db/scoped_pages.rs::search_pages_for` | `pub` | no | **yes** | `server/memory_routes.rs::handle_search_memory_inner`, `server/page_routes.rs::handle_search_pages`, `server/page_routes.rs::hosted_page_candidates`, `server/routes.rs::handle_search_inner` | `core/db.rs::entity_row_browse_predicate`, `core/db/truth_exposure.rs::stopped_page_count` |
| `core/db/scoped_pages.rs::shared_pages_containing_text` | `pub` | no | **yes** | `server/page_routes.rs::hosted_page_candidates` | `core/db/scoped_pages.rs::pages_containing_text_inner` |
| `core/db/sentence_history.rs::cited_source_state` | `pub` | no | no | — | `core/db/sentence_history.rs::cited_source_state_on` |
| `core/db/sentence_history.rs::set_page_citations_at_page_version` | `pub(crate)` | no | no | — | `core/db/sentence_history.rs::stamp_page_citations` |
| `core/db/sentence_history.rs::stamp_cited_versions` | `pub(super)` | no | no | — | `core/db/sentence_history.rs::cited_source_state_on` |
| `core/db/steep_new.rs::notes_citing_sources_with` | `pub(crate)` | no | no | — | `core/db/steep_new.rs::notes_citing_where` |
| `core/db/steep_new.rs::notes_citing_text_with` | `pub(crate)` | no | no | — | `core/db/steep_new.rs::notes_citing_where` |
| `core/db/things.rs::get_thing_detail` | `pub` | no | **yes** | `server/things_routes.rs::handle_get_thing` | `core/db/sessions.rs::get_session_detail` |
| `core/db/truth_exposure.rs::page_truth_states` | `pub` | no | no | — | `core/db/truth_exposure.rs::page_truth_states_on_conn` |
| `core/db/truth_exposure.rs::page_visibility` | `pub` | no | no | — | `core/db/truth_exposure.rs::stopped_pages` |
| `core/export/knowledge.rs::rewrite_space_files` | `pub` | no | **yes** | `server/team_routes.rs::rename_space` | `core/db.rs::list_pages_by_space` |
| `core/kg_quality.rs::find_merge_candidates` | `pub` | no | no | — | `core/db/kg_quality_duplicate_candidates.rs::duplicate_name_groups_for_merge_candidates` |
| `core/kg_quality.rs::refresh_stale_entity_embeddings` | `pub` | no | no | — | `core/db/kg_quality_embedding_refresh.rs::stale_entity_embedding_candidates_for_refresh` |
| `core/kg_quality.rs::scan_contradictions` | `pub` | no | no | — | `core/db/kg_quality_diagnostics.rs::list_contradiction_observation_counts` |
| `core/kg_quality.rs::surface_minhash_merge_candidates` | `private` | no | no | — | `core/db/kg_quality_duplicate_candidates.rs::entities_for_minhash_merge_candidates` |
| `core/lint/deep.rs::run` | `pub(super)` | yes | no | — | `core/lint/deep.rs::observation_duplicates`, `core/lint/deep.rs::page_body_result`, `core/lint/deep.rs::page_duplicates` |
| `core/lint/kg/query.rs::load` | `pub(super)` | yes | no | — | `core/lint/kg/query.rs::entity_integrity`, `core/lint/kg/query.rs::observation_integrity`, `core/lint/kg/query/aggregate.rs::advisory_metrics` |
| `core/lint/pages/file_preview.rs::preview` | `pub` | yes | no | — | `core/db.rs::list_active_page_titles_scoped` |
| `core/lint/semantic_candidates.rs::load` | `pub(super)` | yes | no | — | `core/lint/semantic_candidates.rs::load_entities` |
| `core/maintenance.rs::run_maintenance_stage_slice` | `pub` | no | **yes** | `server/scheduler.rs::fire_maintenance_stage_safe` | `core/db.rs::get_stale_page_after`, `core/db/maintenance_duplicate_reads.rs::scan_near_duplicate_slice`, `core/db/maintenance_retro_scan.rs::scan_automatic_retro_stub_slice` |
| `core/onboarding.rs::check_first_page` | `pub` | no | **yes** | `server/steep_new_routes.rs::handle_steep_new_commit_inner` | `core/db.rs::oldest_active_page` |
| `core/page_history.rs::build_page_history_inner` | `private` | no | no | — | `core/db/scoped_pages.rs::list_shared_page_history` |
| `core/page_map_improve.rs::source_suggestions` | `private` | no | no | — | `core/db.rs::find_active_page_id_by_title` |
| `core/page_titles.rs::strict_same_title_note_for` | `pub` | no | no | — | `core/db/steep_new.rs::notes_titled`, `core/db/steep_new.rs::recent_notes` |
| `core/post_ingest.rs::run_post_ingest_enrichment` | `pub` | no | no | — | `core/db.rs::get_entity_detail` |
| `core/post_write.rs::rename_page_for` | `pub` | no | **yes** | `server/page_routes.rs::handle_rename_page` | `core/db/page_rename.rs::commit_page_title_rename` |
| `core/post_write.rs::rename_page_title_cas` | `pub(crate)` | no | no | — | `core/db/repair_page_rename.rs::rename_page_title_cas_inner` |
| `core/post_write/page_create.rs::create_page_impl` | `pub(super)` | no | no | — | `core/db/truth_exposure.rs::stopped_pages` |
| `core/reading_copy.rs::pages_for_copy` | `pub` | no | no | — | `core/db.rs::list_pages_by_space` |
| `core/refinery/mod.rs::run_redistill_page_slice` | `pub` | no | no | — | `core/db.rs::get_stale_page_after` |
| `core/repair.rs::apply_repair_with_pages_inner` | `private` | no | no | — | `core/db/repair_deterministic.rs::apply_deterministic_repair_cas` |
| `core/repair.rs::prepare_memory_reclassification_with_pages` | `pub` | no | **yes** | `server/repair_routes.rs::handle_prepare` | `core/repair.rs::prepare_rename_page_title` |
| `core/repair.rs::projection_page_row_from_connection` | `private` | no | no | — | `core/repair.rs::projection_page_receipt_sql` |
| `core/repair.rs::projection_page_row_from_snapshot` | `private` | no | no | — | `core/repair.rs::projection_page_receipt_sql` |
| `core/repair_plan/deterministic.rs::resolve_current` | `pub(crate)` | yes | no | — | `core/repair_plan/deterministic.rs::resolve_duplicate_page_titles`, `core/repair_plan/deterministic.rs::resolve_orphan_links`, `core/repair_plan/deterministic.rs::resolve_source_pages` |
| `core/repair_plan/deterministic.rs::target_still_actionable` | `pub(super)` | no | no | — | `core/repair_plan/deterministic.rs::renamed_page_title_still_actionable`, `core/repair_plan/deterministic.rs::resolve_orphan_links`, `core/repair_plan/deterministic.rs::resolve_source_pages` |
| `core/shared_space/meeting.rs::compare` | `private` | yes | no | — | `core/db.rs::list_pages_by_space` |
| `core/shared_space/mod.rs::export_page` | `private` | no | no | — | `core/db/scoped_pages.rs::shared_page_stay_token` |
| `core/shared_space/mod.rs::export_tombstone` | `private` | yes | no | — | `core/db/scoped_pages.rs::shared_folder_pages` |
| `core/shared_space/mod.rs::pass` | `private` | yes | no | — | `core/db.rs::list_pages_by_space`, `core/db/scoped_pages.rs::shared_folder_pages` |
| `core/shared_space/mod.rs::rename_holder` | `private` | no | no | — | `core/db.rs::list_pages_by_space` |
| `core/shared_space/mod.rs::sync_page` | `private` | no | no | — | `core/db/scoped_pages.rs::shared_page_stay_token` |
| `core/shared_space/mod.rs::taken_titles` | `private` | no | no | — | `core/db.rs::list_pages_by_space` |
| `core/shared_space/review.rs::accepted` | `private` | no | no | — | `core/db/scoped_pages.rs::list_shared_page_history` |
| `core/shared_space/review.rs::current_card_stay` | `private` | no | no | — | `core/db/scoped_pages.rs::shared_page_stay_token` |
| `core/shared_space/review.rs::review` | `pub(super)` | yes | no | — | `core/db/scoped_pages.rs::shared_page_stay_token` |
| `core/source_correction.rs::correct_at_source` | `pub` | no | **yes** | `server/page_routes/fix/source.rs::correct` | `core/db/source_correction.rs::pages_using_page` |
| `core/steep.rs::basis_work` | `private` | no | no | — | `core/db/page_basis.rs::list_basis_pending` |
| `core/steep.rs::claim_as` | `private` | yes | no | — | `core/db/steep.rs::list_steep_code_pages` |
| `core/steep.rs::claim_bases` | `private` | no | no | — | `core/db/page_basis.rs::list_basis_context` |
| `core/steep.rs::code_goes_first` | `private` | no | no | — | `core/db/steep.rs::list_steep_code_pages` |
| `core/steep.rs::commit_saying` | `pub` | no | **yes** | `server/steep_routes.rs::handle_steep_commit` | `core/db/page_basis.rs::list_basis_context` |
| `core/steep.rs::current_bases` | `private` | no | no | — | `core/db/page_basis.rs::list_basis_context` |
| `core/steep.rs::cut_from_sources` | `private` | no | no | — | `core/db/page_basis.rs::list_basis_context` |
| `core/steep.rs::sentences_left_out` | `private` | no | no | — | `core/db/page_basis.rs::list_basis_context` |
| `core/steep.rs::steep_work` | `private` | no | no | — | `core/db/steep.rs::list_source_check_pages`, `core/db/steep.rs::list_steep_code_pages`, `core/db/steep.rs::list_steep_pages` |
| `core/steep.rs::waiting_page_ids` | `pub` | no | **yes** | `server/steep_routes.rs::handle_steep_worklist` | `core/db/steep.rs::list_source_check_pages`, `core/db/steep.rs::list_steep_code_pages`, `core/db/steep.rs::list_steep_pages` |
| `core/steep_automatic.rs::rewrite_one_code_page` | `pub` | no | no | — | `core/db/steep.rs::list_steep_code_pages` |
| `core/steep_new.rs::attach_sources` | `private` | no | no | — | `core/db/truth_exposure.rs::stopped_pages` |
| `core/steep_new.rs::claim_items` | `private` | no | no | — | `core/db/truth_exposure.rs::stopped_pages` |
| `core/steep_new.rs::existing_page` | `private` | no | no | — | `core/db/steep_new.rs::entity_page_titles`, `core/db/steep_new.rs::notes_about_entity`, `core/db/steep_new.rs::notes_titled`, `core/db/steep_new.rs::recent_notes` |
| `core/steep_new.rs::link_targets` | `private` | no | no | — | `core/db/steep_new.rs::notes_sharing_entities`, `core/db/steep_new.rs::recent_notes`, `core/db/truth_exposure.rs::stopped_page_count`, `core/db/truth_exposure.rs::stopped_pages` |
| `core/steep_new.rs::links_new_for` | `pub` | no | **yes** | `server/steep_new_routes.rs::handle_steep_new_links` | `core/db/truth_exposure.rs::stopped_pages` |
| `core/steep_new.rs::list_new_for` | `pub` | no | **yes** | `server/steep_new_routes.rs::handle_steep_new_list` | `core/db/steep_new.rs::recent_notes`, `core/db/truth_exposure.rs::stopped_page_count`, `core/db/truth_exposure.rs::stopped_pages` |
| `core/steep_new.rs::organize_new_for` | `pub` | no | **yes** | `server/steep_new_routes.rs::handle_steep_new_organize` | `core/db/truth_exposure.rs::stopped_pages` |
| `core/steep_new.rs::page_to_join` | `private` | no | no | — | `core/db/steep_new.rs::notes_titled`, `core/db/steep_new.rs::recent_notes` |
| `core/steep_new.rs::read_by_runs` | `private` | no | no | — | `core/db/steep_new.rs::recent_notes` |
| `core/steep_new.rs::save_once` | `private` | yes | no | — | `core/db/truth_exposure.rs::stopped_activity_titles`, `core/db/truth_exposure.rs::stopped_pages` |
| `core/steep_new.rs::strict_entity_titled` | `private` | no | no | — | `core/db/steep_new.rs::entity_page_titles` |
| `core/steep_new.rs::write_claimed` | `private` | no | no | — | `core/db/steep_new.rs::entity_page_titles` |
| `core/steep_new_automatic.rs::recent_titles` | `private` | no | no | — | `core/db/steep_new.rs::recent_notes` |
| `core/store/export/pages.rs::export_pages` | `pub` | no | no | — | `core/db/export_reads.rs::export_page_rows` |
| `core/store/restore.rs::restore_missing_database` | `pub` | yes | no | — | `core/db.rs::backfill_page_embeddings`, `core/db/rebuild_writes.rs::rebuild_page_links` |
| `core/synthesis/distill.rs::build_existing_titles_hint` | `pub(crate)` | no | no | — | `core/db.rs::list_active_page_titles_scoped`, `core/db.rs::list_relevant_active_page_titles` |
| `core/synthesis/distill.rs::build_refresh_titles_hint` | `private` | no | no | — | `core/db.rs::list_active_page_titles_scoped`, `core/db.rs::list_relevant_active_page_titles` |
| `core/synthesis/distill.rs::refresh_page_with_prompt` | `private` | no | no | — | `core/db/page_basis.rs::list_basis_context` |
| `core/synthesis/distill.rs::resolve_distill_target` | `pub` | no | **yes** | `server/routes.rs::handle_distill_inner` | `core/db.rs::resolve_entity_by_name` |
| `core/synthesis/wikilinks.rs::resolve_against_pages` | `pub` | no | no | — | `core/db.rs::find_unique_active_page_id_by_title_scoped` |
| `core/team_library.rs::for_tool` | `pub` | yes | no | — | `core/db/truth_exposure.rs::stopped_pages` |
| `core/trust_scan.rs::run_trust_scan` | `pub` | no | no | — | `core/db/trust_scan.rs::trust_scan_previous_versions` |
| `core/truth_adapter.rs::redact_page_activity_detail` | `pub` | no | **yes** | `server/activity_tag_routes.rs::handle_list_activities` | `core/db/truth_exposure.rs::stopped_activity_titles` |
| `server/activity_routes.rs::add_review_waiting` | `private` | no | no | `server/activity_routes.rs::handle_activity` | `core/db.rs::list_pending_revisions_scoped` |
| `server/activity_tag_routes.rs::handle_list_activities` | `pub` | no | no | — | `core/db/truth_exposure.rs::stopped_page_count` |
| `server/cmd_backfill.rs::run` | `pub` | yes | no | — | `core/db.rs::find_stale_archived_pages` |
| `server/entity_graph_routes.rs::handle_create_entity` | `pub` | no | no | — | `core/db.rs::get_entity_detail` |
| `server/entity_graph_routes.rs::handle_create_relation_preserving` | `pub` | no | no | — | `core/db/scoped_entities.rs::get_entity_detail_scoped` |
| `server/entity_graph_routes.rs::handle_get_entity_detail` | `pub` | no | no | — | `core/db/scoped_entities.rs::get_entity_detail_scoped` |
| `server/entity_graph_routes.rs::handle_list_entities` | `pub` | no | no | — | `core/db/scoped_entities.rs::list_entities_scoped` |
| `server/entity_graph_routes.rs::handle_merge_entity` | `pub` | no | no | — | `core/db.rs::merge_entities_in_scope` |
| `server/entity_graph_routes.rs::handle_query_entities` | `pub` | no | no | — | `core/db/scoped_entities.rs::query_entities_scoped` |
| `server/entity_graph_routes.rs::handle_search_entities` | `pub` | no | no | — | `core/db/scoped_entities.rs::search_entities_by_vector_scoped` |
| `server/main/runtime.rs::load_embedding_model_in_background` | `private` | no | no | `server/main/runtime.rs::register_optional_runtime_workers` | `core/db.rs::backfill_page_embeddings` |
| `server/main/runtime.rs::refresh_page_chunks_in_background` | `private` | no | no | `server/main/runtime.rs::register_optional_runtime_workers` | `core/db/page_chunks.rs::refresh_page_chunks_batch` |
| `server/main/startup.rs::prepare_startup_state` | `pub(super)` | no | no | `server/main.rs::run_daemon` | `core/db/page_summary_backfill.rs::backfill_page_summaries` |
| `server/memory_revision_routes.rs::handle_list_pending_revisions` | `pub` | no | no | — | `core/db.rs::list_pending_revisions_scoped` |
| `server/memory_routes.rs::create_entity_in_scope` | `pub(crate)` | no | no | `server/entity_graph_routes.rs::handle_create_entity`, `server/memory_routes.rs::link_capture_entity` | `core/db.rs::entity_name_candidates` |
| `server/memory_routes.rs::handle_dismiss_revision` | `pub` | no | no | — | `core/db.rs::list_pending_revisions_scoped` |
| `server/memory_routes.rs::handle_search_memory_inner` | `private` | no | no | `server/memory_routes.rs::handle_search_memory` | `core/db/truth_exposure.rs::stopped_page_count` |
| `server/memory_routes.rs::pages_citing_top_memories` | `private` | no | no | `server/memory_routes.rs::handle_search_memory_inner` | `core/db/citing_pages.rs::pages_citing_memories`, `core/db/truth_exposure.rs::stopped_page_count` |
| `server/memory_routes.rs::plan_capture_entity` | `private` | no | no | `server/memory_routes.rs::handle_store_memory_inner` | `core/db.rs::entity_name_candidates` |
| `server/page_files_routes.rs::handle_page_files` | `pub` | no | no | — | `core/db/page_files.rs::other_card_pages` |
| `server/page_look_routes.rs::handle_get_page_look_data` | `pub` | no | no | — | `core/db.rs::list_pages_by_space`, `core/db/scoped_pages.rs::get_page_outbound_links_scoped`, `core/db/truth_exposure.rs::stopped_page_count`, `core/db/truth_exposure.rs::stopped_pages` |
| `server/page_look_routes.rs::home_look_data` | `private` | yes | no | — | `core/db/truth_exposure.rs::stopped_page_count`, `core/db/truth_exposure.rs::stopped_pages` |
| `server/page_map_routes.rs::build_map_response` | `private` | no | no | `server/page_map_routes.rs::handle_get_page_map`, `server/page_map_routes.rs::handle_improve_page_map`, `server/page_map_routes.rs::handle_put_page_map_layout` | `core/db/truth_exposure.rs::stopped_pages` |
| `server/page_map_routes.rs::compute_ref_state` | `private` | no | no | `server/page_map_routes.rs::wire_node` | `core/db.rs::get_entity_name_type` |
| `server/page_map_routes.rs::resolve_outline_links` | `private` | no | no | `server/page_map_routes.rs::handle_get_page_map` | `core/db/scoped_pages.rs::get_page_outbound_links_scoped` |
| `server/page_routes.rs::handle_export_pages` | `pub` | no | no | — | `core/db/truth_exposure.rs::stopped_page_count` |
| `server/page_routes.rs::handle_get_page_links` | `pub` | no | no | — | `core/db.rs::page_titles_by_id`, `core/db/scoped_pages.rs::get_page_outbound_links_scoped` |
| `server/page_routes.rs::handle_get_page_revisions` | `pub` | no | no | — | `core/db/scoped_pages.rs::get_page_history_at_scoped` |
| `server/page_routes.rs::handle_search_pages` | `pub` | no | no | — | `core/db/scoped_pages.rs::pages_titled`, `core/db/truth_exposure.rs::stopped_page_count` |
| `server/page_routes.rs::handle_update_page` | `pub` | no | no | — | `core/db/scoped_pages.rs::list_shared_page_history` |
| `server/page_routes.rs::hosted_page_candidates` | `private` | no | no | `server/page_routes.rs::handle_search_pages`, `server/page_routes.rs::search_hosted_page_hits` | `core/db/truth_exposure.rs::stopped_page_count` |
| `server/page_routes.rs::page_related_notes` | `private` | no | no | `server/page_routes.rs::handle_get_page` | `core/db/page_basis.rs::linked_changed` |
| `server/page_routes.rs::visible_conflict_identity` | `private` | no | no | `server/page_routes.rs::handle_publish_page_draft` | `core/db/truth_exposure.rs::conflict_identity_snapshot` |
| `server/refinery_routes.rs::handle_list_refinements` | `pub` | no | no | — | `core/db.rs::page_titles_by_id` |
| `server/repo_wiki_routes.rs::handle_publish` | `private` | no | no | — | `core/db/truth_exposure.rs::require_space_pages` |
| `server/repo_wiki_routes.rs::handle_run_now` | `private` | no | no | — | `core/db/truth_exposure.rs::require_space_pages` |
| `server/routes.rs::handle_distill_inner` | `private` | no | no | `server/routes.rs::handle_distill` | `core/db.rs::list_stale_pages_for`, `core/db.rs::load_page_source_index` |
| `server/routes.rs::handle_recent_page_changes` | `pub` | no | no | — | `core/db/scoped_pages.rs::list_recent_version_changes_scoped`, `core/db/truth_exposure.rs::stopped_page_count` |
| `server/routes.rs::handle_recent_pages` | `pub` | no | no | — | `core/db/truth_exposure.rs::stopped_page_count` |
| `server/routes.rs::handle_recent_retrievals` | `pub` | no | no | — | `core/db.rs::list_recent_retrievals_scoped` |
| `server/sentence_check.rs::handle_waiting` | `pub` | yes | no | — | `core/db/truth_exposure.rs::stopped_pages` |
| `server/session_routes.rs::handle_get_session` | `pub` | no | no | — | `core/db/sessions.rs::get_session_detail` |
| `server/skill_grow.rs::accept_space` | `private` | no | no | `server/skill_grow.rs::accept_unseen_space`, `server/skill_grow.rs::handle_accept_space_rules` | `core/db.rs::list_pages_by_space` |
| `server/skill_grow.rs::pages_for_space` | `private` | no | no | `server/skill_grow.rs::refresh_unlocked` | `core/db.rs::list_pages_by_space` |
| `server/spaces_routes.rs::handle_delete_space` | `pub` | no | no | — | `core/db.rs::list_pages_by_space`, `core/db/truth_exposure.rs::require_space_pages` |
| `server/spaces_routes.rs::handle_move_space` | `pub` | no | no | — | `core/db/truth_exposure.rs::require_space_pages` |
| `server/spaces_routes.rs::handle_shared_list` | `pub` | no | no | — | `core/db/truth_exposure.rs::stopped_pages` |
| `server/spaces_routes.rs::handle_update_space` | `pub` | no | no | — | `core/db/truth_exposure.rs::require_space_pages` |
| `server/team_library_routes.rs::migrate` | `pub(super)` | yes | no | — | `core/db/scoped_pages.rs::shared_folder_pages` |
| `server/team_routes.rs::hosted_folder_pages` | `private` | no | no | `server/team_routes.rs::team_file`, `server/team_routes.rs::team_files` | `core/db/scoped_pages.rs::shared_folder_pages` |
| `server/truth_guard.rs::keep_open` | `pub` | no | **yes** | `server/indexed_files_routes.rs::handle_list_indexed_files`, `server/memory_revision_routes.rs::handle_list_pending_revisions`, `server/memory_routes.rs::handle_get_nurture_cards`, `server/memory_routes.rs::handle_list_unconfirmed_memories`, `server/memory_routes.rs::handle_recent_memories`, `server/refinery_routes.rs::handle_list_refinements`, `server/trust_scan_routes.rs::handle_trust_scan` | `core/db/truth_exposure.rs::stopped_pages` |
| `server/truth_guard.rs::require_pages` | `pub` | no | **yes** | `server/knowledge_routes.rs::handle_delete_knowledge_folder`, `server/knowledge_routes.rs::handle_rename_knowledge_folder`, `server/original_routes.rs::handle_keep_original`, `server/page_map_routes.rs::handle_create_map_node`, `server/page_routes.rs::handle_create_page_draft`, `server/page_routes.rs::handle_create_page_inner`, `server/page_routes.rs::handle_refresh_page_inner`, `server/page_routes.rs::handle_rename_page`, `server/page_routes.rs::handle_restore_page`, `server/repo_wiki_routes.rs::check_followed_page`, `server/routes.rs::handle_distill_inner`, `server/source_annotation_routes.rs::handle_update_source_annotation`, `server/spaces_routes.rs::handle_shared_folder`, `server/steep_routes.rs::handle_steep_claim`, `server/steep_routes.rs::handle_steep_commit`, `server/truth_guard.rs::run_with` | `core/db/truth_exposure.rs::stopped_pages` |
| `server/untold_routes.rs::handle_untold` | `pub` | no | no | — | `core/db/truth_exposure.rs::stopped_page_count` |

### Depth 2 — consumers

| Reader | Visibility | Ambiguous | Exposure | External callers | Reaches prose via |
|---|---|---|---|---|---|
| `core/chat_check.rs::check_against_decisions` | `pub` | no | **yes** | `server/check_routes.rs::handle_check` | `core/chat_check.rs::decision_source` |
| `core/chat_check.rs::decision_context` | `pub` | no | **yes** | `server/check_routes.rs::handle_check_context` | `core/chat_check.rs::decision_source` |
| `core/chat_check.rs::fact_context` | `pub` | no | **yes** | `server/check_routes.rs::handle_check_context` | `core/chat_check.rs::decision_source`, `core/db.rs::search_memory` |
| `core/chat_import/originals.rs::keep_session_original` | `pub` | no | **yes** | `server/original_routes.rs::handle_keep_original` | `core/chat_import/originals.rs::newest_version_of` |
| `core/chat_import/originals.rs::original_to_replace` | `pub` | no | **yes** | `server/original_routes.rs::handle_keep_original` | `core/chat_import/originals.rs::newest_version_of` |
| `core/citations.rs::record_annotate_failure` | `private` | no | no | — | `core/db.rs::set_page_citations_with_changelog_at_version` |
| `core/citations.rs::run_citation_backfill_with_page_limit` | `private` | no | no | — | `core/db.rs::set_page_citations_with_changelog_at_version` |
| `core/code_basis.rs::recheck_code_basis_in_scope` | `pub` | no | no | — | `core/code_basis.rs::recheck_code_basis_for_reader` |
| `core/contradiction_fix.rs::closest_pages` | `private` | no | no | — | `core/db/scoped_pages.rs::search_pages_for` |
| `core/contradiction_fix.rs::decisions_close_to` | `private` | no | no | — | `core/db.rs::search_memory` |
| `core/contradiction_fix.rs::put_first_except` | `pub(crate)` | no | no | — | `core/db/scoped_pages.rs::search_pages_for` |
| `core/contradiction_fix.rs::waiting` | `pub` | yes | no | — | `core/contradiction_fix.rs::waiting_for_reader` |
| `core/db.rs::add_observation` | `pub` | yes | no | — | `core/db.rs::add_observation_dedup` |
| `core/db.rs::append_page_history` | `private` | no | no | — | `core/db.rs::append_page_history_with_minor` |
| `core/db.rs::archive_page_on_conn` | `private` | no | no | — | `core/db.rs::reject_entity_shadow_page_on_conn` |
| `core/db.rs::augment_with_graph` | `pub` | no | no | — | `core/db.rs::augment_with_graph_gated` |
| `core/db.rs::augment_with_graph_seeded` | `pub` | no | no | — | `core/db.rs::augment_with_graph_seeded_scoped` |
| `core/db.rs::delete_page_recorded` | `pub` | no | no | — | `core/db.rs::reject_entity_shadow_page_on_conn` |
| `core/db.rs::entity_enrichment_for` | `pub` | no | no | — | `core/db.rs::prepare_entity_enrichment` |
| `core/db.rs::entity_enrichment_for_claim` | `pub` | no | no | — | `core/db.rs::prepare_entity_enrichment` |
| `core/db.rs::find_distillation_clusters` | `pub` | no | no | — | `core/db.rs::find_distillation_clusters_scoped` |
| `core/db.rs::first_active_page` | `pub` | no | no | — | `core/db.rs::list_pages` |
| `core/db.rs::get_page` | `pub` | no | **yes** | `server/knowledge_routes.rs::find_embed`, `server/original_routes.rs::handle_keep_original`, `server/page_files_routes.rs::page_text`, `server/page_routes.rs::archive_folder_page`, `server/page_routes.rs::archive_page_for`, `server/page_routes.rs::folder_page_kept`, `server/page_routes.rs::handle_archive_page`, `server/page_routes.rs::handle_create_page_inner`, `server/page_routes.rs::handle_delete_page`, `server/page_routes.rs::handle_refresh_page`, `server/page_routes.rs::handle_refresh_page_inner`, `server/page_routes.rs::handle_restore_page_version`, `server/page_routes.rs::handle_update_page`, `server/page_routes.rs::space_locked_write_error`, `server/page_routes/fix.rs::fix_with`, `server/page_routes/fix.rs::named_page`, `server/rulesync_routes/personal_rules/applied.rs::not_their_words`, `server/sentence_routes.rs::require_visible_page`, `server/skill_grow.rs::handle_undo_space_rules`, `server/skill_grow.rs::load_rules_folders`, `server/skill_grow.rs::readable_rules_page`, `server/skill_grow.rs::source_line_is_eligible`, `server/skill_grow.rs::write_maintained_rules_page`, `server/skill_grow/page_rules.rs::pending_space_rules`, `server/skill_grow/page_rules.rs::projected_rules`, `server/skill_grow/page_rules.rs::read_pages`, `server/skill_grow/page_rules.rs::revisions_match`, `server/skill_grow/saved_rules.rs::make_page`, `server/skill_grow/saved_rules.rs::page_of`, `server/skill_grow/saved_rules.rs::save_rule_in`, `server/skill_grow/saved_rules.rs::write_rule_change`, `server/steep_new_routes.rs::handle_steep_new_commit_inner`, `server/steep_routes.rs::handle_steep_claim`, `server/steep_routes.rs::handle_steep_commit`, `server/team_library_routes.rs::build_draft`, `server/team_library_routes.rs::check_originals`, `server/things_read_pages.rs::candidate` | `core/db.rs::get_page_inner` |
| `core/db.rs::get_page_browse` | `pub` | no | no | — | `core/db.rs::get_page_inner` |
| `core/db.rs::graph_stream_touches` | `pub` | no | no | — | `core/db.rs::search_entities_by_vector` |
| `core/db.rs::insert_page` | `pub(crate)` | yes | no | — | `core/db.rs::insert_page_with_kind` |
| `core/db.rs::link_page_sources_with_citation_snapshot` | `pub(crate)` | no | no | — | `core/db/citation_sources.rs::guard_on` |
| `core/db.rs::list_agent_activity` | `pub` | no | no | — | `core/db.rs::list_agent_activity_unscoped` |
| `core/db.rs::list_agent_activity_filtered_scoped` | `pub` | no | **yes** | `server/activity_tag_routes.rs::handle_list_activities` | `core/db.rs::list_agent_activity_unscoped` |
| `core/db.rs::list_agent_activity_in_scopes` | `pub` | no | **yes** | `server/activity_tag_routes.rs::handle_list_activities` | `core/db.rs::list_agent_activity_in_scopes_with` |
| `core/db.rs::list_stale_pages` | `pub` | no | no | — | `core/db.rs::list_stale_pages_scoped` |
| `core/db.rs::mark_pages_depending_on_memory_source` | `private` | no | no | — | `core/db.rs::mark_pages_depending_on_memory_sources_except` |
| `core/db.rs::mark_pages_depending_on_memory_sources` | `private` | no | no | — | `core/db.rs::mark_pages_depending_on_memory_sources_except` |
| `core/db.rs::max_page_overlap` | `pub` | no | no | — | `core/db.rs::find_best_overlapping_page` |
| `core/db.rs::merge_entities_preview` | `pub` | no | no | — | `core/db.rs::merge_entities_preview_in_scope` |
| `core/db.rs::new_with_embedding_recovery` | `pub` | no | **yes** | `server/main/startup.rs::prepare_startup_state` | `core/db.rs::retire_empty_overview`, `core/db.rs::run_migrations` |
| `core/db.rs::new_with_shared_embedder_and_recovery` | `pub(crate)` | no | no | — | `core/db.rs::retire_empty_overview`, `core/db.rs::run_migrations` |
| `core/db.rs::rebind_source_id` | `pub` | no | no | — | `core/db.rs::rebind_source_id_inner` |
| `core/db.rs::rebind_source_id_with_source_page` | `pub` | no | **yes** | `server/source_routes.rs::sync_directory_source`, `server/source_routes/okf_sync.rs::sync_okf_source_in_batches` | `core/db.rs::rebind_source_id_inner` |
| `core/db.rs::refresh_page_wikilinks` | `pub` | no | no | — | `core/synthesis/wikilinks.rs::resolve_against_pages` |
| `core/db.rs::replace_memory_page_dependency_except` | `private` | no | no | — | `core/db.rs::mark_pages_depending_on_memory_sources_except` |
| `core/db.rs::run_entity_enrichment_slice_inner` | `private` | no | no | — | `core/db.rs::apply_entity_extraction`, `core/db.rs::prepare_entity_enrichment` |
| `core/db.rs::search_corrections_by_topic_scoped` | `pub` | no | no | — | `core/db.rs::search_memory` |
| `core/db.rs::search_memory_cross_rerank_cued` | `pub` | no | no | — | `core/db.rs::search_memory_for` |
| `core/db.rs::search_pages` | `pub` | no | no | — | `core/db.rs::search_pages_inner` |
| `core/db.rs::search_pages_browse` | `pub` | no | no | — | `core/db.rs::search_pages_inner` |
| `core/db.rs::search_pages_strict` | `pub(crate)` | no | no | — | `core/db.rs::search_pages_inner` |
| `core/db.rs::try_accept_page_revision` | `pub(crate)` | no | no | — | `core/db.rs::try_update_page_content` |
| `core/db.rs::try_update_page_content_if_stale` | `pub` | no | no | — | `core/db.rs::try_update_page_content` |
| `core/db.rs::try_update_page_content_with_changelog` | `pub` | no | no | — | `core/db.rs::try_update_page_content` |
| `core/db.rs::try_update_page_content_with_changelog_at_source_revision_and_basis` | `pub` | no | no | — | `core/db.rs::try_update_page_content` |
| `core/db.rs::try_update_page_content_with_changelog_at_version_and_basis` | `pub` | no | **yes** | `server/skill_grow.rs::write_maintained_rules_page` | `core/db.rs::try_update_page_content` |
| `core/db.rs::try_update_page_content_with_changelog_at_versions` | `pub` | no | no | — | `core/db.rs::try_update_page_content` |
| `core/db.rs::try_update_page_growth_at_versions` | `pub` | no | no | — | `core/db.rs::try_update_page_content` |
| `core/db.rs::try_user_forced_page_content_at_source_revision` | `pub(crate)` | no | no | — | `core/db.rs::try_update_page_content` |
| `core/db.rs::update_page_content` | `pub` | no | **yes** | `server/rulesync_routes/personal_rules/tests/applied.rs::ai_page`, `server/rulesync_routes/personal_rules/tests/applied.rs::thirty_seven_lines_only_the_persons_own_pass_rest_one_removed_line` | `core/db.rs::try_update_page_content` |
| `core/db.rs::upsert_documents_at_optional_page_fence` | `private` | no | no | — | `core/db/citation_sources.rs::guard_on`, `core/db/page_export.rs::capture_pending_on` |
| `core/db/citation_provenance.rs::apply_on` | `pub(super)` | yes | no | — | `core/db/citation_provenance.rs::preserved_on` |
| `core/db/citation_provenance.rs::capture_detached_on` | `pub(super)` | no | no | — | `core/db/citation_provenance.rs::capture_kind_on` |
| `core/db/citation_provenance.rs::capture_on` | `pub(super)` | yes | no | — | `core/db/citation_provenance.rs::capture_kind_on` |
| `core/db/citation_provenance.rs::restore_citation_provenance` | `pub(crate)` | no | no | — | `core/db/citation_provenance.rs::preserved_on` |
| `core/db/citation_provenance.rs::set_source_lifecycle` | `pub` | no | **yes** | `server/source_lifecycle_routes.rs::write` | `core/db/citation_provenance.rs::capture_kind_on` |
| `core/db/claim_derivation.rs::publish_and_finish_promotion` | `private` | no | no | — | `core/db/claim_derivation.rs::evaluate_page_support`, `core/db/claim_derivation.rs::finalize_page_support` |
| `core/db/claim_derivation.rs::run_page_linked_truth_promotion_turn` | `pub` | no | **yes** | `server/main/runtime.rs::register_optional_runtime_workers` | `core/db/claim_derivation.rs::run_leased_page_linked_truth_promotion` |
| `core/db/entity_alias_sources.rs::add_auto_alias_logged` | `pub(super)` | no | no | — | `core/db/entity_alias_sources.rs::add_auto_alias` |
| `core/db/page_basis.rs::apply_basis_write_on_conn` | `pub(super)` | no | no | — | `core/db/page_basis.rs::apply_card_mark`, `core/db/page_basis.rs::confirm_page_basis_on_conn`, `core/db/page_basis.rs::confirm_snapshot_entry_on_conn`, `core/db/page_basis.rs::mark_page_basis_on_conn` |
| `core/db/page_basis.rs::basis_diff` | `pub` | no | no | — | `core/db/page_basis.rs::basis_diff_in_scope` |
| `core/db/page_basis.rs::confirm_basis_snapshot` | `pub(crate)` | no | no | — | `core/db/page_basis.rs::confirm_snapshot_entry_on_conn` |
| `core/db/page_basis.rs::confirm_corrected_bases` | `pub(crate)` | no | no | — | `core/db/page_basis.rs::confirm_page_basis_on_conn` |
| `core/db/page_basis.rs::confirm_page_basis` | `pub` | no | **yes** | `server/page_basis_routes.rs::handle_confirm_basis` | `core/db/page_basis.rs::confirm_page_basis_on_conn` |
| `core/db/page_basis.rs::mark_page_bases_for` | `pub(crate)` | no | no | — | `core/db/page_basis.rs::mark_page_basis_on_conn` |
| `core/db/page_basis.rs::mark_page_basis_for` | `pub` | no | **yes** | `server/page_basis_routes.rs::handle_mark_basis` | `core/db/page_basis.rs::mark_page_basis_on_conn` |
| `core/db/page_basis.rs::refresh_basis_all` | `pub(super)` | no | no | — | `core/db/page_basis.rs::refresh_rows` |
| `core/db/page_basis.rs::refresh_basis_state` | `pub(super)` | no | no | — | `core/db/page_basis.rs::refresh_rows` |
| `core/db/page_drafts.rs::publish_page_draft_by` | `pub` | no | no | — | `core/db/page_drafts.rs::publish_page_draft_scoped` |
| `core/db/page_export.rs::pending_on` | `private` | yes | no | — | `core/db/citation_sources.rs::guard_on` |
| `core/db/page_restore.rs::restore_page` | `pub` | yes | no | — | `core/db/page_restore.rs::commit_page_restore` |
| `core/db/page_source_links.rs::restored_page_links` | `pub` | no | **yes** | `server/page_routes.rs::handle_refresh_page_inner` | `core/db/page_export.rs::saved_citations_on` |
| `core/db/presence_review.rs::review_page_with_presence` | `pub` | no | **yes** | `server/page_routes.rs::handle_review_page` | `core/db/presence_review.rs::review_in_txn` |
| `core/db/removal.rs::forget_in_transaction_except` | `pub(super)` | no | no | — | `core/db.rs::mark_pages_depending_on_memory_sources_except` |
| `core/db/repair_page_rename.rs::recover_rename_page_title_apply_receipt` | `pub(crate)` | no | no | — | `core/db/repair_page_rename.rs::rename_page_projection_matches_post` |
| `core/db/scoped_pages.rs::list_pages_scoped_inner` | `private` | no | no | — | `core/db.rs::entity_row_browse_fence`, `core/db.rs::list_pages`, `core/db.rs::list_pages_browse` |
| `core/db/scoped_pages.rs::list_recent_pages_with_badges_scoped` | `pub` | no | **yes** | `server/routes.rs::handle_recent_pages` | `core/db/scoped_pages.rs::list_recent_page_activity` |
| `core/db/scoped_pages.rs::list_recent_shared_pages` | `pub` | no | **yes** | `server/routes.rs::handle_recent_pages` | `core/db/scoped_pages.rs::list_recent_page_activity` |
| `core/db/scoped_pages.rs::search_pages_scoped` | `pub` | no | **yes** | `server/ai_memory_import.rs::candidates` | `core/db/scoped_pages.rs::search_pages_for` |
| `core/db/scoped_pages.rs::search_pages_scoped_browse` | `pub` | no | no | — | `core/db/scoped_pages.rs::search_pages_for` |
| `core/db/scoped_pages.rs::search_shared_pages_scoped` | `pub` | no | no | — | `core/db/scoped_pages.rs::search_pages_for` |
| `core/eval/answer_quality.rs::build_structured_context` | `private` | no | no | — | `core/db.rs::search_memory` |
| `core/eval/answer_quality.rs::generate_e2e_answers_for_question` | `private` | no | no | — | `core/db.rs::search_memory` |
| `core/eval/answer_quality.rs::run_e2e_answer_eval` | `pub` | no | no | — | `core/db.rs::search_memory` |
| `core/eval/answer_quality.rs::run_e2e_locomo_eval` | `pub` | no | no | — | `core/db.rs::search_memory` |
| `core/eval/context_path.rs::run_context_path_eval` | `pub` | no | no | — | `core/db.rs::search_memory` |
| `core/eval/context_path.rs::run_context_path_eval_longmemeval` | `pub` | no | no | — | `core/db.rs::search_memory` |
| `core/eval/lifecycle.rs::measure_phase` | `private` | no | no | — | `core/db.rs::search_memory` |
| `core/eval/lifecycle.rs::run_lifecycle_fixture` | `pub` | no | no | — | `core/db.rs::search_memory` |
| `core/eval/lifecycle.rs::run_lifecycle_phases` | `private` | no | no | — | `core/db.rs::search_memory`, `core/post_ingest.rs::run_post_ingest_enrichment` |
| `core/eval/locomo.rs::run_locomo_eval_core` | `private` | no | no | — | `core/db.rs::search_memory` |
| `core/eval/locomo.rs::run_locomo_eval_expanded_intent_collect` | `pub` | no | no | — | `core/db.rs::search_memory_expanded` |
| `core/eval/locomo.rs::run_locomo_eval_from_db` | `pub` | no | no | — | `core/db.rs::search_memory` |
| `core/eval/locomo.rs::run_locomo_eval_from_db_collect_core` | `private` | no | no | — | `core/db.rs::search_memory` |
| `core/eval/locomo.rs::run_locomo_eval_graph_stream_collect` | `pub` | no | no | — | `core/db.rs::search_memory` |
| `core/eval/locomo.rs::run_locomo_eval_with_gate` | `pub` | no | no | — | `core/db.rs::search_memory` |
| `core/eval/longmemeval.rs::run_longmemeval_decompose_ce_probe_from_db` | `pub` | no | no | — | `core/db.rs::search_memory` |
| `core/eval/longmemeval.rs::run_longmemeval_decompose_recall_probe_from_db` | `pub` | no | no | — | `core/db.rs::search_memory` |
| `core/eval/longmemeval.rs::run_longmemeval_eval_core` | `private` | no | no | — | `core/db.rs::search_memory` |
| `core/eval/longmemeval.rs::run_longmemeval_eval_from_db` | `pub` | no | no | — | `core/db.rs::search_memory` |
| `core/eval/longmemeval.rs::run_longmemeval_eval_from_db_collect_core` | `private` | no | no | — | `core/db.rs::search_memory` |
| `core/eval/longmemeval.rs::run_longmemeval_eval_graph_stream_collect` | `pub` | no | no | — | `core/db.rs::search_memory` |
| `core/eval/longmemeval.rs::run_longmemeval_eval_temporal` | `pub` | no | no | — | `core/db.rs::search_memory_temporal` |
| `core/eval/longmemeval.rs::run_longmemeval_eval_temporal_collect` | `pub` | no | no | — | `core/db.rs::search_memory_temporal` |
| `core/eval/longmemeval.rs::run_longmemeval_eval_with_gate` | `pub` | no | no | — | `core/db.rs::search_memory` |
| `core/eval/longmemeval.rs::run_longmemeval_headroom_probe_from_db` | `pub` | no | no | — | `core/db.rs::search_memory` |
| `core/eval/longmemeval.rs::run_longmemeval_headroom_probe_per_question` | `pub` | no | no | — | `core/db.rs::search_memory` |
| `core/eval/pipeline.rs::run_strategy_search` | `private` | no | no | — | `core/db.rs::search_memory` |
| `core/eval/retrieval.rs::run_memory_layer_comparison` | `pub` | no | no | — | `core/db.rs::search_memory` |
| `core/eval/retrieval.rs::run_multi_turn_eval` | `pub` | no | no | — | `core/db.rs::search_memory` |
| `core/eval/retrieval.rs::run_native_memory_augmentation` | `pub` | no | no | — | `core/db.rs::search_memory` |
| `core/eval/retrieval.rs::run_pipeline_token_eval_simulated` | `pub` | no | no | — | `core/db.rs::search_memory` |
| `core/eval/retrieval.rs::run_quality_at_scale_eval` | `pub` | no | no | — | `core/db.rs::search_memory` |
| `core/eval/retrieval.rs::run_quality_cost_eval` | `pub` | no | no | — | `core/db.rs::search_memory` |
| `core/eval/retrieval.rs::run_scaling_eval` | `pub` | no | no | — | `core/db.rs::search_memory` |
| `core/eval/retrieval_drift.rs::capture_rankings` | `pub` | no | no | — | `core/db.rs::search_memory` |
| `core/eval/runner.rs::run_eval` | `pub` | no | no | — | `core/db.rs::search_memory` |
| `core/eval/shared.rs::enrich_db_for_eval_local` | `pub` | no | no | — | `core/post_ingest.rs::run_post_ingest_enrichment` |
| `core/eval/shared.rs::enrich_post_ingest_batched` | `pub(crate)` | no | no | — | `core/post_ingest.rs::run_post_ingest_enrichment` |
| `core/export/knowledge.rs::enforce_projection_directory_invariant#1` | `pub` | yes | no | — | `core/db/truth_exposure.rs::page_visibility` |
| `core/export/knowledge.rs::plan_truth_cutover` | `pub` | no | **yes** | `server/cmd_cutover.rs::run` | `core/db/truth_exposure.rs::page_truth_states` |
| `core/export/knowledge.rs::write_pages_without_a_file` | `pub` | no | **yes** | `server/main/startup.rs::prepare_startup_state` | `core/db.rs::list_pages` |
| `core/importer.rs::resolve_entity_bulk` | `pub(crate)` | no | no | — | `core/db.rs::resolve_or_create_entity` |
| `core/ingest.rs::run_canonical_enrichment` | `pub` | no | no | — | `core/post_ingest.rs::run_post_ingest_enrichment` |
| `core/kg/reweave.rs::reweave_entity_links` | `pub` | no | no | — | `core/db.rs::search_entities_by_vector` |
| `core/kg_quality.rs::entity_self_retrieval` | `pub` | no | no | — | `core/db.rs::search_entities_by_vector` |
| `core/kg_quality.rs::run_rethink` | `pub` | no | no | — | `core/kg_quality.rs::find_merge_candidates`, `core/kg_quality.rs::refresh_stale_entity_embeddings`, `core/kg_quality.rs::scan_contradictions` |
| `core/lint/tests.rs::missing_default_pages_root_with_active_pages_stays_incomplete` | `private` | no | no | — | `core/db.rs::insert_page_with_kind` |
| `core/onboarding.rs::check_after_refinery_pass` | `pub` | no | no | — | `core/onboarding.rs::check_first_page` |
| `core/page_history.rs::build_member_page_history` | `pub` | no | **yes** | `server/page_routes.rs::handle_get_page_revisions` | `core/page_history.rs::build_page_history_inner` |
| `core/page_history.rs::build_page_history` | `pub` | no | **yes** | `server/page_routes.rs::handle_get_page_revisions`, `server/untold_routes.rs::handle_untold` | `core/page_history.rs::build_page_history_inner` |
| `core/page_map_improve.rs::improve_page_map` | `pub` | no | **yes** | `server/page_map_routes.rs::handle_improve_page_map` | `core/page_map_improve.rs::source_suggestions` |
| `core/page_map_improve.rs::run_proactive_page_maps` | `pub` | no | no | — | `core/db.rs::list_pages` |
| `core/page_titles.rs::strict_same_title_note` | `pub` | no | no | — | `core/page_titles.rs::strict_same_title_note_for` |
| `core/post_ingest.rs::auto_link_entity` | `pub(crate)` | no | no | — | `core/db.rs::search_entities_by_vector` |
| `core/post_ingest.rs::grow_page` | `pub(crate)` | no | no | — | `core/db.rs::find_page_to_grow_scoped` |
| `core/post_ingest.rs::run_page_growth_slice` | `pub` | no | **yes** | `server/scheduler/ambient.rs::run_ambient_job` | `core/db.rs::find_growable_page_scoped` |
| `core/post_write.rs::rename_page` | `pub` | yes | no | — | `core/post_write.rs::rename_page_for` |
| `core/post_write.rs::restore_page_for` | `pub` | no | **yes** | `server/page_routes.rs::handle_restore_page` | `core/db/page_restore.rs::commit_page_restore` |
| `core/post_write/entity_graph.rs::add_observation_from` | `pub(crate)` | no | no | — | `core/db.rs::add_observation_dedup` |
| `core/post_write/entity_graph.rs::create_entity` | `pub` | yes | no | — | `core/db.rs::resolve_or_create_entity` |
| `core/post_write/page_create.rs::write_document_source_page_impl` | `pub(super)` | no | no | — | `core/db.rs::insert_document_source_page_at_hash` |
| `core/post_write/page_dispatch.rs::page_write_checked` | `private` | no | no | — | `core/post_write/page_create.rs::create_page_impl` |
| `core/post_write/page_update.rs::update_page_db_impl` | `private` | no | no | — | `core/db/page_basis.rs::prepare_staged_basis_marks` |
| `core/refinery/mod.rs::enqueue_changed_pages` | `pub(crate)` | no | no | — | `core/db.rs::list_pages` |
| `core/refinery/mod.rs::run_periodic_steep_phase_with_api` | `pub` | no | **yes** | `server/scheduler.rs::fire_steep_phase` | `core/db.rs::resolve_orphan_page_links`, `core/refinery/mod.rs::run_redistill_page_slice` |
| `core/refinery/mod.rs::run_periodic_steep_with_api_scope` | `private` | no | no | — | `core/db.rs::resolve_orphan_page_links` |
| `core/repair.rs::apply_rename_page_title` | `private` | no | no | — | `core/post_write.rs::rename_page_title_cas` |
| `core/repair.rs::apply_repair_with_pages` | `pub` | no | **yes** | `server/repair_routes.rs::handle_apply` | `core/repair.rs::apply_repair_with_pages_inner` |
| `core/repair.rs::capture_page_projection_rollback` | `pub(crate)` | no | no | — | `core/repair.rs::projection_page_row_from_snapshot` |
| `core/repair.rs::projection_page_row_on_connection` | `pub(crate)` | no | no | — | `core/repair.rs::projection_page_row_from_connection` |
| `core/repair/current.rs::prepare_current_repair_with_pages` | `pub` | no | **yes** | `server/lint_routes.rs::prepare_current_repair`, `server/repair_prepare_operation_routes.rs::handle_prepare_operation` | `core/repair.rs::prepare_memory_reclassification_with_pages` |
| `core/repair_plan.rs::deterministic_target_still_actionable` | `pub(crate)` | no | no | — | `core/repair_plan/deterministic.rs::target_still_actionable` |
| `core/sentences.rs::recheck_sentence` | `pub` | no | **yes** | `server/sentence_routes.rs::handle_recheck_sentence` | `core/db/sentence_history.rs::set_page_citations_at_page_version` |
| `core/sentences.rs::source_states` | `private` | no | no | — | `core/db/citation_sources.rs::citation_page_source` |
| `core/shared_space/library.rs::write_copy` | `private` | no | no | — | `core/reading_copy.rs::pages_for_copy` |
| `core/shared_space/member_import.rs::apply_hosted_create` | `pub(super)` | no | no | — | `core/shared_space/mod.rs::export_page` |
| `core/shared_space/mod.rs::apply_create_untitled_body` | `private` | no | no | — | `core/db/page_drafts.rs::publish_shared_page_draft` |
| `core/shared_space/mod.rs::apply_sources` | `private` | no | no | — | `core/db.rs::set_page_citations` |
| `core/shared_space/mod.rs::free_title` | `private` | no | no | — | `core/shared_space/mod.rs::rename_holder`, `core/shared_space/mod.rs::taken_titles` |
| `core/shared_space/mod.rs::keep_as_second_page` | `private` | no | no | — | `core/shared_space/mod.rs::taken_titles` |
| `core/shared_space/mod.rs::take_merged_lock` | `private` | no | no | — | `core/db/member_sync.rs::take_lock` |
| `core/shared_space/mod.rs::write_merged` | `private` | no | no | — | `core/db.rs::set_page_citations` |
| `core/shared_space/review.rs::decide` | `private` | yes | no | — | `core/db/member_sync.rs::publish_current_review` |
| `core/shared_space/review.rs::propose` | `private` | yes | no | — | `core/db/member_sync.rs::publish_current_review` |
| `core/source_check.rs::check_sentence_sources` | `pub(crate)` | no | no | — | `core/db/sentence_history.rs::set_page_citations_at_page_version` |
| `core/source_check.rs::land` | `pub(crate)` | yes | no | — | `core/db/sentence_history.rs::set_page_citations_at_page_version` |
| `core/source_check.rs::readable_sources` | `private` | no | no | — | `core/db/citation_sources.rs::citation_page_source` |
| `core/steep.rs::commit` | `pub` | yes | no | — | `core/steep.rs::commit_saying` |
| `core/steep.rs::list_work` | `pub` | no | **yes** | `server/steep_routes.rs::handle_steep_worklist` | `core/steep.rs::steep_work` |
| `core/steep.rs::said_no_more` | `pub(crate)` | no | no | — | `core/steep.rs::cut_from_sources` |
| `core/steep.rs::says_what_was_cut` | `pub(crate)` | no | no | — | `core/steep.rs::cut_from_sources` |
| `core/steep_new.rs::all_left` | `private` | no | no | — | `core/steep_new.rs::read_by_runs` |
| `core/steep_new.rs::attach_claimed` | `private` | no | no | — | `core/steep_new.rs::attach_sources`, `core/steep_new.rs::existing_page`, `core/steep_new.rs::page_to_join` |
| `core/steep_new.rs::attach_some` | `private` | no | no | — | `core/steep_new.rs::attach_sources` |
| `core/steep_new.rs::claim_new_on_for` | `pub` | no | **yes** | `server/steep_new_routes.rs::handle_steep_new_claim` | `core/steep_new.rs::claim_items` |
| `core/steep_new.rs::claim_unattended` | `pub(crate)` | no | no | — | `core/steep_new.rs::claim_items` |
| `core/steep_new.rs::commit_new_for` | `pub` | no | **yes** | `server/steep_new_routes.rs::handle_steep_new_commit_inner` | `core/steep_new.rs::write_claimed` |
| `core/steep_new.rs::links_new` | `pub` | no | no | — | `core/steep_new.rs::links_new_for` |
| `core/steep_new.rs::list_new` | `pub` | no | no | — | `core/steep_new.rs::list_new_for` |
| `core/steep_new.rs::organize_new` | `pub` | no | no | — | `core/steep_new.rs::organize_new_for` |
| `core/steep_new.rs::read_by_a_run` | `pub` | no | **yes** | `server/steep_new_routes.rs::handle_steep_new_list` | `core/steep_new.rs::read_by_runs` |
| `core/steep_new.rs::refused_to_a_run` | `private` | no | no | — | `core/steep_new.rs::read_by_runs` |
| `core/steep_new.rs::run_is_done` | `pub` | no | no | — | `core/steep_new.rs::read_by_runs` |
| `core/steep_new.rs::unused_link_targets_for` | `pub` | no | **yes** | `server/page_routes.rs::link_targets_from_sources`, `server/steep_routes.rs::handle_steep_commit` | `core/steep_new.rs::link_targets`, `core/synthesis/wikilinks.rs::resolve_against_pages` |
| `core/steep_new.rs::vault_linked_notes` | `private` | no | no | — | `core/db/steep_new.rs::notes_citing_sources_with`, `core/db/steep_new.rs::notes_citing_text_with` |
| `core/steep_new_automatic.rs::write_one_new_page` | `pub` | no | no | — | `core/steep_new_automatic.rs::recent_titles` |
| `core/steep_organize.rs::apply` | `pub` | yes | no | — | `core/db.rs::apply_entity_extraction`, `core/db.rs::apply_entity_extraction_scoped` |
| `core/store/export/run.rs::export_into` | `private` | no | no | — | `core/store/export/pages.rs::export_pages` |
| `core/synthesis/detect.rs::detect_page_candidates` | `pub` | no | no | — | `core/db.rs::find_distillation_clusters_scoped`, `core/db.rs::find_matching_page_scoped` |
| `core/synthesis/distill.rs::build_page_compile_user_prompt` | `pub(crate)` | no | no | — | `core/synthesis/distill.rs::build_existing_titles_hint` |
| `core/synthesis/distill.rs::distill_one_cluster_with_tuning` | `private` | no | no | — | `core/db.rs::find_best_overlapping_page`, `core/db.rs::find_matching_page_scoped` |
| `core/synthesis/distill.rs::distill_pages_scoped_gated` | `pub(crate)` | no | no | — | `core/db.rs::find_distillation_clusters_scoped` |
| `core/synthesis/distill.rs::formation_sweep` | `pub` | no | **yes** | `server/routes.rs::handle_distill_inner` | `core/db.rs::find_distillation_clusters_scoped` |
| `core/synthesis/distill.rs::refresh_page` | `pub` | no | no | — | `core/synthesis/distill.rs::refresh_page_with_prompt` |
| `core/synthesis/distill.rs::synthesize_candidate_body` | `pub(crate)` | no | no | — | `core/synthesis/distill.rs::build_refresh_titles_hint` |
| `core/synthesis/refinement_queue.rs::apply_refinement_with_decision` | `pub` | no | **yes** | `server/refinery_routes.rs::handle_accept_refinement` | `core/db.rs::accept_page_merge`, `core/db.rs::merge_entities` |
| `core/trust_scan.rs::run_and_store` | `pub` | no | **yes** | `server/scheduler.rs::spawn_scheduler` | `core/trust_scan.rs::run_trust_scan` |
| `core/truth_adapter.rs::filter_page_refs` | `pub` | no | **yes** | `server/brief_routes.rs::handle_read_brief`, `server/check_routes.rs::hide_unservable_pages`, `server/entity_graph_routes.rs::handle_get_knowledge_graph`, `server/memory_routes.rs::handle_search_memory_inner`, `server/page_basis_routes.rs::visible_ids_for`, `server/page_routes.rs::handle_export_pages`, `server/page_routes.rs::handle_get_page`, `server/page_routes.rs::handle_get_page_links`, `server/page_routes.rs::handle_get_page_revisions`, `server/page_routes.rs::handle_get_page_sources`, `server/page_routes.rs::handle_list_orphan_links`, `server/page_routes.rs::handle_restore_page`, `server/page_routes.rs::handle_restore_page_version`, `server/page_routes.rs::handle_set_page_space`, `server/page_routes.rs::search_hosted_page_hits`, `server/page_routes/fix.rs::named_page`, `server/repo_wiki_routes.rs::handle_suggest`, `server/routes.rs::handle_distill_inner`, `server/routes.rs::handle_recent_page_changes`, `server/routes.rs::handle_recent_pages`, `server/routes.rs::handle_recent_retrievals`, `server/routes.rs::handle_search_inner`, `server/sentence_check.rs::checked_for_tool`, `server/session_routes.rs::handle_get_session`, `server/things_routes.rs::handle_get_thing`, `server/trust_scan_routes.rs::handle_odd_pages`, `server/untold_routes.rs::handle_untold` | `core/db/truth_exposure.rs::page_visibility` |
| `core/truth_adapter.rs::page_write_permit` | `pub` | no | **yes** | `server/page_routes.rs::handle_export_page`, `server/page_routes.rs::handle_export_pages`, `server/repo_wiki_routes.rs::exportable_pages` | `core/db/truth_exposure.rs::page_visibility` |
| `core/truth_adapter.rs::verdicts` | `private` | no | no | — | `core/db/truth_exposure.rs::page_truth_states`, `core/db/truth_exposure.rs::page_visibility` |
| `server/activity_routes.rs::handle_activity` | `pub` | no | no | — | `server/activity_routes.rs::add_review_waiting` |
| `server/ai_memory_import.rs::candidates` | `private` | yes | no | — | `core/db.rs::search_memory` |
| `server/brief_routes.rs::code_basis_pending_for` | `private` | no | no | `server/brief_routes.rs::handle_read_brief` | `core/code_basis.rs::recheck_code_basis_for_reader` |
| `server/brief_routes.rs::handle_read_brief` | `pub` | no | **yes** | `server/routes.rs::handle_context` | `core/db.rs::search_memory` |
| `server/code_basis_routes.rs::handle_code_basis_recheck` | `pub` | no | no | — | `core/code_basis.rs::recheck_code_basis_for_reader` |
| `server/entity_graph_routes.rs::handle_add_entity_alias` | `pub` | no | no | — | `core/db.rs::add_entity_alias_in_scope` |
| `server/entity_graph_routes.rs::handle_get_knowledge_graph` | `pub` | no | no | — | `core/db/scoped_entities.rs::get_knowledge_graph_scoped`, `core/db/scoped_entities.rs::get_page_graph_scoped` |
| `server/indexed_files_routes.rs::handle_list_indexed_files` | `pub` | no | no | — | `server/truth_guard.rs::keep_open` |
| `server/knowledge_routes.rs::handle_delete_knowledge_folder` | `pub` | no | no | — | `server/truth_guard.rs::require_pages` |
| `server/knowledge_routes.rs::handle_rename_knowledge_folder` | `pub` | no | no | — | `server/truth_guard.rs::require_pages` |
| `server/main.rs::run_daemon` | `private` | no | no | `server/main.rs::daemon_main` | `server/main/startup.rs::prepare_startup_state` |
| `server/main/runtime.rs::register_optional_runtime_workers` | `pub(super)` | no | no | `server/main.rs::run_daemon` | `core/db/claim_derivation.rs::reconcile_supported_pages`, `server/main/runtime.rs::load_embedding_model_in_background`, `server/main/runtime.rs::refresh_page_chunks_in_background` |
| `server/memory_routes.rs::handle_get_nurture_cards` | `pub` | no | no | — | `server/truth_guard.rs::keep_open` |
| `server/memory_routes.rs::handle_list_unconfirmed_memories` | `pub` | no | no | — | `server/truth_guard.rs::keep_open` |
| `server/memory_routes.rs::handle_recent_memories` | `pub` | no | no | — | `server/truth_guard.rs::keep_open` |
| `server/memory_routes.rs::handle_search_memory` | `pub` | no | no | — | `server/memory_routes.rs::handle_search_memory_inner` |
| `server/memory_routes.rs::handle_store_memory_inner` | `private` | no | no | `server/memory_routes.rs::handle_store_memory_with_marker` | `server/memory_routes.rs::plan_capture_entity` |
| `server/memory_routes.rs::link_capture_entity` | `private` | no | no | `server/memory_routes.rs::handle_store_memory_inner` | `server/memory_routes.rs::create_entity_in_scope` |
| `server/original_routes.rs::handle_get_page_original` | `pub` | no | no | — | `core/chat_import/originals.rs::page_original` |
| `server/original_routes.rs::handle_keep_original` | `pub` | no | no | — | `server/truth_guard.rs::require_pages` |
| `server/page_basis_routes.rs::handle_basis_diff` | `pub` | no | no | — | `core/db/page_basis.rs::basis_diff_in_scope` |
| `server/page_basis_routes.rs::handle_basis_pending` | `pub` | no | no | — | `core/db/page_basis.rs::list_basis_pending_in_scope` |
| `server/page_basis_routes.rs::handle_mark_basis` | `pub` | no | no | — | `core/db/scoped_pages.rs::member_can_read_page_version` |
| `server/page_basis_routes.rs::refs_for_visible_pages` | `private` | no | no | `server/page_basis_routes.rs::basis_refs`, `server/page_basis_routes.rs::non_ok_basis_by_citer` | `core/db/scoped_pages.rs::member_can_read_page_version` |
| `server/page_basis_routes.rs::require_basis_visible` | `pub(crate)` | no | no | `server/page_routes.rs::handle_create_page_inner`, `server/page_routes.rs::handle_refresh_page_inner` | `core/db/scoped_pages.rs::member_can_read_page_version` |
| `server/page_export_routes.rs::bundle` | `private` | no | no | — | `core/db/page_export.rs::page_export_bundle` |
| `server/page_export_routes.rs::capture` | `private` | yes | no | — | `core/db/page_export.rs::capture_page_export` |
| `server/page_export_routes.rs::versions` | `private` | no | no | — | `core/db/page_export.rs::page_export_versions` |
| `server/page_map_routes.rs::handle_create_map_node` | `pub` | no | no | — | `server/truth_guard.rs::require_pages` |
| `server/page_map_routes.rs::handle_get_page_map` | `pub` | no | no | — | `server/page_map_routes.rs::build_map_response`, `server/page_map_routes.rs::resolve_outline_links` |
| `server/page_map_routes.rs::handle_improve_page_map` | `pub` | no | no | — | `server/page_map_routes.rs::build_map_response` |
| `server/page_map_routes.rs::handle_put_page_map_layout` | `pub` | no | no | — | `server/page_map_routes.rs::build_map_response` |
| `server/page_map_routes.rs::wire_node` | `private` | no | no | `server/page_map_routes.rs::build_map_response`, `server/page_map_routes.rs::handle_create_map_node`, `server/page_map_routes.rs::handle_delete_map_node`, `server/page_map_routes.rs::handle_patch_map_node` | `server/page_map_routes.rs::compute_ref_state` |
| `server/page_routes.rs::handle_create_page_draft` | `pub` | no | no | — | `server/truth_guard.rs::require_pages` |
| `server/page_routes.rs::handle_create_page_inner` | `private` | no | no | `server/page_routes.rs::handle_create_page` | `core/db/page_basis.rs::check_basis_candidates`, `server/truth_guard.rs::require_pages` |
| `server/page_routes.rs::handle_get_page` | `pub` | no | **yes** | `server/repair_read_routes.rs::handle_get_repair_page` | `server/page_routes.rs::page_related_notes` |
| `server/page_routes.rs::handle_publish_page_draft` | `pub` | no | no | — | `core/db/page_drafts.rs::publish_page_draft_scoped`, `server/page_routes.rs::visible_conflict_identity` |
| `server/page_routes.rs::handle_refresh_page_inner` | `private` | no | no | `server/page_routes.rs::handle_refresh_page`, `server/page_routes.rs::handle_restore_page_version`, `server/page_routes/fix.rs::fix_with` | `core/db/page_basis.rs::prepare_staged_basis_marks`, `server/truth_guard.rs::require_pages` |
| `server/page_routes.rs::handle_rename_page` | `pub` | no | no | — | `core/post_write.rs::rename_page_for`, `server/truth_guard.rs::require_pages` |
| `server/page_routes.rs::handle_restore_page` | `pub` | no | no | — | `server/truth_guard.rs::require_pages` |
| `server/page_routes.rs::reject_entity_page_mutation` | `private` | no | no | `server/page_routes.rs::archive_page_for`, `server/page_routes.rs::folder_page_kept`, `server/page_routes.rs::handle_delete_page`, `server/page_routes.rs::handle_set_page_review_required` | `core/db.rs::entity_shadow_page_owner` |
| `server/page_routes.rs::search_hosted_page_hits` | `pub(crate)` | no | no | `server/brief_routes.rs::handle_read_brief`, `server/memory_routes.rs::handle_search_memory` | `server/page_routes.rs::hosted_page_candidates` |
| `server/page_routes/fix/source.rs::correct` | `pub(super)` | no | no | `server/page_routes/fix/source.rs::handle_fix_page_source` | `core/source_correction.rs::correct_at_source` |
| `server/repair_routes.rs::handle_prepare` | `private` | no | no | — | `core/repair.rs::prepare_memory_reclassification_with_pages` |
| `server/repo_wiki_routes.rs::check_followed_page` | `private` | no | no | `server/repo_wiki_routes.rs::handle_docs` | `server/truth_guard.rs::require_pages` |
| `server/routes.rs::handle_distill` | `pub` | no | no | — | `server/routes.rs::handle_distill_inner` |
| `server/routes.rs::handle_search_inner` | `private` | no | no | `server/routes.rs::handle_search` | `core/db.rs::search_memory`, `core/db/scoped_pages.rs::search_pages_for` |
| `server/rulesync_routes/personal_rules/tests/applied.rs::ai_page` | `private` | no | no | `server/rulesync_routes/personal_rules/tests/applied.rs::thirty_seven_lines_only_the_persons_own_pass_rest_one_removed_line`, `server/rulesync_routes/personal_rules/tests/applied.rs::ux_skill_51_lines_from_pages_moved_earlier_are_judged_once_more` | `core/db.rs::set_page_citations` |
| `server/scheduler.rs::fire_maintenance_stage_safe` | `private` | no | no | `server/scheduler.rs::spawn_scheduler` | `core/maintenance.rs::run_maintenance_stage_slice` |
| `server/sentence_check.rs::left` | `private` | yes | no | — | `core/contradiction_fix.rs::waiting_for_reader` |
| `server/skill_grow.rs::accept_unseen_space` | `private` | no | no | `server/skill_grow.rs::process_space`, `server/skill_grow.rs::settle_waiting_spaces` | `server/skill_grow.rs::accept_space` |
| `server/skill_grow.rs::handle_accept_space_rules` | `pub` | no | no | — | `server/skill_grow.rs::accept_space` |
| `server/skill_grow.rs::refresh_unlocked` | `private` | no | no | `server/skill_grow.rs::refresh_with` | `server/skill_grow.rs::pages_for_space` |
| `server/source_annotation_routes.rs::handle_update_source_annotation` | `pub` | no | no | — | `server/truth_guard.rs::require_pages` |
| `server/source_lifecycle_routes.rs::read` | `private` | yes | no | — | `core/db/citation_provenance.rs::source_lifecycle` |
| `server/spaces_routes.rs::handle_shared_folder` | `pub` | no | no | — | `server/truth_guard.rs::require_pages` |
| `server/steep_new_routes.rs::handle_steep_new_commit_inner` | `private` | no | no | `server/steep_new_routes.rs::handle_steep_new_commit` | `core/onboarding.rs::check_first_page` |
| `server/steep_new_routes.rs::handle_steep_new_links` | `pub` | no | no | — | `core/steep_new.rs::links_new_for` |
| `server/steep_new_routes.rs::handle_steep_new_list` | `pub` | no | no | — | `core/steep_new.rs::list_new_for` |
| `server/steep_new_routes.rs::handle_steep_new_organize` | `pub` | no | no | — | `core/steep_new.rs::organize_new_for` |
| `server/steep_routes.rs::handle_steep_claim` | `pub` | no | no | — | `server/truth_guard.rs::require_pages` |
| `server/steep_routes.rs::handle_steep_commit` | `pub` | no | no | — | `core/steep.rs::commit_saying`, `server/truth_guard.rs::require_pages` |
| `server/steep_routes.rs::handle_steep_worklist` | `pub` | no | no | — | `core/steep.rs::waiting_page_ids` |
| `server/team_routes.rs::rename_space` | `pub(crate)` | no | no | `server/spaces_routes.rs::handle_update_space`, `server/team_routes.rs::handle_host_space` | `core/export/knowledge.rs::rewrite_space_files` |
| `server/team_routes.rs::team_file` | `private` | no | no | — | `server/team_routes.rs::hosted_folder_pages` |
| `server/team_routes.rs::team_files` | `private` | yes | no | — | `server/team_routes.rs::hosted_folder_pages` |
| `server/things_intake.rs::connect_old_night_points` | `pub` | no | **yes** | `server/things_routes.rs::handle_connect_night_points` | `core/db/night_links.rs::night_topics` |
| `server/things_intake.rs::dream_with` | `pub` | no | **yes** | `server/things_intake.rs::dream_once` | `core/db/night_links.rs::night_topics` |
| `server/things_routes.rs::handle_get_thing` | `pub` | no | no | — | `core/db/things.rs::get_thing_detail` |
| `server/trust_scan_routes.rs::handle_trust_scan` | `pub` | no | no | — | `server/truth_guard.rs::keep_open` |
| `server/truth_guard.rs::run_with` | `private` | yes | no | — | `server/truth_guard.rs::require_pages` |

### Depth 3 — outer consumers — route handlers and orchestration

| Reader | Visibility | Ambiguous | Exposure | External callers | Reaches prose via |
|---|---|---|---|---|---|
| `core/chat_import/originals.rs::find_session_original` | `pub` | no | **yes** | `server/original_routes.rs::handle_keep_original` | `core/db.rs::get_page` |
| `core/chat_import/originals.rs::first_unused_title` | `private` | no | no | — | `core/page_titles.rs::strict_same_title_note` |
| `core/chat_import/originals.rs::version_ref` | `private` | no | no | — | `core/db.rs::get_page` |
| `core/citations.rs::project_annotated_page` | `private` | no | no | — | `core/db.rs::get_page` |
| `core/citations.rs::run_citation_backfill_slice` | `pub` | no | no | — | `core/citations.rs::run_citation_backfill_with_page_limit` |
| `core/citations.rs::run_citation_backfill_slice_projected` | `pub` | no | **yes** | `server/scheduler/ambient.rs::run_ambient_job` | `core/citations.rs::run_citation_backfill_with_page_limit` |
| `core/citations.rs::run_citation_backfill_tick` | `pub` | no | no | — | `core/citations.rs::run_citation_backfill_with_page_limit` |
| `core/code_basis_recheck.rs::note_unchanged` | `private` | no | no | — | `core/db.rs::get_page` |
| `core/code_basis_recheck.rs::prepare_recheck_input` | `private` | no | no | — | `core/db.rs::get_page` |
| `core/contradiction_fix.rs::change_in_place_now` | `private` | no | no | — | `core/db.rs::get_page` |
| `core/contradiction_fix.rs::check_page_now` | `private` | no | no | — | `core/db.rs::get_page` |
| `core/contradiction_fix.rs::fix_closest_pages` | `private` | no | no | — | `core/contradiction_fix.rs::closest_pages` |
| `core/contradiction_fix.rs::leave_for_an_ai_tool` | `private` | no | no | — | `core/db.rs::get_page` |
| `core/contradiction_fix.rs::note_facts` | `private` | no | no | — | `core/contradiction_fix.rs::closest_pages` |
| `core/contradiction_fix.rs::nothing_to_check` | `private` | no | no | — | `core/db.rs::get_page`, `core/truth_adapter.rs::page_write_permit` |
| `core/contradiction_fix.rs::put_first` | `pub` | no | **yes** | `server/sentence_check.rs::own_pages` | `core/contradiction_fix.rs::put_first_except` |
| `core/contradiction_fix.rs::settle_next_replaced_page` | `pub` | no | no | — | `core/db.rs::list_stale_pages` |
| `core/contradiction_fix.rs::settle_now` | `private` | no | no | — | `core/contradiction_fix.rs::decisions_close_to`, `core/db.rs::get_page`, `core/steep.rs::says_what_was_cut`, `core/truth_adapter.rs::page_write_permit` |
| `core/contradiction_fix.rs::still_open` | `private` | no | no | — | `core/db.rs::get_page` |
| `core/contradiction_fix.rs::title_left` | `private` | no | no | — | `core/db.rs::get_page` |
| `core/contradiction_fix.rs::unfinished_pages` | `private` | no | no | — | `core/db.rs::get_page`, `core/db.rs::list_stale_pages` |
| `core/contradiction_fix.rs::waiting_for` | `pub` | no | **yes** | `server/sentence_check.rs::own_over`, `server/sentence_check.rs::own_pages` | `core/db.rs::get_page` |
| `core/db.rs::accept_pending_revision_with_edit` | `pub(crate)` | no | no | — | `core/db.rs::mark_pages_depending_on_memory_source` |
| `core/db.rs::apply_memory_update_with_expected_content` | `pub(crate)` | no | no | — | `core/db.rs::mark_pages_depending_on_memory_source` |
| `core/db.rs::archive_entity_in_transaction` | `private` | no | no | — | `core/db.rs::append_page_history` |
| `core/db.rs::archive_legacy_overview_placeholder` | `pub(crate)` | no | no | — | `core/db.rs::append_page_history` |
| `core/db.rs::archive_page_recorded` | `pub` | no | no | — | `core/db.rs::archive_page_on_conn` |
| `core/db.rs::create_documents` | `pub` | no | no | — | `core/db.rs::upsert_documents_at_optional_page_fence` |
| `core/db.rs::create_documents_with_write_spaces` | `pub` | no | **yes** | `server/ingest_routes.rs::handle_ingest_webpage_inner` | `core/db.rs::upsert_documents_at_optional_page_fence` |
| `core/db.rs::delete_bulk` | `pub` | no | no | — | `core/db.rs::mark_pages_depending_on_memory_sources` |
| `core/db.rs::delete_by_source_id_in_transaction` | `private` | no | no | — | `core/db.rs::mark_pages_depending_on_memory_source`, `core/db/citation_provenance.rs::capture_detached_on` |
| `core/db.rs::delete_by_time_range` | `pub` | no | **yes** | `server/indexed_files_routes.rs::handle_delete_by_time_range` | `core/db.rs::mark_pages_depending_on_memory_sources` |
| `core/db.rs::delete_page` | `pub` | yes | no | — | `core/db.rs::delete_page_recorded` |
| `core/db.rs::delete_space` | `pub` | yes | no | — | `core/db.rs::mark_pages_depending_on_memory_sources`, `core/db/page_basis.rs::refresh_basis_all` |
| `core/db.rs::find_page_by_source_memory` | `pub` | no | no | — | `core/db.rs::get_page` |
| `core/db.rs::link_page_source` | `pub` | no | no | — | `core/db.rs::link_page_sources_with_citation_snapshot` |
| `core/db.rs::list_agent_activity_scoped` | `pub` | no | no | — | `core/db.rs::list_agent_activity_filtered_scoped` |
| `core/db.rs::move_folder_source_pages_in_transaction` | `private` | no | no | — | `core/db/page_basis.rs::refresh_basis_state` |
| `core/db.rs::new` | `pub` | yes | no | — | `core/db.rs::new_with_embedding_recovery` |
| `core/db.rs::new_with_shared_embedder` | `pub` | no | no | — | `core/db.rs::new_with_shared_embedder_and_recovery` |
| `core/db.rs::reassign_memories_space` | `pub` | no | **yes** | `server/spaces_routes.rs::handle_move_space` | `core/db/page_basis.rs::refresh_basis_all` |
| `core/db.rs::replace_memory_page_dependency_in_transaction` | `private` | no | no | — | `core/db.rs::replace_memory_page_dependency_except` |
| `core/db.rs::replace_page_sources` | `pub` | no | no | — | `core/db/citation_provenance.rs::capture_detached_on` |
| `core/db.rs::replace_source_page_inner` | `private` | no | no | — | `core/db.rs::append_page_history`, `core/db.rs::refresh_page_wikilinks` |
| `core/db.rs::restore_entity_in_transaction` | `private` | no | no | — | `core/db.rs::append_page_history` |
| `core/db.rs::run_entity_enrichment_slice` | `pub` | no | no | — | `core/db.rs::run_entity_enrichment_slice_inner` |
| `core/db.rs::run_entity_enrichment_slice_with_auto_link` | `pub` | no | **yes** | `server/scheduler/ambient.rs::run_ambient_job` | `core/db.rs::run_entity_enrichment_slice_inner` |
| `core/db.rs::search_corrections_by_topic` | `pub` | no | no | — | `core/db.rs::search_corrections_by_topic_scoped` |
| `core/db.rs::search_memory_cross_rerank` | `pub` | no | no | — | `core/db.rs::search_memory_cross_rerank_cued` |
| `core/db.rs::set_page_workspace` | `pub` | no | no | — | `core/db/page_basis.rs::refresh_basis_state` |
| `core/db.rs::try_update_page_content_with_changelog_at_source_revision` | `pub` | no | no | — | `core/db.rs::try_update_page_content_with_changelog_at_source_revision_and_basis` |
| `core/db.rs::try_update_page_content_with_changelog_at_version` | `pub` | no | no | — | `core/db.rs::try_update_page_content_with_changelog_at_version_and_basis` |
| `core/db.rs::upsert_documents_at_page_fence` | `pub(crate)` | no | no | — | `core/db.rs::upsert_documents_at_optional_page_fence` |
| `core/db.rs::upsert_documents_in_page_space` | `pub(crate)` | no | no | — | `core/db.rs::upsert_documents_at_optional_page_fence` |
| `core/db.rs::upsert_documents_with_derived_channels` | `private` | no | no | — | `core/db.rs::upsert_documents_at_optional_page_fence` |
| `core/db.rs::upsert_documents_without_embeddings` | `pub` | no | no | — | `core/db.rs::upsert_documents_at_optional_page_fence` |
| `core/db.rs::upsert_memory_in_place` | `pub` | no | no | — | `core/db.rs::mark_pages_depending_on_memory_sources` |
| `core/db.rs::upsert_note_parts` | `pub` | no | **yes** | `server/source_routes/obsidian_sync.rs::sync_obsidian_source_locked` | `core/db.rs::upsert_documents_at_optional_page_fence` |
| `core/db.rs::upsert_whole_file` | `pub(crate)` | no | no | — | `core/db.rs::upsert_documents_at_optional_page_fence` |
| `core/db/okf_concepts.rs::refresh_okf_concept_linkers` | `pub` | no | **yes** | `server/source_routes/okf_sync.rs::sync_okf_source_in_batches` | `core/db.rs::get_page`, `core/db.rs::refresh_page_wikilinks` |
| `core/db/page_basis.rs::carry_bases_into_survivor` | `pub(super)` | no | no | — | `core/db/page_basis.rs::refresh_basis_state` |
| `core/db/page_basis.rs::mark_page_bases` | `pub` | no | no | — | `core/db/page_basis.rs::mark_page_bases_for` |
| `core/db/page_basis.rs::mark_page_basis_in` | `pub` | no | no | — | `core/db/page_basis.rs::mark_page_basis_for` |
| `core/db/page_basis.rs::retarget_page_identity` | `pub(super)` | no | no | — | `core/db/page_basis.rs::refresh_basis_state` |
| `core/db/page_drafts.rs::publish_page_draft` | `pub` | no | no | — | `core/db/page_drafts.rs::publish_page_draft_by` |
| `core/db/removal.rs::change_hold` | `private` | no | no | — | `core/db.rs::mark_pages_depending_on_memory_source` |
| `core/db/removal.rs::forget_in_transaction` | `pub(super)` | no | no | — | `core/db/removal.rs::forget_in_transaction_except` |
| `core/db/removal.rs::undo_forgetting` | `pub` | no | **yes** | `server/memory_routes.rs::handle_restore_memory` | `core/db.rs::mark_pages_depending_on_memory_source` |
| `core/db/repair_page_regenerate.rs::regenerate_page_projection_cas` | `pub(crate)` | no | no | — | `core/db.rs::get_page`, `core/repair.rs::projection_page_row_on_connection`, `core/truth_adapter.rs::page_write_permit` |
| `core/db/repair_verification.rs::record_repair_verification_atomic` | `pub(crate)` | no | no | — | `core/repair.rs::projection_page_row_on_connection` |
| `core/db/scoped_pages.rs::get_page_scoped_inner` | `private` | no | no | — | `core/db.rs::get_page`, `core/db.rs::get_page_browse` |
| `core/db/scoped_pages.rs::list_pages_scoped` | `pub` | no | **yes** | `server/knowledge_routes.rs::handle_list_knowledge_folders`, `server/page_routes.rs::handle_export_pages`, `server/repo_wiki_routes.rs::exportable_pages` | `core/db/scoped_pages.rs::list_pages_scoped_inner` |
| `core/db/scoped_pages.rs::list_pages_scoped_browse` | `pub` | no | **yes** | `server/page_routes.rs::list_visible_browse_pages` | `core/db/scoped_pages.rs::list_pages_scoped_inner` |
| `core/db/scoped_pages.rs::list_shared_pages_scoped` | `pub` | no | **yes** | `server/page_routes.rs::list_visible_browse_pages`, `server/team_library_routes.rs::migrate` | `core/db/scoped_pages.rs::list_pages_scoped_inner` |
| `core/db/settled_decisions.rs::finish_replacement` | `pub(super)` | no | no | — | `core/db.rs::replace_memory_page_dependency_except` |
| `core/db/source_correction.rs::undo_correction` | `pub(crate)` | no | no | — | `core/db.rs::replace_memory_page_dependency_except`, `core/db/removal.rs::forget_in_transaction_except` |
| `core/document_enrichment.rs::clear_stored_text` | `private` | no | no | — | `core/db.rs::get_page` |
| `core/document_enrichment.rs::run_document_enrichment_with_request_budget` | `private` | no | no | — | `core/db.rs::get_page` |
| `core/document_enrichment.rs::write_document_source_page` | `private` | no | no | — | `core/db.rs::get_page` |
| `core/eval/answer_quality.rs::run_e2e_context_eval` | `pub` | no | no | — | `core/eval/answer_quality.rs::generate_e2e_answers_for_question` |
| `core/eval/answer_quality.rs::run_e2e_context_eval_longmemeval` | `pub` | no | no | — | `core/eval/answer_quality.rs::generate_e2e_answers_for_question` |
| `core/eval/answer_quality.rs::run_fullpipeline_lme` | `pub` | no | no | — | `core/eval/answer_quality.rs::build_structured_context` |
| `core/eval/answer_quality.rs::run_fullpipeline_lme_batch` | `pub` | no | no | — | `core/eval/answer_quality.rs::build_structured_context` |
| `core/eval/answer_quality.rs::run_fullpipeline_locomo_batch` | `pub` | no | no | — | `core/eval/answer_quality.rs::build_structured_context` |
| `core/eval/lifecycle.rs::run_lifecycle_locomo` | `pub` | no | no | — | `core/eval/lifecycle.rs::run_lifecycle_phases` |
| `core/eval/lifecycle.rs::run_lifecycle_longmemeval` | `pub` | no | no | — | `core/eval/lifecycle.rs::run_lifecycle_phases` |
| `core/eval/locomo.rs::run_locomo_eval` | `pub` | no | no | — | `core/eval/locomo.rs::run_locomo_eval_core` |
| `core/eval/locomo.rs::run_locomo_eval_cross_rerank` | `pub` | no | no | — | `core/eval/locomo.rs::run_locomo_eval_core` |
| `core/eval/locomo.rs::run_locomo_eval_cross_rerank_from_db_collect` | `pub` | no | no | — | `core/eval/locomo.rs::run_locomo_eval_from_db_collect_core` |
| `core/eval/locomo.rs::run_locomo_eval_cross_rerank_temporal_collect` | `pub` | no | no | — | `core/db.rs::search_memory_cross_rerank_cued` |
| `core/eval/locomo.rs::run_locomo_eval_from_db_collect` | `pub` | no | no | — | `core/eval/locomo.rs::run_locomo_eval_from_db_collect_core` |
| `core/eval/longmemeval.rs::run_longmemeval_eval` | `pub` | no | no | — | `core/eval/longmemeval.rs::run_longmemeval_eval_core` |
| `core/eval/longmemeval.rs::run_longmemeval_eval_cross_rerank` | `pub` | no | no | — | `core/eval/longmemeval.rs::run_longmemeval_eval_core` |
| `core/eval/longmemeval.rs::run_longmemeval_eval_cross_rerank_from_db_collect` | `pub` | no | no | — | `core/eval/longmemeval.rs::run_longmemeval_eval_from_db_collect_core` |
| `core/eval/longmemeval.rs::run_longmemeval_eval_from_db_collect` | `pub` | no | no | — | `core/eval/longmemeval.rs::run_longmemeval_eval_from_db_collect_core` |
| `core/eval/longmemeval.rs::run_longmemeval_rerank_pool_probe` | `pub` | no | no | — | `core/db.rs::search_memory_cross_rerank_cued` |
| `core/eval/pipeline.rs::evaluate_condition` | `private` | no | no | — | `core/eval/pipeline.rs::run_strategy_search` |
| `core/eval/pipeline.rs::run_locomo_pipeline_eval` | `pub` | no | no | — | `core/db.rs::find_distillation_clusters` |
| `core/eval/pipeline.rs::run_longmemeval_pipeline_eval` | `pub` | no | no | — | `core/db.rs::find_distillation_clusters` |
| `core/eval/retrieval.rs::run_native_memory_comparison` | `pub` | no | no | — | `core/eval/retrieval.rs::run_native_memory_augmentation` |
| `core/eval/shared.rs::base_channel_touched` | `pub` | no | no | — | `core/db.rs::graph_stream_touches` |
| `core/eval/shared.rs::ce_channel_touched` | `pub` | no | no | — | `core/db.rs::graph_stream_touches` |
| `core/eval/shared.rs::enrich_db_for_eval` | `pub` | no | no | — | `core/eval/shared.rs::enrich_db_for_eval_local` |
| `core/eval/shared.rs::run_concept_distillation_batch_api` | `pub` | no | no | — | `core/db.rs::find_distillation_clusters`, `core/db.rs::max_page_overlap` |
| `core/eval/shared.rs::run_enrichment_batch_api` | `pub` | no | no | — | `core/importer.rs::resolve_entity_bulk` |
| `core/eval/shared.rs::run_entity_extraction_for_eval_cli` | `pub` | no | no | — | `core/importer.rs::resolve_entity_bulk` |
| `core/export/knowledge.rs::archive_page_if_still_archived` | `pub` | no | **yes** | `server/page_routes.rs::archive_folder_page`, `server/page_routes.rs::archive_page_for` | `core/db.rs::get_page` |
| `core/export/knowledge.rs::preview_unmapped_import` | `pub(crate)` | no | no | — | `core/truth_adapter.rs::page_write_permit` |
| `core/export/knowledge.rs::rewrite_page_files` | `pub` | no | **yes** | `server/spaces_routes.rs::handle_delete_space` | `core/db.rs::get_page`, `core/truth_adapter.rs::page_write_permit` |
| `core/export/knowledge.rs::run_truth_cutover` | `pub` | no | **yes** | `server/cmd_cutover.rs::run` | `core/export/knowledge.rs::plan_truth_cutover` |
| `core/export/knowledge.rs::write_page_gated#1` | `private` | yes | no | — | `core/truth_adapter.rs::page_write_permit` |
| `core/export/knowledge.rs::write_page_gated_in_folder` | `pub` | no | **yes** | `server/page_routes.rs::handle_publish_page_draft` | `core/truth_adapter.rs::page_write_permit` |
| `core/kg/entity_extraction.rs::commit_kg` | `pub` | no | no | — | `core/post_write/entity_graph.rs::add_observation_from` |
| `core/kg/entity_extraction.rs::extract_entities_for_content` | `pub` | no | no | — | `core/post_write/entity_graph.rs::add_observation_from` |
| `core/kg_quality.rs::verify_entity` | `pub` | no | no | — | `core/kg_quality.rs::entity_self_retrieval` |
| `core/lint/semantic.rs::run_agent_submit` | `private` | no | no | — | `core/truth_adapter.rs::verdicts` |
| `core/maintenance/page_merge_order.rs::load_candidate` | `private` | no | no | — | `core/db.rs::get_page` |
| `core/page_catch_up.rs::add_next` | `private` | no | no | — | `core/db.rs::get_page` |
| `core/page_catch_up.rs::catch_up_now` | `pub(crate)` | no | no | — | `core/db.rs::get_page`, `core/synthesis/distill.rs::refresh_page` |
| `core/page_catch_up.rs::turn` | `private` | yes | no | — | `core/db.rs::get_page`, `core/steep.rs::says_what_was_cut`, `core/synthesis/distill.rs::refresh_page`, `core/truth_adapter.rs::page_write_permit` |
| `core/page_waits.rs::lines_gone` | `private` | no | no | — | `core/steep.rs::said_no_more` |
| `core/page_waits.rs::that_may_grow` | `pub(crate)` | no | no | — | `core/db.rs::get_page` |
| `core/post_write.rs::restore_page` | `pub` | yes | no | — | `core/post_write.rs::restore_page_for` |
| `core/post_write/entity_graph.rs::add_observation` | `pub` | yes | no | — | `core/post_write/entity_graph.rs::add_observation_from` |
| `core/post_write/page_create.rs::attach_page_sources_checked` | `pub(super)` | no | no | — | `core/db.rs::link_page_sources_with_citation_snapshot` |
| `core/post_write/page_create.rs::replace_source_page_impl` | `pub(super)` | no | no | — | `core/db.rs::get_page` |
| `core/post_write/page_dispatch.rs::page_write_for` | `pub` | no | **yes** | `server/page_routes.rs::handle_create_page_inner` | `core/post_write/page_dispatch.rs::page_write_checked` |
| `core/post_write/page_dispatch.rs::page_write_new_only` | `pub(crate)` | no | no | — | `core/post_write/page_dispatch.rs::page_write_checked` |
| `core/post_write/page_dispatch.rs::steep_update_page_with_bases` | `pub` | no | no | — | `core/db.rs::get_page` |
| `core/post_write/page_link_rename.rs::update_links_to_renamed_headings` | `pub(crate)` | yes | no | — | `core/db.rs::get_page` |
| `core/post_write/page_link_rename.rs::update_links_to_renamed_page` | `pub(crate)` | no | no | — | `core/db.rs::get_page` |
| `core/post_write/page_link_rename.rs::write_link_rewrite` | `private` | no | no | — | `core/truth_adapter.rs::page_write_permit` |
| `core/post_write/page_removal.rs::delete_page_permanently` | `pub` | no | **yes** | `server/page_routes.rs::handle_delete_page` | `core/db.rs::delete_page_recorded` |
| `core/post_write/page_removal.rs::page_in_scope` | `private` | no | no | — | `core/db.rs::get_page` |
| `core/post_write/page_revision.rs::accept_page_revision_card_with_edit` | `pub(super)` | no | no | — | `core/db.rs::get_page`, `core/db.rs::try_accept_page_revision`, `core/db/page_source_links.rs::restored_page_links` |
| `core/post_write/page_revision.rs::resolve_page_revision_card` | `pub(super)` | no | no | — | `core/db.rs::get_page` |
| `core/post_write/page_update.rs::project_latest_page` | `pub(crate)` | no | no | — | `core/db.rs::get_page` |
| `core/post_write/page_update.rs::stage_page_revision_card_inner` | `private` | no | no | — | `core/db.rs::get_page` |
| `core/post_write/page_update.rs::update_page_impl` | `pub(super)` | no | no | — | `core/post_write/page_update.rs::update_page_db_impl` |
| `core/reconcile.rs::write_revision` | `pub` | no | no | — | `core/ingest.rs::run_canonical_enrichment` |
| `core/refinery/mod.rs::re_distill_stale_pages` | `pub(crate)` | no | no | — | `core/db.rs::list_stale_pages` |
| `core/refinery/mod.rs::run_periodic_steep_with_api` | `pub` | no | no | — | `core/refinery/mod.rs::run_periodic_steep_with_api_scope` |
| `core/refinery/mod.rs::run_requested_steep_with_api` | `pub` | no | **yes** | `server/routes.rs::handle_steep` | `core/refinery/mod.rs::run_periodic_steep_with_api_scope` |
| `core/repair.rs::capture_page_projection_on_connection` | `pub(crate)` | no | no | — | `core/repair.rs::projection_page_row_on_connection` |
| `core/repair.rs::validate_deterministic_target_resolved` | `pub(crate)` | no | no | — | `core/repair_plan.rs::deterministic_target_still_actionable` |
| `core/repair_plan/deterministic.rs::resolve_page_projections` | `private` | no | no | — | `core/repair.rs::capture_page_projection_rollback` |
| `core/sentence_fix.rs::ask_ai_to_fix` | `pub` | no | **yes** | `server/sentence_routes.rs::spawn_ai_fix` | `core/sentences.rs::source_states` |
| `core/sentences.rs::load_page` | `pub(crate)` | no | no | — | `core/db.rs::get_page` |
| `core/sentences.rs::page_sentences` | `pub` | no | **yes** | `server/sentence_routes.rs::handle_get_page_sentences` | `core/sentences.rs::source_states` |
| `core/sentences.rs::unit_citations` | `private` | no | no | — | `core/sentences.rs::source_states` |
| `core/shared_space/library.rs::main_jobs` | `pub(super)` | no | no | — | `core/shared_space/library.rs::write_copy` |
| `core/shared_space/linked_notes.rs::take_out_again` | `private` | no | no | — | `core/shared_space/mod.rs::free_title` |
| `core/shared_space/mod.rs::apply_create` | `private` | no | no | — | `core/shared_space/mod.rs::apply_create_untitled_body`, `core/shared_space/mod.rs::apply_sources`, `core/shared_space/mod.rs::free_title` |
| `core/shared_space/mod.rs::apply_version` | `private` | no | no | — | `core/shared_space/mod.rs::apply_sources`, `core/shared_space/mod.rs::free_title` |
| `core/shared_space/mod.rs::held_space_of` | `private` | no | no | — | `core/db.rs::get_page` |
| `core/shared_space/mod.rs::reload` | `private` | yes | no | — | `core/db.rs::get_page` |
| `core/shared_space/mod.rs::stop_page_shares_in` | `private` | no | no | — | `core/db.rs::get_page` |
| `core/shared_space/mod.rs::sync_missing` | `private` | yes | no | — | `core/db.rs::get_page`, `core/shared_space/member_import.rs::apply_hosted_create` |
| `core/shared_space/mod.rs::sync_space` | `pub` | no | **yes** | `server/rulesync_routes/personal_rules/tests/library.rs::ux_sign_17_the_sidebar_order_stays_here_until_people_can_sign_in`, `server/spaces_routes.rs::host_sync`, `server/spaces_routes.rs::shared_sync` | `core/db.rs::get_page` |
| `core/source_check.rs::claim` | `pub(crate)` | yes | no | — | `core/source_check.rs::readable_sources` |
| `core/source_correction.rs::checked_page` | `private` | no | no | — | `core/db.rs::get_page` |
| `core/source_correction.rs::confirm_own_bases` | `private` | no | no | — | `core/db/page_basis.rs::confirm_corrected_bases` |
| `core/source_correction.rs::correct_page` | `private` | no | no | — | `core/db.rs::get_page` |
| `core/source_correction.rs::put_page_back` | `private` | no | no | — | `core/db.rs::get_page` |
| `core/source_correction.rs::save_page` | `private` | no | no | — | `core/db.rs::get_page` |
| `core/source_correction.rs::source` | `private` | no | no | `cli/commands/service.rs::is_shutdown_disconnect`, `mcp/client.rs::unreachable`, `server/refinery_routes.rs::bound_repair_review_ids`, `server/repair_read_routes.rs::handle_get_repair_recovery`, `server/repair_read_routes.rs::handle_list_repair_queue`, `server/repair_read_routes.rs::repair_context`, `server/repair_read_routes.rs::validate_bound_review_with_status`, `server/repair_routes.rs::validate_handoff`, `server/repair_routes.rs::validate_manifest_scope_binding` | `core/db.rs::get_page` |
| `core/source_correction.rs::stopped_halfway` | `private` | no | no | — | `core/db.rs::get_page` |
| `core/source_correction.rs::undo_source_correction` | `pub` | no | **yes** | `server/page_routes/fix/source.rs::handle_undo_fix_page_source` | `core/db/page_basis.rs::confirm_corrected_bases` |
| `core/sources/page_watcher.rs::archive_deleted_pages` | `private` | no | no | — | `core/db.rs::get_page` |
| `core/sources/page_watcher.rs::bring_back_archived_page` | `private` | no | no | — | `core/db.rs::get_page` |
| `core/sources/page_watcher.rs::create_adopted_page` | `pub(crate)` | no | no | — | `core/db.rs::get_page` |
| `core/sources/page_watcher.rs::finish_pending_adoptions` | `private` | no | no | — | `core/db.rs::get_page` |
| `core/sources/page_watcher.rs::sync_one_file` | `private` | no | no | — | `core/db.rs::get_page`, `core/truth_adapter.rs::page_write_permit` |
| `core/sources/page_watcher.rs::sync_pass` | `private` | no | no | — | `core/export/knowledge.rs::write_pages_without_a_file` |
| `core/sources/page_watcher.rs::take_in_older_edit` | `private` | no | no | — | `core/db.rs::get_page` |
| `core/space_folders.rs::arrange` | `pub` | no | no | — | `core/db.rs::get_page` |
| `core/steep_new.rs::attach_new_for` | `pub` | no | **yes** | `server/steep_new_routes.rs::handle_steep_new_commit_inner` | `core/steep_new.rs::attach_claimed` |
| `core/steep_new.rs::claim_new_on` | `pub` | no | no | — | `core/steep_new.rs::claim_new_on_for` |
| `core/steep_new.rs::commit_new` | `pub` | no | no | — | `core/steep_new.rs::commit_new_for` |
| `core/steep_new.rs::release_new_or_list` | `pub` | no | **yes** | `server/steep_new_routes.rs::handle_steep_new_commit_inner` | `core/steep_new.rs::run_is_done` |
| `core/steep_new.rs::unused_link_targets` | `pub` | no | no | — | `core/steep_new.rs::unused_link_targets_for` |
| `core/steep_new.rs::worth_a_run` | `pub` | no | **yes** | `server/steep_routes.rs::handle_steep_worklist` | `core/steep_new.rs::all_left` |
| `core/steep_new_automatic.rs::keep_on_subject` | `private` | no | no | — | `core/steep_new.rs::claim_unattended` |
| `core/steep_new_automatic.rs::put_on` | `private` | no | no | — | `core/steep_new.rs::attach_some` |
| `core/steep_new_automatic.rs::that_belong` | `private` | no | no | — | `core/db.rs::get_page`, `core/truth_adapter.rs::page_write_permit` |
| `core/steep_organize.rs::plan` | `pub` | yes | no | — | `core/db.rs::entity_enrichment_for_claim` |
| `core/store/export/run.rs::export_lossless` | `pub` | no | **yes** | `server/cmd_export.rs::run` | `core/store/export/run.rs::export_into` |
| `core/store/export/run.rs::refresh_lossless` | `pub` | no | **yes** | `server/cmd_export.rs::run` | `core/store/export/run.rs::export_into` |
| `core/store/mirror.rs::run_once` | `pub` | yes | no | — | `core/db.rs::new_with_shared_embedder_and_recovery` |
| `core/synthesis/distill.rs::deep_distill_single` | `pub` | no | no | — | `core/synthesis/distill.rs::refresh_page` |
| `core/synthesis/distill.rs::distill_one_cluster` | `pub` | no | no | — | `core/synthesis/distill.rs::distill_one_cluster_with_tuning` |
| `core/synthesis/distill.rs::distill_pages_scoped` | `pub` | no | **yes** | `server/routes.rs::handle_distill_inner` | `core/synthesis/distill.rs::distill_pages_scoped_gated` |
| `core/synthesis/refinement_queue.rs::apply_refinement` | `pub` | no | no | — | `core/synthesis/refinement_queue.rs::apply_refinement_with_decision` |
| `core/trust_scan.rs::in_person_sentences` | `private` | no | no | — | `core/db.rs::get_page_browse` |
| `core/truth_adapter.rs::filter_page_refs_at_scoped_state` | `pub` | no | **yes** | `server/page_routes.rs::handle_get_page_revisions`, `server/routes.rs::recent_versions_still_visible` | `core/truth_adapter.rs::filter_page_refs` |
| `core/truth_adapter.rs::filter_pages` | `pub` | no | **yes** | `server/knowledge_routes.rs::handle_list_knowledge_folders`, `server/page_routes.rs::handle_search_pages`, `server/page_routes.rs::list_visible_browse_pages`, `server/routes.rs::handle_distill_inner`, `server/skill_grow.rs::pages_for_space` | `core/truth_adapter.rs::verdicts` |
| `server/check_routes.rs::handle_check` | `pub` | no | no | — | `core/chat_check.rs::check_against_decisions` |
| `server/check_routes.rs::handle_check_context` | `pub` | no | no | — | `core/chat_check.rs::decision_context`, `core/chat_check.rs::fact_context` |
| `server/check_routes.rs::hide_unservable_pages` | `private` | no | no | `server/check_routes.rs::handle_check`, `server/check_routes.rs::handle_check_context` | `core/truth_adapter.rs::filter_page_refs` |
| `server/cmd_cutover.rs::run` | `pub` | yes | no | — | `core/export/knowledge.rs::plan_truth_cutover` |
| `server/knowledge_routes.rs::find_embed` | `pub(crate)` | no | no | `server/file_bytes.rs::handle_attachment_file`, `server/knowledge_routes.rs::handle_resolve_embed` | `core/db.rs::get_page` |
| `server/lint_routes.rs::prepare_current_repair` | `pub(crate)` | no | no | `server/repair_routes.rs::handle_prepare_current` | `core/repair/current.rs::prepare_current_repair_with_pages` |
| `server/main.rs::daemon_main` | `private` | no | no | `server/main.rs::main` | `server/main.rs::run_daemon` |
| `server/memory_routes.rs::handle_store_memory_with_marker` | `pub(crate)` | no | no | `server/memory_routes.rs::handle_store_memory`, `server/things_intake.rs::write#2` | `server/memory_routes.rs::handle_store_memory_inner` |
| `server/page_basis_routes.rs::basis_refs` | `pub(crate)` | no | no | `server/page_basis_routes.rs::pair_ref`, `server/page_basis_routes.rs::written_basis`, `server/page_routes.rs::page_related_notes` | `server/page_basis_routes.rs::refs_for_visible_pages` |
| `server/page_basis_routes.rs::handle_confirm_basis` | `pub` | no | no | — | `core/db/page_basis.rs::confirm_page_basis` |
| `server/page_basis_routes.rs::non_ok_basis_by_citer` | `pub(crate)` | no | no | `server/memory_routes.rs::handle_search_memory_inner`, `server/page_routes.rs::handle_list_pages` | `server/page_basis_routes.rs::refs_for_visible_pages` |
| `server/page_basis_routes.rs::visible_ids_for` | `pub(crate)` | no | no | `server/page_basis_routes.rs::basis_refs`, `server/page_basis_routes.rs::non_ok_basis_by_citer`, `server/page_basis_routes.rs::require_basis_visible`, `server/page_basis_routes.rs::require_pair_visible`, `server/page_basis_routes.rs::visible_ids`, `server/page_routes.rs::handle_get_page_revisions`, `server/page_routes.rs::page_related_notes` | `core/truth_adapter.rs::filter_page_refs` |
| `server/page_files_routes.rs::page_text` | `private` | no | no | `server/page_files_routes.rs::handle_find_page_file`, `server/page_files_routes.rs::handle_page_files`, `server/page_files_routes.rs::handle_settle_page_file`, `server/page_files_routes.rs::handle_show_page_file` | `core/db.rs::get_page` |
| `server/page_map_routes.rs::handle_delete_map_node` | `pub` | no | no | — | `server/page_map_routes.rs::wire_node` |
| `server/page_map_routes.rs::handle_patch_map_node` | `pub` | no | no | — | `server/page_map_routes.rs::wire_node` |
| `server/page_routes.rs::archive_folder_page` | `pub(crate)` | no | no | `server/knowledge_routes.rs::handle_delete_knowledge_folder` | `core/db.rs::get_page` |
| `server/page_routes.rs::archive_page_for` | `private` | no | no | `server/page_routes.rs::archive_folder_page`, `server/page_routes.rs::handle_archive_page`, `server/page_routes.rs::handle_delete_page` | `core/db.rs::get_page`, `server/page_routes.rs::reject_entity_page_mutation` |
| `server/page_routes.rs::folder_page_kept` | `pub(crate)` | no | no | `server/knowledge_routes.rs::handle_delete_knowledge_folder` | `core/db.rs::get_page`, `server/page_routes.rs::reject_entity_page_mutation` |
| `server/page_routes.rs::handle_archive_page` | `pub` | no | no | — | `core/db.rs::get_page` |
| `server/page_routes.rs::handle_create_page` | `pub` | no | no | — | `server/page_routes.rs::handle_create_page_inner` |
| `server/page_routes.rs::handle_delete_page` | `pub` | no | no | — | `core/db.rs::get_page`, `server/page_routes.rs::reject_entity_page_mutation` |
| `server/page_routes.rs::handle_export_page` | `pub` | no | no | — | `core/truth_adapter.rs::page_write_permit` |
| `server/page_routes.rs::handle_get_page_sources` | `pub` | no | no | — | `core/truth_adapter.rs::filter_page_refs` |
| `server/page_routes.rs::handle_list_orphan_links` | `pub` | no | no | — | `core/truth_adapter.rs::filter_page_refs` |
| `server/page_routes.rs::handle_refresh_page` | `pub` | no | no | — | `core/db.rs::get_page`, `server/page_routes.rs::handle_refresh_page_inner` |
| `server/page_routes.rs::handle_restore_page_version` | `pub` | no | no | — | `core/db.rs::get_page`, `core/truth_adapter.rs::filter_page_refs`, `server/page_routes.rs::handle_refresh_page_inner` |
| `server/page_routes.rs::handle_review_page` | `pub` | no | no | — | `core/db/presence_review.rs::review_page_with_presence` |
| `server/page_routes.rs::handle_set_page_review_required` | `pub` | no | no | — | `server/page_routes.rs::reject_entity_page_mutation` |
| `server/page_routes.rs::handle_set_page_space` | `pub` | no | no | — | `core/truth_adapter.rs::filter_page_refs` |
| `server/page_routes.rs::link_targets_from_sources` | `private` | no | no | `server/page_routes.rs::handle_create_page_inner`, `server/page_routes.rs::handle_refresh_page_inner` | `core/steep_new.rs::unused_link_targets_for` |
| `server/page_routes.rs::space_locked_write_error` | `private` | no | no | `server/page_routes.rs::handle_refresh_page_inner` | `core/db.rs::get_page` |
| `server/page_routes/fix.rs::fix_with` | `pub(super)` | no | no | `server/page_routes/fix.rs::handle_fix_page_range` | `core/db.rs::get_page`, `server/page_routes.rs::handle_refresh_page_inner` |
| `server/page_routes/fix.rs::named_page` | `private` | no | no | `server/page_routes/fix.rs::check`, `server/page_routes/fix/source.rs::handle_undo_fix_page_source`, `server/page_routes/fix/source.rs::what_to_correct` | `core/db.rs::get_page`, `core/truth_adapter.rs::filter_page_refs` |
| `server/page_routes/fix/source.rs::handle_fix_page_source` | `pub` | no | no | — | `server/page_routes/fix/source.rs::correct` |
| `server/refinery_routes.rs::handle_accept_refinement` | `pub` | no | no | — | `core/synthesis/refinement_queue.rs::apply_refinement_with_decision` |
| `server/repair_prepare_operation_routes.rs::handle_prepare_operation` | `private` | no | no | — | `core/repair/current.rs::prepare_current_repair_with_pages` |
| `server/repair_read_routes.rs::handle_get_repair_page` | `pub` | no | no | — | `server/page_routes.rs::handle_get_page` |
| `server/repair_routes.rs::handle_apply` | `private` | no | no | — | `core/repair.rs::apply_repair_with_pages` |
| `server/repo_wiki_routes.rs::exportable_pages` | `private` | no | no | `server/repo_wiki_routes.rs::gather`, `server/repo_wiki_routes.rs::handle_suggest` | `core/truth_adapter.rs::page_write_permit` |
| `server/repo_wiki_routes.rs::handle_docs` | `private` | no | no | — | `server/repo_wiki_routes.rs::check_followed_page` |
| `server/repo_wiki_routes.rs::handle_suggest` | `private` | no | no | — | `core/truth_adapter.rs::filter_page_refs` |
| `server/routes.rs::handle_context` | `pub` | no | no | — | `server/brief_routes.rs::handle_read_brief` |
| `server/routes.rs::handle_search` | `pub` | no | no | — | `server/routes.rs::handle_search_inner` |
| `server/rulesync_routes/personal_rules/applied.rs::not_their_words` | `pub(crate)` | no | no | `server/rulesync_routes/personal_rules/applied.rs::recheck`, `server/rulesync_routes/personal_rules/tests/applied.rs::ux_skill_51_lines_from_pages_moved_earlier_are_judged_once_more` | `core/db.rs::get_page` |
| `server/rulesync_routes/personal_rules/tests/applied.rs::thirty_seven_lines_only_the_persons_own_pass_rest_one_removed_line` | `private` | no | no | — | `core/db.rs::update_page_content`, `server/rulesync_routes/personal_rules/tests/applied.rs::ai_page` |
| `server/rulesync_routes/personal_rules/tests/applied.rs::ux_skill_51_lines_from_pages_moved_earlier_are_judged_once_more` | `private` | no | no | — | `server/rulesync_routes/personal_rules/tests/applied.rs::ai_page` |
| `server/scheduler.rs::fire_steep_phase` | `private` | no | no | `server/scheduler.rs::fire_steep_phase_safe` | `core/refinery/mod.rs::run_periodic_steep_phase_with_api` |
| `server/scheduler.rs::spawn_scheduler` | `pub` | no | **yes** | `server/main.rs::run_daemon` | `core/trust_scan.rs::run_and_store`, `server/scheduler.rs::fire_maintenance_stage_safe` |
| `server/scheduler/ambient.rs::run_ambient_job` | `pub(super)` | no | no | `server/scheduler/ambient.rs::run_ambient_job_safe` | `core/post_ingest.rs::run_page_growth_slice` |
| `server/sentence_check.rs::checked_for_tool` | `private` | no | no | `server/sentence_check.rs::handle_next`, `server/sentence_check.rs::own_pages` | `core/truth_adapter.rs::filter_page_refs` |
| `server/sentence_routes.rs::handle_recheck_sentence` | `pub` | no | no | — | `core/sentences.rs::recheck_sentence` |
| `server/sentence_routes.rs::require_visible_page` | `private` | no | no | `server/sentence_routes.rs::handle_accept_sentence_proposal`, `server/sentence_routes.rs::handle_flag_sentence`, `server/sentence_routes.rs::handle_get_page_sentences`, `server/sentence_routes.rs::handle_propose_sentence`, `server/sentence_routes.rs::handle_recheck_sentence`, `server/sentence_routes.rs::handle_reject_sentence_proposal`, `server/sentence_routes.rs::handle_revert_sentences` | `core/db.rs::get_page` |
| `server/skill_grow.rs::handle_undo_space_rules` | `pub` | no | no | — | `core/db.rs::get_page` |
| `server/skill_grow.rs::load_rules_folders` | `private` | no | no | `server/skill_grow.rs::load` | `core/db.rs::get_page` |
| `server/skill_grow.rs::process_space` | `private` | no | no | `server/skill_grow.rs::refresh_unlocked` | `server/skill_grow.rs::accept_unseen_space` |
| `server/skill_grow.rs::readable_rules_page` | `private` | no | no | `server/skill_grow.rs::read_personal_rules_for_space`, `server/skill_grow/page_rules.rs::read_pages` | `core/db.rs::get_page` |
| `server/skill_grow.rs::refresh_with` | `private` | no | no | `server/skill_grow.rs::handle_refresh`, `server/skill_grow.rs::run_nightly_if_due` | `server/skill_grow.rs::refresh_unlocked` |
| `server/skill_grow.rs::settle_waiting_spaces` | `private` | no | no | `server/skill_grow.rs::handle_accept_space_rules` | `server/skill_grow.rs::accept_unseen_space` |
| `server/skill_grow.rs::source_line_is_eligible` | `private` | no | no | `server/skill_grow.rs::eligible_lines` | `core/db.rs::get_page` |
| `server/skill_grow.rs::write_maintained_rules_page` | `private` | no | no | `server/skill_grow.rs::process_space` | `core/db.rs::get_page`, `core/db.rs::try_update_page_content_with_changelog_at_version_and_basis` |
| `server/skill_grow/page_rules.rs::pending_space_rules` | `pub(super)` | no | no | `server/skill_grow.rs::handle_accept_space_rules` | `core/db.rs::get_page` |
| `server/skill_grow/page_rules.rs::projected_rules` | `pub(super)` | no | no | `server/skill_grow.rs::handle_read_rules`, `server/skill_grow.rs::sync_rules_files` | `core/db.rs::get_page` |
| `server/skill_grow/page_rules.rs::read_pages` | `private` | yes | no | — | `core/db.rs::get_page` |
| `server/skill_grow/page_rules.rs::revisions_match` | `pub(crate)` | no | no | `server/rulesync_routes/personal_rules.rs::apply_waiting` | `core/db.rs::get_page` |
| `server/skill_grow/saved_rules.rs::make_page` | `private` | no | no | `server/skill_grow/saved_rules.rs::save_rule_in` | `core/db.rs::get_page` |
| `server/skill_grow/saved_rules.rs::page_of` | `pub(super)` | no | no | `server/skill_grow.rs::load_saved`, `server/skill_grow/saved_rules.rs::page_ids`, `server/skill_grow/saved_rules.rs::remove_rule_in`, `server/skill_grow/saved_rules.rs::save_rule_in` | `core/db.rs::get_page` |
| `server/skill_grow/saved_rules.rs::save_rule_in` | `pub(super)` | no | no | `server/skill_grow/saved_rules.rs::handle_save_rule` | `core/db.rs::get_page` |
| `server/skill_grow/saved_rules.rs::write_rule_change` | `private` | no | no | `server/skill_grow/saved_rules.rs::remove_rule_in`, `server/skill_grow/saved_rules.rs::save_rule_in` | `core/db.rs::get_page` |
| `server/source_lifecycle_routes.rs::write` | `private` | yes | no | — | `core/db/citation_provenance.rs::set_source_lifecycle` |
| `server/source_routes.rs::sync_directory_source` | `pub(crate)` | no | no | `server/scheduler.rs::sync_directory_sources_in_scope`, `server/source_routes.rs::sync_and_prepare_folder` | `core/db.rs::rebind_source_id_with_source_page` |
| `server/source_routes/okf_sync.rs::sync_okf_source_in_batches` | `pub(super)` | no | no | `server/source_routes/okf_sync.rs::sync_okf_source` | `core/db.rs::rebind_source_id_with_source_page` |
| `server/steep_new_routes.rs::handle_steep_new_claim` | `pub` | no | no | — | `core/steep_new.rs::claim_new_on_for` |
| `server/steep_new_routes.rs::handle_steep_new_commit` | `pub` | no | no | — | `server/steep_new_routes.rs::handle_steep_new_commit_inner` |
| `server/team_library_routes.rs::build_draft` | `pub(super)` | no | no | `server/team_library_routes.rs::draft` | `core/db.rs::get_page` |
| `server/team_library_routes.rs::check_originals` | `private` | no | no | `server/team_library_routes.rs::terminal_action` | `core/db.rs::get_page` |
| `server/team_routes.rs::handle_host_space` | `pub` | no | no | — | `server/team_routes.rs::rename_space` |
| `server/things_intake.rs::dream_once` | `private` | no | no | `server/things_intake.rs::look_once` | `server/things_intake.rs::dream_with` |
| `server/things_read_pages.rs::candidate` | `private` | no | no | `cli/commands/undo.rs::page_changes`, `server/things_read_pages.rs::check_read_pages` | `core/db.rs::get_page` |
| `server/things_routes.rs::handle_connect_night_points` | `pub` | no | no | — | `server/things_intake.rs::connect_old_night_points` |
| `server/trust_scan_routes.rs::handle_odd_pages` | `pub` | no | no | — | `core/truth_adapter.rs::filter_page_refs` |

<!-- m5-reader-sweep:end -->

## The teeth: this file is data, not documentation

A checked-in inventory is the same hand-copied-canonical-thing that produced
three wrong counts — unless something proves it still matches the tree. PR-B
adds a test that:

1. re-derives the enumerations from source: routes by scanning **every** file
   under `crates/wenlan-server/src` for `.route(` with paren-balanced argument
   parsing and `#[cfg(test)]` modules stripped; MCP by `#[tool(`; CLI by
   `Commands`;
2. asserts the derived set **exactly equals** this file's rows — extra and
   missing both fail. Key on `(builder, method, path)`, which is why the table
   carries a `Builder` column; keying on `(method, path)` alone reports a
   phantom drift. The two counts differ and both are correct:

   | Count | Value | What it counts |
   |---|---|---|
   | call-site triples | **167** | rows in this table: 60 `router.rs` + 13 `routes.rs` + 2 `brief_routes.rs` + 6 `community_routes.rs` + 4 `ingest_routes.rs` + 3 `import_routes.rs` + 4 `source_routes.rs` + 10 `config_routes.rs` + 3 `refinery_routes.rs` + 3 `knowledge_routes.rs` + 3 `onboarding_routes.rs` + 10 `page_map_routes.rs` + 14 `entity_graph_routes.rs` + 13 `spaces_routes.rs` + 5 `indexed_files_routes.rs` + 6 `profile_agents_routes.rs` + 1 `websocket.rs` + 5 `repair_routes.rs` + 2 `lint_routes.rs` |
   | runtime builder triples | **171** | `(builder, method, path)` pairs actually installed: 165 `main` + 6 `repair` |

   The +4 is two call sites that each land in **both** builders:
   `lint_routes::register` (2 triples) and `repair_routes::register_execution`
   (2 triples). The second is easy to miss and was missed once:
   `repair_routes::register` **wraps** `register_execution`
   (`repair_routes.rs:25`), so `main` gets all five repair routes, not three,
   while `build_repair_router` installs `apply`/`verify` again
   (`router.rs:316`). An arithmetic that reads only the two
   `repair_routes::register*` call sites in `router.rs` lands on 164 and is
   wrong.

   `/api/health` and `/api/status` do *not* inflate: each is two separate
   `.route()` call sites, one per builder region, so they are already two rows
   here. `build_router` delegates to `build_router_with_shutdown`
   (`router.rs:18`), so those are one builder, not two;
3. re-runs the **prose-field scan** and asserts no row marked
   `page_bearing = no` resolves to a type matching the pattern. Without this the
   evidence column rots: a typed response that later gains a `title` field flips
   no→yes with nothing going RED;
4. asserts every `adapter` cell resolves to a real function — the `move` cell
   that a closure produced must fail, not sit there looking like an address;
5. asserts every row in the effect-writer set is `page_bearing = yes` regardless
   of its response type;
6. asserts **no row carries `class = explicit`**, since `explicit` is a per-call
   signal and never a route property;
7. asserts the `Marker-shape` column is **fail-closed**: re-derives the
   allowlist and asserts every route not on it is `none`, so a route added
   without a deliberate shape cannot default to eligible;
8. asserts a marker sent to a `none` route is **refused** — not ignored, not
   silently downgraded to automatic — and that `POST /api/context`,
   `POST /api/search`, and both export routes are among the refusals;
9. asserts no surface marked never-transmit (MCP, internal, non-interactive
   CLI) sends the marker;
10. re-runs `scripts/m5-reader-sweep.py` and asserts its output equals the
    internal-reader tables at every depth — the generator is the predicate, so
    this is a real positive control rather than a second reading of prose. It
    also asserts the brace scan never hits `MAX_FN_LINES`, so a future
    unbalanced brace in a string cannot silently truncate a body;
11. asserts the exposure partition with the **language server**, not a name
    scan: every internal-only row is either not `pub` or has no caller outside
    `wenlan-core`. A row that gains an outside caller fails until it is moved to
    the exposure table and given an adapter;
12. asserts every `collection`-shaped route's item type can carry a page
    identity **and** both truth axes — the check that keeps
    `OrphanLink { label, count }`-shaped payloads off the allowlist;
13. asserts every marked call writes a durable audit row carrying caller
    identity, the page IDs named, and a timestamp — and that removing the write
    goes RED. The audit record is the sole compensating control for the
    conceded `collection` + `named_page` composition attack, so an untested one
    is a sentence, not a control;
14. sentinel test: seed a provisional page, drive every error path that names
    it, and assert its title and prose appear in **no** error body. This is the
    single error-seam invariant, not a per-route classification.

Checks 2 and 3 are the positive controls: 2 keeps the row set live, 3 keeps the
evidence live. Without both, this file is a snapshot that rots.

#### Known non-HTTP disclosure surfaces (out of scope for check 14)

Check 14's invariant is scoped to the HTTP **error response body**. Three
success-path sites put a page title somewhere durable that is not an error body,
found while auditing the seam and deliberately left alone:

| site | what it writes | why out of scope |
|---|---|---|
| `core/post_write.rs:2918` (`create_page_impl`) | `title={req.title}` into `log_agent_activity`'s `detail` | activity-log row, `Ok` path only |
| `core/post_write.rs:3088` (`stage_page_revision_card`) | `format!("Revision: {}", page.title)` into a staged `RawDocument` | staged row, `Gated` success path only |
| `core/export/obsidian.rs:44` | `log::warn!` naming a page that failed to export | process log, never reaches the wire |

None is reachable through an error response, so none can be driven by a caller
holding no truth grant. If the truth contract later extends to durable
side-channels, these are the known starting set.

Read "out of scope" narrowly: it means *not an error body*, not *not a
disclosure*. The first two rows were later found to be HTTP-reachable by other
routes — that is what promoted `/api/activities` and `/api/chunks/{source_id}`
to page-bearing, and then twelve more readers at the provenance re-audit, every
one of them reaching row two. Being absent from the error seam says nothing
about the read side.

##### Background re-distillation sends page titles to the configured LLM
##### provider (found by cross-model review, 2026-07-28)

A fourth surface, and the only one that leaves the machine. It is not an HTTP
route, so the manifest does not cover it and neither gate sits in its path:

```
scheduler.rs:2494  run_periodic_steep_phase_with_api   (timer, no request)
  -> refinery/mod.rs:1583  get_stale_page_after("source_updated", ...)
       selects stale/active pages directly, no truth predicate
  -> synthesis/distill.rs:1309  build_page_compile_user_prompt(db, &page.title, ..)
       -> :85  list_relevant_active_page_titles(...)   other titles, as a hint
  -> llm.generate(..)   provider from refinery/mod.rs:326 resolve_synthesis,
                        which may be the Anthropic slot or an external endpoint
```

So post-cutover a background timer can hand an unsupported page's title — plus
a hint list of other active titles — to a remote provider, with no HTTP
middleware and no `page_visibility` anywhere in the path. Failure logging in
`synthesis/distill.rs` names the titles too.

Inert today only because nothing is hidden at generation 0. PR-C must decide
whether re-distillation of an unsupported page is permitted at all; if it is,
the permit has to be consumed inside the refinery, not at the HTTP edge, since
there is no request to attach a grant to.

## What PR-C must own before the ceremony (cross-model review, 2026-07-28)

A read-only Codex (gpt-5.6-sol, xhigh) review of the PR-B branch returned
**BLOCK** — not on PR-B's safety, which is inert at generation 0, but on the
claim that advancing the generation activates the contract. It does not. Every
item below was verified at source before being recorded here.

### The asymmetry, stated plainly

The destructive half of this contract is wired and the protective half is not.
`page_visibility` has exactly one production caller — the projection invariant,
which deletes `.md` files. No HTTP adapter reads the grant the guard resolves;
`select_visible_pages` filters scope, trust tier and `kind`, never truth state.
Advancing the generation today would evict pages from the user's vault while
`/api/pages`, `/api/pages/{id}`, `/api/pages/search` and both export routes kept
serving them. Adapters land BEFORE the ceremony, not with it. The warning now
also sits on `set_truth_cutover_generation` itself, where the trigger is.

### Prerequisites

**All eight closed by PR-C**, whose design and per-item reasoning live in
`docs/plans/2026-07-28-m5-prc-adapters.md`. Kept here struck through rather than
deleted, so the review that produced them stays legible next to the table it was
about.

| # | what | closed by |
|---|---|---|
| 1 | ~~Adapters that consume the resolved grant, so hiding actually hides~~ | four shared operations in `wenlan-core/src/truth_adapter.rs`, consumed at every HTTP page reader; `TruthView` is now a `FromRequestParts` extractor |
| 2 | ~~Stop trusting `state.json` as the page enumeration~~ | the pass enumerates the directory by frontmatter `origin_id` and evicts by scanned filename, never through `remove_page` |
| 3 | ~~Both a removal pass and a write-time skip~~ | `write_page_gated` / `write_page_permitted` on both projection-write types |
| 4 | ~~Decide whether a failed invariant may serve traffic~~ | at generation ≥ 1 (or an unreadable generation) a failed pass aborts startup; at 0 it stays a logged error |
| 5 | ~~Flip the audit write to fail-closed for grants~~ | a grant that could not be recorded is refused; automatic and refused outcomes stay best-effort |
| 6 | ~~Rule on re-distillation of unsupported pages~~ | `page_write_permit` on the ambient re-distill op, `filter_page_refs` on the title hint; the explicit `POST /api/distill/{id}` keeps its own caller grant |
| 7 | ~~A tooth on the projection pass's wiring~~ | a source scan asserts the `main.rs` call site exists |
| 8 | ~~Re-audit the demotions never checked for provenance~~ | all 33 re-checked, 12 reversed — see "Demotions reversed (2026-07-28, provenance re-audit)" |

Closing them did **not** produce a clean bill. The re-audit for #8 found a live
disclosure bug rather than a bookkeeping error, and PR-C leaves three named
items to the ceremony: `stage_page_revision_card` is still ungated, the page
write fence is unbuilt, and page-map hiding is unresolved as a graph
transformation. Those are listed under "What PR-C does not do" in its own
document, and the ceremony is not safe to run until they are answered.

On #2: `load_state` returns `KnowledgeState::default()` on any read error
(`knowledge.rs:573`) and `parse_state` falls back to `unwrap_or_default()` on
malformed JSON (`:630`). Either yields an empty page map, so the invariant
returns `Ok(0)` and reports success while every `.md` file stays on disk — and
`wenlan pages` enumerates that directory independently of `state.json`. Since
state saves truncate before writing, a crash mid-save is a realistic way to
reach it.

### Generation 0 is inert in effect, not in every observable

Worth stating because the branch was described as changing nothing. The guard
does not consult the generation, so from this branch onward a request carrying
`x-wenlan-reader-intent` gets an audit row, and can get a 403 on a
`MarkerShape::None` route — headers that were ignored before. Migration 101 also
creates its table and advances `user_version` on first start. No caller that
does not send the new headers sees any change, which is the property that
matters, but "nothing changes" was too strong.
