# Refresh pages from changed evidence

Use this when sources, memories, or cited code made pages stale, or when new
material was attached to a page. Use a current `steep(action="list", space=...)`
worklist for the operation's scope. If the caller has none, or captures or
replacements since that list could have added stale pages, list again first.
Pages this run attached sources to need no new list: claim them by `page_id`.
For explicit reshaping, retain its requested accessible
scope and relevance/exclusion filter rather than silently reverting to a
current-project default or processing unrelated waiting pages. Process
at most ten pages per run, newest first. Skip leased pages and report pages
marked `needs_you` with their reason.

When the request covers the whole library (the check does), first call
`steep(action="check")`, answer the question it returns, and call it
again with that `token` and your answer as `content`, until nothing is left.
Wenlan then changes only the sentences you named. Report those pages with the
way back it gives you, and list again: what is left needs the steps below. If it
says the person turned this off, skip it and go on.

For each page, call `steep(action="claim", page_id=...)`. A refusal means
another run took it or its state changed; skip it. The claim provides current
sources, a token, and a plan. Never use `write_page` on a claimed page; only
the token-based `steep` actions may commit or release it.

- `plan="needs_you"`: make no change; report the claim's note.
- `plan="judge"`: give each code check to a smaller helper, using its
  `judge_instructions` and prompt verbatim. Submit the replies unchanged with
  `steep(action="judge", token=..., answers=...)`. If no smaller helper is
  available, release the claim. Never judge code impact with the main model.
  If the result remains stale, claim the page again for refresh.
- `stale_reason="source_check"` (also `plan="judge"`): the page is not out of
  date; nobody has checked its new sentences against their sources yet. Give
  each check to a smaller helper the same way. The first ones are test
  questions. Where a later reply says `backed` false, read that check yourself
  and answer the second question in the claim's note; submit it as one more
  answer with the same `n`. Don't rewrite the page.
- `stale_reason="source_updated"`: compare the page with its numbered
  surviving sources. A smaller helper may judge whether every sentence still
  matches; if none is available, judge it yourself. If the page still matches,
  call `still_accurate`. Otherwise change only the sentences a source now
  contradicts and keep every other sentence word for word.
- `stale_reason="source_removed"`: rewrite to remove claims supported only
  by removed sources.
- `stale_reason="code_changed"`: inspect the current code and the claim's
  change details. If the page remains accurate, call `still_accurate`; if not,
  update only what conflicts and stop relying on deleted files. Code is not a
  numbered memory source, so don't attach `[n]` citations to code-only claims.
- `stale_reason="basis_changed"`: a page this one follows changed. The
  claim's `bases` show each followed page now (`content`) and, when it
  changed, what this page last agreed with (`before`). Change only the
  sentences that no longer agree with it and keep the rest as it is. A
  sentence taken from a followed page needs no `[n]`. If the page still
  agrees, call `still_accurate`.
- Newly attached sources: integrate them with the page's existing content
  and citations.

For a rewrite, use the main model and only the claim's numbered sources. Keep
the title, language and headings. Cite every factual sentence as `[n]`. Keep
the page's own authored lines verbatim when `plan="review_card"` identifies
them. Preserve a Mermaid diagram unless its content changed; fix invalid
diagrams reported in `warnings`. A page that follows other pages keeps
what they say; a locked one gets `plan="review_card"`.

Commit with `steep(action="commit", token=..., content=..., left_out=[...])`.
`left_out` names each sentence you take off the page or replace with a new one,
as the page has it, `why`, and a `quote` that shows it, copied word for word:
`no_longer_true` with the source's words that say otherwise, `said_elsewhere` or
`repeated` with the page's sentence that says it, or `source_gone` without one.
A sentence no source mentions stays: silence isn't "no longer true", and one the
page already says twice stays twice. The claim's note names each sentence, list
item or line of code no source says any more: use the source's words if it still
says it, or take it off with `source_gone`, and a heading left empty with it. A sentence that stays with a word changed isn't left out. When a value
changes, change it everywhere the page says it of the same thing.
Each kind of refusal (citations, sentences left out unsaid, sentences no source
says any more, a value left in another place) may be fixed and retried once with
the same token; otherwise release it. On a version
conflict, reclaim once and redo the judgment. A `review_card` result means the
saved page did not change; report it as pending. `warnings` names any sentence
of the person's that the page kept. Report what the answer says was saved; don't
read the page again. Do not bypass a review lock or the background job's claim.

If this run rewrote a page, call `steep(action="list", space=...)` once at its
end: a page that builds on a rewritten one may now wait too. Handle it within
the run's ten pages, or report it as left waiting.

Report updated page titles, pending review cards, pages left waiting, harmless
code changes checked, and each `needs_you` reason. The run is bounded to ten
pages; say another steep pass continues any remaining work.
