# Pages you can trust

**Stories:** [`changed-decision`, `undo`](../ux/spec.md#wenlan-on-one-page). You open a page an AI wrote
and can rely on it. **Promises:** `weak-marked`, `go-back`. Keeping up with
change is on its own page: [Stays right by itself](stays-right.md).

## What must be true

1. A page is about one thing, and says only what its sources say.
2. Every cited sentence opens to its source, and one its source does not
   support is marked.
3. You can see which tool wrote each sentence, and which are yours.
4. AI does not change your own sentences or a locked page without your yes, and
   cannot delete a page you wrote or edited.
5. Every earlier version comes back exactly, with its sources, except one you
   have deleted or forgotten since.
6. A page that looks odd is named, with the reason.

Requirements in full: [UX-WHO-1 to 10, UX-CHAT-26 to 28, UX-HIST and UX-MEM-13](../ux/spec.md).

## Examples

| # | When | Then | Checked by |
|---|---|---|---|
| 1 | Two notes about bread timing and one about a bicycle wait to become a page | The page is about bread; the bicycle note keeps waiting | test `an_item_about_something_else_is_left_out_and_keeps_waiting` |
| 2 | The AI pads two short notes into a long page | It is sent back once, and the shorter text is saved | test `ux_mem_13_a_padded_text_is_sent_back_once_and_the_fixed_one_is_saved` |
| 3 | A sentence is backed by its first source; the second is about something else | The first is shown as checked, the second is marked | test `ux_who_5_a_weak_source_cited_beside_a_strong_one_is_not_verified` |
| 4 | A sentence says the opposite of its source, in the same words, and Steep has run | It is marked | nightly `weak-source` |
| 5 | An AI tool writes a page none of whose cited sentences its sources back | Nothing is saved, and the tool is told why | test `an_agent_write_whose_citations_its_sources_do_not_back_writes_nothing` |
| 6 | Codex made the page and Claude Code changed one sentence, then you changed another | Each sentence names its writer; yours names no tool | test `ux_who_9_each_ai_sentence_names_the_tool_that_last_wrote_it` |
| 7 | An AI tool spoils a page, and you put the earlier version back | The change is named, and the text and source are back | nightly `page-back` |
| 8 | You restore a version that cites a memory you have since forgotten | The other sources come back; the forgotten one does not | test `restoring_from_an_ai_tool_brings_back_links_but_not_a_forgotten_source` |
| 9 | You ask an AI tool to change a page you locked | The change waits for your yes | test `ux_who_2_a_person_asked_write_to_a_locked_page_still_waits_as_a_card` |
| 10 | An AI tool tries to delete a page you wrote or edited | It is refused, and the page stays | test `ux_who_2_an_ai_cannot_archive_or_delete_a_page_the_person_edited` |
| 11 | A page is cut off, or its title says nothing | It is listed as one to look at, with the reason | test `ids_a_cut_end_and_a_title_that_says_nothing_are_found`, test `odd_pages_are_named_with_their_reasons_and_a_clean_library_says_nothing` |
| 12 | Background AI is on, two related notes wait, and the computer is idle for ten minutes | The background writes one page that cites both | nightly `background-page` |
| 13 | You ask an AI tool for two changes to a page you locked, and say yes in the chat | The question lists both, each on its own line; your yes is the only step, and both are on the page (`UX-CHAT-26`, `UX-CHAT-27`) | Not checked |
| 14 | An AI tool has changed a page, and you look at the chat | The result is there once, with one link, and the link opens that page (`UX-CHAT-28`) | Not checked |

## Where it falls short today

- Example 13: a change to a locked page waits on the page in Wenlan.
- Example 14: the result is told twice, with two links, and in the Claude app the
  card's link opens nothing.
- Example 4 holds once Steep has run: until an AI tool has read the source, such
  a sentence says "source not checked yet". The nightly check answers as a
  careful reader would, so it does not show how well a real AI reads. Pages
  last written before this reading existed wait until you press Recheck.
- Examples 1 and 2 use a scripted stand-in for the AI in their tests. With a real
  AI, new pages were read by hand on a copy of a real library, not every night.
- Odd pages are listed in the terminal and to AI tools, not in the app.

## Left out

Proof that a sentence is true: Wenlan says whether the source supports it. New
editing features.
