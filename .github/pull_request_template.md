## What this PR does
<!-- 1-2 sentences -->

Built by: <!-- Terra, Muse, or "Claude, <why neither of them>" -->

## How to test
<!-- Steps to verify the change works -->

## Intent served
<!-- Which promise in docs/ux/spec.md ("Wenlan on one page") and which product intent line(s) this serves, by id from scripts/product_check.py LINES
(every-tool, spreads, newest-wins, asks-rarely, layer-who, your-words, project, team-reach, team-lock,
keys, memory-private, confirm-in-tool, first-day, real-answers, page-catches-up, weak-source, page-back, team-page, opens-again, ways-out), or "none" for internal work. The nightly check
reports each line; a line this PR breaks shows there.
For something a person will notice, add one to four lines of what they will be able to do, written before the work.
For a change to a screen, its words, the CLI, an AI tool or a skill also name the requirement in docs/ux/spec.md and the check that proves it:
  Spec: `UX-AREA-0`, checked by `ux_area_0_what_it_shows`
No requirement covers it? Write it in docs/ux/spec.md in this PR. Only if nobody can see a change: "Spec: none, why". -->

## Person and agent
<!-- For a change to a screen, the CLI, an AI tool or a skill (docs/DESIGN.md, "Person and agent"); otherwise "none".
Each question, field or button this adds for a person, one line each, with the file and one reason:
  - `BackupCard.tsx`: OK before a backup is deleted for good (permission)
Reasons: intent, judge, permission, look (open, search, filter or undo), or moved (the same step was elsewhere before).
For an AI tool or skill also: "Agent: what it gets in one call, and what it records untold". Nothing new to ask? Say so. -->

## How verified
<!-- How you know it works, as a person would use it: the journey or screen you ran and what it showed
(`scripts/product-check.sh --fresh` covers rules, skills, sync and keys). "None" is a fine answer; say why. -->

## Independent review
<!-- Before you enqueue. One reviewer that did not write the change reads the commit that will land, and
writes the last line here itself: never you. The merge queue turns the PR away without it, or when it names an
older commit than the one landing:
  - Reviewed by: Muse, which wrote none of this, at <commit>: nothing open
A review with findings gets its own line; the last look goes below it. -->

## Real use
<!-- Filled in AFTER the merge; leave it empty until then. docs/how-we-check.md, "After the merge". Work is not done
while `python3 scripts/real_use.py <this PR>` says it isn't. One line for each place the change reaches:
  - Claude Code: passed, v0.24.8, <what you said or did, and what came back>
  - Claude desktop app: could not try, <why>
  - Codex: not yet
  - Checked by: <who, not the builder>: `UX-AREA-0` kept, goal kept
Places: Claude Code, Claude desktop app, Codex, ChatGPT desktop app, Wenlan CLI, Wenlan web, Wenlan app.
Results: passed, failed, not yet, could not try, not needed. Tried together with another PR: "- Same try as: #2201" and its own
Checked by. Nothing to try: "- Nobody sees this: <why>". -->

## Overlaps checked
<!-- PRs merged since you branched that touched the same files:
git log --oneline $(git merge-base origin/main HEAD)..origin/main -- $(git diff --name-only origin/main...HEAD)
For each one, say in a line whether its intent still holds after your change. "None" is fine.
Open PRs touching the same files: `python3 scripts/pr_open_overlaps.py`; CI requires each older one named as #number
(docs/ux/spec.md counts when both change the same requirement).
A fix also looks for every other place with the same cause, and CI asks for the line:
  - Same cause: searched <what>; also in <each place, or none>; <fixed here, or why not>
The reviewer searches again in their own way. -->

## Checklist
- [ ] Tests pass (`cargo test --workspace`)
- [ ] `cargo clippy` and `cargo fmt` pass
- [ ] New files use the appropriate SPDX header for their package, even if nearby legacy files have not been normalized yet
- [ ] No secrets or credentials committed
