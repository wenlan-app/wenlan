# Citations and evidence-driven updates

[English](citation-checks.md) · [繁體中文](citation-checks.zh-Hant.md) · [Steep guide](steep.md)

Wenlan tracks page dependencies and checks numbered citations in generated drafts. These are separate mechanisms: dependencies identify pages affected by changed evidence; citation checks look at whether a cited source says what the sentence says.

## What is recorded

A page retains its supporting source and memory references. Each processed citation occurrence records its marker, source kind and locator, word score, status (`verified`, `unverified` or `unevaluated`), and `sentence` or `paragraph` scope. A marker reused in two places can have different results.

A tracked source change marks dependent pages stale, advances their source revision, and clears old citation results. Refresh and annotation writes use version/revision checks to avoid applying results computed for an outdated page or evidence state. This page-level revision tracking is not a separately versioned evidence ledger for every factual claim.

## The two checks

**When a page is written**, a quick word comparison (below) decides whether the draft is kept. It cannot tell a sentence from its opposite, so passing it never shows a sentence as checked: the sentence says "source not checked yet". A sentence that does not even share its source's words says "not confirmed by its source".

**In the background**, when the on-device model is set up and background AI is on, a model reads the source of each waiting sentence, splits the sentence into facts, and copies the source's own words for each. Wenlan then looks those words up in the source. Only when every fact has words that are really there does the sentence say "source checked" (`verified`); otherwise it says "not confirmed by its source" (`unverified`). A model that gets a set of test sentences wrong, such as a sentence and its opposite, checks nothing. "Ask AI to recheck" under Info does the same for one sentence at once. Without an on-device model, sentences stay "not checked yet".

## What the word comparison does

1. Normalize numbered markers and remove markers outside the supplied source list.
2. Compare each cited sentence with its sources. The threshold is **0.5**. For short notes, Wenlan checks word overlap in both directions. For a long passage, it checks how much of the claim the passage covers.
3. If the sentence falls short, retry its enclosing paragraph and record that broader scope. Each citation gets its own score. A source must support the claim on its own or help the group reach the threshold.
4. When Wenlan refreshes a page from numbered sources or adds a new memory to it, at least one citation must pass and passes must equal or outnumber failures. Otherwise Wenlan keeps the saved page unchanged. A refresh based only on other pages has no numbered sources to check.

When an agent uses `write_page` with numbered citations, Wenlan can check later parts of a long saved memory. Rechecking a sentence uses the same search. It uses one continuous passage of up to **800 characters** per memory. Citing a specific chunk limits the search to that chunk. Citing the same memory twice cannot combine distant passages.

A passing refresh still follows the [page ownership and review rules](steep.md#automatic-update-or-review). The gate is not a requirement on every manual or explicit agent edit.

## What it does not prove

- `verified` means a model found the words in the source that state each fact. It does not prove that the source is true or that several sources agree, and a model can still be wrong.
- `unverified` means the check did not find such words. The sentence may still be right: the check is strict on purpose.
- For a long source the model reads the part closest to the sentence, up to 6,000 characters shared by the sources it cites.
- Statements without citation markers are outside this check. Paragraph-level support is broader than support for the individual sentence.
- Sentence splitting uses `.`, `!`, or `?` followed by whitespace; token filtering uses English stopwords. The word comparison's scope and scores need not behave equally across languages.
- The refresh synthesis path currently supplies up to **800 characters per source**. The word comparison uses those supplied snippets, not the complete original document or an independent web search.
- External changes must first be read into Wenlan. A recent page timestamp alone does not establish that its evidence is current.

Use citations to inspect the original support and history to inspect changes. Treat automated check status as an inspection aid, not a guarantee of correctness.

Implementation: [reading the source](../crates/wenlan-core/src/source_check.rs), [citation records and scoring](../crates/wenlan-core/src/citations.rs), [synthesis gate](../crates/wenlan-core/src/synthesis/distill.rs), [page growth checks](../crates/wenlan-core/src/post_ingest.rs), [dependency invalidation](../crates/wenlan-core/src/db.rs), [canonical page updates](../crates/wenlan-core/src/post_write/page_update.rs).
