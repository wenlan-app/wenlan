# The first day

**Story:** [`first-day`](../ux/spec.md#wenlan-on-one-page). One command, then you go back to chatting.
**Promises:** `tell-one`, `set-once`, `by-itself`.

## What must be true

1. One command sets Wenlan up and connects the AI tools it finds.
2. What Claude Code and Codex already remembered, and the rules you gave each
   tool, are in the others, with nothing switched on.
3. One line says what came in, with Undo. Taking one tool back leaves the
   others alone, and does not lose what you changed since.
4. No question waits for you.
5. Passwords and personal details stay out.
6. A library that breaks can be brought back.

Requirements in full: [UX-MEM-9 and 14, UX-SKILL-56, UX-CLI-22](../ux/spec.md).

## Examples

| # | When | Then | Checked by |
|---|---|---|---|
| 1 | You run the setup command | Each tool it found is connected and has the shared rules and skills | nightly `every-tool` |
| 2 | Claude Code already remembered something | Codex finds it, with nothing switched on | nightly `first-day` |
| 3 | No background AI is on | The next longer Claude Code or Codex conversation reads the notes; one holding a secret is never shown to it | test `ux_mem_14_a_conversation_reads_the_notes_with_no_background_ai` |
| 4 | Background AI can run | Reading starts by itself, and you are told once, in the first place you look | test `ux_mem_9_following_starts_by_itself_and_the_person_is_told_once_across_surfaces` |
| 5 | You take back what came from Codex | Only that goes, except what you edited; Claude Code's stays | test `ux_mem_9_undo_for_one_tool_leaves_the_others_followed` |
| 6 | You take it all back, then turn it on again | What you forgot or edited stays as you left it | test `ux_mem_9_undo_all_then_turning_on_again_keeps_what_the_person_forgot_or_edited` |
| 7 | Claude Code had rules of its own | The ones that fit every tool are shared, and Undo makes them Claude Code's again | test `ux_skill_56_first_bring_in_shares_portable_claude_rules_and_undo_keeps_them_claude_only` |
| 8 | Setup is done | Nothing waits for your answer | nightly `asks-rarely` |
| 9 | The library is damaged | Yesterday's backup brings it back whole, and that can be undone too | test `ux_cli_22_a_damaged_library_comes_back_whole_and_the_restore_can_be_undone` |

## Where it falls short today

- Example 2: on a new install the notes wait for the next longer Claude Code or Codex
  conversation, which reads at most three questions' worth. The nightly check sees
  that the note is offered. No real conversation is tried.
- The nightly check starts with Wenlan already downloaded. The download is tried
  only when someone starts that check after a release.
- No check watches a person do it. What they find confusing is not known.

## Left out

A tour, sample pages, and an account. [Signing in](sign-in.md), once it is open,
turns on syncing and stays optional.
