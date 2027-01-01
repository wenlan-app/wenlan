# One set of rules and skills

**Story:** [`rule-once`](../ux/spec.md#wenlan-on-one-page). You tell one AI tool how to work, and the
others have it. **Promises:** `set-once`, `by-itself`, `go-back`.

## What must be true

1. A rule you add, or a skill you add or change, in one tool reaches your other
   connected tools, with nothing pressed. Taking a skill out of one tool by hand
   leaves the others alone.
2. When two tools hold different versions of a skill, the newest wins. You are
   told once, with Undo. Changing or deleting a shared rule line by hand asks
   once: every tool, or only this one?
3. Rules come only from your own words. Each one says who set it.
4. A project's own rules stay in that project. A tool you set to keep its own
   version keeps it.
5. The same rule or skill is held once, however many tools have it.
6. A key is never copied between tools.
7. A change to a rule or skill you already have that could run a command, or
   hides text, waits for your yes.
8. A yes is given in the AI tool's chat, and that is the only step, apart from the
   exceptions proposed in `UX-CHAT-26`. The question shows its yes and no
   together, and the result is told once.

Requirements in full: [UX-SKILL](../ux/spec.md#ai-tools-follow-how-you-work),
[UX-CHAT-26 to 28](../ux/spec.md#while-you-chat-in-your-own-ai-tool).

## Examples

| # | When | Then | Checked by |
|---|---|---|---|
| 1 | You add a rule line in Claude Code | The same line is in the other tools' files soon after | nightly `spreads` |
| 2 | You change that line in Claude Code | One question shows the new line and asks which tools it is for; until you answer, the others keep the old one | nightly `spreads` |
| 3 | You undo a rule line that was shared | The shared rules are exactly as before | test `ux_skill_10_undo_of_a_shared_line_is_byte_exact` |
| 4 | You add a skill in one tool | Every other tool has it | nightly `spreads` |
| 5 | Codex and then Claude Code save different versions of a skill | Claude Code's goes everywhere, and Undo gives back the text before both | test `ux_skill_50_two_tools_with_different_text_the_newest_wins` |
| 6 | The newest version of that skill runs a command | It waits for your yes, and nothing is sent | test `ux_skill_50_a_newest_that_runs_a_command_stays_a_question` |
| 7 | A copy of a skill in one tool becomes newer than the others | The others catch up by themselves | nightly `newest-wins` |
| 8 | You delete a shared skill from one tool by hand | It stays out of that tool, the others keep it, and you can put it back | test `ux_skill_46_a_shared_skill_removed_by_hand_from_one_tool_is_left_out_there` |
| 9 | An AI tool sends the same skill twice, or under two names | It is held once | nightly `asks-rarely` |
| 10 | A project has its own rule | It applies in that project's folder only | nightly `project` |
| 11 | You look at your rules and skills | Each says who set it, and no rule comes from an AI's own page | nightly `layer-who`, nightly `your-words` |
| 12 | A server's settings hold a key | The key stays in that tool, and only references are shared | test `ux_skill_27_rulesync_share_leaves_literal_keys_on_yes_and_shares_references`, nightly `keys` |
| 13 | An AI tool proposes a rule change and a skill that both must wait, the skill longer than its question box, and you say yes to both in the chat | Both are in every tool; you ran no command and opened nothing in Wenlan (`UX-CHAT-26`) | Not checked |
| 14 | A question comes up and you press the button that stands out | It does what the question says it does; in a terminal, Enter leaves the change waiting (`UX-CHAT-27`) | Not checked |

## Where it falls short today

- Examples 13 and 14: a skill, a long rule change and most rule files still wait
  in Wenlan, and the question starts on "Not now" with the yes in a closed list.
- When two tools already had different skills under the same name, Wenlan leaves
  both and you choose. The newest does not win there.
- A new skill you put in one tool yourself goes to the others even if it holds a
  script.
- Example 11: the nightly check can show that a line has no mark of being yours,
  not that it is not yours. Older lines have no mark.
- Wenlan delivers a rule. It cannot make an AI follow it, and no check measures
  how often one does.

## Left out

A shop for skills, sharing a server whose settings hold a key, and named agents.
Team rules have their own checks (`team-reach`, `team-lock`) and get their page
when the team comes first.
