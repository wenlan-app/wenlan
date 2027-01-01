# Stays right by itself

**Story:** [`changed-decision`](../ux/spec.md#wenlan-on-one-page). You change
your mind once, in any AI tool. **Promises:** `pages-current`, `remembers`,
`go-back`.

## What must be true

1. Every tool gives the new answer, and none gives the old one as current.
2. Pages that state the old answer change by themselves. When a newer decision
   replaces an old one, only the sentences it contradicts change; the rest
   stays letter for letter. No sentence is deleted.
3. Until a page that cites the old decision has caught up, it says it is out of
   date.
4. Your own sentences and locked pages never change without your yes.
5. Only a settled decision counts: one that replaced an earlier one, or one you
   said yes to. An idea changes nothing.
6. Every change can be put back, and the same decision does not make it again.

Requirements in full: [UX-HAND-7, UX-HAND-9, UX-HAND-12, UX-WHO-2, UX-WHO-12 and UX-FIND-10](../ux/spec.md).

## Examples

The old decision is "The banner says the living library." The new one is "The
banner says one brain for you."

| # | When | Then | Checked by |
|---|---|---|---|
| 1 | Codex replaces a decision Claude Code saved | Both tools find the new one, neither finds the old one | nightly `memory-private` |
| 2 | An AI-written page cites the old decision | Its banner sentence gives the new answer, and nothing else moves | test `ux_hand_7_a_replaced_decision_changes_only_the_sentence_it_contradicts` |
| 3 | The same page, before it has caught up | The page is marked as out of date, or already updated | nightly `page-catches-up` |
| 4 | An AI tool looks up that page meanwhile | The answer gives the page's day and says it waits for an update | nightly `page-catches-up` |
| 5 | You say yes to a decision that replaces nothing, and a close page states the old answer | That page is fixed too | test `ux_hand_7_only_a_settled_decision_reaches_the_pages_close_to_it` |
| 6 | "Maybe the banner says one brain" is saved, and you did not say yes | No page changes | test `ux_hand_7_only_a_settled_decision_reaches_the_pages_close_to_it` |
| 7 | You wrote the banner sentence yourself | It stays, with one suggestion under it | test `an_accepted_suggestion_that_was_undone_is_not_made_again` |
| 8 | The page is locked | It stays, with one suggestion under it | test `ux_hand_7_a_locked_page_only_gets_a_suggestion` |
| 9 | The new decision still waits for your OK | No page changes until you give it | test `ux_hand_7_a_replacement_waiting_for_an_ok_changes_no_page_until_then` |
| 10 | You put the old text back | It is back exactly, and the same decision does not change it again | test `ux_hand_7_a_change_that_was_undone_is_not_made_again` |
| 11 | You settle a new banner on claude.ai, then take it back | It is saved without asking; after you take it back, the old one counts again | test `ux_who_12_an_unasked_save_is_a_settled_decision_and_can_be_taken_back` |
| 12 | An AI tool looks up a page whose suggestion waits for you | The answer says the page waits, and reading it names the old sentence | test `ux_find_10_a_page_waits_until_its_suggestion_is_answered` |
| 13 | Background AI is off, and you settle the new banner | During your next longer request in Claude Code or Codex, that conversation says which sentence is wrong; Wenlan changes only that one | test `ux_hand_9_a_conversation_corrects_only_what_a_decision_contradicts` |
| 14 | The AI says to drop a sentence, or cannot quote what the decision says otherwise | The page stays as it is | test `ux_hand_7_a_sentence_no_decision_contradicts_is_never_deleted_or_changed` |
| 15 | Automatic Steep uses a model on your computer | It changes no sentence; the page waits, marked, until you run Steep in an AI tool or let chats correct pages | test `ux_hand_7_a_model_not_seen_to_tell_them_apart_changes_no_sentence` |
| 16 | A new memory joins a page | The page gains a short passage; nothing it said before changes | test `ux_hand_12_a_new_memory_only_adds_text_and_every_citation_keeps_its_source` |
| 17 | An open question is saved about something you settled | The settled decision still counts, in every tool | test `ux_chat_5_a_nights_reading_keeps_what_the_work_settled` |

## Where it falls short today

- The old answer goes away only when the AI tool says which decision the new one
  replaces. If it does not, both can come back. The nightly check always says it.
- Example 2 has a scripted stand-in for the AI in its test. With a real AI it
  was tried by hand on a copy of a real library, not every night.
- A page that never cited the old decision is not marked while it waits. It is
  found when it is among the three closest in the same Space, or when a session
  read it that day.
- A team member's connection does not show that a page waits for an update.
- Example 11 has not been tried on the live claude.ai connection.
- While a suggestion waits on your own sentence or a locked page, a lookup says
  so, but the page list and page search do not. A waiting rewrite of a whole
  locked page is not marked anywhere.
- A page that also builds on other pages, or whose other sources were edited or
  added, is refreshed whole instead of sentence by sentence.
- Example 13 was tried in real Claude Code conversations, not in a Codex one.
- With background AI off, a page waits, marked, for your next Claude Code or
  Codex conversation. With neither tool, it waits until you ask an AI tool.
- With background AI on and a model that is not Claude chosen for pages, a page
  that cites the old decision waits, marked, until you run Steep in an AI
  tool or turn on Let chats correct pages. A
  page that never cited it is not checked.
- When a decision replaces one the page cites, only the sentences it contradicts
  change. Anything else the new decision says is not added to the page.
- A sentence that is simply no longer true, with nothing said in its place, stays
  until you or an AI tool you ask takes it out. A page that cites the old decision stays marked as out of date.

## Left out

Rewriting whole pages, a new screen, a review queue, and pages a team shares.
