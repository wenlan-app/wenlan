# How we check our work

What we promise is on one page: [Wenlan on one page](ux/spec.md#wenlan-on-one-page).
Everything below exists to find a broken promise before a person does.

| When | What runs | What it proves | Where the result is |
|---|---|---|---|
| Before the work | Name the story and what done looks like, as one to four lines of what the person will be able to do, in their own words where there are any ("Intent served" in the PR). A big feature gets a one-page [product requirement](product/README.md) whose examples are written first | We agree on the target | The PR, `docs/product/` |
| Every PR | Tests, and an AI reviewer that did not write the change ([layers](test-layers.md)). The merge queue turns away a PR whose "Independent review" does not say `- Reviewed by: <who>, at <commit>: nothing open` as its last line, in exactly that form (a full stop may follow) and with no other colon, for the commit that is landing. PRs before 2330, the Release PR and Dependabot are left out. Terra or Muse builds first, Claude when neither can or the work would wait; a `Built by:` line in the PR says which, and CI asks for it. Code commits normally record the builder in a `Built-by:` trailer when made, with a reason of at least three words for Claude. One reviewer per change, never two, and its model comes from another company than the builder's: what Claude built goes to Astra (or to Muse for findings only, it never writes the line), what Muse built to Astra or a fresh Claude reader, what Terra built to Muse or a fresh Claude reader. A security hole that is not fixed yet is never sent to Muse, a fresh Claude reader takes it. Where Astra declines, a fresh Claude reader does that part. Three reviews at most: if the third still finds a real problem, make the change smaller or take that part out, and nothing merges with one open. The author starts the reviewer and gives it only the change, the commit that will land and the requirements it touches, not its own reasoning. Findings go to the author's thread, and open faults stay out of the public PR. When nothing is open the reviewer writes its own line into the PR; the author never writes or edits it. A new commit needs a new line, and the next read covers only what changed after a finding. It stops a forgotten, an old or an open review; it cannot tell who reviewed or who wrote the line, because every session uses the same GitHub account | The change does what it says | The PR |
| Every PR | A step it leaves to a person has a reason only a person can fill ([person and agent](DESIGN.md#person-and-agent)): CI finds new questions, fields and buttons, the reviewer judges the reasons | Wenlan does the work, and asks only what is the person's | The PR |
| Every PR | A change to a screen, the CLI, an AI tool or a skill names its requirement in the [spec](ux/spec.md) and the check that proves it, or changes the requirement in the same PR (`scripts/person_agent_check.py`); the reviewer judges whether they fit, and asks the same of a change in the daemon, the core or the native app, which CI can't tell | What the maintainer settled is in the spec before it is built | The PR |
| After the merge, before its thread closes | The change is tried in the real AI tools and screens, and someone who did not build it compares the result with the spec requirement and the goal ([below](#after-the-merge)) | It works where a person meets it | The PR, "Real use" |
| Every night | `scripts/product-check.sh` uses Wenlan as a person would, on a new setup and on a private copy of the maintainer's | Each promise and story: kept, partly, not yet, or not checked | The Wenlan page "Nightly product check" |
| Every morning | A review of what merged against the promises, and of decisions nobody saved. It also moves the findings that are stuck ([below](#from-a-finding-to-a-closed-one)) | Nothing drifted, nothing settled was lost, nothing found is forgotten | The project's notes |
| Before a release | The same work on the last release and the new one ([below](#before-a-release)) | No large drop in saving, finding or answering | The release thread |
| Every week | A review of the checks themselves, this list included | They still catch things, and last week's fixes worked | The project's notes |

## After the merge

Merged is not done. Until this is finished, the work's status is "merged, not
yet checked in real use", in the thread, the project's notes and every report.

1. Try it as a person would, in each place the change reaches: the signed-in
   AI tools (command line and desktop app), the CLI, the screens. Use the
   release that has it, or a build of main, with a test library
   (`scripts/REFERENCE.md`, "Scratch runs"). A test, a script that calls the MCP
   server, or a chat that is not signed in is not the real tool.
2. Have an agent that did not build it compare what came back with the requirement in
   the spec, with the goal in the person's own words, and with each line written
   before the work. Give it the results, not your verdict. It opens the raw log
   of the chat or terminal itself, or the screen, not a report about it, and
   tries to refute each line. Each line gets yes, partly, no or not tried, with
   the exact words or the screenshot it rests on. An undo that takes back half
   of what it offered is partly.
3. Write both under "Real use" in the PR description. The template shows the
   lines. PRs tried together name the one that holds the results, and each keeps
   its own "Checked by".
4. Run `python3 scripts/real_use.py <PR> ...` for every PR of the work. While it
   fails, keep the thread open, or fix what failed. When it passes, report the
   status it prints, with what could not be tried and why.

The maintainer sees the result as one card per feature, on their private "Open
loops" page: a real screenshot, each line with its mark and its proof, and what was
not tried. The marks go there, not in the PR. The card says done only when every
line is yes, so a feature can stay open after `real_use.py` passes its PRs. The page
also has a row for everything the maintainer asked for or the spec promises, and the
morning review keeps it current and adds new asks.

"Could not try" needs a real attempt and a reason, and never counts as passed.
The morning review runs it with `--since` for every merged feature, so one closed
too early is found the next day. Fixes are not in that list: their own thread
runs it, and the nightly check repeats the main journeys.

## From a finding to a closed one

Everything a check finds goes in one list: the nightly run, the morning and weekly
reviews, an outside review, the maintainer. The list is `findings.json` in the
project's own files, because it holds what the maintainer found.
`python3 scripts/findings.py <list> --nightly` names each finding that is stuck.

- A finding has an owner, the thread that will fix it. "The coordinator will pass
  it on" is not an owner.
- It closes when the merged fix is named (its PR, or "outside the repository:" and what
  changed) and a test or a nightly line that would catch it is named, spelled as in
  the file. A small one may say "none:" and why. A serious one may not, and also
  needs a real try, with the version or PR it was tried on. It does not wait for
  the same thing to happen again on the maintainer's computer.
  The script only sees that the lines are there. A blank, only punctuation, `todo`,
  `tbd`, `none`, `nobody`, `unknown`, `pending`, `unassigned` or `n/a` counts as
  empty, and nothing else does. Any `#12` counts as a PR. Whether a line is true is
  read every week, on a few closed ones, and an owner who only passes it on is caught
  there too.
- Too old means a serious one open for 3 days or a small one for 14, and a fixed one
  not closed after 7 or 14. One that waits for something is looked at again within
  31 days. These are guesses, to be looked at again on 2027-01-31.
- One nobody will fix is `accepted`, with why and the day to look again.
- A nightly line that stays broken is told every morning until a finding names it,
  not only on the night it broke.

## A check or a rule

A rule in a guide is something an agent decides to follow. Only a check is
enforced. So, before writing a new instruction:

1. What must never go wrong is done or blocked by a machine: a test, a merge
   check, a filter, a permission. No agent has to remember it. Each check names
   the mistake it prevents, because every check slows merging a little.
2. What needs judgment is a short rule that gives its reason, so the agent can
   think instead of following blindly. For example: "keep open faults out of
   public text, because the repository is public".
3. A rule broken twice becomes a check. If no check is possible and nobody
   misses the rule, it is dropped.

A check only catches what can be measured. Whether a design is good stays a
judgment, made by a reader who did not do the work.

## A miss becomes a check the same day

When a person finds a problem, or a check should have found one:

1. Find the cause and fix it there.
2. Add a line to `scripts/product_check_catches.json` that names the check
   which would have caught it, and write that check if there is none. If a
   check is not possible, say why in the same line.
3. See the check fail on the problem: run it on the release that had it
   (`scripts/product-check.sh --fresh --bin <that release>`), or put the
   problem back on a scratch copy. Record the release, or "put back by hand", as
   `seen_red`. A check nobody has seen fail is a guess.

## Rules for a check

- It looks at the finished thing where a person would meet it, not at a count
  or a status that stands for it.
- It does not help the product. If a change should spread by itself, the check
  waits and starts nothing.
- "Could not run" is reported as not checked, never as fine.
- Whether the night ran (`product-check/nightly`) and what it found
  (`product-check/found`) are two marks. Something broken on one setup is
  broken. A private item that got out is never averaged with good results.
- The maintainer's own questions, pages and scores stay out of this public
  repository.

## Settled decisions

A decision the maintainer settles is saved in Wenlan the same day by the
session that heard it, in their words. The morning review compares the day's
settled decisions with what Wenlan returns for them, and saves any that never
got there.

One about how the product behaves also goes into the [spec](ux/spec.md) in the
same turn, before anything is built: the requirement as `planned`, their words, and a
"Check:" that someone who did not build it can run. What they have not confirmed
is marked as proposed.

## Before a release

Compare the last release with the new one on the same past chats. Run only what
the release could have changed:

| Run | When | Price |
|---|---|---|
| Replay past chats without an AI: is the needed memory or page in the reminder or the first results? | Every release | Free |
| 20 chats in Codex: does it save what it is told, and only that? | Every release | On the ChatGPT plan |
| 20 chats in Claude Code: does the last message still answer? | What a chat is told at its start, or about pages, changed | About $5 for both |
| The full run: 26 questions after days of chats | Saving, finding or reminders changed | About $25 for both |

- Look at each answer that got worse, and at each save nobody asked for. The
  total alone says little: the same release scores differently twice, and one
  full run notices only a drop of about 7 in 26.
- A paid run waits for the maintainer's yes, each time.
- The replay runs on the maintainer's Mac, because its chats are private: ask the
  benchmark thread, or run `./bench replay OLD NEW` in `~/Repos/wenlan-bench-trial`.
  It takes a minute or two. When it says something is worse, look at each item
  before holding a release: a tie can fall either way.
- The replay cannot see whether an AI saves, or uses what it is given. The 20
  chats are for that.
- Not ready yet: the 20-chat runs have no command, and the full run's command
  has not been proven in a paid run. Until a run exists,
  the release thread says it was not checked.

## Every week

1. For each check: what did it catch, and what did a person find that it missed? A
   check that caught nothing is tried on a release that had its problem. If it
   still fails there, it stays. If not, it is fixed or removed.
2. Plant one mistake, in a different check each week, the reviews and this list
   included, and see whether anyone notices. Give the real check a bad input: a
   made-up description, a scratch copy of the list, a release that had the fault.
   Never put it on main or in the maintainer's library.
3. Take last week's fixes to how we work. Each is a finding with a number that
   should have moved. If it did not move, the fix did not work: reopen it. If
   nothing happened that could have moved it, it is not proven, so it stays open.
4. Read the misses whose line in `scripts/product_check_catches.json` gives a reason
   and no check. Group them by cause, look for a test that already covers it, and
   make a check for the largest group that has none.
5. Look whether the morning review ran each day and did every step, and closed only
   what its lines prove. The morning review looks whether this one ran.
