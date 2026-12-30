# Turn new material into reusable knowledge

Use this when imported or saved material is not yet represented by a page, or
when new findings should be attached to an existing page. The calling steep
workflow supplies the resolved Space and session. Its initial `list` result
already established `new_total > 0`; do not repeat that call.

Work new material before refreshing pages, so attached sources can be handled
with their page. For an explicit goal, retain its relevance filter and
exclusions: leave unrelated groups alone even in the same Space.

1. Call `steep(action="new", limit=110, space=...)` once, unless you just
   did. Use the returned
   IDs, titles, snippets and existing `page_titles` to group material by a
   real topic. Do not fetch another page of results. Leave items out when
   there is not enough support for a coherent page; one long source can stand
   alone. For now only saved decisions are added to a page that exists: leave
   anything else about such a page's subject on the list, and make no second
   page of it. Decisions may use an existing page's title when they belong
   there, and one short decision may be claimed alone only that way: with the
   exact title of the page it belongs to as its topic. If no returned title fits it, look its
   subject up once with `recall`: the list holds only the newest titles. Read that page, then attach the item or
   release the claim; skip steps 3 and 4 for it. One source stands alone only from 800
   characters. When nothing fits, read no pages: release the
   list as said below and report that the material waits for more.
2. Claim at most eight useful groups with `claim_new`, each using its exact
   source IDs and topic title. Make all claims together. Skip a refused claim.
   Claims reserve their source items; only use tokens returned by your own
   calls.
3. When a claim requests enrichment tasks, use a smaller helper if available.
   Give it only the token and task instructions; it fetches its own work and
   submits the answers through `steep(action="organize_tasks")` and
   `steep(action="organize")`. These are internal enrichment actions on the
   existing `steep` tool, not separate user workflows. Do not pass source
   text or helper answers through the main agent. If you were told to
   work without helpers, process those tasks yourself and do not mention it.
   If no smaller helper can run, do the same and report the fallback.
4. For each completed claim, call `steep(action="links", token=...)` just
   before deciding whether to write. If `existing_page` is set, it was found
   by its name alone: read it with `read_page`. Call `steep(action="attach",
   token=...)` only if every source is a saved decision about that page's
   subject, not just the same project or product, and the page is within the
   goal's allowed scope; anything else about its subject you release; the added sources make it eligible for refresh. If only some
   sources are about it, release the claim and claim the two groups apart.
   Otherwise write one page with the main model using only the claimed
   sources. Cite every factual sentence with its numbered source (`[1]`),
   and add only returned, relevant `link_targets` as `[[Title]]`. Keep the
   page in the claim's Space. Call `steep(action="write", token=...,
   title=..., content=...)`. On citation refusal, fix the cited sentences
   and retry once; if still refused or sources do not cohere, release your
   claim.

When you are done with the new material, also when nothing fit, call
`steep(action="release", token=<the token the list came with>)` once: until
then another run starts for what you left. If it answers `pages_changed`, a
page was made since: read `new` once more and release that list's
token, if it has one.

Never let a helper write a page. Do not write a page for a claim's sources
through `write_page`; the claim's `write` or `attach` action is the guarded
write path. Respect existing page identity and don't create a duplicate when
the claim identifies a matching page.

If you were told to work without helpers, stop here: a page that got sources
waits for the next steep. Otherwise, when an `attach` or a `write` answers
`attached` or `merged`, that page took only the sources, not a new text, and
now waits for a rewrite. Load
[refresh-pages.md](refresh-pages.md) even when the initial `total` was zero,
and claim each such page by the `page_id` in the answer, once, after the last
group that goes into it, without listing again. Keep the goal's scope
and shared run budget when present. Report new pages by title and attached source
counts. If material remains, say how much is waiting and that another steep
pass continues it. The current run is bounded to eight new groups.
