# Stays right by itself

**Story:** [`changed-decision`](../ux/spec.md#wenlan-on-one-page). You change
your mind once, in any AI tool. **Promises:** `pages-current`, `remembers`,
`go-back`.

## What must be true

1. Every tool gives the new answer, and none gives the old one as current.
2. Pages that state the old answer change by themselves. Only the sentences the
   decision contradicts change; the rest stays letter for letter.
3. Until a page has caught up, it says it is out of date.
4. Your own sentences and locked pages never change without your yes.
5. Only a decision you settled counts. An idea changes nothing.
6. Every change can be put back, and stays back.

Rules in full: [UX-HAND-7, UX-WHO-2, UX-WHO-12 and UX-FIND-10](../ux/spec.md).

## Examples

The old decision is "The banner says the living library." The new one is "The
banner says one brain for you."

| # | When | Then | Checked by |
|---|---|---|---|
| 1 | Codex replaces a decision Claude Code saved | Both tools find the new one, neither finds the old one | nightly `memory-private` |
| 2 | An AI-written page cites the old decision | Its banner sentence gives the new answer, and nothing else moves | test `ux_hand_7_a_replaced_decision_changes_only_the_sentence_it_contradicts` |
| 3 | The same page, before it has caught up | The page is marked as out of date | nightly `page-catches-up` |
| 4 | An AI tool looks up that page meanwhile | The answer gives the page's day and says it waits for an update | test `ux_find_10_a_hit_says_its_day_and_whether_the_page_waits` |
| 5 | You say yes to a decision that replaces nothing, and a close page states the old answer | That page is fixed too | test `ux_hand_7_only_a_settled_decision_reaches_the_pages_close_to_it` |
| 6 | "Maybe the banner says one brain" is saved, and you did not say yes | No page changes | test `ux_hand_7_a_stuck_page_catches_up_with_a_decision_it_never_cited` |
| 7 | You wrote the banner sentence yourself | It stays, with one suggestion under it | test `an_accepted_suggestion_that_was_undone_is_not_made_again` |
| 8 | The page is locked | It stays, with one suggestion under it | test `ux_hand_7_a_locked_page_only_gets_a_suggestion` |
| 9 | The new decision still waits for your OK | No page changes until you give it | test `ux_hand_7_a_replacement_waiting_for_an_ok_changes_no_page_until_then` |
| 10 | You put the old text back | It is back exactly, and the same decision does not change it again | test `ux_hand_7_a_change_that_was_undone_is_not_made_again` |
| 11 | You settle a new banner on claude.ai, then take it back | It is saved without asking; after you take it back, the old one counts again | test `ux_who_12_an_unasked_save_is_a_settled_decision_and_can_be_taken_back` |

## Where it falls short today

- Example 2 has a scripted stand-in for the AI in its test. With a real AI it
  was tried by hand on a copy of a real library, not every night.
- A page that never cited the old decision is found only when it is among the
  three closest in the same Space.
- Example 11 has not been tried on the live claude.ai connection.
- With background AI off, pages are marked but wait until you ask an AI tool to
  update them.

## Left out

Rewriting whole pages, a new screen, a review queue, and pages a team shares.
