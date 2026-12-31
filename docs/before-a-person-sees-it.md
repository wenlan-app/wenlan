# Before a person sees it

Read this before you finish or report any change a person sees (a screen, wording, a
flow, a CLI or AI-tool reply), before you show a sketch of one, and before testing
rules, skills, sync, keys or lists. The root `AGENTS.md` holds the short version. Each
big requirement about a screen is in [`ux/spec.md`](ux/spec.md).

## Walk it

- A change to what a person sees (a screen, wording, a flow) is not done on green tests:
  walk the changed screens on a copy of real data (`scripts/dev-channel.sh try <PR>`,
  or the maintainer's dev build after merge), screenshot them, and have an independent
  agent review the shots before reporting. Changes nobody sees need no screen.
- What a check of an AI tool or of Wenlan UI covers: `AGENTS.md`, "What a check covers".
- Live testing of Wenlan UI is in the browser by default, for agents and for the
  maintainer. Walk screens in the web UI, and when asking the maintainer to try something, send him
  a web link: after merge, http://127.0.0.1:7878/ (his dev build, which his browser
  opened with `wenlan open`, so it is connected as him); before merge, the PR's preview
  address (next rule). The
  dev build takes main once a day, after midnight, because every swap restarts Wenlan
  and stops page writing until the Mac is quiet. To show a merged change the same day,
  run `~/.wenlan-dev/dev-channel.sh swap` once, with everything you wait for merged, and
  check with `status` that it is live before sending the link. No
  shortcut apps. Use Wenlan's desktop app only when the change is native (window, tray,
  menus, installer, updater, file pickers) or the web UI cannot show it, and say why.
  Agents walk screens in their own browser (headless, on a copy), never in the
  maintainer's connected browser: a page there is him and can answer his own confirms.
- Every open PR gets a preview by itself on the maintainer's Mac, on a copy of his
  library: `http://127.0.0.1:<7900 + PR number % 90>/`, usually within fifteen minutes
  of a push and longer when several PRs move (one is built per round). Drafts, forks,
  the Release PR, PRs untouched for two weeks and those past the newest six get none.
  `dev-channel.sh status` lists them. A report on a change a person sees leads with
  that link, then the before and after screenshots, and the change is on the Director
  desk with the same link. Before sending the link, check that the list shows it
  running on the PR's latest commit; a preview that did not build is said so, never
  linked. Previews stop and are removed by themselves when the PR merges or closes.

## Use real-shaped data

- Work that changes rules, skills, sync or delivery is not done on sample data alone:
  also run the changed journey on a copy of a real setup (`scripts/real-data-copy.sh`,
  then `scripts/real-data-daemon.sh <copy>`, run in the background). The copy reads
  the real folders and never writes them; sample data hides what real setups hold (dead links, old lines, huge skills).
- Rules, skills, sync or keys work: run `scripts/product-check.sh --fresh`; report it in "How verified".
- Test lists for completeness and readability with `crates/wenlan-server/src/large_library_fixture.rs`.

## Answer each question

During the walk above, the lead answers each question for every changed screen, and
the independent reviewer answers them again. A change seen only in the CLI or an
AI tool (MCP) gets the same questions, answered on the real command output or tool
reply. A sketch gets Person and agent, Help (don't force), Duplicates, Look and Words,
judged on the drawing itself, before the maintainer sees it. A "no" is fixed first, or
stated at the top of the report (after the preview link when there is one). Where a requirement
in `docs/ux/spec.md` says otherwise, the spec wins.

- Person and agent: list each step the design leaves to a person. Is each one theirs by
  [the four reasons](DESIGN.md#person-and-agent), and is nothing asked that a file, the
  chat or Wenlan already knows? Does an agent get the thing, its state and past decisions
  in one call, and record the outcome untold? Judge the design, not what the PR says.
- Spec: open the requirement the PR names in `docs/ux/spec.md` and run its check yourself. Is it
  the requirement this change serves, does the finished thing do what it says, and is every
  other requirement the change made untrue corrected? If it says "Spec: none", can a person or
  their AI tool really see no difference?
- Help (don't force): can someone who works another way still use this? Try it with one
  step skipped, in another order, and with the person's own layout or folders. Can they
  change or undo the result by hand where they see it, are their own words and layout
  left as they made them, and does anything rearrange those by itself unasked? Apart
  from the person's own confirms, can their agent read the same data and show or do this
  another way, with the tools it has today?
- Remove: can a person remove, undo or hide each item they or an AI tool added, from
  where it is shown? An outdated tile, card or row that cannot be removed is a bug.
- Duplicates: is each thing shown and asked once? Check on the real-setup copy
  (`scripts/real-data-copy.sh`), where the same skill or rule lives in several tools.
- Numbers: does every cap and count ("show 4", "at most 3") come from the
  maintainer's words or a measurement the PR cites? Otherwise show everything, or
  ask the maintainer. Does the change add no setting nobody asked for?
- Long lists: does a list that can outgrow one screen have search or a filter?
- Navigation: can the person reach the changed screen from where they already are?
  Is there one way back, and no two controls on one screen that do the same thing?
- Cause: does each message name what actually happened and the right actor? A tool
  is not "deleted" when one file is missing.
- Next step: does every error, refusal and empty result, in the CLI and in an
  AI tool too, say what to do next without needing the app?
- Reviews: where the spec does not require the person's own yes, does the change go
  ahead, tell the person after and offer Undo, rather than ask them to review items
  one by one? A button they must press before the work starts is an ask too. Can
  each ask that remains be judged at a glance?
- Same everywhere: does the action behave and read the same from the web, the CLI and
  an AI tool? Does it also work on a fresh setup (the shared fake-home helper) that
  has none of the maintainer's own folders?
- Leftovers: are the old name and screen of anything this replaces gone? Do counts of
  the same thing agree everywhere they are shown?
- Look: in screenshots placed side by side with the screens and tabs around it, does
  the changed screen match their layout, borders and contrast? Is everything on it, each
  line and label too, something the person would miss if it were gone?
- Words: is the text free of internal ids, paths and jargon, of one tool's name in
  copy meant for any tool, and of "Untitled"? Does English fit as the spec's wrap
  rules allow, at the widths they name and at 1280 and 2000 px?
- Desk: is every open PR and preview of this work on the Director desk (the
  maintainer's pinned status page, kept by leads; its link is in the lead's project
  notes) before the report is sent?
