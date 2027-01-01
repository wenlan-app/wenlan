# It remembers, and finds it again

**Stories:** [`two-tools`, `only-decided`](../ux/spec.md#wenlan-on-one-page). What you settled in one AI
tool is there in the next, and an idea you dropped is not. **Promises:**
`tell-one`, `remembers`, `go-back`.

## What must be true

1. A decision saved from one tool is found by another, asked in other words.
2. The answer is the latest one, with its day and where it came from.
3. An idea is never given as decided.
4. When two tools remember something differently, no tool is given either as
   settled until it is decided.
5. What you say is wrong leaves every tool's answers, and can be brought back.
6. A project's facts stay in that project, and nothing private reaches a team.
7. When nothing is found, the answer says so, and says where else to look.

Requirements in full: [UX-MEM, UX-FIND, UX-CHAT and UX-WHO-6 and 7](../ux/spec.md).

## Examples

| # | When | Then | Checked by |
|---|---|---|---|
| 1 | You settle something in Claude Code, and ask Codex | Codex finds it | nightly `memory-private` |
| 2 | Codex corrects it | Both tools find the correction, and neither the old one | nightly `memory-private` |
| 3 | You ask one of your own questions, in your own words | The right memory or page is among the first three | nightly `real-answers` |
| 4 | You wonder aloud about a yearly plan, then drop it | A week later, no tool calls it decided | Not checked |
| 5 | You settle something on this computer, and ask on your other one | It is found there, once library sync is on | Not checked |
| 6 | Codex's notes disagree with a saved memory | You can find it and see why it waits; no AI tool's search returns it | test `ux_mem_7_the_persons_search_finds_held_memories_and_ai_tools_never_do` |
| 7 | You tell one tool a memory is wrong | No search returns it, and Restore brings it back | test `ux_who_7_forget_keeps_the_rows_and_restore_brings_the_memory_back` |
| 8 | You open a memory | It shows the lines of the conversation it came from | test `ux_who_6_a_memory_opens_to_the_lines_it_was_said_in` |
| 9 | An AI tool looks something up | Each result says its day, and whether a page waits for an update | test `ux_find_10_a_hit_says_its_day_and_whether_the_page_waits` |
| 10 | You work in one project | Facts from another project are not added to your question | test `ux_mem_8_facts_come_from_the_projects_space_only_and_never_held_or_forgotten` |
| 11 | A search in one Space finds nothing, but another Space matches | It says zero results and names the other Space | test `ux_chat_9_a_zero_result_recall_says_when_other_spaces_match` |

## Where it falls short today

- Example 2 holds only when the AI tool says which decision the new one
  replaces. If it does not, both can come back. The nightly check always says it.
- Example 3 uses a private list of questions, so it runs only on the
  maintainer's computer. Its score stays on the private page.
- Examples 4 and 5 have no check yet.
- Whether an AI tool saves a decision at all is the tool's choice. The nightly
  check saves it directly, so a tool that never saves would not be noticed.
- Search by meaning works in English only; other languages match by words.

## Left out

Remembering everything you say, a memory for each AI tool, and scoring how sure
Wenlan is.
