# Wenlan UX spec

This file is the agreed user experience. Each line with a `UX-` id is a requirement.
("Rules" here means the working rules people give their AI tools.) A
requirement marked `shipped` is enforced by at least one test whose name contains the id
(`UX-HOME-1` in a TypeScript test name, `ux_home_1` in a Rust test name).
`app/ui/uxSpec.test.ts` fails when a shipped requirement has no test, when a test names an
id this file does not define, or when an id appears twice.

How to change it:

- Only Qi-Xuan changes what a requirement says. An agent may flip `planned` to
  `shipped` in the same change that adds the requirement's test.
- An agent writes down what Qi-Xuan settled, as `planned`, with their words. What
  they did not say is marked "Proposed by the agents, not yet confirmed by
  Qi-Xuan". An agent never makes up a quote.
- The text wins over the design boards. Boards illustrate; they do not decide.
- A change that alters what the app shows needs real screenshots and Qi-Xuan's
  OK before merge.
- When code and a shipped requirement disagree, fix the code or ask; never
  reword the requirement to match the code.

Each requirement keeps the original Traditional Chinese line it was agreed in. Source
documents: the spec doc (claude.ai artifact G5qFLYM31zsH8iKHXBQPHW) and the
design boards (claude.ai artifact Xcq7Uh2EAmoyGHeL3JdmFU), both from
2026-10-31.

## Wenlan on one page

Read this first. Everything below is detail. Before you start any work, name the
story here that it makes true, and what done looks like. Upkeep, such as
tests and builds, names what it protects. If it does neither, stop and ask why.

**Who it is for.** People who do their thinking with AI tools, and their teams.
You only chat, in the tools you already use. Wenlan keeps what you settled,
turns it into pages with sources, and gives it to every agent you use. One
person with several AI tools comes first, then their team.

**What matters now** (Qi-Xuan, 2026-12-25), in this order:

1. The foundation is right: pages, rules, skills and memories can be trusted.
2. The brain stays right by itself: change a decision, and every page and tool
   gives the new answer.
3. One person and their agents, before the team.

**Not now:** new page and editing features before those hold (work already
started still lands), and a personal cloud, meaning Wenlan itself running in the
cloud. Reaching your library from anywhere is a goal of its own
([Your library from anywhere](#your-library-from-anywhere)).

**How we judge it** (written by the agents from Qi-Xuan's words of 2026-12-28, below).
The comparison is a shared notes folder that a person who cares keeps up themselves,
with their AI tools' help if they like, but without Wenlan's upkeep. Wenlan has to be
significantly better than that, with much less work and much less cost, and show it with
numbers. Think of a helper who keeps your notebook. You would ask, in this order:

| # | The question | The bar | What measures it |
|---|---|---|---|
| 1 | Did it write it down? If not, nothing else matters | Never behind the kept-up folder | Benchmark: of the facts settled in the chats, how many are in the saved notes |
| 2 | Is it still right after I change my mind, everywhere and not on one page? Can I see where it came from? | **We must win**: notes significantly more often right than the kept-up folder's | Nightly `page-catches-up` (one page, updated or flagged), `memory-private` (a correction reaches both tools), `weak-source`. Answers right after a change, across memories and pages, weeks later: no measure yet |
| 3 | Do I get it when I need it, in any AI tool? | Never behind the kept-up folder | Nightly `real-answers`, `memory-private`; benchmark: questions answered right |
| 4 | How much work is it for me, across my AI tools: seeing what changed, approving, syncing, fixing, repeating myself? | **We must win**: much less work than keeping up the folder, and a much better experience than the AI tools by themselves | Nightly `asks-rarely` (rule and skill questions). The steps a person takes for the same job, upkeep of the folder counted: no measure yet |
| 5 | What does it cost, in money and waiting, for an answer that is right? | **We must win**: much lower cost and better answers than the kept-up folder. On waiting, close is enough | Benchmark: the price of the same chats. Price per right answer, repairs counted, and waiting: no measure yet |

In Qi-Xuan's words, 2026-12-28: "Approve the goal and intent" (the five questions and
their order, before 4 and 5 were reworded); "we got the answers right under changing
decisions across memories and pages"; "the overall experiences across the surfaces is
much better than the AI tool themselves"; "the baseline is people are maintaining it
without the upkeep that we have"; "We keep notes at significantly better than theirs,
with much less of the work, with much less of the cost. […] So we need numbers, we need
facts, we need proof." All three wins must show in the benchmark. The bars for 1 and 3,
"close" on waiting, and how each win is measured are proposed by the agents, not yet
confirmed by Qi-Xuan. How big "significantly" and "much" must be is not set yet.

A folder has no built-in way to notice an old fact, so the person or their AI must, and
that upkeep counts as work and cost. The work goes in this order: fix 1, bring down the
cost in 5, then prove all three wins. It serves point 2 of "What matters now": a fact
nobody wrote down can't stay right. A question with no measure is not proven. The
benchmark gives the same made-up chats to Wenlan and to a folder of notes that both AI
tools read and write; in it so far no person keeps the folder up (in the last run an AI
tidied it each night), so no result from it yet meets a bar that names the kept-up
folder. It also does not do the same jobs in the AI tools without Wenlan. It is run by
hand, and [each paid run waits for the maintainer's
yes](../how-we-check.md#before-a-release).

**What we promise**, and when it counts as kept. These are the goals; "Our
promises in detail" says where today's product falls short.

1. [`tell-one`](#tell-one) **Tell one agent, and the others know it.** Kept
   when a decision saved from one tool is found, used and cited by another.
2. [`remembers`](#remembers) **It remembers your decisions.** Kept when, asked
   weeks later in other words, the tool gives the latest one and its source.
3. [`pages-current`](#pages-current) **Pages stay current with their sources.**
   Kept when, after a change, every page that cites it is updated, flagged or
   waiting for your OK, and nothing else in it moved.
4. [`weak-marked`](#weak-marked) **Weak sources are marked.** Kept when you can
   open the source of a cited sentence, and one it does not support is marked.
5. [`set-once`](#set-once) **Set a rule or skill once, and your other connected
   tools have it.** A rule is how AI should work for you; a skill is saved steps
   for a task. Kept when a change in one tool is in the others, and the newest
   wins when two differ.
6. [`go-back`](#go-back) **You decide what AI may change, and you can go back.**
   Kept when a page you locked changes only after your yes, and any AI change to
   a page, rule or skill can be seen and undone.
7. [`your-library`](#your-library) **Your library lives on your computer, and
   goes only where you choose to share it.** Kept when nothing leaves except in
   the ways `docs/PRIVACY.md` lists.
8. [`team-brain`](#team-brain) **Your team shares one brain, and what's private
   stays private.** Kept when a teammate's agent finds what you shared, and
   nothing you kept private.
9. [`by-itself`](#by-itself) **It works by itself, and rarely asks you.** Kept
   when saving, finding and syncing need no button, and you are asked only what
   Wenlan cannot decide or only you may.

**Eight stories.** Each names the promises it proves. The nightly check is
to try every one, and a part with no check never counts as kept.

- `first-day` Maya sets Wenlan up with one command and goes back to chatting.
  What Claude Code and Codex already remembered, and the rules she gave them,
  are now in both. One line tells her what came in, with Undo. She switched
  nothing on. (`tell-one`, `by-itself`)
- `two-tools` In Claude Code, Maya settles that the free trial is 30 days, and
  why. A week later, on her other computer, where she turned on library sync
  once, she asks Codex for a launch plan. It uses the decision and shows where
  it came from. (`tell-one`, `remembers`)
- `laptop-closed` Maya settles the trial length on her laptop and closes it. On
  her phone, ChatGPT knows it. On her desktop at home, Codex knows it too, and
  she changes it there to 14 days. When she opens the laptop, it has the change,
  and nothing she wrote on it is lost. (`tell-one`, `by-itself`) Planned; the
  goal is Qi-Xuan's (2026-12-29), the story's details are the agents'. Her
  desktop needs the library sync of `two-tools`, and ChatGPT gets nothing today
  while the laptop is closed.
- `only-decided` Maya thinks out loud about a yearly plan, then drops it. A week
  later no tool treats it as decided. When a tool did save something wrong, she
  says so once, and no tool uses it again. (`remembers`, `go-back`)
- `changed-decision` Maya tells Codex the launch moved to April. When she comes
  back, every page that said March is updated or flagged, and a sentence its
  source does not support is marked. (`pages-current`, `weak-marked`)
- `rule-once` Maya tells Claude Code to keep answers short. Codex and Cursor are
  given the same rule from then on. Wenlan delivers it; it cannot make an AI
  obey. She is told once, with Undo. (`set-once`, `by-itself`)
- `undo` Overnight an AI tool made a page worse. Maya sees which tool changed
  what, puts the earlier version back, and locks the page, so the next change
  asks her first. (`go-back`)
- `team` Maya shares the launch plan with her team. Leo asks his own AI tool
  and gets it. He finds none of Maya's private notes. (`team-brain`,
  `your-library`)

## Product goal

Qi-Xuan's words, 2026-12-09:

> I imagine that people can have the single like shared set of like their
> plugins, skills, MCP servers, and all that, all those within the harness.
> And for now, we're focusing on the skills and rules like agents.md with
> their, progressive disclosure, like nested agents, like nested markdown,
> which point from agents.md to their own places. The most important thing
> here is that user can use the the shared set of harness. Again, focus on
> rules, skills, and that they're shared across tools, and for some cases,
> some tool may have their own stuff, but that's rare. Most of the cases,
> they're just shared, right? And I think And consider the team cases where
> they have the common rules and skills shared across with the team members,
> and admin can have the access. Each team has their own role to determine
> what behavior and what scope they can do. On top of that, I think that's
> the main idea, that member can share the things from the team, but they
> have the higher priority to do whatever they wanted to do on their own,
> except for certain permissions issues and a team enforce on them. But most
> of the case, they have the higher priority. And for the repo, I believe the
> repo has their own agents.md scoped to that certain places, scoped to their
> spaces, and they should work work with a team or work for the personal. I
> think they should all work. [...] I think the memories, they're also very
> important.

In short:

- One shared harness per person: rules, skills (later plugins, MCP servers)
  are the same in every AI tool. Tool-only items are rare (his earlier words
  the same day: "Make tool-specific only if needed and sufficiently
  justified").
- Now: rules (AGENTS.md with nested markdown it points to, read when needed)
  and skills.
- Teams: common rules and skills for members; the admin has access, and
  roles decide who can do what.
  A member's own choice wins over a team item, except what the team enforces.
- Repos: a repo's AGENTS.md applies to its own place (its Space), for
  personal and team use alike.
- Memories matter too.

Agreed with Qi-Xuan 2026-12-09/10 (his north-star page "Wenlan product
intent and spec"); every change is checked against these:

- Every rule and skill works in every tool, and nobody presses anything to
  make that happen.
- Add or change one in any tool and it shows up everywhere. If two copies
  differ, the newest wins, and the person is told once with Undo. One
  exception: changing or deleting a shared rule line by hand in one tool's file
  asks once whether to use it in all tools or only there, and the AI tool can
  show that question (Qi-Xuan, 2026-12-15; UX-SKILL-10).
- Wenlan asks only when it truly cannot decide, which should almost never
  happen.
- Each item shows its layer and who set it, with nothing to manage.
- A rule comes only from the person's own words: a line they typed in a
  tool's rules file, something they told an AI in a conversation, or a team
  rule they accepted. Sentences Wenlan or an AI writes on pages stay what
  Wenlan knows and never become rules (Qi-Xuan, 2026-12-11).
- Team: a member's own line wins for them. Only admins lock a rule, and only
  for safety or permissions (such as never pushing to main). Members offer a
  change and the owner accepts it; that is the one ask that stays.
- MCP keys: servers with environment references are shared across tools. A
  server with a literal key stays in its tool until the key is moved to an
  environment variable and the server refers to it by name. Keys are never
  copied.
- Memory: what one tool learns, every tool can use through Wenlan. It stays
  private and never reaches a team unless the person says so. Wenlan holds
  the master copy; each tool's own notes are scratch Wenlan only reads.
- Done means visible on the real setup and checked by an independent agent;
  a merged PR alone is not done.

Agreed with Qi-Xuan 2026-12-29 ("Yes, that makes sense. So let's do it." to the
agents' wording of it): all of a person's AI tools feel like one assistant that
knows them, wherever they open it, on their computer or on the web. They say
something once in Muse, open ChatGPT the next day, and it already knows. It is
not another place to look after. The web versions (claude.ai, chatgpt.com,
grok.com, Muse) count as much as the tools on the computer. A small real test
comes before a big build. Requirements:
[AI tools on the web](#ai-tools-on-the-web).

Settled by Qi-Xuan later that day: sign in once, connect each tool once, and reach
your library from any device and any tool, whichever of your devices is asleep,
as long as it is saved to your GitHub or Google Drive. "So you can always access
it, right? As long as it's saved on GitHub or G Drive". Planned, not built.
Requirements: [Your library from anywhere](#your-library-from-anywhere).

### Our promises in detail

Qi-Xuan, 2026-12-25: "We should keep the promises somewhere in our product spec,
so agents know the high-level goal to check against".

The list is on the first page; this is what each one means. They speak to one
person about their own library; "In a team" says what differs there. The README
and website tell people the same things, except `by-itself`, which comes from
the product goal above.

Before proposing, building or reviewing something a person would notice, say
which promise it serves and check it breaks none. The daily product review marks
each one kept, partly kept or not kept, with proof from real use; one it could
not try is "unchecked", never kept. A promise that is not kept is fixed, or
Qi-Xuan changes the public words. The README, the website and the list change
together. "Planned" requirements below say what is not built yet. A memory on hold that
says so (UX-MEM-7) breaks no promise.

#### tell-one

What a person told any of their AI tools is there in the next one. It comes from
three places together: what Wenlan saved, Claude Code's and Codex's own
memories, and the pages made from both. With automatic Steep off, the next
Claude Code or Codex conversation reads those tools' own memories (UX-MEM-14).

- Broken when: the person has to repeat it, the other tool can't find it or
  gives the old answer, or it still sits only in one tool's notes after the
  next conversations have had their turn (a secret, a tool the person stopped,
  or reading turned off, stays out).
- Requirements: [Memories shared across your AI tools](#memories-shared-across-your-ai-tools).

#### remembers

A saved decision keeps its reason and where it came from, and comes back when it
matters. Something the person only weighed is not given back as decided.

- Broken when: it is saved but not found, or a replaced decision or a dropped
  idea is given as the current one.
- Not tried yet: a dropped idea a week later, and a decision reaching the
  person's other computer through library sync.
- Requirements: [While you chat](#while-you-chat-in-your-own-ai-tool),
  [Finding things](#finding-things).

#### pages-current

When a decision or a source changes, every page of theirs that cites it catches
up. With automatic Steep Wenlan updates them; without it, the person's next
Claude Code or Codex conversation corrects the sentences a changed decision made
wrong, and Wenlan flags what is left.

- Broken when: a page that cites it shows the old answer and is neither flagged
  nor waiting for an OK, or a sentence the change did not touch is different.
- Requirements: [A thing's page](#a-things-page-short-text-mind-map-any-shape-you-want),
  [Working in the background](#working-in-the-background).

#### weak-marked

Each cited sentence is checked against its source, and a weak match says so.
Today the check compares words, so a match is a hint, not proof.

- Broken when: a sentence its source does not support, or one never checked,
  looks checked.
- Requirements: [Who said each sentence](#who-said-each-sentence).

#### set-once

Nobody presses anything to make that happen. A project's own items stay in that
project, and a tool the person set to keep its own version keeps it. Changing or
deleting a shared rule line by hand asks once first.

- In a team: what the owner shares reaches every member's tools the same way. A
  member's own line wins, except one an admin locked for safety or permissions.
- Broken when: a tool is missing one, or has an old copy, and the person was not
  told.
- Requirements: [AI tools follow how you work](#ai-tools-follow-how-you-work).

#### go-back

The person sees what changed and who changed it, and can undo it. AI changes to
a locked page wait for their OK, and notes in a followed vault stay unedited
unless they allow it. An earlier version of a page comes back with its sources,
except any deleted or forgotten since. A memory saved wrong can be taken back,
and then no tool is given it. A rule already made from it stays until the person
removes that too.

- In a team: only people allowed to can change a shared page, rule or skill;
  others read it or offer a change, and the owner can stop sharing it.
- Broken when: an AI tool or Wenlan changes a page's text, a rule or a skill
  with no trace or no way back, or a locked page or followed vault by itself.
- Requirements: [History](#history), [Review](#review).

#### your-library

Pages are Markdown files and memories a database. The ways out are the person's
choice: a team or shared folder (only what they share there), a folder that
syncs their whole library to their own other computers, a code host such as
GitHub (pages published to a repository, or a notes folder kept the same as
their private one), an AI tool or web app they connect, a cloud model
they pick, automatic Steep, and usage counts, never content, if they turn those
on. A cloud AI tool sends what it reads to its provider, and we say so.

- In a team: what is shared lives on the team's server and with its members, not
  only on this computer.
- Broken when: something is sent without the person's choice, beyond the
  exceptions `docs/PRIVACY.md` lists (a web image in a page loads from its
  host), or a way out is missing there.
- Requirements: [Adding to Wenlan](#adding-to-wenlan), and `docs/threat-model.md`.

#### team-brain

Teammates' agents know the pages, rules and skills shared with them. Personal
memories stay with the person unless they send one along with a page.

- Broken when: a teammate cannot find what was shared with them, or something
  private reaches a team.
- Requirements: [Sharing pages with a team](#sharing-pages-with-a-team),
  [Team member view](#team-member-view).

#### by-itself

Saving, finding, syncing and flagging need no button. Wenlan goes ahead, tells
the person once and offers Undo. It asks only when it truly cannot decide, or
for a step that is the person's alone, such as sharing with a team, deleting for
good or changing a locked page; [which changes update, show or
ask](#when-wenlan-updates-shows-or-asks) says it kind by kind. The question appears in the AI tool they are
using.

- Broken when: the person must press something before the work starts, is asked
  the same thing twice, or is asked what Wenlan could have settled and undone.
- Not broken by: automatic Steep being off on a new install, because it sends
  text to a model. That is the person's to turn on.
- Requirements: [Review](#review), [While you chat](#while-you-chat-in-your-own-ai-tool).

## The whole experience

You only think, in your own AI tool. Wenlan steeps the conversations into
notes in the background, and when you come back you see at a glance where
your thinking got to.

```
Chat in Claude/Codex  →  Wenlan steeps it   →  You come back
  (you think)            (sorts into things,   Home: what you're working on
                          links to topics,     Big map: how the ideas grew
                          checks sources)      Page: a thing's conclusion
```

1. **Chat**: you discuss in your own AI tool. You don't switch to Wenlan and
   you don't take notes.
2. **Steep**: what the conversation settled becomes points, sorted into the
   thing it belongs to and linked to topics. Every sentence has a source
   (checked against the original conversation). Once a night it is tidied.
3. **Come back**:
   - Home shows only the things still in progress and where you stopped.
   - A thing's page starts with its conclusion; below is how it got there.
   - The big map shows every topic and the points that grew lately.
4. **Chat again**: next time the AI tool carries this memory and goes on,
   without you explaining again.

Steps 2 and 3 are the core: you see your own thinking clearly without
tidying it yourself. Requirements that serve neither (a mind map window in the AI
tool, the terminal text tree, editing and lassoing the big map) are extras
and wait for evidence that people need them.

原文：「对，我觉得这个体验就该是这个样子的。请你把这个给就是确定下来」（2026-11-06 00:38，回覆這段：「你只管在 AI 工具里思考，文澜在后台把对话沉淀成笔记，你回来时一眼看到自己想到哪了」）；「22的话，应该是专注在更重要的事情上，就是专注在那个思考的体验上」（2026-11-06 00:35）

## Words

- **A thing (一件事)**: one line of work, such as "the new tagline" or "the
  Product Hunt launch". It is smaller than a Space: a Space is a project and
  follows a folder or repository, and one Space holds several things. A thing
  can span Spaces. Things come from your conversations; a Space Brief item is
  what an AI tool leaves the next one in its handoff, and it is not a thing
  (UX-HOME-6).
- **Original (原文)**: text that came in from outside, such as an imported
  chat, a web page or a PDF. It is an ordinary page whose author is 原文. The
  AI can't edit it, and it is not yours, so it never counts as decided.
  原文：（2026-10-31 04:04 定了）外面進來的原文是一般的頁，作者記成「原文」，AI 不能改。
- **A thing's mind map**: one map per thing. It is the map you see beside a
  conversation (the working memory, built from the chat and the pages it
  uses) and the same map is that thing's part of the big map. Points not yet
  tidied are dashed; only tidied points join long-term memory. Beside a
  conversation the whole map shows, and the points this conversation used or
  added are lit; the rest are faded.
  原文：「大图里面的那张小图，的这件事，它是同一张」「比较像是虚线，就是它还没有真的被接进那个 long term memory 里面」「它会经过整理什么的，才会存进长期记忆里的」（2026-10-31）；選擇卡「共用一张，这次的点亮起来」（2026-10-31 16:50）
- **The big map**: everything connected. Pages are in it as topics, not as
  work in progress.
  原文：「graph 里面也会有笔记。笔记的话，它就不会是跟着一个事，它就会是一个主题或是一个事情，而不会是一个在进行中的东西」（2026-10-31）
- **Yours**: a sentence you wrote, edited or accepted. Having seen it does not
  make it yours. Only yours counts as decided.
- **Proposal**: a change the AI suggests to one of your sentences. It lands
  only when you accept it.
- **UX-WORDS-1** `shipped` A Wenlan page has one name: "page/pages" in
  English, 頁面 in Traditional Chinese and 页面 in Simplified Chinese. The app
  never calls it a note, 筆記/笔记, wiki, 文章 or 文檔/文档, and never calls the
  collection of pages a wiki (the `/wenlan wiki` command keeps its name).
  Chinese text says 空間/空间, never the English word "Space". "Note" stays
  only where it means the person's own material or another app's notes (an
  Obsidian vault, Apple Notes, Zotero, release notes), and 文章/文档 only for
  Zotero papers and source-library documents; the test lists those keys, each
  kept only for that one word, with a reason. "Docs"/文件/文档 stays only as
  the kind of page next to Skills and Rules (sidebar section, README banner),
  never as another word for page (decided 2026-11-27). Where English says "your
  library", Chinese says 資料庫/资料库, never your files (檔案/文件). Test:
  `app/ui/i18n/pageNaming.test.ts`, which covers the app's copy only; the CLI,
  MCP tool text, plugins and docs follow the same rule and are reviewed by
  hand.
  決定（2026-11-26，Qi-Xuan）：Wenlan 的頁一律叫「頁面」，不叫筆記、wiki、文檔；中文裡的 Space 一律寫「空間」。

## When Wenlan updates, shows or asks

Qi-Xuan approved this on 2026-12-29 ("Yes, build it"), after a trial on 60 days of real
changes. Every change Wenlan or an AI tool makes to a page, memory, rule or skill is
judged by these requirements, in this order: the first that fits wins. They are `planned` until
built. Until then the shipped requirements below still say what happens; where one of these
says otherwise, build to these.

- **UX-ASK-1** `planned` Wenlan asks first before: deleting for good; a change to saved
  keys, sign-in or team access; publishing, or changing a page others read; changing a
  locked page; anything that changes what can run or gives more permission, also in a
  new version of a skill, in its header or in its text; a rule, skill or saved
  preference that takes away a limit or lets AI tools do more; more than 5 of the
  person's rule lines gone in a day. When the person already said exactly this in a
  chat, the last two kinds (a rule, skill or saved preference that takes away a limit or
  lets AI tools do more, and the rule lines) are not asked again: they go on and are
  shown (UX-ASK-5). The other kinds always ask, so a change that gives a tool real
  permission, or changes what can run, still asks. A change the person declined or undid
  is not asked again unless something new comes.
  Built so far, for a publisher's update of a skill whose new words take away a limit or
  let AI tools do more (UX-SKILL-43). Wenlan compares the text sentence by sentence
  without a model and asks in doubt: a limit about the person, or about what Undo does
  not take back (deleting, publishing, money, access), is gone, lost any of its words or
  gained a condition; a number in a limit went up; or new words name such an act. Moved,
  rewrapped or restyled text asks nothing. An unusual wording can be missed, more so in
  Chinese. In
  the person's own rules an AI tool's change waits when it takes out a limit line, or
  rewords it into one that no longer stops or asks, and changes almost nothing else: "it
  takes away a limit, "Never push to main without asking me."." Where the same limit
  stands more than once, each one counts. This is a floor, not the
  whole check. On 65 real rule changes of 60 days, 9 of which should ask, it caught 3
  and asked needlessly in none; too few for a rate. Their other rules and skills are not asked about by
  this comparison: on 129 real changes the comparison asked needlessly in 28 (2026-12-29). Planned:
  there it only chooses what a background AI reads, and that AI may never clear a
  question about a publisher's text, which could talk it into a yes. Tests
  `ux_ask_1_words_that_allow_more_are_found`,
  `ux_ask_1_moved_restyled_and_stricter_words_are_not`,
  `ux_ask_1_a_change_too_large_to_compare_asks`,
  `ux_ask_1_a_limit_line_taken_out_is_found`,
  `ux_ask_1_an_ai_tool_taking_out_a_limit_waits` and
  `ux_skill_43_a_new_version_is_taken_by_itself_and_can_be_undone`.
- **UX-ASK-2** `planned` Two notes that only look alike, a sentence that tells history
  ("in March we planned April"), and a change the person undid before are left alone,
  with no question and no message.
- **UX-ASK-3** `planned` When a source says something else than the person did, the
  person's words stay, the source stands next to them, and one press takes the source's
  version. An AI's own finding never replaces the person's words.
- **UX-ASK-4** `planned` A fact or decision nobody settled leaves the old text as it is,
  marked. The person is asked only when the answer is needed for what they are doing,
  one question at a time, with a pick. Without an answer the text and its mark stay.
- **UX-ASK-5** `planned` A plain change to a rule or skill, whoever made it, and the
  person's own words replaced by something they said later, go on by themselves and are
  shown with the old and new words and Undo. Built for a skill's text: the list of what
  Wenlan sent on gives the first changed sentences, how many more there are, and each
  tool left out with the reason (it does not have the skill, or the person keeps another
  version there). The terminal prints the words and names a tool that keeps its own. Tests
  `ux_ask_5_a_sent_skill_edit_shows_the_old_and_new_words` and
  `ux_skill_53_the_newest_copy_is_used_everywhere_with_undo`.
  On the Skills page such an edit of the person's own skill is, on the day it happened,
  one line over the tiles: "eli5 is now the same in all your tools. · See what changed ·
  Undo". The old and the new sentences open in place, all of them up to 30, with the
  names of other files that changed; a header that is only wrapped another way is no change. It is not a box, which is only for a question. It
  says "all your tools" only when that is so, and names a tool that keeps its own version.
  After Undo the line says what came back, or why it could not. Later the skill's tile says it,
  with Undo while it is kept. Tests in `SkillUpdatedLine.test.tsx`.
  On the one card of UX-CHAT-30 a skill whose newest text reached the person's tools
  outside this chat stands under the chat's own changes, "Skill updated meanwhile", with the old and
  the new words, where the text is now ("Now the same in all your tools."), and an Undo of its
  own that takes back only that skill. Two stand there; more are counted on the line of UX-ASK-6,
  where Show has their words. It is told once (UX-ASK-9), and the Skills page still lists it.
  When a skill changed again before a card showed it, the newest words stand there and the card says
  how often it changed before. After Undo it names the tool that keeps its own edit.
  When this chat changed the same skill too, one Undo would take back both, so it stands there without one.
  An answer the person gave on a skill's question is not told. A rule stands there the same way:
  one an AI tool changed ("Changed by Codex."), one added in a tool's own file that went to the
  others ("Added in Claude Code. Wenlan shared it with Codex."), one from the person's pages, and one Wenlan
  stopped sending. The two newest of rules and skills stand there, the rest are on the line. A rule
  the person said yes to is not told, and one changed again since has no Undo, as it would take the
  newer change back too. Not yet on the card: a command or a subagent changed outside the chat,
  and a skill updated by its author. Checked by
  `ux_ask_5_a_rule_changed_elsewhere_stands_on_the_card_with_its_own_undo`,
  `ux_ask_5_a_rule_changed_elsewhere_is_told_until_a_card_showed_it`,
  `ux_ask_5_a_rule_shared_from_one_tool_is_told_and_undone_from_a_card`,
  `ux_ask_5_a_skill_changed_elsewhere_stands_on_the_card_with_its_own_undo`,
  `ux_ask_5_a_sent_skill_edit_is_told_until_a_card_showed_it_with_its_undo`,
  `ux_chat_29_the_card_undoes_the_skill_save_it_shows` and
  `ux_ask_5 a skill changed outside the chat shows its old and new words and has its own Undo`.
- **UX-ASK-6** `planned` Everything else that is settled just updates, told in one line
  with a count and Undo. Built for pages on the one card of UX-CHAT-30: what
  another chat, another AI tool or Wenlan itself changed is one line under the chat's own
  changes ("Meanwhile: 3 pages updated, 1 added"), with Show for each page and an Undo that
  leaves the chat's own changes. The person's own edits, a change already undone and one
  they said yes to are not on it. A page the person also wrote on in between, or changed
  more often than Wenlan keeps versions of, is on it without Undo. Past 100 pages, or when
  reading them takes too long, the line ends in "and more", and the rest is not
  listed later. A page an AI tool archived is on it too, without
  what it changed there just before; one Wenlan archived by itself, or with no
  name recorded, is not.
  Skills and rules stand on their own (UX-ASK-5). Not yet on it: memories, About you (told in
  its own line, UX-YOU-2), and a page's new name, Space or folder, since a page's history
  does not say who changed those.
  Checked by `ux_ask_6_several_updates_of_a_page_are_one_change_with_one_undo`,
  `ux_ask_6_a_page_an_ai_tool_archived_is_told_with_its_undo` and
  `ux_ask_6 what changed outside the chat is one line, with a list and an Undo of its own`.
- **UX-ASK-7** `planned` "The person said it" means Wenlan finds the line in a message
  they typed: pasted text, a file, or an AI's report of what they said does not count.
  "Settled" means the person said it, or the source the sentence was written from says
  it. A source settles facts only, never a rule, a skill, a permission or the person's
  decision. A sentence an AI wrote on a page never becomes a rule (UX-SKILL-51).
  Proposed by the agents, not yet confirmed by Qi-Xuan. Wenlan learns from Codex itself
  which conversation a decision was typed in. When the line is not found, their own
  sentence stays and a suggestion waits on the page, also on a page in no Space. Tests
  `ux_ask_7_codex_names_its_conversation_in_each_call` and
  `ux_ask_7_their_sentence_stays_when_they_did_not_type_the_decision`.
- **UX-ASK-8** `planned` An update changes only the sentences the news is about; every
  other sentence stays letter for letter, and Wenlan never deletes a sentence by itself
  (UX-HAND-7). A page update by Wenlan's own background work goes on under UX-ASK-6 only
  once a test on pages not used to build it shows no damaged page in at least 100 (the
  number is proposed by the agents); 5 of 130 were damaged in the 60-day trial. Until
  then today's rules hold.
- **UX-ASK-9** `planned` A change made while the person is away is shown in their next
  chat. Proposed by the agents, not yet confirmed by Qi-Xuan: it also stays in Activity,
  with Undo where UX-CLI-19 allows it. Built for pages: Wenlan remembers what a card
  was given, so a change is told by whichever chat shows a card first and not again; nothing
  is told on the first day, and a chat held to one Space ticks off only what it showed. Two
  chats that draw a card at the same moment, a card Wenlan got no clear answer for, or a chat
  whose own card comes after another chat told its change may tell it twice. A chat stopped
  before its card appears loses the line; the change stays in the page's history.
  Checked by `ux_ask_9_a_change_is_told_until_a_card_showed_it` and
  `ux_ask_9_a_refused_write_does_not_hide_what_another_tool_changed`. Not yet: a chat that
  changes nothing itself shows no card, so it does not tell.
- **UX-ASK-10** `shipped` For now, Wenlan updates pages only after a new decision, a
  corrected fact or an edited file. All other pages stay as they are, marked as out of
  date (Qi-Xuan, 2026-12-29, on the card "Run the page update test a fourth time, with
  Wenlan doing less by itself?": "Yes, start with the simple cases"). So, in Steep, in a
  chat and in Wenlan's background, a page waits, and says why, when: a source of it was
  removed, forgotten or put on hold and nothing that stands took its place; a line it
  uses is gone from its source, and neither a new wording of it there nor a new decision
  came instead; all that is new is a memory that is no decision and is not about
  anything the page says (one that is may correct it: the AI that reads both tells, and
  where it finds nothing to correct, a chat leaves the page marked); or only a page it
  builds on changed. For the same reason Wenlan adds a newly saved memory to a page that
  exists only when it is a decision (UX-HAND-12); the rest is offered under "Not written
  yet". When Wenlan can't tell, the page waits. A page that waits for one of the first
  two is not changed by a new decision or by changed code either. "Update from sources",
  which the person presses, does what it did. On the page itself, one that
  waits says "This page may be out of date.", after a press that changed nothing too, and
  names the AI tool only where the tool would update it. A chat often saves a correction as a plain
  fact that does not say what it corrects, so in a chat, and not yet in the background, such
  a fact is also checked against the closest pages that say something about the same
  thing, and an AI tells whether it corrects them. A page that has newer word on the
  same thing is not asked about an older fact. Every fact and decision saved is looked
  at, in order, and what is not yet looked at counts as still to check. A check is shown
  every line of a page, headings too, and a page with a line that was not shown is
  marked; so is one whose title still says the old thing. A line the AI called wrong
  stays open until it is changed or the AI says it is right after all, and a line that
  has the old value too is asked about; without an answer the page keeps its mark. What
  a check could not put right is shown with the page's sources to whoever reads the page
  next, so the mark does not go unseen. In Steep, what the user decided is never called
  unverified, and the old statement does not stay beside the new one. How Wenlan reads
  "simple" here is proposed by the agents, not yet confirmed by Qi-Xuan. Each other case
  opens after its own test and their yes.

What waits today for safety still waits, such as hidden characters, text that looks
like a key, a change that would replace newer lines, a tool's file under review, and a
rule given to more tools (UX-CHAT-19).

Check, on a test library: (1) the rule "ask after two tries" becomes "carry on": asks;
typed in a chat first: goes on, shown. (2) A publisher's skill text widens when to use
more permission: asks. (3) A saved email contradicts the person's date: their words
stay, one press takes the email's. (4) They type a new date: their old sentence updates,
shown. (5) Two look-alike notes: nothing. (6) A pasted "I said yes": still asks.

When built, these replace parts of UX-WHO-2, UX-HAND-7, UX-HAND-9, UX-CHAT-5
(a newer version of a confirmed preference), UX-CHAT-7 (point 4), UX-CHAT-19, UX-MEM-7,
UX-SKILL-36, UX-SKILL-43 (a new version's text now counts too), UX-SKILL-45 and
UX-SKILL-50. The PR that builds a part changes that requirement.

Built so far for UX-ASK-5: the person's own sentences on a page, in a Claude Code or Codex
conversation (UX-WHO-2). The old and the new sentence come first in what the AI tool
is told, and the call that takes them back is one it has listed, named with all it
needs (`ux_hand_9_a_check_names_each_page_it_changed_and_the_way_back`).

Built so far for UX-ASK-8: when a memory or a decision changed, Wenlan's
background corrects one sentence at a time or adds a passage (UX-HAND-7,
UX-HAND-12). When an AI tool brings a page up to date with Steep, every sentence
the page had is still there, moved or touched up, or the tool says why it goes: no
longer true, said elsewhere, repeated, or its source is gone. It quotes what shows
it: the source's words that say otherwise, or the page's sentence that says the same,
and Wenlan checks that the words are there, that no source as new as that one still
says the sentence, and that a source called gone is gone. One that goes unsaid is named and nothing is
saved. The tool reads each source whole, and hears when one was forgotten. The
reasons are kept with the page's version, which can be undone; the screens do not show
them yet, and an update that waits as a card does not keep them. When a source was
removed, a sentence that cites only that source needs no reason. The four reasons are
proposed by the agents, not yet confirmed by Qi-Xuan. Not covered yet: a page written again
because its code changed, a page made from files alone, a locked page (its update is
a card), diagrams, a page an AI tool edits outside Steep, whether the quoted words
really say otherwise, and rewording a sentence the news does not mention, which is
asked not to happen but not stopped. A sentence, list item or line of code
that a source said and no source says any more, or not with as many of its words, is named to the tool, whether it cites
one or not, and the page is not marked up to date while it is there in those words,
also not when Wenlan's background or a chat checks it one sentence at a time.
When a source is gone, so is every line of the page that no source left says, except
on a page that also rests on code. A line whose words can't tell (a very short one, one
in another script than the sources left, or one citing a link that is still there) is
named apart, and may stay. To know this, Wenlan keeps fingerprints of the
page's own lines when a source changes, never the source's words. Not noticed when a
source only changed: a "not" it gained, the smaller half of a line written from two
sources when it has no number, a very short sentence, one in another script than its source, one the page had said in quite
other words, and a heading left empty, which the tool is only told of. A sentence that
stood twice before the update stays twice. When a value was changed in one sentence and the page still has the old one in
another about the same thing, the tool is asked once. The tool answers for the
sentences it writes, not for old ones its sources never said, and a refusal names each
sentence it is about. Tests
`ux_ask_8_a_page_that_says_what_its_source_cut_stays_marked`,
`ux_ask_8_a_value_left_in_another_place_is_asked_about_once`,
`ux_ask_8_an_update_may_not_leave_out_a_sentence`,
`ux_ask_8_what_counts_as_left_out`,
`ux_ask_8_a_long_source_is_read_to_its_end`,
`ux_ask_8_uncited_lines_from_a_cut_part_are_named`,
`ux_ask_8_each_line_of_what_went_is_named_and_no_other`,
`ux_ask_8_a_line_wenlan_cannot_check_keeps_the_page_marked`,
`ux_ask_8_a_repeated_sentence_stays`,
`ux_ask_8_a_page_that_says_what_its_source_took_back_stays_marked`,
`ux_ask_8_a_line_from_two_sources_with_one_old_number_stays_marked`,
`ux_ask_8_the_tool_hears_that_a_source_was_forgotten_and_what_rested_on_it` and
`ux_ask_8_only_what_a_gone_source_said_may_go_with_it`.

原文：Qi-Xuan 2026-12-29（"most of the stuff just get updated, even the things I saved. But
the hard part is, how do we know what worth the attention to review"；"Usually my saying
weighted more, but open to the clear facts or sources..."；chose "Yes, build it" on
"Build Wenlan to update, show and ask by this rule?"）。The full proposal was shown with
that question; two counts were corrected afterwards (14 to 13, about 11 to about 10).

## Team member view

- **UX-TEAM-MEMBER-1** `shipped` A joined team's published pages appear live on that team's own side (UX-TEAM-MEMBER-6), where the list of Spaces has whole-team pages first and the remaining pages grouped by Space, and never beneath Private; the rows are read-only and have no page or Space management actions.
- **UX-TEAM-MEMBER-2** `shipped` Opening a joined team page shows its title, body, publisher line and read-only label; a citation the publisher did not share reads as 「私人來源」/「私人来源」/"private source" without exposing its text.
- **UX-TEAM-MEMBER-3** `shipped` When a team server cannot be reached, the member view says only the localized plain-language unreachable message and offers Retry; it does not expose a URL, id, path or error code. When the server answers but the page was withdrawn or the person lost access to it, the page says "This page is no longer shared with you." and offers no Retry.
- **UX-TEAM-MEMBER-4** `shipped` After joining, the app invalidates the live joined-library read so newly visible team pages do not wait for a sync loop.
- **UX-TEAM-MEMBER-5** `shipped` A joined team page with no citations shows no Citations heading.
- **UX-TEAM-MEMBER-6** `shipped` On a joined team's side, Home and Docs list that team's published pages (newest send first, with their Space or "Whole team", publisher and time), read-only, opening the team's copy; Docs never says "No pages yet" while the team has pages. The team this computer hosts works the same on its own side: the pages published to it are in its Home, Docs, Spaces and search, each once. Private shows none of them. The window shows one side at a time, Private or one team, in the app and in the person's own browser, and shows no page until it knows which Spaces belong to a team. 原文：選擇卡「Yes, update them」（2026-12-23 19:46Z，問：把規則改成新左欄的樣子）；「Yes, change the rule」（2026-12-24 04:02Z，問：自己的團隊列表要顯示發布給它的頁面）
- **UX-TEAM-MEMBER-7** `shipped` A view-only team member sees View only by the team name, readable Spaces without New, and no prompt to start writing; page info shows no broken time or sections the team cannot provide. Tests: `team.test.ts`, `TeamAccountMenu.test.tsx`, `SpacesOverview.creation.test.tsx`, `PagesOverview.test.tsx`, `PageDetail.team-member.test.tsx`.
- **UX-TEAM-MEMBER-8** `shipped` When the team server no longer accepts a member's link (they were removed, or a new link was made), the team's pages, Settings › Team, `wenlan team status` and `wenlan team rules received` say the link stopped working and to ask the team's owner for a new one, with no Retry. Settings › Team names every joined team and offers to leave one that someone else owns. A team page opened then says the same. Tests: `joinedLibrary.test.tsx`, `TeamSection.test.tsx`, `team_cli.rs`, `TeamJoinedPage.test.tsx`.

## Handoff between AI sessions

- **UX-HAND-1** `shipped` One Space has one Brief, with one versioned
  person-facing line and optional AI-facing details per Brief item. Details
  hold the goal, decisions and why, failed attempts, unknowns, and next step.
  Brief items stay on the Brief and are not things (UX-HOME-6);
  linking one to the conversation's thing is a follow-up. The terminal and MCP read and
  write that same Brief, and the app shows it (UX-SPACE-1); `handoff` is the write verb over
  HTTP, CLI, and MCP.
  Tests `ux_hand_1_handoff_route_uses_the_shared_brief_write_contract`,
  `handoff_add_makes_no_thing_and_replay_stays_single`,
  `handoff_origin_migration_marks_existing_items_confirmed`,
  `handoff_details_round_trip_and_edit_without_details_preserves_them`,
  `handoff_command_posts_the_same_file_twice_with_one_operation_id`, and
  `handoff_tool_posts_the_shared_write_shape`.
- **UX-HAND-2** `shipped` At 80% context use, or when the person asks to hand
  off, the AI doing the work writes the handoff. The 80% Stop-hook reminder
  appears only once in a Claude Code or Codex session.
  Test `ux_hand_2_stop_reminder_is_wired_to_its_behavioral_test` and
  `plugin/hooks/test-handoff-reminder.sh`.
- **UX-HAND-3** `shipped` If a conversation stops without a newer handoff,
  after 50 minutes Wenlan fills its last item from the prior line and details
  plus the later local conversation. When the everyday model is available it
  writes a new bounded line and details. Without a model, or if generation
  fails or repeats a normalized 40-character transcript run, the line stays
  unchanged and only a bounded transcript excerpt goes into details; raw
  transcript text never goes into the person-facing line.
  The item says "Filled in by Wenlan" (「Wenlan 補的」) and is not confirmed;
  the next real handoff replaces that fill.
  Tests `ux_hand_3_idle_fill_is_replaced_by_a_real_handoff`,
  `idle_fill_uses_model_for_line_and_details_without_copying_raw_transcript`,
  `idle_fill_rejects_model_output_that_echoes_the_transcript`, and the
  `UX-HAND-3` Space Brief component test.
- **UX-HAND-4** `shipped` A stale item version conflicts and never overwrites
  the newer line. Retrying the same operation id applies it once and does not
  change the version again.
  Tests `ux_hand_4_stale_item_conflict_does_not_overwrite_and_unrelated_mutation_applies`
  and `ux_hand_4_replay_is_idempotent_and_digest_mismatch_conflicts`.
  A refused write to a team page tells the AI tool to read the page again and
  make its change in that text, so the other tool's lines stay (proposed by the
  agents, not yet confirmed by Qi-Xuan). Test
  `a_refused_team_page_write_sends_the_ai_back_to_read`.
- **UX-HAND-5** `shipped` Starting a Claude Code or Codex session
  automatically brings in each Brief item's one line and id, capped at about
  2,000 tokens. If Wenlan is down, the hook exits successfully and prints
  nothing, except one line when a handoff file waits in the project
  (UX-HAND-6). A normal `brief` read omits every item's details; passing an
  item id returns details for that item only.
  Test `ux_hand_5_session_start_brief_is_wired_to_its_behavioral_test` and
  `plugin/hooks/test-brief-context.sh`; server test
  `brief_omits_details_by_default_and_returns_only_requested_item_details`.
- **UX-HAND-18** `shipped` A single `brief` request with a topic in the
  terminal or an AI tool finds matching saved context in the selected Space
  even before its first handoff. When the topic matches exactly one open
  item, its details come too, without the agent knowing its id. Plain reads and explicit
  item requests keep UX-HAND-5. Reading never creates a Brief.
  Owner words: "Ideally whether it's a one-off agent or long-lived session,
  we should provide necessary context" (2027-01-01, on fixing both gaps).
  Test `ux_hand_18_topic_finds_saved_context_and_item_details`.
- **UX-HAND-6** `shipped` A failed save is never reported as saved. When the Brief
  changed since it was read, the terminal says what of a handoff or Brief update was not
  saved and what to do, and ends as a failure, also when only a part was refused. One
  refused while it waited in the queue is kept, also when it is sent again. An add
  left out as already present with non-empty details is reported as unsaved, and a
  waiting request that contains it is kept. If the daemon is unreachable, the terminal
  says the handoff is in the project
  folder and names the file. SessionStart imports pending files from that
  project root only after resolving the same project Space, preserving
  operation ids. Each file is atomically claimed before posting; a replacement
  written while the request is in flight stays pending. Successful or duplicate
  claims move without overwrite into a real, non-symlink `imported/` directory;
  malformed, mismatched, conflicting, or symlink files stay pending with a
  one-line note, and the import ends as a failure. It says how many lines the Brief
  already had.
  Tests `ux_hand_6_a_refused_change_is_never_reported_as_saved`,
  `dropped_add_details_are_named_with_next_steps_even_with_conflicts`,
  `ux_hand_6_a_waiting_handoff_that_was_not_taken_ends_as_a_failure`,
  `ux_hand_6_offline_file_is_project_local_and_same_operation_is_stable`,
  `import_pending_moves_success_replays_once_and_keeps_bad_file`,
  `import_pending_requires_the_resolved_matching_space`,
  `import_pending_claims_before_posting_and_leaves_a_replacement_pending`, and
  `import_pending_refuses_symlink_files_and_archive_directories`.
- **UX-HAND-7** `shipped` A handoff changes the Brief only. It does not write a
  memory, a page, any AI tool's memory files, or `AGENTS.md`. Pages stay
  current another way, and nobody has to start it. When a source of a page
  changes, Wenlan by itself does not write that page anew (UX-HAND-12 names the
  two exceptions): it changes only what the source now contradicts, and adds
  what is new as in UX-HAND-12. With automatic organizing off nothing is added
  by itself, and the page stays marked. A settled decision is one
  that replaced an earlier memory, or one the person said yes to (confirmed, or
  saved with their own words); words that only look alike never count, and
  something only considered changes nothing. Wenlan checks it against the pages
  that cited what it replaced and the few closest pages in the same Space, and
  changes only a sentence it contradicts; every other sentence stays letter for
  letter. Wenlan never deletes a sentence by itself, nor suggests deleting it: a
  change needs a new sentence, and must quote the words it corrects and the words
  of the decision that say otherwise. Only Claude, or the person's own Claude Code
  or Codex, makes these changes. A model on this computer or behind an address of
  the person's own changes none: the sentences of a page with a source that was
  replaced or edited then stay as they are, and the page stays marked, until
  the person runs Steep in an AI tool. So does a page with a source that is gone or cannot be read, a changed
  file beside other sources, or news that could not be added, and one that
  follows another page: a page is called up to date only when all of that is
  settled. A change someone undid is not made again for
  the same decision. Wenlan does this check before it turns to other outdated pages. A page whose
  whole update was refused catches up the same way. At night Wenlan also checks
  the pages a session read through recall. Which sentences change and which
  only get a proposal: UX-WHO-2. A replacement that waits for the person's OK
  (a confirmed preference, tool problem or lesson, or any memory when the tool
  is not fully trusted) changes no page until they give it. A page shared on
  its own, and the closest pages of a Space shared with other people, are not
  touched unless they cite it. With automatic organizing off, a conversation
  does it (UX-HAND-9). Tests
  `ux_hand_7_a_sentence_no_decision_contradicts_is_never_deleted_or_changed`,
  `ux_hand_7_a_model_not_seen_to_tell_them_apart_changes_no_sentence`,
  `ux_hand_7_a_page_that_waits_is_not_rewritten_when_its_decision_changes_again`,
  `ux_hand_7_a_page_that_waits_does_not_grow_with_a_model_that_may_not_correct_it`,
  `ux_hand_7_handoff_writes_no_memory_rows`,
  `ux_hand_7_a_replaced_decision_changes_only_the_sentence_it_contradicts`,
  `ux_hand_7_a_corrected_sentence_cites_the_decision_and_its_file_is_current`,
  `ux_hand_7_a_corrected_sentence_cites_a_decision_new_to_the_page`,
  `ux_hand_7_a_change_that_was_undone_is_not_made_again`,
  `ux_hand_7_a_stuck_page_catches_up_with_a_decision_it_never_cited`,
  `ux_hand_7_a_long_page_is_checked_over_several_turns`,
  `ux_hand_7_an_edited_source_changes_only_the_sentence_it_contradicts`,
  `ux_hand_7_an_edited_source_leaves_the_page_to_an_ai_tool_when_the_model_may_not_correct_it` and
  `ux_hand_7_only_a_settled_decision_reaches_the_pages_close_to_it`; the
  project-file test bounds the offline write to the one handoff file.
  原文：「Yes」（2026-12-24 18:03Z，回答：把三個缺口當作 0.24.3 之後那一版的目標，第二項「Any saved decision fixes just the sentences it contradicts」）
- **UX-HAND-8** `planned` In a team Space, only a writer may hand off. Private
  conversation text never enters a shared Space. Idle fill already skips team
  and folder-shared Spaces, rechecking after model generation, and hosted MCP
  withholds `handoff`; the hosted member route does not yet expose
  `/api/handoff`, so there is no write-grant path to test yet. Tests
  `idle_fill_rechecks_when_space_becomes_shared_during_generation` and
  `idle_fill_shared_space_list_includes_folder_shared_spaces` cover the private
  transcript boundary.
- **UX-HAND-9** `shipped` With automatic Steep off, pages still catch up with a
  changed decision: the person's next Claude Code or Codex conversation does the
  check of UX-HAND-7 as the last step of the person's first request, before it
  writes the answer, so the answer comes once, with one line under it on what
  changed, or nothing when nothing did. One page after a short request, at
  most three after a long one, so the answer is not held up long. It gets one question at a time, with the
  decision and the sentences of one page. Wenlan writes the change, so the
  conversation can touch only a sentence it was shown, under the same rules for
  the person's own sentences, locked pages, shared Spaces and undo. One that
  stops halfway leaves the rest for the next; while one is at it no other is
  asked, and only the first answer to a question counts. The conversation is asked when it starts by the Wenlan plugin or hooks,
  or with the Brief when the tool is connected without them. Each reply names
  the pages changed so far, and one page has one way back. One held to one
  Space checks none. A switch of its own, on by default, turns this off
  (`wenlan steep in-chat off`, or Settings under the On demand choice); `wenlan steep status` says how much waits. With
  automatic Steep on, UX-HAND-10 decides. Tests
  `ux_hand_9_a_conversation_corrects_only_what_a_decision_contradicts`,
  `ux_hand_9_a_page_changed_twice_has_one_way_back` and
  `ux_hand_9_a_check_names_each_page_it_changed_and_the_way_back`.
  原文："Sounds good, so eli5 the chmages"（2026-12-26 03:43Z，回答：I'd build it and use that test to judge it. OK to start?）；"I like the idea, so keep going"（2026-12-26 03:46Z，看過開關怎麼分工之後）
- **UX-HAND-13** `shipped` With automatic Steep off, Claude Code may write up
  to three new pages from saved material that is in no page yet, and one when
  the request is short: just before its answer, with one line about them under
  it, or nothing about it when it wrote none. The answer to the person's own request always comes last, so no helper works
  on after it. `wenlan steep in-chat off` turns it off. Test (what it is told)
  `plugin/hooks/test-session-pages.sh`.
- **UX-HAND-17** `planned` When a Claude Code or Codex chat saves a decision that
  replaces an earlier one, that same chat brings the pages
  it made wrong up to date, before it writes its answer and without being asked. The
  save hands it the first page; it says which sentences no longer hold, and Wenlan
  writes the change. The answer then names each updated page with one Undo for all of
  them, old and new words where the sentence was the person's own, and says what
  still waits and why. The answer may come a little later for this.
  Proposed by the agents, not yet confirmed by Qi-Xuan: at most three pages in that
  chat, the ones that rest on the earlier decision first, then the closest in the
  same Space, up to eight in all; the ones it does not reach wait their turn, and the
  next chat takes them first. No page is marked done because a chat ended. A decision
  with no page to look at costs no extra step. From a web chat, the pages still wait
  for a Claude Code or Codex chat, and where automatic Steep corrects sentences by
  itself it does this instead. Who may be changed without asking follows UX-ASK-1
  to 8; the switches, locked pages, shared Spaces and private text follow UX-HAND-7,
  9 and 10. An open page updates in place (screens: their own rule). It stays off
  until the update test on at least 100 pages nobody built it with passes, and the
  added wait is measured then.
  Built so far, switched off: the save in Claude Code and Codex, the pages that wait,
  and the decision on each page version it changed. Undo takes back every page when
  the person says undo in that chat; one button for all of them is not built. A chat
  that answers before the check is over is told which pages are not checked yet, and says so. On one
  page, every sentence that rests on the earlier decision changes with the others or
  none does: where a reason for the old choice, a quotation or a drawing would still
  argue for it, the page stays as it was and marked, and an AI tool brings it up to
  date with Steep. Wenlan puts the new words where the wrong ones stand and changes
  nothing else of a sentence; a line of code with the old value changes too, with every
  number and bracket of it left, or not at all where one reads as a citation. When a page
  stays as it was, the answer says so once, as one that waits for a later run, and the same
  question about the same text is not asked again. A check no chat answers keeps nobody
  from rewriting the page when the person asks for it. Where one of the sentences is the
  person's own, they are asked about that one as before, and one they said no to keeps
  the page as it is, still marked. A decision in no Space goes with the pages in no Space, and a
  decision that replaces one is saved in the earlier one's Space unless another was
  named or other people read that one. The first test on new pages (12-29) damaged 3
  of the 10 pages this way changed; the second, on 47, damaged none, but 9 kept
  something wrong and were called up to date, nearly all with a decision in no Space;
  in the third, 21 were right, 2 damaged, 5 kept something wrong and were called up to
  date, and 68 stayed as they were, marked.
  Tests
  `ux_hand_17_code_with_the_old_value_changes_too`,
  `ux_hand_17_a_correction_in_code_leaves_every_other_character`,
  `ux_hand_17_what_the_first_answer_found_is_not_lost_when_asked_again`,
  `ux_hand_17_the_same_question_is_not_asked_twice`,
  `ux_hand_17_a_check_nobody_answers_blocks_no_rewrite`,
  `ux_hand_17_a_decision_in_no_space_reaches_the_pages_in_no_space`,
  `ux_hand_17_a_replacement_lands_in_the_space_of_the_old_one`,
  `ux_hand_17_all_that_rests_on_the_old_decision_changes_or_nothing_does`,
  `ux_hand_17_a_quotation_that_still_says_the_old_thing_keeps_the_page_as_it_is`,
  `ux_hand_17_a_sentence_it_did_not_name_is_asked_about`,
  `ux_ask_8_a_correction_keeps_the_rest_of_the_sentence_word_for_word`,
  `ux_hand_17_a_decision_saved_during_a_check_still_waits`,
  `ux_hand_17_the_chat_that_changes_a_decision_fixes_its_pages_and_names_the_rest`,
  `ux_hand_17_a_chat_that_ends_early_marks_nothing_done`,
  `ux_hand_17_a_saved_change_brings_its_page_to_the_same_chat` and
  `ux_hand_17_a_check_says_which_pages_still_wait_and_why`.
  原文："Agree all and also consider the web UI experiences"（2026-12-29 04:21Z, on the journey list whose change 1 reads "Change your mind once, and see it finish. The chat where you say it also fixes the pages it made wrong", with "the answer comes a little later"）
- **UX-HAND-10** `shipped` With automatic Steep on and an AI for pages that is
  not Claude (on this computer, or at the person's own address), or none
  chosen, the background leaves the sentences a newer decision made wrong, and
  the pages wait, marked outdated. A switch, off by default, lets the person's next Claude Code or
  Codex conversation correct them as in UX-HAND-9: "Let chats correct pages" in
  Settings, under the AI chosen for pages, or `wenlan steep in-chat on`. Both
  say, before and after it is turned on, that the pages those chats check go to
  Anthropic or OpenAI. It is apart from the switch of UX-HAND-9: a yes given with no
  AI of one's own does not count here. Test
  `ux_hand_10: beside a model of their own, chats correct pages only once switched on, and the screen says where the text goes`.
  選擇："Add a switch, off at first"（2026-12-26 23:22Z，問題：May Claude Code and Codex correct pages when the background AI runs on-device?）；原文："Off by default for the users but on for me"（2026-12-26 23:22Z）
- **UX-HAND-11** `shipped` With automatic Steep on, Settings says that Wenlan
  can send your Claude Code and Codex chats and memories, and some of your
  pages, to Anthropic or OpenAI, whatever AI is chosen for everyday work and
  pages. It never says that everything stays on this computer. Test
  `UX-HAND-11: says chats, memories and pages can leave even when every job runs on this computer`.
- **UX-HAND-12** `shipped` When a new memory joins a page Wenlan wrote, Wenlan
  only adds text: a short passage that cites that memory, after the paragraph it
  fits best. Every sentence, heading and source mark the page had stays as it
  was. The passage is in the memory's language. A
  memory the page already covers, or one that is about something else, should
  change nothing, and an answer the memory does not back is not used, nor a
  sentence with a number the memory does not say. A model
  that is not Claude (on this computer, or at the person's own address) cannot
  tell well enough what belongs on a page, so by itself it adds nothing to one, puts no
  source on it and does not write one again whose code changed: it writes new pages, a page whose source changed stays whole and says that
  an AI tool can update it, one whose code changed is offered to the next AI
  tool that steeps, and what belongs on a page that exists is listed
  under "Not written yet" and offered to the next AI tool that steeps. A model
  that may judge reads each memory that waits to join a page against that page
  before it writes anything from it, and leaves it out unless it clearly belongs;
  what is left out keeps waiting, or stays listed as a source if it already
  was one. It has to name a line of the page the memory would
  stand next to, and judges by what the page said before such additions, so one
  that slips in does not let in more like it. (How this is judged is proposed
  by the agents, not yet confirmed by Qi-Xuan.) A newer
  decision that contradicts a sentence is UX-HAND-7's work. The same holds for
  a memory put on a page later by Wenlan, an AI tool or a person, and for what
  an edited one says that is new, on a page the person edited too; every source
  stays on the page. "Update from sources" does the same, as much as
  fits in a few minutes, with nothing to confirm first; an AI tool asks before
  it does so on a page made from files alone, which is written anew. On a page
  that follows other pages it makes a card. Two pages are
  still written anew, asked or not: one made from files alone, which
  follows them, and never with a version shorter than the page; and a locked
  one, where the result is only a card. Tests
  `ux_hand_12_a_new_memory_only_adds_text_and_every_citation_keeps_its_source`,
  `ux_hand_12_a_memory_with_nothing_new_or_off_the_subject_leaves_the_page`,
  `ux_hand_12_only_what_belongs_on_a_page_of_that_name_is_put_on_it`,
  `ux_hand_12_a_memory_that_does_not_belong_on_the_page_adds_nothing`,
  `ux_hand_12_a_number_the_memory_does_not_say_is_not_added`,
  `ux_hand_12_a_page_is_judged_without_what_was_added_to_it`,
  `ux_hand_12_memories_put_on_a_page_only_add_to_it`,
  `ux_hand_12_update_from_sources_keeps_every_sentence`,
  `ux_hand_12_closeness_puts_nothing_on_a_page_unless_the_model_may_judge`,
  `ux_hand_12_a_new_page_on_a_subject_that_has_one_changes_nothing`,
  `ux_hand_12_a_page_that_has_some_of_the_memories_gets_the_rest_only_from_a_model_that_may_judge`,
  `ux_hand_12_a_model_that_may_not_judge_a_page_does_not_rewrite_it_for_changed_code`,
  `ux_hand_12_a_page_the_person_edited_gets_what_its_source_adds`,
  `ux_hand_12_a_decision_put_on_a_page_that_never_had_the_old_one_is_added`,
  `ux_hand_12_a_model_that_may_not_judge_a_page_leaves_it_as_it_is`,
  `ux_hand_12_a_model_that_may_not_judge_a_page_puts_nothing_on_it`,
  `ux_hand_12_a_model_that_may_not_judge_a_page_does_not_grow_it`,
  `UX-HAND-12: a page only an AI tool can update says so, and is not called failed`,
  `a_page_with_a_forgotten_source_stays_as_it_is_and_marked` and
  `grow_page_keeps_every_byte_the_page_had`.
- **UX-HAND-14** `shipped` One read is enough for an AI tool to begin. Reading
  the person's shared rules also gives the names of the rules read only when
  they fit, the names of the skills, and the current work: the last session and
  the newest open items of this Space, or the Space names when none is set,
  the one worked in last first and named as such.
  Each comes with a line on when to use it, shorter or left out when there are
  very many; the text stays one read away by
  name, and the lists stay short enough to show. When a part cannot be read,
  the rules still come and say how to read that part. The rule text was written
  by AI. Owner words: "Yes, all
  three" (2026-12-27, on the sketch "one read for agents").
  Tests `ux_hand_14_one_read_brings_rules_skills_and_current_work`,
  `ux_hand_14_the_rules_come_even_when_nothing_else_does`,
  `ux_hand_14_with_no_brief_the_space_or_the_space_names_come`,
  `ux_hand_14_the_owners_web_app_gets_the_built_in_skill_too` and
  `ux_hand_14_every_skill_is_named_within_the_budget`.
- **UX-HAND-15** `shipped` One short new decision goes into the page it belongs to:
  the person's AI tool reads the page and may add it, by that page's exact title
  and in its own Space, but never makes a page of it alone. Anything else, short or
  long, is not added to a page that exists until UX-ASK-10 lets more pages be
  updated: it would only mark a page that is right. It stays under "Not written yet".
  When an AI tool has seen the short facts that wait and left them, they start no
  other run until a new or changed fact comes, or a page is added,
  removed, renamed or moved to another Space (an edit of a page's text does not
  count; as built, proposed by the agents, not yet confirmed by Qi-Xuan), so nobody pays each night
  for the same answer; asked for, the list still shows them. It has seen them once it says it
  is done with the list and no page came since it read it, so one that broke off leaves them to the next; one that never
  says so counts when a second run has read the same. Automatic Steep
  leaves such a fact to the AI tool. Proposed by the agents, not yet confirmed
  by Qi-Xuan. Tests
  `ux_hand_15_one_short_item_joins_its_page_but_makes_none`,
  `ux_hand_15_what_no_update_would_write_in_marks_no_page`,
  `ux_hand_15_only_a_run_that_finished_marks_what_it_left` and
  `ux_hand_15_short_items_a_run_left_start_no_run_until_something_is_new`.
- **UX-HAND-16** `shipped` Pages and facts that wait for Steep are the AI tool's
  work: it brings them up to date and names the pages in one line, or leaves
  them for a later run and says so only when asked. It never tells the person to
  run Steep, except in the first steps of a new library. Proposed by the agents,
  not yet confirmed by Qi-Xuan. Tests
  `ux_hand_16_what_waits_for_steep_is_never_handed_to_the_person` and
  `ux_hand_16_what_a_check_could_not_finish_is_not_handed_to_the_person`.

## Home

- **UX-HOME-1** `shipped` Home opens with one quiet line naming what last
  night steeped, with a visible Replay; steeping spans every Space and the
  Library, so the line sits above them. Then your Spaces: the one whose pages
  changed last leads, set large; under it starred Spaces, then the rest, each
  used-last first. Then the pages edited last. "What you're working on" is an experiment, off
  until you turn it on in Settings, Experiments (a tab of its own); on, it leads home instead
  of the Spaces, and search finds things only while it is on. Either way
  Wenlan keeps sorting conversations into things and steeping them each night
  in the background.
  原文：打開 app 的第一屏是「正在做的事」，每件一句做到哪，點進去就是那件事。
  「这个功能比较鸡肋…先把它给改成是 experiment，然后首页的话就是专注的先放空间跟 wikis 就好了…然后留下那个今晚的那个沉淀的东西」（2026-11-10 07:41 PT）；選擇卡「只藏画面，后台照跑」（2026-11-10 08:08 PT）；Fable 設計稿「可先這樣」（2026-11-10 10:24 PT）：沉淀「不只是发生在空间或者是 Wiki」，实验功能「要有自己额外的一个 tab」；「最近空間？」「最近＋星標一起考慮」（2026-11-10 11:12 PT）
- **UX-HOME-2** `shipped` Home shows no counts: no number of sources, pages,
  archived pages or conversations.
  原文：首頁沒有任何計數：來源數、頁數、封存數、幾段對話都不放。
- **UX-HOME-3** `shipped` Below "what you're working on" are the pages you
  edited last. Home has no thumbnail of the mind map or the big map; maps stay
  inside pages. "What you're working on" shows only when there is something.
  The recent list holds pages you edited and pages the AI newly wrote (quietly
  marked as the AI's); the AI's small edits to old pages don't put them there.
  An unnamed thing is still being organized and is not a Home card. Keep its
  record, but show it only once it has a name a person can recognize; do not
  replace it with an older Brief or ask the person to dismiss a placeholder.
  原文（2026-10-31 選擇卡）：正在做的事 + 最近編輯，不放小圖。選擇卡「你改的 + AI 新写的」（2026-10-31 17:16）
- **UX-HOME-4** `shipped` Check results and source updates are not on home.
  原文：檢查結果和來源更新不放首頁。
- **UX-HOME-5** `shipped` A thing with no new conversation
  for a week leaves "what you're working on". Wenlan does not guess whether a
  thing is done; each card has "Don't show", which takes it off home at once.
  Either way it is not deleted: search still finds it, and its next
  conversation brings it back. There is no cap: home lists six, and "See all"
  opens the rest in place, without a count.
  原文：選擇卡「显示，安静 2 周后离开」（2026-11-02 23:40）；「我很担心我设上限会出现什么问题」（2026-11-02 21:53）；選擇卡「安静 1 周 +「不用显示」」（2026-11-03 02:46）；「我有点担心会 over engineering…第一性原理就是UI UX」（2026-11-03 02:39）。
- **UX-HOME-6** `shipped` "What you're working on" holds only your own work,
  read from your conversations, in plain words. A Space Brief item an AI tool
  wrote in its handoff stays on that Space's Brief and in search, not on home,
  and a handoff's summary of a whole Space is never one thing's line. Titles
  and lines carry no pull request numbers, commit hashes or dates. A title or
  steeped name is written out whole: only the window's width cuts it, and a
  card title takes two lines before it is cut.
  原文：選擇卡「只放对话来的事」（2026-11-06 04:08，問：首页「正在做」还要不要放 Space Brief 里的条目）；「我以為 brief 一直沒有和正在做的事給討論好邊界」（2026-11-06 04:09）；「可以啊，總之這三點都要修掉，還有左上的 icon 都卡在一起」（2026-11-06 03:47，回覆：首頁「正在做」被 AI 的工作紀錄填滿、帶 PR 號和 commit、標題和「今天沉澱」被截斷）
- **UX-HOME-7** `shipped` Home says nothing about what Automatic tried to
  write as a page and set aside: it needs no one, since Automatic tries an
  item again when it changes. Activity lists it under "Not written yet", one
  row per group with its name and why it was set aside, and a "Try again"
  that gives that group back to Automatic. A group whose page already exists has no
  "Try again", no group has one while no AI can write pages, and groups from before
  reasons were kept are one line with their count (as built, proposed by the agents, not yet confirmed by Qi-Xuan). The section is gone when nothing
  is set aside.
  原文：首頁「還沒寫成頁」那一行拿掉，移到活動頁（Qi-Xuan 2026-11-24 18:51Z 選「拿掉，移到活動頁」；18:55Z 對草圖說「可以」）。取代 2026-11-10「yes」的首頁那一行設計。

- **UX-HOME-9** `shipped` While the AI tool the getting-started card hands
  over to has not reached Wenlan since it was added, the card says "Restart
  {tool} to finish", in the same words as Settings, and never calls it
  connected. The next step stays open meanwhile.
  原文：選擇卡「Yes, say restart to finish」（2026-12-22 22:26Z，問：Home 說已接上，但 Settings 還在等重啟）。
- **UX-HOME-8** `shipped` Your own library has no home once it is past
  getting started: the app opens on the page you read last, with the
  list of pages in the sidebar, or on Docs when there is none; afterwards (Back, the last tab
  closed) it goes to Docs, never reopening a page you just left. A refresh
  keeps exactly what the browser tab showed: whatever screen it was (a list,
  a page, a new page being written, a skill or rule tab, a Space, Settings,
  Review, a topic, a project open in Memories), the tabs open beside it, with the same one active,
  and the screens Back goes to, not
  Docs or the page read last ("refresh, taking me back to docs page, which is
  wrong", 2026-12-09; reported again 2026-12-12). The sidebar
  has no Home row; while a library still has a home, it opens from the button
  at the start of the tab strip. Home stays where it still
  has a job: a library with fewer than ten pages or its getting-started card
  open, a team's side, the example wiki, the "What you're working on"
  experiment, and a view an AI tool drew for home (UX-LOOK-10); there
  UX-HOME-1 to 7 still hold. What home held moves to the top of Activity:
  last night's steep with Replay, an AI's suggested note edit, the linked-vault
  question, the writing-pages line and the "how I work" line; when one of them
  waits for you, Activity's sidebar row carries a small amber dot. The notes a
  linked vault kept because many went at once, and those Git left a conflict
  in, show there too, without a dot, also while Home stays. The way back
  to archived pages sits under More in the sidebar.
  原文：選擇卡「No home: open where you left off」（2026-12-04 06:22Z，問：看過 GitHub、Linear、Granola、Notion、Obsidian 的首頁後，首頁往哪走）；「I don't see the value of this... can u see how others design round it?」（06:14Z）；「But we both have personal and team usese」（06:28Z）：個人那邊回到上次的地方，團隊那邊保留首頁。選擇卡「Yes, update them」（2026-12-23 19:46Z，問：把規則改成新左欄的樣子）

## Sorting conversations into things

- **UX-THING-1** `shipped` Every conversation belongs to at least one thing.
  You can see which, and change it in one step. When a conversation fits no
  thing yet, the AI starts a new thing and names it without asking.
  原文：每段對話都歸到至少一件事，看得到歸到哪，一步就能改。選擇卡「自动开新的」（2026-11-01 00:03）：對話不屬於任何一件事時，AI 直接開一件新事並取名，不問你；名字和歸屬都能一步改。
  Wenlan reads the conversations itself, from the transcripts Claude Code and
  Codex keep on this computer, so nobody has to remember to tell it. Quick
  questions, small chores (confirming a merge, sending a file), tests and runs
  a program started are left out. A single typed request after which the AI
  changed a file in that conversation's folder is not dropped as a quick
  question (proposed by the agents, not yet confirmed by Qi-Xuan; a tried edit
  counts even if it failed; an edit made through the shell or in a separate
  worktree is not seen yet; test
  `ux_thing_1_one_request_that_changed_a_file_is_kept`). Wenlan's everyday model reads each
  conversation; grouping them into things takes a stronger model, which sees
  only one-line labels and the names of the files each conversation changed
  and the rule ids it named, never the conversations themselves: the cloud
  model when one is set, otherwise the person's own AI tool. A thing is a
  goal, not a step: a review or a check goes with the goal it served, and
  conversations that changed the same files or worked on the same rules
  usually serve one goal even under different titles. The grouping model
  also writes the card's line on where the whole thing stands. Titles and lines follow the app's
  language. A space with nothing written to it for a month is not suggested.
  原文：「正在做的事」直接從你跟 AI 的對話來，不用你記得叫 AI 存（2026-11-02）；選擇卡「用你接的 AI 工具（建議）」（2026-11-03 05:52）；「可以的那做完這個吧」（2026-11-03 05:23）；看了第七版：「有比較像最近在做的事情了」「wenlan-app 老早就沒在用的 space。」（2026-11-03 07:02）；問改版為什麼還不是一件事之後：「不只是看對話標題，要看裡面實際做了啥」「現有的對話都可以考量到」（2026-11-07）
- **UX-THING-2** `shipped` After you correct it once, the same case is not
  sorted wrong again.
  原文：改過一次，同樣的情況下次不再分錯。
- **UX-THING-3** `shipped` Merging two things is only ever a proposal; they
  merge when you press it. Proposed by the agents, not yet confirmed by
  Qi-Xuan: it is offered only while both had a conversation in the last 30
  days. Test
  `ux_thing_3_a_merge_is_offered_only_while_both_things_are_in_use`.
  原文：合併只會是提議，你按了才合。

## A thing's page: short text, mind map, any shape you want

- **UX-VIEW-1** `shipped` Short text and mind map are two views of the same
  thing. Switching does not change pages, and the last view you used is
  remembered. There is no third view for now: an HTML page an AI tool draws in
  chat is saved as its own page (UX-ART-1 to 3). A page can also have a look
  an AI tool drew for it, with a pencil to edit its text (UX-LOOK-1 to 9);
  that is a way to show one page, not a third view of a thing.
  原文：短文、心智圖、你要的其他樣子是同一件事的三個看法，切換不換頁，記得你上次用哪個。「因为我们还没有很明确的用户需求，这样的情境下做的选择会是哪一个就选哪一个」→ 先不做第三種（2026-10-31 19:10）
- **UX-VIEW-2** `shipped` While reading you can pick short or full text. It is
  one page, not two copies: short is the page's first paragraph, never a
  separately written summary. The choice is a switch at the top of Info ("Summary
  view", 只看重点), not above the text and no longer in the page's ⋯ menu, and a
  short page ends with a way to the full one (brought in line with the code 2026-12-31, proposed by the agents, not yet confirmed by Qi-Xuan: #1210 trimmed that menu and moved the switch).
  原文：「Beta的字眼可以先拿掉」「又有 short 跟 full 在放在类似的位置，那就导致说那个文章被往下推了很多」（2026-11-01 23:42）
- **UX-VIEW-5** `planned` A page's first paragraph is its point. The AI writes
  its pages that way and fixes its older pages when it next updates them. On
  your pages it only proposes a first sentence, which counts once you accept it.
  原文：「或著我們第一段全文就該是重點？」「這樣擷取第一段就不用重寫摘要」（2026-10-31 20:23–20:24）
  原文：讀的時候能選短或全文，是同一頁，不是兩份。「這些功能因為還不確定需求，可以用 Beta 啥的字眼」（2026-10-31）
- **UX-SAVE-1** `shipped` The page editor saves by itself. When a save does
  not go through, a notice stays in view above the text, says why, and saving
  is tried again; it goes away once the text is saved. While the find bar is open the
  notice scrolls with the text, and text Wenlan refuses, such as text that is too long,
  is tried again once you change it (both as built, proposed by the agents, not yet confirmed by Qi-Xuan). When the page changed
  elsewhere, "Save mine" keeps your text and the other version stays in the
  page's history. When you and an AI tool changed different paragraphs, both
  changes stay without a question; the same paragraph still asks (proposed by
  an agent, 2026-12-29, not yet settled by the maintainer). Words a closing tab
  could not save are kept in that browser for 30 days and come back, saved, when the page
  is opened there again; if the same paragraph changed meanwhile it asks. A
  change from elsewhere never takes the caret out of the text (both proposed
  by an agent, 2026-12-30, not yet settled by the maintainer). Lines added
  directly above and below one paragraph count as the same paragraph and ask. It also
  asks when a line that appears twice leaves open where a change belongs, and when both
  changes would meet in one code block, fenced or indented. A memory
  edited in its own editor is sent when its tab closes, and is still refused if the
  memory changed elsewhere (both proposed by an agent, 2026-12-31, not yet settled by
  the maintainer). Tests:
  `pageAutosave.test.ts`, `PageDetail.test.tsx`,
  `UX-SAVE-1 a tab closed right after an AI tool changed the page`,
  `UX-SAVE-1 asks about lines added on both sides of one paragraph`,
  `UX-SAVE-1 asks when a line that appears twice leaves open where a change belongs`,
  `UX-SAVE-1 asks when two changes would meet in one code block`,
  `sends the memory save before unload even with no read answer`.
- **UX-SAVE-2** `shipped` When Wenlan stops and is back, an open screen reads
  again by itself what it could not load; nobody has to reload it. Proposed by
  an agent (2026-12-29), not yet settled by the maintainer. Test
  `UX-SAVE-2 reads what failed again once Wenlan is back, also when its library opens a little later`.
- **UX-SAVE-3** `shipped` When a name typed in a page's title field is
  refused, it says why and keeps the cursor there, with what you typed;
  Escape puts the old name back. A name changed in the page's own first
  heading is refused with a message on the page. Proposed by an agent
  (2026-12-29), not yet settled by the maintainer. Test
  `UX-SAVE-3 keeps the caret in the title after a refused rename, so Escape only cancels it`.
- **UX-SAVE-4** `shipped` An open window keeps its lists of pages up to date by
  itself. A page an AI tool wrote, or one that arrived from another computer,
  is there within seconds (up to a minute while many change, longer in a very
  large library), and one an AI tool or another computer deleted goes; nobody has to
  load the window again. What is being typed in an open page is never touched.
  Proposed by an agent (2026-12-30), not yet settled by the maintainer. Test
  `UX-SAVE-4 an open window lists a page that arrived, drops one deleted elsewhere, and leaves the open page alone`.
- **UX-SAVE-5** `shipped` A new page counts as a normal page as soon as it has a
  name and some text, while the person goes on writing in it. AI tools find it,
  it reaches their other computers, it can be moved to a folder, and a second
  window with it saves too; the cursor, the undo steps and every typed letter
  stay. Without a name or without text, in a shared Space, or in a Rules or
  Skills folder it stays unfinished until they leave it, so nobody else gets
  half a sentence as a rule.
  原文：選擇卡「Should a new page count as a normal page once it has a name and some text?」→「Yes」（2026-12-30 07:45Z）。 The three exceptions are proposed by an agent, not yet settled by the maintainer. Test
  `UX-SAVE-5 makes a named page with text an ordinary page in a pause, with the caret and undo steps`.
- **UX-SAVE-6** `shipped` What is typed inside `[[ ]]` stays inside: a page
  name of several words, other words after `|`, a heading after `#`. Backspace
  takes it back one letter at a time and keeps the link. Proposed by an agent
  (2026-12-30), not yet settled by the maintainer. Tests
  `UX-SAVE-6 keeps the caret inside a link while it is being typed`,
  `UX-SAVE-6 Backspace takes back`.
- **UX-VIEW-3** `shipped` The first screen is only for people; the details for
  AI are one collapsed section.
  原文：第一屏只有給人看的，給 AI 的細節是一個收起來的展開。
- **UX-VIEW-4** `shipped` The mind map draws the page's own headings, items
  and the links written in the page, with nothing to accept. Memories and
  connections the AI guesses are dashed, and count only once you keep them.
  Keeping a guessed box keeps its line too, so nothing stays dashed without a
  way to keep it. Test `UX-VIEW-4 keeping a guessed box keeps its line too`.
  原文：心智圖直接畫出頁面自己的標題、條目和寫在頁面裡的連結，不用收下。AI 猜的記憶和關聯是虛線，你收下才算。
- **UX-VIEW-8** `shipped` A box drawn from the page is the page. Renaming
  it, adding a line beside or under it, moving it (Option-arrow, or dragging
  it onto another line) or deleting it changes the page itself, including
  lines the AI wrote; each change can be taken back. A line that
  holds a link or code can't be renamed on the map, and a table row can't be renamed,
  moved or deleted there, since that would lose its marks: the map says to change it in
  the page (as built, proposed by the agents, not yet confirmed by Qi-Xuan). If the page changed since
  the map was drawn, nothing is written and the map says so.
  原文：「那些如果想要手動做基本的還是允許啊？除非是進階複雜操作」「要能刪除」（2026-11-11）
  「就把之前的先合併，之後的繼續做完，因為這些都蠻基本的」（2026-11-11）
- **UX-VIEW-9** `shipped` A `[[link]]` to a page is a door on the mind map,
  drawn under the heading it was written in, or right under the page when it
  was written above the first heading or on a page with no headings (UX-VIEW-4). Opening it grows only that page's
  headings in place, read-only and on a tinted band; links inside it are grey
  and one hop only (a click makes that page the center, with a way back). A
  link back to the center never expands, and the same page written twice is a
  door plus a grey copy that goes to it. A link in any cell of a table is a door
  under its row. Test `ux_view_9_a_link_in_any_table_cell_is_a_door`.
  原文：「ok 沒問題」（2026-11-11），核准了心智圖「門」的草圖
- **UX-VIEW-6** `planned` A thing's short text is a recap in a fixed order:
  where it stands and the next step (at most two sentences), what is decided,
  what is still open, then the background. A group with nothing in it is not
  shown. Each point is one sentence; each group shows its newest three and
  folds the rest. Opening a point shows the lines of conversation it came
  from. What an AI reads about a thing is a separate, fuller version; the
  person sees only the recap.
  原文：「肯定是要 structure 的嘛」「有点像 recap 这样的概念」（2026-11-01 17:34）「AI 跟人看的，我不确定是不是要一样的」（2026-11-01 18:43）
- **UX-VIEW-7** `shipped` A thing's mind map takes its shape from the
  conversation, not from fixed groups. The AI picks the shape: working toward a
  decision or fixing a problem becomes questions, options, reasons, and what
  was decided, left open or dropped; exploring or learning becomes a topic
  tree; anything that fits neither becomes a topic tree. The set of shapes
  stays open, so a new one can be added without changing the others.
  原文：「心智图应该要表达的是整个对话的它的那个就是抽象的结构，或是帮助你思考的结构」「我觉得它应该是根据对话的形式去决定的」（2026-11-01 18:10）「总之就是保留对未来的那个弹性吧」「我希望它是大方向定好之后下面都可以」（2026-11-01 19:52）

- **UX-VIEW-10** `shipped` A picture, video or sound whose file is not on this
  computer shows one quiet line naming it ("Home can't be shown on this
  computer"), never a broken picture or an empty player. The page's text is
  not changed. The file shows when the page is opened again once it is there.
  Tests: `UX-VIEW-10: says so where a file is not on this computer`.
  Proposed by the AI (2026-12-28); Qi-Xuan has not seen it yet.

## Who said each sentence

- **UX-WHO-1** `shipped` Each sentence retains whether it is yours (including
  ones you approved) or the AI's, inspectable in Info. When nobody kept who
  wrote it, Info says so and never calls it yours. Ordinary prose has no
  permanent authorship underline. Citation links and weak-source notices keep
  their own visible cues; authorship does not decorate the whole page.
  原文：每一句都分得出是你的（含你點頭的）還是 AI 的，看得出來但不吵。
  閱讀修正（2026-11-05）：幾乎每段文字都有底線，閱讀上不舒服；正文恢復正常排版，身分資訊留在資訊面板。
- **UX-WHO-2** `shipped` The AI updates the sentences it wrote that nobody has
  touched; each update is recorded and can be undone. It cannot change your
  sentences: it proposes, one sentence at a time, with accept or no under that
  sentence. When you ask for a whole page to be rebuilt and it holds a
  sentence you wrote, edited or accepted, the page stays as it is and the
  rebuild waits as one card for that page; only you accept it, in the Wenlan
  app, and an AI write that could not land on your sentences says which ones.
  A line you wrote twice is kept twice (test
  `ux_who_2_a_line_written_twice_is_kept_twice`), and an AI write's change to it is
  named in the answer instead of proposed, since a proposal could reach the wrong copy
  (test `a_change_to_a_line_written_twice_is_dropped_not_proposed`).
  When a source changes, the automatic update goes sentence by sentence
  instead, on a page you edited too: the AI's own sentences change in place
  and yours stay, with a proposal only when their facts changed. A page that
  relies on other pages follows the same rule; the update reads only those in
  its own Space, never one from another Space, and while the page relies on
  one from another Space the update waits as a review card. When the
  source was replaced by a newer decision, only the sentences that decision
  contradicts are touched (UX-HAND-7). Each page has one Lock switch, off by
  default; there is no "may edit directly" mode. The AI proposes a change to
  your sentence only when the facts changed: a source no longer supports it or
  it has gone out of date. It never proposes a rewording. When you explicitly
  ask an AI tool to change or remove your sentence, the change lands directly:
  history lists it as asked by you, with your words, and restoring an earlier
  version undoes it. The same holds when you typed a decision that replaces
  what your sentence says: the conversation that brings your pages up to date
  (UX-HAND-9) changes the sentence and shows you the old and the new words,
  with undo. It counts only when Wenlan finds your line in the transcript your
  AI tool keeps on this computer, outside quoted lines, code, mails, attachments
  and long pastes, when you typed it after that sentence was written, and when
  the answer quotes the words of it that decide (UX-ASK-7). Every new word of the
  changed sentence stands in that line too, apart from small ones such as "the" or "is",
  or it is only a suggestion (`ux_ask_7_everything_new_in_a_change_is_what_they_typed`;
  proposed by the agents, not yet confirmed by Qi-Xuan). A short paste with
  no mark looks typed; the AI that answers is told to leave out what only passes
  on someone else's words. A line that names a password or
  key, or seems to hold personal details, is not used. Otherwise, and
  for an imported sentence, a locked page, a page others read, or a suggestion
  you said no to, nothing of yours changes; it is a suggestion as before. With
  automatic Steep on it stays a suggestion too, since nobody is there to show it
  to. Tests `ux_ask_5_a_decision_the_person_typed_changes_their_own_sentence`,
  `ux_ask_7_their_sentence_stays_when_they_did_not_type_the_decision`,
  `ux_ask_1_a_page_others_read_never_changes_what_the_person_wrote` and
  `ux_ask_1_a_locked_page_still_asks_for_what_the_person_typed`. A restore is never refused because sources no longer back
  the old text; those citations are marked as weak. The Lock still holds: a
  locked page still waits as a card. Anyone may lock a page; only you unlock it,
  with its Lock switch in Wenlan or `wenlan pages unlock` in your own terminal,
  never an AI tool or a command one runs. The same holds for how far an AI tool
  is trusted (`wenlan agents edit`) and for what Wenlan reads from your AI
  tools (UX-MEM-9). Tests `ux_who_2_only_the_person_unlocks_a_page` and
  `ux_who_2_only_the_persons_terminal_unlocks_a_page`.
  You can delete a page you wrote from its menu in Wenlan or by typing
  `wenlan pages delete` in your own terminal and answering yes; it goes to
  Archived pages and can be undone. A pipe or `--yes` cannot, nor can
  a command that Claude Code, Codex, Cursor's agent or Gemini CLI runs, also
  when it opens a terminal of its own. An AI tool asks you first (UX-CHAT-35). Tests
  `ux_who_2_in_the_persons_terminal_their_own_page_can_be_deleted`,
  `ux_who_2_a_terminal_that_is_not_the_persons_own_yes_deletes_nothing_of_theirs`
  and `ux_who_2_a_terminal_an_ai_tool_opened_is_not_the_persons`.
  A page you set to follow another page is the same standing ask: when that
  page changes, the AI tool brings yours in line, your sentences included,
  and restoring an earlier version undoes it; a locked page waits as a card.
  An undo leaves every sentence with the one who wrote it, also when an AI
  tool did it because you asked: what the AI wrote does not become yours. Tests
  `ux_who_2_an_undo_leaves_every_sentence_with_its_writer` and
  `ux_who_2_what_an_undo_brings_back_has_the_writer_it_had_there`.
  No rewrite of a page is refused because the page also cites sources its
  Space can no longer read, whether you asked for the change or the AI tool
  read the page and updates it: sentences the change leaves as they were keep their
  citations as they were, and only what it changed is checked against its
  sources. A page most of whose citations don't match their source can be
  corrected too, as long as the change leaves no more of them unmatched than
  before, keeps at least one that matches if there was one, and every source
  the page cites can be read; those stay marked. A
  changed sentence citing an unreadable source is
  still refused, and so is a page citing a source too long to read in full. One
  case is let through: the page already has that source, it is saved in another Space, the
  tool reaches your whole library, and nobody else reads the page. Then the
  sentence must match it like any other; the page shows it as not checked.
  The same holds when an AI tool updates the page from its sources with Steep.
  On a page others read, or may come to, that update is left to the person.
  A page also keeps the link to a source its Space cannot read when an AI
  tool's write leaves it out; the tool is told how many stayed, never which or
  what they say. Only a change you asked for takes such a link off. A page may
  link again a source one of its own earlier versions had, unless that source
  was deleted or forgotten. Tests:
  `an_ai_write_keeps_the_links_it_could_not_read_and_a_person_asked_one_takes_them_off`,
  `a_page_links_again_only_a_source_it_once_had`,
  `a_page_with_many_weak_sentences_can_be_corrected_one_at_a_time`,
  `an_ai_write_corrects_a_sentence_whose_source_is_in_another_space`,
  `a_page_with_a_source_in_another_space_is_rewritten_unless_others_read_it`,
  `a_reader_held_to_one_space_learns_nothing_from_kept_or_restored_links`.
  Saving a rule you asked for (UX-SKILL-14) is not a change to your
  sentences: it adds one new line to the "Rules I saved" page, or takes one
  saved line out, and never changes or removes a sentence that was already
  there. It is not the AI nodding for you either: it lands only where you
  asked in so many words, and the Lock still holds.
  A page an AI tool only read in a conversation, without citing anything that
  conversation wrote, is a candidate and nothing more (the tool reads a page
  with `read_page`, and a recall returns pages too): the night changes one of
  its sentences only when a new point from that conversation, in the same
  Space, clearly contradicts that sentence, and changes nothing else on the
  page. An AI-written sentence on an unlocked page changes in place, as in the
  automatic update; a sentence you wrote, and any sentence on a locked page,
  only gets a proposal that names the point it came from. Tests:
  `a_night_changes_the_ai_sentence_a_new_point_contradicts_on_a_note_a_recall_returned`,
  `a_night_only_proposes_when_the_contradicted_sentence_is_the_persons`,
  `a_night_only_proposes_on_a_locked_note_even_for_the_ais_sentence`,
  `a_read_note_with_no_contradicted_sentence_is_not_written`,
  `a_note_read_in_another_space_is_never_a_candidate`,
  `a_recall_records_the_notes_it_returned_but_the_card_does_not_list_them`.
  原文：AI 改不了你的句子，只能提議；提議能一句一句收。（2026-10-31 16:11 選擇卡：AI 自己寫、沒人動過的句子直接更新，可還原；你寫的、改過的、收下的才問你；每頁一個「鎖定」。）選擇卡「只在事实变了时」（2026-10-31 21:44）：AI 只在來源和你的句子對不上、或已經過時時才對你的句子提建議；只是換個說法不提。「尽量不 review 就尽量不 review」。「都同意，請根據這去解決根本問題」（2026-11-08，回覆信任檢查清單：AI 重建你改過的頁時不蓋掉你的修改，改成一張等你收的卡；只有你能收；沒寫進去的修改要說出來）。「寧願這樣，畢竟都已經特別問我且授權了」（2026-11-09，回覆：你授權時 AI 直接改、可還原，還是變成卡片讓你按一下）。「把 wenlan 本身修復掉」（2026-11-10，回覆：你要求改一句話，卻因為那頁有 16 筆來源讀不到而整頁不讓改）。「想要自動改，現在不是可以讓人鎖住嗎？」（2026-11-17，回覆：跟著另一頁的頁，那頁改了是 AI 直接改、留舊版可還原，還是等你收；鎖住的頁照樣先問你）。「如果這體驗比較好，那就這樣改」（2026-11-21，回覆：來源變了時，你改過的頁不再整頁等你收，改成一句一句：AI 寫的句子直接改，你寫的只建議；鎖住的才整頁出草稿。同日：依賴其他頁的頁，沒鎖就讓 AI 判斷直接改）。「這次讀過但沒引用的頁只當候選；夜裡對到句子確實衝突才改那一句」（F6／D15：只讀過的頁，夜裡只在新的一點確實和某一句衝突時改那一句；AI 寫的句子直接改，人寫的只給建議，鎖住的頁只給建議）。存成規則的補充（2026-11-17）：選擇卡 08:29Z，見 UX-SKILL-14；這段補充的英文字句待 Qi-Xuan 確認。
- **UX-WHO-3** `shipped` There is one way to fix a sentence: select it and
  press Fix now (UX-WHO-18). Info → This sentence has no "Not right"; it says
  who wrote the sentence and what backs it. Test
  `UX-WHO-3: offers no second way to fix a sentence, also for one flagged earlier`.
  Before 2026-12-31 every sentence had "Not right", whose AI fix was a proposal.
  Qi-Xuan, 2026-12-31: "yes", to "Fix now would then be the only way to fix a
  sentence, and 'Not right' goes away."
  原文（到 2026-12-31 為止）：每一句都能按「不對」：你自己改，或讓 AI 改，AI 改的仍然是提議。
- **UX-WHO-18** `shipped` Fix now: you select the words that are wrong in a
  page, say what should change, and your own AI tool on this computer
  rewrites only those words at once, with Undo. Selecting is how you say
  which words, because Wenlan can't know which sentence you think is wrong.
  It is for fixing only, nothing opens until you select and press Fix now,
  and a refusal says why and changes nothing. Wording proposed by the
  agents, not yet confirmed by Qi-Xuan. Their words: the tap "Fix it now"
  (2026-12-23, on a sketch of one selected sentence) and "Sure"
  (2026-12-31, to keeping it on a selection as a fix only). Tests
  `UX-WHO-18: keyboard only: select, open the box, fix`,
  `UX-WHO-18: a refused fix says why and changes nothing`,
  `UX-WHO-18: after a short fix, Fix now waits for a new selection, which sends exactly its words`.
- **UX-WHO-19** `planned` One Fix now also reaches the source. When the
  sentence came from a memory or another Wenlan page that says the same wrong
  thing, that source is corrected too, and other pages that use it are checked
  next. The page says what else was fixed, and one Undo puts all of it back.
  Your own files, imported texts and old chats are left as they are, and the
  page says that they still say the old thing. If the source could not be
  corrected, the fix on the page stands and the page says so. If Wenlan was
  stopped halfway, Undo changes nothing, names what to look at and says that
  this may not be all, so pages that use these should be looked at too. Whatever
  shows an Undo must say that once it is connected, also when there is nothing to
  name; today only the part underneath exists and marks it in its answer
  (proposed by the agents, not yet confirmed by Qi-Xuan).
  Qi-Xuan, 2026-12-31: "The source like memories, file, page, and many more can
  be fixed quickly", then "yes" to this behaviour (that the fix stands when
  its source could not be corrected is the agents' own addition).
- **UX-WHO-4** `shipped` Info → This sentence shows the source-check reason for
  the sentence under the cursor and lets the person ask AI to recheck only that
  sentence. Ordinary page prose has no inline Source check interruption.
  When the page can no longer use the source, the recheck says that and points
  to Fix now, instead of asking to try again.
  閱讀體驗修正：在 Info 的「這一句」看原因、只重查這一句；正文不插入來源檢查提示。
- **UX-WHO-5** `shipped` An unverified source can't be hidden and can't look
  verified.
  原文：現有規則不變：沒驗證的出處不能藏，也不能看起來像驗證過。

- **UX-WHO-11** `shipped` A citation whose source does not clearly support its
  sentence is still saved, and the page shows it with a visible amber "?"
  beside its number ([2?]), in reading and editing, and says in words "not
  confirmed by its source" everywhere. Not-yet-checked and historical citations
  get no "?".
  "source checked" is said only after a model read the source and Wenlan found
  the quoted words in it; sharing words with the source is "not checked yet",
  because the opposite sentence shares them too. A model that does not find a
  sentence in its source is often only put off by other words, so "not
  confirmed" also needs a second reading that names what is wrong; without
  one the sentence stays "not checked yet". Test
  `a_sentence_that_says_the_opposite_of_its_source_is_never_checked`.
  The page's own "Not checked" goes away once an AI has read the source of every
  citation, also when Steep runs only on demand. Test
  `leaves out Not checked once every source was read (UX-WHO-11)`.
  Public copy never says every sentence has a source. Test
  `UX-WHO-11 shows a visible question mark on an unconfirmed citation`.
  原文：UX 稽核 2026-11（第 4 條，全照建議）：無法驗證的引用照存，但頁面上清楚標出；公開文案不說每句都有出處。

- **UX-WHO-12** `shipped` An AI app on the web that you let write in your whole
  library (claude.ai, ChatGPT) saves a decision you settle in the chat without
  being asked, and tells you in one line what it saved and that you can take it
  back. It does not send your exact words (UX-CLOUD-8). Taking it back makes the
  earlier decision count again. Something you only weigh, a suggestion you did
  not accept, and anything private or about someone else are not saved.
  Wenlan refuses an unasked save that is not a decision, and any into a Space other people read. A connection to one Space, and a team
  member's, still save only what they are asked to. Tests
  `ux_who_12_the_owners_web_ai_saves_a_settled_decision_and_says_so` and
  `ux_who_12_an_unasked_save_is_a_settled_decision_and_can_be_taken_back`.
  原文：「Yes」（2026-12-24 18:03Z，回答：把三個缺口當作 0.24.3 之後那一版的目標，第三項「claude.ai saves a decision once you settle it, and tells you in one line」）
- **UX-WHO-16** `shipped` When you say no to a suggested change to one
  sentence, any of your own AI tools that reads the page through its Wenlan
  connection is told the sentence, what was suggested and the day. It is asked
  not to suggest or write the same again unless you ask or something newer
  speaks for it. A team member's connection is not told. Once the sentence
  itself changes, the no is no longer told. A no to a draft of the whole page
  is not told yet. Tests
  `ux_who_16_a_suggestion_the_person_said_no_to_is_told_until_the_sentence_changes`
  and `read_page_carries_basis_basis_count_and_linked_changed`.
- **UX-WHO-13** `shipped` Claude Code and Codex save a decision, a plan or a
  lasting fact you settle or change, even when you mention it in passing while
  asking for something else, and each one when there are several. They put the
  new one in place of the earlier one, answer your request in full, and say
  under the answer, in one line, what was saved or that it waits for your yes,
  and that you can take it back. Something you only weigh saves nothing. They
  are told this at the start of each chat; Codex once its Wenlan hooks are set
  up, and hooks set up before need `wenlan setup` again. Test (that they are
  told) `plugin/hooks/test-brief-context.sh`.
  原文：「Yes」（2026-12-24 18:03Z，回答：把三個缺口當作 0.24.3 之後那一版的目標：改變一次決定，每個 AI 工具都有新的答案；Codex 這一項由協調者歸入這個目標）
- **UX-WHO-14** `shipped` Claude Code and Codex look in Wenlan before they
  answer about something you decided, planned or told an AI tool earlier, and
  use the newest answer. They are told this at the start of each chat once their
  Wenlan hooks are set up, in a folder with no Space too; Codex hooks set up
  before need `wenlan setup` again. Test (that they are told) `plugin/hooks/test-brief-context.sh`.
  原文：「Yes」（2026-12-24 18:03Z，回答：把三個缺口當作 0.24.3 之後那一版的目標：改變一次決定，每個 AI 工具都有新的答案；先查 Wenlan 這一項由協調者歸入這個目標）
- **UX-WHO-15** `shipped` An AI tool that saves a decision without naming the
  one it replaces is shown the three closest standing decisions it may read, and
  one that saves a plain fact is shown the fact or decision that is much like it.
  A memory from another Space names that Space.
  The reply says that a change you settled on counts even while the work for it goes on, so
  the tool links it without asking you.
  When it says the new one takes the place of one of them, the copy already
  saved is linked to it and nothing is stored twice; the earlier one is marked
  as replaced, and its pages catch up as in UX-HAND-7. When the one it replaces was
  itself another AI tool's correction, the reply says what that one said, so the tool
  tells you (proposed by the agents, not yet confirmed by Qi-Xuan; test
  `the_second_correction_of_one_fact_hears_of_the_first`).
  If the tool names none and at least half the main words of the new decision or of
  an earlier one are in the other, the page check asks once whether the new one
  replaces it. Main words are words and numbers of four characters or more,
  without common ones such as "this", or pairs of Chinese, Japanese or Korean
  characters. There have to be two.
  It links at most one, only when the answer quotes what changed in both
  decisions, and never one you confirmed. Similar words alone never link them.
  Once a decision replaces another, the saving tool, or the conversation that
  answered the check, is shown once what may still give the old answer in the
  same Space. It sees up to three standing decisions or facts, excluding any
  saved later, confirmed by you or that replaced another one, and up to three lines of the Brief. It
  corrects the Brief and names any further copies of the old answer to forget
  them. Each can be restored. Tests
  `ux_who_15_a_saved_decision_is_shown_the_ones_it_may_replace`,
  `ux_who_15_a_changed_fact_is_shown_the_one_it_is_like`,
  `ux_who_15_a_save_reply_names_what_it_may_replace_once`,
  `ux_who_15_a_changed_decision_is_shown_what_still_says_the_old_one`,
  `ux_who_15_capture_names_the_brief_lines_that_may_keep_the_old_answer`,
  `ux_who_15_a_decision_nobody_named_is_asked_about_once` and
  `ux_who_15_a_check_names_what_else_still_gives_the_old_answer`.
- **UX-WHO-6** `shipped` Opening a sentence shows the lines of the
  conversation it came from: who said each one and when, at most three, each
  opening the whole conversation at that line. When no line says the same
  thing, it says so instead of guessing (open, noted 2026-12-31: since #1234 the code
  instead shows the lines the AI tool sent along with the save, which open nothing, and says so
  only when there are none; not confirmed by Qi-Xuan, so until they answer this is a difference
  to fix or to ask about, not the requirement). Finding the lines is not checking
  them, so they never look verified. A chat Wenlan can't read itself
  (ChatGPT or Claude on the web) sends no lines (UX-CLOUD-8); a memory saved
  from one before that still shows the ones it came with, which open nothing
  further.
  原文：「可以。3.」（2026-11-06 15:47 PT，回覆：文澜寫出一句「我們決定一次發 0.21」，你點一下，就能看到原對話裡哪幾句這樣說過）；「都可以」（2026-11-09 12:46 PT，回覆：AI 在聊天中途存筆記時，也把那段對話原文存下來，點那句話就看得到）
- **UX-WHO-7** `shipped` An AI tool's delete never destroys: a page is
  archived with its history and a memory is forgotten; both can be restored,
  and only the person can delete for good. Wenlan's own background work never
  brings a forgotten one back. Every removal is listed in Activity
  with who did it. Proposed by the agents, not yet confirmed by Qi-Xuan: a
  forgotten memory is left out of everything Wenlan reads back to you or an
  AI tool (search, the briefing, a page's sources and history, the graph),
  except where it is offered for restoring. Tests:
  `forgotten_memory_leaves_content_readers`,
  `forgotten_memory_leaves_entity_readers` and
  `m5_reader_inventory_matches_current_tree`. A diagram or file an AI tool kept by itself in a session is
  the AI's own work, so an AI may archive it unless you edited it; what you
  imported stays yours.
  原文：「都同意，請根據這去解決根本問題」（2026-11-08，回覆信任檢查清單第 12、13 條：「刪除改成封存，你寫的頁 AI 不能刪，留下紀錄」「沒名字的請求當成 AI；刪除先進可還原的垃圾桶」）；「修掉」（2026-11-10，回覆：AI 自己存的圖，AI 可以收起來（之後還能救回來）；你匯入的東西照舊只有你能動）
- **UX-WHO-17** `shipped` One list says for every request that changes something who
  may make it: an AI tool, only the person, or it depends on what it touches. A new
  request without an answer there does not pass our tests. What only the person may
  do is refused before anything runs, with one sentence that says to ask them.
  Deleting for good is the person's (UX-WHO-7), and so is replacing a memory's words
  with no way back. Tests
  `ux_who_17_every_change_says_who_may_make_it`,
  `ux_who_17_only_the_person_makes_the_persons_changes`,
  `ux_who_17_an_ai_tool_does_not_delete_for_good` and
  `ux_who_17_an_ai_tool_does_not_save_over_a_memory`.
  Asked by Qi-Xuan on 2026-12-30: "address and prevent this issues".
- **UX-WHO-8** `shipped` An AI write never leaves a page broken: cut off,
  half a link, broken characters, or a background pass losing the Chinese
  text. Such a write is refused and the page stays as it was; damage already
  there is reported each night, and nothing is repaired until you approve it.
  原文：「都同意，請根據這去解決根本問題」（2026-11-08，回覆信任檢查清單：AI 寫入不能把頁弄壞；已經壞的每晚列出來，等你同意才修）
- **UX-WHO-9** `shipped` A citation's card opens with one line: whether
  Wenlan checked that the cited source supports the sentence, and who wrote
  the sentence, naming the AI tool where its name was kept ("Written by
  Claude Code"). Info's "This sentence" names the tool the same way. Without
  a kept name it says only that an AI wrote it; no name is guessed. It never
  claims the sentence is correct.
  原文：「同意」（2026-11-24 23:38 PT，回覆草圖：點 [1] 的小卡最上面多一行「✓ 出處核對過 · Claude Code 寫的」；資訊面板「這一句」的「AI 寫的」改成寫工具名；舊頁面沒記到工具的還是寫「AI 寫的」）

- **UX-WHO-10** `shipped` A team member who can only read is told why a change
  is refused and what to do: "You can read this team's pages. To edit, sign in
  with Google or GitHub on the team's web page (needs the team's https
  address), or ask the team owner." The AI tool's instructions for such a
  connection, its refusal, and the team server's refusal carry it. In the AI
  tool, a member who can edit and meets another refusal is not told this. Tests
  `ux_who_10_a_read_only_team_member_is_told_how_to_get_edit_rights`,
  `only_a_read_only_member_is_told_how_to_get_edit_rights_on_a_403` and
  `round6_hosted_mcp_routes_return_the_typed_member_response`.
  原文：UX 稽核 2026-11（journey 3，已核准）。

## While you chat (in your own AI tool)

- **UX-CHAT-1** `planned` When you or the AI say something that contradicts an
  earlier decision or the record, a one-line reminder appears in the same turn,
  with the date and the source, and it can be opened. Both your words and the
  AI's are checked. It is a Beta setting, off by default.
  原文：AI 說了跟以前定的相反的話，同一輪就出現一句提醒，帶日期和出處，點得開。「這些功能因為還不確定需求，可以用 Beta 啥的字眼」（2026-10-31；檢查改成要你打開才有）；選擇卡「你和 AI 说的都看」（2026-10-31 16:51）
- **UX-CHAT-2** `shipped` Nothing is said when the reply has nothing to do with
  earlier decisions. If Wenlan is closed or does not answer within one second,
  the check is skipped and the chat is not held up. At most five reminders a
  day.
  原文：跟以前無關的話不出聲；文瀾沒開或一秒內沒回就跳過，不卡對話；一天最多 5 條。
- **UX-CHAT-3** `planned` In tools that can show a small window, the thing's
  mind map is visible and follows the conversation within 30 seconds; every
  point opens that page in Wenlan.
  原文：能顯示小視窗的工具裡，看得到這件事的心智圖，30 秒內跟著對話變；每個點都能點回文瀾那一頁。
- **UX-CHAT-4** `planned` Tools that can't show a window (for example the
  Claude Code terminal) get the same mind map as UX-CHAT-3, this
  conversation's working memory built from the conversation and the source
  pages it uses, as a small text tree with an "open in Wenlan" link. A single
  page's own map comes only when you ask for that page.
  原文：不能顯示小視窗的工具（例如 Claude Code 命令列）給一個小的文字樹，加「在文瀾打開」。
  「我是认为是读的是一个工作状态上面的一个心智图，因为这跟这个对话有关嘛」「笔记的那个心智图…除非是有必要想去看」「把不同的就是来源笔记啊啥的，然后把它读到这个就是 working memory 里面的一个心智图」（2026-10-31）
- **UX-CHAT-5** `planned` On screen a thing stays one thing: half done and
  quiet for days, you can still find it, open it and carry on, with its
  conversations and map. Behind the scenes it works like working memory: each
  night the AI steeps what that day's conversations settled, and what is still
  open, into long-term memory and the big map by itself, and when you come
  back it brings the updated related points back in. The app shows that it
  happened, quietly: home names the things steeped overnight beside its
  heading, and the thing's page says how many points were steeped, with Undo. Nobody is asked
  "Wrap up?" and nothing is marked done. Each move into the big map is
  recorded and can be undone. The AI asks you only when a point conflicts with
  something you wrote or decided.
  The night connects each point to a topic already on the big map, in the same
  step that writes it, and only when one really fits. A point with no fitting
  topic stays under its thing. While the thing is active it shows when the thing
  is picked or with Working on; after the thing goes quiet it shows when the
  thing is picked. Picking a quiet thing also lights up its connected points
  where they sit, beside their topics. No line is drawn from a point to its
  topic: a point says where it belongs by sitting beside it. Picking an
  active thing first moves the camera to the thing and only the topics near
  it, then flies its connected points out to sit beside their topics, slowly
  enough to follow. A point whose topic is far flies off screen, and its
  sentence waits at the screen's edge under that topic's name and an arrow
  pointing the way; tapping it moves the camera there, and a sign there leads
  back to the thing. Letting go flies the points home while the camera goes
  back to the map, both seen moving. With reduced motion everything jumps
  instead. Each night keeps one record of what it changed, and Undo takes its
  connections back too.
  A conversation a night did not read is told apart on the thing's page, one
  quiet line each and only when there is one: "Didn't get one conversation"
  for one with no transcript to read (its tool keeps none Wenlan can read, or
  it was deleted; counted only since the thing was last read, in the Space you
  can see), naming the tool when it is one; "will be read once AI is
  available" for one due on a night when this computer had no AI model for
  the night (or background AI is off), until a later night reads it. That wait
  is kept in memory, per computer, and cleared whenever the model is there.
  Read ones stay in the steeped line. Tests:
  `ux_chat_5_a_conversation_from_a_tool_with_no_transcript_reader_is_not_got`,
  `ux_chat_5_a_due_conversation_is_waiting_until_a_night_reads_it`,
  `ux_chat_5_conversations_wait_only_while_the_night_has_no_model`, and in
  `ThingDetail.test.tsx` the "didn't get", "once AI is available" and
  "Traditional Chinese" lines.
  The same reading also keeps what you would want the next time you work with
  AI tools, apart from the points: how you want AI tools to work for you (a
  preference, not an always or never command, with its condition, and only
  from a line you typed yourself, never from what an assistant typed for
  you), a problem with a tool or setup and what got around it (only when it
  worked), and why something was changed or what failed, with the condition
  it happened under, so "failed on an old laptop" never becomes "never do
  it". These are not on the thing's map and are not settled or open; each
  keeps its conversation and the line it came from. They wait for your OK
  like anything else an AI worked out on its own, and a night that only kept
  these is not "the night" of that thing (no morning line, no Undo of its
  own); Undo of a night that also wrote points takes them back with it. One
  that no longer holds is replaced by a newer one of the same kind in the
  same Space, never deleted for its age. A preference is the person's across
  everything, so each night is shown the ones already kept from every thing.
  Where it goes. What the night keeps goes in the Space of its conversation
  (its label's, else the one its repository's conversation is recorded under,
  else the one its folder points at when nobody else reads it, else that of
  the thing's other conversations), except a Space shared with other people (a team's, or one shared by folder
  with someone else): it goes there only when something you set up ties the
  conversation to it (a repository tied to the Space, a folder mapped to it,
  a repository named like it, or a folder inside the Space's shared folder).
  The AI's own label for the conversation is a guess and is not enough.
  Otherwise it stays personal, in no Space. A preference is different
  (2026-11-21, decided): what you said once about how you work applies in all
  your own projects, so it is always kept in no Space, never in one, and is
  given to your own AI tools in every Space once you have OK'd it (the rules
  AI tools read, UX-SKILL-5); a preference still waiting for your OK is not
  given. It is never given to a team: not written into a shared Space's
  page or rules, not sent to a team server, and not in anything a team
  member's read returns, and a night's reading of a shared Space is not shown
  your preferences. A preference an AI tool saved itself, in a Space, stays
  where it is. A preference replaces any earlier preference, whatever Space an
  earlier night put it in. A night reads together only the conversations it
  will write to the same place: a conversation nothing you set up ties to a
  shared Space is read with the personal ones, never with that Space's, and
  what it kept is shown back to the next reading by the Space the memory is in,
  not by the AI's label. When Wenlan cannot
  tell which Spaces are shared, the night keeps everything personal. Whatever
  the night rewrites (a tidy, the old-memory pass) stays exactly in the Space
  of what it replaces, and the old-memory pass files an old point into a
  shared Space only under the same rule. A note in a shared Space is never
  checked or changed from a conversation nothing ties to that Space. A
  memory the store already has counts as kept: the store refuses only a
  memory with the same whole text that stands in the same Space, and the
  conversation then counts as read. One with the same words up to case and spacing, the
  same kind and the same Space is also linked to the conversation when
  nobody owns it. A memory another has replaced may be stated again (Friday,
  Monday, Friday), a decision too; a night never writes a forgotten one again,
  though the person or an AI tool may save it again. A point the
  store refuses for good (it counts characters, at least 10, so a short
  Chinese point is refused) is dropped and does not keep its conversation
  unread; a point whose Space is gone is kept personal instead. A memory the
  person confirmed or pinned is never linked to a conversation by a night. A
  tidy never hides or replaces a preference, tool problem or lesson you have
  confirmed, and a newer version of one that a night or an AI tool writes
  waits for your OK as a proposed revision while the confirmed one stands.
  Only you confirm a preference, tool problem or lesson: an AI tool's
  confirm is refused. The rules files of your tools follow a preference
  being confirmed, unconfirmed, edited, forgotten, restored or replaced.
  After the one-time move of rules (UX-SKILL-5), preferences are part of
  shared rules, the one place tools follow: your confirm adds a new one
  there at once, recorded in rule history and undoable; an AI tool's confirm
  leaves the memory waiting and proposes the rule as a plan for you to
  confirm; and unconfirming or forgetting the memory no longer changes the
  rules, which you change in Rules. A
  reading of a Space shared with other people is shown none of your
  preferences, so a preference it restates cannot replace one (it stays as
  it is), and none of the thing's map points no night kept yet; its topics
  are those of the Space it writes to. Tests:
  `a_team_label_the_model_chose_does_not_write_into_the_team`,
  `a_conversation_the_person_tied_to_the_team_writes_to_the_team`,
  `a_space_shared_by_folder_with_others_counts_as_shared`,
  `a_team_default_space_is_not_where_an_unlabelled_night_writes`,
  `unreadable_sharing_settings_keep_the_night_personal_and_later_nights_still_see_it`,
  `a_team_note_is_not_touched_from_a_conversation_nothing_ties_to_the_team`,
  `a_tidy_keeps_the_space_of_what_it_takes_the_place_of`,
  `the_old_memory_pass_keeps_an_unfiled_memory_out_of_the_default_space`,
  `the_old_memory_pass_files_a_point_into_a_shared_space_only_with_a_fact`,
  `a_memory_the_store_already_has_marks_the_conversation_read`,
  `a_night_is_shown_the_preferences_of_every_thing_and_one_replaces_any_standing_one`,
  `a_conversation_nothing_backs_is_never_read_with_one_the_team_is_backed_for`,
  `only_a_live_copy_in_the_same_kind_and_space_counts_as_already_kept`,
  `a_point_the_store_refuses_for_good_does_not_keep_its_conversation_unread`,
  `a_folder_mapped_to_another_space_is_not_backed_by_a_repository_named_like_the_team`,
  `ux_graph_7_a_working_memory_the_person_confirmed_is_never_tidied`,
  `only_the_same_standing_text_in_the_same_space_is_a_duplicate`,
  `the_daemons_store_decides_what_a_night_has_already_kept`,
  `a_refusal_that_will_not_change_is_dropped_and_a_missing_space_writes_personal`,
  `a_shared_space_reading_is_offered_no_unkept_map_points`,
  `a_confirmed_preference_is_replaced_only_when_the_person_says_so`,
  `only_the_person_confirms_a_preference`,
  `ux_chat_5_the_rules_files_follow_a_preference_being_confirmed_and_forgotten`,
  `skill_grow_page_merge_moves_preferences_and_later_confirms_follow_the_person`,
  `skill_grow_page_merge_with_nothing_to_move_leaves_a_new_person_working`,
  `personal_rules_page_merge_preserves_origins_and_round_trips_through_two_tool_files`,
  `what_the_person_told_their_tools_has_its_own_section_and_cap`,
  `ux_chat_5_a_preference_in_no_space_reaches_the_persons_tools_in_every_space`,
  `ux_chat_5_a_preference_is_not_written_into_the_rules_of_a_space_shared_with_others`,
  `hosted_reads_never_return_the_persons_preference_kept_outside_any_space`,
  `a_working_only_night_is_not_the_night_and_a_night_with_points_undoes_its_working`,
  `nothing_an_assistant_typed_counts_as_the_persons_own_words`,
  `a_tidy_merges_preferences_as_preferences_and_they_wait_for_the_person`,
  `preferences_tool_problems_and_lessons_are_kept_with_their_source_and_not_as_points`,
  `a_later_night_can_replace_a_kept_lesson_and_is_told_what_was_kept`,
  `a_lesson_not_kept_leaves_its_conversation_for_the_next_night`,
  `a_preference_needs_a_line_the_person_typed_in_its_own_conversation`,
  `spaces_shared_with_other_people_are_told_from_the_ones_only_this_person_is_in`.
  原文：「收尾？」一件事只問一次，你點頭的點才接進大圖。（2026-10-30 17:19 PT 定了：安靜幾天後問一次「收尾？」，算在一天 5 條裡，不猜。）選擇卡「对不上时才问」（2026-10-31 23:50）：AI 自己把整理好的點搬進大圖，可還原；只有跟你寫過、定過的東西對不上時才問你。「我觉得不一定只有我点头」。「如果是 AI 要自己收，我觉得要自己收」（2026-11-01 00:06）「就有点像 working memory 嘛…过一段时间没做，没有动作，它就自己收到图里面去，大图里面去，就更新了。然后呢，下一次你又有什么新的？跟就算跟这件事情是有关的话，它可能就有点像是在一个新的 working memory…然后它过一段时间，它又会回去更，就会自己回去更新的」（2026-11-01 00:08）「做到一半…他想要回去找到他的话，他要重开一个新的，这是不合理的」「他界面上面看到的样子，跟你实际上背后做的样子…不一定要全部都一致的」（2026-11-01 00:10）選擇卡「可以，讀一次再收」（2026-11-03 17:24）。「在睡觉的时候…会把东西给存进到长期记忆里面去…你视觉上它可以留在那里待一周，但是实际上呢，它背后的东西在晚上就已经处理好了」（2026-11-03 17:25）「能在界面上什么地方可以显示说，哦，他晚上的时候经过整理的，所以让用户感觉到价值，而不是哦默默做完就默默做完」（2026-11-03 17:48）「应该要更优雅的说法…我们之前一直在强调那个 steeping」（2026-11-03 17:59）「一个线板在那里长长的，要是离得很远，那不就拉了超长的一个线？」選「點去各自主題旁」並要動畫（2026-11-05 11:57 PT）「還是有線喔？」「你能不能找 Fable 設計一切好」，看了 Fable 的整套設計（不畫線、遠的主題在畫面邊上）說「可以」（2026-11-05 14:50 PT）「讀不到對話的工具顯示「沒拿到這段對話」；分清「無逐字稿／模型沒跑／已存好」」（design v5 F7，2026-11-21）
- **UX-CHAT-6** `shipped` The check's rules live in Wenlan itself, not in each
  tool's plugin, so every AI tool gets the same result.
  原文：檢查的規則寫在文瀾本身，不寫在各家外掛裡；換哪個 AI 工具結果都一樣。
- **UX-CHAT-7** `shipped` The AI tool tells you in one quiet line, with a
  link that opens it (a page's web address on this computer when there is
  one, else the Wenlan app), only when Wenlan did something you can't see
  from the chat but may want to look at:
  1. the conversation is first saved into a thing, or moves to another one
     ("Saved in Wenlan: Plan the Lisbon trip");
  2. the AI wrote a new page;
  3. the AI changed a page that already existed (once per page in a
     conversation);
  4. the AI wanted to change sentences you wrote, so a suggestion waits for
     you.

  Nothing is said otherwise: later saves, reading or searching Wenlan, and
  tidying in the background stay quiet. A reply has at most one such line;
  several of these join it ("Saved in Wenlan: Kyoto trip · wrote Gion stay").
  One exception: the credit inside an answer (UX-CHAT-36), which adds no line.
  原文：「对话里面如果记一个也是可以」（2026-11-01 17:29）「聽起來可以，有辦法直接跳轉到 wenlan app?」（2026-11-01 20:11）「我觉得它其实是感觉是需要的…什么样的情况下…它是需要在 AI 工具那里面跟我们知会一声的」（2026-11-01 21:15）；選擇卡「四种都说」（2026-11-01 21:24）

- **UX-CHAT-8** `shipped` When an AI tool saves a preference that belongs to
  no Space, its receipt says in one line that the preference reaches other AI
  tools only after the person says yes, and names where they say it: on the
  preference's card in the Wenlan app, or their own terminal: `wenlan memories
  confirm <id>` shows the memory and takes their typed yes as the card's yes,
  before and after their rules live in Wenlan. It shows the whole memory, with
  hidden characters made visible, since the yes covers all of it. Run with an
  AI tool's name or session, by an AI tool itself (Claude Code, Codex, Cursor's
  agent, Gemini CLI), without a terminal to type in, or against a
  Wenlan on another computer, the same command is an AI tool's confirm and is
  refused for a preference, tool problem or lesson; with no AI tool named,
  the refusal says no terminal was found and points to a terminal window or
  the app card. An AI tool
  can never confirm for the person: the refusal it gets from `confirm_memory`
  reaches the tool and the terminal in plain words and names both the app card
  and the terminal command. A preference saved with no Space counts as the
  person's whether it is stored with no Space or in the unfiled one.
  Tests `ux_chat_8_capture_of_a_preference_says_it_waits_for_the_person_and_how`,
  `ux_chat_8_confirm_needs_person_reaches_the_tool_with_its_reason`,
  `ux_chat_8_an_unfiled_preference_is_the_persons_before_and_after_the_move`,
  `ux_chat_8_only_the_persons_terminal_confirms_as_the_person`,
  `ux_chat_8_the_persons_terminal_yes_is_sent_as_the_person`,
  `ux_chat_8_the_whole_memory_is_shown_with_hidden_characters_visible` and
  `ux_chat_8_no_terminal_says_what_works_instead`.
  原文：UX 稽核 2026-11（judge-top10 第 1 項）；2026-11-29 實機：終端指令在規則搬進 Wenlan 前會被拒，改成指向 app 卡片。2026-12-01 實機複查（J2）：人在自己終端機執行 `wenlan memories confirm` 仍得到 HTTP 403，因為指令走 AI 工具的路徑；改成人在終端機打 yes 即算數，app 不是唯一途徑（AGENTS.md：CLI 不需要 app）。

- **UX-CHAT-9** `shipped` When a lookup in one Space finds nothing, one more
  search asks whether other Spaces hold something. If so, the reply says only
  that other Spaces have possibly related memories, names them, and says how
  to look (`space` in the lookup; `wenlan --all-spaces recall` in a terminal).
  It never says the thing was saved or that it exists. A connection limited to
  one Space does not look. Tests
  `other_spaces_message_names_the_spaces_and_the_next_step`,
  `ux_chat_9_a_zero_result_recall_says_when_other_spaces_match` and
  `zero_results_hint_does_not_claim_the_memory_exists`.
  原文：UX 稽核 2026-11（judge-top10 第 3 項）。

- **UX-CHAT-10** `shipped` When Wenlan cannot be reached, the AI tool is told
  the address tried, that the save was NOT done so nothing was saved, to tell
  the person and retry later, and the first step (`wenlan status`, then
  `wenlan start`); no install menu. When Wenlan connected but did not answer
  in time, it says the save may or may not have landed and to check with
  recall before retrying, and never says it is not running. Tests
  `ux_chat_10_a_daemon_that_is_not_running_is_named_with_the_address_and_the_first_step`
  and `a_daemon_that_connected_but_did_not_answer_is_not_called_stopped`.
  原文：UX 稽核 2026-11（judge-top10 第 6 項）。
- **UX-CHAT-11** `shipped` An AI tool connected to the local Wenlan follows the
  working rules even with no rule file of its own: at start the connection
  reads them once (one try each, a few seconds at most) and lists them first in its
  instructions, as of that start, with each rule and the whole list capped;
  the instructions also say to call read_space_rules before the first task
  for the current list. Each rule stays on one line and is shown whole or
  left out and counted, never cut. Team and read-only
  connections get none. A running daemon with a large library still gets
  its rules in. Tests
  `ux_chat_11_startup_rules_reach_the_instructions_first_and_stay_short`,
  `startup_rules_wait_for_a_slow_daemon`,
  `ux_chat_11_first_line_never_shows_part_of_a_rule`.
  原文：UX 稽核 2026-11（judge-top10 第 2 項；實測只有 Wenlan 連線的 AI 0/3 → 5/5 照規則）。
  2026-11-29 實機：真實資料副本上規則讀取要半秒多，原本一秒上限約每八次漏掉一次，放寬到五秒。
- **UX-CHAT-12** `shipped` Every MCP connection advertises resources and the MCP
  Apps UI extension (`io.modelcontextprotocol/ui` with mime type
  `text/html;profile=mcp-app`) in its server capabilities. Test
  `ux_chat_12_connection_advertises_mcp_apps_ui_extension`.
  原文：Qi-Xuan 2026-11-29（in-chat proof card）。
- **UX-CHAT-13** `shipped` The server lists and serves `ui://wenlan/updated.html`
  ("Wenlan updated") with mime type `text/html;profile=mcp-app` as a
  self-contained HTML card with no network calls or external assets, and returns
  resource-not-found for any other URI. Test
  `ux_chat_13_serves_updated_card_resource_with_no_network`.
  原文：Qi-Xuan 2026-11-29（in-chat proof card）。
- **UX-CHAT-14** `shipped` Every tool in `UPDATED_CARD_TOOL_NAMES` (saving, renaming,
  moving, archiving or putting back a page, a memory, a source, a rule, a skill or a
  folder) carries `_meta.ui.resourceUri` and
  `_meta["openai/outputTemplate"]` pointing to `ui://wenlan/updated.html` in
  `tools/list` on the person's own connection, except in the Claude
  app's Code tab, where only `show_changes` carries it (UX-CHAT-30); team connections list and
  return no card yet. The web relay forwards `resources/list` and reads of
  that one URI only. Tests `ux_chat_14_changing_tools_carry_card_link_in_meta` and
  the relay's `relay/tests/proxy.test.ts` ("The card page alone can be listed and read").
  原文：Qi-Xuan 2026-11-29（in-chat proof card）。
- **UX-CHAT-15** `shipped` On success, those tools keep their own output
  and add the card as `_meta["wenlan/updated"]`, and as `structuredContent.updated`
  when the tool already returns structured output. A text-only tool gains none,
  so hosts that show the model structured output still show its text. The card
  names the change and the client it came from; which AI tools a rule
  reached comes only from the save's own reply (UX-CHAT-18), never from the
  per-tool status, which answers the person alone. An error is never called a change. A change that waits for the person (a
  locked rules page, a skill or rules proposal, a memory or page edit held for
  review) is marked waiting and is never called updated or removed; a rule
  saved on a page marked not for AI tools says it was not sent to them; a write
  that may have changed nothing says "No change to show" (UX-CHAT-31): one that landed on a page already
  there, a refresh whose body stayed the same (even with a new summary), or one
  whose daemon named no outcome. Tests
  `ux_chat_15_successful_save_returns_the_card_and_keeps_the_tools_own_output`,
  `ux_chat_15_a_change_that_waits_or_changed_nothing_is_not_called_updated` and
  `ux_chat_15_a_rule_kept_from_ai_tools_or_a_pending_change_is_never_claimed_done`.
  原文：Qi-Xuan 2026-11-29（in-chat proof card）。
- **UX-CHAT-16** `shipped` On success, a tool that saves a page, a memory, a rule or a skill returns a plain-text
  receipt naming what happened and the item; waiting items say they wait for
  your OK. Multi-layer plans keep the count header and describe each layer.
  When its wording is available, a removed rule is named in quotes.
  It describes only the change and never mentions host drawing capability.
  Test `ux_chat_16_updated_plain_text_describes_only_the_change`.
  原文：Qi-Xuan 2026-11-29（in-chat proof card）。
- **UX-CHAT-26** `planned` Whatever waits for your yes is answered in the chat
  of the AI tool that asked, and that answer is the only step: no command to run
  and no screen in Wenlan to open afterwards. It holds for a page, a rule, a
  skill, a rule file, a memory on hold and the offer to keep rules in sync, and
  for one that was already waiting. Only you answer: an AI tool never gives the
  yes. Two risks stay: the one in UX-CHAT-17, and a hook you set up yourself in
  Claude Code can answer its boxes for you.
  A change too long for the question box is asked as a summary, and a yes in the
  chat then counts for all of it, in exactly the version shown. The summary names
  everything the yes does: its size, what it takes out, who gets the change, which
  tools are left out and any extra step it runs, with a link to read all of it.
  When that doesn't fit, or there is no place to read that waiting version, the
  change stays in Wenlan. This replaces UX-CHAT-19's "a question that would be cut
  is not asked" once it ships.
  Proposed by the agents, not yet confirmed by Qi-Xuan: (1) still answered in
  Wenlan are deleting for good, saved keys, sign-in, web and team access, and
  anything that runs code; (2) it comes first to Claude Code's command line and the
  Claude app's Code tab, and Wenlan and the terminal keep the same questions as a
  second way. Codex in the terminal comes next; the ChatGPT desktop app has not been
  tried.
  Until this ships, what UX-WHO-2 and UX-CHAT-17, 19, 20 and 21 leave to Wenlan
  stays there; the change that ships it corrects them.
  Check: on a test library, in Claude Code's command line and again in the
  Code tab, have the AI tool propose one of each: a change to a locked page, a
  rule change that must wait (one that takes out more than five lines), a skill
  longer than the box that must wait but runs nothing (saved again with the same
  text after you undid it; a plain new skill goes on by itself and proves nothing), a rule file, a memory on hold and the sync offer. Before
  you answer, after a no and after closing the box, nothing has changed and it
  still waits. Leave several waiting, the first one that can't be asked in the
  box, open a new chat and ask what is waiting: the others are still asked. Say yes
  to each one asked: each change is in place, and nothing else was typed or
  opened. Once more with the long skill, open the link first: all of it is there,
  the summary left nothing out that the yes did, and when you come back the question still is. Test to write:
  `ux_chat_26_a_yes_in_the_chat_is_the_only_step_for_every_kind`.
  原文：Qi-Xuan 2026-12-28（"we could just say and approve the changes here, and
  I don't need to do another round of reviewer, like running commands or in the
  app UI"; "that includes the skills rule and everything, should be able to be
  approved here"; "Yes" to "may your yes count for a long change from a summary?
  … only if the summary names everything your yes does"）。
- **UX-CHAT-27** `planned` A question in the chat never hides its yes, and the
  button that stands out never means no by surprise. Yes and no are both in view
  with nothing to open, and the question says what each one does. A question with
  more than two answers (which of two memories, which tools a rule is for) keeps
  each answer in view under its own name.
  Proposed by the agents, not yet confirmed by Qi-Xuan, who has not seen the new
  question: in an app the button that stands out is the yes, or can't be pressed
  until you have chosen. In a terminal, where one choice is always highlighted, it
  starts on the no, so a stray Enter never says yes, and that no only leaves the
  change waiting. The box's own button names can't be changed, so the last line of
  the question says what they do. As an exception, a Claude Code whose box can only show a closed list
  (2.1.337 and older, and any version not tried) keeps the list, with nothing
  picked, and nothing is sent until you pick. Codex in the terminal shows both,
  starting on "Not now". Each change stands on a line of its own ("old →
  new", or "Was:" and "Now:" when that is too wide). Once this ships it replaces
  the closed list that starts on "Not now", "Leave it waiting" or "Later" in every
  box (UX-CHAT-19).
  Check: propose two changes to a locked page and take a picture of the question
  in Claude Code's command line and in the Code tab: yes and no are both in it, and
  each change has its own line. In the terminal, press Enter as it opens: nothing
  changes and it still waits. Ask one question with three or more answers: each is in
  view by name. In the Code tab, press the button that stands out: it
  does what the question's last line says, or can't be pressed, and no "no" is
  recorded. Test to write:
  `ux_chat_27_yes_and_no_are_both_in_view_and_nothing_is_picked_for_you`.
  原文：Qi-Xuan 2026-12-28（on a picture of the Code tab's box, where "Not now"
  was picked beforehand, the yes sat in a closed list and Submit meant no:
  "What u think about the uiux"; "Probably not"）。
- **UX-CHAT-28** `planned` After a change, the chat tells the result once, with one
  link for each item that can be opened, and that link opens it. Where the AI tool shows Wenlan's
  card, the card is the result: the AI's own reply adds no link of its own and does
  not say again what changed. Where it shows no card, the reply says it, once.
  A link that would open nothing there is not shown. A long change never makes
  the card long: it shows at most two changes, then a count ("and 6 more
  changes"), and Undo where that change has one (UX-CLI-19). What is done, what
  waits for you and what was not done, with the real reason, are told apart, also on one page. How one
  card shows several items is a rule of its own.
  Proposed by the agents, not yet confirmed by Qi-Xuan: the number two; a long sentence is cut to
  the words around what changed; when most of the page is new, only the counts show
  ("9 sentences changed, 2 added"); and where Wenlan can't tell whether a card was
  shown, the reply keeps its link there, because none is worse than two.
  This narrows UX-CHAT-22, whose receipt and card each carry the link, and on a
  card the "Took out: …" lines of UX-CHAT-19, which count as changes.
  Check: from Claude Code's command line and from the Code tab, change a page in 2
  places, in 8, and rewrite most of it. Press every link: it opens the page. Where a
  card shows, the card has the one link, a second in the reply is a miss wherever
  Wenlan can tell, and with 8 changes it shows exactly two, "and 6 more changes" and
  Undo. Where none shows, the reply has the one link, tells the result once and keeps
  to the same length.
  Change a page so that one sentence lands and one waits for you: the chat says which
  is which. Beside a card, the reply lists no change. Test to write:
  `ux_chat_28_one_result_with_one_link_that_opens`.
  原文：Qi-Xuan 2026-12-28（"there's some duplicated open the page link down
  there … when I click the page … nothing open things up. … It's a bad UI UX.";
  "I'm just afraid if the change is too much, then it becomes really long", then "Sounds good" to going on with
  the card）。
- **UX-CHAT-17** `shipped` When Wenlan offers to send the rules from the
  person's pages to their AI tools and keep them in sync, and the offer waits
  for their yes, they can answer inside the AI tool. The AI tool asks "Send
  your N rules to Claude Code and Codex and keep them in sync?" with "Only
  you can answer this." In an AI tool on this computer that has its own
  question box, the question comes up there. Over the web, it comes up on
  the Wenlan card with "Turn on" and "Not now" in ChatGPT, and any other AI
  tool on the web tells the person to answer in Wenlan, even when it has a
  question box. Only a yes in that box or a press of "Turn on" counts; the
  model asking on its own is refused, and "Not now", a closed box or no
  answer leaves the offer waiting and says so. Elsewhere the AI tool tells
  the person to answer in Wenlan.
  A yes given this way shows in history as "answered in the AI tool". This
  is safe because the answer is only relayed by Wenlan's own connection on
  this computer, for that one offer as it was shown, once, and the offer can
  only send the person's own rules from their own pages. From the web, a
  press of "Turn on" counts only through a connection made from ChatGPT:
  anyone could label a call as that button, but only ChatGPT holds the
  access of a connection made from ChatGPT, so every other connection is
  refused it. One risk stays: a program on this computer running as the
  same person can still say yes for them. The card shows everything
  Wenlan says came of a yes, such as a server whose key stayed where it was (test
  `ux_chat_17 Turn on shows all that Wenlan says came of it, and only Wenlan's own words count`). Tests
  `ux_chat_17_a_plain_model_call_to_the_card_tool_is_refused`,
  `ux_chat_17_a_card_call_naming_another_action_is_refused`,
  `ux_chat_17_the_card_button_call_turns_it_on`,
  `ux_chat_17_the_host_prompt_accept_turns_it_on`,
  `ux_chat_17_declining_or_cancelling_the_host_prompt_leaves_it_waiting`,
  `ux_chat_17_without_the_host_prompt_the_person_is_told_where_to_answer`,
  `ux_chat_17_over_the_web_the_card_is_shown_and_the_host_prompt_is_not_sent`,
  `ux_chat_17_copy_has_no_ids_paths_json_or_host_talk`,
  `ux_chat_17_the_card_tool_is_app_only_and_the_ask_tool_carries_the_card`,
  the daemon's `ux_chat_17_*` route tests and the relay's
  `relay/tests/proxy.test.ts` ("the rule answer tools pass only for a
  whole-library write grant", "ux_chat_17 the card button call passes only
  for a ChatGPT connection"), `relay/tests/grants.test.ts` and
  `relay/tests/client-identity.test.ts` (`ux_chat_17_*`).
  原文：Qi-Xuan 2026-11-29（card B: answer in the AI tool）。
- **UX-CHAT-18** `shipped` A rule saved or removed with `add_rule`,
  `remove_rule` or `wenlan rules add/remove` names the AI tools it reached:
  "✓ Claude Code" for a tool whose own rules file now holds the saved rule
  (or no longer holds the removed one), "! Codex needs review" for one whose
  file waits for the person's review. The names come from the save's own
  reply, checked against the tools' files right after Wenlan writes them, so
  no person-only route is opened to the AI connection. A change that waits, a
  rule no tool file takes (a page marked not for AI tools, a Space shared
  with a team, past the size cap), or a delivery that did not finish names no
  tool. Tests `ux_chat_18_a_saved_or_removed_rule_names_the_tools_it_reached`,
  `ux_chat_18_a_rule_change_names_each_tool_its_delivery_reached`,
  `skill_grow_saved_global_rule_waits_for_a_person_and_local_remove_lands` and
  `ux_chat_18_the_terminal_names_the_tools_a_rule_reached`.
  原文：Qi-Xuan 2026-12-01（yes to naming each tool on the card）。
- **UX-CHAT-19** `shipped` When an AI tool on this computer proposes a change
  to the person's own rules (`propose_personal_rules`), a plain change goes on
  by itself with no question (2026-12-11, see UX-SKILL-36): the reply says
  "Changed your rules in N tools. The person can undo it on the Rules page." and
  ends with the receipt's Undo line (UX-CLI-19), the Rules page says "<tool> changed
  your rules" with Undo, and a newer waiting change from the same tool replaces
  an older one, which the reply says; a change that goes on by itself replaces
  nothing. A change the person undid or declined waits every time it comes back,
  also when other rules have changed since, until UX-ASK-2 leaves it alone. Only what
  needs the person waits, with the reason in the reply
  (a change that gives a read-when-needed rule kept to some AI tools to more
  of them, by leaving out, widening or rewriting its `Only:` line, asked
  as "Give “<rule>” to all your AI tools?" or to the tools it names, with any
  tool that loses it and who had it until now, and said the same way on its
  Rules page row before it is opened; a change
  that takes out more than 5 of the person's lines, or every line
  a rule had, with nothing in their place: up to 5 go on, and the reply and
  the result line show each one as "Took out: …"; a line counts as reworded
  only when it sits in a diff hunk
  with exactly one line out and one in, so ten lines replaced by ten others
  wait with "it would take out 10 of the person's lines"; taking out lines
  Wenlan added from pages waits too, because one can hold words the person told a tool, but
  the reply calls them "lines Wenlan added from pages"; taking out a heading, a line
  that opens a list or a parent item, or turning a heading or an opening line into a rule, or moving another rule at the
  same time, waits even
  when it is one line, because the rules under it would mean something else, and so
  does any line taken out when Wenlan cannot tell (tabs, two headings that read
  the same); a line with hidden
  characters, also at a line's edge, a change that would replace newer lines (rules that
  changed since the tool read them stay, and two rules added in one place are both kept; once one connection has read more than one
  version of the text, an edit names the `version` it was made on, or nothing changes and the AI tool is told to send it; the same for a skill it saves; an edit of one tool's own rules or of a read-when-needed rule that changed since the tool read it is refused, and the tool is told to read it again), a text
  the person undid or declined before, a tool's file that needs review first,
  a restore, an edit to page rules, a team's copies, and a change that takes out one of
  the person's limits, UX-ASK-1, however few lines it is); a reworded line shows what it was
  ("was: …") in the result line; the old line is not kept as a line of the change,
  and Undo puts it back; a team's
  copies left as they were are told after in the same reply; the CLI prints that same
  line instead of a plan when the change went on, and after the plan when it
  waits. The Rules page names the tool as the person knows it ("Claude Code"),
  and then, when that AI tool has its own
  question box, the box opens with what the change does and to which rules, by
  the tool's own name ("Remove 2 rules from Gemini CLI?"), then who asked and
  whether other tools change ("Claude Code asked for this. Your other tools
  keep theirs."). A tool Wenlan does not know is "An AI tool", never the
  name it gives itself. Each rule then stands on its own: "Remove 1 of 2:",
  "Add 1 of 2, after “…”:" or "Change 1 of 2:" with "Was:" and "Now:", with
  its full heading path, the line that introduces its list ("Prod:") and every
  list item it belongs to. A removed or reworded rule names no neighbour when
  the rules hold it once, since its own words say which it is; when they hold
  it twice, or the words above cannot name one exact result, the box keeps the
  plain list of lines, each after the kept line it follows (the only line that
  reads so) or at the very top. It ends with what each answer does ("Yes
  removes both. Decline keeps both for now."); the header and the button names
  are the AI tool's own. The box never hides what it asks about (2026-12-27:
  Claude Code showed three lines and folded the rest, and one Enter took out
  six rules nobody saw): a change of one rule is asked in a few lines ("Change
  1 rule for all your AI tools? Claude Code asked for this.", then "Was:" and "Now:"), and a
  question longer than four rows of an 80-column window is not asked in the box
  but waits in Wenlan. So today only a change of one rule comes up there whole; a
  longer one comes as a summary (UX-CHAT-34). The
  longer form above is for an AI tool whose box shows it whole, and none is
  known yet. This holds for every box: the sync offer, skills,
  rule-file reviews and memories on hold. A hand edit of one rule in a tool's own
  file whose line by line form is too long is said in one line, which the box wraps ("Codex's rules file was changed
  outside Wenlan. It adds at the end: “…”"), with few words around it, so that a
  rule of about 60 characters fits in both wordings, below a short heading. When the rules
  changed after the edit, only its own lines are known: one reworded or removed rule is asked about with
  those, an added one, or one the rules hold twice, waits in Wenlan because nothing says where it sits. In every box with a form
  (all but the two buttons of UX-CHAT-32) the person picks the answer, and it starts on the one that changes nothing ("Not now",
  "Leave it waiting" or "Later"), so Enter alone changes nothing. After a yes
  the AI tool is told it was done and that the person said yes in the box, which only
  they see, and for a rule how to take it back: a change an AI tool proposed and the
  person said yes to has the same Undo as one that went on by itself, on the
  Rules page and with `wenlan undo` (not one that also settled a tool's file, or changed
  a team's copy; then `wenlan rules history restore`). Nothing else is told that way, and no part of a rule
  change's reply still says it waits. A text sent
  without its last line break changes no rule by that. A rule moved elsewhere shows as removed there
  and added here. A yes applies it and shows in history as "answered in the
  AI tool"; no, a closed box or no box leaves it waiting to be answered in
  Wenlan, and the AI tool says so. The model cannot answer it, and the web
  card button never does: the daemon refuses any yes for it that did not come
  from the question box. Answered in Wenlan only: a restore, a change that
  would replace newer lines, an edit to page rules, and a change a plain question
  cannot show safely: one that adds or removes a heading or a blank line,
  moves a kept line under another item, puts a line back differing only in
  trailing spaces, text holding a code fence, comment or underline line, tab
  indentation, two headings or list items naming the same place, a
  spot no single kept line names, or a character the box may not show as
  itself (only letters, digits, plain punctuation and common symbols pass).
  Tests `ux_chat_19_a_proposed_change_is_shown_whole_and_applied_on_the_persons_yes`,
  `ux_chat_19_only_a_picked_yes_approves`,
  `ux_chat_19_a_change_the_box_would_cut_is_not_asked`,
  `ux_chat_19_the_box_shows_four_short_lines_or_one_that_wraps`,
  `ux_chat_19_a_long_rule_is_asked_in_one_line`,
  `ux_chat_19_a_hand_edit_of_one_rule_fits_the_box`,
  `ux_mem_7_a_memory_too_long_for_the_box_is_not_asked_about`,
  `ux_chat_19_a_local_proposal_goes_on_by_itself_and_undo_puts_it_back`,
  `ux_chat_19_an_odd_line_never_breaks_the_saved_rules`,
  `ux_chat_19_a_change_the_person_said_yes_to_can_be_undone`,
  `ux_chat_19_a_change_that_goes_on_by_itself_keeps_the_one_that_waits`,
  `ux_chat_19_an_undone_or_declined_change_asks_again_after_other_rules_changed`,
  `ux_chat_19_a_change_made_on_older_rules_keeps_the_newer_ones`,
  `ux_chat_19_what_needs_the_person_waits_and_says_why`,
  `ux_chat_19_a_few_lines_taken_out_go_on_and_are_told_with_undo`,
  `ux_chat_19_a_change_that_keeps_none_of_the_lines_waits`,
  `ux_chat_19_undo_keeps_a_later_edit_to_another_layer_and_refuses_the_same_layer`,
  `ux_chat_19_a_change_the_daemon_applied_is_not_asked_about_or_shown_as_waiting`,
  `ux_chat_19_the_question_says_what_it_does_who_asked_and_what_each_answer_does`,
  `ux_chat_19_each_rule_says_where_it_sits_when_that_matters`,
  `ux_chat_19_a_rule_held_twice_keeps_the_list_with_its_place`,
  `ux_chat_19_a_missing_last_line_break_is_no_change`,
  `ux_chat_19_rewording_either_of_two_look_alikes_asks_differently`,
  `ux_chat_19_a_tools_own_name_cannot_speak_in_the_question`,
  `ux_chat_19_taking_out_what_other_rules_sit_under_waits`,
  `ux_chat_19_declining_a_proposed_change_leaves_it_waiting`,
  `ux_chat_19_without_the_host_box_a_proposed_change_waits_for_wenlan`,
  `ux_chat_19_the_card_button_never_answers_a_proposed_change`,
  `ux_chat_19_a_yes_to_the_sync_question_never_answers_a_proposed_change`,
  `ux_chat_19_ai_tool_lists_and_applies_a_small_proposed_change`,
  `ux_chat_19_ai_tool_cannot_answer_a_restore_or_a_conflict_and_sums_up_a_long_change`,
  `ux_chat_19_a_line_moved_between_headings_is_shown_in_both_places`,
  `ux_chat_19_a_heading_change_or_a_repeated_place_is_not_shown`,
  `ux_chat_19_indentation_and_parents_are_shown_and_an_unnamed_copy_is_not`,
  `ux_chat_19_a_rule_turned_around_is_shown_moved_or_not_at_all`,
  `ux_chat_19_nested_places_are_shown_whole_or_refused`,
  `ux_chat_19_lists_that_read_alike_are_told_apart_or_refused`,
  `ux_chat_19_each_change_names_the_line_it_follows`,
  `ux_chat_19_no_two_results_read_as_the_same_question`,
  `ux_chat_19_only_a_picked_yes_is_told_as_the_persons_yes`,
  `ux_chat_19_a_reply_after_an_answer_says_one_thing`,
  `ux_chat_19_a_rule_kept_to_one_tool_never_reaches_more_unasked`,
  `ux_chat_19_a_rule_given_to_more_tools_is_asked_as_that` and
  `ux_chat_19_what_a_question_cannot_show_is_refused`.
  原文：Qi-Xuan 2026-12-01（"what's the blockers to be fixed"; design review
  gap 1: OK each rule inside the AI tool）；Qi-Xuan 2026-12-11（"Isn't that I
  told you you can change it directly (AI)?"; "unless it truly need human?"）；
  Qi-Xuan 2026-12-27（chose "Yes, up to 5 lines, with Undo"; "It's not a good
  uiux when reviewing the changes?", then chose "Yes, both, box first"）。
  Test `ux_chat_19_a_local_proposal_goes_on_by_itself_and_undo_puts_it_back`.
- **UX-CHAT-20** `shipped` When an AI tool on this computer saves a skill for
  the person (`save_skill`) and that AI tool has its own question box that can
  show it whole (none is known to: a skill is longer than the box, UX-CHAT-19,
  so today it waits in Wenlan), the box asks "Add the skill run-tests to Claude Code and Codex?" (or "Change the
  skill … in …?"). A new file is shown whole, as it is: "SKILL.md (new):"
  and then every line after "  |", front matter, headings, blank lines and
  code blocks included. A changed file is shown by name and then every line
  it removes and adds, in place as UX-CHAT-19 shows a rule change. The box
  ends with "Only you can answer this." A yes saves it exactly as accepting
  it in Wenlan would; no, a closed box or no box leaves it waiting to be
  answered in Wenlan, and the AI tool says so. Only a yes in the question
  box counts, never the model asking on its own: Wenlan relays it only from
  its own connection on this computer, once, for the skill and delivery that
  were shown. One risk stays, as for UX-CHAT-17: a program on this computer
  running as the same person could say yes for them, as it already could
  through the CLI. Answered in Wenlan only: a file that is not Markdown (a
  script or any other file), a file taken out, a permission change, a
  delivery with a blocked path or one that would remove a tool's own
  version, one that would overwrite a file in a tool's folder the question
  shows as new or does not show (such as one tool's own version of a skill
  that is shared already), a skill an
  AI tool saved again since it was proposed (when the person saved it themselves, the
  older suggestion is set aside, UX-SKILL-50), a
  skill too long to read whole (about 4,000 characters), a skill from a
  tool's folder or a web app, front matter holding a `\` escape; in a new
  file, a character the box may not show as itself, a
  tab, trailing spaces, an HTML tag or comment, a link, image, table, rule
  line or link definition outside a code block, a code block left open or
  opened with more than one word; and in a changed file anything UX-CHAT-19
  cannot show safely (a heading, blank line or code fence among others).
  Tests
  `ux_chat_20_a_skill_the_box_would_cut_is_not_asked`,
  `ux_chat_20_without_the_host_box_a_proposed_skill_waits_for_wenlan`,
  `ux_chat_20_a_skill_the_question_cannot_show_is_not_asked`,
  `ux_chat_20_ai_tool_lists_and_accepts_a_new_skill_md`,
  `ux_chat_20_ai_tool_answer_is_refused_unless_it_is_the_skill_shown`,
  `ux_chat_20_ai_tool_cannot_answer_a_script_a_long_or_unshowable_skill`,
  `ux_chat_20_ai_tool_cannot_answer_a_permission_change`,
  `ux_chat_20_router_refuses_everyone_but_the_local_mcp_server`,
  `ux_chat_20_a_tool_version_over_a_shared_skill_is_answered_in_wenlan`,
  `ux_chat_20_each_delivery_guard_leaves_it_to_wenlan`,
  `ux_chat_20_a_new_skill_md_is_shown_whole_and_a_change_in_place` and
  `ux_chat_20_what_a_skill_question_cannot_show_is_refused`.
  原文：2026-12-01 design review gap 1: let the person OK each single
  rule/skill inside Claude Code and Codex via their own question box
  (direction relayed by the coordinator)。
- **UX-CHAT-21** `shipped` A rule-file review can be answered in the local AI
  tool's own question box when the whole change and its choices can be shown
  safely. The question names the tool, shows every changed line and says only
  the person can answer (open, noted 2026-12-31: since #2147 the box's question does not say
  that only the person can answer, because the box has room for four rows, and the reply without a
  box still says it; not confirmed by Qi-Xuan, so until they answer this is a difference to fix
  or to ask about, not the requirement). Lines show in place when every spot can be named;
  otherwise (a new group with its heading, a kept line holding a path, a
  card older than the shared rules) only the lines taken out and put in show,
  with no spot claimed. A line naming a place on this computer is never shown. Its choices read as on the Rules screen, Use in all
  tools first, and putting the tool's file back says so ("Put Codex's rules
  file back"). The person's choice uses the same review as Wenlan;
  leaving it waiting, closing the box or giving no answer changes nothing.
  A stale answer, an unavailable choice or an answer from outside the host's
  question box is refused. If the box cannot reach the person or the first
  review cannot be shown whole, the reply gives the number waiting, the first
  reason and where to answer. Tests
  `ux_chat_21_ai_tool_lists_and_applies_a_scope_review`,
  `ux_chat_21_ai_tool_refuses_stale_or_non_box_answers`, and
  `ux_chat_21_without_a_box_rule_reviews_are_not_called_empty`.

- **UX-CHAT-22** `shipped` Each receipt says what happened and where to open
  the item: a web address on this computer, otherwise a plain address to open
  on the computer running Wenlan (UX-CLI-18). A web AI tool's receipt says it opens on the
  computer running Wenlan, with no link. Items already removed, team
  connections and items without their own address have no Open line. A memory
  correction that waits opens Review. A rule change that waits for an answer says where to answer it.
  The card links the item when there is a web address.
  Clicking it opens the item in your browser, also in an app that opens no link to
  this computer, such as the Claude app's Code tab: Wenlan opens it itself, only
  after your click and only the address already on that card. When nothing
  opens, the card names the address and tries no other way. Only a card from
  before Wenlan last started asks the AI app to open the link instead.
  The rule text was written by AI. Owner words: 「Sounds good, let's go build, you as the lead」(2026-12-16).
  Tests `ux_chat_22_open_item_addresses_match_core`,
  `ux_chat_22_only_the_key_on_a_card_opens_that_cards_page`,
  `ux_chat_16_updated_plain_text_describes_only_the_change` and
  `app/e2e/updated-card-link.spec.ts`.
- **UX-CHAT-23** `shipped` A rule change or skill that is already waiting can
  be answered from the chat, not only when it is proposed. The person asks
  their AI tool what is waiting, and it opens its own question box for each one
  in turn (`ask_to_sync_rules`): the sync offer, each rule change, each skill,
  then the first rule-file review; or for one of them by its id. With more than
  one, the box opens with "2 of 3." Each box shows what
  UX-CHAT-17, 19, 20 or 21 shows and is answered on its own; there is no
  answer for all. The person picks "Yes" in the box, which starts on "Not
  now", and what the box would cut is not asked there (UX-CHAT-19). A no goes on to the next; closing the box
  stops, and the AI tool says how many still wait, rule-file reviews included,
  with those the box can't show told apart from those it can ask about again.
  Only the first review is asked about; the rest are counted. A yes Wenlan
  could not carry out for now says so and where to answer. The AI tool never sees the
  box, so it is told at the start to look here when the person asks what waits for them,
  what a rule-file review it left waiting asked and what the person can pick, and that a
  yes typed in the chat does not answer a waiting skill. A change the box can't show
  whole is counted, and the AI tool says it waits on the Rules or Skills screen and in
  `wenlan rules review`. A yes to a change that no longer fits today's rules
  changes nothing and says so. Who may answer is unchanged: only the person, in the
  box. Tests
  `ux_chat_23_each_waiting_change_is_asked_and_answered_on_its_own`,
  `ux_chat_23_a_yes_must_be_picked_in_the_box`,
  `ux_chat_23_one_waiting_change_can_be_asked_about_by_its_id`,
  `ux_chat_23_closing_the_box_asks_nothing_more`,
  `ux_chat_23_a_change_the_box_cannot_show_is_told_as_waiting`,
  `ux_chat_23_a_change_that_no_longer_fits_says_so`,
  `ux_chat_23_what_could_not_be_checked_is_said`,
  `ux_chat_23_a_yes_that_failed_for_now_says_it_still_waits`,
  `ux_chat_23_a_yes_without_an_answer_is_not_called_unchanged`,
  `ux_chat_23_a_waiting_review_is_never_left_out`,
  `ux_chat_23_a_review_answer_that_failed_for_now_says_so`,
  `ux_chat_23_a_review_left_waiting_tells_the_tool_what_it_asked`,
  `ux_chat_23_a_proposed_change_is_not_counted_as_a_review_too`,
  `ux_chat_23_tool_sync_off_reads_as_no_skill_waiting`,
  `ux_chat_23_a_change_that_could_not_be_reached_still_counts`,
  `ux_chat_23_a_change_answered_meanwhile_is_not_called_waiting`,
  `ux_chat_23_a_change_the_box_cannot_show_is_listed_without_its_text`,
  `ux_chat_23_a_skill_the_box_cannot_show_is_listed_without_its_files` and
  `ux_chat_23_without_the_box_waiting_changes_are_counted`.
  原文：Qi-Xuan 2026-12-27（"A rule or skill change that is already waiting
  should be answerable from the chat card, not only at the moment it is
  proposed."）。
- **UX-CHAT-25** `shipped` A rule change that waits and can't be answered in
  the chat comes with a link that opens it. The AI tool gets one line per
  change: what it does and how many rules it touches, who asked (only "A rule
  change" for one whose text Wenlan keeps from the AI tool), and
  `http://127.0.0.1:7878/#/rule-change/<id>`; a skill gets the Skills page
  (UX-SKILL-57). The first rule-file review nobody was asked about gets the same
  link, unless Wenlan keeps its lines from the AI tool; where the box would cut
  it, the reply says it can't be shown whole here. The link opens the Rules page with that change open, on Private
  also when the window is on a team's side, so the
  person sees all of it, and answers nothing: the person still presses Apply or
  No there. A change answered since says "The change you opened is no longer waiting."
  The Rules page and `wenlan rules review` still list it, so the link is never
  the only way. Tests `ux_chat_25_a_change_too_long_for_the_box_comes_with_its_link`,
  `ux_chat_25_a_review_too_long_for_the_box_comes_with_its_own_link`,
  `UX-CHAT-25: a link to a rule-file review opens it on the Rules page`,
  `UX-CHAT-25: a link to a waiting change opens it on the Rules page and answers nothing` and
  `UX-CHAT-25 a link to a waiting rule change opens Rules at that change`.
- **UX-CHAT-29** `shipped` Every change Wenlan makes for an AI tool is told on the
  card in the word for what happened ("Page archived", "Renamed from Budget",
  "Memory forgotten", "Skill added"), never "updated" for all of them. The item's
  name is the card's one link; what is archived or forgotten is no link. A changed
  page, rule, skill or memory shows its old and new sentences: at most two, then "and
  6 more changes", or only counts when most of it is new. A change that was only
  partly made says which part waits for your OK or stayed out because it is your
  own words. This replaces, for finished changes, what UX-CHAT-15 and 22 put on the
  card; the text of UX-CHAT-16 stays for AI tools that show no card.
  About you has no line on the card yet: the AI tool tells that change in its own
  line (UX-YOU-2), and asks for no empty card. The Space a project gets at its first
  save (UX-CLI-5) is said in a line beside the card too; Undo on the card leaves it.
  The card has Undo for what this chat added, changed, moved, archived or forgot:
  pages (also text you asked for in your own words), folders, memories, rules and
  skills. Your press on it is what counts: the key is on the card alone,
  for that one change, and the AI never sees it, so no AI tool can undo (UX-CLI-19).
  A program on this computer that poses as the AI tool could ask Wenlan itself, as for a yes (UX-CHAT-17).
  Undo of an added page archives it, of a saved memory forgets it, and both can be
  brought back.
  An edit somebody else made in between is never shown, or undone, as this change.
  When the item changed again since, was forgotten again, or is a memory you confirmed since, nothing is touched and
  the card says so. What can't be undone from the card says so before you press:
  "“Office lease” stays." beside "Undo 3 of 4", or "No Undo here. Change it in Wenlan."
  Proposed by the agents, not yet confirmed by Qi-Xuan: a saved source, a deleted
  folder, and a skill saved again in the week after an earlier save have no Undo on
  the card (Wenlan keeps nothing to put back, or would take the earlier save back
  too); the Undo key ends when the AI tool closes.
  原文：「So for each operations like delete, add, or not just pages, but maybe skills,
  rules, all the services, everything can be improved just like the page update
  here.」（2026-12-28）; "Yes, build it" (their tap on the drawing, 2026-12-28).
  Tests `ux_chat_29_an_updated_page_shows_its_old_and_new_sentences_and_undoes_that_version`,
  `ux_chat_29_an_undo_after_a_later_change_touches_nothing_and_says_so`,
  `ux_chat_29_archive_and_forget_are_told_and_undone`,
  `ux_chat_29_an_about_you_change_asks_for_no_empty_card`,
  `ux_cli_5_the_ai_tool_is_asked_to_say_the_new_space`,
  `ux_chat_29_somebody_elses_edit_is_never_shown_or_undone_as_this_change`,
  `ux_chat_29_a_card_undoes_three_changes_to_one_page`,
  `ux_chat_29_undo_of_own_words_and_rules_is_asked_the_way_wenlan_takes_it`,
  `ux_chat_29_undo_archives_a_page_an_ai_added_only_as_it_left_it`,
  `ux_chat_29_undo_never_takes_what_was_there_before`,
  `ux_chat_29_a_page_id_never_reaches_the_undo_of_an_added_page`,
  `ux_chat_29_the_card_undoes_a_rule_change_only_while_the_rules_read_as_it_left_them`,
  `ux_chat_29_the_card_undoes_the_skill_save_it_shows`,
  `ux_chat_29_undo_takes_back_one_forgetting_and_not_a_later_one`,
  `ux_chat_29_a_memory_the_person_said_yes_to_has_no_undo`,
  `ux_chat_29_a_skill_they_already_have_is_not_told_as_updated`,
  `ux_chat_29_one_change_is_shown_as_the_old_and_the_new_sentence` and
  `app/e2e/updated-card-link.spec.ts` (`ux_chat_29 …`).
- **UX-CHAT-30** `shipped` In the Claude app's Code tab everything one message
  changed comes on one card, after the last change, however many tools were called;
  a page whose text changed twice in a row is one line and one Undo, and so is a page
  that was added and then renamed or moved to another Space. A page Steep wrote
  counts too, and so does one kept as it is (UX-ART-3), which the card's Undo does not take
  back. One whose sentences Steep's check corrected stands on the line of UX-ASK-6
  (with the exception in UX-ASK-9), since two chats can share one check.
  The AI asks for that card once
  (`show_changes`), and Wenlan fills it from its own record, for that chat alone.
  If the AI is stopped before it asks, those changes come on the chat's next card,
  so none goes untold. Every other app that draws cards keeps a card per call,
  since Wenlan can't tell its chats apart there; a terminal draws none and the AI
  says it in words (UX-CHAT-16).
  A card with several changes stays as short as a card with
  one long change. It says what happened to all of them once ("30 pages updated", "4
  changes"), gives each item one line with its name and its change ("March →
  April"; one changed rule goes by its own words), shows four lines, and the rest on "Show 26 more" (five show whole, since a
  line is never spent on hiding one; as built, proposed by the agents, not yet confirmed by Qi-Xuan), scrolling
  inside the card. Undo names how many it takes back: "Undo all 30", "Undo 3 of 4", and
  then says "3 undone. “Office lease” stays."
  What waits for your OK stands on the same card, marked so, and is not counted as
  made ("1 of 2 changes made"). Once you say yes to it in the chat (UX-CHAT-23) it is
  told there as made, with Undo; other apps say it in words. What was answered
  elsewhere, or replaced by a newer proposal, is not shown as waiting.
  Proposed by the agents, not yet confirmed by Qi-Xuan: the number four.
  原文：「multiple pages updated, how do we render on the cards for users to
  know?」、「I'm just afraid if the change is too much, then it becomes really long.」（2026-12-28）
  Tried with a stand-in for the tool: in 12 of 12 real Claude Code chats it asked for
  the card exactly once, after its last change (2026-12-28).
  Tests `ux_chat_30_several_changes_share_one_headline`,
  `ux_chat_30_one_card_tells_all_of_a_message_and_no_other_chat`,
  `ux_chat_30_a_kept_page_that_could_not_be_read_has_no_undo`,
  `ux_chat_30_a_page_steep_wrote_or_that_was_kept_is_on_this_chats_card`,
  `ux_chat_30_two_changes_undo_as_one_only_when_that_takes_back_exactly_both`,
  `ux_chat_30_the_same_change_made_twice_is_undone_twice`,
  `ux_chat_30_a_page_changed_twice_reads_and_undoes_as_one_change`,
  `ux_chat_30_a_new_page_written_on_stays_added_and_a_retry_replaces_its_refusal`,
  `ux_chat_30_one_card_for_a_message_counts_what_waits_as_not_made`,
  `ux_chat_30_a_yes_to_what_waited_is_told_as_made_on_the_one_card`,
  `ux_chat_30_the_one_card_names_only_what_still_waits`,
  `ux_chat_30_a_change_proposed_again_waits_once`,
  `ux_chat_30_only_the_claude_app_gets_one_card_for_a_message` and
  `app/e2e/updated-card-link.spec.ts` (`ux_chat_30 …`).
- **UX-CHAT-31** `shipped` What did not happen comes first on the card, with its true
  reason ("Not archived: you edited it", "it is locked"), and the title counts it as not done ("2 of 3 pages
  archived"). When Wenlan can't tell why a page is yours, it says only you can,
  never a guess; when Wenlan gave no clear answer, the card says that and not "nothing
  changed". When only the AI tool got the reason, the card says to ask it. It holds for pages, folders and forgetting; when a new memory, source, rule or skill
  is refused, the AI says so in words.
  A change Wenlan never answered for stays on the card, whatever a later try says. A call that changed nothing says "No change to show", so the
  place the AI app keeps for the card is never an empty box.
  原文：the "Pricing, not archived" line of the drawing they approved with "Yes, build
  it" (2026-12-28).
  Tests `ux_chat_31_what_did_not_happen_comes_first_and_counts_as_not_done`,
  `ux_chat_31_a_refused_archive_says_the_true_reason` and
  `app/e2e/updated-card-link.spec.ts` (`ux_chat_31 …`).
- **UX-CHAT-34** `shipped` A rule change too long for the AI tool's question box
  is asked there as a summary, not split up and not sent elsewhere. In at most
  four lines the box names everything a yes does: how many rules it adds,
  changes and removes, each by how it starts when there is room and always so
  for the changed and removed ones (new words can turn a rule around), the heading each one sits under (without its "#", and not when it is the only one), who
  gets it, tools it leaves out, and any extra step, then "Read all:" with the
  address where all of it is read (UX-CHAT-25), short enough for one line. Who
  gets a rule is said in the same words in every box: "all your AI tools", with
  "except …" for any that does not. A rule put where a different one went out counts as one
  added and one removed. If that would be cut, there is no such address, or the
  change is to a read-when-needed rule or to more than one set of rules, or puts the
  same rules in another order, it waits
  in Wenlan as before. A yes counts only for the version the box summed up, and is taken back like any
  other (UX-CHAT-19). A change the box can show whole is still shown whole (UX-CHAT-19). Tests
  `ux_chat_34_a_long_change_is_asked_as_a_summary`,
  `ux_chat_19_ai_tool_cannot_answer_a_restore_or_a_conflict_and_sums_up_a_long_change` and
  `ux_chat_34_a_yes_to_the_summary_applies_that_change`.
  原文：Qi-Xuan 2026-12-28（"I'm just afraid if the change is too much, then it
  becomes really long. No one."；「may your yes count for a long change from a
  summary? … only if the summary names everything your yes does」→ "Yes"）。
- **UX-CHAT-33** `shipped` A memory that waits for the person's yes (a
  preference, tool problem or lesson, UX-CHAT-5) is asked about in the AI tool
  on this computer, in its own question box: right after a preference is saved,
  when the person wants to confirm one, or one after the other when they ask
  what waits (`decide_held_memory`, `confirm_memory`), at most 5 at a time and
  after memories on hold (UX-MEM-7). The box shows all of the memory, and the yes
  counts only for those words, kept there and of that kind: if any of it changed
  meanwhile, or a newer memory took its place, nothing is confirmed.
  A preference outside every Space is asked as "Make this a rule for all your AI
  tools?", and the yes makes it one. In a Space the box names the Space, and a
  rule for all tools waits for a yes of its own, which the reply says.
  If only adding the rule fails, the AI tool says the memory is confirmed and the
  rule is not there yet.
  A no leaves the memory waiting (UX-CHAT-32); closing the box stops.
  One the box would cut, or with hidden letters, is not asked there and is said
  to wait. An AI tool still can't confirm one itself, and over the web nothing
  changes. Tests
  `ux_chat_33_each_waiting_memory_is_asked_and_answered_on_its_own`,
  `ux_chat_33_confirming_one_asks_the_person_there_and_then`,
  `ux_chat_33_a_yes_whose_rule_failed_says_both_parts`,
  `ux_chat_33_a_yes_that_makes_no_rule_is_not_told_as_one`,
  `ux_chat_33_a_yes_to_a_memory_replaced_meanwhile_confirms_nothing` and
  `ux_chat_33_a_yes_in_the_box_confirms_only_the_memory_it_showed`.
  原文：Qi-Xuan 2026-12-28（"And that includes the skills rule and everything,
  should be able to be approved here, making our life easier."）。
- **UX-CHAT-32** `shipped` A yes-or-no question in an AI tool's own box has just
  that tool's two buttons, no menu above them, and its last line says what each
  does: "Accept makes this change. Decline changes nothing." This holds only
  where the box was seen to start on the no, so that a stray Enter never says
  yes: today Claude Code's terminal from 2.1.339. Everywhere else (Codex, older
  versions, the Code tab of the Claude app, any tool not tried) the person picks
  "Yes" in a choice that starts on "Not now". A question with more than two
  answers keeps its named answers. Tests
  `ux_chat_32_two_buttons_only_where_the_box_starts_on_no`,
  `ux_chat_32_accept_is_the_yes_where_the_box_has_two_buttons` and
  `ux_chat_34_a_long_change_is_asked_as_a_summary`.
  原文：Qi-Xuan 2026-12-28（"What u think about the uiux" 附兩張問題框截圖；
  "making our life easier"）。
- **UX-CHAT-35** `shipped` An AI tool on this computer that deletes a page always asks
  the person first, whoever wrote the page, and deletes it after their yes. Its own
  question box names the page and its Space, and says that it can be restored later and
  that people it is shared with lose it too. Deleting means archiving: the yes archives
  that page as it was when named, one the person wrote, edited or locked too, and the
  reply gives the Undo. A page changed meanwhile, no answer, or any other answer deletes
  nothing. A name the box would cut, or with hidden letters, is not asked there, and the
  page stays. Deleting a folder with pages in it asks the same way, once, with the
  number of pages, theirs too; the yes covers only the
  pages that were in it then, and a folder with any other page stays. Every AI tool on
  this computer that Wenlan sets up gets the tool that asks, for pages and folders. An AI tool without a
  question box, held to one Space, or on the web cannot delete a page that may be the
  person's: one they wrote, edited or locked, and one an AI tool wrote for them without
  enough sources to tell it from theirs. Any other page it may delete there, when the
  person asks for it in the chat, with Undo. Deleting for good
  stays in Wenlan. Check: ask an AI tool to delete a page you wrote, answer no, and the
  page is still there; answer yes, and it is in Archived pages with Undo. Tests
  `ux_chat_35_archiving_the_persons_page_is_asked_in_the_box`,
  `ux_chat_35_archiving_a_folders_pages_is_asked_in_the_box`,
  `ux_chat_35_a_yes_in_the_box_deletes_a_folder_with_the_persons_pages`,
  `ux_chat_35_a_tool_held_to_one_space_asks_too`,
  `ux_chat_35_what_cannot_be_deleted_as_asked_stays`,
  `ux_chat_35_a_page_changed_meanwhile_stays`,
  `ux_chat_35_a_title_the_box_cannot_show_is_not_asked`,
  `ux_chat_35_only_a_whole_yes_is_a_yes`,
  `ux_chat_35_a_yes_in_the_box_archives_only_the_page_it_named` and
  `ux_chat_35_what_the_spec_promises_in_the_chat_has_its_everyday_tool`, which lists
  the promises made for the chat with their tools; a new promise adds its row.
  原文：Qi-Xuan 2026-12-28（"And that includes the skills rule and everything,
  should be able to be approved here, making our life easier."）、2026-12-29（"If if they
  wanted to delete it, they should ask me always. But under my approval, they should be
  able to perform that actions, right?"）。
- **UX-CHAT-36** `shipped` An answer says where it knew that from: when it rests on
  something another AI tool saved, it names that tool once, inside the sentence:
  "The hosted plan is $18 a month (saved from Claude Code)." No line is added, and
  nothing is said when the answer did not need Wenlan. This is the one exception to
  UX-CHAT-7, where reading stays quiet. AI tools on the web do the same.
  Proposed by the agents, not yet confirmed by Qi-Xuan: only an AI tool Wenlan
  knows by name is named; what this same tool saved, what came from a folder or a
  teammate, and pages (many tools may have written in one) carry no credit; and the
  answer names the tool, never "you told Claude Code", since a saved memory does
  not show who said it. Text written for others or kept (a mail, a page, code, a
  memory) never carries it, and no line about it goes around that text. What was
  saved on the web is credited to "an AI tool on the web": Wenlan does not keep which app it was, so one web app gets no credit for
  what another one saved. A newly saved fact or decision is not called
  unconfirmed: it waits for nobody's yes, and the mark made answers send the person
  off to check it.
  Check: save a price from Claude Code, ask for it in Codex and in a web AI tool:
  the answer has the credit once, inside the sentence. Ask it in Claude Code, and
  ask something that needs no memory: no credit. Tests
  `ux_chat_36_only_another_known_ai_tool_is_named`,
  `ux_chat_36_every_ai_tool_wenlan_names_can_be_credited`,
  `ux_chat_36_recall_names_the_other_ai_tool_a_memory_was_saved_from`,
  `ux_chat_36_a_saved_fact_is_not_marked_unconfirmed` and
  `ux_chat_36_facts_with_a_request_name_the_other_ai_tool`.
  原文：Qi-Xuan 2026-12-29（"Agree all and also consider the web UI experiences"，回覆
  旅程清單第 3 項「An answer says where it knew that from」）。

## The big map

- **UX-GRAPH-1** `shipped` The map first lays related topics out as named
  regions, kept apart from each other, with small islands at the edge. After
  that, opening it does not rearrange it, except that a small group left far from
  everything it links to moves beside it, once (as built, proposed by the agents, not yet confirmed by Qi-Xuan), and something new goes next to the
  region it belongs to. The first time the map switches to the new layout, a
  note in the corner says so and lets you put the old one back.
  原文：地圖先把相近的主題排成一塊塊有名字的區域、區域彼此分開、小島靠邊，之後打開不重排，新東西就近放進它所屬的區域。第一次換成新排法時，角落會說一聲、能放回去。
- **UX-GRAPH-2** `planned` Three zoom levels (this thing, nearby, everything)
  with continuous motion; points do not jump.
  原文：拉遠三段：這件事 → 附近 → 全部，畫面連續，點不跳位置。
- **UX-GRAPH-3** `planned` Drag, delete, add points, connect and lasso, and it
  is all still there after reopening. What the AI adds is dashed until you
  accept it.
  原文：拖、刪、加點、連線、圈選都可以，重開還在；AI 加的是虛線，你收下才變實線。
- **UX-GRAPH-4** `planned` Lasso three points and press "take to chat": the AI
  tool receives a summary with sources, including the lines you drew.
  原文：圈 3 個點按「帶去對話」，AI 工具收到摘要和出處，連你連的線一起帶上。
- **UX-GRAPH-5** `planned` The morning after a night changed something, the
  big map shows one line in its bottom-left corner: what last night did, with
  "Replay" and "Undo". It counts only the current Space, shows only that day,
  and is gone after Undo. Undo takes back the whole night for every thing;
  one thing's own page still undoes just that thing. Home keeps its names line
  and adds only "Replay": no counts (UX-HOME-2) and no Undo.
  原文：☾ 昨晚：寫了 8 個重點，接上 5 個 · 看回放 · 還原。首頁只多「看回放」，不放數字、不放還原（2026-11-06「照建議」）。
- **UX-GRAPH-6** `planned` "Replay" plays last night on the big map: new
  points grow out of their thing, then points fly to sit beside their topics,
  with no lines, in at most five camera stops, then everything goes home.
  Skip, Esc or touching the map ends it at once. It only ever starts when you
  press it. With reduced motion the changes are marked at once instead.
  原文：看回放：新的點從那件事長出來，再飛到主題旁邊，不畫線，最多停五次；永遠是你按了才播（2026-11-06「照建議」）。
- **UX-GRAPH-7** `planned` The AI merges, replaces and updates on its own at
  night, and each one is shown on the big map and can be undone. How it looks
  is designed as a whole and agreed before it is built.
  原文：合併、取代、更新由 AI 自己做，可以還原，在大圖上看得到（2026-11-05「可以的，以上」）。
- **UX-GRAPH-8** `shipped` A memory is filed under the topics it is about. It
  is never filed under a topic you archived, and never under a topic so common
  that it is linked to a large share of everything; a memory that names only
  such a topic stays unfiled until a real one fits. Archiving a topic moves its
  memories to another shown, specific topic they are linked to, or leaves them
  unfiled, and restoring the topic puts them back unless you filed them under
  another shown topic since. Every move of a memory's main topic
  records who moved it, why and when, and can be undone.
  原文：「都同意，請根據這去解決根本問題」（2026-11-08，回覆信任檢查清單：記憶的主題看內容決定，歸錯可以查、可以退回）
- **UX-GRAPH-9** `shipped` The AI does not make a topic out of something that
  only looks like code, a pull request number or a sentence (five words or
  more, unless every word is capitalised the way a name is, as in "The Lord of
  the Rings"). When the AI adds another name to a topic only because the two
  read or are spelled alike, that name stays a guess: the next mention of it
  is checked again instead of being filed under the topic straight away. A
  name taken off a topic is never put back on it by the AI, not even when two
  topics are merged. You cannot take a name off a topic yet.
  原文：「都同意，請根據這去解決根本問題」（2026-11-08，回覆信任檢查清單：記憶的主題看內容決定，歸錯可以查、可以退回）

## Finding things

- **UX-FIND-1** `planned` One box; results include pages, points on the map and
  original words from conversations. The groups come in this order: what you're
  working on, pages, points on the map, the words said in conversations, then
  topics. Memories, the AI's own notes, have no group of their own.
  Search also works while the open page can't be saved; the page keeps its edit.
  Test `UX-FIND-1: searches, with the editor still open, when the page cannot be
  saved`.
  原文：一個框，結果包含頁、圖上的點和對話裡的原話。選擇卡「一个搜寻框找全部」（2026-11-01 22:19）；分組順序「正在做的事 → 笔记 → 图上的点 → 原话」、主題留在最後，「其他都可以」（2026-11-01 23:47）
- **UX-FIND-2** `shipped` Opening a source shows that sentence with a little
  of what came before and after, and where it is used. You can expand it to
  the whole original. Imported originals stay backstage: they are not in page
  lists or on home. The whole conversation reads like the AI tool it came from:
  the person's words in a light bubble on the right, the AI's replies across
  the width; the short preview stays one column with who spoke.
  原文：點出處只顯示那一句和用在哪，文瀾裡不顯示整段對話。「C 啊，不过能看到前后一点点的话会更好，然后也能展开看全部」（2026-10-31 16:54）「一般这种对话怎么渲染会更适合一些？就像现在这样在左边，还是说要左右左右这样子的？」（2026-11-02 16:03）「2. 同意」（2026-11-02 16:47）
- **UX-FIND-3** `shipped` There is "open in the original AI tool": Claude Code and Codex
  give the command that continues the conversation, and a chat brought in from
  ChatGPT or Claude opens on that site.
  原文：有「在原本的 AI 工具打開」。
- **UX-FIND-4** `shipped` The left side reads, top to bottom: the
  Private/team switch (only for someone on a team), Search, Activity (活動),
  Rules (規則), Skills (技能), Starred (UX-FIND-6), Recent, Pages with About you
  (UX-YOU-4) as its first row, and Settings at the bottom. Everything on it follows the switch. The order never changes.
  Rules and Skills keep their rows even when empty and never show totals. A dot
  shows on Activity only when something waits for the person. An open page or
  Space lights its own row; a page kept in Rules or Skills lights that row.
  Pages (頁面) is the one list of Spaces, folders and pages; there is no second
  column. A Space and its folder are one row, with the planet; a folder in no
  Space is a row beside them, with the folder. Where Spaces keep no folders of
  their own, a Space's row holds its pages that lie in no folder. Each opens in
  place to the folders and pages inside, the open ones stay open after a refresh, and a
  Space's name also opens the Space. Until the person moves a row, the list
  holds the most used Spaces and folders that fit the window, A to Z; which
  ones change only when the app opens again, the window's height changes, or
  Starred or Recent grows. The
  last row, More, has their number and opens in place, scrolled into view: the other Spaces and
  folders, a filter over the whole list, the pages in no row, Archived pages
  when there are any, and All Spaces. When everything fits, the pages in no row
  stand in the list. The folders Rules and Skills keep have no row here: their
  own rows are above.
  The person's own order: dragging a Space or folder shows a line between two
  rows, and it lands there; only a page goes into a folder. A drop on More, or
  "Move to More", puts a row away, and dragging it out, or "Move out of More",
  brings it back. Option+Up and Option+Down (Alt on Windows and Linux) move the
  row in focus. After the first move the order stays, is saved with the library
  rather than the window, and a new Space or folder joins at its end; in a
  short window the last rows wait under More. Folders inside a folder are
  reordered among themselves; pages inside run as before. While the library does
  not answer with the saved order, nothing can be moved, so it is never
  overwritten; an order that is damaged starts over.
  `wenlan spaces order` shows and changes the order of the Spaces and top-level
  folders, so a person or their AI tool can arrange them without the app. Test
  `spaces_order_puts_the_named_rows_first_and_leaves_the_rest_where_they_were`.
  Beside the heading Pages are the graph and one pencil, with New page and, on
  the private side, New folder. Pointing at a row shows a plus, for a new page inside, and "…": a
  folder's has New page inside, New folder inside, Rename, Move to More and
  Delete; a page's has Open in new tab, Rename, Move to folder, Star, Archive
  and Delete.
  With the sidebar shrunk to icons the lists are left out, and the Pages icon
  brings the full sidebar back. A team member's own browser page keeps the
  earlier rows (Home, Spaces, Rules, Plugins, Docs), and the earlier
  layout can be brought back in Settings › Experiments for now.
  Rules and Skills open their list in the main area. With no
  page to open, or once the last tab is closed, the main area holds only a
  short line and New page, or Home in a library that still has one (UX-HOME-8). Where the sidebar is hidden or waits behind its button, and in
  the example, that screen lists the folders as cards and then the pages in no folder instead. The Skills tab under Plugins and the
  Rules page still list their pages. On a team's side, Rules lists that
  team's rules and Skills its skills, for the owner and for a teammate, and none
  of the person's own; "No rules yet" shows only once the team was read. Two
  questions about the person's whole library wait on the private side: the new
  rules found in their pages across all Spaces, and whether to arrange folders
  by Space.
  A Space's own screen still asks about that Space's new rules. Test
  `UX-FIND-4: every screen with a team chosen shows that team's things and none
  of the person's own` opens every screen that has a team's side. An
  empty section's list says so in a few words. A person's own folders live
  under Docs. Nothing moves on disk: Rules is the pages in a folder named
  Rules (規則, 规则) and the "How I work" pages, Skills is the pages in a folder
  named Skills (技能), and Docs is every other page. A Space's own folder is
  never read as one of these, so a Space called Rules or Skills keeps its
  pages under Docs, and every page is listed in the one section that counts
  it. New under Rules or Skills puts the page in that section's folder
  outside every Space's folder, making it if needed; when that cannot be
  done it says so and makes no page elsewhere. A page picked from a list
  opens in the group of pages that has focus. Recent (最近) lists the last three
  pages opened on this computer that are neither starred nor open in a tab; the
  one just clicked keeps its row until the person opens something else. On a team's side it also
  lists the pages published to the team that were opened here, and Search lists them under Recently
  opened; one the team took back leaves both. It looks
  like the list below it, folds, and is left out when empty. "Changed by" and a name
  shows under one only when someone else changed it since it was last read.
  There is no Library (檔案) or Wiki layer.
  Folders run A to Z whatever their capitals, until the person moves one. Cmd-click (Ctrl-click on Windows and Linux), the middle
  button or "Open in new tab" opens a page beside the tabs already open, and the middle button closes a tab.
  A folder is renamed in its own row from its menu; its pages, drafts and files follow, and a name that cannot
  be used stays there with the reason. A folder that belongs to a Space, a team, a linked vault, Rules or Skills
  offers neither rename nor delete there. Deleting an empty folder needs no question; one that holds pages asks
  once, with their number, and they move to Archived pages. A page still being written counts too: the question
  says it stays, and it moves out of the folder (test
  `ux_find_4 asks before deleting a folder with a page still being written, and says it stays`).
  That yes covers only the pages that were in it then: with any other page in it, the folder stays and says so,
  here and in `wenlan pages delete-folder` (test
  `ux_find_4 a yes to deleting a folder covers only the pages asked about`). A folder holding any other file stays, and says so.
  An AI tool and `wenlan pages rename-folder` and `delete-folder` do the same and get the same reasons.
  Dragging a page onto a folder moves it there, with Undo; dropped among the pages in no folder, it leaves its
  folder. In a Space's folder it joins that Space. A page never goes into or out of a team's, shared, linked
  vault's, Rules or Skills folder by a drag.
  The list stays while the person is on any screen. A page whose last update failed carries a small amber dot, and so does a closed folder holding one, which says "A page here didn't update". Recent pages are also on Home. Archived pages stay out of the
  list; the row under More opens them, search finds them, and an archived page opens read
  only with Restore. Topics have no entry of their own, since few open them:
  a topic opens from a page, the graph or search, and the list of every topic
  from the graph's top corner.
  There is no Memories row and no
  Sources row on the left side: a source is what a sentence cites, so a source
  shows which pages cite it, and the list of added files and links, and
  Memories, open from Settings.
  When a source can't be reached (moved, or its drive unplugged), Activity says
  so in its own place at the bottom left, not on Home, and opens that source.
  原文：選擇卡「Yes, build it」（2026-12-27 17:27Z，問：「Build this one sidebar, with rows you can drag into your own order?」，取代左欄的 Pages 列、Spaces 清單和旁邊那一欄資料夾）「single list is better」（2026-12-27 17:07Z）「I should be able to drag and move around, right? Like my own order, not just A to Z.」（2026-12-27）
  原文：「Yes」（2026-12-22 07:08Z，回答左欄草圖與 Spaces 的做法，取代「七列」和「左欄什麼都不收合」）選擇卡「Yes, update them」（2026-12-23 19:46Z，問：把規則改成新左欄的樣子）
  原文：「do we still need those numbers there from best UI/UX」（2026-12-12 01:11Z，指左欄 Rules／Skills／Docs 的總數）「yes」（2026-12-12 01:11Z，回答：拿掉總數，只有等他處理的事才顯示數字或圓點）
  原文：「以及要把左邊的導覽，只留下重要的，剩下的可以不用特別的 tab」（2026-11-01 22:20）「我确定是、不会特别需要有一个记忆的页面」（2026-11-01 23:35）「活动还是要在的……它就在左下角」（2026-11-01 23:46）「那你说你有什么情况下会特别需要到一个来源的页面，导览页面里面去管理那些东西？感觉机会并不是很大。」（2026-11-02 16:02）「1. 同意」（2026-11-02 16:47）選擇卡「左下角「活动」」（2026-11-02 18:11）「因為現在選項沒有很多，全放出來也還好」（2026-11-02 19:38）「我们会有左边的 navigation pane，然后我们还有这个 wiki 再靠右边一个，所以相当于我们会有两个 navigation，这个到底要怎么解决啊？」（2026-11-09 17:46）「同意」（2026-11-09 17:52，一欄方案）「好」（2026-11-09 17:58，草圖）「三種呈現類型有下拉選單過於複雜？」（2026-11-09 19:09）「2 或著 OB 放在哪」（2026-11-09 19:14，已歸檔不放左欄、靠搜尋找）「新建合成一個按鈕？」（2026-11-09 19:36）「主題在想怎麼收起來，沒人會點開那」（2026-11-09 19:37）選擇卡「拿掉，列表放进图谱」（2026-11-09 19:38）「我想要讓 Wiki 不再是那名字，而是改叫更加兼容的 Library? 因為裡面會放更多 skills 等等的東西，更像是資料夾？」（2026-11-15 12:44）「太學術？我以為有比較自然的叫法」（2026-11-15 12:47，否決書庫／資料庫）「那先這樣吧」（2026-11-15 12:50，Library／檔案／文件；2026-11-16 起由下一條決定取代）決定 1、2：「Docs, Skills, Rules are built-in fixed sidebar sections.」「The Library (檔案) layer is removed. Sidebar first level, in this order: Home, Spaces, Docs, Skills, Rules, Graph」「A person's own folders live under Docs.」Qi-Xuan 各以輸入「A」回答（2026-11-16 22:28Z–22:30Z，Graph 移到最下；記錄於 `/mnt/project-files/readme-2026-11/cover-v3/2026-11-16-app-changes-from-cover.md`）；草圖 C「固定側欄：上半七項不動，下面是釘選和最近」獲選（2026-11-17，草圖 `Fixed.dc.html`：「左側上半永遠是同樣七項，下面是你釘選的頁面和最近開過的幾頁。」）「the navigation order should be Rules Skills Docs」（2026-11-29 17:48Z，取代決定 2 的 Docs, Skills, Rules 順序）「我們以前那種 Obsidian 不好嗎」「We've the design and implementation, just got dropped during migration to docs page」（2026-12-04 01:26Z，Docs 的資料夾樹放回頁面旁邊）「the duplicated folders and files on the right page when nothing doc selected?」（2026-12-24 01:05Z）選擇卡「Yes, open my last page」（2026-12-24 01:30Z，問：點 Pages 要不要直接打開上次讀的頁面）「OK」（2026-12-24 07:31Z，回答下一版要做：資料夾改名與刪除、把頁面拖進資料夾、拉寬資料夾欄）
- **UX-FIND-5** `shipped` When an AI tool's lookup finds pages, the pages
  they link to come along in the same answer, at most two, each as its title
  and first paragraph, so no AI tool has to think of following the links
  itself. A linked page outside the caller's Space, or one the caller may not
  read, does not come along. The AI tool reads the rest of a page when it
  needs it.
  原文：「自己 get page links 區別在哪」「可以做些量測，能確認方向對就行」（2026-11-09 03:48）「以上三點都同意」「為什麼不現在做？」（2026-11-09 03:55）
- **UX-FIND-7** `shipped` When an AI tool's lookup finds a page, the answer
  says which section of it matched best, so the AI tool can read that part
  first. When the lookup finds a memory that a page is built from, that page
  comes along too, after the real page hits and under the same Space and
  permission rules: only pages that cite one of the three best memories, and
  only into places real page hits left free, three pages in all, linked pages (UX-FIND-5) not counted (the limits
  came with the code in #1380 and are named here 2026-12-31, proposed by the
  agents, not yet confirmed by Qi-Xuan). `wenlan recall` in the person's own terminal finds
  pages too, with no tool name needed; an AI tool that names itself or its
  session keeps its own permission. (Qi-Xuan's choice, 2026-12-23.) Tests
  `ux_find_7_the_persons_own_lookup_reads_pages` and
  `ux_find_7_recall_asks_as_the_person_unless_a_tool_is_named`.
  原文：「所以我們切段的，不是也會在向量用上？這樣可以不只找頁，一次也能先找到段？」（2026-11-22 01:30Z）「那繼續」（2026-11-22 02:31Z）
- **UX-FIND-8** `shipped` In the browser, every page, memory, skill and rule,
  and the Activity screen, has an address that opens it directly: `#/page/ID`,
  `#/memory/ID`, `#/skill/NAME`, `#/rule/KEY` and `#/activity`; a waiting rule
  change has `#/rule-change/ID` (UX-CHAT-25). It works when the tab loads and when the address changes in a tab already open. An old
  address of a memory, skill or rule that is gone opens that kind's list
  (Memories in Settings, Skills, or Rules) with one plain line saying it is no longer here, never a blank screen; when the
  list could not be read, Wenlan says that instead of calling the item gone.
  Tests `UX-FIND-8 opens %s at load and clears the address`, `UX-FIND-8
  switches on hashchange and clears the address`, `UX-FIND-8 returns a
  missing %s to its list`, `UX-FIND-8 tells a memory that is gone from one
  that could not be read`, `UX-FIND-8: a rule's address waits for the hosted
  team's Rules before it can be called gone (%s)`, `UX-FIND-8: a rule's address whose
  team Rules cannot be read says it could not load, not that the rule is gone`
  and `UX-FIND-8: a skill's address whose folder scan fails says it could not
  load, not that the skill is gone`.
  原文：「Sounds good, let's go build, you as the lead」（2026-12-16 08:29Z，同意專案討論串「Show people when Wenlan updates and is used」的做法；本條文字由 AI 寫）
- **UX-FIND-9** `shipped` Activity says what an AI tool read in plain words.
  On your own side it lists changes, and what tools read is one choice away,
  under Action's Read entry; reads never push a change out of the newest 100.
  A memory title is a link only when the daemon returned an address for that
  memory. A page tag on a created, grown or updated page is a link only when
  the daemon returned that page's address; otherwise it keeps its plain title.
  That address comes from the page id the row stored, never from its title.
  Any other row about a page, such as a page read, rules read or reported
  rule, opens the addressed page from its sentence. A forgotten memory, an
  archived page, and a later page that only took an earlier one's title are
  never opened. Rules handed to a tool while it connects are not a read.
  Reading held skills opens the skill only while that skill is in the held
  skills list; reading personal rules opens Rules. Every row opens only an
  address returned for it, and the same item has one control in a row.
  Reads of the person's own rules and skills belong to no Space, so they appear
  in Activity only when no Space is chosen.
  Adjacent reads of the same item by the same tool within a minute appear once.
  Action labels and sentences are localized in English, Simplified Chinese and
  Traditional Chinese. The feed never shows a raw action key, identifier or
  stored JSON. Tests `UX-FIND-9 opens only daemon-addressed memories, pages
  and Rules`, `UX-FIND-9 keeps unavailable addresses plain`, `UX-FIND-9 opens
  a held skill only while it is held`, `UX-FIND-9 folds adjacent reads by the
  same tool`, and `UX-FIND-9 uses localized plain words for a rules read`.
  原文：「Sounds good, let's go build, you as the lead」（2026-12-16 08:29Z，同意專案討論串「Show people when Wenlan updates and is used」的做法；本條文字由 AI 寫）
  Qi-Xuan, 2026-12-24 ("OK" to "Show changes first in Activity, with what your tools read behind a filter").
- **UX-FIND-6** `shipped` Any page of your own can be starred from its More
  menu, or by right-clicking it in a section's list. Starred pages have their
  own section on the left, under Skills and above Recent, that folds and has no
  limit; they never take Recent's places. One click opens a page. Hovering one
  shows a small x to take it off, the page's menu does too, and dragging
  changes the order. Taking one off never touches the page. With nothing
  starred there is no Starred heading. Test `UX-FIND-6: a starred page dragged
  down lands below the row it is dropped on, dragged up above it`.
  Stars stay on this computer, like a page's look (UX-LOOK-6). A team's side
  shows only starred pages of that team's Spaces; the example shows none.
  原文：「甚至在想導覽頁也能讓他們自由產生」「現在說的客製化還延伸到新的導覽，比如說要搞 skills hub or agents 等等 自由發揮」（2026-11-15 08:24–08:27）「可以」「是指 `我的` 用詞不好」（2026-11-15 13:20，草圖）「不放也行」（2026-11-15 13:21，那一段不放標題）「釘選左側改成丁選。大家也可以右鍵在左側邊欄的頁面丁選」（2026-11-15 13:53）草圖 C 獲選（2026-11-17，`Fixed.dc.html`：釘選有「釘選」小標題，下面接「最近」；取代「那一段不放標題」，右鍵改在各區的列表頁）選擇卡「Yes, update them」（2026-12-23 19:46Z，問：把規則改成新左欄的樣子）

- **UX-FIND-10** `shipped` A lookup answer, in your own AI tools and in the
  terminal, says the day each memory and page last changed (a page the results
  link to as well), and marks a page that is waiting for an update because a
  source it was written from changed or was removed, or because a
  suggestion to correct an outdated sentence, or to update the whole page from
  its changed sources, waits for your answer; an AI tool that reads the page is
  told which sentence, or that the whole page waits. AI tools are told to trust
  a memory that disagrees with such a page, whichever day is later. A page that
  follows another page or code says so in its own way, and a team member's
  connection shows no mark yet. Proposed by the agents, not yet confirmed by Qi-Xuan:
  if you undo Wenlan's correction, an AI tool reading the page sees the sentence
  you put back and the newer decision it contradicts while that decision still stands.
  Tests
  `ux_find_10_an_undone_correction_names_the_decision_that_still_stands`,
  `ux_find_10_read_page_explains_undone_corrections_only_when_present`,
  `ux_find_10_a_hit_says_its_day_and_whether_the_page_waits`,
  `ux_find_10_a_title_carries_its_day_and_says_when_the_page_waits`,
  `ux_find_10_a_page_waits_until_its_suggestion_is_answered`,
  `ux_find_10_a_page_waits_until_its_suggested_update_is_answered` and
  `ux_find_7_a_memory_hit_brings_the_page_built_from_it`.
  原文：「Yes」（2026-12-24 18:03Z，回答：把三個缺口當作 0.24.3 之後那一版的目標，第一項「Search shows dates and marks outdated pages.」）
- **UX-FIND-11** `shipped` What you only asked or left open is not a fact or a
  decision. A lookup marks it as an open question, in your AI tools and in the
  terminal, and so does reading that memory whole; the reminder with your
  prompt leaves it out, and Wenlan writes no page from it. Two open questions Wenlan merges
  are still one, those kept before the mark existed get it too, and one you
  rewrite yourself is what you say, no longer a question. Tests
  `ux_find_11_a_question_the_person_asked_comes_back_as_one`,
  `ux_find_11_recall_says_which_memory_is_only_a_question`,
  `ux_find_11_a_merge_of_two_open_questions_stays_open`,
  `ux_find_11_open_points_from_older_versions_are_marked_once` and
  `ux_find_11_a_title_says_it_is_only_a_question`.
- **UX-FIND-12** `shipped` While the search model is missing (its first
  download is still running, or the network blocks it), Wenlan searches by
  words and says so, for your own library, in your AI tools (a Brief on a topic too), `wenlan recall`, `wenlan status` and
  `wenlan doctor`, so nobody takes "nothing found" for "never saved". A page
  that has some of the words still comes back, the best match first. A word in
  a script written without spaces (公寓) is found inside a sentence, with the
  model and without it. Proposed by the agents, not yet confirmed by Qi-Xuan. Tests
  `ux_find_12_without_the_model_a_page_with_some_of_the_words_is_found`,
  `ux_find_12_a_chinese_word_inside_a_sentence_is_found`,
  `ux_find_12_a_search_by_words_only_says_so`,
  `ux_find_12_a_brief_on_a_topic_by_words_only_says_so` and
  `ux_find_12_status_says_the_search_model_is_missing`.
- **UX-FIND-13** `shipped` When a page is corrected, its line in the page list,
  the one an AI tool reads first, says the new answer right away, on every
  computer the page reaches. A summary someone wrote separately stays as it is.
  Proposed by the agents, not yet confirmed by Qi-Xuan. Tests
  `ux_find_13_a_correction_reaches_the_page_list_without_a_restart`,
  `ux_find_13_a_start_keeps_a_summary_someone_wrote`,
  `ux_find_13_a_steep_rewrite_keeps_a_summary_someone_wrote`,
  `ux_find_13_a_background_refresh_keeps_a_summary_someone_wrote`,
  `ux_find_13_a_steep_rewrite_fills_a_page_without_a_summary` and
  `ux_find_13_a_line_differing_only_in_source_marks_is_refreshed`.
- **UX-FIND-14** `shipped` An AI tool that reads a page gets its text, its
  version, what is out of date and which source backs which sentence, without
  Wenlan's own bookkeeping, so a short page stays a short read. A source that
  only shares the words and that no model has read says so.
  Proposed by the agents, not yet confirmed by Qi-Xuan. Tests
  `ux_find_14_a_page_read_keeps_the_text_and_leaves_out_the_bookkeeping` and
  `ux_find_14_a_page_read_says_which_sources_no_model_has_read`.

## Activity

Agreed together: 選擇卡「Yes, add the six lines」（2026-12-25 17:14Z，問：Add six lines to the design rules saying how Activity works today?）；「Yes, correct both」（17:18Z，問：Correct two of the six Activity lines?）

- **UX-ACT-1** `shipped` On your own side, the list is newest first, in two
  parts: "New since you were last here" and "Earlier". What waits for you
  stands above both.
- **UX-ACT-2** `shipped` On your own side, a "Who" filter offers you, each AI
  tool and Wenlan. Each row shows the same name the filter offers. A page Wenlan
  added to by itself shows under Wenlan and under the tool its words came from.
- **UX-ACT-3** `shipped` A run of your own saves of one page shows as one row,
  with See what changed.
- **UX-ACT-4** `shipped` Steeping and suggestions stay folded at the bottom,
  and open only when you open them or a link leads there.
- **UX-ACT-5** `shipped` On a team's side, Activity shows only what
  happened in that team, grouped by person: changes and reads in its
  Spaces, and each page published to it, opening the team's copy. One event in
  several of its Spaces shows too, but never one that also touched another Space
  (test `ux_act_5_an_event_in_two_of_a_teams_spaces_is_on_its_side`). A team whose
  server can't be reached says so, never that nothing happened. A
  teammate's AI tool reads "a teammate's AI tool", never its stored name.
- **UX-ACT-6** `shipped` The first time you open a team in a window, it opens
  on Activity.
- **UX-ACT-7** `shipped` The menu bar panel is read at a glance: the three
  newest pages under "New in your brain", one line each with title and when
  it last changed ("5 min. ago", "Yesterday", a date), then how many
  memories were first saved today, which opens Memories (no row for none), and
  nothing about work Wenlan does by itself, unless it is stuck: no page changed
  for a day, though automatic Steep was on with something to write from, or with every
  try failing, for eight hours of it. Then one line says so and opens Activity, which says why. Who changed a page is in the
  page's own history.
  Search sits at the top with a Quick capture button beside it, not a second
  row, each with the keys that open it, and only the keys that work right now.
  Test `UX-ACT-7 shows recent pages, one line each, and stays quiet when nothing needs the user`,
  `saved_today_counts_only_memories_first_saved_since_then`,
  `pages_are_stalled_only_after_a_day_with_material_waiting`,
  `a_writer_that_fails_every_time_is_a_stall`,
  `a_model_that_never_answers_is_a_stall_and_its_items_come_back`.
  原文：「Quick capture as better way than now to show and the shortcut?」（2026-12-26 06:37Z）；「New positioing as the brain, anything to update for the panel as well?」（06:39Z）；「New would be a little complicated?」（07:43Z）；「What's the time on the right of each page」（07:53Z）；「sth still added for each page? Or sth like memories missing?」（07:55Z）；「Quick capture need extra row」（08:02Z），選「Yes, one line」（08:15Z）

## What AI tools made (HTML, images)

- **UX-ART-1** `shipped` Saved HTML opens in Wenlan looking exactly like the
  original.
  原文：存進來的 HTML 在文瀾打開，跟原本一樣。
- **UX-ART-2** `shipped` It is a page with its source: which conversation, and
  when. That is the conversation that saved it and the day it did, also after
  another conversation added a note.
  原文：它是一頁，帶出處：哪段對話、什麼時候。
- **UX-ART-3** `shipped` The AI never rewrites it. If the facts change later, it
  only adds a note.
  原文：AI 不改寫它；後來事實變了，只加註記。
- **UX-ART-4** `shipped` When the AI draws a plan, a flow or an architecture,
  or a diagram you keep building on, it keeps it in Wenlan without being asked.
  Throwaway sketches are not kept. A text drawing (ASCII) counts. A
  conversation that kept a diagram always goes into a thing, so the diagram
  shows under it, also when it kept it after the conversation was left out
  (test `ux_art_4_a_diagram_kept_later_brings_its_conversation_back`).
  原文：有用的图自己存：画出计划、流程、架构，或你接着用的图，AI 自己存；随手小草图不存。eli5 的 ASCII 图也算。（2026-11-08 22:26）

## Material cards on a page

The original pictures, videos and sounds stay where they are. A page names them
in cards, and Wenlan tells you when one is no longer what its card describes.
Approved with the sketch on 2026-12-27 16:00Z ("Yes, build it").

- **UX-MATERIAL-1** `shipped` A `> [!material] Title` block is drawn as a card:
  its preview, its name and one line. Neighbouring cards sit side by side. The
  file's path is never shown on the card, and the page stays plain Markdown.
  (UX-MATERIAL-7 is for a card with several files.)
- **UX-MATERIAL-2** `shipped` When an original changed or is gone, its card says
  so with one button, and one line above says how many need a look. Fine cards
  say nothing. A file never seen on this computer is only said to be not here.
  In a folder, a file with a new date counts as changed, also when its size is
  the same. A folder of over 5,000 files says how many are not checked.
- **UX-MATERIAL-3** `shipped` One dialog settles them one after another. Changed:
  before and now, with "Still fine", "Edit the card" and "Stop tracking". When
  the card has no picture, it says there is no earlier one to compare with.
  Missing: Wenlan looks nearby first and asks where it is only when it finds
  nothing. No file is ever moved, copied or changed.
- **UX-MATERIAL-4** `shipped` The same works from an AI tool and the terminal on
  this computer (`page_files`, `wenlan pages files`). A tool connected from
  elsewhere hears nothing about files on this computer: in a page it reads, the
  files have names and no folders, and a page it writes back keeps their paths.
  The repository of code a page relies on is named the same way.
- **UX-MATERIAL-5** `shipped` A card names the other pages with a card for the
  same file, or for the folder it is in, and each name opens that page there.
  A person links nothing by hand. A folder is not used by a page that only uses
  a file with a card of its own.
- **UX-MATERIAL-6** `shipped` A card line `Dropped: why`, or `Dropped for
  <picked card on the same page>: why`, fades that card, all of it when it has no picture. Any other page that still uses the file
  says it was dropped and why, with one button to the one picked. Where that page
  names it in its text, it says in which page, right after the name; a page that
  says for itself what came of the file shows only its own words.
  An AI tool that writes such a page is asked to tell the person in its answer. Test
  `a_page_read_or_written_here_names_the_originals_that_are_not_as_the_card_says`.
- **UX-MATERIAL-7** `shipped` A card for several files shows each one's name. A
  press on the name of a picture, video or sound shows or plays that one in the
  card; a file that is gone is crossed out.
- **UX-MATERIAL-8** `shipped` A card is one way to lay a page out, not the only
  one. An AI tool keeps the page's own layout (one on the web is told so too, test
  `ux_material_8_a_web_ai_tool_is_told_to_keep_a_pages_layout`), and saves why a card was dropped
  only when the person said why. A person can add a card by hand from the "/"
  menu.
- **UX-MATERIAL-9** `shipped` A picture, video or sound is followed wherever a
  page names it by its full path in backticks: in a list, a table or a sentence.
  When it changed or is gone, a few words and one button stand right after its
  name; a fine one, or one never seen on this computer, says nothing. Any other
  file or folder is followed only on a card, because code changes all the time.
- **UX-MATERIAL-10** `shipped` What was picked or dropped, and why, is plain words
  right after the file's name, or starting a later line or cell of the same paragraph,
  list item or table row, or any line of its card: `Picked: calmer`, `Dropped for Hall: too
  dark` (as built, proposed by the agents, not yet confirmed by Qi-Xuan). An AI tool writes and reads them, and a person can too. They belong to
  the page that says them, so a clip dropped from one film is free for another.
  Only a card's own `Dropped` line (UX-MATERIAL-6) speaks for every page.
- **UX-MATERIAL-11** `shipped` When a page has a card for a folder, an AI tool or
  the terminal can ask what came right into it since it was first seen or last
  said to be fine, except what the page already follows. Saying "fine" there
  accepts those files and names them; what came while the folder was not
  followed is accepted unnamed. The page itself says nothing about them. A folder
  that already held 5,000 files or more by then is not told apart this way.

## A page's look

- **UX-LOOK-1** `shipped` A page can have a look an AI tool drew. It shows the
  page's current text; changing the text never needs the AI. The page opens on
  its look every time, and the look draws the page's title itself, in the
  place the text's title takes. Only a page that has a look has the pencil (UX-LOOK-2);
  a page without one is unchanged. The desktop app draws looks; the web version
  shows the page's text.
  原文：跟你的 AI 說「把這頁做成 OO 的樣子」，AI 畫一份「樣子」；文瀾打開這頁時把最新內容填進去。改字不用叫 AI，換長相才叫。（2026-11-12）「只有做了樣子的頁才有 `樣子｜文字` 切換」；上下排（樣子+文字）被否決：同一內容出現兩次、不符 UI/UX（2026-11-12 01:43Z）
- **UX-LOOK-2** `shipped` The text is one click away: a pencil in the page's
  top bar, beside its other tools (tooltip "Edit page", 編輯這頁, 编辑这页).
  Pressed, it lights up and shows the text, where you edit; pressed again, the
  look comes back with the edits in it. Nothing sits above the look, so it
  starts where the text's title does.
  原文：「edit text 佔空間太多，而且本身名字也並不直觀」→ 草圖 2：右上角那排圖示多一支筆（2026-11-12 07:44Z）。原本的 `樣子｜文字` 切換被換掉：「Look 這個字難聽」。
- **UX-LOOK-3** `shipped` A look that cannot be shown gives you the text and
  says so in one line.
  原文：樣子顯示不出來 / 卡住 → 自動回到文字，一行小字說明。
- **UX-LOOK-4** `shipped` A look can read this page and the list of pages in
  its Space. The only change it can make is ticking a checklist item
  (UX-LOOK-7). It cannot reach the internet unless you allowed a site
  (UX-LOOK-9), and opens nothing but a Wenlan page.
  原文：樣子只能讀這頁和同 Space 的頁面清單；不能連網、只能打開文瀾的頁。勾清單例外，見 UX-LOOK-7；連網例外，見 UX-LOOK-9。
- **UX-LOOK-5** `shipped` The AI changes a look only when asked; the one before
  is kept and can be put back.
  原文：AI 只在你要求時改樣子；前一版保留可還原。頁面選單多一項「請你的 AI 設計這一頁…」，和「拿掉樣子」（可復原）。
- **UX-LOOK-6** `shipped` A look stays on this computer; it is not shared with
  a shared Space.
  原文：樣子只存在這台電腦，不隨共享 Space 分享。不寫 frontmatter，vault 和頁面檔案一個位元組都不變。
- **UX-LOOK-7** `shipped` Ticking or unticking a checklist item in a look
  changes that line of the page's text, saved as your own edit with Undo. Never
  over text you are still typing; if it cannot be saved, it says so. Not in a
  look that shows an original picture (UX-LOOK-11).
  原文：「123 都要」：在樣子裡直接勾清單，寫回頁面文字，算你自己的修改、可以復原（2026-11-12）。
- **UX-LOOK-8** `shipped` A look shows the page's pictures that are kept in
  the pages folder, in their places. The app hands them in; the look still
  loads nothing itself. A picture too big or unreadable shows its alt text.
  原文：「123 都要」：樣子裡也看得到頁面的圖片（2026-11-12）。
- **UX-LOOK-9** `shipped` A look that names sites it needs (at most five,
  public https hosts only, never this computer or its network) runs offline
  and asks once, in one line above it, saying the page's content could be
  sent there. Allow lets only those sites in, for that page, and is
  remembered; Not now keeps it offline until the page is
  opened again, when the one line asks again: there is no other place to allow it later
  (as built, proposed by the agents, not yet confirmed by Qi-Xuan).
  原文：「123 都要」：1 連網＝每個樣子自己列要連的網站，你允許一次，不會全開（2026-11-12）。放進 0.22：「一起放進 0.22」。
- **UX-LOOK-11** `shipped` A look can show the original pictures, videos and
  sounds the page names, laid out however the person asked: each one's name,
  whether it changed or is gone, and what the page says was picked or dropped.
  A picture can be shown; a video or sound is named, not played. A look that
  names sites (UX-LOOK-9) is told nothing about these files. While it shows
  such a picture, its error message is left out and it cannot tick a checklist
  item (it says to tick it in the text), so no picture gets out that way.
- **UX-LOOK-10** `shipped` Home can have an HTML view too: the AI draws it
  from your Spaces and pages (newest first, never their full text; it gets each
  page's title and its short summary, or the first paragraph when there is
  none, either one cut at 240 characters: as built in #1277, named here 2026-12-31,
  proposed by the agents, not yet confirmed by Qi-Xuan), and Private
  home opens on it. The night line stays above it. The view is part of the
  theme in use, kept in the theme's folder, so choosing another theme changes
  home with it. Home itself carries no control for it: Settings › Appearance,
  under the themes, shows this theme's home, takes the view off (with Undo),
  and without a view says how to ask an AI tool for one (Qi-Xuan:
  「Remove html view 實在是太醜了」, 「不要搞那麼複雜」, 「要改到設定」→「可以」,
  「我以為首頁只是主題的一部分」, 「現在就要」).
  A team's home and the example keep the usual home; a view that can't show
  falls back to the usual home with one line.
  原文：「要不把首頁也放進來」→「現在就做，趕 0.22」（2026-11-12）。

## A Space's page

- **UX-SPACE-1** `shipped` A Space's page opens with its Brief, in plain
  words: where the work stands in a sentence or two, when an AI tool last
  handed off, and what is in progress, newest first, one line each. Three
  show; the rest fold under "N more". A summary an AI tool wrote as
  lines or bullets keeps its lines, never run together (test
  `ux_space_1_a_summary_keeps_its_first_two_sentences`). The Brief sits in one white panel with a thin border:
  where it stands on the left, what is in progress on the right. A Space
  with no Brief is its pages alone. No other new buttons or panels. Exception:
  the one-time how-I-work ask (UX-SKILL-1).
  原文：「照你說的建議。我想要把 brief 結合好，不要多餘的介面」（2026-11-10 23:10Z）；草圖選擇卡「照做，連 Brief 清理一起」（2026-11-10 23:15Z）；「space 里面应该要放一些什么去区隔它的就是价值…page 是确实是被 filter 完了，但是在这里面还有什么需要特别强调的呢？」（2026-11-10 23:02Z）
- **UX-SPACE-2** `shipped` Each night, a Space whose Brief changed gets
  those lines written for people, in their language, with no pull request
  numbers, version numbers, hashes or paths; until then an item shows the
  first sentence the AI wrote. The night closes an item only when a note
  written in the Space after that item was added says, word for word, that it
  is done (tests `ux_space_2_a_note_older_than_the_item_never_closes_it`,
  `ux_space_2_a_renamed_space_does_not_make_an_old_note_new`), and
  records the close in the Brief's history. The Brief text the AI tool wrote is kept as
  it is.
  原文：同 UX-SPACE-1：選擇卡「照做，連 Brief 清理一起」，問：「照這張草圖做 Space 頁面，並讓每晚整理順便清理 Brief？」（2026-11-10 23:15Z）
- **UX-SPACE-3** `shipped` Under the Brief are the Space's pages, with no
  Pages/Sources tabs; a page's sources are read inside the page. A page whose
  newest change is the AI's, in the last day, is quietly marked; an edit by the person
  takes the mark away (as built, proposed by the agents, not yet confirmed by Qi-Xuan).
  原文：「不 sources 放里面我也不知道它能干嘛」（2026-11-10 23:02Z）；同 UX-SPACE-1 草圖。
  版面：「感覺版面啥的不夠好看 UI/UX」（2026-11-11 00:24Z）後，選擇卡「1 淡色底一塊」（2026-11-11 00:30Z）：Brief 一塊，筆記用卡片、上方有「筆記」標題；底色選擇卡「C 白底細框」（2026-11-11 01:02Z）。
  與首頁一致：選 A，「首頁和空間的排版要一致，譬如間距和周遭」（2026-11-11）。首頁對齊空間頁：兩頁用同一條 840px 欄、第一行同高（「我以為是對其 space?」，2026-11-11 02:04Z）；區塊小標題、間距與卡片樣式（細框、無陰影、無圖示）和首頁相同。
- **UX-SPACE-4** `shipped` A Space is found whatever capitals its name is typed
  in, when an AI tool searches, saves, lists pages or reads rules; an exact name
  still wins. When reading, a name no Space has comes back with the names of your
  Spaces, but only to an AI tool on the same computer: never on a connection
  limited to one Space, and never to an AI app on the web (as built in #1683
  and #2259; telling a web app the names would widen what it can learn and
  needs Qi-Xuan's yes).
  Proposed by the agents, not yet confirmed by Qi-Xuan. Tests
  `ux_space_4_other_capitals_resolve_the_space` and
  `ux_space_4_a_save_finds_the_space_whatever_its_capitals`.
- **UX-SPACE-5** `shipped` A Space with no page yet shows what was saved in it, newest
  first, in its own words and with the AI tool it was saved from, under "Saved here" in
  the place of the pages. Five show; "Show more" brings the rest there. Opening one opens
  that memory. Left out: what waits on hold, what was removed or a newer save replaced, imported chat
  turns, old recaps, a teammate's saves, and files of a linked folder, vault or library.
  If they can't be loaded it says so, with Retry, never "No pages yet". Only the person's own Space shows them, never one shared with
  other people. They go once the Space has a page; Memories in Settings, by project, still
  has each one. Search shows no saves. With nothing saved it says "No pages yet". No count.
  Approved by the maintainer from a picture of it: "Yes for all" (2026-12-29 07:20Z).
  Test `UX-SPACE-5 a Space with no page yet shows what was saved in it`.
- **UX-SPACE-7** `planned` When you ask an AI tool to change a Space, it does it there
  and then, and so does the terminal. You are not sent to the app.
  - It renames a Space. Its pages, memories, folders, repository and skills follow, and the description stays. An empty
    name, or one another Space has in any capitals, is refused and nothing changes.
  - It gives a Space a description, changes or clears it, also while making the Space.
  - It moves all of one Space into another: every page, drafts too, and every memory, all of them or
    none. The old Space stays, empty, with its name, description and settings, until you
    delete it. When both Spaces have pages with the same title, nothing moves and the
    answer names them.
  It does only what you asked for. The answer says in one line what changed, with how many pages and
  memories moved. After a new name or description it gives the old one, so you can ask for it back.
  After a move it gives the `wenlan undo CODE` line of `UX-CLI-19`, which you run, never an AI
  tool. That takes back just what the move brought and is still there, as it reads now, never what the
  other Space had before or got since. It works until the old Space is deleted or renamed, and
  then says why it can't. Deleting a Space stays your own yes.
  A Space that is shared with anyone, or waits to be, is left alone by an AI tool, also when it
  runs the terminal command: no new name or description, and nothing moves into or out of it. The answer says so and that you can do
  it in Wenlan or type it in your own terminal. An AI tool limited to one Space, or connected from the web, can do none of this.
  Tests to come: `ux_space_7_a_rename_keeps_the_description`,
  `ux_space_7_a_move_takes_pages_and_memories`,
  `ux_space_7_two_pages_with_one_title_stop_the_move`,
  `ux_space_7_undo_takes_back_only_what_the_move_brought` and
  `ux_space_7_an_ai_tool_leaves_a_shared_space_alone`.
  Asked for by the maintainer with an AI tool's answer that it could not turn the Space
  "twitter" into one for all social accounts: "That we can't rename a space, and more"
  (2027-01-01 21:27Z). The list, Undo and the limits are proposed by the agents, not yet
  confirmed by Qi-Xuan.

- **UX-SPACE-6** `shipped` A renamed Space takes along what names it: its pages and memories, the
  folders and repositories on this computer that are tied to it (`spaces.toml`, `wenlan init`), the
  sources that file into it, and the skills kept for it, in the AI tools too. So nothing has to be set up again. It is the same when the person renames it in Wenlan,
  renames its folder, or a teammate renames a Space they share.
  Tests: `ux_space_6_skills_kept_for_a_renamed_space_follow_it`,
  `ux_space_6_folders_tied_to_a_renamed_space_follow_it`,
  `ux_space_6_a_repository_tied_to_a_renamed_space_follows_it`,
  `ux_space_6_everything_that_names_a_renamed_space_follows_in_one_call`.

## Memories shared across your AI tools

Agreed brief: /mnt/project-files/tool-memory-sharing/2026-12-10-brief-v3.md
(after Fable and Astra reviews, 2026-12-10).

- **UX-MEM-1** `planned` What one AI tool learns, every AI tool can use,
  through Wenlan. Memories from the person's AI tools stay private to them;
  only what is saved in, or filed by the night into, a shared Space reaches
  others (see "While you chat"). Facts read from a tool's own notes are never
  filed into a shared Space, even when the repository is tied to one: they stay
  unsorted until the person shares them. Facts never go into a
  team's pages or rules, nor into a rule file Wenlan writes (that gets only a
  pointer, UX-MEM-8; OK'd preferences follow their own rules, UX-SKILL-5),
  and reach a team only when the person shares them.
  原文："I think the memories, they're also very important."（2026-12-09）；目標同意（2026-12-09）；選擇卡「Yes, build it」brief v3（2026-12-10 08:18Z）。
- **UX-MEM-2** `planned` A memory is one short fact with its source. It is one
  line, with a hidden id, in its topic's memory page (one file per topic, not
  one file per memory; until that move is built, memories stay in the
  database with the same identity). A written page cites memory lines and never copies
  them, so one fact can feed many pages without drifting.
  原文："memory are just one line in each tool's topic page (.md?)"（2026-12-10 07:31Z）；"so no longer atomic memory md right? and the memory page is essentially just topic page?"（2026-12-10 08:17Z）；2026-11-21 D8。
- **UX-MEM-3** `planned` Wenlan's memory is the one real copy. Each AI tool's
  own notes (Claude Code's and Codex's memory files) are that tool's scratch
  copy: Wenlan reads them and never writes into them.
  原文：brief v3「End state (Fable and Astra agree)」（2026-12-10）。
- **UX-MEM-4** `planned` Tools save what they learn into Wenlan as they work;
  that is the main way in. Reading a tool's own notes catches what it missed,
  and judges each fact in them on its own, not a whole file at once. A line
  that looks like a secret is dropped on the computer and never sent to a
  model. A report of
  work done is kept only when it holds a fact of the person's, and not when it
  holds other people's private details (Proposed by the agents, not yet
  confirmed by Qi-Xuan).
  原文：brief v3「Main way in (Astra)」（2026-12-10）。
- **UX-MEM-5** `planned` When two tools say the same thing, Wenlan keeps one
  memory with both as sources. A fact a tool got from Wenlan and saved back
  is not a new source.
  原文：brief v3 fixes「the second source is lost」、loop guard（2026-12-10）。
- **UX-MEM-6** `planned` A fact keeps the project it came from and is not
  given to another project's work. A work preference applies in all the
  person's own projects once they have OK'd it, exactly as for any other
  preference (2026-11-21); a preference read from a tool's notes waits for
  that OK like the rest. A fact whose project is unknown is kept out of
  project work rather than guessed.
  原文：brief v3「The project a fact belongs to is guessed」（2026-12-10）；選擇卡「用在你所有自己的專案」（2026-11-21 14:44Z）。
- **UX-MEM-7** `planned` A corrected fact stops being handed to AI tools: once
  a traceable source corrects it, only the correction is given. When a tool
  rewrites its note into something that contradicts Wenlan's memory, that
  memory is not handed out until a traceable source decides it; the person
  can decide it from any AI tool or the terminal by saying which is true,
  and wherever the memory is shown or looked up it says it is on hold and
  why. Until then it adds nothing to a page: the page keeps its text and
  waits. When the model names a contradiction but leaves out one of the two
  sentences, it is asked once more before the memory is saved as news.
  (Proposed by the agents, not yet confirmed by Qi-Xuan.)
  An AI tool whose question was closed or not shown is told that the memory
  still waits. A tool merely dropping
  its note changes nothing (2026-11-21 D10: a copy dropping a line is not a
  decision that it no longer holds).
  原文：brief v3「A corrected or deleted fact can live on and keep spreading」；Astra "Prove stale facts stop spreading before proving more facts spread."（2026-12-10）。
- **UX-MEM-8** `shipped` Wenlan delivers the facts that matter for the current
  work: Claude Code and Codex get them with each request, without being
  asked. Other tools get a pointer in the rule file Wenlan already delivers
  and look the facts up through their Wenlan connection; the pointer holds no
  facts. At most two come with a request, each about what it names, and a long
  memory comes from the part that fits; the measured bar is in
  `crates/wenlan-core/src/chat_check.rs`.
  原文：brief v3 steps 4（2026-12-10）。
- **UX-MEM-9** `planned` Following is on by default: once background AI is
  on and ready and an AI tool keeps notes on this computer, Wenlan reads them
  by itself. There is no Start step anywhere. Old notes come in in batches,
  with Undo per tool or per memory. The person is told once, after the first
  batch brings something in, on whichever surface they meet first (an AI
  tool's first reply, the terminal, or Home on the web); the others then stay
  quiet. The notice says how many memories came in and from which tools
  (Home names the tools without a count, UX-HOME-2), that passwords stay out
  and nothing is shared with a team, and how to take them back or turn this
  off. When nothing came in, nothing is said. Turning it off is the person's
  and is remembered: it never restarts by itself, an AI tool cannot turn it
  on again, and the person can. With no background AI a conversation reads
  them instead (UX-MEM-14). Notes are judged by the same AI
  that already does background reading.
  原文：brief v3 steps 2-4 與 Privacy（2026-12-10）；選擇卡「Yes, on by default」（2026-12-11 19:02Z，問「Make following on by default for everyone with background AI on?」：「No Start step anywhere. You're told once what came in, with Take back and Turn off. Anyone who turned it off stays off.」）

- **UX-MEM-10** `shipped` Memories shows each AI tool's notes as sources and
  Wenlan's one deduplicated copy. Its top is one line: how many
  memories came from each tool, how many were kept once and how many are on hold,
  with Manage for everything else. Manage shows the same number for each tool.
  Filters cover all memories; each memory
  shows where it comes from, also one an AI tool saved itself. What was left out is shown in counts, never text or names.
  It is its own page in Settings, right after Sources; the row for
  today's memories in the menu bar panel (UX-ACT-7) and `wenlan open memories` open it too.
  原文：選擇卡「Yes, build it as sketched」（2026-12-15 22:51Z，問「Build the Memories view as in the sketch?」）。「memories can be one tab/page of the setting there」（2026-12-16 04:44Z）。選擇卡「Yes, one summary line」（2026-12-16 05:09Z，問「Shrink the three boxes on top of Memories to one summary line?」）。

- **UX-MEM-11** `shipped` Memories can also be read by project: one tile per
  project, most memories first, with its count, the tools it came from and the
  first line of its two newest memories. A memory belongs to the project its AI
  tool's note was made in: a copy of a repository counts as that repository, a
  folder a Space covers as that Space, and Codex chats are one group. One no tool
  noted belongs to its Space's project; with neither it is under "No project".
  Noted in two projects, it is in both and counted once in the page's total. A
  project is remembered after its folder is deleted. A new note goes in the
  Space named like its project, also when its folder is gone, but never in a
  Space shared with other people and never by a guessed name. Deleted work folders are grouped
  under their repository when Codex still remembers it. Names that differ only
  in capitals ("Savoir", "savoir") are one project, spelled as its topics were
  sorted under, else as its Space is, else as most of its memories were noted.
  When the look at the work folders runs out of time, the tiles and the terminal
  say some names may be wrong or out of date. When the system holds one folder
  back and a name is only a guess for it, they name the folder and say to look
  for the system's own question about it; one project's list in the terminal says it may be incomplete, and
  such a memory is shown but not sorted into topics until the folder answers. A
  hand sort that would cost such a memory its topic is refused with the same
  reason. The tool filters and the
  filter box work inside a project. It is there with AI memory import off too.
  Only the person sees this, also in `wenlan memories --by-project`.
  原文：選擇卡「Projects now, real topics next」（2026-12-16 08:35Z）；選擇卡「Yes, read it, read-only」（Let Wenlan read Codex's state file to group deleted work folders? 2026-12-20 08:53Z）。

- **UX-MEM-12** `shipped` A project with at least 20 memories is sorted into
  topics by itself: the person's AI names a short list, and each memory gets one
  topic in that project or is "Not filed yet". Wenlan sorts them in
  the background one after another, the largest first; a failure ends that round, and
  the project is tried again in a later hour, after the others. Until then the opened project says its topics are on their way, or how far
  the sort is. With Steeping On demand nothing starts by itself: the page says so and
  offers "Sort into topics". `wenlan memories --project <name> --sort-topics` starts
  one now, and only the person can. Opening a sorted project shows one tile per topic, most memories first and
  "Not filed yet" last, each with its count and the first line of its two newest
  memories; a tile opens that topic's list, with one way back to the project. The
  tool filters work in both, and typing searches what is open: the whole project,
  or the one topic (as built, proposed by the agents, not yet confirmed by Qi-Xuan). Back at the top of the window
  goes up the same way, one step at a time. Later memories
  join the topics already there. "Sort again" asks first, then rebuilds them. When
  no AI is ready or it fails, the page says what to do and nothing changes. The memories
  are never rewritten, and one on hold or with personal details is never shown to
  the AI. Only the person sees topics, also in
  `wenlan memories --project <name> --topics`.
  原文：選擇卡「Yes, measure first, then build」（2026-12-16 08:24Z）。選擇卡「Projects now, real topics next」（2026-12-16 08:35Z）。「Why I need to press sort?」（2026-12-16 23:51Z）。選擇卡「Yes, sort by itself」（2026-12-16 23:52Z，問「Sort projects into topics automatically, with no button to press?」）。
- **UX-MEM-13** `shipped` A page Wenlan writes says what its sources say and no
  more. Before writing a new page, the writer reads its sources and keeps to one
  subject; an item about something else is left out and keeps waiting. Copies
  of one line count once. Items with too little to say are set aside instead of
  becoming a page, and are tried again next to the next new item. A text that is much
  longer than its few sources without citing them throughout, names no source for most
  sentences, shows internal ids, stops mid-sentence, or has a title that says
  nothing ("Overview", an id, a path) is not saved: the refusal says what to
  fix. This does not promise a page is right; it only refuses what can be
  counted. A source too long to hand over whole is handed to the AI tool up
  to its share, with a line saying it goes on and to read the rest before
  writing. Wenlan's own writer still reads only the first 3,000 characters
  of each source.
  原文："title Overview really is a nonsense... And there probably more weird like this"（2026-12-24 19:00Z）；選擇卡「Yes, in this order」（2026-12-24 19:43Z，問「Build these five trust improvements in this order?」）。
- **UX-MEM-14** `shipped` What Claude Code and Codex remember reaches the other
  tools with no background AI too: the next Claude Code or Codex conversation
  reads the new notes as the last step of the person's first request, as in
  UX-HAND-9, and says in one line how many. The conversation is asked when it starts by the Wenlan plugin or hooks,
  or with the Brief when the tool is connected without them. It answers the
  same questions a background AI would, under the same rules: it is on by
  itself, off stays off, a tool the person stopped is not read, a note that
  looks like a secret is never shown, nothing goes into a shared Space, and the
  tools' files are never written. A conversation held to one Space reads none.
  One that stops halfway leaves the rest for the next. Test
  `ux_mem_14_a_conversation_reads_the_notes_with_no_background_ai`.
  原文："Even when the automatic sleep off, we still should be able to access both the access to other memory system in another AI agent, right? Why do we need to make it automatic to access the feature?"（2026-12-24 18:02Z）
- **UX-MEM-15** `shipped` A memory a newer one replaced never waits for the
  person's yes: the lists of what waits, in the app, the terminal and AI tools,
  leave it out. The normal list still shows a replaced decision.
  Proposed by the agents, not yet confirmed by Qi-Xuan. Test
  `ux_mem_15_a_note_a_newer_one_replaced_does_not_wait_for_a_yes`.
- **UX-MEM-16** `shipped` A decision, fact, lesson or gotcha loses only a little
  of its place in search as it gets older: one 100 days old that answers the
  question usually comes before a new one that only touches on it. Age still
  counts, so an old one can fall behind a newer one that fits almost as well. Proposed
  by the agents, not yet confirmed by Qi-Xuan. Test
  `ux_mem_16_an_old_decision_that_answers_comes_before_a_new_one_that_does_not`.
- **UX-MEM-17** `shipped` A memory saved without a name goes by its first line
  everywhere, also after that line is edited; a name Wenlan's model made from the
  old text goes too, and a name someone gave it stays. A name the model made on
  another computer, or for a recap, stays too, since nothing here says a model
  made it. Only a memory on hold is always renamed when the person corrects it,
  since its old name may state what was wrong. In
  search, a memory in no Space shows no Space, never an internal id. Proposed
  by the agents, not yet confirmed by Qi-Xuan. Tests
  `ux_mem_17_an_edited_memory_goes_by_its_new_first_line`,
  `ux_mem_17_a_change_edited_while_accepting_goes_by_the_edited_line`,
  `ux_mem_17_only_a_name_taken_from_the_text_follows_an_edit`,
  `the_persons_own_correction_settles_a_hold_and_a_tools_does_not` and
  `ux_mem_17_a_memory_in_no_space_is_found_without_an_internal_id`.

## Sharing pages with a team

- **UX-SHARE-1** `shipped` On the computer running a team's server, Share on a
  page offers 「和團隊共用」 ("With the team"). On the web it offers only the
  team path; a folder share stays desktop-only. The dialog names the page and
  team in the person's language and never shows an internal id or path.
- **UX-SHARE-2** `shipped` Before a page goes to a team, the person sees the
  server's preview text, can choose the whole team or one team Space, and sees
  every cited personal memory unchecked. Unticked memories are sent as private
  sources. The page is not published while the preview is loading or stale.
- **UX-SHARE-3** `shipped` Sharing a Space first creates a team Space with the
  same name, then lets the person tick pages and sends each selected page
  through the same review window. Next opens one page, Skip leaves it alone,
  and each Publish is a separate person action; the flow ends with a short done
  line.
- **UX-SHARE-4** `shipped` Creating a Space from the team side creates it in
  the team library with the person-only CreateSpace action; it does not first
  create or host a private Space.
- **UX-SHARE-5** `shipped` Each page in a Space share has its own review state:
  cited memories start unchecked, the destination picker lists the current
  team-library Spaces, and a retry of the same CreateSpace action resumes the
  existing group instead of creating a collision. A completed walk reports
  published and skipped page counts.
- **UX-SHARE-6** `shipped` Team-sharing failures are short, localized messages
  about reachability, permission or a changed page. They never show daemon
  routes, filesystem paths or internal IDs. The same holds for starting a team,
  joining one, and syncing the library. A reason Wenlan has only in English
  shows only in English; another language gets its own short line.
- **UX-SHARE-7** `shipped` Sending a page again to the same team destination
  updates the copy the team already has; it never adds a second copy. The
  review says so, and members see the new send time. When the text is the
  same as what the team has, the review says there is nothing new to send and
  Publish stays off.
- **UX-SHARE-8** `shipped` On the computer running the team, a page that was
  sent to the team says so quietly in its Info: "Sent to Acme · 5m ago" (or
  "Acme › Space"), with the time the team's copy was sent. A page never sent
  shows nothing. The review lists every cited memory without a hidden scroll.
- **UX-SHARE-9** `shipped` When the computer running the team does not take
  memories, the review offers no memory boxes. One line says how many memories
  the page cites and that teammates see them as "private source"; Publish still
  works. The memories the review counts are the ones the page's Info lists
  (less any since removed); ids the page once cited but no longer links are
  not counted.

## AI tools follow how you work

- **UX-SKILL-1** `shipped` When library-derived skills are on, the ask comes
  once for the whole library: the first non-private Space with grounded
  candidates shows it at the top of its page above the Brief. The flat,
  thin-bordered panel names each rule, decision or pitfall and links its source
  page. A box above the buttons, ticked by default, says the answer is for
  other Spaces too. Ticked, Yes makes this Space's page and every other
  non-private Space, including later ones, gets its page on the night it first
  has lines, with no further ask; No stops asking everywhere and stops looking
  for candidates; the ask leaves every Space's page at once. Cleared, the
  answer is for this Space only and other Spaces still ask. On the Rules page
  every Space still asking is one decision on the Rules page (UX-SKILL-25):
  its title counts the Spaces, explains that each set applies only in its own
  Space, and offers Accept all or Go through them. Rules marked Every Space
  apply across Spaces; the row says so and marks them in the review. The latter shows one tile
  per Space with its name, its rule and source-page counts and its rules in plain text.
  Accept or Skip answers only that Space. Accept all accepts each listed Space, reporting progress and any
  partial failure.
  One Settings switch changes the answer later. Suggested edits to the person's own skills are still
  asked one by one. The ask, a No and the switch are about what Wenlan takes
  from pages; a rule the person wrote themselves needs none of them
  (UX-SKILL-10). A line nobody sees before every AI tool reads it (a later
  Space covered by that one yes, or a line new on a night in a Space that
  already said yes) goes only when it passes the evidence bar of UX-SKILL-51:
  every quoted sentence must be the person's own words, as defined in
  UX-SKILL-51. A line whose authorship cannot be verified is left out;
  being on the ask no longer exempts a line, and
  an old line is judged once by the cleanup of UX-SKILL-52. An Accept on the Rules
  page answers for its own Space; the library's one yes is recorded by Accept all, by
  `wenlan rules review spaces accept-all`, or, on the Rules page, once every Space shown is
  answered with at least one Accept (UX-SKILL-55).
  Moving rules keeps the lines already eligible, apart from lines that may
  contain a credential. After the move, a new rule proposed by an AI tool
  needs the person's confirmation of that exact change.
  Tests `after_the_library_yes_a_line_an_ai_wrote_does_not_reach_every_tool_unseen`
  and `a_rule_from_a_following_page_changes_the_night_after_that_page_catches_up`.
  原文（後一段）：「上述提到的問題都要修好」（2026-11-21，設計 v5 F4「推斷的點升規則前對到你的原句」）。
  原文：「可以」（2026-11-15 17:33Z，回覆[草圖](https://claude.ai/artifact/EqEaFuewDn2qBRyBrG7eHn)與「put the first ask at the top of the Space page, asked only once?」）；「而且儘量不用一直問用戶，或著第一次問，後面就不問了」（2026-11-15 20:21Z）；「第一次在空間那的改動，要有選項以後都自動，勾掉就是不要」（2026-11-15 21:24Z）。
- **UX-SKILL-2** `shipped` The accepted "How I work" page is an ordinary
  Wenlan page with Update now, Undo last night and Stop. They sit in a "…"
  menu at the right end of the title row, with Stop's explanation under
  Stop; the page body has no row of buttons, and a stopped page says so in a
  short line on the page as well. The page's own heading is "How I work",
  with no Space after it; every tab and list that names it (Recent, Pinned,
  the Rules list, search, the tray) adds its Space ("How I work · Wenlan"),
  so two Spaces' pages are never confused. Under the title one quiet line
  says only what is true, from the page's history: "You edited" when the
  person edited the page themselves (not a teammate, and not Stop, Start or
  Undo), "AI updated it from N sources" (N the distinct pages its maintained
  lines come from) and when Wenlan's rules write that still stands was made;
  with none of these the line is absent, and without the history it names no
  time. Owner's 2026-11-18 approval of sketch rules-page-v2 (選擇卡「照草圖做」);
  the Space kept in lists follows the 2026-11-18 review. It shows its grounded
  lines without internal ids or paths; a person's edited line says "You changed
  this". Above them, real examples from this week say whether an AI tool
  reported changing its approach or Wenlan recorded the read, with no counts.
  Stop makes the page unreadable to AI tools at once but leaves it in Wenlan so
  it can be started again.
  Which pages AI tools read is decided by the current page, including for
  older versions (planned: and by that version too, UX-ANYWHERE-12). A page marked "not for AI tools" stays out of lists, searches
  and their counts. A direct read or edit by anyone other than the person,
  including a forwarded team call, answers "The person stopped AI tools from
  reading this page." The person can still read and edit it in the app, their
  connected browser and their own terminal. A rule the person asks an AI tool
  to save still goes on such a page, stays silent there, and is taken out
  again as on any page (UX-SKILL-14). Checks `ux_skill_2_page_reads` and
  `ux_skill_14_a_locked_page_takes_a_card_and_the_mark_silences_it`.
  After the move, the person's accept, edit or Stop changes the shared
  rules used in every Space and can be undone in rule history.
  原文：「可以」（2026-11-15 17:33Z，回覆[草圖](https://claude.ai/artifact/EqEaFuewDn2qBRyBrG7eHn)）。
- **UX-SKILL-3** `shipped` Under those lines, a suggestion for a skill the
  person owns shows the old line struck through, the proposed grounded line,
  and the newer source page and date. Nothing changes until the person presses
  Change; Don't change dismisses it, and an applied change can be undone. It
  stays on the page with Undo for 14 days, also after they left the page, as
  long as the skill has not changed since and the rule behind it is still approved.
  原文：「可以」（2026-11-15 17:33Z，回覆[草圖](https://claude.ai/artifact/EqEaFuewDn2qBRyBrG7eHn)）。
- **UX-SKILL-4** `shipped` Home shows at most one quiet line, with no numbers,
  when an AI tool reported changing its approach to follow an earlier decision
  this week, or when the first How-I-work page was just made. Its link opens
  that page; with neither event the line is absent.
  原文：「可以」（2026-11-15 17:33Z，回覆[草圖](https://claude.ai/artifact/EqEaFuewDn2qBRyBrG7eHn)）。
- **UX-SKILL-5** `shipped` A line that holds for any project, not only its
  own Space's, is marked "Used in every Space" on its Space's ask and page. AI
  tools read it in every Space, and with no Space at all, where they read only
  these lines; where it and a Space's own line disagree, the Space's line wins.
  It stays on, and is checked against, its own Space's page, and
  a report that it changed the plan is recorded there. The preferences you
  said once and OK'd, kept in no Space (UX-CHAT-5), are given the same way: as
  lines used in every Space, to your own AI tools, in every Space and in the
  tool files of UX-SKILL-8, newest first and at most 30, in their own section
  "What you told your tools" with a cap apart from the page rules. They have no page, so nothing is counted as borrowed from one;
  the Rules list in the app does not mix them in, and a Space's own rules, a
  repository copy of them and a team member's read never include them.
  The move brings the page rules used in every Space into shared rules,
  and the confirmed preferences with them, under "What you told your
  tools" in the same order. A preference that says the same as a page rule
  is kept once, and each one records the memory it came from. Wenlan makes
  the move itself (UX-SKILL-52) and the move never changes or deletes a
  memory. A preference counts only when the person confirmed it and it carries their own words; confirming one an AI wrote proposes a rule they accept instead. Rules for one Space stay on their pages. After the move, shared
  rules are the one place tools follow: each line reaches each tool once,
  and Wenlan no longer adds the preference section on top. A memory can
  still hold the same preference without changing what tools get; the
  person's confirm of a new preference adds it to shared rules at once,
  and forgetting the memory leaves the rule where it is.
  原文：選擇卡「加全局一份」（2026-11-15 21:24Z，問：「要不要加一份全局的「我的做事方式」？」）；「還有我們有全局跟空間範圍的 skill」（2026-11-15 21:24Z）。
- **UX-SKILL-6** `shipped` The rules AI tools may read are also kept as files
  in Wenlan's own folder, in the `AGENTS.md` shape other tools already read:
  one layer for the lines used in every Space and one per Space, each a short
  main file plus appendix files it names for when the work needs them. Every
  line names the page it comes from. The files say what the AI tools would be
  told right then, so Stop, the setting turned off, a deleted line and Undo
  take them away the same way; with the setting off, the rules the person
  wrote themselves stay (UX-SKILL-10). Wenlan never changes or removes a file
  there that it did not write.
  With tool sync on (`wenlan setup` turns it on, UX-CLI-8), an adopted personal setup
  has one local master for shared and tool-specific rules and each skill's
  target list. Wenlan keeps the rule pages and their provenance available.
  Wenlan moves these rules once, by itself, by the evidence bar of
  UX-SKILL-51, and tells the person after, with Undo (UX-SKILL-52). After the move, tool files get
  these lines, preferences included, from shared rules alone. "Undo last night" then takes
  the night's lines out of the shared rules too, so no AI tool keeps following one
  (`ux_skill_6_undo_of_a_night_takes_its_line_out_of_the_shared_rules`).
  原文：「現在只想要把這層整合好再 .wenlan」（2026-11-15 22:20Z）；「AGENTS 檔案可以分層 不論是個人還是空間/專案/repo」（2026-11-15 22:39Z）。
- **UX-SKILL-7** `shipped` For a Space connected to a repository, the wiki
  pull request also puts that Space's own rules (rules only, not decisions or
  pitfalls) in Wenlan's part of the
  repository's `AGENTS.md`, without the names of the pages they come from.
  One line under the rules, only when there are rules, says: "For a rule's
  source or reason, use `read_space_rules` if Wenlan is connected to this
  project's Space." The pull request's description says what it changes and
  that the rules come from notes approved in Wenlan, asks the reviewer to
  check their wording, and does not name the Space. Lines used in every
  Space are the person's habits and never go into a repository. Nothing
  reaches the repository until the person merges. With tool sync off, at most 30 rules go in; with it on, all approved
  rules go in (as built in #1287; the number has no evidence behind it, so it is looked at
  again on 2027-01-13; named here 2026-12-31, proposed by the agents, not yet
  confirmed by Qi-Xuan). `planned`, also proposed by the agents and not yet confirmed: with tool sync off, the pull request says how many were left out.
  The rules sit under the heading "Project rules", and the team section,
  when there is one, under "Team rules". The files in the repository name
  no Space, team or person; those names stay in Wenlan. This holds for the
  pages there too. A page taken out of the Space leaves with the next wiki
  pull request, the last one included, and a page written from a note that
  was deleted for good does not go in. When Wenlan knows
  the day a section's version was approved, one line under its heading
  says the layer and that day ("Project rules · approved 2026-11-27");
  otherwise there is no such line. Headings of earlier blocks are still
  read back. Wenlan's part goes in `AGENTS.md`. A repository
  with no `CLAUDE.md` gets one that holds only the line `@AGENTS.md`, so
  Claude Code reads the same part; a `CLAUDE.md` that already has that line
  gets no copy, and one that held nothing but Wenlan's part becomes that
  line. Only a `CLAUDE.md` with the person's own text and no such line keeps
  a copy beside that text. Wenlan never writes a `CLAUDE.md` that holds only
  its part. A linked `AGENTS.md` is left alone, with `CLAUDE.md`: writing
  through the link could lose the rules or change a file outside the
  repository; a linked `CLAUDE.md` is left alone too.
  原文：「空間如果是 repo，那就直接對應上了」（2026-11-15 22:26Z）；「原本說就會寫 wiki folders 這點也要看要不要一起修改？」（2026-11-15 22:51Z）。「照 Astra 做」（2026-11-20 選擇卡：每條不附來源，整段加一行提示用 read_space_rules 查；PR 說明不寫空間名）；英文字句待 Qi-Xuan 確認。
  With tool sync on (`wenlan setup` turns it on, UX-CLI-8), the Space also
  renders project instructions for the supported tools through the wiki
  pull request. The pull request shows the proposed adoption of hand-written
  instructions. Wenlan keeps the repository's hand-written content and
  reports edits as Space proposals. An accepted proposal changes the Space
  rules for the next pull request. A symlink or suspected credential
  blocks delivery.
- **UX-SKILL-8** `shipped` The rules used in every Space (rules only, not
  decisions or pitfalls) are also kept in
  each connected AI tool's own always-read file, in one part marked as
  Wenlan's: Claude Code's `CLAUDE.md`, Codex's `AGENTS.md`, Gemini CLI's
  `~/.gemini/GEMINI.md`, Antigravity's `~/.gemini/config/GEMINI.md`, the `copilot-instructions.md` Copilot
  CLI and Copilot in VS Code both read, Windsurf's `global_rules.md`,
  OpenCode's and Zed's `AGENTS.md`. Kiro reads every file of a folder, so
  there the rules are a file of Wenlan's own, `wenlan-rules.md`, and no file
  of the person's is touched. Wenlan changes only
  its part and never the person's own text around it: the file keeps its
  line endings, its last line as it was, and its permissions. Wenlan's part
  is what sits between its two marker lines, one start then one end, each
  alone on a line and not inside a code example. A file Wenlan cannot safely
  change is left exactly as it is and shown as blocked, with the reason: a
  marker without its pair or more than one pair, a link that leads nowhere,
  a file that is read-only, not text or unreadable, or a file of the
  person's own where Wenlan's would go. A file the person saved while Wenlan
  was working is left for the next pass. Wenlan never makes a
  tool's folder: a tool that is not on the computer gets nothing. Only the
  installed app does this: a test or trial run on other data never writes these files. The person is not asked
  again: the one answer of UX-SKILL-1 covers it, and a rule the person wrote
  themselves for every Space (UX-SKILL-10) needs no answer. When the lines
  change the part follows; with the tool disconnected or no such lines left,
  the part is taken out, and with the setting off only the rules the person
  wrote themselves stay in it. A file is removed only when Wenlan made it
  and nothing but Wenlan's part is in it; a file the person had first stays,
  even empty. A file two tools share, or two names that
  reach one file, gets one part, kept while either tool is connected, under
  the smallest limit any connected tool reading it has. A file
  that another one already brings in gets no second copy; only Claude Code's
  and Gemini's files can bring one in, and a line shown inside a code example
  brings nothing in. When OpenCode has no `AGENTS.md` of
  its own Wenlan makes none, because OpenCode then reads Claude Code's file,
  and the part there covers it. When the person's text and the part together
  would pass the 6,000 characters Windsurf reads, the part is left out. Every
  other tool (Cursor, Claude Desktop, ChatGPT and the rest) has no such file
  Wenlan can write and gets the rules only when it asks Wenlan. Wenlan can
  say, tool by tool, which of these holds and when Wenlan last wrote its
  part (from Wenlan's own note, not the file's date); a tool is shown as
  covered by another file only while that file holds the part. It
  says what is in the file, not that the AI followed it.
  The old marked team sections no longer go in these global tool files. On
  the first person-run sync after that change, including a background sync,
  Wenlan removes old team sections once, keeps every other line, records the
  move in rule history, and says so once. A
  section whose markers were changed stays in place with a reason. A team's
  Everywhere rules come back to these files only as the unmarked team part
  of UX-RULE-SHARE-3, on a teammate's computer.
  A rule is written into these files, and into the files of UX-SKILL-6, as
  words to read and nothing else: a word starting with `@` is written with
  `&#64;`, the marks of an HTML comment with `&lt;!--` and `--&gt;`, and
  characters that do not show are left out, so no rule, the person's own
  included, makes a tool load another file or hides text from the person.
  With the opt-in writer (UX-SKILL-6), Wenlan owns the whole file after
  per-file adoption (UX-SKILL-15). Pinned rulesync renders into private
  staging with only the environment it needs. Networking is disabled on macOS
  and on Linux where the daemon can create a network namespace. Wenlan records
  the delivered bytes and checks each destination against the plan before an
  atomic write.
  A symlink needs explicit adoption. The opt-in writer places rules and skills
  by default.
  Tests `rulesync_home_files_never_receive_team_rules`,
  `rulesync_home_team_blocks_are_removed_once_and_recorded`, and
  `rulesync_home_cleanup_leaves_a_hand_broken_block_and_says_so`.
  原文：「為啥要外掛？直接把我們的規則同步過去工具，工具就會讀啊？」（2026-11-15 23:28Z）；「要有信心，馬上就要做了」（2026-11-17 05:01Z）。寫入工具檔案的補充（2026-11-17，審查發現）：規則只當文字寫入，`@` 與 HTML 註解改寫、看不見的字元拿掉；英文字句待 Qi-Xuan 確認。
- **UX-SKILL-9** `shipped` In a Space shared with teammates, each person's
  "How I work" page stays on their own computer and is not sent to the
  others. With the opt-in writer, the hosted `everyone` Space has an approved
  Rules page for the team. A repository-bound Space has its own Rules page.
  Each member receives the team layer and only the project layers they can
  read. `wenlan repo rules-checkout` renders the matching repo layers and
  personal rules into a private directory on the member's machine. It also
  renders approved project skills from those Spaces. Shared skills have a
  plain name and description and Markdown or text files. A refused sync
  removes the revoked project's rules and skills from that directory.
  The team layer (the team-wide Rules) goes into the member's own tool rule
  files as UX-RULE-SHARE-3 says, not into checkouts. A project layer goes
  only to local copies of the repository bound to that team Space. A
  matching checkout gets the personal rules, then that repository's project
  sections. Claude Code reads them from
  `CLAUDE.local.md`. Codex reads them from `.codex/config.toml` only when the
  person already trusts that checkout in Codex. Wenlan never trusts it for
  them; otherwise it says Codex will not get the rules there. Wenlan leaves a
  Codex config it did not write alone and explains why. These local files go
  in the repository's Git exclude list, not `.gitignore`. Other tools do not
  yet get a project's rules in each repository.
  A personal Space's project rules also use `CLAUDE.local.md` (UX-SKILL-38).
  In a checkout, the personal rules come first, then the project sections.
  Each project section says "My own rules win when they disagree with
  these. When two of my team's rules disagree, follow the later one.": a
  member's own rule wins over the team's project rules, as over the
  team-wide rules (UX-RULE-SHARE-3); among the team's rules the later one
  still wins. The rules the team locked are the exception
  (UX-RULE-SHARE-9): they are taken out of their project section and
  written after every project section, in a block headed "Project rules
  for" the team's name and "(locked)", that says "<team> locked these for
  safety or permissions. They win over my own rules and over every other
  rule here." A hand edit to that block is never offered to the team: the
  next sync puts the approved text back and says how to offer a change.
  An offline member keeps the
  last synced layer and sees its date. A refused sync removes its access and
  layer. Read holders and AI tools can submit proposals. Tool-file edits can be sent as proposals after the person confirms.
  The team's owner, or an admin with Write on that Space, can decide each
  proposal once; Write alone no longer decides (UX-RULE-SHARE-7). Shared
  rule text that looks like a credential is refused. A wiki pull request
  carries the bound project's rules and its opted-in team section. Anyone
  with repository read access can read that copy (UX-SKILL-7).
  A team or project edit found in a tool file stays only in that file until
  the person confirms once with `wenlan rules shared-edits` in their own
  terminal. An AI tool cannot confirm. A confirmed edit goes to the Space's
  Write holders as a proposal whose author is recorded as unknown, because
  Wenlan cannot tell who edited the file. Declining puts the approved lines
  back at the next sync the person starts, like a rejection.
  This confirmation stops AI tools that only claim to be the person. Like every
  person-only action, a program running under the same account that deliberately
  reads Wenlan's key file can still act as the person; see the person key's limits.
  A confirmed preference that names a repository in its Space waits for the
  person's `shared-edits` confirmation before it is proposed to that
  repository's project rules. A preference that does not name the repository
  stays in the person's own rules. A local repository path is changed to the
  repository name in the proposed rule. A preference with no Space still goes
  into the person's own rules; a Space without bound project rules also uses
  personal rules. Claude Code reads `CLAUDE.local.md` after the personal file, so its
  project rules come after personal rules across those files; the personal
  rules still win.
  A team-library Space (one the team host makes with `wenlan team
  create-space` or from the app's share window) is different for now.
  Making it also makes its empty Rules page, and the team-wide page if there
  is none; making it again changes neither
  (`team_library_create_space_twice_keeps_the_rules_bytes`). If the Rules page
  cannot be made, the Space is still made and the reply says the page will be
  made with the first proposed change
  (`team_library_space_is_created_when_its_rules_cannot_be`). The name
  `everyone` belongs to the team-wide Rules and cannot name a Space
  (`team_library_everyone_is_never_a_space`). The owner proposes and decides
  changes to these pages, in their own terminal or on the web Rules page
  (UX-RULE-SHARE-4); a teammate offers a change (UX-RULE-SHARE-5).
  `wenlan team rules proposals` lists each change with its Space, its text,
  who proposed it ("unknown" when no member is recorded) and when, and
  `wenlan team rules propose --space NAME FILE` proposes the whole new text
  (`team_rules_list_and_propose_use_the_host_routes`).
  `wenlan team rules proposals decide ID --accept` or `--not-now` shows the
  change and acts only after they answer y at its "Type y to go on" prompt
  in a terminal (`team_rules_decide_needs_a_terminal`). A proposal for a name
  that is not a team Space is refused with that name, unless the name looks
  like a password or key
  (`team_library_unknown_space_is_named_in_the_refusal`). An AI tool is refused before the
  daemon is asked (`team_rules_refuse_an_ai_tool_before_the_daemon`), and the
  daemon refuses it too (`team_rules_routes_refuse_an_ai_tool`). These
  commands also refuse to run under `WENLAN_SPACE`
  (`team_rules_refuse_a_wenlan_space_pin`).
  A team-library Space has no repository binding of its own: its repository
  is the one bound to the local Space of the same name. Accepted Rules reach
  only the host's own checkouts of that repository
  (`team_library_space_rules_reach_a_bound_checkout`); a checkout of
  another repository gets neither
  (`team_library_rules_skip_a_checkout_of_another_repository`). Accepting for
  a Space no repository is bound to says the Rules are not in any
  repository's tool files yet
  (`team_library_unbound_space_accept_says_it_is_not_delivered`). The
  team-wide Rules do not go into a checkout: they go to each teammate's own
  tool files, and a checkout gets only its project's rules. So accepting them
  while every bound Space still has its empty page changes no repository file
  and says nothing about a repository
  (`team_library_team_wide_accept_beside_an_empty_space_is_not_delivered`) (brought in line with the code 2026-12-31, proposed by the agents, not yet confirmed by Qi-Xuan: #1567 moved team-wide Rules out of repositories).
  An accept tries to update the tool files right away. The reply says when
  they were not updated and why
  (`team_library_accept_says_when_the_tool_files_were_not_updated`), also
  from the daemon's own route
  (`team_library_decide_route_reports_the_delivery`); when some tool files
  need the person's attention, it points to `wenlan rules status`; and when
  this computer has no checkout of that repository, it says so
  (`team_library_accept_says_when_no_checkout_here_gets_the_rules`).
  A Space name that looks like a password or key is refused
  (`team_library_space_name_that_looks_like_a_key_is_refused`), and a Space
  that already has such a name, in the team library or hosted, is skipped,
  so the other Spaces' Rules keep working
  (`team_library_space_with_a_key_like_name_is_skipped`,
  `team_library_hosted_space_with_a_key_like_name_is_skipped`).
  A rejection is recorded and the tool file keeps its text
  (`team_library_reject_keeps_the_tool_file`). A Rules page that is still
  empty adds no section (`team_library_empty_seed_adds_no_section`). A Space
  this team already hosted keeps its own Rules page, even when a
  team-library Space has the same id
  (`team_library_hosted_space_never_falls_back_to_the_library`). When the
  team library cannot be read, its Spaces' Rules are skipped and the hosted
  Spaces' Rules still reach their checkouts; only the host's review refuses
  (`team_library_unreadable_library_keeps_hosted_rules_rendering`). Members
  receive and offer changes to a team-library Space's Rules as
  UX-RULE-SHARE-3 and UX-RULE-SHARE-5 say; the older per-Space proposal
  routes do not serve them (`team_library_rules_are_not_on_the_listener`).
  原文：「決定（2026-11-26，Qi-Xuan 核可的計畫）：團隊規則只放進團隊的倉庫，不再放進全域工具檔。」
  原文：「我們這改動包含團隊了嗎？」「可以下個 PR 繼續開搞」（2026-11-15 23:30Z）。
  原文：「除了介面都做完」（2026-11-20 08:15Z）；「不只是 by 項目，還有 by team 層級的設計」（2026-11-20 08:01Z）。英文字句待 Qi-Xuan 確認。
  決定（2026-11-26，Qi-Xuan 核可的計畫）：順序 團隊→個人→專案；工具檔裡的團隊或專案修改要本人確認一次才送出。英文字句待 Qi-Xuan 確認。
  決定（2026-12-09，Qi-Xuan）：在成員的電腦上，成員自己的規則勝過團隊的規則（專案規則也一樣），團隊鎖定的規則除外；鎖定之後再做。英文字句待 Qi-Xuan 確認。
  Tests `rulesync_team_uses_space_grants_and_retains_only_approved_offline_layers`,
  `rulesync_checkout_recovers_then_prunes_revoked_skill_before_a_render_failure`,
  `rulesync_checkout_team_hand_edit_waits_for_a_write_holder_and_restores_on_rejection`,
  `rulesync_checkout_project_hand_edit_survives_sync_until_a_writer_rejects_it`,
  `rulesync_checkout_waiting_edit_survives_new_revision`,
  `rulesync_checkout_write_holder_applies_their_team_hand_edit_after_person_and_write_holder_confirm`,
  `rulesync_router_rejects_session_on_person_only_routes`,
  `rulesync_shared_section_says_the_members_own_rules_win`,
  `rulesync_checkout_waiting_edit_survives_the_own_rules_win_rewrite`,
  `rulesync_waiting_edit_survives_a_new_team_revision`,
  `rulesync_checkout_new_team_revision_refuses_old_confirmation_and_keeps_edit`,
  `rulesync_checkout_old_host_refusal_returns_edit_to_waiting`,
  `rulesync_checkout_refused_edit_can_be_declined_after_receipt`,
  `rulesync_checkout_refused_edit_can_be_reconfirmed_then_rejected`,
  `rulesync_checkout_changed_edit_is_offered_again_after_refusal`,
  `page_path_rules_proposal_422_does_not_pause_without_a_sent_edit`,
  `revoked_key_wins_over_a_concurrent_rules_refusal`,
  `rulesync_checkout_changed_sent_edit_blocks_only_its_file`,
  `rulesync_checkout_sent_edit_survives_changed_or_missing_file`,
  `rulesync_checkout_waiting_edit_rebases_only_on_person_sync`,
  `rulesync_refusal_retires_changed_or_removed_edits_without_reopening_them`,
  `rulesync_refusal_reopens_only_the_refused_proposal_in_a_space`,
  `rulesync_literal_0228_upload_refusal_requires_new_confirmation`,
  `rulesync_refresh_reconciles_team_decisions_and_revoked_layers`,
  `rulesync_background_refresh_keeps_confirmed_proposals_after_edits_or_missing_files`,
  `rulesync_shared_edits_get_does_not_write_answers`,
  `rulesync_declined_shared_edit_restores_approved_lines`,
  `rulesync_checkout_declined_shared_edit_restores_approved_lines_on_person_sync`,
  `rulesync_checkout_stale_shared_edit_cannot_be_sent`,
  `checkout_local_files_get_project_rules_in_a_matching_repo`,
  `checkout_local_files_skip_a_repo_of_no_team_project`,
  `checkout_codex_config_written_only_when_trusted`,
  `checkout_codex_config_refuses_a_file_that_is_not_wenlans`,
  `checkout_codex_config_refuses_a_tracked_wenlan_header`,
  `checkout_local_files_keep_the_persons_own_lines`,
  `checkout_local_files_removed_after_access_is_revoked`,
  `rulesync_checkout_one_revoked_project_is_removed_before_render_failure`,
  `rulesync_checkout_prunes_one_revoked_project_with_another_edit_waiting`,
  `rulesync_checkout_broken_claude_marker_does_not_block_codex_revocation`,
  `rulesync_checkout_non_utf8_claude_does_not_block_codex_revocation`,
  `rulesync_checkout_revocation_finds_the_real_codex_key_and_keeps_own_lines`,
  `rulesync_checkout_revocation_refuses_a_key_spelling_hidden_by_personal_text`,
  `rulesync_checkout_failed_proposal_retirement_keeps_sent_edit_retryable`,
  `rulesync_checkout_broken_wrapper_during_rebase_does_not_block_codex`,
  `rulesync_checkout_rebase_merges_identical_waiting_edits_from_two_repos`,
  `rulesync_home_migration_waits_until_a_legacy_block_is_removed`,
  `rulesync_checkout_codex_quoted_edit_stays_waiting_for_confirmation`,
  `rulesync_checkout_refusal_reopens_only_live_files`,
  `rulesync_checkout_rebase_error_in_one_file_allows_other_file_to_update`,
  `rulesync_checkout_codex_rebase_checks_trust_and_tracking_first`,
  `rulesync_background_home_cleanup_records_team_rules_migration`,
  `rulesync_checkout_revocation_saves_hand_edits_and_removes_local_rules`,
  `rulesync_checkout_codex_own_settings_survive_a_settled_team_edit`,
  `rulesync_checkout_local_revocation_survives_a_render_failure`,
  `checkout_local_block_hand_edit_is_kept_and_reported`,
  `checkout_local_files_without_a_receipt_are_left_for_review`,
  `checkout_local_exclude_uses_the_linked_worktree_common_dir`,
  `rulesync_checkout_does_not_load_team_for_an_unmatched_origin`,
  `rulesync_checkout_gets_its_project_rules_and_no_team_wide_rules`,
  `checkout_local_tracked_files_are_refused_without_changes`,
  `checkout_local_negated_ignore_refuses_both_files`,
  `checkout_local_written_files_are_not_staged_by_git_add_all`,
  `checkout_codex_special_rule_text_round_trips_and_revokes`,
  `codex_trust_reader_round_trips_windows_style_project_paths`,
  `rulesync_home_sync_with_real_team_layers_never_writes_a_team_block`,
  `checkout_local_deleted_claude_rules_are_restored_without_a_shared_edit_notice`,
  `checkout_local_deleted_codex_file_is_restored_without_a_shared_edit_notice`,
  `checkout_local_crlf_claude_file_keeps_line_endings_and_one_block`,
  `rulesync_home_global_crlf_survives_team_block_cleanup`,
  `rulesync_home_edited_legacy_block_is_left_without_shared_edit_notice`,
  `checkout_codex_trust_on_main_checkout_applies_to_linked_worktree`,
  `checkout_codex_global_instructions_prevent_project_instructions`,
  `history_list_uses_plain_label_for_team_rules_move`,
  `repo_preference_goes_to_that_repos_project_rules`,
  `repo_preference_duplicate_project_bullet_creates_no_waiting_edit`,
  `preference_in_a_team_repo_that_does_not_name_the_repo_stays_personal`,
  `repo_preference_with_an_absolute_path_is_refused`,
  `preference_without_a_space_still_goes_to_personal_rules`,
  `preference_in_a_space_without_project_rules_is_unchanged`,
  `checkout_codex_files_for_a_real_codex_run` (ignored unless explicitly run),
  `rulesync_ordered_rule_roots_are_personal_then_project_then_locked`,
  `rulesync_checkout_claude_and_codex_roots_follow_personal_project_order` (ignored unless explicitly run),
  `repo_wiki_legacy_precedence_is_read_and_team_precedes_project`,
  `rulesync_shared_edits_answer_requires_yes_or_no`,
  `rulesync_shared_edits_refuses_ai_or_pipes_before_request`,
  `team_library_space_rules_reach_a_bound_checkout`,
  `team_library_unbound_space_accept_says_it_is_not_delivered`,
  `team_library_create_space_twice_keeps_the_rules_bytes`,
  `team_library_reject_keeps_the_tool_file`,
  `team_library_hosted_space_never_falls_back_to_the_library`,
  `team_library_everyone_is_never_a_space`,
  `team_library_space_is_created_when_its_rules_cannot_be`,
  `team_library_rules_are_not_on_the_listener`,
  `team_library_empty_seed_adds_no_section`,
  `team_library_team_wide_accept_beside_an_empty_space_is_not_delivered`,
  `team_library_unreadable_library_keeps_hosted_rules_rendering`,
  `team_library_rules_skip_a_checkout_of_another_repository`,
  `team_library_unknown_space_is_named_in_the_refusal`,
  `team_library_accept_says_when_the_tool_files_were_not_updated`,
  `team_library_decide_route_reports_the_delivery`,
  `team_library_accept_says_when_no_checkout_here_gets_the_rules`,
  `team_library_space_name_that_looks_like_a_key_is_refused`,
  `team_library_space_with_a_key_like_name_is_skipped`,
  `team_library_hosted_space_with_a_key_like_name_is_skipped`,
  `team_rules_refuse_a_wenlan_space_pin`,
  `team_rules_routes_refuse_an_ai_tool`,
  `team_rules_refuse_an_ai_tool_before_the_daemon`,
  `team_rules_list_and_propose_use_the_host_routes`, and
  `team_rules_decide_needs_a_terminal`.
- **UX-RULE-SHARE-1** `shipped` On the computer that hosts a team, the owner
  shares one `##` group of their own rules with the team from its tile on the
  Rules page: the tile opens as a tab (UX-SKILL-42) whose actions hold "Share
  with team". The owner takes it back from the team's tile's tab
  ("Stop sharing"; "Remove from team" on a team tile whose heading and text
  match none of the owner's own rules, with the same one yes) or from their
  own tile's tab ("Stop sharing" with the place, beside its one "Shared with
  the team" line); that own tile carries an "Also in team rules" tag (the tab shows only the line) in the list.
  Until the owner's own rules are read, a team tile offers neither. After
  each, the page (not the tile, which may move or go) says
  what happened and offers Undo where it is safe: Undo of a share takes it
  back at the version of the team's page read right after the share, and is
  offered only when that read shows the rule there once; Undo of Stop
  sharing shares the same text there again; a removed rule that is not the
  owner's gets the message only. The message sits at the top of the list,
  not over it, and under the actions in the tab it came from (a team rule
  taken back from its tab says it is no longer here, with the message and
  the way back), has a close control, and goes when the person searches,
  changes the filter, starts another share or stop, or the team's rules are
  no longer shown. While a stop or an Undo runs, the page's other share,
  stop and Undo controls wait. An Undo refused because the rule or the
  team's page changed says so for the page and points to the rule's tile. The dialog asks where: Everywhere (the team-wide Rules
  page) or One project (one team Space). It goes into the team's Rules right
  away, with no review step: the owner's one yes proposes and accepts the change under the same locks
  and delivers it as an accepted proposal is delivered. What is shared is
  exactly the group the tile shows, and the yes covers that text: the share
  sends it, and a rule that reads otherwise by then is refused. The terminal
  prints the text before it asks. The team's own rules appear as tiles in
  the same list with a team chip ("Team: " and the team's name, or team and
  Space) in place of a where chip: an exception, so they show under All only
  and add nothing to the counts; with none of the owner's own rules, the
  filter chips are left out. A computer that does not
  host a team, or manages one on a server elsewhere, shows the page as
  before. From the terminal: `wenlan team rules shared|share|unshare`, which
  ask once at a terminal. A shared rule reaches teammates' computers as the
  team's approved Rules do (UX-RULE-SHARE-3), and no AI tool can share or
  take back (the routes are person-only). Sharing again a rule whose
  heading the team's page there already has once, with other text, puts
  the owner's text in its place with the same one yes (the terminal asks
  "Replace the team's …"; the web dialog marks that place "Replaces the
  team's version", says so before the click, and its button reads
  "Replace"); before the yes both show what goes from the team's copy and
  what comes in (the Rules review's diff) and name each teammate whose
  accepted change the owner's text drops ("This undoes Amy's change you
  accepted on Dec 9."); it says "Updated" and offers no Undo. A change the owner
  makes to their own shared rule, once they said yes to it in Wenlan itself
  (a terminal or the web app), reaches each team copy that still reads as
  their earlier text; a copy that reads otherwise is left as it is, and the
  answer (terminal and web) says so and that sharing again replaces it. A
  yes given in an AI tool never changes the team's Rules: the AI tool's
  reply says the team's copy was not changed and to share the rule again in
  Wenlan.
  Tests `UX-RULE-SHARE-1` in `RulesPageOwnerShape.test.tsx` and
  `SectionListPage.test.tsx`, `rule_groups_read_like_the_rules_tiles` (with `ruleGroups.test.ts`, on the
  same fixture), `share_onto_an_empty_page_is_what_the_tile_shows`,
  `share_a_cjk_heading_after_the_rules_already_there`,
  `unshare_leaves_the_neighbours_as_they_were`,
  `share_then_unshare_then_share_again`,
  `share_again_puts_the_new_text_in_place`,
  `team_rules_share_again_updates_the_team_copy`,
  `team_rules_share_again_shows_what_it_replaces`,
  `replace_shows_the_change_and_the_accepted_change_it_drops`,
  `owner_edits_follow_to_the_team_copy_unless_the_team_changed_it`,
  `owner_edits_apply_step_follows_only_a_yes_in_wenlan`,
  `ux_rule_share_1_only_a_yes_in_wenlan_changes_the_team_copy`,
  `ux_rule_share_1_a_yes_in_the_ai_tool_says_the_team_copy_was_left`,
  `share_again_asks_to_replace_and_a_tool_only_rule_names_the_tool`,
  `team_rules_share_onto_an_empty_team_page`,
  `team_rules_share_on_a_space_page_and_the_team_wide_page`,
  `team_rules_share_cjk_heading_and_take_back_between_neighbours`,
  `team_rules_share_routes_answer_the_person_with_codes`,
  `team_rules_routes_refuse_an_ai_tool`,
  `share_and_unshare_name_their_own_space_and_refuse_an_ai_tool`,
  `the_question_says_where`, `the_share_question_shows_the_text_it_sends`,
  `team_rules_share_needs_a_terminal`, and
  `team_rules_shared_reads_the_host_route`.
- **UX-RULE-SHARE-2** `shipped` A share that cannot be done is refused with
  a plain reason and changes nothing: the rule is not in your rules (or is
  only in some tools' own rules: it names them and says to run `wenlan
  rules share` first), appears
  more than once in your rules, looks like a password or key, changed since
  the person saw it, has a code block that is not closed or does not read as
  one rule on its own (said of the person's own rule), is already
  shared there with the same text, is not shared there, appears more than once there, the team's
  rules there end inside a code block, the team's rules there changed since
  the person opened them, part of them is not on this computer yet, sync to
  the tools is off, a change there is waiting ("decide the
  waiting change first"), the project is not a team Space or has no Rules page
  yet, the Rules are kept on the team host, or only the person can do it. The
  screen says each in the app's language, inside the dialog or on the page;
  an unknown case shows the daemon's own sentence. After a rule or a team
  page changed since the dialog opened, the dialog keeps the reason and
  turns Share off, and the page reads both again, so the old text is never
  sent twice. A personal tile whose
  heading is already shared says where, and the dialog offers that place as
  "Already shared" (only where the same heading has the same text); a place
  with a version not on this computer yet is offered as "Not on this
  computer yet", and sharing into one project never makes a second first
  version of such a page; with no team project, One project is off and says why.
  Taking back a rule from a place with no Rules page yet says it is not
  shared there and makes no page.
  Tests `UX-RULE-SHARE-2` in `RulesPageOwnerShape.test.tsx`,
  `share_again_puts_the_new_text_in_place`,
  `team_rules_share_names_the_tool_a_rule_is_only_in`,
  `share_refuses_what_the_tile_would_not_show`,
  `share_refuses_a_rule_that_looks_like_a_key`,
  `unshare_refuses_a_heading_not_there_once`,
  `a_page_ending_inside_a_code_block_is_refused`, `refusals_say_where`,
  `team_rules_share_refuses_a_heading_already_there`,
  `team_rules_share_refuses_the_persons_own_rule`,
  `team_rules_share_waits_for_a_pending_change`,
  `team_rules_unshare_without_a_page_makes_none`,
  `team_rules_share_and_unshare_refuse_a_page_changed_since_it_was_read`,
  `team_rules_share_waits_for_a_version_not_read_yet`,
  `team_rules_share_refuses_a_rule_changed_since_the_person_saw_it`,
  `team_rules_share_into_a_project_leaves_an_unread_team_page_alone`,
  `a_shared_rule_with_a_code_block_left_open_is_refused`,
  `a_shared_rule_markdown_splits_otherwise_points_at_your_rule`,
  `unshare_keeps_the_group_after_a_comment_start_in_a_code_block`,
  `a_page_markdown_splits_otherwise_is_refused`,
  `team_rules_share_names_only_team_spaces`, and
  `team_rules_share_routes_refuse_a_computer_that_is_not_the_host`.
- **UX-RULE-SHARE-3** `shipped` On a teammate's computer, the team's
  approved Rules it received go to the AI tools by themselves. The team-wide
  Rules (Everywhere) go into the person's own rule file of each tool their
  Wenlan keeps in sync, after everything else in it: one section per team,
  headed "Team rules for" and the team's name, saying it is kept by Wenlan
  from the team's approved rules, when they were last approved, and "My own
  rules above win when they disagree with these." That sentence, and the
  one in the section of the rules a team locked (UX-RULE-SHARE-9), written
  after every team's section, are the only places in the file that say
  which rules win. A heading inside a team's rules is
  written one level below the section's own heading (`###` for a shared
  rule and for a page title; lines inside a code block are left as they
  are). Wenlan rewrites the section on
  each sync and finds it by the exact text it last wrote, never by a heading
  alone. Every other line of the file is the person's own and is never
  lost: a line written after the section is moved above it and goes through
  the ordinary review of the person's own edits, and a copy of a team
  heading higher up does not take the lines below it. When an AI tool
  changed, translated or partly removed the section, Wenlan cannot tell it
  from the person's own text: it writes nothing to that file and says to
  put the team rules back as they were, or remove all of them, then sync
  again. The team's text is never proposed or kept as the person's own
  rule. A tool's own version ("Keep for this tool only") never holds the
  team section: the section arriving, changing or going applies to it like
  to any other file. A file brought in (from another computer, or kept from
  an earlier setup) drops every section Wenlan wrote, of any version, and
  gets the current one; one whose section was changed past telling it
  apart is not brought in, with the same reason. A section with a current
  heading and date but other rules is the person's edit, and the file is
  not brought in, with the same reason. When Wenlan has on record the
  section it last wrote into a kept file, it finds that one by its exact
  text and every line around it stays the person's. In a file Wenlan has
  no record of, lines after an old team section, up to the next heading,
  are treated as part of that section. Restore gives back the
  tool files
  exactly as they were before Wenlan. A team Space's Rules (One project) go
  only to the local rule files Wenlan keeps for a copy of the repository
  the team linked to that Space (UX-SKILL-9). A team this computer reaches
  only through a Space linked to the team's server gets its team-wide
  Rules into the tool files the same way, and is listed with the others. The person can keep one team's
  Everywhere rules off this computer: `wenlan team rules everywhere off
  [--team <name>]` (and `on`), or `PUT /api/team/rules/everywhere`, person
  only; the command gives the command to sync now. Off, they are still
  received and listed, and the next sync takes
  the section out. The rules the team locked are the exception: they stay
  in the tool files with the switch off (UX-RULE-SHARE-9), and the switch
  says so. `wenlan team rules received` says for each team whether
  its Everywhere rules are in the tool files or off, with the command to
  change it, and says when tool sync is off, so nothing reaches the tools;
  Wenlan never turns sync on by itself. A member given only some Spaces gets
  no team-wide Rules. The computer that hosts a team keeps none of its own
  team's received Rules, so its owner's shared rules are not written twice.
  On the web Rules page each received rule is a read-only tile after the
  person's own tiles and pages, under All only and outside the counts, with
  the chip "Team: " and the team's name with "Everywhere" or the Space's name
  and "only", and at most one more tag, only where true ("Off on this
  computer", "No copy of this repository here"; a locked rule says
  "Locked · safety" or "Locked · permissions" in place of "Off on this
  computer", and one with no copy of its repository here keeps that tag,
  UX-RULE-SHARE-9); "Last updated", with a time
  that can be read, shows in the tab only. One plain line over the tiles, and
  in their tabs, says when tool sync is off and gives the terminal command
  that turns it on as text; nothing there turns it on. A team whose server was
  not reached gets one quiet line there too, with how old its rules are. An
  Everywhere rule's tab holds that team's one switch, "Use these on this
  computer", sent as the person by the team's address; after it the tab only
  confirms the change, says the next sync applies it and offers Sync now,
  whose result says when files still need attention and gives the terminal
  command when it fails. A refusal shows the reason and the terminal command,
  which names the team by its address when another team has the same name. A
  received tile offers no edit, share or remove.
  Tests `UX-RULE-SHARE-3` in `RulesPageOwnerShape.test.tsx`,
  `real_setup_new_user_homes_come_in_sync_and_go_back`,
  `real_setup_lines_around_the_team_part_stay_the_persons`,
  `real_setup_a_damaged_team_part_is_refused_and_left_alone`,
  `real_setup_a_tool_only_version_takes_team_part_changes`,
  `real_setup_a_brought_in_file_keeps_no_team_section_as_its_own`,
  `a_tool_only_version_is_split_from_its_team_part_of_any_version`,
  `a_brought_in_file_keeps_no_team_section_of_any_version`,
  `a_kept_file_with_its_earlier_part_on_record_keeps_the_lines_after_it`,
  `a_current_section_with_a_changed_body_is_the_persons_edit_and_refused`,
  `rulesync_team_part_on_record_keeps_the_persons_line_after_it`,
  `rulesync_team_part_is_last_and_never_the_persons`,
  `the_persons_lines_around_the_team_part_stay_theirs`,
  `a_changed_team_part_is_damaged_with_one_or_two_teams`,
  `a_heading_inside_a_team_page_sits_below_the_team_heading`,
  `a_space_linked_team_without_membership_gets_its_everywhere_layer`,
  `everywhere_rules_follow_the_switch_and_project_pages_go_to_checkouts`,
  `the_host_and_a_space_only_member_get_no_everywhere_layer`,
  `rulesync_checkout_gets_its_project_rules_and_no_team_wide_rules`,
  `everywhere_parses_needs_the_person_and_is_listed`, and
  `team_rules_routes_refuse_an_ai_tool`.
- **UX-RULE-SHARE-4** `shipped` On the computer that hosts a team, the owner's
  web Rules page (and, as UX-RULE-SHARE-7 says, the Rules page on the own
  computer of an admin, or of an owner whose team is hosted elsewhere)
  shows each open change a teammate offers to the team's Rules
  as one tile among the team's tiles, under All only and outside the counts.
  Its chip is the hosted team tiles' own ("Team: Acme" for the team-wide page,
  "Team: Acme · Roadmap" for a Space's), so it reads like its neighbours; its
  preview is the first line the change adds, or "Taken out: " and the first
  line it takes out when it adds none. Its one tag says who offers it:
  "Offered by Amy", "Offered by Amy's AI tool", or "Offered by a teammate"
  when no name is recorded. Its tab shows each group of rules it changes, by
  heading, as the rules are now and after it (only after for a group it adds,
  only now for one it takes out; a group whose change adds, takes out or
  changes a line its tile does not show, one starting with a single `#` or a
  comment, shows as written with those lines, in the terminal too, since
  accepting carries them), and two answers, Accept and Not now, sent as
  the person to the host's decision route; no AI tool can answer (the routes
  are person-only). An offer made before the team's rules changed shows only
  Not now, with "The team's rules changed after this was offered. Choose Not
  now and ask Amy to offer again." Each team tile an offer changes says in its
  tab "Amy offers a change to this rule", which opens the offer's tab. The
  owner's own waiting change (made with `wenlan team rules propose`) is the
  same tile with the tag "Your change" and the line "You have a change waiting
  for this rule"; the owner still accepts it or sets it aside. After an answer
  the tab says what it did (Accept: "Accepted. Teammates get it at their next
  sync.", or, for a Space with no repository linked, "Accepted. Teammates' AI
  tools get it once a repository is linked to this Space."; for the team-wide
  page, when this computer's own tool files were not updated, "Accepted.
  Teammates get it at their next sync; your own AI tools here were not updated
  yet, and the Rules page says why."), and the offer leaves
  the list when it is read again. A refused answer shows the daemon's reason
  and the terminal command (`wenlan team rules proposals decide <id> --accept`
  or `--not-now`). Tests `UX-RULE-SHARE-4` in `RulesPageOwnerShape.test.tsx`
  and `live-invoke.web.test.ts`.
- **UX-RULE-SHARE-5** `shipped` On a teammate's computer, the person or their
  AI tool offers the team's owner or an admin a change to one of the team's
  Rules pages,
  as the page's whole new text: `wenlan team rules offer --space NAME [--team
  NAME|ADDRESS] FILE|-` in the terminal (`everyone` is the team-wide page that
  reads Everywhere), or the MCP tool `offer_team_rule_change` (`space`,
  `markdown`, optional `team`), whose description says the team's current text
  is in the tool's own rules file under "Team rules for <team>". An AI tool is
  not refused: its offer goes as the person's AI tool (the owner sees "Amy's AI
  tool offers a change"), and the person's own goes as the person. The offer
  names the version this computer last received; it changes nothing until the
  owner or an admin accepts it as a person (UX-RULE-SHARE-4). Sent, the
  terminal says "Sent. Acme's owner or an admin decides; once accepted it
  reaches your tools with the team's rules." and how to take it back (`wenlan team rules offer --withdraw
  ID`); the tool says it was sent as the person's AI tool and only the owner
  can accept it. An offer made on rules that changed since is refused, this
  computer reads the team's rules once more, and the answer carries the text
  now: the tool says to redraft on it, the person's terminal ends with
  `wenlan team rules received`, and an AI tool's terminal gets the text now.
  Every other refusal ends with its next command or step, and an offer to
  the team this computer hosts is answered to use `wenlan team rules
  propose`. `wenlan team rules received` lists the person's own offers:
  waiting, accepted, not now, or out of date – offer again. The same text
  sent again while it waits is the same offer; sent again after the owner
  chose Not now, it is a new offer the owner sees again. On the team
  server a member's own key may send only these offers and take one back; an
  AI tool's own key may not, and every other team-library change still needs
  the person's signed-in browser. Tests `UX-RULE-SHARE-5` in
  `team_library_rules_test.rs`, `team_offer_test.rs`, `team_rules.rs`,
  `ux_rule_share_5_resent_after_not_now_waits_again`,
  `team_cli.rs` and `team_rule_offer_tool_tests.rs`.
- **UX-RULE-SHARE-6** `shipped` A team has one role besides owner and
  member: admin. Members offer changes to the team's rules; the owner or an
  admin accepts them or sets them aside (UX-RULE-SHARE-7). An admin cannot
  invite, remove or re-key anyone, change who can use a Space, or make
  anyone an admin. Only the owner makes a member an admin, or an ordinary
  member again, as the person: `wenlan team role MEMBER admin|member` asks
  once at a terminal and says how to undo it, and on the web Team page the
  person's menu offers "Make admin" (with the line "Can accept or set aside
  the changes teammates offer to the team's rules") or "Remove admin". The
  web asks nothing first: it says "Amy is an admin of Acme." with Undo, and
  the person's row is tagged "Admin". No AI tool can make anyone an admin
  (the route is person-only; there is no MCP tool). The owner cannot be made
  an admin, and neither can a guest given only some Spaces. A team server on
  an older Wenlan ignores the role, so an admin there is an ordinary member.
  Tests `UX-RULE-SHARE-6` in `TeamPage.test.tsx`, `live-invoke.web.test.ts`
  and `team_library_rules_test.rs`.
  決定（2026-12-09，Qi-Xuan）：只加一個角色 admin，可以採納提議與鎖定；成員只能提議，擁有者或 admin 採納。英文字句待 Qi-Xuan 確認。
- **UX-RULE-SHARE-7** `shipped` An admin, and an owner whose team is hosted
  on another computer, decide offered changes from their own computer, the
  same way the team host does: `wenlan team rules proposals` and `wenlan
  team rules proposals decide ID --accept|--not-now` in the terminal, and
  the offer tiles of UX-RULE-SHARE-4 on the web Rules page, each chip naming
  the team. Their own Wenlan takes the request only from the person (an AI
  tool is refused) before it sends their member key to the team server,
  which asks again whether they are the owner or an admin and shows only the
  changes on the Rules pages they can read; a change on a page they cannot
  read is not found. An accept or a Not now is recorded as theirs. An admin
  may accept their own offer, as the owner may. A teammate who is not an
  admin is never asked for offers, and an AI tool's own key is refused by
  the team server. A team server too old for this is said so, with the next
  step. The older per-Space decision route takes only the owner or an
  admin with Write on that Space. Tests `UX-RULE-SHARE-7` in
  `team_library_rules_test.rs`, `RulesPageOwnerShape.test.tsx` and
  `rulesync_team_test.rs`.
  決定（2026-12-11 04:25Z，Qi-Xuan 點選「Yes, as planned」）：admin 在自己的電腦上，用自己的成員金鑰行事，但要先經自己的文瀾確認是本人。英文字句待 Qi-Xuan 確認。
- **UX-RULE-SHARE-8** `shipped` Only the team's owner or an admin locks
  or unlocks a team rule, and only as the person: one `##` group of a team
  Rules page (the team-wide page or a team Space's), never a skill and never
  the text before the first heading. A lock always names one of two
  reasons, safety or permissions; there is no other reason and no free
  text. In the terminal, `wenlan team rules lock HEADING --space NAME
  --reason safety|permissions [--team NAME]` shows the rule, says "A locked
  rule stays on for every teammate, even with the team's rules switched off,
  and wins over their own rules.", and asks once for a typed yes; `wenlan
  team rules unlock HEADING --space NAME [--team NAME]` says the rule stays a
  team rule and each teammate's own rules win over it again, and asks once.
  Before the yes a lock shows every line it will cover, up to the next
  rule's heading, and both name the lock that is there now: why, who set it
  and when.
  Both are refused without a terminal, and refused to an AI tool with the
  sentence that names the command the person runs; no MCP tool locks or
  unlocks, and the offer tool says a locked rule can be offered a change
  too. After a change each prints "To undo:" and the command that puts it
  back (the unlock, or the lock with the reason it had); nothing changed
  prints no Undo. `wenlan team rules shared` on the team host lists each
  locked rule as "Locked for safety by Amy on <date>: <heading>" under its
  page, and how to unlock one. `wenlan team rules lock` and `unlock` always
  send the lock they showed before the yes (when it was set, or that there
  was none), and a request without it is refused, so a lock another admin
  changed since is refused, not replaced; after such a refusal from a team
  hosted elsewhere, this computer reads the team's rules again before it
  answers. A heading the team's list of locks holds more than once is
  refused to a lock and to an ordinary unlock; `unlock` on the computer
  that hosts the team shows every copy, asks once, and takes all of them
  off only while the list still holds exactly those, and prints no Undo. A
  lock on a page that
  no longer reads the same way as Markdown and as rule groups does not
  hold: `wenlan team rules shared` says "Lock inactive. Teammates receive
  this as an ordinary rule. Fix the headings or close the open code
  block." in place of Locked, there and before the yes, and the owner or an
  admin can still unlock it, from another computer too. On the web
  Rules page a team's rules are one tile per heading, on the host and where
  they are received: a heading is never joined to its neighbour there, so
  each tile has its own text, Locked tag and actions. The team rule's tab
  on the host, and a received rule's tab on the computer of the team's
  owner or an admin, offer "Lock…" or "Unlock". Lock opens one question
  that shows the rule's text, the line "A locked rule stays on for every
  teammate and wins over their own rules." and two choices, For safety and
  For permissions; Lock stays off until one is chosen, and a refusal shows
  in the question in the person's language. Unlock asks nothing. Each says
  what it did in the tab ("Locked “Never push to main” for safety.
  Teammates get it at their next sync." or "Unlocked …"), with Undo, and
  each, Undo too, sends the lock the page saw; after a refusal because the
  rules or the lock changed, the page reads the team's rules again. A
  locked tile carries "Locked · safety" or "Locked · permissions"; the
  host's tab names who locked it, when and why, and offers no Remove until
  it is unlocked. The question and a locked rule's tab show every line the
  lock covers, as written, a line that starts with "# " and a comment
  included. While the notice after a lock offers Undo, the tab offers no
  Unlock beside it. A lock that does not hold shows "Lock inactive" in
  place of the Locked tag, to the owner and admins; its tab says the same
  "Lock inactive. …" sentence and still offers Unlock. A rule the team's
  list of locks holds more than once shows "Locked twice". A heading that
  two rules of the page share offers no Lock, and its tab says to give each
  its own heading first. The team's list
  of locks that cannot be read is said so, and nothing is locked or unlocked
  until it can. Each refusal (not the owner or an admin, the rules changed
  since they were read, no rule or a repeated heading, a rule locked more
  than once, a team server too
  old) says what to do next. Tests `UX-RULE-SHARE-8` in `team_rules.rs`,
  `RulesPageOwnerShape.test.tsx` and `team_rule_offer_tool_tests.rs`, with
  `team_rule_lock_by_the_owner_on_the_host` and
  `team_rule_lock_from_an_admins_daemon`.
  決定（2026-12-11，維護者）：只有擁有者或協管員能鎖定或解鎖，原因只能是安全或權限，只由本人操作（AI 工具不能鎖定或解鎖，沒有 MCP 工具）；鎖定與解鎖都有 Undo。英文字句待 Qi-Xuan 確認。
- **UX-RULE-SHARE-9** `shipped` A rule the team's owner or an admin locked
  (one `##` group of a team Rules page, for safety or for permissions)
  reaches a teammate's AI tools last and stays on. It comes only with a page
  the teammate already receives, so a lock never widens what someone reads;
  a lock whose rule does not stand once on the page as received is dropped,
  and that rule stays an ordinary team rule. In the person's own rule file
  of each tool (UX-RULE-SHARE-3) the team's locked groups are taken out of
  its section and written in one more section per team, after every other
  team's section, headed "Team rules for" the team's name and "(locked)",
  saying it is kept by Wenlan from the team's approved rules, when they were
  last approved, that the team locked these for safety or permissions, and
  "They win over my own rules above and over every other rule in this
  file." With every rule of a page locked, only that section is written. It
  stays written when the person switches that team's Everywhere rules off
  on this computer, which then takes out only the team's other rules. In a
  copy of a repository the locked rules of a team Space go last too, to
  Claude Code and Codex (UX-SKILL-9). The person cannot remove a locked rule
  through Wenlan: no switch, Undo or hide takes it out. A hand edit of the
  section in a tool's rule file is handled like any changed team section:
  Wenlan writes nothing to that file and says to put the team rules (locked
  ones included) back, and once they are, the next sync writes the file
  again. In a copy of a repository a hand edit of the locked rules is put
  back at the next sync, also while another edit in the file waits, with a
  note that says how to offer a change; an edit to the team's other rules
  there that would change a locked rule, or that was made before the team
  locked or unlocked one, is not offered to the team, and the sync says why.
  A lock or an unlock lays the file out again and is never reported as
  rules taken away. Files written before a lock arrived are rewritten as
  Wenlan's own, with nothing asked. Restore, tool sync off and leaving the team take
  locked rules out like every other team rule. `wenlan team rules received`
  lists each locked rule as "Locked for safety by Amy on <date>: <heading>",
  says it is written last and wins, and how to offer a change; with the
  team's rules off it says how many locked rules stay. `wenlan team rules
  everywhere off|on` says how many locked rules stay on either way. On the
  web Rules page a locked tile carries "Locked · safety" or "Locked ·
  permissions" (a project rule with no copy of its repository here keeps
  "No copy of this repository here" as its one tag), and its tab says who locked it, for whom, when and why, that
  it stays on with the team's rules off (for an Everywhere rule) and wins
  over the person's own rules, and to offer a change; it has no control
  that removes it. The team's switch adds that its locked rules stay on
  either way. A computer on an older Wenlan treats a locked rule as an
  ordinary team rule. Tests `UX-RULE-SHARE-9` in
  `RulesPageOwnerShape.test.tsx`,
  `ux_rule_share_9_locked_rules_stay_on_with_the_switch_off`,
  `ux_rule_share_9_received_and_everywhere_name_the_locked_rules`,
  `a_locked_section_is_part_of_the_team_part`,
  `real_setup_locked_team_rules_come_last_and_stay_on`,
  `checkout_local_locked_rules_come_last_and_arrive_quietly`,
  `checkout_local_locked_block_hand_edit_is_put_back`,
  `checkout_local_lock_changes_relayout_and_refuse_older_edits`,
  `ux_rule_share_9_open_edits_never_reach_the_locked_rules`, and
  `rulesync_checkout_claude_and_codex_roots_follow_personal_project_order`
  (ignored unless explicitly run).
  決定（2026-12-11，維護者）：成員自己的規則優先於團隊規則，團隊鎖定的除外；只有擁有者或協管員能鎖定，且只用於安全或權限。英文字句待 Qi-Xuan 確認。
- **UX-SKILL-SHARE-1** `shipped` On the computer that hosts a team, the
  owner shares one of their own skills with the team, Everywhere or in one
  team Space, with one yes and no review step: `wenlan team skills share
  NAME --everywhere|--space SPACE` asks once at a terminal; sharing it again
  sends the owner's current copy, and `wenlan team skills unshare NAME`
  stops sharing it. The owner's own copy stays as it is. A skill is shared
  in one place at a time. Only text skills are shared (`.md` and `.txt`,
  with a `SKILL.md` that sets only its name and description); a skill with
  a file that can run, another kind of file, a file path outside the
  skill's folder, a line that looks like a password or key (also when that
  keeps it out of the owner's skills list), hidden characters, extra
  settings such as
  `allowed-tools`, or more than the limits (32 files, 64 KB a file, 512 KB
  in all; 32 skills and 512 KB in one place), and one kept for one AI tool
  or one Space, is refused with a plain reason and the next step; nothing
  is ever taken out of a skill to make it fit. A skill that came in from one
  AI tool's own folder counts as kept for all AI tools once each tool
  `wenlan rules share` gives skills to holds the same copy (after that
  command, after Use in all tools, or because the tool's folder has it
  with the same front matter settings, text and files); until then its
  refusal names `wenlan rules share`, or, when another tool already holds
  another skill or folder of that name (which that command leaves alone),
  names that tool and asks to remove or rename the one in its skills folder
  first; when the setup leaves that path as it is (it took a copy in there,
  left it alone when it was taken in, keeps a restore copy, or the path is a
  link or can't be read), it never asks to remove it and names saving the
  copy to share with `wenlan skills save` without `--tool`. A skill a team may never
  receive is refused for that reason first. A skill with a
  copy saved in Wenlan is judged by that copy, which is what the tools get,
  and its refusal names `wenlan skills save` without `--tool`; one whose
  review was cut off names finishing it in `wenlan rules review`. A key-like
  file in any copy of the name still keeps it out. An edit the owner saves
  through Wenlan reaches the team's copy by itself; a change found in an AI
  tool's folder does not, and `wenlan team skills shared` lists that skill
  as "Changed since shared" with the command that updates the team's copy.
  No AI tool can share or stop sharing (the routes are person-only).
  Teammates' computers receive the shared skills with the team's Rules:
  Everywhere ones only with access to the whole team library, a Space's
  only with access to that Space; stopping a share makes it gone for them.
  How they reach teammates' AI tools is UX-SKILL-SHARE-2; the web Skills
  page is UX-SKILL-SHARE-3; teammates' offers are UX-SKILL-SHARE-4. Tests
  `share_round_trip_reaches_members_and_stops`,
  `space_skills_reach_only_its_readers`,
  `a_skill_a_team_may_not_receive_is_refused`,
  `a_person_edit_follows_only_a_shared_skill`,
  `received_skills_are_checked_and_forged_versions_are_not_sent`,
  `received_skills_outside_the_shared_format_are_dropped`,
  `a_member_offers_rules_where_only_skills_are_shared`,
  `team_skills_share_reaches_members_by_place`,
  `team_rules_routes_refuse_an_ai_tool`,
  `ux_skill_share_1_share_parses_its_place_and_refuses_an_ai_tool`,
  `ux_skill_share_1_shared_says_where_and_what_changed`,
  `team_skills_share_needs_a_terminal`,
  `a_skill_from_a_tool_folder_shares_with_the_team_once_every_tool_has_it`,
  `held_for_a_team_share_prefers_the_copy_every_tool_holds`,
  `held_for_a_team_share_reads_the_saved_copy_and_still_blocks_a_key`,
  `held_for_a_team_share_blocks_a_key_in_any_copy_and_ignores_tool_state`,
  `same_skill_reads_every_front_matter_setting`,
  `a_long_used_homes_tool_skills_share_with_the_team_after_rules_share`,
  `a_one_tool_skill_and_a_skill_in_two_tools_name_a_working_step`,
  `a_tool_folder_put_there_later_names_removing_it`,
  `a_link_under_the_name_is_never_asked_to_be_removed`, and
  `team_skills_shared_reads_the_host_route`.
- **UX-SKILL-SHARE-2** `shipped` On a teammate's computer the team's shared
  skills reach the AI tools by themselves, with no review. Each round that
  receives the team's Rules keeps its skills too, checked again: only text
  skills in the shared format, within the same limits as sharing (32 skills
  and 512 KB in one place); one with a line that looks like a password or
  key, or outside the format, is kept out and listed as "Not kept" with the
  reason, never by name. Everywhere skills go into each AI tool's own
  skills folder, under the same per-team switch as the team's Everywhere
  rules (`wenlan team rules everywhere off|on`, person-only): off takes
  them out, on puts them back. One project's skills go into each copy of
  the repository its Space is linked to, in `.claude/skills` and
  `.agents/skills` (Claude Code and Codex), listed in the repository's own
  local Git exclude so Git never sees them. The person's own skill of the
  same name always wins, tool by tool: the team's is not put in a tool
  where the person's own is, an unchanged team copy there gives way to it
  with no review, and the team's stays (and follows the team) in every tool
  whose folder does not hold the person's own; the sync names those tools.
  A team copy is taken out for the person's own skill only when that skill
  is in that tool's folder or is written there in the same step: one only
  saved, left out of that tool, or in another tool takes nothing out. When
  the person's own is in every tool, `wenlan team rules received` says
  "yours is used here". A team copy the person changed is never replaced:
  the sync says to move or rename it to use their own skill there. A team cannot lock a skill;
  locks are for safety and permission rules only (UX-RULE-SHARE-9). When the owner stops sharing
  a skill, the switch is turned off, or the person leaves the team, Wenlan
  takes out only the folders it placed and only when unchanged; a folder
  the person changed stays theirs and the sync says so; one changed while
  still shared is left as it is with the step to get the team's copy back.
  Restore takes them out like every other delivery. Two teams (or two
  team Spaces for one repository) sharing one name: neither is put there.
  A linked or unreadable skills folder holds back only that tool, and a
  placed file that became a link only its skill, reported as a read
  problem, never as the person's own skill; the other tools and the rest
  of the sync go on.
  Bring in never takes a team's skill as the person's own. `wenlan team
  rules received` lists each skill with where it applies and whether it is
  in use here, or skipped and why (yours is used, the same name from
  another team or Space, a folder that could not be read), for a project
  skill by the repository it goes to. Tests
  `received_skills_follow_the_switch_and_key_like_ones_are_kept_out`,
  `team_skills_reach_each_tool_own_names_win_and_go_when_unshared_or_off`,
  `team_skills_test_own_skill_for_one_tool_leaves_the_team_copy_in_the_others`,
  `saved_skill_replaces_unchanged_team_deliveries_without_review`,
  `team_skills_a_linked_path_holds_back_only_its_skill_and_one_name_from_two_teams_is_skipped`,
  `team_skills_test_an_own_skill_never_written_to_a_tool_leaves_the_team_copy`,
  `team_skills_test_a_left_out_own_skill_delivery_leaves_the_team_copy`,
  `team_skills_test_a_linked_skills_folder_in_one_tool_leaves_the_other_tools_alone`,
  `team_skills_test_the_background_pass_replaces_the_team_copy_and_delivers_the_rest`,
  `rulesync_checkout_project_team_skills_are_placed_hidden_from_git_and_taken_out`,
  `rulesync_checkout_team_skills_same_name_and_a_linked_folder_are_held_and_made_folders_go`,
  `received_marks_a_held_project_skill_only_for_its_repository`,
  `bring_in_leaves_out_a_team_skill_wenlan_placed`,
  and `received_lists_the_team_skills_and_where_they_apply`.
- **UX-SKILL-SHARE-3** `shipped` The web Skills page shows team skills as
  the Rules page shows team rules. On the computer that hosts a team, a
  skill's tab holds "Share with team" while it is not shared: the same
  dialog as a rule's (Everywhere, or One project with one team Space), in
  the skill's own words. A skill is shared in one place at a time, so once
  it is shared its tab offers only "Stop sharing" and, when it changed,
  "Update the team's copy", never Share again. The
  shared skill's tile carries the chip "Team: " and the team's name with
  "Everywhere" or the Space's name and "only", and "Changed since shared"
  when it changed; its tab says so in a line with one press, "Update the
  team's copy", which sends the owner's copy there now. "Stop sharing" asks
  once. After a share or a stop the tab says what happened, with Undo
  (a share is taken back; a stop shares the owner's current copy there
  again); an update says "Updated" with no Undo. A skill the owner still
  shares but no longer holds is a team tile after their own ("Not in your
  skills") whose tab offers only Stop sharing. A refusal shows its fixed
  plain sentence in the app's language, by the daemon's code, and an
  unknown code shows the daemon's sentence. The routes are person-only, so
  no AI tool can share, update or stop. On a teammate's computer each skill
  a team shared is a read-only tile after the person's own skills, under
  All only and outside the counts, with the same chip and at most one more
  tag, only where true: why it is held back ("Yours is used here", "Same
  name from two teams", "Couldn't be read"), else "Off on this computer"
  or "No copy of this repository here". Its tab says the reason in a plain
  sentence (an unreadable folder gives the terminal command that names
  it), shows the skill's text and, for an Everywhere skill, holds the
  team's one switch, "Use these on this computer", which turns the team's
  Everywhere rules and skills on or off together. The tool-sync-off and
  server-not-reached lines show over the tiles as on Rules, in words about
  skills, and a skill the computer did not keep is said once per team with
  its reason, never by name. A team skill Wenlan placed in an AI tool's
  folder is not listed again as one the tool has: the daemon's scan of the
  tools' skills leaves out exactly the folders its last sync placed for a
  team, so the page and `wenlan skills scan` agree, and a person's own
  skill of the same name is still listed. Tests `UX-SKILL-SHARE-3` in
  `TeamSkills.test.tsx` and `live-invoke.web.test.ts`,
  `ux_skill_share_3_the_tool_scan_leaves_out_only_folders_placed_for_a_team`
  and `received_marks_a_held_project_skill_only_for_its_repository`.
- **UX-SKILL-SHARE-4** `shipped` On a teammate's computer, the person or
  their AI tool offers the team's owner a change to a skill the team
  shares, as the skill's whole new copy: `wenlan team skills offer NAME
  [--from FOLDER] [--team NAME|ADDRESS]` in the terminal, or the MCP tool
  `offer_team_skill_change` (`name`, optional `files` and `team`). With no
  files the copy is the person's own skill of that name, else the team's
  copy they changed in an AI tool's skills folder; none, or several changed
  copies that differ, is refused with the step to change one or name the
  folder. An AI tool is not refused: its offer goes as the person's AI tool
  (the owner sees "Offered by Amy's AI tool"). Shared skills stay text
  only: the copy is checked as a share is (a file that can run, another
  kind of file, an unsafe path, hidden characters, extra settings, a line
  that looks like a password or key, more than the limits), on the
  member's computer before anything is sent and again on the team server,
  and each refusal is one fixed sentence that ends with the person's own
  next step. The offer names the team's copy this computer last received;
  one on a copy that changed since is refused and carries the team's copy
  now. A newer offer replaces the same member's open one; the same copy
  sent again while it waits is the same offer, and sent again after the
  owner chose Not now it is a new offer the owner sees again. Sent, the
  terminal says "Sent. Acme's owner decides" and how to take it back
  (`wenlan team skills offer --withdraw ID`); the tool says only the owner
  can accept it. `wenlan team rules received` lists the person's own skill
  offers and where each stands. On the team server a member's own key may
  send only these offers and take one back (as for rules); an AI tool's own
  key may not. On the computer that hosts the team, an offer is answered to
  share there instead. The owner answers as a person: `wenlan team skills
  shared` lists each waiting change with who offers it and each file before
  and after, and `wenlan team skills decide ID --accept|--not-now` asks
  once at a terminal; on the web Skills page each is a team tile ("Change
  to NAME", the team chip and who offers it) before the other team tiles,
  whose tab shows each file now and after with Accept and Not now, says
  what the answer did, and on a refusal gives the terminal command. A
  change offered on a copy that changed since shows only Not now, with the
  reason; one on a skill no longer shared says so, lists no files, and
  shows only Not now. Accept makes the offered copy the team's copy, which
  teammates get at their next sync; the owner's own skill stays as it is.
  Until the owner shares their own copy again, the owner's skill says so:
  on the web its tile is tagged "Team has a teammate's change" and its tab
  says "The team's copy has Amy's change, accepted 2d ago, so it differs
  from your own skill", also after the owner's own next edit (which does
  not reach the team's copy); `wenlan team skills shared` says the same
  with the day. Sharing the owner's copy again over it asks first: on the
  web "Update the team's copy" opens a Replace confirm, and `wenlan team
  skills share` asks "Replace the team's copy of …?" at a terminal (with
  no terminal, or from an AI tool, it is refused with the step to run it at
  the person's own terminal). A share that does not say replace is refused
  (`teammate_change`) and changes nothing. Tests
  `UX-SKILL-SHARE-4` in `TeamSkills.test.tsx` and `live-invoke.web.test.ts`,
  `ux_skill_share_4_offer_replace_and_accept`,
  `ux_skill_share_4_refusals_write_nothing`,
  `ux_skill_share_4_not_now_withdraw_and_stale_accept`,
  `ux_skill_share_4_accepted_change_is_named_and_replaced_only_on_yes`,
  `ux_skill_share_4_resent_after_not_now_waits_again`,
  `ux_skill_share_4_shared_names_an_accepted_teammate_change`,
  `ux_skill_share_4_a_skill_offer_names_the_received_version_and_screens_first`,
  `ux_skill_share_4_a_stale_skill_offer_carries_the_team_copy_now`,
  `ux_skill_share_4_a_member_key_offers_a_skill_change_and_the_owner_accepts`,
  `only_the_offer_and_decision_paths_open_to_a_member_key`,
  `ux_skill_share_4_team_skills_offer_goes_as_the_person_or_their_ai_tool`,
  `ux_skill_share_4_received_lists_own_skill_offers`, and the
  `ux_skill_share_4` tests in `team_skill_offer_tool_tests.rs`.
- **UX-SKILL-10** `shipped` A rule the person writes themselves counts at
  once, with no model and no accept. On a page in a folder named Rules (規則,
  规则; any depth, any app language), each top-level bullet the person wrote is
  a rule, or a decision or pitfall when it starts with `[decision]` or
  `[pitfall]`. It is decided bullet by bullet: a bullet counts when the person
  wrote it. A bullet an AI tool or a teammate wrote, and AI text the person
  only accepted, do not count this way and still go through the ask
  (UX-SKILL-1, UX-SKILL-9); when an AI tool later changes other lines of the
  page, the person's own bullets still count. A plain bullet the person adds
  to a "How I work" page counts the same way, and the nightly update keeps it
  on the page. `wenlan rules` prints these rules as "written by you" with the
  page; a Space's own are listed before the lines Wenlan took from its pages.
  A rule the person asked to be saved (UX-SKILL-14) counts at once too, but
  it is never listed as "written by you": it says where it was saved from.
  Wenlan moving or renaming a page, or rewriting a link because the page it
  points at was renamed, is not the person writing: it keeps a bullet whose
  it already was and never makes an AI tool's bullet the person's.
  The files of UX-SKILL-6 and UX-SKILL-8 follow when the page is saved; the
  repository's `AGENTS.md` (UX-SKILL-7) gets them at the next wiki pull
  request. A page in a Space, or in a Space's folder, gives rules for that
  Space only; a page in no Space and outside every Space's folder gives rules
  used in every Space. The setting and a No do not silence them;
  `#not-for-ai-tools` on the page does.
  A hand edit to a tool-only line, or a new line inside that tool's overlay,
  updates that overlay without asking and appears in rule history. A plain
  list line (`- Use pnpm, not npm.`) added by hand to one tool's own rules file
  goes to every tool by itself, with no card: it appears in rule history as
  that tool's hand edit, and the Rules page and `wenlan rules review` say so
  afterwards with an Undo that takes the line out of every tool. Only the
  person undoes (one press on the page; `wenlan rules review <id>` asks one
  question). Only a list line that adds to the file counts, and only when it
  is plain words (no hidden comment, code block, tag, `@` import or invisible
  character, and no longer than one rule line), no other tool changed the
  same lines, and the file holds no key; a line of prose is a fact, not a
  rule, and is not spread. A deletion, or an edit to a shared line, still asks
  once whether to use it in all tools or only that tool, and either answer
  leaves later rule changes working. When Wenlan cannot
  tell where lines came from, competing edits wait for `wenlan rules review`;
  a replacement stays with its tool while waiting for the same scope answer.
  A tool whose rules file has an edit waiting for review is never written, so
  the notice, the terminal report, the AI tool's reply and Undo name it: "waiting
  for review in <tool>" instead of "now also in", and Undo says which tools
  still have the line until that edit is answered, and a tool is named only when
  its file has the line. Undoing lines no longer on the list (undone, kept or
  older than 14 days) says so with `wenlan rules review` as the next step,
  never "already undone".
  Qi-Xuan, 2026-12-09 18:07Z "yes" and 19:32Z "But more like the goal isn't
  complex": one copy of a rule in every tool, no cards for a plain added line.
  Tests: `ux_skill_10_a_list_line_added_in_one_tool_reaches_every_tool_with_undo`,
  `ux_skill_10_only_a_plain_added_list_line_is_shared_without_a_card`,
  `ux_skill_10_a_rule_line_shared_by_itself_is_listed_with_its_undo`,
  `ux_skill_10_a_reworded_rule_used_in_all_tools_does_not_block_later_rules`,
  `ux_skill_10_a_tool_with_an_edit_waiting_is_named_not_claimed`,
  `ux_skill_10_shared_lines_name_the_tools_that_were_skipped`,
  and the
  Rules page notice test in `RuleLinesShared.test.tsx`.
  Sharing a matched overlay edit in that review keeps the rest of the
  overlay local. If one save changes or drops a shared rule and also changes the tool's own
  lines, the person gets the one keep or put-back card. Such a mixed save
  that changes or drops no shared rule stays in the tool file, and the person
  is asked to sync each layer separately (brought in line with the code 2026-12-31, proposed by the agents, not yet confirmed by Qi-Xuan: #1444 chose the card).
  Team and project edits stay in the tool file until the person uses
  `wenlan rules shared-edits` in their own terminal to send or decline them
  (UX-SKILL-9).
  Personal-rule plans remain available for 24 hours across daemon restarts.
  Shared, tool-only and page plans appear in To review with their diff and
  proposer; only the person may apply or decline them. A stale plan is refused.
  With personal-rule plans, an AI-proposed personal rule or change
  confirmed for its exact text counts as the person's for that version
  (UX-SKILL-14). After the move, the person's change to an every-Space rule
  on a rules page is recorded in rule history and can be undone there. The
  same holds for a preference the person confirms after the move
  (UX-CHAT-5) only when it is their own words, typed or matching what they
  said: it is added at once, with the tool that saved it as proposer and the
  person as confirmer. Otherwise confirmation proposes the rule.
  原文：決定 4：「A rule the person writes themselves counts at once. AI tools get it and `wenlan rules` prints it, with no model needed. Rules the AI derives from pages still need the person's accept.」（2026-12-09 05:29Z 起改為：由證據門檻加還原取代，見 UX-SKILL-51。）Qi-Xuan 以輸入「A」回答此題（2026-11-16 22:30Z；題目與決定記錄於 `/mnt/project-files/readme-2026-11/cover-v3/2026-11-16-app-changes-from-cover.md`，決定 4）。存成規則的補充（2026-11-17）：見 UX-SKILL-14；這句補充的英文字句待 Qi-Xuan 確認。連結改名的補充（2026-11-17，審查發現）：Wenlan 自己改連結不算人寫的；英文字句待 Qi-Xuan 確認。
  Tests `rulesync_tagged_overlay_edits_and_insertions_use_history_without_review`,
  `rulesync_untagged_delivery_keeps_the_legacy_scope_review`, and
  `rulesync_leaves_a_mixed_overlay_and_shared_save_in_place`.
- **UX-SKILL-11** `shipped` A rules page shows two things. Under each rule,
  where it came from: a link "from" the page it was taken from, or "written
  by you" for a rule the person wrote themselves (UX-SKILL-10). Who wrote a
  rule is the daemon's answer, from the page's history, never a guess from
  the page's text: a line reads "written by you" only when the daemon lists
  it as the person's own, from this page, in the same words, and a line it
  does not list that way names no author. A page kept in a Rules folder
  shows the same, in a short list above its text. Looking at rules in the
  app is the person reading, never recorded as an AI tool reading them. At
  the top, which connected AI tools the rules are used in, from what Wenlan
  can say tool by tool (UX-SKILL-8). Only rules used in every Space are
  written into the tools' files, so only a page that gives such a rule says
  more than "connected": "connected, rules delivered" where Wenlan's part is
  in the tool's own file, only "connected" for a tool that gets the rules
  when it asks Wenlan, and a short plain line when the rules were not
  delivered (not yet, too long for the tool, or a file Wenlan cannot
  change). The Rules and Skills headers show managed personal targets as
  small chips. A problem carries a warning mark; a healthy chip has no check.
  A chip with a warning mark never opens a card that says all is well: while
  a change waits for the person, the card reads "connected, waiting for your
  answer" (and "Answer it on Skills." when the answer is there). A card names
  when the rules were delivered, not a rule count, which differed from the
  page's own count.
  A quiet expandable link lists other connected clients, excluding internal
  identifiers. The status line on Rules reads "Used by 8 tools" (UX-SKILL-19), and a tool that
  has a problem shows its next action; nonzero counts are available
  on hover and zero counts are hidden. Last check and Sync now remain available.
  Change counts stay in the review tab. Skill update offers
  explain that dismissal hides the offered version. Hovering, focusing or
  clicking a chip shows its state and, once delivered, how many rules the
  tool holds across all Spaces and when. A rule carries no tag; only a decision or a pitfall says what it
  is. A page whose rules are for its own Space only, a stopped page and
  a `#not-for-ai-tools` page say "connected" for healthy tools while still
  warning about delivery problems. A
  tool that is not connected is not listed. It says connected and delivered
  only, never that the AI follows the rules, and shows no file path. Rules
  the AI drew from pages that nobody answered yet stay in a box of their
  own with Accept and No, one box for each Space that has any, on the Rules
  list and on a rules page of that Space; they do not count until accepted
  (UX-SKILL-1).
  The opt-in writer uses its delivery record for the status. When rulesync
  has no output for a connected tool, the terminal says it gets the rules on request
  (UX-CLI-11). Older delivery records without authored offsets count as current when
  their recorded shared text matches, including after a Codex managed header.
  Nested tool folders are attributed to the most specific matching tool.
  Rule history keeps the page sources of moved rules. An existing shared
  line keeps its origin when the same line also came from a page. Unknown
  origins remain unknown.
  原文：決定 3：「A rules page shows two things. Under each rule, the page it came from. At the top of the page, which AI tools the rules are used in. Wording limit: say the tool is connected and the rules were delivered; never say the AI always follows them.」Qi-Xuan 以輸入「A」回答此題（2026-11-16 22:28Z–22:30Z；記錄於 `/mnt/project-files/readme-2026-11/cover-v3/2026-11-16-app-changes-from-cover.md`，決定 3）；草圖 `Main.dc.html` 右側規則頁（「用在 … 已連接，規則已送達」「來自〈…〉」「你寫的」「AI 從你的頁面整理出一條，還沒算數」「接受／不要」）。
- **UX-SKILL-12** `shipped` Skills are reached the same way from every door.
  The skills Wenlan holds (each with where it is used, where it came from and
  whether it carries the person's additions) and the search of skills.sh are
  in the app (the desktop app, and Wenlan opened in a browser on this
  computer), in the terminal (`wenlan skills list`, `wenlan skills search`)
  and in an AI tool on this computer (`list_skills`, `search_skills`). An AI
  tool reads a skill the person holds with `read_skill`, on this computer and
  from the person's own web AI app (UX-SKILL-35). The
  terminal also shows everything in one skill before it is installed
  (`wenlan skills show`) and the skills the AI tools already have
  (`wenlan skills scan`). From every door, search never lists a skill that
  failed a safety check, and lists one with warnings only when asked.
  In the app, the Skills page itself lists the skills Wenlan holds, and the
  skills the AI tools already have that Wenlan does not hold yet are listed
  there under their tool (UX-SKILL-42), each with Use in all tools; they ask
  nothing of the person. Find skills is only the search. The Skills header counts held
  skills, so the page never reads 0 while the person has skills. A skill that
  cannot be taken in because a file is too large says so in a plain line.
  原文：待 Qi-Xuan 確認。交辦內容（2026-11-17）：技能要在每個入口都能用，不只桌面 app。真實資料檢查（2026-11-29）：技能頁顯示 0，電腦上有 39 個技能，只藏在「新增 › 找技能」裡；收進來後仍顯示 0。
- **UX-SKILL-13** `shipped` Only the person installs, takes in or removes a
  skill, because that puts files into every AI tool's folder or takes them
  away. (A plain text change an AI tool on this computer saves for a skill
  the person already holds puts no new file anywhere and follows
  UX-SKILL-50. A new skill an AI app saved, holding only `SKILL.md` text that
  passes the same checks, goes in by itself and is told after with Undo
  (UX-SKILL-50); Qi-Xuan chose this 2026-12-12. A new safe skill found in one tool's folder is
  shared by itself too, with Undo, UX-SKILL-42.) They do it in the app, or in their own terminal: `wenlan skills
  install` shows every file, the safety checks and the files that can run,
  then asks; `wenlan skills import` lists what it would take in, then asks;
  `wenlan skills remove` names the skill, then asks. A typed `y` or `yes`
  (ignoring case and surrounding whitespace) goes
  on, a skill that has not passed its checks asks once more first, and no
  flag answers for the person; from a pipe, a script or an AI tool's shell
  the command stops before asking, also when Claude Code, Codex, Cursor's
  agent or Gemini CLI opens a terminal of its own. Saving, sharing, accepting
  or no longer sharing a skill, changing or restoring personal rules or the tool setup
  (UX-CLI-11), reviewing a repository's rule change and going back to a
  backup stop there too. So do starting, joining, leaving or changing a team,
  what it is given and its rules, and signing in to or out of GitHub or a Wenlan
  account (`ux_skill_13_a_terminal_an_ai_tool_opened_changes_no_team_or_sign_in`).
  An offer to a team goes out from there as the AI tool's, never as the person's
  (`ux_skill_share_4_an_offer_from_an_ai_tools_shell_is_the_ai_tools`). Reading what waits, a preview and `--confirm <plan id>`
  after the person's yes stay open to it. `wenlan rules add`
  and `rules remove` follow UX-CLI-1. Tests
  `ux_skill_13_a_terminal_an_ai_tool_opened_answers_no_rule_or_skill` and
  `ux_skill_13_an_ai_tools_terminal_still_reads_what_waits`. A skill cannot keep text from the person:
  the terminal shows the skill's own text, with a visible mark in place of
  any character that would hide, repaint or not show at all, and says when a
  file is cut; Wenlan refuses to install or take in a skill with a text file
  too long to show in full or a `SKILL.md` that is not readable text. An AI
  tool can list and search but has no tool that installs, takes in or
  removes, and Wenlan refuses such a request that does not come from the
  person, or any such request while it listens beyond this computer. A trial
  run on other data never reads or writes the person's real AI tool folders.
  Following the owner's OK (2026-11-18): Wenlan tells the person apart with a
  key it makes on its first start and keeps in a file only this computer's
  account that runs Wenlan can read (on Windows, the user's own profile
  folder). The Wenlan app and the `wenlan` command read it and send it with
  the person's own actions; the page `wenlan open` opens is let in once, and a
  page opened another way, an AI tool's connection and a teammate's call never
  have it. The AI side never holds the person key; a yes the person gives
  through the host's own prompt or the card button is recorded as answered
  in the AI tool (UX-CHAT-17). A request that says it is the person without the key is treated as
  any unnamed caller, so it cannot remove a saved rule in one press, install,
  take in or remove a skill, or accept a card, and history never says "you"
  for it. There is no sign-in and nothing for the person to do or see. The
  browser page never holds the key itself, only a token that ends when
  Wenlan stops, and the `wenlan` command sends the key only to the Wenlan on
  this computer. The key cannot stop a program that runs under the same
  account and reads the key file on purpose, nor a program that takes
  Wenlan's address while Wenlan is not running and receives the key from the
  app or the terminal. A data folder set outside the user's own profile on
  Windows, or on a drive that keeps no Unix permissions, may let other
  accounts read the key; Wenlan says so in its log.
  Pending owner confirmation (2026-11-17): Wenlan also refuses to install or take in a skill with a text file that holds tag characters (U+E0000 to U+E007F) or direction override or isolate controls (U+202A to U+202E, U+2066 to U+2069); the app's preview writes out every other character that would not show as the same visible mark the terminal prints and says how many there are, a byte-order mark at the very start of a file is not shown, in the app or in the terminal, and does not keep the skill's name and description from being read, and the installed file is always the author's own, that mark included.
  原文：待 Qi-Xuan 確認。交辦內容（2026-11-17）：AI 工具不能把檔案放進每個工具的資料夾，也不能替人點頭（UX-WHO-2）；當時要求終端機裡由人明確確認，不能有 `--yes`；採用流程後由 2026-11-22 決定取代。本機金鑰的補充（2026-11-18）：說明「現在任何本機程式只要帶上 `x-wenlan-caller: person` 就被當成你」並提議由 Wenlan 第一次啟動時產生只有你的帳號讀得到的金鑰、app 和 `wenlan` 自動帶上、沒帶對的不算你之後，Qi-Xuan 回「要」，再回「那可以」；英文字句待 Qi-Xuan 確認。看不見字元的補充（2026-11-17 交辦，實測發現 6b）：標籤字元和改變文字方向的控制字元直接拒絕，其他看不見的字元在 app 預覽裡標出來；英文字句待 Qi-Xuan 確認。
  The opt-in writer requires the person’s confirmation for adopting existing
  skill locations, including a yes in chat bound to the previewed plan when an
  AI tool runs adoption; restoring the backup requires terminal confirmation
  by the person (UX-SKILL-15).
- **UX-TEAM-1** `shipped` “Invite Amy to the Design Space” said in Claude Code
  or Codex: the AI tool calls one Wenlan MCP tool, Wenlan's question box
  asks the person, and on yes the change is made and the reply says what
  happened in one line. On no, no answer or a closed box nothing changes.
  Only three actions: invite a person, change which Spaces a person can use,
  remove a person. Everything else stays in Wenlan and the person's own
  terminal, and the reply says where. The box names the team, the person,
  each Space with “can edit” or “can read”, and what they lose on a change
  or removal. Ambiguous names of people or Spaces are refused. A question
  that would be cut is not asked in the box. The box says Wenlan will copy
  the invite link and anyone with it can join until the person is removed.
  After yes, Wenlan copies the link to the person's clipboard. It never
  enters the chat. If copying fails, the reply points to New invite link
  under People in Wenlan. Not offered to team members, web AI tools or an AI tool
  without a question box. The reply then names Wenlan's People screen.
  Check: ask for Amy, decline, close the box or let it time out and check
  that the team stays the same. Say yes and compare the result with the
  question. Change the team while the box is open and check that Wenlan
  asks again. Try the same answer twice, two people with one name, a member
  and a web connection. Check that the link goes only to the clipboard,
  and that a failed copy gives the person a way to get a new link.
  Tests `ux_team_1_*`.
- **UX-SKILL-14** `shipped` When the person explicitly asks for a rule to be
  saved, it counts at once, with no model and no accept. They ask in an AI
  tool on this computer ("save this as a rule: ...", which the tool does with
  `add_rule`) or type `wenlan rules add "<rule>"`; both do the same thing.
  Either way it is the person's own rule. `add_rule` says that a rule saved
  for a Space also goes into `AGENTS.md`, as a project rule, in each
  repository connected to that Space (UX-SKILL-7), unless the Space shares
  its rules with a team, when the team's approved rules go there instead,
  and that rules a team approves come only from the Space's Rules page or a proposal approved
  there.
  The rule is kept as one line on a page named "Rules I saved", one per
  Space and one for every Space, and the person's AI tools are told it from
  then on: `wenlan rules`, `read_space_rules`, and the files of UX-SKILL-6
  and UX-SKILL-8 all follow. Wenlan cannot know who spoke, so every place
  that lists the rule says where it was saved from ("saved from Codex",
  "saved from the terminal") and never "written by you". The tool's name is
  what the tool reported about itself, and "the terminal" means only that
  the `wenlan` command was run with no tool name: Wenlan cannot tell who ran
  it. A tool that calls itself the terminal, you or Wenlan, in English or in
  the app's Chinese words for them (`終端機`, `你`, `文瀾`), is listed as an
  AI tool with that name in quotes. One save is one rule of one line, at
  most 300 characters, and carries the person's own words, which the page's
  history keeps. The rule is a plain sentence: Wenlan refuses one that an AI
  tool's own file would act on instead of read (a word starting with `@`, an
  HTML tag or comment, backticks, a Markdown link, characters that do not
  show or that reorder the text). It is for the Space the tool or the
  terminal is working in; for every Space only when asked in so many words
  (`every_space`, `--every-space`). With no Space and no such ask, an AI
  tool's save becomes a question to the person, whether the rule holds in
  every Space: in the tool's own question box where it has one, else it waits
  as a change to answer. Nothing is saved before their yes. The terminal, and
  a Wenlan whose rules still live on pages, refuse such a save and ask which
  Space it is for. A tool or terminal limited to one Space (`WENLAN_SPACE`) saves and
  removes only there. One tool saves at most ten rules a day, however it
  spells its name, and all of them together at most thirty. Taking a saved
  rule out is one step, `wenlan rules remove <id>` or `remove_rule` with the
  person's words, and the files follow; an AI tool removes only the rules
  saved under its own name, the terminal any saved rule. In the Wenlan app
  the "Rules I saved" pages are listed under Rules; each saved rule shows
  where it was saved from and a Remove that takes it out in one press, with
  no question first. That press is the person's own: it carries no quoted
  words, and the page's history lists it as a rule they removed. Only a save
  counts this way: a line an AI tool adds to that page by an ordinary edit gives no
  rule, a saved line that anyone but the person later changes, a comma
  included, stops being a rule, and rules Wenlan takes from pages go by the
  evidence bar and are told after, with Undo (UX-SKILL-51). The setting and a No do not silence a
  saved rule; `#not-for-ai-tools` on the page does. On a locked page the
  save waits as a card: only accepting that very card makes it count, and
  dismissing it drops the save. A teammate's connection cannot save or
  remove a rule, the page is not sent to the others in a team Space, and
  Wenlan refuses a save or a removal while it listens beyond this computer.
  With personal-rule plans, the immediate saved-rule path carries
  the person's own dictated words only. The rule must be in the words the
  person said, word for word; capital letters are not compared, so a tool
  that starts the sentence with a capital is not refused, and the rule is
  listed as the tool submitted it. The words that only ask for the save and
  end in a colon, such as "also add a rule:", are no part of the rule and may stay
  out, whatever the message asks for before them. The rule is then the last thing
  said, so nothing the person says after it is lost (test
  `ux_skill_14_an_everyday_request_holds_the_rule_it_asks_for`). An AI-proposed personal rule or change
  counts as authored by the person once the person confirms that exact change.
  Record the proposing tool and the person who confirmed it separately.
  Unconfirmed AI text does not become a rule. `add_rule` must not bypass this
  confirmation. The one-line, 300-character, plain-sentence limits still apply
  to a saved rule. After the move, the person's save or removal for every
  Space changes shared rules and goes in rule history. A tool's save or
  removal waits for the person to confirm its personal-rule plan. A
  confirmed preference (UX-CHAT-5) is part of shared rules after the move in
  the same way only when it is the person's own words, typed or matching
  what they said: the person's confirm adds it. Otherwise confirmation
  proposes the rule. An AI tool can't confirm one itself: it asks in its own
  question box (UX-CHAT-33), and where it can't, nothing changes and no second
  thing waits.
  The capture receipt for such a preference, and the refused confirm, say the
  person's yes is still needed and name the terminal step (the person's own
  `wenlan memories confirm <id>` with a typed yes, UX-CHAT-8) as well as the
  Wenlan app, which is never required. A plan an AI tool proposed is
  applied with `wenlan rules review` and `wenlan rules shared apply <plan id>`. `wenlan rules review` shows a plan's expiry as a local time,
  and `wenlan rules status` lists a waiting plan.
  原文：選擇卡（2026-11-17 08:29Z）：人在 AI 工具或用 `wenlan` 明確說「存成規則」時立即算數；規則清單顯示是從哪個工具存的；一步就能移除；AI 自己整理出來的規則仍要人點頭。App 裡的補充（2026-11-17 交辦）：「a rule saved through an AI tool or the terminal to show where it was saved from and be removable in one click」；這段補充的英文字句待 Qi-Xuan 確認。細節待 Qi-Xuan 確認：每次一條、最多 300 字、純文字句子；每個工具每天十條、全部合計三十條；沒有 Space 也沒說每個 Space 就拒絕；鎖定在一個 Space 的連線只能存在那個 Space；工具名稱是工具自己報的，「終端機」只代表指令沒帶工具名稱；AI 工具只能用 `remove_rule` 移除自己存的；鎖定頁面上的卡片被拒絕就不算；團隊成員暫不開放。

- **UX-SKILL-15** `shipped` `wenlan rules adopt --dry-run` reads the
  existing files and links. With the opt-in writer and a running daemon it
  prints the delivered diff and line counts. It can also list the installed
  files offline. Interactive adoption shows the same delivered diff and
  asks the person at their terminal to type `y` or `yes`
  (UX-SKILL-26). A changed plan names the part that changed and needs a
  fresh review. An AI tool may show the preview in chat, wait for an explicit
  yes, and run `wenlan rules adopt --confirm <plan id>` for that exact plan.
  If it changes, the person reviews and approves a fresh preview. No `--yes`
  is offered. Wenlan backs up every destination before writing
  and replaces the adopted links with managed files or folders.
  The skill diff uses pinned rulesync's staged output for each tool.
  If rulesync rejects a skill's frontmatter, or drops or changes a field,
  Wenlan delivers that skill folder byte-for-byte, keeps the copied file and
  directory modes, and says why. Skills with internal symlinks stay unmanaged.
  Unsafe paths and links stay in place with a reason in the plan. Adoption
  stages the files again and checks their bytes against the approved plan before writing.
  When a tool rule file holds text that looks like a key, Wenlan records the
  tool, path and line positions and leaves the file in place. Adoption,
  sync, review and restore keep those values out of previews and backups.
  Wenlan also leaves a skill package in place if one of its files holds
  text that looks like a key, and records the tool and affected file paths.
  If a setup saved by an older version holds such text in a skill's saved
  copy, backup or delivery record, Wenlan stops keeping that skill instead of
  refusing the whole setup. It removes every stored copy of that skill, leaves
  the tool folders untouched and stops syncing them, and tells the person once
  which skills it stopped keeping. Such text in rule text or in any other saved
  path still refuses the setup as before.
  Tests `rulesync_saved_skill_with_a_key_is_dropped_and_the_setup_loads`,
  `rulesync_legacy_rule_and_skill_credentials_leave_the_saved_setup_in_place`,
  `rulesync_leaves_rule_credentials_at_their_original_locations`,
  `rulesync_pullback_refuses_a_rule_edit_with_credentials_before_review`,
  `rulesync_keeps_key_shaped_skill_assets_and_accepts_code_references`,
  and `rulesync_skill_sync_keeps_an_asset_that_newly_contains_a_key`.
  On Windows, the plan lists linked rule files and skill folders as unmanaged.
  On Windows, a replacement keeps the destination's access rules, including
  custom rules. New entries inherit permissions from their folder. A different
  owner from the account running Wenlan, an integrity label or other security
  policy, a protected audit list or a detected explicit audit rule, or a failure
  to preserve permissions leaves the path unmanaged.
  The preview names any Git worktree that contains a delivery destination.
  When installed tools get files that do not exist yet, the preview prints
  one line, `Will also write to: <Tool A>, <Tool B> (N files).`, and leaves
  it out when every target already has its files. Tests
  `rulesync_preview_names_tools_that_get_new_files` and
  `personal_preview_lists_tools_that_get_new_files`.
  At first setup, Wenlan imports a rule source referenced by a tool's rule
  file through a Claude import, a symlink, or a generated header that names
  the source. Each tool keeps its own remaining lines in its Wenlan layer.
  With no reference, each tool's file becomes its own layer. When tools point
  to different sources, each source becomes part of its tool's layer and
  Share can offer their common lines. After import, edits to shared rules
  happen in Wenlan. Setup is the only time Wenlan reads referenced rule
  sources. Those files stay in place. Codex's personal skills use
  `~/.agents/skills`. Wenlan continues to recognize older Codex copies
  in `~/.codex/skills`: Codex reads both folders, so a skill that stands in the
  older one stays there, changes land in it, and no second copy goes beside it.
  Cursor's own skills use `~/.cursor/skills`.
  Tests `rulesync_adoption_without_a_shared_source_keeps_only_the_tool_files`,
  `rulesync_adoption_imports_claude_source_at_arbitrary_path`,
  `rulesync_adoption_imports_codex_symlink_at_arbitrary_path`,
  `ux_skill_53_a_skill_in_codexs_older_folder_gets_no_second_copy`, and
  `ux_skill_26_share_offers_common_lines_from_different_imported_sources`.
  The preview shows which skills track a verified upstream and which
  become plain copies. `wenlan rules review` offers available
  upstream versions for review without changing the master or tool files.
  Codex adoption replaces a generated header with a Wenlan-managed header
  when it recognizes the source. The preview shows the header change.
  With `WENLAN_RULESYNC=1`, adoption also covers the personal folders for
  Gemini CLI, Antigravity, GitHub Copilot CLI, Cursor, OpenCode, and Muse Code.
  The initial plan names the tools it skips because their folders are
  absent. When another tool appears, sync offers it for adoption. The next
  adoption preview shows the added tool's rule overlay and skills. Approval
  adds its files to the existing backup and leaves existing deliveries in place.
  If an addition stops early, sync or restore rolls back that addition and
  keeps earlier tools enrolled. Gemini
  CLI owns the delivery to the legacy Gemini rule path and Antigravity's
  own overlay goes to its config rule path. Cursor receives its personal
  rules at `~/.cursor/rules/wenlan.mdc`, with the exact always-apply header
  Cursor requires. On the next delivery after this change, Wenlan removes an
  old `~/.cursor/AGENTS.md` only when its bytes still equal the last delivery;
  an edited file stays untouched and is reported once. A Cursor rule file
  whose Wenlan header changed is left untouched until that exact header is
  restored. Cursor's automatic loading is still unverified.
  A skill that exceeds 32 MiB total or 2048 files and directories stays
  where it is, unmanaged. The preview states the limit it exceeded.
  An AI session or named agent may run `wenlan rules status`, `wenlan rules
  status --sync`, and the `wenlan rules review` list. Only the person may
  restore or answer a review card; adoption in a session needs a confirmed
  preview. Tests `rules_status_allowed_in_session`,
  `rules_status_sync_allowed_in_session`, `rules_review_list_allowed_in_session`,
  `rules_adopt_in_session_needs_confirmed_plan`,
  `rules_confirmed_adoption_sends_previewed_plan_in_session`,
  `rules_confirmed_adoption_refuses_changed_plan_in_session`,
  `rulesync_ai_adoption_requires_the_current_confirmed_plan`,
  `rulesync_confirmed_adoption_writes_previewed_files_and_links`,
  `rules_restore_refused_in_session`, and `rules_review_answer_refused_in_session`.
  `wenlan rules restore` asks the person again and uses that backup to
  restore the original bytes and link targets. A rule file keeps the
  original text followed by rules added in that tool, in their authored
  order. When someone shared a rule from one tool, it stays in the tool
  where they wrote it. Copies sent only by Wenlan are removed. Bringing
  in the setup again reads the retained rules from the tool files.
  Restore leaves a file in place with a reason if it cannot separate the
  original text and later edits safely, and then puts no other file back
  either. The backup stays available for review.
  A rule file where the person changed or removed a line from before Wenlan
  stays as it is while every other file goes back. Restore names it, shows its
  saved original and keeps a copy of that original. Bringing in the setup again
  reads that tool's rules from the file. When Wenlan also holds newer rules for
  that tool, Bring in is refused until the person settles the two, and the app
  and the terminal show that reason.
  Restore keeps the backup when an unreviewed spelling differs at any point
  in the path or when a needed parent disappeared outside an approved change.
  On Windows, restore keeps the backup when it cannot verify its recorded owner
  or preserve the permissions of the destination it would have to replace.
  原文（2026-11-22）：「有 CLI，那你就能幫我執行，只在 AI 也要能支援」
  原文：「我希望能把現有電腦上的一套改成用 wenlan 這套，目標就是減少摩擦和增加開發體驗，包含技能等等這些」（2026-11-20 08:11Z）。英譯待 Qi-Xuan 確認："I want to switch the setup on my current computer to Wenlan's system to reduce friction and improve the development experience, including skills."
  Tests `ux_skill_15_rulesync_adopt_and_restore_exact_bytes_and_links`, `codex_delivery_reports_its_link_and_managed_state`, `personal_rules_dry_run_labels_skill_sources`, `adopted_skill_updates_share_the_registry_check_without_applying`, `personal_rules_dry_run_previews_the_generated_codex_header_change`, `adoption_replaces_the_codex_header_and_restore_keeps_the_script`, `personal_rules_dry_run_leaves_an_oversized_skill_unmanaged`, `personal_rules_dry_run_names_git_destinations_and_plans_codex_link_replacement`, `rulesync_share_writes_codex_and_cursor_skills_at_their_native_paths`, `rulesync_more_personal_targets_round_trip_with_pinned_binary`, `rulesync_adds_cursor_to_the_existing_adoption_and_restores_every_tool`, `cursor_body_edits_are_promoted_but_header_edits_are_refused` and `cursor_legacy_file_migration_requires_receipt_equality`.
  Tests `rulesync_restore_keeps_accepted_tool_only_lines_in_byte_order`,
  `rulesync_restore_leaves_a_settled_rewrite_of_an_original_rule`,
  `rulesync_restore_leaves_a_rewritten_shared_rule_without_an_original`,
  `rulesync_restore_leaves_a_file_and_bringing_in_takes_only_the_team_part`,
  `rulesync_restore_then_adopt_keeps_the_rule_tool_only`,
  `a_rule_saved_after_restore_never_replaces_a_file_restore_left`,
  `rulesync_restore_rechecks_rule_additions_on_retry`, and
  `rulesync_restore_keeps_a_shared_addition_only_in_its_donor`.

- **UX-SKILL-16** `shipped` `save_skill` in a local AI tool proposes the
  skill's text and files; a plain text change to a skill the person already
  holds or a plain new text-only skill goes on by itself and every other save stays a proposal
  (UX-SKILL-50). `wenlan skills save` saves the source directly when
  the person runs it. Wenlan offers delivery to enrolled tools for review.
  Wenlan also detects a new or edited skill
  in a tool's folder. A plain new
  skill goes to every tool by itself, with Undo (UX-SKILL-42); one that cannot be shared
  safely stays in its tool, and its tile says why; a different skill under a name already
  in use waits for the person. A plain edit goes to the other tools with Undo
  (UX-SKILL-45); any other edit waits for the person too. What waits is offered for
  the current tool or all supported tools. The person's terminal shows the complete proposal and
  asks for typed `y` or `yes` before accepting it. The review for an edited skill
  shows the changed files and lists the removed files. A changed adopted
  file that is too large to preview shows its size and SHA-256 before and
  after the edit. Existing invisible characters on unchanged lines appear
  as code points in the preview. Newly introduced invisible characters
  and bidirectional controls are refused. Only accepted source files
  are eligible for delivery.
  Before approval, the review lists each file or directory the chosen scope
  will create, change, or remove. It also names any saved tool versions the
  shared version will replace. Content edits keep each existing file's
  permissions. The review shows any planned permission change per destination.
  If a destination is blocked or the delivery
  plan changes before confirmation, Wenlan asks for a fresh review. A tool
  enrolled later gets its own delivery proposal for a previously reviewed
  shared skill. On a case-insensitive volume, a case-only rename is shown
  with both spellings. Restoring the setup brings back the original spelling.
  On the Skills page (UX-SKILL-42) a new skill found in a tool's folder is
  answered on its row in one tap (UX-SKILL-25), so the row says before its
  buttons what Use in all tools changes: one line names the tools it reaches,
  one line names each tool's own saved version it replaces ("Replaces
  Cursor’s own version of Ship") or copies it removes, and one line says when
  a file's permissions change; See changes shows the skill's own text,
  readable, without diff marks or its front matter (a changed file shows its
  lines). The answers read "Use in all tools", "Claude Code only" and "Leave
  it out"; Leave it out says that the tool keeps its copy. Until that is
  known the answers stay off ("Checking what this changes…"); if it can't be
  read, Use in all tools stays off and the other answers still work. If a
  tool's skills folder can't be written, Use in all tools stays off and the
  row names that tool ("Use in all tools is off: Wenlan can’t write to
  Cursor’s skills folder."). "Claude Code only" answers in one tap only when
  it writes nothing; otherwise the row lists the files it changes ("This also
  changes:") and asks once more. An answer refused because the skill or what
  it writes changed since the row showed it says "This changed. Check it
  again." and checks again; any other answer on the page also checks again.
  Tests `rulesync_skill_agent_proposal_survives_reopen_and_requires_review`,
  `ux_skill_16_review_needs_one_scope_and_has_no_confirmation_flag` and
  `UX-SKILL-16, UX-SKILL-25: a new skill says what Use in all tools changes before its buttons, then answers in one tap`.

- **UX-SKILL-17** `shipped` With `WENLAN_RULESYNC=1`, `wenlan rules adopt`
  previews existing personal MCP servers, hooks and permissions in the tools'
  default home directories. The person types `yes` to import the listed entries
  into the local settings source. Refused entries stay in their own tool; the
  adoption preview and the adopt, share and person sync outputs show at most
  one summary line with their total. JSON reports counts per tool. Review,
  restore and status do not print this summary. A kept entry alone does not
  block a file or make a tool need review. The preview explains skipped files.
  It keeps supported native environment references, also
  under names such as `API_KEY` or `Authorization`, because the entry then
  holds only the variable's name. It checks commands and arguments, and skips
  credential options and literal values in environment and header maps. A
  header may hold a plain literal only when it is `Accept`, `Content-Type`
  or `User-Agent` holding media-type or product text, or an
  `X-<name>-Source` label. A server started with `npx`,
  `bunx`, `uvx` or `pnpm dlx` may name one package; any other plain word in
  its arguments skips the entry. An `oauth` block may hold only a client id,
  a callback port and scopes; a client secret skips the entry. Wenlan's own
  server entry, which `wenlan mcp connect` writes into each tool, is neither
  managed nor reported as skipped, and it does not stop the file from being
  written. An entry counts as free of keys only when every value matches a
  named public pattern; anything else may hold a key and stays. Every string
  in an entry, and every name the person chose, is checked for parts that
  look like a key: a known key prefix (such as `ghp_`, `sk-ant-`, `glpat-`,
  `npm_` or `xoxb-`), a Slack webhook path, 16 or more hex characters (a
  UUID too), 16 or more letters and digits that include a digit, or 20 or
  more letters in mixed case that do not split into camelCase words
  (`skipDangerousModePermissionPrompt` is a name; a run of capitals and
  single lowercase letters is not). Web addresses are checked part by
  part (host, path, `;name=value`), and so are arguments, headers,
  permission rules, Codex rule patterns (each word and the whole command)
  and justifications, Gemini policy prefixes, hooks and environment values.
  Setting names the catalog itself declares, such as Copilot's
  `defaultPermissionMode`, are fixed spellings and skip this check. A name
  the person chose (a server, a setting key) names a thing, not a value, so
  it gets only the key-looking check: a server named `github-auth` or the
  setting `apiKeyHelper` passes. One list of credential words marks a name
  as credential-like, matched as whole words after splitting the name at
  `_ - . :`, camelCase and digit boundaries: password, passwd, pass, pwd,
  pw, pin, otp, totp, mfa, cvc, cvv, puk, ssn, secret, token, key, apikey,
  auth, authorization, cred, credential, cookie, session, session id and
  account number, and `code` after auth, access, backup, door,
  verification, otp, pin or recovery (`DOOR_CODE`, `authCode`). One word
  also counts when it joins two of them (`authtoken`) or ends in password,
  passwd, secret, token, credential or apikey (`PGPASSWORD`). So `author`,
  `spinner`, `bypass`, `keyboard`, `tokenizer` and `EXIT_CODE` name no
  credential, and `DB_PASS` does. A value under a credential-like name may
  only be an on/off value, an environment reference, a path (as
  `apiKeyHelper` holds) or a number under a measure such as `_TOKENS`.
  A credential word followed within three words by a value skips the text;
  a lowercase word, a path or a flag after it is not a value, so
  `gh auth status` and `npm run auth:test` pass. In a command (a permission
  rule, hook, status line or Codex rule), one dash and up to four letters
  (`-la`, `-rf`, `-xzf`) are switches; a longer cluster or one with a digit
  or other character (`-phunter2`) skips the entry. A credential option
  takes no value but a `$VAR` reference: a long flag with a credential word
  (`--pass`, `--pin`, `--otp`, `--token`, `--auth`, `--key`, `--secret`,
  `--password`, but not `--session` or `--author`), `-u` or `--user` with a
  `user:password` value, and a named program's password flag: `mysql` or
  `mariadb -p`, `sshpass -p`, `redis-cli -a`, `openssl -k` or `-pass`, and
  `zip` or `7z -P|-p`. Such a flag with no value (`--passWithNoTests`) is
  fine. After any other flag, the value must be a path, a `$VAR`
  reference, or text whose words are each letters only, a version such as
  `v2`, or a number of up to six digits (`HEAD`, `f.tgz`, `4096`); letters
  and digits mixed in one word, as in `hunter2`, skip the entry. `-u value`
  and `-H value` stay refused by the older header and user patterns.
  `NAME=value` before a command is allowed only when the value is a `$VAR`
  reference, or the name holds no credential word and the value does not
  look like a key. A hook or status line command may use plain flags, and a
  flag may take a value only when it is `--agent`, `--agent-name`,
  `--tool`, `--tool-profile`, `--format`, `--space` or `--session`. Every
  other word must be a path, a lowercase word without digits, or a number of
  up to four digits that does not follow a credential word, `lock`, `unlock`
  or `code`. Some passwords cannot be told apart from ordinary text, so
  these pass the check and are shared only because the person approves the
  plain words the preview lists: a password made only of lowercase letters
  in a command (`notify hunter`, `fixture -e hunter`), a password shaped
  like a package name after a launcher (`npx -y hunter2`), and a short
  credential word inside a single-word name (`MYPIN`). A Codex field that
  names an environment variable (`bearer_token_env_var`, `env_vars`,
  `env_key`, `env_http_headers` values) must hold an uppercase name such as
  `OPENAI_API_KEY` that does not look like a key.
  Gemini's sign-in method (`security.auth.selectedType`) is not a credential.
  In Claude Code's `env`, a value under an ordinary name is plain when it is
  a number, an on/off value or text that does not look like a key, such as
  `ANTHROPIC_MODEL: "claude-opus"`. Under a credential-like name, only a
  number is plain, and only when its name ends in `_TOKENS`, `_LIMIT`,
  `_TIMEOUT`, `_MS`, `_SECONDS`, `_PORT`, `_SIZE`, `_COUNT` or `_RETRIES`
  and token is its only credential word (`API_SECRET_MS` is not plain).
  `NODE_OPTIONS: "--max-old-space-size=4096"` and `EXIT_CODE: "0"` are
  plain.
  A file containing possible credentials
  can supply safe entries but cannot be written or backed up by personal sync.
  The backup check reads the raw file as well: a key-looking part anywhere,
  a value under a credential-like name, or a credential word followed by a
  value in a comment or text keeps the whole file out of backups.
  Wenlan neither resolves references nor executes hooks or servers.
  Wenlan reads Codex hooks from both native files and requires evidence of
  the OpenCode config generation before using that file. Hard-linked settings
  files stay unmanaged. `wenlan rules sync` keeps native line endings and
  file permissions when adding or updating approved entries. A same-name
  conflict blocks that entry and gives a reason. New entries wait for adoption.
  An interrupted addition leaves the earlier tools enrolled.
  A hand edit to a managed entry waits in To review and `wenlan rules review`
  without a sync. The person keeps it in the originating tool, shares it
  with the enrolled tools listed in the proposal, or answers No to put the
  managed entry back. Plain MCP definitions and
  compatible session-start command hooks can travel. Permission entries and
  hooks that decide approvals stay local. Changes to an ordered permission
  policy appear for review. No leaves permission entries and their order
  in place. An accepted deletion settles that entry's receipt. Restore uses
  the shared writer and the recorded fragments to undo managed changes while
  keeping independent edits. If a recorded fragment overlaps a newer edit,
  restore retains the backup for review.
  Bring in also previews MCP servers, hooks and permissions from the local
  rulesync source in Wenlan's rulesync data. One confirmation covers the whole
  adoption plan. Later staged changes appear in To review and need approval.
  Existing entries are kept. Conflicts, credentials in the source, symlinks and
  changed destinations stop the apply. Team and project settings stay outside
  personal sync.
  Tests `personal_rules_dry_run_previews_safe_settings_only_with_the_flag`,
  `personal_rules_setup_requires_interactive_confirmation`,
  `rulesync_personal_settings_use_home_paths_on_macos_linux_windows`,
  `rulesync_personal_settings_keep_jsonc_and_toml_siblings_byte_stable`,
  `rulesync_personal_settings_read_codex_and_gemini_permissions_without_writing`,
  `rulesync_personal_settings_accept_only_native_credential_references`,
  `rulesync_personal_settings_keep_public_oauth_fields_and_refuse_a_client_secret`,
  `rulesync_personal_settings_recognize_wenlan_own_server_without_sharing_it`,
  `rulesync_personal_settings_keep_a_public_header_label_and_refuse_other_literals`,
  `rulesync_personal_settings_keep_one_package_after_a_launcher_and_refuse_other_words`,
  `rulesync_personal_settings_file_check_skips_wenlan_own_server_only`,
  `rulesync_personal_settings_gemini_sign_in_method_is_not_a_credential`,
  `rulesync_personal_settings_claude_plain_number_and_switch_settings_are_not_credentials`,
  `rulesync_personal_settings_flag_values_are_checked_by_shape`,
  `rulesync_personal_settings_hook_and_status_line_admit_plain_words_only`,
  `rulesync_personal_settings_codex_variable_fields_hold_only_usual_names`,
  `rulesync_personal_settings_wenlan_own_server_needs_a_plain_program`,
  `rulesync_personal_settings_review_inputs_are_refused`,
  `rulesync_personal_settings_approved_public_settings_pass`,
  `rulesync_personal_settings_everyday_settings_pass`,
  `rulesync_personal_settings_native_references_are_backup_safe_but_comments_are_checked`,
  `rulesync_personal_settings_adopt_review_merge_and_restore`,
  `rulesync_personal_settings_rejects_literals_in_sources_journal_and_pullback`,
  `rulesync_personal_settings_summarizes_refused_hooks_and_permissions_without_review`,
  `rulesync_report_summarizes_kept_in_place_entries_once_when_enabled`,
  `rulesync_personal_settings_review_preserves_native_approval_and_mode`,
  `rulesync_personal_settings_restore_owns_only_recorded_entries`,
  `rulesync_personal_settings_journal_keeps_the_prior_setup_recoverable`,
  `rulesync_personal_settings_uses_native_opencode_and_inline_codex_shapes`,
  `rulesync_personal_settings_blocks_only_the_conflicting_entry_and_retries`,
  `rulesync_personal_settings_stays_home_scoped_and_offers_new_entries`,
  `rulesync_settings_changes_wait_in_to_review_without_sync` and
  `ux_skill_17_rulesync_settings_merges_servers_and_only_previews_staged_additions`
  and `UX-SKILL-22`.

- **UX-SKILL-18** `shipped` With `WENLAN_RULESYNC=1`, the personal
  adoption plan includes existing slash commands and subagents at their
  native tool paths. Wenlan keeps every field and uses the original bytes
  when pinned rulesync changes a file. The plan explains byte copies and
  unsafe paths that stay unmanaged. Sync offers additional files and
  tools for adoption into the existing backup.
  Only ASCII file and directory names qualify. The plan explains skipped
  names, including aliases of a recorded path. It keeps Unix files and
  directories with extended ACLs or ACL extended attributes unmanaged.
  On macOS this also covers access controls attached to a symlink itself.
  On Windows, replacements follow the permission-preservation rules in
  UX-SKILL-15. Wenlan stages new personal files beside their destination
  so they inherit access rules from the destination folder.
  A hand edit or removal appears in `wenlan rules review`.
  The person can keep it in the originating tool or share it with enrolled
  tools that read the same format. Commands and subagents that were already
  there before adoption reach the other tools through `wenlan rules share`
  (UX-SKILL-26). Any `$` or `!` in a command keeps it in
  its own tool because the characters can introduce argument expansion or
  shell execution. Tool-specific fields and Codex TOML subagents can also
  keep a file in its own tool.
  Wenlan skips an alias of a recorded destination, including after deletion.
  A separate version or pending edit needs its own decision. Before asking
  for confirmation, `wenlan rules review`
  shows the selected source, each file or directory to create, replace or
  remove with its permissions, and why each other enrolled tool is skipped.
  It spells out when an all-tools review only affects the source tool.
  Restore uses the original bytes, modes, and link targets and removes empty
  directories created for delivery. A native skill, command, or subagent that
  exists only in one tool stays there. A retry compares already-restored originals
  with the backup and retains it if anything differs. If an interrupted deletion
  displaced a file with changed bytes, permissions, or links, recovery reports a
  conflict and puts the file back when the destination is vacant. The plan reports
  that the eight tools have no global ignore destination.
  Tests `ux_skill_18_personal_rules_dry_run_lists_commands_and_agents_only_with_the_flag`,
  `rulesync_personal_commands_and_subagents_round_trip_through_review`,
  `rulesync_personal_files_offer_new_sources_without_restoring`,
  `rulesync_personal_file_sharing_protects_other_versions_and_stale_decisions`,
  `rulesync_personal_file_links_and_directory_modes_restore_exactly` and
  `rulesync_personal_files_use_pinned_rendering_and_byte_copies`,
  `rulesync_review_displays_the_selected_plan_before_asking_for_yes` and the
  `rulesync_round4_` and `rulesync_round5_` regression groups.

- **UX-SKILL-19** `shipped` When local rules setup is enabled, the Rules and
  Skills pages have no tabs. The Rules page header reads Rules · New · "⋯".
  Under the title one line shows the logos of the tools that use the rules,
  "Used by 8 tools", and a pill "N need you" whose N is exactly the number of
  rows in the one list under it (UX-SKILL-25); with nothing waiting the pill
  and the list are gone and the line reads only "Used by 8 tools". Pressing
  the line shows each tool's chip and the last background check. The line
  counts only managed tools. On Skills, the Shared count comes from the
  daemon's readback of skills present in every managed tool; withheld or
  failed deliveries do not count. A tool that needs the person is no row of its
  own: its waiting change is a row of the list, and a tool with no card to
  answer gets a row only when its rules file is held as it is (a link, a key,
  unreadable), with the reason and its one step. A tool not managed yet is no
  row: Bring in sits in the "⋯" beside New, with Restore. A tool that
  keeps its own version needs nothing and keeps its line under the list
  (UX-SKILL-37). On the Rules page Sync now appears while the daemon says a
  sync is needed for a reason a sync can fix (shared rules not yet delivered
  to a file nobody needs to answer for, a failed write, pending or staged
  changes, or a tool edit with no card) and some tool that is neither held nor
  waiting for an answer can take the write. A held file (a linked file can
  stay so for good) or a review waiting for the person (a tool's card, a
  scope or shared-rule proposal, a skill review, a settings change) alone
  never shows it; its own row says what to do. The line Wenlan leaves after it
  added or took out rules by itself (UX-SKILL-51) sits above the list as one
  quiet line with Undo: it is not a row and is not counted in the pill.
  Several changes by the same tool fold into one line, such as
  "Codex changed your rules 5 times", which opens a list with an Undo for each change.
  Under the list, one tile grid
  shows shared rule groups in file order, then each tool's own rules,
  read-when-needed items, Space rules pages and other rules pages. Tiles show
  a plain-text preview, rule count when nonzero, and a chip saying where the
  rules apply: a shared tile (every tool, every Space) carries no chip,
  as shared is the normal case and only exceptions are marked; the Space's
  name for a rules page of one Space (the Space the page list reads from the
  page). A rules page with no Space carries the tag Page and no chip, and sits
  under the Pages filter. A tile
  whose rules only some tools get shows those tools' logos (a tool with no
  logo by its name), with "Only in Claude Code" on hover and in the tile's
  accessible name, and a Read when needed tile keeps those words and shows the
  logos beside them ("when we say only in, can it just be icon rather than
  text?" 2026-12-09).
  Filter chips show "All", which the page opens on, "Shared", "Only some
  tools" (the tool tiles and the read-when-needed items for some tools; shown
  when there is one), "Pages" (rules pages in no Space, shown when there is
  one) and each Space with at least one rule of its own, with rule counts, so
  the chips after All always add up to All. While the chosen Space has no
  rules of its own, the filter shows All. A "Tools" chip opens a second row
  with All tools and each managed tool with tile counts, and the chips behave
  as on the Skills page (UX-SKILL-42), including the line shown when they
  leave no tile. A search box above the chips
  narrows the tiles as the person types, by a tile's title, its tag and the
  rules inside it, the same way as on the Skills page (UX-SKILL-42), and a tile
  found by a rule inside it shows that rule; when
  nothing fits the page says "No rule matches “<words>”." with a Clear search button beside it. Shared and unrestricted
  read-when-needed tiles appear for every tool; restricted items appear only
  for their tools, and Space and page tiles appear only under All. A store
  tile opens its rules as a tab, the way a doc opens: in the tab strip, taking the
  content area, with the same Back, Forward, close and Recent as a doc, laid out as a
  doc page (the name as the title, where the rules apply in
  words: the quiet "Shared" chip, the Space's name, or "Only in Claude Code" in
  place of the logos, and a Read when needed tile keeps its tag with the tools named in it; the rules read as Markdown).
  There is no panel beside the list and no row that opens inside it. Back
  returns to the list with its filter, search and place as they were. A tab
  whose rule is no longer there says so in one line, with a way back to
  the list, never a blank tab. A Space or page
  tile opens its page. ("no panel at all", 2026-12-09, after "I want not just a dropdown when click in...") The header, the chips and each tile count rules,
  never tiles, and agree (UX-SKILL-55). A rule is a list item:
  "-", "*" or "+" bullets or numbered lines. Only a group with no text at
  all (an empty General) is left out, so prose with no list item still shows.
  A group whose whole text is one short label with no rule ("PR proof") is no
  tile: it joins the group after it, or before it when it is last; a text of
  nothing but such a line keeps it as its tile. Tiles in a
  row keep one height with their chips right under the text, not at the foot.
  Skills never show on the Rules page,
  and neither does anything waiting on a skill (a new skill, a tool's edit of
  a skill, command or agent, a new version): they are rows on Skills
  (UX-SKILL-42); a tool's edit of a rules file stays on Rules. When an
  answer waiting on Skills holds back a rules change (the plan skips a tool
  until its new skill is answered), Rules says so in one line under the list,
  "Waiting on 1 skill answer · Open Skills", instead of a skip line. A tool
  mark whose only waiting items are skill items says so ("Claude Code waits
  on a skill answer. Open Skills") and opens Skills. The
  overview has no per-rule source yet, so an open group shows its rules
  without "from <page>" under each (UX-SKILL-11 still applies on a rules page).
  Reading the page makes no tool changes. An amber exclamation mark on a tool
  that needs review opens that tool's row on Rules. Turning setup off
  hides the setup controls and cards. Busy is never empty: when the daemon
  says Wenlan is busy, a list or total already on screen stays; before the
  first answer one line reads "Wenlan is busy. Trying again…" while the page
  tries again with growing waits, and no pill, list or "No rules yet" shows.
  Loading is never empty either: until the first status read and the rules
  read answer, a quiet "Loading rules…" line stands in for them, and "No
  rules yet" shows only once the reads have answered with nothing.
  The tries stop after about two minutes, and the line then reads "Wenlan is
  still busy. Try again in a minute." with Try again. Only busy keeps what is
  on screen: any other failed refresh shows its error with Try again even
  when older data is shown, the review list's old rows go, and a failed
  status refresh ("Couldn’t refresh. This may be out of date.") takes away
  the pill and Sync now. A busy read of the Spaces marks only the Spaces row
  as loading; the other rows show, and the pill counts only rows that can be
  answered. An answer that meets busy says "Wenlan is busy, so nothing
  changed. Try again in a minute." and leaves its row in place.
  Qi-Xuan chose Build it on the revised Rules page sketch, 2026-12-02 06:08Z.
  The owner on tool-specific rules: "my goal is to not having tool specific skill/rule/plugin as much as possible. Make tool-specific only if needed and sufficiently justified" (2026-12-09).
- **UX-SKILL-20** `shipped` A rule-line scope card says once that the edit already
  applies in its tool. It offers Use in all tools first and Keep in that tool
  only second; Use in all tools is left out when it would share the tool's
  own lines or empty the shared rules. A card whose edit drops or changes a
  shared line also offers Put the shared rules back (UX-SKILL-37). A conflict
  card offers the same choices in the same order, followed by No. It says
  “No puts <tool> back to the earlier version” (“選「不要」，<tool> 改回原本的版本”),
  naming every affected tool when edits compete. The terminal calls that
  answer `revert`. The app previews the selected choice and asks for
  confirmation.
  Tool-only edits with a known overlay skip this card, and so does a plain
  list line added to a tool's own rules file: it goes to every tool with Undo
  (UX-SKILL-10). Anything else (a deletion, an edit to a shared line, a line of
  prose, a heading, a code block, a file that holds a key, a tool set up alone,
  a conflict) still raises the card.
  An open scope card does not stop a personal rule change: the plan keeps
  that tool's edit, every tool gets the change, and the card stays open with
  both choices. A change to the same lines is refused and names the card; a
  file edited again since Wenlan last saw it still holds back that tool;
  restoring the setup still waits for the card. After Keep in that tool only
  on an edit that drops or changes a shared line, that tool keeps its own
  version of its rule file (UX-SKILL-37). A change to that tool's own layer is
  refused with the step that frees it: only the person, never an AI tool, can
  use the shared rules again in that tool; restoring a version from history
  applies to every other tool and leaves that tool as it is. An AI that proposes
  a change gets these reasons as written, plus "No rule change was applied."
  unless the reason already ends "nothing changed.", never a generic failure.
  Tests `rulesync_conflict_review_refuses_dismiss_and_suggests_revert`,
  `a_scope_card_kept_in_codex_leaves_its_file_and_never_blocks_the_others`,
  `a_fixed_rule_state_refusal_reaches_the_ai_and_free_text_does_not`,
  `an_open_tool_edit_card_does_not_block_a_rule_change_and_stays_answerable`,
  `a_rule_change_touching_the_line_an_open_card_edited_names_the_card`,
  `a_newer_hand_edit_after_an_open_card_still_leaves_that_tool_alone`,
  `restoring_the_setup_still_waits_for_an_open_tool_edit_card`,
  `after_sharing_an_open_card_the_next_rule_change_needs_no_card`,
  `ux_skill_37_a_scope_card_that_leaves_the_shared_rules_can_put_them_back`,
  `ux_skill_37_a_history_restore_leaves_a_kept_tool_and_restores_the_rest`,
  `rulesync_review_lists_only_applicable_rule_answers`, and
  `rulesync_scope_dismiss_matches_tool_only_through_watch_delivery`.
- **UX-SKILL-21** `shipped` An available adopted skill update is a line of
  the new-versions row on the Skills page (UX-SKILL-42), never a badge on the
  skill's own line. Finding a release keeps the adopted version in place.
  Skip applies to that release, and Update is UX-SKILL-41.
- **UX-SKILL-22** `shipped` Bring in appears before adoption and opens the
  daemon’s plan with affected tools, counts, reasons for skipped items,
  and settings changes. On the Rules page it is there from the start, also
  while tool sync is still off: only the person’s yes to that plan turns tool
  sync on, and a refused one leaves it off. A first one that stops partway keeps
  it on, so Restore can put the files back. While its button is
  grey, a line says what Wenlan is doing.
  原文：選擇卡「Yes, show it straight away」（2026-12-22 17:08Z，問：規則頁一開始就放「搬進來」，按下預覽的確認才打開規則）。 For each referenced rule file Wenlan finds, the preview
  names the file and says it will stay in place after import. Approval binds
  the entire plan. Restore asks again and says that edits made since then stay
  where they are (as built, proposed by the agents, not yet confirmed by Qi-Xuan).
- **UX-SKILL-23** `shipped` Rules setup renders daemon messages from
  localized codes. A missing or unknown code shows a generic message.
  Cards, previews, adoption details and feedback hide paths and file names
  in labels, except for Exact in review-row See changes. Rules use the tool name alone and omit the label when the card title
  already names the tool. Skills, commands and subagents add the item name to
  the tool or shared setup label. Outside review-row See changes, previews show removed
  and added lines with a minus or plus and a red or green tint, and mask
  paths in the changed text, except that the Bring in preview shows a Markdown file's name and the rule's Wenlan path (UX-SKILL-29). Localized notes explain other changes. The
  final newline note appears only for a newline-only change.
- **UX-SKILL-24** `shipped` The daemon checks every two minutes and the open
  Rules view refreshes Status and To review. The round skips a held setup lock.
  It notices tool edits before attempting delivery. An interrupted stage stops
  all tool writes in that round. An open tool review or blocking skill proposal stops
  the normal delivery; a plain edit of a rule,
  skill, command or subagent still goes to the other tools, with Undo (UX-SKILL-10,
  UX-SKILL-44, UX-SKILL-45). Changed receipts surface for review. A clear round delivers approved
  content through the same writer as Sync now.
  Sync and the background check deliver the rules saved in Wenlan. For a
  setup that previously followed an external source, the next sync keeps the
  saved rules and tool files as they are. Status says once that shared rules
  are now edited in Wenlan.
  Tests `rulesync_watch_delivery_open_card`, `rulesync_watch_delivery_busy_lock`,
  `rulesync_watch_delivery_receipt_mismatch`, `rulesync_watch_delivery_positive`,
  `ux_skill_24_sync_and_watch_ignore_changes_to_the_imported_rules_file`, and
  `ux_skill_24_legacy_source_followers_keep_their_rules_and_get_one_status_notice`.

- **UX-SKILL-25** `shipped` Local rules setup uses the same action names in
  the app, CLI help and command hints: Bring in, Status, To review and Restore
  (搬進來、狀態、待確認、還原 in Traditional Chinese and 搬进来、状态、待确认、还原
  in Simplified Chinese). The CLI verbs are `wenlan rules adopt`,
  `wenlan rules status`, `wenlan rules review` and `wenlan rules restore`. In
  the app, Bring in is a button only before the first adoption; afterwards
  it sits with Restore in a "⋯" menu, and Bring in shows there only while a
  tool is not managed. Status is the line under the title (UX-SKILL-19).
  On the Rules page what waits is one list with no heading of its own, and
  its count is the pill on the status line, equal to its rows. Each row can
  be decided at a glance: its title says what yes does, one short line under
  it gives the outcome or where it came from, and its buttons sit in one
  tidy row under the text. When the answer needs no reading, the answer
  buttons are on the row itself; otherwise the exact text stays behind the
  row's button. Names are shown as people write them ("Harness retro", "PR
  proof"), from a rule's When line or title rather than its file name. At
  400px wide no English line wraps: a tool list too long for the row
  shortens to "Claude Code, Codex and 5 more".
  One row per thing to answer, one open at a time, opening in place: a plan
  an AI tool proposed ("An AI tool suggests 1 change to your shared rules", with no
  tool brand · Apply · See changes · No, the order of every ask, UX-SKILL-55): closed, one line names the tools it updates ("Updates Claude
  Code, Codex, …"), short lines say what it changes, such as "Changes 3
  groups of the rules every tool gets", one line per "Also does" step and
  one line per reason for the tools it skips; See changes defaults to readable
  plain text, grouped into additions, removals and changes. A remembered
  Plain / Exact switch applies to the whole opened area; Exact shows each file
  under its tool and base file name, with home paths shortened. Plain omits
  front matter, headings, markup and paths, and shows description changes as
  a sentence; a one-line description keeps the paths written in it, home as "~". A long changed line shows only its changed words in
  place, the old ones struck through, with the unchanged words far from them
  left out; a table row reads as its cells, an empty cell as a dash, a pipe inside code kept. An opened
  card reads on the page, not in a box that scrolls inside it. If no readable text remains, localized notes explain the change.
  See changes also shows the
  text, each part under where it goes ("Shared rules", "Claude Code only",
  "Read when needed", with each read-when-needed rule named once by its short
  name, "Add “UI verification”", and its When line under it, at most two
  lines), and Apply
  takes the steps too, so the card of a removed file a step puts back folds
  into the plan's row and is not listed twice, while another removed file of
  that tool keeps its own row. A deleted rules file reads the same as the
  plan step that would put it back ("Put back Muse Code’s missing rules
  file", "If you leave it, Muse Code gets no rules.") and is answered on its
  row: Put it back or Leave it. A new skill found in a tool ("New skill:
  Ship") shows the first sentence of what it says it does, then what Use in
  all tools changes (UX-SKILL-16) and a See changes link, then Use in all
  tools, Claude Code only and Leave it out in one row (a tool name too long
  for that row reads "This tool only"). A tool's edit of a command or
  subagent keeps its Review, preview and confirm (UX-SKILL-20), as does a tool's edit of a skill on Skills
  ("Claude Code changed the skill Harness retro", "Use it in all tools, keep
  it in Claude Code only, or undo it."); a settings change opens with Review,
  and its answer is then the one tap. All Spaces with
  rules from pages are one plain card ("New rules from your pages", "Design
  and Reading have 4 new rules. Rules apply only in their own Space unless
  tagged Every Space." · Accept all · Go through them · No, UX-SKILL-55). Go
  through them opens every Space ("writing · 18 rules") with all its rules
  shown and Accept or Skip only; Accept all runs that Space's Accept for each
  listed Space and is the person's own yes for every Space shown; No leaves
  them all out. A plan's parts say what each
  part changes in counts ("Shared rules: 3 updated", "Claude Code and Codex
  only: 2 updated", "Read when needed: 4 added"). Wenlan moves the rules of pages by
  itself (UX-SKILL-52); a "Move N rules" row shows only until that has happened. Where a plan has "Also does" steps, the row lists them
  ("Puts back Codex’s missing rules file") and the card of a removed file a
  step puts back folds into it, listed once. It
  is listed unless a tool blocks it outright: a tool that needs review first
  is skipped and the others still get the rules, so the row stays and says
  in one line per reason who is skipped, the same way the plan does. A tool
  skipped until a row of the list is answered is said once, on that row
  ("Rule changes skip Muse Code until you answer this."), not on each change
  it holds back; a file held another way says how ("Skips Cursor: its rules
  file links elsewhere."). Its
  why line says where the rules come from ("From your pages and accepted
  Space rules."), so accepting Spaces can raise its count. An answer that
  went through takes its row off the list at once (with any card it answers
  too), then the list, the status and the rules are read again; an answered
  skill proposal is not checked again. With saved rules that can't be read, the list still shows
  what doesn't need them, such as the Spaces row. With nothing waiting,
  nothing shows. The Skills page has the same one list for its own rows,
  with no status line, pill or banner (UX-SKILL-42).
  Qi-Xuan chose Build it on the revised Rules page sketch, 2026-12-02 06:08Z;
  the row titles, buttons on rows and 400px fit follow the first-time-user
  review of the shots, 2026-12-02.
  Tests `UX-SKILL-25: names and orders the setup actions` and
  `ux_skill_25_rulesync_action_hints_parse_with_the_real_cli`.

- **UX-SKILL-26** `shipped` After adoption, `wenlan rules share` offers rule
  lines, skills, commands, subagents and MCP servers a person already had in
  one tool to every managed tool that supports that kind. Sharing keeps
  existing skills, commands and subagents intact, including different items
  with the same name. Portable overlay lines move to the end of the shared
  rules and leave each overlay that held them. Each distinct line is offered
  once, and lines already shared are left in place. The preview reads the
  current reviewed rule files. Each tool keeps its tool-specific lines,
  legacy Claude imports with recorded origins, and sections under a local
  heading or lead-in.
  The short preview shows each moving line, shortened when needed to fit
  100 columns, and summarizes lines that stay. `--details` explains each
  line that stays. A line that may hold a credential stays local. Details show
  its tool or source file and line number. Wenlan can share lines from the
  other tools while a rule file waits for the person to move the credential
  out and review the file.
  `--details` numbers portable lines. The person can keep any of those lines
  locally with `--keep-rule N[,N]` in the same preview and confirmation.
  The plan ID binds the saved shared rules, numbered lines, keep choices,
  and reviewed versions of the tool files. Confirmation saves the selected
  lines in Wenlan and delivers them to the managed tools. Restore uses the
  adoption backups and preserves added rules in their originating tools.
  Safe personal MCP
  servers in managed tools are offered even if Wenlan does not yet manage the
  entry; on confirmation they are first adopted with the usual receipts and
  backups. Project-scoped servers stay out of this share. The preview lists each
  tool with its counts, counts items every tool already has, and summarizes
  items that stay by reason. `--details` lists the item names and a line
  "Stays in <tool>: <item>: <reason>" for each item that cannot travel;
  a subagent with several reasons has one line with the affected tools.
  JSON retains the full list. Items stay for reasons including a same-name
  item with different content (never replaced), a command with `$` or `!`,
  an MCP server a tool cannot represent, or a settings layout that would
  retain a nearby comment in a restore record. A refused MCP server is named
  when its name passes the safety check, with its file when another file has
  the same name; a key-looking name is never shown.
  Kinds a tool has no place for are left out without a line. An MCP server
  travels only when it passes the safety check and refers to keys through
  environment variables; Wenlan rewrites a reference into each tool's own
  syntax (`${VAR}`, `${env:VAR}`, `{env:VAR}`, Codex `env_vars`,
  `env_http_headers` and `bearer_token_env_var`). A server that may hold a
  literal key stays in its original tool as described in UX-SKILL-27. Wenlan
  never edits a shell profile. Only files Wenlan may write receive copies.
  The person types `y` or `yes`; an AI session shows the person
  `wenlan rules share --dry-run` and runs
  `wenlan rules share --confirm <plan id>` after they agree, and a plan id
  from an older preview is refused. Confirmation applies the destination
  entries in the approved plan. An entry whose source changed stays in its
  own tool. Other copies go through the same backup as adoption, so
  `wenlan rules restore` removes them. A second run says
  "Nothing to share". In the app, sharing is Use in all tools (UX-SKILL-20,
  UX-SKILL-42).
  Hooks travel too, between Claude Code and Codex, when the hook runs at
  session start or the end of a turn, as a group of plain commands with no
  matcher, variable or relative path. A later change to a shared hook goes
  through the usual review card and replaces its copy; when the copy cannot
  be told apart from other unnamed hooks there, it stays as it was. Hooks around tool use, prompts or
  permissions stay in their own tool with that reason, and Wenlan's own
  installed hooks are neither shared nor listed. The preview names each hook
  by its event and command. Hooks run commands, so only the person's own yes
  in their terminal copies one (the CLI tells an AI tool apart by its session
  or agent name): on the AI confirm route every hook copy is
  left unmade and the result says only the person can share it. An AI caller
  cannot review a changed hook either; `wenlan rules review` says only the
  person can, in their own terminal.
  Tests `ux_skill_26_rulesync_share_copies_lifecycle_hooks_only_on_the_persons_yes`,
  `ux_skill_26_rulesync_share_offers_each_item_to_every_supporting_tool_and_restores`,
  `ux_skill_26_rulesync_share_moves_common_rules_and_preserves_tool_only_files`,
  `rulesync_share_offers_other_tools_rules_when_a_live_tool_file_holds_a_key`,
  `rulesync_adoption_does_not_duplicate_shared_rules_via_a_protected_claude_import`,
  `rulesync_share_classifies_imports_tool_references_and_empty_headings`,
  `rulesync_share_redacts_a_credential_even_in_a_tool_line_or_key_block`,
  `rulesync_share_requires_a_client_that_can_preview_rule_lines`,
  `rulesync_share_keeps_numbered_rules_and_redacts_credentials`,
  `rulesync_share_can_keep_every_numbered_rule_without_writing_tool_files`,
  `rulesync_share_refuses_stale_rule_files_and_binds_the_line_set`,
  `rulesync_share_refuses_a_projection_that_drops_a_local_line`,
  `rulesync_share_redacts_http_credentials_before_building_approval`,
  `rulesync_share_reclassifies_accepted_edits_and_binds_the_donor_revision`,
  `rulesync_share_mid_batch_conflict_restores_peers_and_keeps_the_old_receipts`,
  `rulesync_share_keeps_scoped_sections_and_preserves_repeated_lines_in_order`,
  `rulesync_share_keeps_flattened_imports_local_with_or_without_saved_provenance`,
  `rulesync_share_never_writes_back_to_an_imported_source`,
  `ux_skill_26_share_offers_common_lines_from_different_imported_sources`,
  `rules_share_short_preview_shows_each_moving_line_at_terminal_width`,
  `ux_skill_26_rules_share_keep_rule_reaches_preview_and_confirm`,
  `ux_skill_26_rulesync_share_adopts_unmanaged_mcp_before_projecting`,
  `ux_skill_26_rulesync_share_names_an_unmanaged_unsafe_server`,
  `ux_skill_26_rulesync_share_names_refused_servers_without_exposing_unsafe_names`,
  `rulesync_share_jsonc_comment_never_enters_a_restore_receipt`,
  `rulesync_share_rereads_unmanaged_donor_before_enrolling_copies`,
  `rulesync_share_confirm_writes_only_approved_entries_in_the_destination`,
  `rulesync_share_sorts_refusals_after_redacting_names`,
  `ux_skill_26_rules_share_short_preview_summarizes_distinct_stays`,
  `rulesync_share_keeps_a_codex_server_with_a_key_in_a_name_field`,
  `rulesync_share_leaves_a_different_item_with_the_same_name`,
  `rulesync_status_counts_mcp_servers_adopted_in_place`,
  `rulesync_personal_settings_translate_environment_references_between_tools`,
  `rulesync_personal_settings_mark_a_written_key_and_keep_it_out`,
  `rules_share_in_session_without_confirm_only_previews`,
  `rules_share_in_session_applies_the_confirmed_plan`,
  `rules_share_in_session_refuses_a_stale_plan_id`,
  `rulesync_share_never_copies_a_server_url_with_a_key_in_its_path`,
  `rulesync_share_stores_no_password_from_a_permission_rule`,
  `rulesync_share_backs_up_no_codex_file_with_a_literal_password`,
  `personal_rules_setup_requires_interactive_confirmation` and
  `ux_cli_8_setup_share_previews_numbered_rules_and_uses_one_yes`.

- **UX-SKILL-27** `shipped` An MCP server with a literal key in an env,
  header or token field stays in its original tool, including when the person
  confirms sharing. A server with environment references remains shareable;
  Wenlan translates and checks each reference for the destination tool.
  Each surface shows one line per refused server:
  "<server> has a value in <tool> that may be a key, so it isn't shared. Put that
  value in an environment variable and write ${NAME} in its place. Then Wenlan looks
  again." What to write is said in the way that tool itself takes, because Codex,
  Cursor and OpenCode don't read ${NAME}
  (`ux_skill_27_the_advice_is_a_form_the_tool_itself_takes`). For a tool whose
  references Wenlan doesn't read, the line ends after its first sentence.
  Wenlan can't tell a key from another value there, so it never says there is
  one. Use "A server" when the
  name is unsafe to display. Wenlan's own entry never gets this line, also
  with a value of the person's in it. On the web Rules page those lines sit under one
  short line, "2 servers that may hold a key stay in their own tool", which opens to
  show them.

  Existing key-copy receipts remain available. Status compares each old copy
  with its source; restore removes it only when it still matches. Interrupted
  writes are reconciled from their saved intents. Existing copies are not
  removed by this change. Tests include
  `ux_skill_27_rulesync_share_leaves_literal_keys_on_yes_and_shares_references`,
  `ux_skill_27_rulesync_share_unmanaged_key_stays_on_confirm_and_stores_no_value_or_hash`,
  `rulesync_personal_settings_translate_environment_references_between_tools`,
  `ux_skill_27_rules_share_in_session_without_confirm_only_previews`,
  `rules_share_reports_kept_in_place_counts_once`, `RulesSetup.test.tsx`,
  `ux_chat_17_the_host_prompt_accept_turns_it_on`,
  `ux_skill_27_rulesync_sync_keeps_an_old_copy_until_restore`,
  `rulesync_status_checks_key_share_receipt_against_live_source_and_destination`,
  `rulesync_restore_keeps_a_key_copy_the_person_changed`,
  `rulesync_interrupted_key_share_is_claimed_when_the_copy_landed`,
  `rulesync_key_share_post_rename_intent_becomes_a_receipt` and
  `rulesync_interrupted_key_share_is_dropped_when_the_copy_is_not_there`.

- **UX-SKILL-28** `shipped` Personal shared and tool-specific rules have one
  editable store in Wenlan. A plain
  change from an AI tool goes on at once, with Undo (UX-CHAT-19); any other proposal
  changes no rule or delivered file until the person answers. If
  the request names no layer, the AI asks which layer before proposing. All
  shared and tool-layer edits proposed in one request form one plan, with one
  diff and one person confirmation; they apply together or not at all and make
  one undoable history entry. The plan shows each layer, affected tools and
  safe before and after text. A changed or expired plan needs a fresh preview
  and answer.
  Only the person applies a plan, in the terminal, on the Rules page
  (UX-SKILL-25) or in the AI tool's question box (UX-CHAT-19), and only the person
  restores a history entry, in the terminal; an AI tool may read and propose. History keeps the author, proposing tool,
  confirmer, layer and time when known, and leaves unknown values unknown.
  Restoring a history entry previews its change and creates a new entry.
  Bringing rules in follows a line that points to a Markdown file and makes
  that file a read-when-needed item (UX-SKILL-29). Changes to page rules come
  in a later PR.
  Tests `ux_skill_28_plan_applies_shared_and_overlay_with_origins`,
  `personal_rule_plan_expiry_requires_a_fresh_preview`, and
  `personal_rule_history_restore_applies_as_one_new_history_entry`.

- **UX-SKILL-29** `shipped` Long guidance that applies only in some situations
  lives in one Wenlan file per item, not in every session's rules. Each item has
  a name, a "when" sentence ("Before opening a pull request") and its full text.
  Every enrolled tool's always-loaded rules get one line per item: "Before X,
  read <path>", with a period, colon, comma or semicolon at the end of the
  "when" sentence left out. An item can be only for some tools; only those tools get its
  line, and a tool that is not set up gets nothing. The AI proposes an item and
  the person confirms it through the same one plan as other rules. The card is
  titled by what it does with the "when" sentence (Add "…", Remove "…", Change
  "…"), says once which tools it reaches, and its diff shows only the rule's
  text; the main button says the same verb (Add rule, Remove rule). The Rules
  page lists the items read-only after the other groups, each by its "when"
  sentence, with the full text when opened. Editing the file by hand becomes a
  proposal titled '"…" was edited by hand' (as built, proposed by the agents, not yet confirmed by Qi-Xuan) that the person answers:
  Keep new wording, or Go back. If the item was changed in Wenlan and its
  file was edited meanwhile, Wenlan refuses to deliver it and keeps the file;
  other items still deliver. Wenlan never overwrites a file at that path it did
  not deliver. A line points to its file only while that file is in place as
  Wenlan delivered it: a foreign file, a link, or a failed write at one item's
  path drops only that item's line, with a notice, and everything else still
  delivers; the next sync tries again. Editing a generated line in a tool's
  rules is refused with "change it on the Rules page"; edits to the person's
  own lines next to it still work. Team sharing leaves these items out.
  Bringing rules in for the first time follows a rule line that points to a
  Markdown file ("Before opening a pull request: read `rules/pr-proof.md`",
  also "see" and a Markdown link, with words after the path that only
  qualify it, such as "first"; a sentence that goes on with another clause
  or another path after the path stays as text, so nothing in it is lost). A comma
  works in place of the colon when the sentence starts with a word that says
  when ("Before, After, When, Whenever, While, During, If, Once, For, To, On":
  "Before a merge, read `rules/merge.md`."). Each sentence of a line is read on
  its own (a sentence ends before a capital letter, not after an
  abbreviation such as "e.g."), so a line with two pointers brings in both
  files; a numbered list item counts like a bulleted one. The path is
  relative to the folder of the file holding the line, or starts at `~/`.
  Each pointed file that exists becomes an item: its name comes from the file
  name, its "when" sentence from the words before the colon or comma, and its
  text from the file. A home folder at the start of a path is written as `~` when it is
  the person's own (their home, or the same account name elsewhere, such as
  `/Users/ada` for `/home/ada`) and as "[another home folder]" when it is
  anyone else's. The pointing sentence is dropped, since the item's own
  pointer replaces it; any other sentence on that line stays where it was. Only `.md` files inside the folders of the tool rule files and
  the shared rules are followed; on macOS and Windows two spellings of one
  file are one file. A web address, a file outside those folders, a rule file
  or a command or subagent Bring in already takes, a bare file name that is
  not there ("Tip: read CONTRIBUTING.md"), a line whose file Wenlan cannot
  tell, and another line pointing to a file already brought in with another
  "when" stay as text with no row. A pointed file's own pointers stay as
  text, and a tool added later keeps its lines as written, as does a tool
  that keeps its own version of its rule file (UX-SKILL-37), also when it
  uses the shared rules again. Each other refusal
  is a row under "Left as they are: files your rules point to", which says
  once that the lines pointing to them stay as written. A row is the file name
  and a short reason, without the file's text: missing, unreadable, a folder,
  not plain text, a link or linked folder, over 64 KiB, empty, looks like it
  holds a key, a hidden folder, a skill, a path Wenlan cannot follow (`~` in
  a part), a name Wenlan cannot use or another item already has, a file
  already at the item's Wenlan path, a "when" over 200 characters, or a
  "when" with a tab or other control character. Above those rows the preview
  lists each item brought in as its name and "when", with the first lines of
  its text collapsed under it; "File changes" does not list the item's file
  again. In "File changes" the pointer line each tool gets shows its file as
  `~/.wenlan/rules/<name>.md`, the only whole path a preview shows; another
  path to a Markdown file shows its file name alone after "…", so the line it
  replaces still says which file it read; the header Wenlan writes at the
  top of a file it manages is left out. All of it is in the one Bring in
  preview and is written only after the person approves it. Rules brought in
  before pointed files were followed kept their pointer lines as text, and a
  relative path in the shared rules stops resolving in another tool's folder:
  the person's `wenlan rules status` names each saved line whose file a tool
  cannot find there, with those tools, and says to ask an AI tool to bring the
  file in as a rule read when needed or to remove the line; when Wenlan already
  keeps a rule of that file's name, it says so and asks only to remove the line.
  Tests `read_when_needed_plan_adds_edits_and_removes_an_item_with_history_and_restore`,
  `read_when_needed_for_one_tool_reaches_only_that_tool`,
  `read_when_needed_waits_for_a_tool_to_be_enrolled`,
  `read_when_needed_never_replaces_a_file_wenlan_did_not_deliver`,
  `read_when_needed_round_trips_a_tool_edit_without_duplicating_pointers`,
  `read_when_needed_is_not_offered_to_a_team_share`,
  `read_when_needed_foreign_file_holds_only_its_own_pointer`,
  `read_when_needed_symlink_at_a_body_path_holds_only_its_own_pointer`,
  `read_when_needed_failed_body_write_leaves_no_pointer_to_it`,
  `editing_a_generated_pointer_line_is_refused_with_a_repair_instruction`,
  `editing_an_authored_line_right_above_the_pointer_section_still_works`,
  `an_edited_body_file_waits_for_the_person_and_accepting_stores_it`,
  `declining_an_edited_body_file_puts_wenlans_text_back`,
  `an_edited_body_file_is_refused_new_text_but_other_items_still_deliver`,
  `a_body_file_deleted_by_hand_stays_absent_with_a_notice_like_a_rule_file`,
  `rulesync_read_when_needed_defaults_and_round_trips`,
  `rulesync_read_when_needed_document_round_trips_and_is_bounded`,
  `rulesync_read_when_needed_pointers_are_generated_not_authored`,
  `rulesync_read_when_needed_pointer_uses_the_native_path_form`,
  `read_when_needed_without_a_name_lists_items_and_with_a_name_reads_the_document`,
  `proposal_sends_read_when_needed_adds_and_removals_as_typed_edits`,
  `credential_refusal_names_a_read_when_needed_rule_without_echoing_text`,
  `personal_rule_proposal_accepts_a_read_when_needed_layer_and_lists_items`,
  `ux_skill_29_import_turns_two_pointed_files_into_read_when_needed_items`,
  `ux_skill_29_import_flags_a_missing_pointed_file_and_keeps_its_line`,
  `ux_skill_29_import_refuses_a_link_an_oversized_file_and_a_key_with_a_reason`,
  `ux_skill_29_import_leaves_no_home_path_in_item_text`,
  `ux_skill_29_import_follows_pointed_files_one_level_deep`,
  `ux_skill_29_import_leaves_urls_project_files_and_other_folders_as_text`,
  `ux_skill_29_import_does_not_open_the_folder_of_a_claude_import`,
  `ux_skill_29_import_resolves_an_imported_files_pointer_from_that_files_folder`,
  `ux_skill_29_import_brings_in_a_file_pointed_from_shared_and_a_tool_once`,
  `ux_skill_29_import_keeps_a_second_pointer_with_a_different_when`,
  `ux_skill_29_import_refuses_a_name_taken_by_another_file_or_already_on_disk`,
  `ux_skill_29_import_adding_a_tool_later_keeps_its_pointer_lines`,
  `ux_skill_29_a_tool_keeping_its_own_file_is_never_scanned_for_pointers`,
  `ux_skill_29_using_the_shared_rules_again_does_not_follow_pointers`,
  `ux_skill_29_import_follows_markdown_links_and_see_lines`,
  `ux_skill_29_import_follows_comma_lines_every_pointer_on_a_line_and_keeps_other_sentences`,
  `ux_skill_29_import_leaves_ordinary_comma_sentences_as_text`,
  `ux_skill_29_import_keeps_the_sentence_after_a_followed_pointer`,
  `ux_skill_29_status_names_saved_pointer_lines_that_lead_nowhere`,
  `rulesync_pointer_lines_split_into_sentences`,
  `ux_skill_29_import_refuses_a_file_it_cannot_turn_into_an_item`,
  `ux_skill_29_import_preview_names_each_item_and_its_pointer_from_home`,
  `ux_skill_29_import_preview_shortens_the_pointer_in_a_linked_rule_file`,
  `ux_skill_29_an_imported_rule_edited_outside_wenlan_waits_on_a_card`,
  `ux_skill_29_bring_in_then_sync_keeps_the_pointer_and_the_space_part`,
  `ux_skill_29_import_treats_two_spellings_of_one_file_as_one` (macOS and Windows),
  `rulesync_preview_shortens_only_wenlans_pointer_lines_in_both_diffs`,
  `rulesync_pointer_lines_name_a_when_and_a_markdown_file`,
  `rulesync_scrub_replaces_every_home_path_form`, and
  the page tests named "UX-SKILL-29: ..." in `RulesSetup.test.tsx` and
  `SectionListPage.test.tsx`.
- **UX-SKILL-30** `shipped` A rules file Wenlan delivered and someone then
  deleted by hand is never reported as up to date. Wenlan leaves it absent,
  the tool reads Needs review, and one card says the file was removed outside
  Wenlan with two answers: Put it back, or Leave it (UX-SKILL-25; `keep-removed` in the terminal) for that
  tool only.
  A delivered rules file replaced by a link is left alone, the link and the
  file it points to included; the Rules page row says Wenlan is not updating
  it because the file now points to another file elsewhere on the computer,
  and offers no review, since there is nothing to review; `wenlan rules
  status` says the same. On the Rules page the removed file's card is a row
  of the one list, counted once in its pill (UX-SKILL-25), never as a second
  count of tools beside the changes waiting for the person. Put it back restores the file with its
  earlier permissions. A file kept removed counts no rules for that tool. In
  the terminal the answers are `put-back` and `keep-removed`. Tests
  `a_rule_file_removed_by_hand_is_not_up_to_date_and_put_it_back_restores_it`,
  `a_rule_file_removed_by_hand_stays_removed_when_the_person_keeps_it_removed`,
  `a_shared_rule_file_removed_by_hand_gets_the_removal_card`,
  `a_rule_file_replaced_by_a_link_is_left_alone_with_a_reason`,
  `a_rule_file_put_back_keeps_its_earlier_mode`,
  `removed_file_card_answers_match_its_buttons`, and the
  "UX-SKILL-30:" Rules page tests.
- **UX-SKILL-31** `shipped` Wenlan writes no "How I work" text into any tool
  file or into the shared rules, as a block or as a heading. A rule from a page
  or a confirmed preference reaches a tool's file once, as an ordinary shared
  rule line: page rules go at the end of the opening section, before the first
  "## " heading, so they never sit under one of the person's headings;
  preferences go under "What you told your tools". Wenlan's own part of a
  tool file and its own rules files are headed "My rules". Until a person
  answers the one card that moves page rules into their shared rules, Wenlan
  keeps delivering those lines in its own generated part of each tool file,
  headed "My rules": a block an older version wrote under "How I work" is
  rewritten on the next sync under "My rules", every line still there once,
  with no card, because that part is Wenlan's and holds no line the person
  wrote. Once moved, no heading comes with the lines. A person who said no to
  that card before is asked once more, and a second no keeps the generated
  block, still headed "My rules", for good. When shared
  rules hold a "## How I work" heading that Wenlan added (its lines came from
  pages), one card says first that every line under it moves, word for word,
  to the opening section, then shows the change with only the heading line
  going, since a moved line has not changed; "Keep it" leaves the
  file as it is and the card does not come back. A "## How I work" heading the
  person wrote themselves gets no card. In the terminal the same card is
  `wenlan rules shared apply <id>`: yes takes the heading out, no keeps it. No rule line leaves a file without a card that says so.
  Tests `how_i_work_a_new_user_with_nothing_to_merge_gets_no_heading_anywhere`,
  `how_i_work_block_stays_until_the_person_merges_then_each_line_is_there_once`,
  `how_i_work_old_heading_in_shared_rules_goes_only_after_its_card`,
  `how_i_work_keeping_the_old_heading_changes_nothing_and_is_not_asked_again`,
  `how_i_work_a_person_who_declined_is_asked_once_more_and_keeps_every_line`,
  `how_i_work_an_unanswered_or_declined_home_syncs_to_my_rules_with_every_line`,
  `how_i_work_a_new_shared_line_goes_before_the_first_heading`,
  `how_i_work_heading_the_person_wrote_gets_no_card`,
  `heading_card_can_be_kept_from_the_terminal`,
  `personal_rules_page_merge_preserves_origins_and_round_trips_through_two_tool_files`,
  `personal_rules_page_merge_stale_refusal_and_decline_keep_legacy_delivery`,
  `personal_rules_empty_page_migration_works_with_one_or_no_tool`, and
  "UX-SKILL-31: the old heading card says what it removes and Keep it
  declines" (en and zh-Hant).
- **UX-SKILL-32** `shipped` When Wenlan's saved rules name a stored file that
  is missing or damaged, rules status shows one plain state instead of the
  tools: the saved rules can't be read, and to start over, move the rulesync
  folder out of Wenlan's data folder and Bring in again. The Rules page shows
  that line, with no Bring in, Sync or menu actions, and under it only what waits and
  does not need the saved rules (UX-SKILL-25); `wenlan rules status`
  prints only that line. Sync, Bring in, Restore and the background check
  refuse with the same sentence and change no file. Wenlan never repairs,
  deletes or rewrites the saved rules itself. The daemon log says it once,
  and again only when it changes or clears.
  Tests `ux_skill_32_saved_rules_that_cant_be_read_show_one_state_and_refuse_changes`,
  `ux_skill_32_log_once_reports_only_changes`,
  `ux_skill_32_rules_status_prints_the_unreadable_line_only` and
  "UX-SKILL-32: shows only the unreadable saved rules line".
- **UX-SKILL-33** `shipped` A line the person adds to one tool's file and
  answers "Keep in <tool> only" becomes that tool's own line: the card clears,
  the other tools never get it, and rules can still change. (A rule all tools
  share that the person rewords in one tool is UX-SKILL-20.) Test
  `ux_skill_33_tool_only_answer_keeps_added_lines_as_the_tools_layer`.
- **UX-SKILL-34** `shipped` Sharing rules leaves the person's own file as they
  wrote it: when every line it shares is already in that file, the file does
  not change at all, and no run of blank lines is left where lines moved out.
  Rules the person separated with blank lines stay separated in the other
  tools, and a tool's own lines stay set off by one blank line. A heading
  shares together with its section. Test
  `ux_skill_34_share_keeps_the_persons_heading_and_spacing`.
- **UX-SKILL-35** `shipped` An AI tool reads the skills the person holds when a
  task needs one, including the person's own web AI app (ChatGPT, claude.ai,
  Muse) connected to their whole library. With no name it lists them: name,
  one-line description, where it is used and the file names. With a name it
  returns that skill's SKILL.md and file list; naming a file returns that file.
  The list holds the person's own skills, the ones they saved, and skills from
  skills.sh that passed every check (and, by name only, the ones named below
  that did not); one name shows once, the person's own
  first. The text is the one Wenlan gives the person's tools, also when a skill was
  brought in from a tool and changed in Wenlan since: an AI tool that edits what
  it read does not put older words back. After a restore it is the text the skill was
  brought in with, until the tools get the saved one again. When a tool has
  Wenlan's current plugin and a previous tool is gone, an old imported copy
  of a built-in cannot supply stale instructions in place of that plugin.
  A person's own skill with the same name keeps its place. A skill that
  holds a key or password is never listed. An installed skill whose safety check
  did not pass, or whose stored files can't be read whole, is listed once by name, in no tool, with why and a next step; its
  text is never given out (brought in line with the code 2026-12-31, proposed by the agents, not yet confirmed by Qi-Xuan: #1601 chose to name it). Only text files of
  at most 64 KiB that cannot run are returned to an AI tool (the person opens longer
  ones, UX-SKILL-42); a script is listed by name only. Reading changes nothing. A
  teammate's AI tool, a web connection limited to one Space and the query-only
  connection never see or reach them. The web app is told to read the skill that
  fits before a task; its first read names them all (UX-HAND-14).
  Tests `ux_skill_35_the_owners_web_ai_app_lists_and_reads_held_skills`,
  `obsolete_builtin_copy_reads_current_plugin`,
  `ux_skill_35_a_skill_is_read_with_the_words_the_tools_have`,
  `ux_skill_35_only_a_restore_sets_the_saved_copy_aside`,
  `ux_skill_35_other_remote_connections_never_read_held_skills`,
  `read_skill_is_listed_over_local_stdio_in_standard_daily_and_plugin`,
  `skills are read only through a whole-library write grant` (relay), and the
  daemon tests named `held_skill*`.
  原文：待 Qi-Xuan 確認。交辦內容（2026-11-29）：技能要能到網頁上的 AI app（Muse、ChatGPT、claude.ai），0.23 要用。
- **UX-SKILL-36** `shipped` The person's own web AI app (Muse, ChatGPT,
  claude.ai), connected to their whole library, keeps its own copy of the
  person's rules and saved skills in step and suggests changes back. Each rule
  layer and each skill it reads carries a version, which changes when the text
  changes, and the state of the last suggestion it sent: waiting, approved or
  declined. A read never shows the waiting text, only Wenlan's current text.
  The web app sends the edited rules block or the edited `SKILL.md` together
  with the version it last read. Wenlan works out the change, names the card
  after the app the person connected (never a name the AI writes), and shows
  a waiting card in the Wenlan app with the whole change, written exactly as the AI wrote
  it, and how many AI tools it will reach. When Wenlan's own text changed after that version, the card says so.
  If the app's edit and Wenlan's newer lines touch different lines, the card
  shows only the app's edit on top of today's text, so Wenlan's newer lines
  stay. If they touch the same lines, the card shows the app's text and says
  that approving it replaces Wenlan's newer lines. When Wenlan no longer has
  the text of that version, the card shows the app's text against today's.
  A merged text that is too long or fails a check is refused, and so is a
  suggestion whose rules changed while Wenlan checked it; nothing is filed.
  A plain change to the person's rules goes on by itself, with no card: it
  reaches every connected AI tool, the Rules page says "<app> changed your
  rules" with the lines and Undo, `wenlan rules review <id> undo` does the same,
  and the app's reply says in one line "Changed your rules in N tools. The
  person can undo it on the Rules page. Or with `wenlan undo CODE`."
  The lines are recorded as Wenlan's, never the person's. Undo is the person's
  alone, puts back each layer of the rules the change rewrote while that
  layer still reads as the change left it (a later edit to another layer or
  tool stays; one to the same layer refuses Undo and says to use the Rules page
  or `wenlan rules history restore`; when the later change is itself an AI
  tool's, the refusal says to undo that one first), and is remembered, so the
  same text is not put on again; the app's suggestion then reads as declined.
  A line counts as reworded, and goes on, only when it sits in a diff hunk with
  exactly one line out and one in; the result line shows it as "was: …", and
  the old line is not kept as a line of the change. Team copies left as they
  were are told after in the reply. These still wait as a card for the person,
  and the reply says why: a change that takes out more than 5 lines of the
  person's, or every line a rule had, with nothing in their place (a one-line
  text replacing the whole layer, or ten lines replaced by ten different ones;
  up to 5 go on and are told after, UX-CHAT-19), an added line with hidden characters
  (also at a line's edge), a change that would replace Wenlan's newer lines, a
  tool's rule file that needs review first, and any change while Wenlan
  listens beyond this computer. A text that looks like a key or password is
  refused, as is a text the person declined or undid: on the web it is refused
  with the reason, never filed as a card. A plain skill suggestion goes on
  by itself as in UX-SKILL-50; other skill suggestions wait as cards. The AI never approves a card, and there
  is no approve-all. Approving one card does not void the next: a waiting
  rule change is put onto today's rules when it still takes out, adds and
  rewords exactly the lines the person was shown, in the same places, under the
  same headings and labels and for the same tools, and every other line keeps
  its place (a tool's own rules read on from the shared ones above them in its
  file, so a change on either side that could alter what the other means does
  not go on, unless the tool's own rules open with their own heading);
  otherwise the answer is refused and it may be proposed again. A yes that can't count changes
  nothing, and the change stays on the list and says why. Approved, a card reaches every connected AI tool and the
  web app's next read shows the new version. Cards do not expire. While one
  waits, the web app keeps its copy and the person's files stay as they are.
  The web app replaces its edited copy only after the person declined that
  exact change; a missing answer, an error or time passing never does. A
  declined change stays declined even after later suggestions to the same
  rule or skill. The same change is sent once. A waiting card never blocks:
  a newer suggestion for the same rule or skill from the same app replaces the
  older card and its record, and no count of waiting cards limits an app. A skill suggestion is `SKILL.md` text only:
  Wenlan refuses other files, scripts, a new command (a shell block, a pipe
  into a shell, code run inline or a program started by its path), a new
  reference to a program file, keys or passwords, hidden text and overlong text before any card appears.
  Wenlan checks all of this itself, whatever the web app sends; a plain skill
  suggestion then goes on by itself, with the reply UX-SKILL-50 gives. Skills kept
  only in the person's AI tool folders or installed from a registry take no
  suggestions, skills are never removed this way, and moving page rules stays
  in the app. The web app reads a built-in skill, `wenlan-sync`, that tells it
  these steps: change only the marked rules block and the skill folders it
  made and write nothing anywhere else, stop when the layout or the markers
  are not as expected, pull only on a daily run, suggest only when the person
  says "sync Wenlan now", send its edit as it is without copying Wenlan's
  newer text into it, say in one line when Wenlan also changed, and say which
  edit was replaced after a decline. A
  teammate's AI tool, a web connection limited to one Space and the
  query-only connection never read or suggest.
  Tests `ux_skill_36_approving_one_waiting_change_does_not_void_the_next`,
  `ux_skill_36_a_change_to_one_tool_still_applies_after_a_shared_one`,
  `ux_skill_36_a_rule_added_since_never_moves_under_another_parent`,
  `ux_skill_36_a_rule_never_goes_on_beside_words_that_change_its_meaning`,
  `ux_skill_36_a_shared_change_never_puts_a_tools_own_rules_under_a_new_heading`,
  `ux_skill_36_a_change_that_would_not_do_what_was_shown_is_still_refused`,
  `ux_skill_36_a_declined_rules_suggestion_is_not_sent_again`,
  `ux_skill_36_a_card_on_wenlans_newer_lines_says_apply_replaces_them`,
  `ux_skill_36_a_rules_edit_against_an_older_version_keeps_wenlans_newer_lines`,
  `ux_skill_36_a_rules_edit_checked_against_text_that_changed_since_is_refused`,
  `ux_skill_36_a_rules_edit_on_wenlans_newer_lines_proposes_the_apps_text_and_says_so`,
  `ux_skill_36_a_rules_merge_over_the_size_limit_is_refused_and_files_nothing`,
  `ux_skill_36_a_skill_confirm_names_each_kind_of_change_once`,
  `ux_skill_36_a_skill_edit_against_an_older_version_keeps_wenlans_newer_lines`,
  `ux_skill_36_a_skill_edit_on_wenlans_newer_lines_proposes_the_apps_text_and_says_so`,
  `ux_skill_36_a_skill_merge_that_fails_a_check_is_refused_and_files_nothing`,
  `ux_skill_36_an_older_command_in_the_apps_copy_is_no_new_command_once_merged`,
  `ux_skill_36_a_local_ai_plan_keeps_its_day_and_is_no_web_suggestion`,
  `ux_skill_36_a_new_skill_is_shared_and_holds_only_skill_md`,
  `ux_skill_36_a_pending_record_whose_card_is_gone_reads_as_no_suggestion`,
  `ux_skill_36_a_refusal_reaches_the_app_with_its_code`,
  `ux_skill_36_a_rules_block_with_misplaced_markers_is_refused`,
  `ux_skill_36_a_rules_suggestion_waits_without_expiry_and_reads_show_only_its_answer`,
  `ux_skill_36_a_skill_suggestion_shows_its_diff_and_tools_and_records_the_answers`,
  `ux_skill_36_a_stale_base_version_marks_the_card`,
  `ux_skill_36_a_web_plan_says_it_does_not_expire`,
  `ux_skill_36_a_web_suggestion_card_names_the_app_and_shows_the_whole_change`,
  `ux_skill_36_app_header_is_bounded_and_request_only`,
  `ux_skill_36_each_web_call_names_its_app_from_its_own_request`,
  `ux_skill_36_executable_references_name_runnable_paths_only`,
  `ux_skill_36_local_save_skill_keeps_its_fields_and_refuses_web_ones`,
  `ux_skill_36_new_shell_commands_count_as_runnable_code`,
  `ux_skill_36_a_plain_rules_suggestion_goes_on_by_itself_and_undo_puts_it_back`,
  `ux_skill_36_a_declined_text_stays_refused_while_a_newer_one_waits`,
  `ux_skill_36_a_key_looking_rules_suggestion_is_not_put_on`,
  `ux_skill_36_a_hidden_character_or_replaced_newer_lines_still_wait_for_the_person`,
  `ux_skill_36_a_newer_skill_suggestion_replaces_the_waiting_one`,
  `ux_skill_36_only_the_owners_verified_web_connection_may_suggest`,
  `ux_skill_36_only_the_owners_web_app_lists_and_reads_the_builtin_skill`,
  `ux_skill_36_only_the_owners_whole_library_web_app_reaches_the_suggest_route`,
  `ux_skill_36_propose_apply_and_version_work_with_only_codex`,
  `ux_skill_36_skill_suggestions_refuse_other_connections_and_read_only_stores`,
  `ux_skill_36_the_app_name_comes_only_from_the_verified_header`,
  `ux_skill_36_the_owners_web_app_can_suggest_a_new_or_saved_skill`,
  `ux_skill_36_the_same_rules_edit_twice_files_one_card_and_a_newer_one_replaces_it`,
  `ux_skill_36_unsafe_or_unowned_skill_suggestions_are_refused_before_any_card`,
  `ux_skill_36_versions_follow_files_and_the_state_follows_the_name`,
  `ux_skill_36_web_rules_suggestion_names_the_app_from_the_request_header`,
  `ux_skill_36_web_suggestion_refusals_and_a_down_daemon_send_nothing_else`,
  `ux_skill_36_web_suggestion_without_a_verified_app_sends_nothing`, and the
  relay tests for a whole-library write grant.
  原文：Qi-Xuan 2026-12-11：「I don't understand, what's the point」；「Isn't that I told you you can change it directly (AI)?」；「unless it truly need human?」（一則 12-09 的規則建議還在等，之後每一則新建議都被拒絕；改為一般變更直接生效、事後告知並可復原，只有真的需要本人時才出卡。）
  原文（舊）：待 Qi-Xuan 確認。交辦內容（2026-11-29）：Qi-Xuan 對「完整的 Muse 同步迴圈」回答「yes」：Wenlan → Muse 讀取 → Muse 修改 → Wenlan app 出現建議卡 → 本人核准 → 每個工具都拿到 → Muse 再讀取；建議等待時不覆寫任何東西。設計審查（2026-11-29）加上：建議不過期；只有本人明確拒絕同一份內容時 Muse 才覆寫；卡片名稱來自連線身分；完整差異與會送到幾個工具；只收 SKILL.md；每日排程只讀取，說「sync Wenlan now」才送建議。
- **UX-SKILL-37** `shipped` A tool may keep its own version of its rule
  file. An edit that keeps every shared line stays managed. A change kept in
  one tool that drops or changes shared lines takes that file out of Wenlan's
  care: its card says "This file no longer holds your shared rules." and offers
  "Keep <tool>'s own version · Wenlan stops updating this file" or "Put the
  shared rules back" ("Use in all tools" only when sharing would not empty the
  shared rules). From then on Wenlan never writes that file, its hand edits
  make no card, and it does not count as a tool that needs attention or block
  anything; every other tool keeps getting shared changes. Its row, in the
  app and in `wenlan rules status`, says it keeps its own version and Wenlan
  doesn't update the file, with "Use the shared rules again" (`wenlan rules
  use-shared-again <tool>` in the terminal). Only the person can choose it,
  never an AI session; it changes that tool's file alone, after a preview
  that shows the text exactly as it will be written. Bring in for other tools
  never sweeps a kept tool back in. A rule change that the kept tool would
  otherwise get names it as keeping its own version, not changed, for the
  person and for the AI that proposed it; the app's card then says the change
  reaches the other tools, or only the shared rules when every tool keeps its
  own, never every tool. A refusal names the command with the tool's id, such
  as `wenlan rules use-shared-again claude-code`. A "Keep in
  <tool> only" answer saved by 0.22.10 that no longer folds into the shared
  rules is turned into this once, on load. The terminal answers are
  `keep-own-version` and `put-back`. An edit that changes only spacing or a
  heading never leaves the shared rules, and Keep in <tool> only keeps it as
  saved. A spacing-only edit never blocks a rule change: when a change edits or
  removes the line it sits on, that tool gets the new shared line and the
  spacing edit is dropped. A version that also adds or changes a rule line is
  never dropped that way. Put the shared rules back previews every edit it undoes. Using the
  shared rules again where Wenlan can't write the file (it became a link) is
  refused and changes nothing, and the app shows that reason. While that
  preview is being prepared the app says so. The preview for one tool is the
  file as it stands after the next background round, Wenlan's own part
  included, and the first write already holds it. An `@` line in that file
  that reads in a file holding only shared rules (at least half of them, no
  line of its own) is dropped there, so the tool doesn't read them twice; a
  file with any line of its own keeps its `@` line. A rule change that hits lines a tool's own
  kept edit changed is refused with a fixed reason that names that tool and
  the step: answer in that tool first. An AI's reply to a rule change names the
  kept tools in its text. Once a tool keeps its own version, its rule file is
  the person's. Restore leaves that file exactly as it is and names it. When
  the tool uses the shared rules again, the file as it is right before that
  becomes its original, so a later restore gives back exactly that file. A
  crash while it does so leaves the file as it was and the tool still keeps
  its own version. On a setup that never recorded
  which tool file a later shared rule came from, restore still puts the files
  back, and that rule stays in the shared rules, as restore says. A 0.22.10
  "Kept for this tool. Share across tools?" card still waiting does not hold a
  kept tool back from being released.
  Tests `ux_skill_37_a_tool_that_keeps_its_own_version_is_never_written`,
  `ux_skill_37_using_the_shared_rules_again_previews_the_file_the_next_round_leaves`,
  `ux_skill_37_using_the_shared_rules_again_drops_the_import_an_older_setup_did_not_record`,
  `ux_skill_37_restore_leaves_a_kept_file_as_it_is_and_completes`,
  `ux_skill_37_restore_after_using_the_shared_rules_again_gives_back_the_file_from_right_before`,
  `ux_skill_37_restore_of_a_kept_tool_with_no_backup_leaves_its_file`,
  `ux_skill_37_using_the_shared_rules_again_after_a_linked_original_takes_the_file_as_it_stands`,
  `ux_skill_37_a_crash_while_using_the_shared_rules_again_keeps_the_persons_lines`,
  `a_file_with_a_line_of_its_own_is_not_the_shared_rules`,
  `a_file_of_only_shared_rules_is_the_shared_rules`,
  `ux_skill_37_restore_of_an_older_setup_puts_rule_files_back_after_a_later_shared_rule`,
  `rulesync_restore_of_an_old_share_without_donor_information_puts_files_back`,
  `ux_skill_37_a_0_22_10_keep_with_its_card_still_waiting_carries_over`,
  `ux_skill_37_a_shared_change_over_a_tool_edit_names_the_tool`,
  `ux_skill_37_a_rule_plan_names_the_tools_it_leaves_alone`,
  `ux_skill_37_a_spacing_only_version_never_blocks_a_rule_change`,
  `ux_skill_37_a_spacing_version_with_its_own_line_is_never_dropped`,
  `every_personal_target_agent_id_matches_its_tool`,
  `ux_skill_37_an_edit_that_keeps_every_shared_line_stays_managed`,
  `ux_skill_37_a_kept_version_saved_by_0_22_10_is_released_on_load`,
  `ux_skill_37_a_kept_override_that_folds_stays_for_its_review`,
  `ux_skill_37_using_the_shared_rules_again_writes_what_bring_in_previewed`,
  `ux_skill_37_a_kept_tool_is_not_in_a_full_bring_in`,
  `ux_skill_37_one_tool_action_needs_a_tool_that_keeps_its_own_version`,
  `ux_skill_37_using_the_shared_rules_again_on_a_linked_file_is_refused_and_changes_nothing`,
  `ux_skill_37_its_own_rules_are_neither_shown_nor_changed_here`,
  `ux_skill_37_an_ai_session_cannot_use_the_shared_rules_again`,
  `ux_skill_37_an_ai_tool_cannot_use_the_shared_rules_again`,
  `ux_skill_37_a_rule_plan_names_a_tool_that_keeps_its_own_version`,
  `ux_skill_37_a_shared_change_with_every_tool_kept_names_each_kept_tool`,
  `ux_skill_37_a_scope_card_that_leaves_the_shared_rules_can_put_them_back`,
  `ux_skill_37_keep_in_that_tool_only_never_drops_a_heading_or_spacing_edit`,
  `ux_skill_37_spacing_and_headings_do_not_leave_the_shared_rules`,
  `putting_the_shared_rules_back_previews_every_edit_it_undoes`,
  and the app tests named `UX-SKILL-37`.
  原文：待 Qi-Xuan 確認。交辦內容（2026-11-29）：工具保留自己的版本時，Wenlan 不再更新那個檔，也不擋其他工具；要回來就用「帶進來」。
- **UX-SKILL-38** `shipped` A project's rules reach only that project: the
  repository's AGENTS.md when its Space is bound to a repository
  (UX-SKILL-7), Wenlan's connection started in that folder (the first line of
  its instructions and `read_space_rules`), and team checkouts (UX-SKILL-9).
  A personal Space's rules also reach its own mapped and bound Git checkouts
  through Claude Code's ignored `CLAUDE.local.md` file.
  When Git doesn't ignore `CLAUDE.local.md` yet, Wenlan adds one line for it
  to the checkout's local Git exclude file (never `.gitignore`); a file Git
  tracks is refused, and the line names it. There is no cap on the number of rules;
  files over the existing size limit are refused. A mapped checkout nested inside another also receives
  the outer checkout's block because Claude Code reads parent folders.
  An AI tool's global rules file holds only the rules for every project. A
  file that still holds Wenlan's old "Rules for one project" part loses it at
  the next write; the person's own text stays. (A file the person edited is
  written once its edits are reviewed, as any other change.)
  Tests `ux_skill_38_first_line_of_the_instructions_carries_the_project_rules`,
  `ux_skill_38_project_rules_stay_out_of_every_global_tool_file`,
  `ux_skill_38_rulesync_home_file_drops_the_old_project_part`,
  `ux_skill_38_a_spaces_rules_reach_its_own_checkout`, and
  `ux_skill_38_a_removed_rule_leaves_the_checkout`.
- **UX-SKILL-39** `shipped` One tool that needs review never holds back the
  others. A rule change leaves that tool's file as it is, names the tool with
  its reason and the one step, in the same words its Rules page row or card
  uses, and reaches every other tool. A change that could only reach that tool
  is refused with the same reason.
  Tests named `ux_skill_39_*` (the server's stuck-tool cases) and the app tests
  named `UX-SKILL-39`.
- **UX-SKILL-40** `shipped` One Apply also clears a tool that needs review
  when the fix is known. When a tool's rule file was removed outside Wenlan, a
  rule change lists it under "Also does" ("Codex: puts back .codex/AGENTS.md
  (it was removed outside Wenlan)") and counts it among the affected tools.
  Apply makes the change and puts the file back with the new rules, in one
  write that changes nothing if any part fails. "Apply without these" is
  UX-SKILL-39. If the tool changed after the plan was shown, Apply is refused
  as out of date. Every other reason to review still skips the tool. Only the
  person answers, in the terminal or the AI tool's question box. The steps run
  only for a client that says it showed them. The app shows them, one line
  each in the person's language ("Puts back Codex’s missing rules file", the
  daemon's own line with paths hidden for a step it does not know), on the
  row of every change that takes them, the move of page rules included, and
  its Apply or Move them takes them (UX-SKILL-25); it offers no "Apply without these", so a
  plan that needs its steps shows only Apply and No. A step is listed only
  when its write is part of the plan; a file that cannot be put back is
  skipped and listed as before. When no tool would get the change without the
  steps, "Apply without these" is not offered, and a client that does not
  show steps is not given the plan.
  Tests named `ux_skill_40_*`.
- **UX-SKILL-41** `shipped` A new version of an adopted skill is one line
  with two answers: "Update acpx from 0.22.0 to 0.23.0 in 8 tools?" with
  Update and Skip. Update first shows which tools get it and which files
  change, with a mark on a file that can run. The yes writes exactly what was
  shown to every tool that has the skill, and only then moves Wenlan's saved
  copy to the new version; if a write fails, the saved copy stays on the old
  version and the next sync puts the tools back on it. It is refused, with
  nothing written, when a tool edited its copy, a file is where the new
  version adds one, the person saved their own version of the skill, or the
  plan was not shown or has changed. Skip leaves that version out until the
  skill's own files change again. This question is for the versions Wenlan
  does not take by itself (UX-SKILL-43). Only the person answers it, from
  their own terminal (`wenlan rules review <id>`, which lists the files and
  asks the one question) or a screen built on the same plan; an AI tool
  cannot (UX-SKILL-13). Update is offered when Wenlan downloaded the version itself,
  from a public GitHub repository or from the skill's npm package on the npm
  registry (the archive is read after its checksum matched; the package on
  the computer is not touched and nothing is installed or run). A new
  package version whose skill files did not change is not offered. Wenlan
  looks for new versions about once an hour, and sooner after a look that
  could not reach a skill's source (after five minutes, then twice as long
  each time) or after an update was taken. Such a look keeps the offer that
  skill already had; a source that answers "not found" does not. The To
  review list never waits for a look when an earlier one found something,
  and at most three seconds when none has; Update and Skip wait for it. A version
  Wenlan cannot download itself is not listed (UX-SKILL-43).
  Tests named `ux_skill_41_*`.
- **UX-SKILL-42** `shipped` The Skills page is built like the Rules page.
  The sidebar keeps Rules separate. Its Skills row opens three tabs, Plugins,
  Skills and Connectors. Only the current tab shows results. Use space and
  type instead of dividing lines, repeated titles or an All tab. Search
  filters the selected tab. Links to Skills and skill reviews still open
  Skills. Refresh preserves the selection.
  The local person can inspect cached plugins and the skills they include
  by tool, and see which tools have a connector configured locally.
  Show Enabled or Disabled only for an explicit match in the app’s user settings.
  Otherwise show Cached. Neither label confirms a running connection.
  All three tabs share the same search position, spacing and icon size.
  A plugin, a connector and a From plugins skill show one line under the
  name as a skill tile does: the words first (a plugin's state and skill
  count, a connector's "From <plugin>" or "From your settings", a skill's plugin),
  then the tools that have it as the tools' logos, never as a list of tool
  names; the logos' name and hover say the tools in words. When more than
  one tool has plugins or connectors, that tab has the Skills tab's filter:
  "All · N" and "Tools", which opens one chip with its logo and count for
  each tool; "All" is pressed only while no tool is chosen, and with one
  tool the row shows "All · N" alone. The filter rows, the first row of entries and the search box
  sit at the same place on all three tabs (the Skills tab's New and "⋯"
  come before the search, on screen and for the Tab key), the tab labels do not move when one is chosen,
  and a name that opens something takes the same hover colour on all three
  (the owner: "still seeing connector/plugin nothing like skills?
  especilly across ai tools?", 2026-12-16).
  Group matching plugin names across tools and the built-in and curated
  OpenAI catalogs and official Claude catalog. Count skills per package.
  A plugin opens as its own view with Back and Escape; tabs and search are hidden.
  It groups Skills, Connectors and Sources. A From plugins skill tile or a
  From <plugin> connector opens its plugin. Back returns to the same place.
  Search accepts both readable names and original identifiers.
  Prefer a skill’s own local icon, then its package icon. Use a known mark
  or a pictogram when no safe local image is available. A connector shows
  the icon of the one plugin that declares it; when none does, that of the
  one plugin with the connector's own name in a tool that lists it. That
  lends the icon only, never a link or "From <plugin>". These names stay
  outside personal counts and have no sharing, editing or removal controls here.
  原文：「tabs (plugins, skills, connectors, no all), no duplicate sections below」
  Rules, skills and plugins are shared across every tool by default; one is
  tool-specific only when needed and with a stated reason shown on its tile.
  When plugin files are present the Skills tab shows separate Personal
  and From plugins filters. The first counts held and local names. The
  second counts each skill once per package, even across multiple apps
  and versions. Press a selected filter again to return to both sources.
  The tab's header reads "Skills" with New and "⋯" (Bring in, Restore) and
  no total; without plugin files the total shows once, on the "All · 37"
  chip, and with them on the two filters. A tile of the person's own skill
  shows its name and one line (who set it, then the tools that hold it), the
  same shape as a From plugins tile; its description shows in the opened
  skill, and a line with Undo or "Needs your answer" stays under it when
  there is one (Qi-Xuan chose "One line under the name", 2026-12-15 22:51Z).
  The tab starts at its
  filters and tiles, like Plugins and Connectors: no tools line ("Used by 8
  tools"), no "N need you" pill and no "Wenlan updated N skills today" line
  above them; the tools' status stays on Rules. On the day Wenlan sent on an edit, one
  line over the tiles says so, with Undo (UX-ASK-5); later its tile does. On Connectors the note about local settings sits
  under the grid. Above the tiles is only the one list of what waits, shown
  when something does, with no tool rows and no banner.
  原文（2026-12-15 19:21Z）：「the skill are still having some words on top of it … inconsistent with two other tabs」（解讀待 Qi-Xuan 確認）
  The shared count is
  based on skills the daemon confirms are present in every managed tool's
  folder; a withheld or failed delivery does not count as shared. The list holds only
  what waits on skills, moved off Rules: a new skill (UX-SKILL-16), a tool's
  edit of a skill, command or agent ("Claude Code changed the skill Harness
  retro"; "The command Standup is missing from Claude Code" only when the daemon says the
  file is gone, never for a cut of its first lines; a missing one reads
  "Remove it from all tools, from Claude Code only, or put it back." and its
  card says "This file is missing from Claude Code. Your other tools still have it."
  with Remove from all tools, Remove from Claude Code only and Put it back), and "3 skills have new versions". A skill one tool has
  that Wenlan does not hold yet is never in that list and never counted in
  the pill: a new skill in one tool asks nothing of the person, and Wenlan
  shares it by itself when safe. While the page loads it says "Loading skills…"; a first
  read of the list that runs past two minutes, or stops without an answer,
  gives way to "Wenlan is still busy" with Try again, never an endless
  "Loading…". The new-versions row opens one line per skill
  ("acpx · 0.23.0") with See changes, Update and Skip, and Update all under
  them when more than one can update. Nothing is downloaded until See
  changes or Update is pressed: Update first asks "Update orca-cli from
  v1.4.0 to v1.6.0 in 8 tools?" ("Update orchestration to its newest version in 8
  tools?" when the new version is a commit, whose id is never shown) and which files can run, See changes shows each file with what
  happens to it, and the next Update takes exactly that plan. A refused
  update says Wenlan's sentence and keeps its line. A version Wenlan
  can't download is not listed (UX-SKILL-43). Skip leaves a version out (略過 in
  Traditional and 略过 in Simplified Chinese, never 忽略). "Update both" (or "Update all 3" for three or more) counts the lines it would update and leaves out a line busy with its own
  Update. Its first press only fetches those plans and asks one question,
  "Update 2 skills in 8 tools?", with one line per skill from → to, the
  files that can run, See changes for each file and Cancel; a plan that
  fails to load is left out and named. The second press takes exactly the
  plans shown, one at a time ("Updating 1 of 2…"); if some fail it says
  "Updated 1 of 2 skills." and keeps their lines, and the note goes once
  those lines are answered or the list changes. An answered line goes at
  once, and the row goes with its last line. A skill one tool has that Wenlan does not hold yet is a tile,
  counted in the header; Wenlan gives it to the other tools by itself while the original
  stays. From then on an edit made in the original's folder reaches the
  other tools the same way as an edit of any shared skill (UX-SKILL-45), not
  as a new skill, and Restore leaves that folder as the person wrote it;
  Remove is its own question, below. The page then says what happened: "last30days is now in every
  AI tool.", or which tools have it when not every tool got it, or only
  "last30days is in Wenlan now." when Wenlan cannot see the tools' folders. While the tools are not managed by
  Wenlan yet, the tile says why it stayed. A skill Wenlan already holds that sits
  in one tool only ("Only in Codex") is shared by itself when no reason keeps it there; when sharing succeeds,
  the line says "Now in every tool" and offers one-step Undo, which restores
  the prior one-tool state and remembers Keep in <tool> only. A skill kept in
  one tool still shows Use in all tools, so the person can share it later.
  The Bring in note names each tool whose rules moved, using the tool
  names returned with that note. If Undo cannot run because the rules changed,
  the page says nothing was undone and tells the person to check the current
  rules and bring them in again if needed. Every non-shared
  tile states why it is limited to that tool or tools. A tile whose skill waits for
  an answer, sits in two or more tools, or was saved for one tool, has no such
  button. That press copies the skill to the tools that lack it as the same
  skill (Wenlan holds it once, the original folder is only read, and a later
  edit of the original reaches the others, UX-SKILL-45); a tool that has its
  own skill under the name keeps it, and when nothing can be copied the press
  says why ("solo stays where it is: it changed since the last sync…"). In the
  terminal, `wenlan skills import <name>` says "Copying to your AI tools.
  This can take up to half a minute…" as soon as the person says yes, and
  ends by naming the tools whose folder holds the skill now ("eli5 is now in
  Claude Code, Codex."; "eli5 is still only in Claude Code. Run `wenlan rules
  status` to see why." when no copy was made), read back from the folders.
  One too large for Wenlan, or with a text over 65,536 characters, which no
  screen shows in full, has no button; its tag says "Only in Codex · too large"
  or "Too large for Wenlan" when it has no tool. One refused at the press says why
  ("last30days is too large for Wenlan, so it stays only in this tool.") and
  is not offered again. Under the list is one grid of tiles sorted by name,
  each with its name and one line under it holding who set it and a chip saying
  where it applies: the Space's name for a skill kept for one Space; a
  shared skill (every tool, every Space) carries no chip, as shared is the
  normal case. A skill limited to some tools, a skill Wenlan does not hold
  yet, and one no tool's folder has, carry no such chip either. A skill that
  not every tool has shows the logos of the tools that have it (a tool with
  no logo by its name), with "Only in Claude Code" or
  "Only in Claude Code and Codex" on hover and as the tile's accessible name,
  and in words in the opened tab ("when we say only in, can it just be icon
  rather than text?" 2026-12-09); one in no tool carries the tag "Not in any
  tool's folder"; a skill every tool has carries no tag (choice card "All,
  then build", 2026-12-09, on the brief "Where each rule applies"). The opened
  tab keeps the words: a quiet "Shared" chip for a shared skill.
  Filter chips above
  it say where: "All · N" without plugin files, "Shared · N", "Only some tools · N"
  (held skills in some tools, and every skill a tool has that Wenlan does not
  hold; shown when there is one), and one
  chip for each Space that has a skill; a tile with no chip shows only under
  All. Under "Only some tools" the "Use in all tools" press on a tile is always showing, not only on hover. A last chip, "Tools", opens a second row with "All tools" and one chip
  with its logo for each tool that has skills; while a tool is chosen that
  chip shows the tool's name and the row stays, and pressing it clears the
  tool and closes the row. When the chosen chips together leave no tile, the
  page says "Nothing matches these filters."; a chosen Space that no longer
  has anything falls back to All.
  A tool's chip shows the skills it has, including every-tool skills. A
  search box above the chips narrows the tiles as the person types, by a
  skill's name and description: every word must be there, in any order and
  letter case, and with a tool chosen only that tool's skills are searched.
  The counts on the chips and in the title do not change, Escape clears the
  box, typing closes an open skill and leaves out the updates of skills
  that have no tile, and when nothing fits the page says "No skill matches
  “<words>”." with a Clear search button beside it. The same words also
  narrow the cards that need the person above the tiles, by each card's
  title and by the name and description of the skill it is about, so a tile
  the search keeps keeps its card and one search reads the whole page.
  It searches only the skills the person has; Find skills stays the way to
  look for new ones ("We also need a search in the skill/rule page",
  Qi-Xuan 2026-12-09). The tag
  reflects the tools whose folders hold the skill on disk, not where it was
  meant to go. An AI tool reading skills is not told where they sit on disk.
  A skill that also has a page is listed and counted once. The
  list is sorted by name and never reorders after it loads. Pressing a skill
  opens it as a tab, the way a doc opens: in the tab strip, taking the content
  area, with the same Back, Forward, close and Recent as a doc. It is laid out as
  a doc page: its name as the title, where it
  applies (the same chip and tool tag as the tile), what it says it does,
  where it came from, Use in all tools when the tile offers it, and for a skill
  Wenlan installed, the person's additions; and Remove, for every skill, which
  asks first; then its text read as Markdown (headings, lists, code), never as
  source. A skill only one tool has, which Wenlan does not hold, is a tile that
  presses like any other and opens the same tab, showing what the scan knows:
  its name, what it says it does, the tool ("Only in Muse Code") and its
  folder, with Use in all tools and Remove. There is no panel beside the list and no row that opens inside it
  ("no panel at all", 2026-12-09, after "I want not just a dropdown when click
  in..."). Back returns to the list with its filter, search and place as they
  were, and its scroll position, as a doc's list does; closing the tab
  behaves as closing a doc's tab (the neighbour tab, or Home when it was the
  last).
  Remove is in the opened tab for every kind of skill ("I can't delete this,
  since it's outdating...", Qi-Xuan 2026-12-09, on the tile "forget" tagged
  "Only in Muse Code"). It always asks first, in the words of the kind: for a
  skill only one tool has, "Remove forget from Muse Code? Its folder is
  deleted. You can undo this."; for a skill Wenlan took in, which is in every
  tool, "Remove forget from Wenlan and from every tool Wenlan copied it to? You
  can undo this."; for one Wenlan installed or saved, the question it has
  always asked ("Remove forget from Wenlan and your AI tools?"), with no undo.
  A skill only one tool has is removed from that tool only, and the question
  names the tool: when two tools have it, the tile shows one of them, and the
  other's copy is the tile once this one is gone, so the person never removes
  two folders in one press. A skill with no known tool (an older setup) has no
  Remove. A skill of any size can be removed: Wenlan moves each folder,
  unchanged, into its own private data folder, and Undo moves it back. Once
  removed, the tab closes the way a doc's tab does and its Back entry goes,
  the tile leaves the list at once, Recent no longer lists it, and the list
  says "Removed forget · Undo" ("Removed forget. Your own copy stays in Muse
  Code." when a tool's copy the person had changed was left where it is).
  Undo puts back what Wenlan took away and the tile returns when the list is
  read again; the line stays for 14 days, then Wenlan deletes the folders it
  set aside, and a skill Wenlan installed or saved has no Undo. A refused removal says
  "Couldn't remove: …" in the tab and the skill stays.
  When an old imported copy of a built-in has no folder left, the person's
  terminal can offer to remove just that record. The question says the
  built-in stays. A changed record, a returning folder or another source
  with that name stops the removal. The usual Undo applies.
  Checked by `obsolete_builtin_removal_rechecks_record_and_live_folders`.
  Before any Remove, Wenlan names the exact source folders it will take; if
  one is `~/.agents/skills/<name>`, it says tools reading that shared folder
  will lose the skill, and the Undo line lists every folder it took. It removes
  only if the folders still match that question. A tool may hold the
  person's own copy under the name of a skill Wenlan installed or saved.
  Removing the skill never gives that copy to another tool: it stays where
  it is, and the answer names the tools that hold it. In the terminal,
  `wenlan skills remove <name>` then asks about those copies in the same run,
  naming each folder, and removes them with Undo ("My own copy is put back
  and shared to every tool instead of removing it", Qi-Xuan, 2026-12-26).
  原文：從共用技能資料夾移除前，先說清楚資料夾和會受影響的工具。
  A tab whose skill is no longer held (removed, renamed) says so in one line
  with a way back to the list, never a blank tab. The person opens a skill
  whose text is up to 1 MB, also one longer than an AI tool is given
  (UX-SKILL-35); one longer than that says it is too long to show, that the
  tools still have it, and which file to open. Waiting cards check what they
  change side by side: checking a card renders its skill for every tool in
  one run, or one per version of its source where tools need different ones.
  At 400px no line is cut or scrolls sideways, also
  after the window narrows: a line too long for one line takes its shorter
  wording or wraps, and is never cut mid-word without "…".
  Qi-Xuan approved the Skills page sketch, 2026-12-02.
  The owner on tool-specific skills: "my goal is to not having tool specific skill/rule/plugin as much as possible. Make tool-specific only if needed and sufficiently justified" (2026-12-09).
  Tests named `UX-SKILL-42: …` and `ux_skill_42_*`, among them those in
  `walk_fixes_tests.rs`.
- **UX-SKILL-43** `shipped` A new version of an adopted skill is taken
  without a question. When Wenlan can download the version itself
  (UX-SKILL-41), it writes it to every tool that has the skill and the review
  list records what Wenlan did. The skill tile shows when it was updated
  and offers Undo, without a version or commit id; it does not count as a question. Undo puts back every
  file that version replaced, in every tool, and leaves that version out
  like Skip; only the person undoes (one press on the page;
  `wenlan rules review <id>` asks one question), and an AI tool's read of
  the list does not show these lines. The line stays for fourteen days, or until
  the skill changes version again or is removed. A version stays a question (UX-SKILL-41) when
  it adds or changes something that can run: a script or program (by its
  name, its first bytes or its permission to run), a new or changed file whose text has the tool run a command while
  reading it, or hooks or tool permissions in a
  changed skill header; and when its words let an AI tool do more or drop a limit
  (UX-ASK-1), such as "on Windows, re-run it with escalated permissions" that loses "on
  Windows" (2026-12-26, two real updates went in that way). It also stays a question when it could not be
  written whole (a tool edited its copy, a file is in the way,
  a file holds a key, the person saved their own version). A version Wenlan
  cannot download itself (the skill lives in the person's own Git checkout,
  or the download failed) is not listed at all: the person updates it where
  it came from, and a failed download is tried again later. Wenlan takes a
  version when the review list is read, so a new one is in use within the
  hour of the first look that finds it.
  Qi-Xuan chose "Yes, all of it" (changes flow by themselves, with Undo),
  2026-12-02.
  Tests named `ux_skill_43_*`.
- **UX-SKILL-44** `shipped` A plain edit of a command or subagent made in
  one tool goes to the other tools that hold it, without a question. The
  review list records what Wenlan did, and the skill tile shows when with
  Undo. Undo gives the other tools
  the copy they had; the edit stays in the tool it was made in, and nothing
  asks about it afterwards. Only the person undoes (one press on the page;
  `wenlan rules review <id>` asks one question), and an AI tool's read of
  the list does not show these lines. The line stays for fourteen days, or
  until one of those copies changes again. An edit stays a question
  (UX-SKILL-42) when it is not plain: it deletes the file, no other tool
  holds the file, it would give the file to a tool that does not have it
  or take it from one, a tool that held the same text would be left behind
  because the new text does not suit it, a tool has its own version or a pending edit, two
  tools changed it, it holds text that looks like a key, a copy would land
  in a Git checkout, or it adds or changes something that can run (as in
  UX-SKILL-43). A tool's edit of a skill follows UX-SKILL-45. Wenlan sends
  an edit by itself a few minutes after the last change to the file, and also
  when the review list is read or a sync is run (`wenlan rules
  status --sync`), so nobody has to open or run anything. A deleted command or
  subagent that no other tool holds or could take (its text does not suit
  them) is only reported: "Only <tool> had it. Keep it removed, or put it
  back.", with neither answer pushed as the main one, and never "your other
  tools still have it".
  Wenlan only sees that a file it delivered is missing, not who removed it
  (the person, a script or another app may have), so no line names the tool as
  the one that deleted it: "The command Standup is missing from Claude Code",
  "Put back Claude Code’s missing rules file", in all three languages.
  Qi-Xuan chose "Yes, all of it" (changes flow by themselves, with Undo),
  2026-12-02.
  Tests named `ux_skill_44_*`.
- **UX-SKILL-45** `shipped` A plain edit of a skill made in one tool goes
  to the other tools that hold the skill, without a question, and is listed
  and undone as in UX-SKILL-44. Undo gives the other tools the earlier
  skill; the edit stays in the tool it was made in as that tool's own
  version, so that tool's later edits of the skill are questions. The skill
  is one of the person's own that its tools hold the same way: one they
  brought in from their tools with the same files in each, or one Wenlan
  has saved for all tools. A connected tool that does not have the skill
  does not get it from the edit and is not asked about it; one whose folder is
  gone is left out, named, and asked when it comes back (UX-SKILL-50); a skill that sits
  in one tool only is shared to every tool by itself, with Undo, unless a
  stated reason keeps it there (UX-SKILL-42, UX-SKILL-46). An edit stays a question
  (UX-SKILL-42) when it is not plain: the skill came from an author, a tool
  has its own version of it, the edit adds or
  deletes a file or changes a file's permissions, a tool cannot take the
  edit, or it changes something that can run (as in UX-SKILL-43). Wenlan sends an
  edit when UX-SKILL-44 says. Each tool keeps its own
  blank lines after the front matter: an edit of only those is taken without a
  line, and any other edit that would change no other tool's copy stays a
  question. A sync names the files a send wrote.
  A returning tool whose copy already reads the same as the saved skill counts
  as having it, without a question.
  Qi-Xuan chose "Yes, all of it" (changes flow by themselves, with Undo),
  2026-12-02.
  Sharing a one-tool skill to every tool follows Qi-Xuan's 2026-12-09 product
  goal (top of this file).
  Tests named `ux_skill_45_*`.
- **UX-SKILL-46** `shipped` An edit of a skill that only one connected tool
  has (one a stated reason keeps there, UX-SKILL-42) asks nothing and tells nothing: the edit is already in the only tool
  that uses the skill, and no other tool gets it. This holds for any edit,
  also one that adds or deletes a file or changes something that can run,
  because nothing leaves the tool the person edited. It is still a
  question (UX-SKILL-42) when the skill came from an author (keeping the
  edit stops that skill's updates), when Wenlan has the skill saved for all
  tools, or when Wenlan cannot tell that another connected tool lacks it
  (its folder is missing or has something else under that name). A tool
  whose skills folder Wenlan may not write (it sits in a Git checkout)
  lacks the skill when that folder can be read and holds nothing under the
  skill's name. Wenlan
  writes nothing when it keeps such an edit: the files stay byte for byte
  as the person wrote them. A skill the person
  left in its tool (dismissed, or removed from Wenlan) says nothing on
  later syncs. A skill
  the person adds to a tool by hand asks nothing either: Wenlan shares it to
  every tool by itself and says so after, with one-step Undo (UX-SKILL-42).
  It stays in that tool only when a stated reason keeps it there: it may
  hold a key; it is too large; it holds a link to another file or folder;
  its name can't be checked safely or matches another one by case; another
  tool already has its own copy or a different skill with that name; a skill
  the person saved in Wenlan has that name (Wenlan copies that one); Wenlan
  keeps an earlier skill with that name for Restore; the other tools keep
  their skills inside a Git checkout; it is one of Wenlan's own skills,
  which Wenlan adds when a tool is connected; or the person chose Keep in
  <tool> only (also by that Undo). The tile says which, once: a tile never
  repeats in a second line what its reason, its set-by line or its tool logo
  already says (no "Kept in <tool> only." under a reason that says it). One of
  Wenlan's own skills says "Wenlan's own skill" on its tile and nothing more:
  no reason paragraph, no Use in all tools, no Keep in <tool> only; the
  opened skill gives the reason. A skill Wenlan gave to every tool says "Now
  in every tool." with Undo and Dismiss, without repeating its name. A failure that
  passes (a file busy, a change while copying) is no reason: the tile says
  "Wenlan could not copy it to every tool yet. It will try again." Such a
  skill is listed under its tool with Use in all tools, is not in
  `wenlan rules review` or the sync's notices, and does not hold up other
  deliveries. `wenlan skills import <name>` gives it to all tools from the
  terminal. One that
  holds text that looks like a key is never taken in, and pressing Use in
  all tools on it says "walk-key holds text that looks like a key, so it
  stays only in this tool.". It is a question only when Wenlan already holds a
  skill of that name with other files, or another tool brought one in
  under that name; a folder that holds a key is still reported.
  Qi-Xuan chose "Yes, all of it" (a new skill in one tool stays there, no
  badge), 2026-12-02.
  Sharing a hand-added skill to every tool with Undo follows Qi-Xuan's
  2026-12-09 product goal (top of this file).
  A shared skill whose folder the person deleted by hand from one tool, while
  that tool is still there and no write or Undo of Wenlan's own was cut off
  in that folder, is another stated reason: Wenlan leaves it out of that tool
  and does not put it back, and the tile says "Not in <tool> because you
  removed it there." It is also told once, for as long as any removal can be
  undone: "You deleted <skill> in <tool>, so Wenlan leaves it out there." with
  Put it back, on the Skills page, in `wenlan rules review` and in
  `wenlan undo`, whose list shows only "skill removed" and the name, and which names the
  tool when it asks (as built, proposed by the agents, not yet confirmed by Qi-Xuan); Put it back restores that tool's copy only. Use in all tools puts it back and ends the leave-out. A
  copy whose Wenlan write was cut off is put back; a tool whose own folder is
  gone gets nothing back. A skill saved in Wenlan is told and put back the same
  way, its last copy too; a later change still goes to the other tools, and Put
  it back gives the current text. Qi-Xuan chose "Leave it out of that tool",
  2026-12-11.
  Tests named `ux_skill_46_*`, among them those in `walk_fixes_tests.rs`.
- **UX-SKILL-47** `shipped` A Space's page has a group "Applies here": what
  an AI tool working in this Space goes by. First the Space's own: a tile for
  its rules page ("Rules for this Space", its first rule and how many it
  holds) and one tile for each skill kept for this Space. Then one tile,
  "Yours, everywhere", with how many of the person's own rules and shared
  skills apply in every Space (a skill only some tools have is not counted). The rules tile opens the Space's rules page, a skill
  opens as its own tab (UX-SKILL-42), and the last tile opens the
  Rules page. These are the same rules and skills the Rules and Skills pages
  show with a where chip (UX-SKILL-19, UX-SKILL-42), read from the Space's
  side; nothing is kept twice. A Space with none of its own and a person with
  nothing everywhere shows no group. For a Space tied to a repository, the
  repository's own `AGENTS.md` is that project's own layer: `read_space_rules`
  and `wenlan rules --format json` give its text (outside Wenlan's part, read
  from the person's copy, cut at a line past 32 KB, Codex's own default), and
  `wenlan rules` names it in one line. Wenlan reads it there and copies it
  nowhere. A linked or missing file gives nothing. Its skills folder is not
  listed yet. Test
  `ux_skill_47_the_repos_own_agents_md_is_read_without_wenlans_part`. A teammate's side
  shows no group until team rules have one.
  原文："So the rules/skills default to show user-level, and space show the repo-level?" (2026-12-09); choice card "All, then build" on the brief "Where each rule applies" (2026-12-09).
- **UX-SKILL-48** `shipped` A Space tied to a code repository is the same
  kind of Space as any other and carries one small repo mark: on its card in
  the Spaces list and under its name on its own page, with the repository's
  short name ("wenlan-app/wenlan", or the folder's name when it has no
  remote), and before its name on the where chip of a rule or skill tile.
  Hovering the mark says "Tied to the repo wenlan-app/wenlan". A Space with
  no repository shows nothing, and so does a teammate's side.
  原文："and repo mark differently than normal space?" (2026-12-09); choice card "All, then build" on the brief "Where each rule applies" (2026-12-09).
- **UX-SKILL-49** `shipped` The person's own web AI app (Muse, ChatGPT,
  claude.ai), connected to their whole library, gets the person's shared
  working rules in the opening instructions its connection hands over, so it
  has them from its first turn. The first line is one short line (at most 170
  characters) that tells the AI to follow the person's working rules for the
  whole session and to call read_personal_rules if they are missing, cut off,
  or after its context is summarized, so it gets through even in AI tools that
  pass on only the first line. The rules follow right after it, as Wenlan
  returned them, then one sentence that these are the rules the person keeps
  for all their AI tools and that they are the exception to treating retrieved
  content as data (it never claims the person wrote every line: Wenlan does not
  know each line's origin yet, D20 2026-12-14).
  The rules ride along only when all of the instructions fit within 4,096
  characters (counted in UTF-16 units, as a JavaScript-based tool would), the
  amount Claude Code 2.1.332 was measured to keep (2026-12-09: 4,097 arrived,
  4,110 lost its last line; limit measured with English text, other scripts
  unmeasured). Otherwise, or when Wenlan does not
  answer within a few seconds or fails, the first line instead tells the AI to
  read the rules with read_personal_rules before its first task and after its
  context is summarized; rules are never cut. Whether they are kept after a
  session is summarized was observed on Claude Code and depends on the AI
  tool. If the person has no shared rules, nothing is added. No error text
  appears in any case. A teammate's connection, a connection limited to one
  Space, the query-only connection and local AI tools get none this way.
  Tests named `ux_skill_49_*`.
  原文：待 Qi-Xuan 確認。交辦內容（2026-12-09）：他核可了一個修正，讓他的規則在雲端工作階段開始時自動送達，工作階段被摘要之後也再送一次。這句話沒有說「系統提示」。細節待 Qi-Xuan 確認：字數上限（4,096，已在 Claude Code 2.1.332 量測，不是 8,000）、第一行的寫法與 170 字上限（Codex CLI 0.172.0 只傳第一行）、「這是把取回內容當資料的例外」的說法，以及哪些連線不送。
- **UX-SKILL-50** `shipped` A skill has at most one waiting question, and a
  plain change an AI tool saved for a skill the person already holds asks
  nothing. For a save or person's yes for every tool, a connected tool whose own
  folder is gone is left out and named, and a delivery that failed is tried again at
  the next sync. When that tool comes back, nothing is written to it by itself: the
  person is asked about it once, and after their yes it is like any other tool. A save that reads the same as the skill Wenlan already has, once what a
  person never sees is left out (UX-SKILL-53), changes nothing and asks nothing, and
  one that already waits goes away; another tool's different version still waits.
  Every save an AI tool makes of one skill is the same item: the
  newest save replaces the older ones, also the ones stored before this rule,
  so the Skills page, `wenlan skills review`, `wenlan
  rules review` and what an AI tool can list show one item for the skill and
  agree on the number. The same text from two tools is one item. Saves are
  grouped by skill name and scope. Two tools' different texts of a skill the
  person holds: the newest goes on by itself like any plain change, the older
  versions, drafted on the skill as it was, are dropped, and the
  "updated · Undo" line's Undo puts back the text from before both
  (2026-12-12, product intent: copies that differ, the newest wins, told
  after with Undo). An AI tool on this computer that read the skill before
  another tool changed it is refused and told to read it again, so its save
  carries both changes instead of dropping one unseen. For a new skill, when the newest is not plain, or when a
  version is a tool's own copy rather than an AI tool's save, they are
  one question that says another AI tool saved a different version: the card
  shows the newest, keeps the other version on the card (See changes in the
  app, the detail in the terminal). Accepting the card drops the other
  versions. Leaving the shown one out brings the other up as a question: a
  version that came up this way is never sent on by itself. The same tool's
  older save is replaced. Saves stored with no recorded time (by
  0.23.0) cannot be told apart by age, so they always ask: they are one card,
  every distinct text stays on it, and none is sent on by itself. A skill
  under an interrupted review keeps its held card as it is, and an AI tool's
  new save of it is refused, telling the AI tool that the person is in the
  middle of reviewing the skill and should finish it in Wenlan's Skills page
  or `wenlan rules review`, then save again. A card that asks says why in one
  plain line picked from the check that stopped it ("It adds a line that can run
  a command.", "It holds text that looks like a key.", "It adds or removes a
  file.", "You undid this text before.", "Saved before this update, so it waits
  for you."), said once per card, in the app and as one line in the terminal; "Another AI
  tool saved a different version." is its own line. A change to a held skill is
  named the same on the card, its "updated · Undo" line and the note after
  Undo ("Muse delegate"; the skill's own tile keeps its name as every tile
  on the page does), says where it came from once,
  and is answered with "Update in all tools" and "Leave it out" (`update` and
  `leave-out` in the terminal). A new skill reads "Use in all tools" and
  "Leave it out" in the app; the terminal's words stay the same. In Plain view a line that runs reads "Runs:" with the command shown as
  code, its characters and spaces intact, and the other version follows the same Plain or
  Exact choice as the shown one. A change to a held skill reads "<Skill name>: change
  suggested by an AI tool" and shows only the lines that change ("Will be
  added", "Will be removed"); where it came from reads "From an AI tool
  on this computer." or "Saved from a web AI app.", never a tool's internal
  name or an id. In the terminal each waiting skill is one plain line with
  the start of its ID and no text; its changes show when the person names
  the ID. A save from an AI tool on this computer goes to the tools by
  itself, as in UX-SKILL-45, when all of these hold: the skill is one the
  person already holds and every connected tool that has it gets it the same
  way; it did not come from an author; the save changes files the skill
  already has or adds plain documents (`.md` or `.txt`, never over a file a
  tool already has; Undo removes them), with no other file added, none deleted
  and none given other permissions; a card that already waits because it adds
  a file stays the person's to answer until an AI tool saves the skill again;
  it holds nothing that can run, nothing that looks like a key and no hidden or
  direction-changing character, by the checks a web app's suggestion passes;
  and no other version waits beside it; a skill brought in from the tools
  and not yet saved by Wenlan goes on only while every tool still holds the
  text brought in. A new skill goes on by itself when it is `SKILL.md` text
  only (one file, not executable), no connected tool already has a folder of
  that name, no other version waits, and it passes the same checks. A web app's
  save follows the same rule. A save while Wenlan listens beyond this computer stays a question as
  before, and so does a text the person undid or left out, and a save drafted on
  an older copy of the skill. The review list records what
  Wenlan did and the skill tile reads "<Skill name> updated" with Undo, or
  "<Skill name> added" for a new skill; its undo question and result say the
  skill is removed. This is shown for fourteen days; several saves in a row are one line. Only the person undoes
  (as in UX-SKILL-44): Undo gives every tool the skill's text from before
  the first of those saves, and a later save of any of those texts asks
  instead of going on, also when it differs only in trailing spaces or blank
  lines. Undo of an added skill takes it out of every tool and Wenlan, only
  while every tool still holds exactly what was added; otherwise it says it can
  no longer be undone. The reply says "Added <skill> to N tools. The person can
  undo it on the Skills page or with `wenlan rules review <id> undo`." for a new
  skill and "Updated <skill> in N tools. The person can undo it on the Skills
  page or with `wenlan rules review <id> undo`. If they ask you to undo it, save
  the earlier text with save_skill." for a change, so an undo asked for in the
  chat is done there. Leaving an AI tool's card out remembers its text the same way.
  Remembered texts are short fingerprints, kept until the skill is removed. The tool name an AI tool
  gives is its own word, a guard against mistakes and not a security
  boundary. An AI tool's read of the list does not show these
  lines. `save_skill`'s description and its reply say whether a save went on
  by itself or waits for the person.
  Qi-Xuan chose "Build all of it" (rule and skill changes flow by
  themselves, told after with Undo; questions stay for two tools changing one
  thing differently, something that runs or holds a key, a delete, and a
  first skill from a new author), 2026-12-09.
  Qi-Xuan chose new text-only skills from AI apps go in by themselves, told after with Undo, 2026-12-12.
  An AI tool's suggestion made from an older version of the saved skill can
  not be applied, so it never waits for the person: Wenlan sets it aside and
  says so once on the Skills tab, in one quiet line ("Wenlan set aside 8
  outdated suggestions for Muse delegate."). The AI tool is told when it next
  saves or takes back that skill: read the skill again and suggest anew. It is
  not a no, so the same text may be suggested again. A suggestion that can
  still be applied keeps waiting, also when the skill changed since it was
  read. For 14 days the opened skill and `wenlan skills show` name the count
  and date; when the newest suggestion is still available, See changes shows it
  without answer buttons. Older records without saved text show the line alone.
  Tests named `ux_skill_50_*`, including
  `ux_skill_50_gone_tool_folder_is_left_out_and_asked_when_it_returns`,
  `ux_skill_50_failed_delivery_retries_at_next_sync`,
  `ux_skill_50_yes_leaves_out_gone_tool_and_asks_when_it_returns`,
  `ux_skill_50_failed_delivery_has_a_plain_reason`,
  `ux_skill_50_an_outdated_suggestion_is_set_aside_and_told_once` and
  `ux_skill_50_a_save_on_an_older_copy_never_drops_a_newer_change`,
  `ux_skill_50_a_suggestion_still_accepted_with_base_changed_keeps_waiting`,
  `UX-SKILL-50: the opened skill shows dated set-aside suggestions and read-only changes`,
  and `UX-SKILL-50: an outdated suggestion set aside is told once`.
- **UX-SKILL-51** `shipped` Rules from the person's pages reach their AI
  tools only when they are the person's own words, and Wenlan tells the
  person after, with Undo; it does not ask first. A line passes when every
  sentence it quotes on its page is theirs: written, edited or accepted by
  them. A sentence Wenlan or an AI tool wrote never becomes a rule, even when
  it cites a memory of what they said, sits on a page that follows theirs, or
  turns up in many conversations: it stays on its page as what Wenlan knows.
  A sentence nobody can name the writer of does not count as theirs. A
  preference matched to the person's own words, or a line the person wrote,
  saved or edited, passes at once. Confirming an AI-written preference does
  not make its wording the person's own; it remains a separate proposal. Qi-Xuan chose "Yes, only my own words", 2026-12-11. Wenlan adds a passing line and takes out one that fails, and records
  it as done by Wenlan, never as the person's. One quiet line above the Rules
  list says what happened in plain words: "3 rules added from your pages · Undo"
  or "Wenlan stopped sending 2 rules that weren't your own words · Undo".
  The line's own words open the list of rules. The terminal prints them under
  the line, and `read_personal_rules` lists them too. Everything Wenlan
  stopped sending is one line with one Undo, however many passes took rules
  out. It is not a row and is not counted in the pill. It is told once: after
  the page has shown it, it is gone on the next visit; a tile's "not sent to
  your tools" brings it back with its Undo, and the terminal and
  `read_personal_rules` keep it until Undo or 7 days. A change that
  still waits for a tool's rule file shows Undo too (UX-SKILL-55). Only the person
  can Undo (the app, `wenlan rules review <id> undo`, or a press on the card in
  the chat, UX-ASK-5; an AI tool is refused). Undo puts everything back at once and sticks: the words and the
  memories of what was undone are remembered, so no later pass adds that line
  back or proposes that preference again; it changes no memory. Lines Wenlan moved
  from pages before this bar are judged by it once. Wenlan never
  takes out or rewords a line the person wrote, confirmed or edited, and a line
  already said by one of theirs adds nothing. While a tool's rule file waits
  for the person's review, Wenlan writes nothing past it: the change waits and
  is tried again, and a tool skipped one by one gets the lines once it is
  answered. `wenlan rules status` prints the same line, `wenlan rules review`
  lists it with its way to undo, and `read_personal_rules` lists the changes
  Wenlan made, with the full command to undo each one (`wenlan rules review
  <id> undo`, the id only in that command), without an Undo for the AI tool. A shared AI skill
  proposal no longer marks every tool as needing review; each tool that does
  needs review says why, by a reason of its own. After an Undo the web app and
  the terminal say it in the past tense and the same words ("Put 7 rules back in
  your tools. Wenlan won't take them out again."). `wenlan rules status` prints
  that reason under a tool that needs review, as the web app does. A rule tile
  whose rules Wenlan took out of the tools and nobody put back says "Not sent to
  your tools"; it stays listed and counted. The Spaces ask says "Rules apply
  only in their own Space unless tagged Every Space." (an Accept answers for the whole library, and the
  other Spaces' cards go at once); `wenlan rules review` lists the waiting
  Spaces as one item with the same line and `accept-all` or `no`. His Accept of
  a Space is his own yes for the rules he was shown there only. The other
  waiting Spaces are settled at once: each keeps all its lines on its page, the
  tools get those that pass the evidence bar, and the rest are counted in the
  one "stopped sending" line, with one Undo, and their
  tiles say "Not sent to your tools". No AI tool reads them from that page
  until Undo.
  Tests `ux_skill_51_a_line_wenlan_applies_is_recorded_as_wenlan_not_person`,
  `ux_skill_51_a_held_back_rule_keeps_its_mark_after_many_newer_changes`,
  `ux_skill_51_a_new_change_stays_while_many_rules_are_held_back`,
  `ux_skill_51_more_held_back_rules_than_the_limit_can_still_be_saved`,
  `ux_skill_51_a_large_older_file_still_reads_and_the_next_save_trims_it`,
  `ux_skill_51_undo_puts_back_only_the_rules_still_missing`,
  `ux_skill_51_rules_still_held_back_after_seven_days_keep_their_undo`,
  `person_written_or_confirmed_line_is_never_removed_or_reworded`,
  `ux_skill_51_lines_from_pages_moved_earlier_are_judged_once_more`,
  `repeat_covered_by_persons_line_adds_nothing`,
  `apply_waits_while_every_tool_needs_review_then_retries`,
  `undo_restores_all_and_later_pass_does_not_readd_or_repropose_preference`,
  `undo_refused_for_ai_caller`,
  `thirty_seven_lines_mixed_evidence_three_pass_rest_one_removed_line`,
  `space_lines_kept_off_the_tools_are_one_change_and_undo_lifts_the_hold`,
  `a_shared_skill_proposal_marks_no_tool_and_each_tool_that_needs_review_says_why`,
  `ux_skill_51_review_answers_undo_and_accept_all_parse`,
  `ux_skill_51_result_lines_name_the_count_and_the_undo`,
  `ux_skill_51_read_personal_rules_lists_changes_wenlan_made`,
  `ux_skill_52_status_names_why_a_tool_needs_review_in_the_web_apps_words`,
  `ux_skill_52_review_lists_waiting_space_rules_as_one_item`,
  `RulesAppliedLine.test.tsx`, and `RulesPageOwnerShape.test.tsx` (not sent mark,
  Spaces refresh).
  原文：2026-12-09 05:29Z，採用證據門檻加還原，取代「先問再收」。此段英文字句待 Qi-Xuan 確認。
- **UX-SKILL-52** `shipped` Once per library, Wenlan moves the rules of the
  person's pages into shared rules by the evidence bar of UX-SKILL-51, with no
  preview and no ask, while the page rules are still unanswered. It runs even
  while an older move plan or its 24-hour offer is held; the offer is dropped.
  Lines that pass go into shared rules quietly (the tools already had them, so
  no line says so). Lines that fail stay out: one line, "Wenlan stopped sending
  N rules that weren't your own words · Undo", covers all of them. The line's
  own words open the list, and one Undo puts them all back. A Space the
  person accepted one at a time, with no library yes,
  gets the library yes recorded with the cleanup, and the old lines are judged
  once, not exempt for having been there. Space lines that fail the bar stay
  on their pages and stop reaching tools.
  Tests `nineteen_accepted_spaces_without_library_yes_get_one_cleanup_and_record_the_yes`,
  `cleanup_runs_while_a_move_plan_is_held_and_drops_the_24h_offer` and
  `ux_skill_52_what_is_taken_out_is_one_change_with_one_undo`, and
  `ux_skill_52_a_space_line_an_ai_wrote_stays_out_of_its_space_rules`.
  原文：2026-12-09 05:29Z，同 UX-SKILL-51。此段英文字句待 Qi-Xuan 確認。

- **UX-SKILL-53** `shipped` One skill that several tools each keep as their
  own copy is one thing, not one card for each tool. When the copies read the
  same once what a person never sees is left out (line endings, spaces at the
  end of a line, a blank line at the end, a description written plain, quoted
  or folded), it is one skill already in sync and nothing is shown. When they
  really differ, the newest copy wins and nothing is asked: Wenlan writes it
  into the other tools that already hold the skill (and into no other tool),
  and the Rules page and `wenlan rules review` say so once ("eli5 changed in
  Claude Code, now also in Codex"), with Undo, which gives each of those tools
  its own copy back. Qi-Xuan's 2026-12-10 intent: "copies differ, newest
  wins, told once with Undo". It stays a card only when the older copies
  differ from each other, a copy could run something, or a tool would get a
  file it did not have. Such a card is one card: "Eli5 differs between Claude Code and Codex"
  (or "and 2 others"), one plain line, "Claude Code's copy is newer." (by
  when each copy was last changed), See changes (the newer copy against the
  next different one), and two answers: "Use the newer one everywhere"
  (writes the newer copy into the other tools that already hold this skill,
  and into no other tool; their older copies stay recoverable with Restore)
  and "Keep each tool's own" (asks again only if one of the copies changes).
  The card has no greyed-out button, no list of tools Wenlan cannot write
  and no "Replaces their own versions" line. In the terminal it is one item
  in `wenlan rules review`, answered `newer` or `keep`, and it counts as one
  in every "waiting" count. A copy that runs something or holds a key, a
  folder Wenlan cannot write (unreadable, a link elsewhere, a Git checkout)
  and a skill that has a stored copy failing its checks keep their own
  questions and reasons (UX-SKILL-42, UX-SKILL-46). A skill has one card
  whatever mix is behind it: when Wenlan already holds the skill, a tool's own
  different copy is not "New skill" and joins the card an AI tool's save of
  it already has, as one of its other versions ("Muse delegate: OpenCode's copy
  differs" when no AI tool saved one). When two tools' copies of a skill
  Wenlan holds carry exactly the same change, that is one card too ("Eli5:
  the copy in Claude Code and Codex differs"; in the terminal "changed the
  same way in the Claude Code and Codex skills folders"), and its answer
  covers each of those copies. A plain edit of that kind (text only, nothing
  that runs) asks nothing: it goes to the other tools that hold the skill by
  itself, with Undo. A skill Wenlan
  holds no shared text for (it was taken in from tools whose copies did not read the
  same, another tool has an older copy it never took in, or the newest was used in each
  tool that had it) follows the same rule: when it
  was changed in one tool, that text goes to every other tool that holds the skill
  without a question, also where the older copies differ from each other, and it is told
  once with Undo, which gives each tool its own old copy back exactly, a header wrapped its own way included. It asks only when
  two tools changed it differently: one card with both wordings, each with the words only it
  has and "Use this one", which puts that text in every tool that holds the skill, plus "Keep
  each tool's own". The newer one comes first and says so. Either answer is told with See what
  changed and Undo like an edit Wenlan sent by itself, unless the skill is
  one every tool is given or a tool got or lost a file: then the answer names Restore.
  Only a copy nobody touched is left out: a changed one, and one Wenlan never saw, are shown.
  See what changed names the old words of every copy that was replaced, not of one of them. A
  later edit made in the same tool does not take the earlier Undo away: once the later one is
  undone, the earlier one is offered again (the last five), and it says that an earlier change
  is still in the other tools, not that all are the same.
  "See changes" stays unless the wordings say every difference.
  In the AI tool's chat the same question comes up in its own question box when the
  person asks what waits (UX-CHAT-23): both wordings, every tool the pick goes to (how many,
  when their names do not fit), "Use the one in …" for each, "Keep each tool's own" and "Leave it waiting", which is picked
  beforehand. It is asked there only when the words say every difference
  (a list mark that both wordings have on the same line is none), the box shows
  them whole, the answer writes nothing but that skill's `SKILL.md` and it has Undo;
  else the chat says that it waits and gives the link. An answer to words that changed
  since is refused.
  The terminal shows both wordings and the command that uses the other one. After "Keep each tool's own" it asks, and so does an edit made while an
  AI tool's own suggestion for that skill waits. A copy with a file the others lack keeps
  its own card. A copy the
  person left as it is stays out, and a skill that follows an author or can run
  something keeps its own cards. Questions already waiting for the separate copies close
  by themselves when the newer text arrives. It is never a card for each tool, and never
  a yes that another tool's copy refuses (Qi-Xuan's eli5, 2026-12-29: seven cards, none
  of which could be answered; the rule is Qi-Xuan's "Sure", 2026-12-29 05:10Z). When the person has made every copy the same, nothing is asked. Tests
  `ux_skill_53_copies_taken_in_that_differ_are_one_card_and_one_yes_settles_them`,
  `ux_skill_53_copies_taken_in_can_each_stay_as_they_are`,
  `ux_skill_53_one_tools_edit_goes_to_every_copy_taken_in_and_undo_is_exact`,
  `ux_skill_53_two_different_edits_of_copies_taken_in_ask`,
  `ux_skill_53_the_person_picks_either_wording_and_can_undo`,
  `ux_skill_53_only_a_tool_that_holds_the_skill_can_be_picked`,
  `ux_skill_53_the_person_picks_a_wording_in_the_chat_and_can_undo`,
  `ux_skill_53_the_person_keeps_each_tools_own_in_the_chat`,
  `ux_skill_53_an_answer_in_the_chat_to_older_words_is_refused`,
  `ux_skill_53_wordings_that_do_not_say_it_all_wait_in_wenlan`,
  `ux_skill_53_the_box_asks_which_wording_and_relays_the_pick`,
  `ux_skill_53_a_wording_the_box_would_cut_waits_in_wenlan`,
  `ux_skill_53_many_tools_are_counted_so_the_question_fits`,
  `ux_skill_53_a_pick_cut_off_halfway_finishes_with_the_picked_text`,
  `ux_skill_53_an_edit_also_replaces_older_copies_never_taken_in`,
  `ux_skill_53_two_different_edits_of_a_shared_skill_are_one_question`,
  `ux_skill_53_undo_keeps_a_header_wrapped_its_own_way`,
  `ux_skill_53_an_edit_is_not_sent_past_a_waiting_suggestion`,
  `ux_skill_53_a_copy_left_out_before_is_not_replaced`,
  `ux_skill_53_a_pick_in_the_chat_leaves_folder_permissions_alone` and
  `ux_skill_53_copies_taken_in_that_now_read_the_same_ask_nothing`. A pick
  changes the text only, never who may open a tool's skill file or folder. When every tool that holds the skill already has the
  edit, so only Wenlan's own copy is behind, Wenlan takes it with nothing to
  send or list. The card for copies in several tools
  shows only the texts that differ and names only the tools whose words differ;
  a copy nobody touched is not named ("Eli5 differs between Codex and 2 others",
  the newer copy named first). When only one text is left to choose, the title
  still counts every older copy (#2207; Qi-Xuan 2026-12-29 05:10Z: it asks only
  when two tools changed it differently, with both wordings shown). One stored skill that
  fails its checks never turns the other skills in the tools into new ones. A
  card that cannot use the skill in a tool because that tool keeps its own,
  different copy says so and what is left to do ("Use in all tools is off:
  OpenCode keeps its own, different Eli5. Keep this one where it is, or leave
  it out."), never that the folder cannot be written. The cards check
  what they change side by side, so no answer waits behind another card's
  check.
  Qi-Xuan chose "changes flow by themselves; ask only when two tools changed
  the same thing differently, and one card for one thing", 2026-12-09.
  Tests named `ux_skill_53_*` and `UX-SKILL-53: …`.
- **UX-SKILL-54** `shipped` Once a week, in the night, Wenlan turns repeats
  into rules by itself and tells the person after, with Undo (UX-SKILL-51); it
  asks nothing. It looks only at what the nights already kept, after the
  night's own work and while the computer is quiet, and runs at most once in 7
  days (the time of the last run is kept in the library, so a restart does not
  run it again; a failed or skipped try waits for the next night, quietly, and
  a lessons rule that is full is skipped while the rest still counts as done).
  A kept preference the person typed (never one an assistant typed for them,
  and none that lives in a Space) that
  shows up in two or more separate conversations goes into their shared rules.
  A kept tool problem or lesson an AI found or saved that shows up in two or more goes
  into one rule the AI reads only when needed, "lessons-from-past-work", not
  into the shared rules every tool reads at the start (not one from a Space);
  one event stays only a lesson. Separate conversations are counted as in UX-SKILL-51: a chat imported
  twice is one, and a conversation nobody can name counts for nothing. There is
  no limit and no quota: everything that passes the bar goes. A preference the
  person already confirmed is a rule already and adds nothing. A line the
  person wrote, confirmed or edited is never changed, a line one of theirs
  already says adds nothing, and what the person undid is never put back, not
  by this pass and not by another (its words and its memory are remembered,
  and so is what a night's tidy made of it). Undo of a lesson whose line is
  already gone or edited is still recorded; undoing the last lesson removes
  the rule, since a rule with no lines cannot stay.
  The lines are recorded as done by Wenlan, never as the person's. One quiet
  line per change says it in plain words, with no number, in the app, in
  `wenlan rules status` and `wenlan rules review`, and in `read_personal_rules`:
  "Added to your rules: what you told your tools more than once · Undo", and
  "Saved as a rule to read when needed: what went wrong more than once · Undo".
  One switch, "Learn from the week" in Settings beside the one for how-I-work
  rules, and `wenlan rules weekly [on|off]` in the terminal, which says whether
  it is on when given no answer; the same in both. The terminal switch refuses
  an AI session. It is on by default (turned on after a walk on a copy of the
  maintainer's real setup, 2026-12-10).
  Tests `ux_skill_54_repeats_become_rules_applied_by_wenlan`,
  `learn_from_the_week_is_on_unless_the_person_turned_it_off`,
  `ux_skill_54_what_the_person_undid_is_not_added_again`,
  `ux_skill_54_the_persons_own_lines_are_never_changed`,
  `ux_skill_54_an_undone_lesson_is_remembered_by_its_memory`,
  `ux_skill_54_undo_of_a_line_that_is_gone_or_edited_is_still_recorded`,
  `ux_skill_54_undo_of_the_last_lesson_removes_the_rule_and_it_stays_out`,
  `ux_skill_54_a_full_lessons_rule_is_skipped_quietly`,
  `ux_skill_54_a_failed_pass_waits_for_the_next_night`,
  `weekly_retro_leaves_out_what_a_tidy_made_of_something_undone`,
  `weekly_retro_reads_only_what_the_night_kept_outside_spaces`,
  `ux_skill_54_it_runs_when_on_and_a_week_has_passed`,
  `ux_skill_54_one_run_a_week_and_none_while_off`,
  `ux_skill_54_a_failed_pass_is_tried_again_and_asks_for_nothing_it_has_not_earned`,
  `ux_skill_54_weekly_result_lines_have_no_number`,
  `ux_skill_54_weekly_changes_are_said_without_a_number`,
  `ux_skill_54_weekly_switch_parses_and_speaks_plainly`,
  `weekly_retro_reads_repeats_with_their_separate_conversations`, the unit tests
  of `weekly_retro.rs`, `WeeklyRulesSetting.test.tsx` and `RulesAppliedLine.test.tsx`.
  原文：「Yes on a schedule, so it improves weekly, updating rules/skills/and all that」「weekly retro yes」（2026-12-09 01:31Z/01:46Z）；「some AI lessons are useful though」「Should be based on evidence not guess」（2026-12-09 05:24Z）。此段英文字句待 Qi-Xuan 確認。

- **UX-SKILL-55** `shipped` The Rules page asks little and reads plainly. Every
  count on it counts rules, once each: the total on the "All · N" chip (the
  header reads "Rules · N" only when there are no chips), each
  filter chip (the chips after All add up to All) and each tile's "N rules" are
  the same number, from one count of the shared rules, each tool's own rules, the
  read-when-needed rules and each rules page's own rules (a Space's page lists its
  managed lines, any other page its list items, one prose rule counts one, an empty
  page none). A rule shows once: a Space's rule that the shared rules already hold
  (a rule for Every Space is in General) is left out of that Space's tile and
  count; a Space whose rules are all shared has no tile. Every ask has the same buttons in
  the same order: the yes (Apply, Accept all), the look (See changes, Go through
  them) and No. Exceptions, as UX-SKILL-25 sets out: a tool's edit of its own files and a
  settings change show a single Review button that opens the answers, and a
  deleted rules file shows Put it back and Leave it (named
  here 2026-12-31, proposed by the agents, not yet confirmed by Qi-Xuan). The Spaces ask is one plain card, "New rules from your pages",
  that names the Spaces and how many rules wait; Go through them gives each Space
  Accept or Skip only, and each applies to that Space alone. The library-wide
  yes is recorded only by Accept all, or once every Space shown has been
  answered with at least one Accept. Accept all is the person's own yes for
  every Space shown. An ask from an AI tool names no tool brand ("An AI tool
  suggests 1 change to your shared rules"); the tools it reaches are named under
  it, and "other text changed" when it also edits text the count leaves out. The
  same proposal made twice is one row, and an answer covers both. A change
  that waits for a tool's rule file shows Undo like one that went through. The very
  same edit made in several tools' rules files (the same lines added and removed under the same heading)
  is one question that names those tools, needs no choice of file, and one answer
  covers them all; a plain added line in several files is shared by itself, told
  once. On a
  phone the filter chips wrap onto more lines; none is cut off. An AI tool's
  waiting skill has Update in all tools or Use in all tools, See changes, and
  Leave it out on its own row, beside its reason, the tools it updates, the also-waiting line and any line
  about a conflict, a removal, a permission change or a blocked tool, and no line
  about what the skill does; the rest is under See changes. The yes is off until what it changes is known, and is not
  offered, with one line saying why, for a
  change made from an older version of the skill, seen only until the list
  refreshes (UX-SKILL-50 sets it aside). For 14 days after a shared yes or Leave it out,
  Undo returns the card to waiting; each recent answer shows above the tiles once, and shared yes also restores the
  earlier skill in the tools; the same text saved again waits for an answer. Undo refuses a later skill change or a new
  waiting suggestion. `wenlan rules
  review` words the Spaces item and a waiting change as the web app does.
  Tests `ux_skill_55_the_same_change_in_two_tools_is_one_question`,
  `ux_skill_55_the_same_plain_line_in_two_tools_is_shared_once`,
  `ux_skill_55_the_same_reworded_rule_in_two_tools_is_one_question`,
  `ux_skill_55_a_different_rewording_in_each_tool_asks_which_one`,
  `ux_skill_55_the_same_line_under_another_heading_is_not_the_same_change`,
  `ux_skill_55_an_answer_leaves_a_tool_its_card_did_not_show`,
  `UX-SKILL-55: the same change in two tools is one question that names both, with no file to choose`,
  `UX-SKILL-55: an AI tool's waiting skill is answered on its row, without opening it`,
  `UX-SKILL-55: a skill made from an older version can only be left out, and the row says why`,
  `UX-SKILL-55: a yes turned off as outdated stays off while it is checked again`,
  `UX-SKILL-55: a rule card says when plain text changed too, beside the rules it counts`,
  `UX-SKILL-55: rule counts and de-duplication` (`rulesCount.test.tsx`),
  `UX-SKILL-55: the same proposal made twice is one row, and No leaves both out`,
  `UX-SKILL-55: No on the Spaces card leaves every Space's new rules out`,
  `UX-SKILL-55: an answered skill offers Undo and waits again`,
  `ux_skill_55_accepted_undo_same_text_waits_and_can_be_accepted`,
  `UX-SKILL-55: leaving out a skill shows a note only without a new receipt`,
  `UX-SKILL-55: recent and older dismissed cards each show Undo once`,
  `ux_skill_55_accept_undo_restores_skill_and_waiting_card`,
  `ux_skill_55_leave_out_undo_reopens_card`,
  `ux_skill_55_answer_undo_refuses_a_later_change`,
  `ux_skill_55_new_skill_undo_removes_copies_and_reopens_card`,
  `ux_skill_55_decline_is_forgotten_when_dismissal_is_undone`,
  `ux_skill_55_undo_one_dismissal_does_not_restore_a_later_dismissal`,
  `ux_skill_55_undo_answer_returns_web_card_to_pending`,
  `UX-SKILL-55: on a phone the filter chips wrap`, `UX-SKILL-55: a change held
  for a tool's file review shows Undo too` and
  `ux_skill_52_review_lists_waiting_space_rules_as_one_item`,
  `accept_all_is_the_persons_yes_for_every_space_shown` and
  `ux_skill_55_a_per_space_answer_is_for_that_space_only` and
  `ux_skill_55_an_answer_in_the_terminal_covers_the_same_suggestion_made_twice`.
  The maintainer, 2026-12-09: "the Rules and Skills pages ask me almost nothing".
- **UX-SKILL-56** `shipped` Bring in moves rules from a tool's own
  rules file into shared rules by default. Rules that name a tool, require
  keeping a Markdown/import block together, or that the person chose to keep
  only in that tool stay there; the Bring in preview says why. On first Bring
  in, history retains the original tool-only rules and the Rules page offers a
  one-step Undo. Undo restores those lines to the source tool and removes them
  from other rendered tool files. It refuses if the rules changed after Bring
  in. A list line in a tool's own rules that is, word for word, a shared
  rule is a repeat (the tool already reads it in its shared rules) when it
  sits under the same heading, under no heading, under the tool's own heading
  (such as "# Codex"), or when that tool shared the line itself. Under any
  other heading it stays the tool's own, since the heading can change what it
  means (brought in line with the code 2026-12-31, proposed by the agents, not yet confirmed by Qi-Xuan: #1601 limited it
  on purpose and a test expects it). A sync removes a repeat, into rule history for Undo, and a copy
  added by hand is not shared a second time. The same words written another
  way (another bullet, other spacing) repeat a shared rule only under the
  same headings. A person deleting such a copy from a tool's file is taken
  as is, with no question; the shared rule stays, and it never stops a sync.
  Tests named `ux_skill_56_*` and `UX-SKILL-56: …`.

- **UX-SKILL-57** `shipped` An AI tool cleans up its own skill suggestions, and
  a waiting skill is one click from where the person said yes. `save_skill`
  takes `replaces`: names of the same AI tool's earlier suggestions that still
  wait, which are taken back once the new one is filed, so a skill renamed
  twice leaves one card, not three. `withdraw_skill` takes back the AI tool's
  own waiting suggestions by name. Only that tool's own are taken back (a web
  app's by the name the relay vouches for, a tool on this computer by its
  connection's name), never another tool's, a tool's own copy, or a card whose
  review the person left half done; nothing in any AI tool changes. When the AI
  tool has no question box to ask in (UX-CHAT-20), its receipt's Open line gives
  the link to Wenlan's Skills page on this computer once (`http://127.0.0.1:7878/#/skills`),
  where the person's own click answers it, and says the AI tool cannot answer
  it. The row (or the confirm, where one shows) before Use in all tools names
  the tools a skill reaches and
  what it replaces or removes, in the words of the Rules page, never a file
  mode or a line per file (UX-SKILL-16).
  Tests `ux_skill_57_an_ai_tool_withdraws_only_its_own_waiting_skills`,
  `ux_skill_57_withdraw_skill_takes_back_only_what_the_daemon_found_waiting`,
  `ux_skill_57_a_waiting_skill_names_the_skills_page_the_person_opens`,
  `ux_skill_16_a_new_skill_confirm_names_the_tools_never_a_file_mode` and
  `parseOpenTarget recognizes supported destinations`.
  原文：Qi-Xuan 2026-12-11 「不能這裡改？」 and "Find others to fix" (after accepting
  self-improve in the app and declining its older names by hand), and "Weird"
  on a confirm that showed only "Create a copy. · 0700".

## AI tools on the web

The goal is in [Product goal](#product-goal), 2026-12-29. Qi-Xuan agreed to the
goal and the order of work, not yet to a design: how each web tool is connected,
and what the screens show, is still open. Today a web tool reaches the library
only while the person's computer is on;
[Your library from anywhere](#your-library-from-anywhere) says what replaces that. UX-SKILL-36 and UX-SKILL-49 say what
Wenlan's side already does; on 2026-12-29 no real web tool had shown it both ways.

- **UX-CLOUD-1** `planned` An AI tool on the web has the same setup as one on
  the computer: the person's rules, skills and memory reach it, and none of them
  is a special case. Muse is the first to be tried.
  Test to write:
  `ux_cloud_1_a_web_tool_gets_the_same_rules_and_skills_as_a_local_one`.
  原文：「I want this Muse just like all the other AI tools that we have」（2026-12-29）
- **UX-CLOUD-2** `planned` It works both ways. What the person says or changes
  in a web tool comes back to Wenlan and reaches their other tools, and saving
  back is checked, not assumed.
  Test to write:
  `ux_cloud_2_a_rule_changed_in_a_web_tool_reaches_the_other_tools`.
  原文：「Saving things back […] should be verified as well」（2026-12-29）
- **UX-CLOUD-3** `planned` Wenlan holds the main copy. When a web tool keeps a
  copy of its own, the two are kept in step and doubles are tidied up. The person
  is asked only when two versions truly disagree. Proposed by the agents, not yet
  confirmed by Qi-Xuan: that means the same line changed on both sides
  (UX-SKILL-36), and any other difference follows the newest, told once with Undo,
  except where UX-SKILL-10 and UX-SKILL-36 already ask;
  copies with the same words count as one; a copy only the person can change,
  such as a skill they uploaded to claude.ai, is named and left to them.
  Test to write:
  `ux_cloud_3_copies_with_the_same_words_are_one_and_a_true_conflict_asks`.
  原文：「how are there any duplicates between the local and the cloud? And how do we reconcile things? Like easy and way to see」（2026-12-29）
- **UX-CLOUD-4** `planned` A way around a tool's limits is easy to swap: when
  the tool offers a direct connection, the person moves to it without setting up
  their rules, skills or memory again.
  Test to write:
  `ux_cloud_4_a_tool_moved_to_a_direct_connection_keeps_its_setup`.
  原文：「if one day Muse have the local ways to access it, then can make things easier to just swap」（2026-12-29）
- **UX-CLOUD-7** `shipped` The small plugin in Claude's directory never replaces
  the connection of a person who already has the regular plugin: its connection has
  its own name (`wenlan-web`), and with both present its shortcuts use the other
  one. Its page says who doesn't need it. Proposed by the agents, not yet confirmed
  by Qi-Xuan.
  Test: `scripts/gen-directory-plugin.test.mjs` ("UX-CLOUD-7").

- **UX-CLOUD-8** `shipped` An AI app on the web never sends the person's exact
  words to Wenlan: saving a memory, a fact about them or a page asks only for the
  thing itself. Words sent anyway with a memory or a fact are dropped; a page
  write that quotes the person is refused. So a memory saved there has no line
  from the chat to show, and a preference saved there counts as the AI tool's
  wording, not the person's, when Wenlan weighs it as a rule (UX-SKILL-51). AI tools on the person's own computer
  still pass the words, which stay there. Claude's directory refuses a plugin
  whose tools ask for them (2026-12-29). Tests `ux_cloud_8_no_web_tool_asks_for_the_persons_exact_words` and
  `ux_cloud_8_a_web_app_adds_a_fact_without_the_persons_words`.
  原文：「Yes, stop sending them」（2026-12-29，回答：Stop web AI apps from sending your exact words to Wenlan when they save?）

- **UX-CLOUD-9** `shipped` Saving and deleting from an AI app on the web looks
  safe, because it is described plainly. Wenlan tells the app in calm words what a
  save is for, so ChatGPT has less cause to warn about a "Suspicious Instruction".
  When the person asks to delete a memory, the app is told to show its text first,
  because the app's own permission box shows only an ID; it asks only when several
  could be meant. A connection to one Space is told to save only what it is asked
  to.
  Test `ux_cloud_9_web_saves_and_deletes_are_described_plainly` (what the app is
  told; what ChatGPT then shows is checked by hand).
  Proposed by the agents after the ChatGPT test chats of 2026-12-29, where one of
  two saves showed the warning; not yet confirmed by Qi-Xuan.

- **UX-CLOUD-12** `planned` The Muse directory connector is the one narrower
  exception to UX-CLOUD-1, because a directory listing is reviewed as a set of
  tools a person can see and approve. A read-only grant reads six things (the
  Brief, search, pages, a page, its sources, and one Space's own rules); a grant
  the person allowed to write adds the eight writes of one Space, deletes
  included and described as deletes. No grant there, whole library included,
  reaches the person's personal rules, their skills, or rules for every Space,
  and no rules ride in the connection's instructions or tell the model to follow
  them; rules read with a tool come back labelled as the person's saved content.
  The pages that hold rules are not among the pages it lists, finds, reads or
  changes, nor one that held rules before, that the person archived or that is
  still a draft, so a rule for every Space is not read that way either. A page in a folder named Rules
  counts as one that holds rules, and still does after anyone moves it out.
  What stays
  readable is the library itself: a saved memory is a memory, a saved preference
  too, also when Wenlan makes a rule of it, and a count, a title already taken or
  the name of the page a Space's own rule is on can show that such a page exists.
  A Wenlan too old to hold this is not connected. The question
  that allows it, and the list of connected apps, say it came from the directory,
  and the question says it can read saved memories, preferences included, and
  never gets the person's rules or skills.
  Nothing is saved unasked, and a connection limited to one Space cannot name or
  reach another, by name or by id. The directory has its own host, and that host
  is the whole boundary: a Muse connection a person set up themselves on the
  relay host is untouched, their rules in the instructions and their skills
  included, and no token, consent or login crosses between the two. Tests
  `ux_cloud_12_a_read_only_muse_grant_reads_six_and_writes_nothing`,
  `ux_cloud_12_a_write_muse_grant_gets_the_fourteen_and_no_owner_layer`,
  `ux_cloud_12_a_pinned_muse_grant_cannot_name_or_reach_another_space` and
  `ux_cloud_12_the_persons_own_muse_connection_keeps_everything`
  (the surface over HTTP against a mock daemon), and
  `ux_cloud_12_a_directory_connection_reads_no_rules_page` (the daemon with a
  real library). What the person sees: `PairingApprovalDialog.test.tsx` and
  `RemoteAccessPanel.test.tsx` ("UX-CLOUD-12"). The relay's half is checked
  separately.
  原文：「改讀寫一起送」（2026-12-30）「兩個門，我們自己跟審查要隔離」
  （2026-12-30）The fourteen-tool scope with no rule injection, and the
  separate directory host, were settled the same evening and relayed to the
  agents; the wording here, and the read-only six, are the agents'.

- **UX-CLOUD-5** `planned` Setting up a web tool is easy to find and easy to do,
  and then it just works, with nothing to look after: for example by adding Wenlan
  in the tool's connectors, or by telling the AI tool to do it. It never asks the
  person to copy or paste a sentence. Proposed by
  the agents, not yet confirmed by Qi-Xuan: where a tool cannot do a part by
  itself, Wenlan says so plainly and keeps the person's part to one tap where that
  is possible; signing in and the tool's own allow screen stay the person's; and
  the basics need no paid plan bought for Wenlan.
  Test to write:
  `ux_cloud_5_connect_or_ask_then_it_just_works`.
  原文：「if you ask users to do this, to pay something, imagine like I'm pissed off to do that. You should think about the user experiences.」（2026-12-29; the agents read "pay" as "paste"）
  「Yes, something like, I don't know, when I set things up through the connectors, or, or some places that when I told them they could have done it … easy accessible and easy to use, and don't need to worry too much about it. It just worked. That's ideal UX.」（2026-12-29）
- **UX-CLOUD-6** `shipped` A person who starts from the AI tool may not have
  Wenlan yet: a directory lists it, they press Connect, and the sign-in page is
  the first thing of ours they see. That page says Wenlan is a free app, links to
  it, and says to connect again from the same tool afterwards. Proposed by the
  agents, not yet confirmed by Qi-Xuan.
  Test: `relay/tests/pairing-page.test.ts` ("UX-CLOUD-6").
- **UX-CLOUD-10** `planned` A person who has Claude through their company gets
  Wenlan too, or is told plainly who has to allow what. In a Claude organization
  only an Owner can add Wenlan to Claude on the web, once for everyone; each
  person then connects their own library from their own computer. Where Wenlan
  shows how to connect Claude, a small "Using Claude at work?" gives the steps and
  offers a message for the Owner to copy. Copying it is never needed to go on, so
  UX-CLOUD-5 holds. An AI tool and the terminal give the same steps
  and the same message when the person asks, or when setup sees that the company
  blocks Wenlan. Nobody else is shown any of it. Wenlan never works around what a
  company set.
  Proposed by the agents, not yet confirmed by Qi-Xuan: the words "Using Claude at
  work?" and the message for the Owner.
  Test to write:
  `ux_cloud_10_a_setup_the_company_blocks_names_who_can_allow_it`.
  原文：「What we need to do is support the organization access to the Claude. Otherwise, we only have individual to use it, which isn't sufficient for the team's use case.」（2026-12-31 01:43Z）；「They're not only running on the desktop but also claude.ai」（2026-12-31 01:55Z）；「Should this document in our uiux for both AI chat and the web?」（2026-12-31 01:59Z）
- **UX-CLOUD-11** `planned` The screen where a person connects AI apps on the web
  and phone reads at a glance: a name that says what it is for, no "Experimental"
  tag, and one card per app that shows whether it is connected. Every app gets the
  same short numbered steps, "Using Claude at work?" among them: one action a step,
  the button to press shown as a button, and the copy or open button inside the step
  that needs it. Claude can be added both ways, as the plugin from Claude's directory
  or as the connector. Proposed by the agents, not yet confirmed by Qi-Xuan: the name
  "Web and phone", the cards, and the plugin offered first.
  Test to write:
  `ux_cloud_11_every_app_gets_the_same_short_steps`.
  原文：「Things like step by step, should be more ux readable」（2026-12-31 03:00Z）；「not only under at work, but also add to claude, add to chatgpt...」（2026-12-31 03:00Z）；「Make sure the web access's uiux is more sleek and modern. and also claude's on plugin directory besides the current add to claude flow.」（2026-12-31 03:02Z）；「Maybe better name and remove experimental tag」（2026-12-31 03:04Z）

## Your library from anywhere

In five lines. The first three are Qi-Xuan's words in short; the last two are proposed by
the agents, not yet confirmed.

1. Save a page anywhere, and it shows up quickly on every device and in every AI tool.
2. AI tools can read and save even when every computer is off.
3. For now the library stays in the person's own GitHub or Google Drive. Later Wenlan can
   offer its own storage as one more choice.
4. Nothing the person wrote disappears, unless they delete it.
5. They never see Git, and install nothing for it.

The goal is in [Product goal](#product-goal), 2026-12-29. Where it stands:

- **Works today:** a web AI tool can use the library while the person's computer
  is on and online (Web access, experimental), and a synced folder in Google Drive
  or iCloud keeps the library the same on the person's computers.
- **Merged, not yet proven in real use:** keeping the library in the person's own
  GitHub, and a Wenlan account, whose service is not live
  ([#2120](https://github.com/wenlan-app/wenlan/pull/2120)). Tried with the real
  GitHub between two copies of Wenlan on one Mac, not yet between two real
  computers.
- **Not built:** everything a web AI tool does while the computer is asleep,
  signing in with Google, and the online service using Google Drive (today it is
  only a synced folder on the computer).
- **Settled by Qi-Xuan**, newest word first:
  - Storage Wenlan offers may come later as one more choice, and the design now leaves
    room for it (「3. For now, we can have our storage later on, be flexible with our
    current design」, 2027-01-01 02:33Z). Until then Wenlan keeps no copy (「OK later, now
    still on github, gdrive I gues?」, 2026-12-31 23:18Z).
  - The design is finished and accepted before any of it is built (「The design should be
    ready first」, 2027-01-01 00:41Z), and a build can be checked against this section
    (「ensure we can check the builds against the specs later」, 2027-01-01 02:36Z).
  - With every computer off, the online service both reads and saves for a person who
    connected a web AI tool. This replaced "never changes the library" the same day (to
    "Wenlan holds a key that can only read": 「you saw me saying write should be there?」,
    2026-12-31 22:19Z). Both are part of 0.25 (「Yes both」, 18:27Z). A library whose
    person connected no web AI tool stays out of its reach.
  - The person picks between AI tools that work with computers on or off, and end-to-end
    encryption (UX-ANYWHERE-6).
  - Two goals judge every design here (「I can have that update um, quickly enough, so it
    stays accessible […] First is sync everywhere. Um, Secondly, it's private by
    design.」, 2026-12-31 21:33Z).
  - GitHub comes first, and it is not tied to one place: another is added without
    changing the reader or the screens, which say "your online copy" (「Not always
    github, can be other backend」, 2026-12-31 03:12Z). A Google Drive library is today a
    synced folder on the computer, whose files an online service cannot see.
- **Open:** whether iCloud can be used at all while the computer is asleep.
- **Tried before the online part is built:** ChatGPT's and Claude's own GitHub
  connections, on a made-up library, measured by UX-ANYWHERE-1, 5, 9 and 16 (proposed by
  the agents, not yet confirmed). The requirements say what the person gets. Where those
  connections already give it, Wenlan's service does less.

- **UX-ANYWHERE-1** `planned` The person signs in once and connects each tool once.
  After that, what is saved to their GitHub or Google Drive can be found, read and
  changed from any of their devices and tools, whichever device is asleep: AI
  tools on the web, and on another computer the app, the web version, the
  terminal and that computer's AI tools. An edit that had not left a computer when it
  went to sleep waits there, that computer said so (UX-ANYWHERE-4), and it is joined in
  when the computer wakes. The check: save on computer A and put it
  to sleep, find and change it from each of those, wake A, and nothing is lost.
  Proposed by the agents, not yet confirmed by Qi-Xuan: changing as well as
  reading, and this check.
  Test to write:
  `ux_anywhere_1_a_change_made_while_a_computer_sleeps_meets_its_own_and_nothing_is_lost`,
  and the same tried by hand on two real computers and one real web AI tool.
  原文：「it lets the web AI tools and or other local app or the web or the CLI, whatever on another device can also access the shared data on the cloud, even when their own device, the first device, is not woken up. That's the whole point.」（2026-12-29 05:45Z）；「With gh/gdrive, WHY can't we support the mcp access even when local Mac sleep」（2026-12-29 05:27Z）；「maybe the chatgpt.com or claude.ai or muse personal agent can access wenlan even the computer is off.」（2026-12-31 03:08Z）；選擇卡「Yes, make it part of 0.25」（2026-12-31 03:10Z）
- **UX-ANYWHERE-2** `planned` What makes this work is one small online service:
  signing in and out, the account and its devices, syncing, and reading
  for web AI tools. It is never the full Wenlan running in the cloud. Its host, the
  storage and its other parts can each be swapped. Saving for web AI tools goes
  through it too (「Yes both」, 2026-12-31 18:27Z). Proposed by the agents, not yet
  confirmed by Qi-Xuan: that the person never has to set anything up again for
  that.
  Test to write:
  `ux_anywhere_2_the_same_checks_pass_on_every_storage`. Trying a second host waits
  until there is a reason to move.
  原文：「we just need like a service that can handle the log in, log out, the metadata and sync to the storage backend […] it's like a much smaller footprint than the full app.」（2026-12-29 05:39Z）；「make sure it's like well-designed interface, so we can swap the backend, the storage, and everything's whenever we need it」（2026-12-29 05:35Z）
- **UX-ANYWHERE-3** `planned` In the first version the app and the web version run on
  the person's own computer, and the library is kept in local files, GitHub or
  Google Drive. The web version in the cloud, with storage Wenlan provides, comes
  later.
  Test to write:
  `ux_anywhere_3_the_library_is_kept_in_local_files_github_or_google_drive`.
  原文：「If they want to have running on the cloud, then that the later support experiences, I believe. Because that's when we need to provide our own storage. For now, we only provide GitHub and G Drive, and saving locally in the file system.」（2026-12-29 05:43Z）
- **UX-ANYWHERE-4** `planned` Proposed by the agents, not yet confirmed by Qi-Xuan: a save
  leaves the computer soon enough that closing the lid does not strand it, and a device or
  tool that may not have the newest says how fresh its copy is instead of passing it off
  as current. The person can see for each change whether it is on this computer only, on
  its way, or saved in their GitHub or Google Drive, from where a sleeping computer gets
  it when it wakes. "Quickly" is one minute: with two computers on and online, a finished
  edit is on the other one within 60 seconds, nine times out of ten. With #2120 a page
  edit takes 2 to 5 minutes.
  Tests to write:
  `ux_anywhere_4_a_copy_that_may_be_behind_says_so`,
  `ux_anywhere_4_a_change_shows_if_it_is_only_here_on_its_way_or_saved`, and twenty timed edits between two
  real computers.
- **UX-ANYWHERE-5** `planned` For a person whose web AI tools work while computers are off
  (UX-ANYWHERE-6), a save made from a web AI tool while every computer is off can be read
  by the person's AI tools at once, without a computer coming on. A waiting place nobody
  can read until a computer is on is not acceptable.
  All of what follows is proposed by the agents, not yet confirmed by Qi-Xuan. Deleting is
  not saving: while every computer is off nothing is deleted or archived. The tool says to
  ask again when a computer is on (UX-CHAT-35), and nothing waits to be deleted later. The
  save goes into the library itself, in the person's own storage, as one more version by
  an AI, not into a waiting folder. Before it is saved it passes the checks that protect
  the person: a key or password is refused, limits per AI tool hold, and a sentence the
  person wrote or a locked page only gets a suggestion. Looking for near doubles waits for
  a computer, and never takes the save away by itself. "At once" is 10 seconds: a second
  tool finds it that soon after the reply. The reply says in one line the person could
  read: saved or not and why, which page, in which Space, as the page or as a suggestion,
  which pages may now be out of date, and when a computer last synced. The check by hand
  is below.
  Test to write:
  `ux_anywhere_5_a_save_made_with_every_computer_off_is_read_by_another_tool_at_once`,
  `ux_anywhere_5_nothing_is_deleted_while_every_computer_is_off`,
  and by hand: all computers off, save from one web AI tool, lose the reply, save again,
  read from a second tool, wake two computers of which one holds a clashing edit by the
  person. One saved item, none of the person's writing lost, the save processed once, and
  the service has only added versions, never changed or removed one that was there. Also
  proposed (design reviews, 2026-12-31): a tool is told "saved" only once the person's
  other AI tools can read it, otherwise that it is saved on this computer and not
  everywhere yet; the same save sent twice is one save, also a day later, known by an id
  the tool sends with the save and again when it retries; without an id, the same text made
  from the same version of the page is a retry, however much later. The id and the outcome stand in the
  person's own storage beside the save, so a service that started anew still knows them. A save
  names the version it was made from. When a newer one is there the service refuses it, and the tool reads that one and saves again.
  Joining as in UX-ANYWHERE-12 is for edits that were both saved already, on computers that had not met. Two saves with different ids stay two
  (`ux_anywhere_5_a_save_sent_again_after_a_lost_reply_is_one_save`); text that was
  forgotten, archived or replaced is never found online as current, and where the person
  forgets or deletes, Wenlan says that GitHub's own history still holds the old text.
  原文：「think that would be bad experiences. People would still expect to see those without their computers on.」（2026-12-31 21:39Z）
- **UX-ANYWHERE-6** `planned` The person picks one of two ways. In the first, AI
  tools on the web read and save whether the computer is on or off, and the person
  gives up some privacy for that: Wenlan's online service can read what it hands
  over. In the second, the library is end-to-end encrypted: only the person's
  devices can read it, Wenlan cannot, and AI tools on the web cannot read it.
  Wenlan says that limit where the person picks, and going back to the first way
  makes the library reachable again. Anything Wenlan stores of a library is
  encrypted where it sits. The first way starts as soon as a
  person who is signed in, with the library in their own storage, connects a web AI tool,
  with no second switch to find: the screen where they connect says
  that Wenlan can then open their pages, and one switch turns it off.
  Proposed by the agents, not yet confirmed by Qi-Xuan: that screen names both, what
  the AI tool may see (one Space, say) and that Wenlan itself can open the whole
  library on GitHub, since GitHub gives access per repository; turning on end-to-end
  encryption starts a new repository and says what stays readable in the old one.
  Proposed by the agents, not yet confirmed by Qi-Xuan: in the first way
  the library in the person's GitHub stays text they can open and read, and the
  end-to-end encrypted way is not part of 0.25. Neither way is built.
  Tests to write:
  `ux_anywhere_6_connecting_a_web_tool_is_enough_to_reach_with_every_computer_off`,
  `ux_anywhere_6_the_switch_off_ends_reach_at_once`,
  `ux_anywhere_6_the_encrypted_setting_says_its_limit_and_turning_it_off_restores_reach`.
  原文：「Accessible and privacy, E2EE is an option, then if they don't like it and want AI to work, then they can default on to allow it regardless of computer on/off」（2026-12-31 22:18Z）；「It's more like the setting where people really want to, make it end-to-end encrypted. Then we'll tell them that's the limitation. If they turn it back on, then we can make them accessible while, losing some privacy.」（2026-12-31 21:40Z）；選擇卡「Yes, right away」（2026-12-31 23:27Z, to "Should ChatGPT work with the computer off as soon as you connect it?"）；「I think that's, I don't know, good enough, private, and I don't think it's always safe to the place that we have. As long as we can have encrypted even in our cloud, and it should be fine.」（2026-12-31 21:37Z）
- **UX-ANYWHERE-7** `planned` Built, its row below still to be run. A person who opens their library in their own GitHub
  finds a `Pages` folder with one Markdown file per page, in a folder per Space,
  named by the page's title and holding its newest text, and a `README.md` that
  says what the repository is. The files the computers need, one per version and
  named by a code, sit beside it in `Sync data`. `Pages` is for reading: an edit
  made to it on GitHub does not come into Wenlan. With end-to-end encryption on
  (UX-ANYWHERE-6, not built) these files could not be read on GitHub.
  Two pages with the same title, and a title another system cannot use as a file name,
  each get a file of their own. `Pages` and `Sync data` are
  the names as built, and the row below checks those. Once UX-ANYWHERE-25 is built, its names and
  shape take their place. Today only one computer, the first of the library, writes
  `Pages`, so it is as old as that computer's last sync (UX-ANYWHERE-19).
  What happens to such an edit is UX-ANYWHERE-21.
  Later, not now, proposed by the agents: an edit the person makes to a page's file on
  GitHub counts as theirs. Both design reviews of 2026-12-31 advise against a third
  place to edit before saving and reading work everywhere.
  Test: `ux_sign_9_the_library_is_there_on_the_second_computer`.
  原文：「What if users like to see what stored on github」（2026-12-31 22:18Z）；to "Should the GitHub side also become a tidy folder named by page titles?"：「Yes, why not the tidy one...」（2026-12-31 22:21Z）；「And the member/... ? whjy showing that for personal」（2026-12-31 22:22Z）
- **UX-ANYWHERE-8** `planned` Upkeep, such as bringing a page up to date after a save, is
  done by the person's own AI wherever it runs, also while every computer is off. It
  happens while they chat, and can also run on a schedule. The online service has no AI of
  its own, and holds no key to the person's AI. Proposed by the agents, not yet confirmed
  by Qi-Xuan: the service's reply to a save names at most three pages that may now be out
  of date, the AI in that chat brings them up to date, what a chat leaves undone goes to
  the next chat in any of the person's AI tools, a page is given to one AI at a time,
  every such change passes the same checks as on a computer (a key or password is refused,
  a sentence the person wrote only gets a suggestion), and large jobs such as reading a
  long import wait for a computer. What a page says is never an instruction to the AI that
  keeps it up. Not built.
  Test to write:
  `ux_anywhere_8_a_save_with_every_computer_off_names_the_pages_to_bring_up_to_date`.
  原文：「Why can't that happen in users' AI?」（2026-12-31 23:11Z, to "Online, Wenlan would have to pay for one or hold your key"）；「Not on a schedule, it can happen during chatting」, then 「I mean not just schedule」（2026-12-31 23:12Z）；「Shall we allow the core services to help users do the same logic/checks/upkeep like in the local damesom? When the computer is off/on」（2026-12-31 21:18Z）
- **UX-ANYWHERE-9** `planned` Where a tool finds the library. On a computer, the app and
  that computer's AI tools always use that computer's own library, with finding by
  meaning. Signed in, AI tools on the web and on the phone always use the library in the
  person's own storage (GitHub first), whether a computer is on or off, and find by exact
  words for now. Finding by meaning there is not a priority. Without signing in, a web AI
  tool reaches the library while the computer is on, as today. The person never chooses
  between them. Proposed by the agents, not yet confirmed by Qi-Xuan: a web AI tool then
  belongs to the person's Wenlan account, not to the one computer it was connected on,
  what it may see and change stays the same, connections made earlier keep working, and
  one switch on any computer ends it for all. Pages, memories, rules and skills are the
  same in both places. Session handoffs and the Brief are synced later, on Qi-Xuan's word;
  until then a web AI tool gets them from the computer while it is on, as today, so that
  signing in does not take them away. A web AI tool gets About you from a computer that is on, as
  today (UX-YOU-1), and says it has none when all are off. Once the page travels (UX-ANYWHERE-28) the agents
  suggest that it reads it from the person's storage too, no answer yet. Until the page travels, setting up a second
  computer says that it stays.
  "Exact words" finds part of a word, in any letter case, in titles and text, also in
  languages without spaces such as Chinese, and never what was archived or forgotten
  (`ux_anywhere_9_a_chinese_word_is_found_with_every_computer_off`). An answer comes
  within 5 seconds for a library of 5,000 pages; a library too large for that is said so,
  never answered from a part. The number is a proposal, to be measured first. Still open:
  team pages on the web, and what a web AI tool may archive or delete there (UX-CHAT-35).
  Keys never leave the computer; which tool may see what is kept by the service; the
  search index stays on the computer until an encrypted copy with Wenlan is wanted;
  settings about one computer stay on it. Today a tool is tied to one computer. Not built.
  Tests to write:
  `ux_anywhere_9_signed_in_a_web_tool_reads_the_storage_also_with_a_computer_on`,
  `ux_anywhere_9_not_signed_in_a_web_tool_reaches_the_computer`,
  `ux_anywhere_9_the_switch_off_on_one_computer_ends_it_for_all`.
  原文：「find by meaning, isn't the priority on github, when they signed in locally, they'll access notes locally and have the added find by meaning」（2027-01-01 00:14Z, to a proposal that a computer that is on answers first）；「what if user not sign-in, they can still open web access with the limitation computer should be on?」；「whether we still let chatgpt.com reach relay the to the computer or cut it, let .com reach the github instead?」（2026-12-31 23:47Z，提問）；「Handoffs and briefs put them in the todo later」（2027-01-01 02:19Z）
- **UX-ANYWHERE-10** `planned` A Wenlan phone app can join later as one more of the
  person's devices. Nothing is built for it now. What we do now leaves room: the
  library stays plain files in the person's own storage, the code that reads them
  stays apart from the computer app, and nothing needed to open or save a page exists
  only in a program a phone cannot run. Proposed by the agents, not yet confirmed by
  Qi-Xuan: the piece that opens and saves the library over the internet, if it is
  ever needed, is written once, for the online service and the phone app alike.
  Checked when either of them is designed. No test yet.
  原文：「Have we also consider wenlan app maybe later? at least leave the room for them to join later」（2027-01-01 00:35Z）；「I'm just afraid we maintain 2 different codes, harder to maintain」（2027-01-01 00:34Z）
- **UX-ANYWHERE-11** `planned` Proposed by the agents, not yet confirmed by Qi-Xuan: which
  copy is the truth. The library lives on the person's computers. GitHub or Google Drive
  passes every saved change between them, and the newest one counts everywhere, except
  where two edits meet (UX-ANYWHERE-12). So: with no storage connected, the computer alone
  has the whole library. Files removed from the storage by someone outside Wenlan remove
  nothing on a computer: a computer puts them back, and when many went at once, or the
  history was cut back, it stops and says so. A computer that was away takes the newer
  versions first, and its older copy never replaces them; what was written on it meanwhile
  is joined in. A save from the web while every computer is off waits in the storage, as
  the newest version, until a computer takes it. The code does this today except for the
  web save and what UX-ANYWHERE-12 adds to how edits are joined.
  Tests: `a_page_never_goes_back_when_its_newest_version_is_gone_from_the_folder`,
  `what_was_taken_back_on_github_is_not_sent_again`. Tests to write:
  `ux_anywhere_11_an_emptied_storage_empties_no_computer`,
  `ux_anywhere_11_a_computer_away_for_weeks_takes_the_newer_first`.
  原文：「I mean, what do we view them as the truth? Which copy, right?」（2027-01-01 01:22Z，提問）
- **UX-ANYWHERE-12** `planned` Proposed by the agents, not yet confirmed by Qi-Xuan:
  nothing a person wrote disappears when one page is changed in two places. After
  syncing, every line a person typed is on the page, in a suggestion, on a second page
  or in an archived page they are told about, never only in a file or a history nobody
  shows. What they delete for good or have forgotten is not lost, it is gone: an old copy
  with no new edit never brings it back, also after months away. A copy with a new edit is kept as an archived
  page, as said below, and the deleted text is in it until they delete that one too.
  Changes to different lines both stay, whoever made them. Where a person and an AI
  changed the same lines, the person's stay and the AI's become a suggestion. Where two
  people did, both pages stay. Where two AIs did, the newer stays and the other becomes
  a suggestion. A person's typing counts as the person's also when an AI edits the same
  page before it is sent. When both gave the same source number to different sources,
  nothing is put together and both pages stay.
  With three or more edits at once, each keeps its own writer, and the page, the suggestions and the
  second pages are the same whichever two meet first. A page counts as put together only once
  everything kept beside it is saved too.
  Renaming a page and changing a picture, in Wenlan or in another program, are edits like any other, so a
  rename here and an edit there end as one page.
  Only words, titles and pictures are put together. Nothing else is, since it can decide whether an AI tool reads, follows or believes
  something: its Space and folder, the line `#not-for-ai-tools`, the AI tools it is for, when a rule applies, how a skill may be
  started, what kind of memory it is, an open question, a lock, a hold, archived, deleted for good, and whatever is added later. Only the order in the sidebar, an
  icon, a look and a page's pin are free of this. For pages, memories, rules and skills alike, such a change counts, and what
  someone, a person or an AI tool, wrote elsewhere without having seen it is never put into the changed one. It is kept whole in the
  archive as one of its own, on every computer. Wenlan says so once, shows both, and the person puts it in, brings it back
  or deletes it. Until then no AI tool reads it and no rule in it applies. So a page moved to another Space never
  brings along words written in the old one, and a page deleted for good stays deleted while the new words are kept (that the page stays
  deleted and the new words are kept in the archive: agreed by Qi-Xuan, 2027-01-01 08:53Z, 「Sure」; that the archived one is
  the whole version, and the same way for every such change: added by the agents). When two computers each changed
  one of these, the newer counts and the other is kept the same way, but deleted for good counts against everything. Only the AI tools a rule is for are put together as
  UX-SIGN-12 says, when everything else is the same on both, its words and when it applies included.
  Two edits put together hold no line that neither of them had, and none of their lines stands under another heading than before. Where one edit took away or renamed the heading the other wrote under, they are not put together, and the one that doesn't count is kept as above. They give no AI tool a page to read that one of them kept from it. A correction replaces the memory as it was
  then, never words written there without knowing of it, and a recap is read only by an AI tool that might read what it quotes, as it was then, and may read it today.
  A picture changed in another program changes on the page it was changed from, never by itself on others.
  Text and what decides who may read it arrive together or not at all, also when the power goes in between. An AI tool reads
  an earlier version only when it may read the page today and might read that version then. A version that does not say who might read it is shown only to the person. A person's yes to a memory counts
  for the words it was given to, never for words put together later.
  A delete for good covers every edit its computer had seen, also those written over since, so an old copy brings none of them back.
  A second page that nobody edited or chose to keep is the edit it holds: such a delete takes it too, whichever arrives
  first. Only when the person had the second page beside the first and deleted the first alone, the second stays.
  Putting edits together is not writing: a late copy that only joins edits the
  delete knew leaves nothing. `docs/PRIVACY.md` says this before a version that does it is released.
  A note in a connected vault goes along in the library only after the person said so, with the place named, and two computers
  have the same vault only when the person says it is the same. Then an edit on any of them arrives
  in every copy Wenlan has of that note, also when the computer that sent the note first is gone. Wenlan writes nothing from the library into the vault;
  where the vault there is behind, it says so.
  Clocks decide which version is on top, never whether something is kept.
  This holds whichever computer wakes first, with three computers, and when the
  connection, the power or the disk gives out in the middle. All computers end with the
  same library, apart from what UX-ANYWHERE-24 keeps on one computer, and syncing once more changes nothing.
  Tests to write:
  `ux_anywhere_12_edits_to_different_lines_both_stay`,
  `ux_anywhere_12_an_ai_that_loses_a_line_leaves_a_suggestion`,
  `ux_anywhere_12_an_edit_that_never_saw_the_delete_is_kept`,
  `ux_anywhere_12_a_wrong_clock_loses_nothing`,
  `ux_anywhere_12_three_edits_give_one_result_in_any_order`,
  `ux_anywhere_12_an_edit_that_never_saw_the_move_is_kept_apart`,
  `ux_anywhere_12_a_moved_pages_history_stays_with_its_space`,
  `ux_anywhere_12_no_ai_tool_reads_what_never_saw_the_change`,
  `ux_anywhere_12_a_yes_counts_only_for_its_words`,
  `ux_anywhere_12_two_edits_never_make_a_new_instruction`,
  `ux_anywhere_12_a_correction_hides_only_what_it_saw`,
  `ux_anywhere_12_a_vault_note_edited_on_the_second_computer_arrives`,
  `ux_anywhere_12_three_copies_with_random_edits_lose_nothing` (pages, memories, rules,
  skills, pictures and order, with power cuts, full disks and lost replies), and the
  same by hand on two real computers.
  原文：「I believe we should follow Obsidian's panel, and I'm desperate for beta tested library which provide the functionality, the mature like syncing, conflicts resolution」（2027-01-01 01:27Z, voice-typed: "pattern", "battle-tested"）
- **UX-ANYWHERE-13** `planned` Proposed by the agents, not yet confirmed by Qi-Xuan: a
  person who keeps the library on GitHub never needs to know Git. The words commit,
  push, pull, branch, merge and token do not appear in Wenlan's screens, terminal or AI
  tool replies about the library, and nothing has to be installed for it. Repository may
  appear, since that is what GitHub calls the place. Today a computer without Git is
  told to install it.
  Test to write:
  `ux_anywhere_13_a_computer_without_git_syncs`.
  原文：「Thought that it's a tool only for the development. […] But I'm open to that.」（2027-01-01 01:44Z）
- **UX-ANYWHERE-14** `planned` When a computer that
  already has pages connects to a library that also has pages, Wenlan asks the person
  once before bringing them together, and before anything is sent. It says how many pages, memories, rules
  and skills on each side, and the place they go to. The person says yes or keeps them
  apart. A computer with nothing of its own, no page, memory, rule or skill, is asked
  nothing. Anything at all is something of its own, also what stays on that computer, as a
  skill with a picture, and when it can't be counted nothing comes together. Another
  computer's name in the library is enough to ask, also before any of its pages came:
  then Wenlan says that more is still arriving, and the numbers may be missing. When two computers begin in
  one empty GitHub repository at the same moment, the second one is asked. A cloud drive
  can bring the other library after this computer began: from then on neither takes
  anything of the other before the yes. Added by the agents, not yet confirmed
  by Qi-Xuan: a yes counts for the library that was shown, known by its own id, and not for another one that
  takes its place. The question also counts archived pages and About you. A cloud folder that is not downloaded yet counts as not
  known, so Wenlan waits. A library that syncs again by itself after signing in is checked the same way.
  Tests to write:
  `ux_anywhere_14_two_libraries_come_together_only_after_a_yes`,
  `ux_anywhere_14_an_empty_computer_is_asked_nothing`,
  `ux_anywhere_14_a_computer_with_only_rules_or_skills_is_not_an_empty_one`,
  `ux_anywhere_14_github_takes_the_name_of_one_before_any_page_is_sent`,
  `ux_anywhere_14_rules_that_arrive_during_a_pass_wait_for_the_next`,
  `ux_anywhere_14_skills_that_arrive_during_a_pass_wait_for_the_next`,
  `ux_anywhere_14_a_library_that_arrives_late_is_mixed_with_nothing_before_a_yes`.
  原文：「Promises good.」（2027-01-01 06:05Z, on the four promises of the page "How your library travels"）
- **UX-ANYWHERE-15** `planned` The person sees what AI tools saved while every computer was off, with which tool and
  when, and can undo each one. Added by the agents, not yet confirmed by Qi-Xuan: undo keeps what was written after it. Accepting a
  suggestion changes only the lines it is about, on the page as it is then. Where those lines
  were changed since, nothing is written over and the person sees both.
  Tests to write:
  `ux_anywhere_15_a_save_from_the_web_is_listed_and_undone`,
  `ux_anywhere_15_accepting_a_suggestion_keeps_later_edits`.
  原文：「Promises good.」（2027-01-01 06:05Z, on the four promises of the page "How your library travels"）
- **UX-ANYWHERE-16** `planned` Proposed by the agents, not yet confirmed by Qi-Xuan: what
  the online service may do. It can open only the one place the library is kept in, never
  the person's other files there. Limits set per AI tool, such as one Space or reading
  only, hold with computers off too, for titles and numbers of pages as well as text.
  They hold only where the AI tool comes through Wenlan. One that the person connects to GitHub
  by itself sees the whole repository, and where Wenlan helps with that it says so first.
  Turning off a connection that Wenlan made
  ends its access with the next request, at GitHub as well. One that the person made in GitHub ends only there, and Wenlan links to it. Before it goes
  live, the privacy page says what it can open, what it keeps and for how long.
  Tests to write:
  `ux_anywhere_16_a_tool_limited_to_one_space_gets_no_other`,
  `ux_anywhere_16_the_switch_off_takes_the_access_back`.
- **UX-ANYWHERE-17** `planned` Moving the library to another place loses nothing:
  Wenlan checks that everything arrived before it leaves the old place. Proposed by the
  agents, not yet confirmed by Qi-Xuan: stopping loses nothing either. The new place holds
  everything the old one did of every kind that travels (UX-ANYWHERE-24), removals included, compared file by file,
  before the old one is left. Nothing new goes to the old place from the last comparison on, and
  there is never a moment with two places that both take changes. Deletions move along. A computer that was off during the move is told, and its
  unsent edits come along. After stopping, every computer has the whole library and
  Wenlan says what stays in the old place. A later place, storage
  from Wenlan included, is added the same way.
  Tests to write:
  `ux_anywhere_17_a_computer_asleep_during_the_move_loses_nothing`,
  `ux_anywhere_17_stopping_leaves_the_whole_library_on_each_computer`.
  原文：「Promises good.」（2027-01-01 06:05Z, on the four promises of the page "How your library travels"）
- **UX-ANYWHERE-18** `planned` Proposed by the agents, not yet confirmed by Qi-Xuan: an
  older Wenlan beside a newer one loses nothing. The library carries a format number that
  releases already read (0.24.10 does): when an older one could lose text, the number goes up, and the older one refuses and sends nothing until it is updated, while
  the library stays usable on it. 0.24.10 says which format it reads; releases after it
  say to update.
  Test to write:
  `ux_anywhere_18_an_older_wenlan_that_could_lose_text_sends_nothing`.
- **UX-ANYWHERE-19** `planned` Proposed by the agents, not yet confirmed by Qi-Xuan: no
  computer is special. Nothing waits for one particular computer: whichever is on joins
  edits, writes the readable `Pages` and lets the person's AI keep pages up, one AI at a
  time per page. Today the first computer of a library does the last two alone.
  Test to write:
  `ux_anywhere_19_everything_goes_on_with_the_first_computer_off`.
- **UX-ANYWHERE-20** `planned` The person can remove a lost
  computer, and a new one brings back everything that had been sent. Proposed by the
  agents, not yet confirmed by Qi-Xuan, the rest: a lost
  computer or account does not end the library. The person sees their computers and
  connected AI tools in one list and removes one from any of the others. Removing stops Wenlan
  there as soon as it sees it, and what locks the computer out is ending its GitHub or Google sign-in, so
  Wenlan shows that link in the same step. The removal is a file of its own in the shared copy, so two
  computers changing the list at once lose none, and it also counts when Wenlan's own service cannot be reached: a
  computer looks there before it takes in or sends anything. A version of Wenlan from before this does not look, and still gets changes. What was already on it stays there, and whoever has the
  computer can still use its GitHub sign-in until that is ended in GitHub's settings:
  Wenlan says both and links there, or to Google's for a library in Drive. With the
  only computer gone, signing in on a new one brings back everything that had been sent.
  With the GitHub account gone, each computer keeps
  everything it had received, and the library can be kept in a new place. What was saved on the web and reached no
  computer before that is gone with the account, and Wenlan says so. Wenlan never starts a second, empty library without saying so.
  Tests to write:
  `ux_anywhere_20_a_removed_computer_stops_when_it_sees_it`,
  `ux_anywhere_20_two_changes_to_the_list_lose_no_removal`,
  `ux_anywhere_20_a_removal_counts_without_wenlans_service`,
  `ux_anywhere_20_a_new_computer_brings_the_library_back`.
  原文：「Promises good.」（2027-01-01 06:05Z, on the four promises of the page "How your library travels"）
- **UX-ANYWHERE-21** `planned` Proposed by the agents, not yet confirmed by Qi-Xuan: the
  folders for reading take nothing in. These are the ones in GitHub, Drive or a cloud folder, and the memories to read on a
  computer (UX-ANYWHERE-27). The pages, rules, skills and About you in the library on a computer are the real files (UX-ANYWHERE-25). Each
  Markdown file in the folders for reading that is not part of a skill says at the top that Wenlan writes it and where to edit, and on a disk it is write-protected, so
  nobody types there by mistake. What is changed there anyway does not come into Wenlan, and the next
  time Wenlan writes that file it is replaced, or taken away with its page. GitHub and Drive keep the
  version before in their own history. Whichever computer is on can write these files, because the list of their names travels with the
  library. Today the folder says it once, in its `README.md` on GitHub and in the instructions file in a cloud folder.
  Tests to write:
  `ux_anywhere_21_a_file_for_reading_says_so_and_is_write_protected`,
  `ux_anywhere_21_any_computer_takes_away_what_left_the_library`.
- **UX-ANYWHERE-22** `planned` A person who keeps the library in Google Drive needs only
  a Google account, not Google's Drive app on the computer. Today a library in Google
  Drive is a folder that Google's app keeps in step. All of what follows is proposed by
  the agents, not yet confirmed by Qi-Xuan: Wenlan asks Google only for the files it made
  or the person picked, so it cannot open anything else of theirs. A library that
  Google's app put there is copied over once, after the person's yes, compared before the
  old folder is left, and the old folder stays until the person removes it.
  Tests to write:
  `ux_anywhere_22_a_library_syncs_through_google_drive_without_googles_app`,
  `ux_anywhere_22_a_folder_from_googles_app_is_copied_once_after_a_yes`.
  原文：「it's not an ideal experiences where people experiences to use the Drive app. What if the users, they don't have the Google Drive app, but they still have the Google Drive services, right? And would OpenDAL help us to have a better experience to just not having it」（2027-01-01 03:27Z, voice-typed）
- **UX-ANYWHERE-23** `planned` Memories, rules and skills can be read in the shared copy
  too, wherever the library is kept, in the folders of UX-ANYWHERE-25. Today only pages
  can (UX-ANYWHERE-7). Proposed by the agents, not yet confirmed by Qi-Xuan, the rest: memories are one file per month in the folder of their Space,
  newest first, each with its day and who saved it, so a save writes one small file
  again. Rules are one file for the rules every AI tool gets, one per tool with rules of
  its own, and one file per rule that is read only when needed. A skill is a folder with
  its `SKILL.md` and other text files, as an AI tool reads them. They hold the newest text
  only, and only what the library itself syncs, so nothing of a team's or another
  person's. An edit made to them on GitHub does not come into Wenlan, as with pages (UX-ANYWHERE-21).
  What is forgotten or removed in Wenlan leaves them with the next sync, and GitHub's own
  history keeps it. Two computers write the same files from the same library.
  Tests to write:
  `ux_anywhere_23_memories_rules_and_skills_have_a_folder_to_read`,
  `ux_anywhere_23_a_forgotten_memory_leaves_the_folder`.
  原文：to "Should memories, rules and skills get a readable folder too?"：「Yes...」（2027-01-01 05:43Z）

- **UX-ANYWHERE-24** `planned` What of a library travels, and what stays. Nothing stays
  behind without a reason written here.
  - **Travels today:** pages, the pictures in them (each up to 20 MB, 200 MB in all), memories,
    rules for AI tools, the skills the person gave every AI tool, changes an AI tool proposes to a locked page, and the order of the sidebar with
    the names in it. Rules, skills and the order travel once the person is signed in or keeps the
    library on GitHub.
  - **Should be added** (suggested by the agents, no answer yet): a page's looks, maps, the
    settings of a Space and its skills. Its "How I work" pages are open.
  - **Will be added** (decided by Qi-Xuan, 2027-01-01 07:52Z, 「Yes」): agents and connectors, in the
    folders `agents` and `connectors` of UX-ANYWHERE-25. Today they are only shared between the AI
    tools of one computer (UX-SKILL-26). What UX-SKILL-26 leaves in a tool stays there, for the
    reasons it gives. A connector (an MCP server) travels without its keys. Suggested by
    the agents: the file names the setting a key is in, the person gives each computer the key themselves, and a
    connector with a key written inside it stays on its computer, and Wenlan says so.
  - **No place of their own, with the reason** (decided with the same yes): a hook comes later,
    because it runs programs by itself, so each computer asks first. Each AI tool installs its own
    plugins, and Wenlan may keep a list of them later. `DESIGN.md` and decisions describe one project, so they are
    pages in its Space or stay with its code. `AGENTS.md` is what `rules` becomes in each tool.
  - **Suggested by the agents, no answer yet:** a command goes with the skills, because it is a skill
    the person starts by name. Permissions stay with each tool. There is no `SOUL.md`. How every AI tool talks
    is a rule, and the character of one agent stands in its own file.
  - **Will be added** (decided by Qi-Xuan, 2027-01-01 08:04Z): About you, to the person's own
    computers and never to a team (UX-ANYWHERE-28).
  - **Found missing on 2027-01-01** (「What sth in locally ow haven't find their way home here?」,
    07:53Z), suggested by the agents, no answer yet: files the person added to Wenlan as a source are
    copied to `~/.wenlan/sources`. Their text is in the library, and the files are in no shared copy. The
    daily backup holds them (UX-CLI-22). They get a folder `sources` and stay on their computer. A theme the person made, and their picture, stay on their computer.
  - **Will be added** (decided by Qi-Xuan, 2027-01-01 18:44Z): the Brief and handoffs, to the
    person's own computers and their GitHub or Drive, in the second of two steps (UX-ANYWHERE-31). It takes the place of
    「Handoffs and briefs put them in the todo later」 (02:19Z).
  - **Later,** suggested by the agents: people and topics the person named or joined, and
    the other suggestions that wait for the person, so they can be answered on any computer.
  - **Stays out** (suggested by the agents): sign-ins and keys, always. Settings of one computer.
    Conversations kept whole, which are large and the most private. Files and folders that are only connected stay where the
    person keeps them, and the page keeps the link. The search index, which each computer makes again.
    Programs, logs and the daily backups.
  A kind of thing added to Wenlan later gets a line here in the same change. Proposed by the agents, not yet confirmed by Qi-Xuan: whether something may
  go into the shared copy is decided in one place for every kind, the saved versions and the folders to read alike. Export and sending to a team have their own requirements. The daily backup
  stays on the computer and has its own list (UX-CLI-22).
  Tests to write:
  `ux_anywhere_24_every_kind_wenlan_keeps_travels_or_has_a_reason_to_stay`,
  `ux_anywhere_24_what_stays_is_in_no_shared_copy`.
  原文：「Are u sure that capture everything we have currently?」（2027-01-01 06:22Z）；「I don't want to let the discussion fade away.」（2027-01-01 06:46Z）；「I remember we had like that something like then the agent and I don't know, like plugin, like connector, like basically many more harness files」（2027-01-01 07:45Z）

- **UX-ANYWHERE-25** `planned` One folder a person can see, `Wenlan`, holds their whole
  library, and each Space is one folder in it. Decided by Qi-Xuan, 2027-01-01 07:33Z, `agents` and
  `connectors` at 07:52Z, `BRIEF.md` and `handoffs` at 18:44Z.
  Nothing has moved yet.

  ```text
  ~/Wenlan/
    spaces/
      Trips/     BRIEF.md  handoffs/  pages/  memories/  rules/  skills/
      Work/      BRIEF.md  handoffs/  pages/  memories/  rules/  skills/
    pages/       pages in no Space
    memories/    memories in no Space
    rules/       rules that count everywhere
    skills/      skills that count everywhere
    agents/      agents for every AI tool, when there are any
    connectors/  connectors for every AI tool, without keys, when there are any
    USER.md      About you
    .wenlan/     Wenlan's own files
  ```

  - **Today:** pages (unless the person chose another folder), `USER.md`, saved skills and the
    rules read only when needed are in a hidden folder, `~/.wenlan`, beside the program. The rules
    every AI tool gets, each tool's own, and skills brought in from a tool are in the rules store in
    Wenlan's data folder. Agents and connectors have no original there. They are in each tool's own folder
    and settings, and the rules store remembers what Wenlan put where. The pages of a Space have a folder only when the person chose that,
    and its skills are in `~/.wenlan/spaces/<Space>/skills/`. Memories have no folder made for a
    person to read (UX-ANYWHERE-27). Another requirement that names `~/.wenlan` or Wenlan's folder means
    this place, until the move.
  - **What counts there:** pages, rules, skills, agents, connectors and About you in this folder are
    the real files, and an edit made in any editor stands. A person who has no agents or no connectors never sees
    that folder. Memories are for reading, and so are the Brief and handoffs (UX-ANYWHERE-31). About you, rules,
    skills, agents, connectors and memories are never taken for pages, so what shares or exports pages
    never meets them (UX-YOU-5). Pages are read and written only in `pages` folders. A connected
    Obsidian vault keeps its copy inside `pages/`, whatever its name is, and a folder that lies in the library
    cannot be connected.
  - **The folder a file lies in says which Space it is in.** Proposed by the agents, not yet confirmed by Qi-Xuan: a note in `spaces/Work/pages/Rules` gives
    rules to Work only, whether or not anything else records a Space for it. Two Spaces whose names differ
    only in capitals get two folders. A Space keeps its folder until it is renamed. Then
    its folder gets the new name, one no other Space has, and everything in it goes along. A name that a folder cannot have on Mac, Windows or Linux
    is written in a way that all three take.
  - **An edit made by hand.** Proposed by the agents, not yet confirmed by Qi-Xuan: it counts once the file has not changed for five seconds. A file that is gone for less than
    that deletes nothing. Where Wenlan puts a file together itself, such as a saved skill with the
    person's additions, an edit in it is kept before the file is written again. Another file changed or
    added by hand in a skill's folder stops that skill's update, and Wenlan names the file.
  - **The rules as files.** Proposed by the agents, not yet confirmed by Qi-Xuan: in `rules` at the top, `Every AI tool.md` holds the
    rules every AI tool gets, and `Only Codex.md` those of one tool, a file for each tool that has some. An edit there reaches the tools, stands in the
    rules' history and can be undone. A rule file that is gone or empty removes no rule, Wenlan writes it again. When the
    same lines were changed in Wenlan too, or the edit holds a key, the file stays as it is and Wenlan says so. Where the rules of a Space and those read only when they fit get their files is open.
  - **A key in a connector's file.** Proposed by the agents, not yet confirmed by Qi-Xuan: the file stays where it is, goes to no AI tool and into no backup,
    and Wenlan says so.
  - **An agent or a connector that comes from another computer.** Proposed by the agents, not yet confirmed by Qi-Xuan: it is off there until the person turns it
    on, because it can start a program.
  - **`.wenlan` inside it** holds what the library needs and a person leaves alone. The search
    index, sign-ins and settings of this one computer stay in Wenlan's data folder.
  - **In GitHub or Drive** the folders have the same names, and `USER.md` is there once it travels
    (UX-ANYWHERE-28). There `.wenlan` holds every saved version, which the computers need to
    sync. It takes the place of `Sync data`, and of `同步資料（請勿打開）` in a Google Drive or iCloud
    folder. The folders to read take the place of `Pages`, and of `給 AI 讀的頁面`. Proposed by the agents, not yet
    confirmed by Qi-Xuan: a newer Wenlan knows both names. It starts a new library with the new ones
    and never renames a folder that is there, because an older Wenlan would start a
    second library in that cloud folder. When an existing one gets the new names, and where a phone AI then leaves its
    files (`收件匣` today), is open. The move of a computer's folder leaves the names in an
    existing shared copy alone. The saved versions alone bring a library back on a new computer, without the
    folders to read.
  - **The program** is in `~/.local/bin`, a place for programs of one person that other tools use on Mac and Linux too. On Windows,
    proposed by the agents, `%LOCALAPPDATA%\Programs\Wenlan\bin`, beside the app. One release before,
    the plugins learn to look there.
  - **The plugins on a new computer.** Proposed by the agents, not yet confirmed by Qi-Xuan: before a version stops making the old folder, each way to install it
    is tried with the plugins people have, and both the program and the Space they pick must be right. A plugin too
    old for it says so.
  - **The old `~/.wenlan`**: a new install never gets it. One that is there stays while plugins, terminals or
    AI tools' settings still look there for the program, with a few links, or a copy of the program on
    Windows, where such a link may need special rights. Wenlan never promises that it will disappear.
    原文：「Sounds good」（2027-01-01 08:20Z，對「New users never get it, yours stays while old tools use it」和程式放在 `~/.local/bin`）
  - **How people get there:** first a version that understands both layouts and moves nothing.
    Then Wenlan asks once, and moves pages, Spaces, rules, skills, agents, connectors and About you together.
    Proposed by the agents, not yet confirmed by Qi-Xuan, the rest: if one
    part cannot be moved, all of it stays where it was. An edit made during the move counts. The old files
    stay until the new ones have been compared. A move that was cut off is finished or taken back before
    Wenlan opens the library, and it never opens two. A library that was moved can be moved back in one step, with what was written since. The daily backup
    (UX-CLI-22) holds every part of the new folder one time, apart from a file Wenlan holds back because of a key in it, and an older backup can still be used. What an older
    program still saves in the old place after the move is never joined by itself. It is kept apart, a page in the archive and anything else as its own file, no
    AI tool reads it, and Wenlan tells the person. A pages folder the person chose themselves stays where it is. Without a yes nothing moves, and nothing
    stops working. If a `Wenlan` folder that is not a library is there already, Wenlan
    leaves it alone and says so.
  - **One library with Spaces**, not several libraries or vaults for one person. A Space is
    one folder, so it can be opened, copied or given to someone as a whole.
  - **Turned down:** `System (do not edit)` (「I don't like the system name.」, 06:45Z) and
    `versions` (「I don't like to code a version as well.」, 06:46Z) for the folder of saved
    versions, `Sync data` (「can it be more better named?」, 06:22Z), and keeping `.wenlan` beside
    `Wenlan` (「I mean why .wenlan not sit under wenlan」, 07:27Z).
  - **What has no place yet,** suggested by the agents, no answer yet:
    - Where the Brief's earlier states go is open. The Brief and handoffs themselves have a place
      (UX-ANYWHERE-31).
    - Session logs of older versions, in `~/.wenlan/sessions`, stay where they are. Wenlan writes them no
      more, and people let their AI tools keep their own handoffs there.
    - Files added as a source go to `sources` at the top, and the pages' links to them follow.
    - How a page looks, maps and the settings of a Space go to `.wenlan`.
    - What belongs to one computer goes to Wenlan's data folder: `spaces.toml`, which
      names folders with code, and the undo steps of About you.
    - A connected Obsidian vault stays where it is. Wenlan's copy of its notes stays with the pages.
    - Saves that wait for Wenlan to start are taken in before the move.
    - Anything else found in `~/.wenlan` stays there untouched, and Wenlan lists it for the person:
      working documents their rules send there, scripts an AI tool's settings point at, and a Git history the
      person keeps of the folder, which will show the moved pages as deleted. For such a person the old folder keeps
      more than links.
    - A link in the old program folder that points at another build is left as it is.
  Tests to write: `ux_anywhere_25_a_version_that_knows_both_layouts_moves_nothing`,
  `ux_anywhere_25_memories_rules_and_skills_are_never_taken_for_pages`,
  `ux_anywhere_25_a_connected_vault_named_rules_gets_no_rule`,
  `ux_anywhere_25_one_yes_moves_everything_or_nothing`,
  `ux_anywhere_25_an_edit_during_the_move_is_kept`,
  `ux_anywhere_25_an_edit_in_a_rule_file_reaches_every_tool`,
  `ux_anywhere_25_a_rule_file_gone_or_empty_removes_no_rule`,
  `ux_anywhere_25_a_backup_from_before_the_move_still_works`,
  `ux_anywhere_25_the_saved_versions_alone_bring_the_library_back`,
  `ux_anywhere_25_what_has_no_place_stays_and_is_listed`,
  `ux_anywhere_25_a_connector_file_never_holds_a_key`,
  `ux_anywhere_25_a_late_save_in_the_old_place_is_kept_and_read_by_no_ai`,
  `ux_anywhere_25_the_readable_folders_have_the_same_names_in_both_places`.
  原文：「I don't see the space separation in anywhere.」（2027-01-01 07:25Z）；「Space, why not a dedicated folder?」（07:27Z）；「What about this, what's the best future status」（07:28Z）；to the picture above：「Yes, please update related spec docs」（07:33Z）；to adding `agents` and `connectors`：「Yes, what about SOUL.md?」（07:52Z）；「What sth in locally ow haven't find their way home here? There's the migration coming」（07:53Z）

- **UX-ANYWHERE-26** `planned` A person can have their own library and be in a team at the same
  time, and the pages, memories, rules and skills of one never enter the other's place unless the person sends them. Proposed by the agents, not yet confirmed by Qi-Xuan: a page that came from a team stays the
  team's after the person leaves it, also when it is renamed or brought back from the archive, until they make a copy of their own.
  - **Today:** one computer that stays on keeps the team's pages, and teammates read them from
    there. A page reaches the team only when the person sends it (UX-SHARE-2), as a second copy,
    and the person's own stays where it was.
    The names of a team's Spaces and folders do go along in the order of the sidebar.
    Tried on a made-up library on 2027-01-01 with one person: a page that was not sent was nowhere
    in the team's folder. Not tried: a second person who joins.
    On the computer that keeps a team's pages, the daily backup also holds the copies teammates
    read, with the team's rules and skills. They never go back by themselves, so going back to an
    older backup shows teammates no page that was taken back since (UX-CLI-22). Who is in the
    team stays out of every backup.
  - **Later, a direction the agents proposed (shown to Qi-Xuan 2027-01-01 07:01Z, no answer to this part):** the team gets a private place of its own, such as
    `acme/wenlan` in the company's GitHub, never inside a person's. It has the same shape as a
    person's library (UX-ANYWHERE-25): folders for what the whole team sees, and one folder per
    team Space. There is no folder per member, because what a member has not sent stays in
    that member's own library. Teams come after the personal library.
  - **Open:** whether a team Space that only some members may see gets a repository of its own,
    since GitHub lets people into a whole repository and not into one folder.
  Tests to write: `ux_anywhere_26_a_page_not_sent_is_nowhere_in_the_teams_place`,
  `ux_anywhere_26_the_persons_shared_copy_holds_no_page_of_a_team`,
  `ux_anywhere_26_a_teams_page_stays_out_after_leaving`.
  原文：「and the team dir structure, what about a person and a team at the same time」（2027-01-01 06:23Z）

- **UX-ANYWHERE-27** `planned` A person can read their memories as files on their own
  computer, signed in or not: `Wenlan/spaces/<Space>/memories/<year>-<month>.md`, and
  `Wenlan/memories/` for those in no Space (UX-ANYWHERE-25), as in the
  shared copy (UX-ANYWHERE-23). Today each memory is
  a file already, but in the data folder, one per memory and named by a code.
  Proposed by the agents, not yet confirmed by Qi-Xuan, the rest: newest first, each with its day and who saved it.
  The folder is for reading. Each file says at the top that Wenlan writes it and that a change made
  there is not taken in (UX-ANYWHERE-21). What is forgotten or deleted leaves the file within 5 minutes. It is one more thing written
  from the library and never read back, so the
  file copy in the data folder stays what Wenlan rebuilds from: moving that copy here would put what a restore depends
  on where anyone can edit it.
  Tests to write: `ux_anywhere_27_memories_are_readable_files_on_this_computer`,
  `ux_anywhere_27_a_forgotten_memory_leaves_the_file`,
  `ux_anywhere_27_an_edit_in_the_folder_changes_no_memory`.
  原文：「Why memory still in database? Isn't that already in the markdown? Or is something undone? It's the gaps too close.」（2027-01-01 06:55Z, the last part read as "it's the gap to close"）

- **UX-ANYWHERE-28** `planned` About you is the same on each of the person's own computers, so every
  AI tool knows them everywhere. Decided by Qi-Xuan, 2027-01-01 08:04Z. Not built: today it stays on
  the computer where it was written (UX-YOU-5).
  - It goes through the person's own GitHub or Drive, in the private shared copy, and nowhere else. A team, a shared
    page, search and export never hold it. Proposed by the agents, not yet confirmed by Qi-Xuan: on GitHub Wenlan looks who else can
    open the repository before it sends this page, each time. When there is someone, no new version of About you is sent and Wenlan says why. What was sent before stays in that repository and its history, and Wenlan says that too. In a cloud
    folder Wenlan cannot look, so there it goes along only after the person said yes to it, once, where they pick the folder.
  - `docs/PRIVACY.md` says so before a version that does it is released.
  - Proposed by the agents, not yet confirmed by Qi-Xuan: when two computers each have one of their own, the lines
    of both stay and the same line is there once. After that, a line taken off on one computer goes on the
    others and does not come back from a copy that never saw it taken off. The person can write it again. A plan ends on the same day everywhere. What the person once said word for word, and the steps to take a change back, stay on
    the computer where they are. The one question of UX-ANYWHERE-14 names the page when both sides have one.
  Tests to write:
  `ux_anywhere_28_about_you_reaches_the_persons_other_computer`,
  `ux_anywhere_28_a_teams_place_never_holds_about_you`,
  `ux_anywhere_28_a_line_taken_off_does_not_come_back`,
  `ux_anywhere_28_a_repository_others_can_open_gets_no_about_you`.
  原文：「Yes」（2027-01-01 08:04Z, to「should About you (`USER.md`) also go to your other computers?」, with the privacy page updated first）

- **UX-ANYWHERE-29** `planned` Proposed by the agents, not yet confirmed by Qi-Xuan: a Space is the
  same Space on every computer, whatever it is called. Renamed on one, it is renamed on the others, and
  what a sleeping computer wrote in it lands in the same Space. A new Space with an old name is
  another one. A name never decides which AI tools may read a page: one whose Space is not known
  for sure is kept in the archive until the person says where it belongs: until then no AI tool reads it and a rule in it applies nowhere. A version of Wenlan from before this stops syncing and says what UX-ANYWHERE-18 describes. One folder name belongs to one Space, for its pages, memories, rules and skills alike, and works on
  Mac, Windows and Linux, also when two names differ only in capital letters.
  Tests to write:
  `ux_anywhere_29_a_late_edit_follows_its_space_after_a_rename`,
  `ux_anywhere_29_a_page_whose_space_is_not_known_waits_unread`,
  `ux_anywhere_29_one_folder_name_for_every_kind_on_every_system`.

- **UX-ANYWHERE-30** `planned` Proposed by the agents, not yet confirmed by Qi-Xuan: a person can find out
  what they could get back. Where the library is kept, one line says when it was last complete in the other
  place. Behind it stand what is only on this computer, what is only in GitHub or Drive, what was too large to go along, and
  which computers are behind. Wenlan does not say that every computer has the library, or that the old place can be deleted, while a
  computer lacks something, unless the person removed that computer. A Space can be exported as a whole, with its pictures. What to delete when
  someone leaves Wenlan names every folder, the new one too.
  Tests to write:
  `ux_anywhere_30_the_line_says_when_the_library_was_last_complete`,
  `ux_anywhere_30_an_exported_space_has_its_pictures`.

- **UX-ANYWHERE-31** `planned` A person can read where each job stands as files in the folder of its
  Space (UX-ANYWHERE-25): `BRIEF.md`, a short overview with one line per job, and `handoffs/`, one
  page per open job with the details. Decided by Qi-Xuan, 2027-01-01 18:44Z, to the folder picture and the two
  steps told before the yes.
  - **Today** there are no such files. The Brief is in the library, a line per job and, when an AI tool
    wrote them (UX-HAND-1) or Wenlan filled them in (UX-HAND-3), its details.
  - AI tools write both through Wenlan, and the person only reads the files.
  - A finished job's page leaves `handoffs/` and stays findable in Wenlan.
  - **Two steps.** First the files on each computer, each showing its own Brief. Then the same folders on the person's
    other computers and in their own GitHub or Drive, with the rest of the joining work, because two chats can change
    the same Brief at once.
  - A team Space gets neither for now, so private work never lands where a team looks.
  - Proposed by the agents, not yet confirmed by Qi-Xuan, the rest:
    - The files show what the Brief already holds, so there is no second copy to keep current. Each says at the
      top that Wenlan writes it and that a change made there is not taken in, as for memories (UX-ANYWHERE-27).
      They are never taken for pages, so what shares or exports pages never meets them.
    - A Space that is given to a team or to someone else goes without them.
    - Every open job has a page. One without details says so there.
    - A finished job's line leaves `BRIEF.md` too. A search in Wenlan for words of its line finds it,
      with the day it was finished, and for words of its details on a computer that has them.
    - Text Wenlan took from a chat word for word, which it does when a chat stopped without a handoff and no AI could sum it up, stays on
      its computer. The page in the shared copy has the line, and says that the details are on that computer.
    - The second step waits until a Space is the same Space everywhere (UX-ANYWHERE-29). Jobs are then joined
      one by one. Two new jobs both stay. When one job was changed on two computers, the newest words are in the Brief and the others in its
      history. One that was finished here and changed there is open again.
    - `docs/PRIVACY.md` says that the Brief and handoffs go along before a version does it.
    - Handoffs that people's AI tools keep in `~/.wenlan/sessions` stay where they are.
  Tests to write: `ux_anywhere_31_every_open_job_has_its_line_and_its_page`,
  `ux_anywhere_31_a_finished_job_leaves_the_files_and_a_search_finds_it`,
  `ux_anywhere_31_an_edit_in_a_file_changes_no_job`,
  `ux_anywhere_31_a_team_space_gets_no_brief_file`,
  `ux_anywhere_31_a_space_given_to_a_team_goes_without_brief_and_handoffs`,
  `ux_anywhere_31_words_taken_from_a_chat_stay_on_the_computer`,
  `ux_anywhere_31_jobs_changed_on_two_computers_are_joined_one_by_one`.
  原文：「Let's address the saved location with the file structures together」（2027-01-01 18:36Z）；「Yes!」（18:44Z, to the folder picture with `BRIEF.md` and `handoffs/`, after the two steps were told）

### How a build is checked against this section

A requirement marked `planned` here becomes `shipped` only when its row has passed on the
build that ships. Who checks did not build it ([how we check](../how-we-check.md)). A row
that could not be run is `unchecked`, never a pass. 7 is built already. "First" is what 0.25 needs, "Later" has its own OK. Which part of a row is "First" and which "Later" is proposed by the agents.

|Requirement|When|Runs by itself on every change|Tried by hand before it counts|
|---|---|---|---|
|12 nothing lost|First|random edits on three copies, 200 runs, every kind of item|two real computers, one of them Windows, both offline, then together|
|11, 18, 19 which copy, old and new, no special computer|First|the tests named there|the same two computers, one on 0.24.10|
|13 nothing to install, no Git words|First|a run with no Git on the computer; the word list against our texts|a Mac without developer tools, and Windows|
|14, 15 joining libraries, seeing and undoing|First|the tests named there|the screens walked on a copy of real data|
|4 quickly|First|a copy that is behind says so|twenty timed edits between two computers on home internet, 18 within 60 seconds|
|7 readable on GitHub|First|the file names and texts|the repository opened in a browser|
|23 memories, rules and skills readable too|First|the tests named there|the repository opened in a browser, on a made-up library|
|24 what travels|First|the tests named there|two computers and the shared copy opened side by side, on a made-up library with every kind|
|25 one folder, a folder per Space|First: the version that moves nothing. Later, in a release after it: the question and the move|the tests named there|a copy of a real library moved, and moved back, on a Mac and on Windows, the folder open in Obsidian, and an installed plugin of 0.24.10 still finding Wenlan|
|27 memories readable on the computer|Later, with the move of 25, so that no folder appears before the question|the tests named there|the folder opened in a file manager on a made-up library with two Spaces|
|31 the Brief and open jobs readable|Later, with the move of 25: the files on one computer. After 29: the other computers and the shared copy|the tests named there|both files read in a plain editor with Wenlan stopped, on a made-up library with two Spaces; then one job changed on two computers, both offline|
|29 a Space by any name|First: a late edit follows its Space. Later, with the move of 25: the folders|the tests named there|a Space renamed on one of two computers while the other is off|
|30 what could be brought back|First: the line and its list. Later: the export|the tests named there|the line read on a computer that is behind|
|28 About you on the person's other computers|First|the tests named there|one line added to a made-up About you on one computer, read by an AI tool on the other|
|26 a person and a team|First: the backup. Later: the rest|the tests named there|the computer that keeps the team gone back to a backup; two people on two computers, one page sent and one not|
|21 folders for reading take nothing in|First, before a second computer writes those files|the tests named there|a file changed in the browser|
|1, 5, 9 reach with computers off|First, after its own OK to build|the tests named there, on a made-up library of 5,000 pages|two real AI tools on the web, all computers off: save in one, read in the other, one of them in Chinese|
|6, 16 private, and what the service may open|First|the limits and the switch|the access list at GitHub before and after switching off; the privacy page read against the code|
|8 upkeep by the person's AI|First|the pages named after a save|one real chat|
|20 a lost computer or account|First|the tests named there|one of two computers removed from the other|
|22 Google Drive without its app|Later, with Google Drive|the tests named there|a Mac and a Windows computer without the Drive app, one real Google account|
|2, 3, 17 another place, moving, leaving|Later, with Google Drive|the same tests on each place we offer|a move between two places with a computer asleep|
|6 end-to-end encryption|Later|the test named there|set when it is designed, with what happens when the key is lost|
|10 room for a phone app|Later|none|read by a reviewer when the service is designed|

## From the terminal

- **UX-CLI-1** `shipped` Same things, two doors. Whatever an AI tool can do in
  Wenlan, a person can do from the terminal under the matching name
  (`write_page` is `wenlan pages write`), and `wenlan tool call` reaches any
  tool by its own name. What is decided to stay in the terminal alone is installing, setting up, team,
  taking a change back (`wenlan undo`), going back to a backup, and what only
  the person may do with skills (UX-SKILL-12, UX-SKILL-13). Undo and backups
  are kept from AI tools on purpose (#1762, #1956; Qi-Xuan's card of
  2026-12-24). As built on 2026-12-31 the terminal also has other commands no AI
  tool has, among them export, `wenlan activity`, `wenlan outbox`, adding,
  removing and ordering Spaces, locking and unlocking a page, merging,
  archiving and restoring topics and giving them another name, the folders and files Wenlan
  reads, and the repository pull request. Whether each of these stays in the
  terminal alone is not decided: listed by the agents, not yet confirmed by
  Qi-Xuan.
  Saving and removing a rule is one of the same things: `wenlan rules add`
  is `add_rule` and `wenlan rules remove` is `remove_rule` (UX-SKILL-14).
  原文：「建議指令要完整，然後明確跟 MCP 的分工，有時候我還是會不太清楚區別」（2026-11-15 21:03Z）；「要的，以及你其他建議也同意。」（2026-11-15 21:36Z）。
- **UX-CLI-2** `shipped` `wenlan --help` fits one screen: what a person needs
  in the first week, in named groups. Everything else is under
  `wenlan help all`. A command that leaves the short help, or gets a new name,
  keeps working under its old name.
  原文：「精簡這些，總感覺亂亂的」（2026-11-15 21:06Z）；選擇卡「四項都做」（2026-11-16 07:07Z）；選擇卡「wenlan repo」（2026-11-16 08:15Z）；第一頁只留 Start、Daily、Team 三組的草稿回「可」（2026-11-18 00:58Z）。
- **UX-CLI-3** `shipped` Turning Wenlan on and off uses plain words:
  `wenlan start`, `wenlan stop`, `wenlan restart`.
  原文：「background 要改名？感覺像是 restart 就挺直觀的。」（2026-11-15 21:35Z）；「要的，以及你其他建議也同意。」（2026-11-15 21:36Z）。
- **UX-CLI-4** `shipped` When something fails, the terminal says what happened
  in plain words and names the next command to run. A refusal shows Wenlan's
  own sentence, not a status code or an address. When Wenlan on this
  computer cannot be reached, the terminal prints one line: Wenlan is not
  running, at which local address when the command knows it, and `wenlan
  start`. The operating-system error under it is left out. For Wenlan on
  another host the cause stays, and the line does not say Wenlan is not
  running. When another program on this computer took Wenlan's address, the
  terminal and the AI tools say that and what to do, never that program's own
  answer, and a capture is kept as it is when Wenlan is off. `wenlan status`
  names the command that starts a stopped Wenlan. When something cannot be
  saved or started because the disk is full, the terminal and the AI tools say
  the disk is full and to free some space; when Wenlan may not write in its
  pages folder or its library, they say that, and `wenlan doctor` names the
  folder. A library this account may not write in is named the same way by
  every command that meets it, `start`, `open`, `setup`, `capture`, `status` and
  `doctor` among them, with what to do; none sends the person to another
  command to learn why. A start that ends at once says why on a Mac and on Linux with no
  systemd user session. When
  Wenlan goes away before it answers a save, the terminal says it may not have
  been done. A proxy set in the environment never hides a Wenlan that runs
  here. A command other tools have and
  Wenlan does not (`update`, `logs`, `save`) names the one that does it.
  `wenlan sources list` names the connected folders and what is wrong with one
  that cannot be read, one this account may not open included.
  When the pages folder was moved or deleted, `wenlan pages` and `wenlan
  doctor` say so, that Wenlan still has the pages, and how to get the files back.
  While it runs, Wenlan does not make a deleted folder again by itself, since
  the person may put it back. A save, or the next start, makes a new one, and
  the other pages get their files back in it by themselves: 500 at a time, every
  half minute. A linked vault's notes stay in the vault, and their pages wait
  without a file until the note changes there. A change that
  failed is named in words, never by an AI tool's own command (`write_page`).
  `wenlan status` and `wenlan doctor` say when the settings file is damaged,
  which file it is, and when search works by exact words only because its model
  is missing. Tests `connect_errors_are_one_plain_line_across_cli_commands`,
  `ux_cli_4_the_terminal_gets_no_words_meant_for_an_ai_tool`,
  `ux_cli_4_the_terminal_hears_why_another_computer_did_not_answer`,
  `ux_cli_4_any_answer_from_another_program_is_called_that`,
  `ux_cli_4_a_person_reads_a_refusal_without_its_code`,
  `ux_cli_4_connect_failure_line_for_each_chain_send_builds`,
  `ux_cli_4_a_bare_or_only_named_transport_error_gets_the_generic_line`,
  `ux_cli_4_an_error_that_is_not_a_connect_failure_keeps_its_chain`,
  `ux_cli_4_only_the_daemons_own_failure_on_a_full_disk_is_about_the_disk`,
  `ux_cli_4_a_file_that_does_not_fit_names_the_full_disk`,
  `ux_cli_4_a_pages_folder_that_takes_no_file_is_noticed`,
  `ux_cli_4_only_a_refused_file_is_about_the_locked_pages_folder`,
  `ux_cli_4_a_wenlan_that_stops_midway_is_not_a_transport_error`,
  `ux_cli_4_a_command_wenlan_does_not_have_names_the_one_that_does_it`,
  `ux_cli_4_a_damaged_settings_file_is_named`,
  `ux_cli_4_a_dash_captures_what_is_piped_in`,
  `ux_cli_4_a_proxy_does_not_hide_a_wenlan_that_runs`,
  `ux_cli_4_status_says_when_search_has_no_model`,
  `ux_cli_4_connected_folders_are_listed_with_what_is_wrong`,
  `ux_cli_4_a_pages_folder_that_is_gone_is_not_an_empty_library`,
  `ux_cli_4_a_save_after_the_pages_folder_was_deleted_brings_the_rest_back`,
  `ux_cli_4_a_deleted_pages_folder_leaves_a_vaults_only_note_alone`,
  `ux_cli_4_a_library_of_another_account_is_named`,
  `ux_cli_4_another_program_on_the_port_is_named_and_a_capture_is_kept` and
  `ux_cli_4_a_refusal_from_another_program_is_not_called_wenlans`.
  原文：「要讓體驗簡潔易懂」（2026-11-16 08:23Z）。
- **UX-CLI-5** `shipped` The repository is the Space, and nobody has to set it
  up. The first time something is saved from a git repository of yours, by an AI
  tool started there or by `wenlan capture`, Wenlan makes a Space named after
  the repository's folder and saves it there. The reply says so in one line
  (the AI tool is asked to pass it on, so the person sees it in the chat),
  with how many earlier saves came along, when any did, and the command that
  takes the Space back. Activity shows the same, with Undo for a week while the Space is there. From then on the terminal and every AI tool started in that folder use
  that Space without being told, and `wenlan status` shows which Space the
  folder uses.
  A repository counts as yours when it has no `origin`, when one of its latest
  5,000 commits carries your git email, or when GitHub lets you push to it.
  In anyone else's, in your home folder and in a temporary folder no Space is
  made and the save goes where it went before; the terminal says once which of
  these it was. Neither is one made when you
  chose a default Space, named a Space, mapped the folder to one, removed the
  one Wenlan made for this repository, or removed another Space of that name
  whose saves still carry it. A preference or a fact about you belongs
  to no project: it makes no Space and is not put in the folder's, so every
  project finds it. A Space you renamed is still that repository's
  for saves. Two repositories whose folders have the same name share one Space;
  a folder mapping in `~/.wenlan/spaces.toml` keeps them apart.
  Earlier saves in no Space come along when Wenlan knows their conversation ran
  in the same repository. One that a page cites, one that waits for you, a
  preference and a fact about you stay where they are. Removing the Space undoes
  all of it: the saves stay, in no Space. Known limit: when two computers share
  one library, a save the other computer made in that Space before it heard of
  the removal or the new name brings the old Space back.
  Nothing you saved before drops out of sight: when the folder picked the Space
  and a search there finds fewer results than asked for, `recall` fills up with
  what is saved in no Space, and says which those are. A full answer still gets
  up to two preferences or facts about you, when they are among the best matches
  of the whole library. Memories on hold that are in no Space are asked about
  there too (`decide_held_memory`).
  `wenlan init` stays for what needs a yes or a wish: it makes the Space at
  once, also in a repository that is not yours, ties the two so that
  `wenlan repo publish` can open pull requests, and connects the AI tools on
  this computer. `wenlan spaces` and `wenlan repo` keep working and
  sit under `wenlan help all`. The first `wenlan repo publish` asks
  once whether to open a pull request every day, and Enter means yes;
  with nobody to ask, the daily run stays off and the command that turns it
  on is named, with the Space, the repository and an AI tool installed here. That daily run saves the wiki pages it writes without asking,
  whichever AI tool does it, unless the person set that tool to ask. Wenlan never ties a repository that is not yours without a yes;
  a repository GitHub lets you push to (your team's) counts as yours.
  Tests `ux_cli_5_the_first_save_in_your_repository_makes_its_space`,
  `ux_cli_5_a_removed_project_space_is_not_made_again`,
  `ux_cli_5_a_renamed_project_space_still_takes_its_saves`,
  `ux_cli_5_a_default_space_you_chose_keeps_your_saves`,
  `ux_cli_5_earlier_saves_of_the_repository_come_along`,
  `ux_cli_5_whose_repository_it_is`,
  `ux_cli_5_no_space_in_a_temporary_folder_is_said_as_that`,
  `ux_cli_5_a_first_save_from_an_ai_tool_makes_the_space_and_says_so`,
  `ux_cli_5_the_ai_tool_is_asked_to_say_the_new_space`,
  `ux_cli_5_a_preference_makes_no_space`,
  `ux_cli_5_a_held_preference_is_offered_inside_a_project`,
  `ux_cli_5_a_preference_stays_out_of_the_folders_space`,
  "UX-CLI-5 says which Space a first save made, and undoes it"
  (`ActivityFeed.test.tsx`),
  `ux_cli_5_a_full_recall_still_finds_what_you_prefer`,
  `ux_cli_5_a_repository_github_lets_you_push_to_is_yours`,
  `ux_cli_5_a_mapped_folder_makes_no_space`,
  `ux_cli_5_a_daily_codex_run_may_save_its_wiki_pages`,
  `ux_cli_5_undo_through_the_daemon_gives_the_saves_back`,
  `ux_cli_5_a_removed_project_space_leaves_its_page_files`,
  `ux_cli_5_a_first_publish_with_nobody_to_ask_names_the_daily_command`,
  `ux_cli_5_the_daily_command_names_the_space_the_repository_and_the_tool`,
  `ux_cli_5_recall_fills_up_with_what_is_in_no_space` and
  `ux_cli_5_a_first_capture_makes_the_space_and_says_so`.
  原文：「跟空間啥的一起思考呢？」（2026-11-16 08:15Z）；「對 還有意思是指 讓他們進到 repo 後就可以下指令不用 wenlan repo 動作」（2026-11-16 08:30Z）；「那這樣 wenlan space 還有存在必要？」「還是說要怎麼整合整併」（2026-11-16 08:33Z）；「繼續推進」（2026-11-16 08:35Z）；「感覺可以」（2026-11-16，答「讓 init 多問一句『要不要每天自動開 PR』，預設是要」）；「可」（2026-11-18 06:00Z，答「組織的 repo，init 不要再多一步確認」）。
  Qi-Xuan, 2026-12-29 ("Agree all", on the journey list: "Set up once, never per project").
- **UX-CLI-6** `shipped` One command sets Wenlan up. `wenlan setup` (and
  `npx wenlan setup`) writes the settings and connects every AI tool it finds on
  this computer without asking. It asks a person at most two things, first and
  each answered with Enter: whether to bring a folder in (Enter
  skips; not asked again once a folder is connected, test
  `ux_cli_6_setup_does_not_ask_for_a_folder_again`), and whether to add
  Wenlan's hooks to Codex (Enter means yes; not asked again once they are
  there). A third comes only when hooks of the person's own would be copied
  (UX-CLI-8). Then it says what the person got and nothing else: the connected
  tools, what each tool got from the others (UX-CLI-8), how to undo it, and
  the one thing left by hand, which is restarting the AI tools and trusting the
  hooks in Codex. It ends by naming `wenlan open`. On a system that cannot keep
  Wenlan running in the background, one more line names `wenlan start` for
  after a restart. It shows no menu: a local model or an Anthropic key has
  its own flag. The steps before that speak only when something is wrong: no
  addresses, service files or health lines. Tests
  `ux_cli_6_setup_connects_every_ai_tool_it_finds_and_says_what_is_left`,
  `ux_cli_6_plain_setup_shows_no_menu` and
  `ux_cli_6_setup_in_a_terminal_asks_two_things_and_says_what_you_got`. A tool that already has Wenlan, through its plugin or an earlier
  run, is left as it is. A setup run against a Wenlan on another address
  writes that address into each tool it connects, and refuses one that may hold a key, test
  `a_tool_connected_to_another_wenlan_is_told_its_address`. Running it again keeps a saved key, local model and
  Steep choice, and one line says which; `keys clear`, `models clear` and `steep
  disable` drop them. A key Anthropic refuses is not saved, and a key it could
  not be asked about is saved and says so, test
  `ux_cli_6_a_key_anthropic_refuses_is_not_saved`. Test
  `ux_cli_6_running_setup_again_keeps_saved_settings`. It ends with Wenlan
  running: a stopped one is started, and one still running the version from
  before an update is restarted and says so; after `wenlan stop` it stays off
  and `wenlan open` is named. Test
  `ux_cli_6_setup_starts_wenlan_unless_it_was_turned_off`. It works the same
  outside a repository and inside one, where it ties nothing and
  asks for nothing: a project gets its Space at the first save (UX-CLI-5). `--config-only` connects nothing
  and asks nothing. Before the hook question, one line names the hooks that will
  be added, or says their scripts will be updated; `--details` shows the full JSON. The hook question takes Enter, `y` or `yes` as a yes; a closed input is
  a no, and with nobody to ask they are left out and the command that adds them
  is named. The usual setup text uses
  short lines that fit within 80 columns. Test
  `ux_cli_6_setup_hooks_summary_names_only_hooks_actually_added`.
  原文：「裝完的流程，是要那些需要人手動做，哪些是自動設好，要絲滑的體驗 dx ux」（2026-11-17 06:11Z）；「要的，另外想問如果不在 repo 內的情況，不知是否已考慮過」（2026-11-17 06:24Z）。
  Qi-Xuan, 2026-12-29 ("Agree all", on the journey list: "Set up once, never per project").
- **UX-CLI-7** `shipped` In a repository with no Space, the terminal
  asks only when the command cannot do its work without setup:
  `wenlan repo publish` asks a person once "Set it up now?" and, on a yes,
  sets the repository up and goes on. Nothing else mentions setting up, since a
  repository of yours gets its Space by itself (UX-CLI-5). Only when
  `wenlan capture` saves from a repository that does not look like yours does
  one line say that the save went to no Space and that `wenlan init` makes one,
  the first time in that repository and never again. An AI tool or a script is
  never asked and is not shown the line; a command that cannot go on fails and
  names `wenlan init`. `wenlan status` says there is no Space here and that the
  first save makes one.
  Tests `ux_cli_7_status_in_a_repository_with_no_space_names_no_setup`,
  `ux_cli_7_publish_in_a_repository_that_is_not_set_up_names_init_and_changes_nothing` and
  `ux_cli_7_a_command_that_works_without_setup_says_nothing_to_a_script`.
  原文：「怎樣更好的 DX UX」（2026-11-17 05:28Z）；「沒問題，那繼續」（2026-11-17 06:45Z）。
  Qi-Xuan, 2026-12-29 ("Agree all", on the journey list: "Set up once, never per project").
- **UX-CLI-8** `shipped` One `wenlan setup` run brings everything in. Once
  Wenlan answers, setup turns tool sync on, previews the person's AI-tool
  setup, brings it in and syncs once; running setup is the consent, so it asks
  nothing, needs no terminal and works when an AI tool runs it. It ends with
  one line for each tool that got something from another, read from the tools'
  own files before and after: "Codex follows your 2 Claude Code rules and has
  your release-notes skill." When no tool got anything, one line says how many
  rules and skills Wenlan keeps for an AI tool added later. When Wenlan adds its
  own section on looking up earlier facts to the rule files, one line says so,
  since the person's own file gets it too; test
  `ux_cli_8_the_line_wenlan_writes_is_not_one_of_your_rules`. Then how many items
  were left as they are, if any, and `Undo the sharing: wenlan rules restore`,
  which takes back rules and skills and leaves the tools connected. When
  nothing was brought in it says nothing about rules and shows no undo line; `wenlan rules adopt --dry-run` with nothing to adopt shows no plan
  id. The pointer to remembered facts an earlier Wenlan left in a rule file is
  not brought in, so installing again never doubles it; test
  `ux_cli_8_the_pointer_an_earlier_wenlan_left_is_not_brought_in`. No paths or ids. `--format json` carries
  the same counts. The shared rules count once, each tool's own overlay counts
  separately, and an absent rule file is not created for empty content. An
  already-adopted setup is skipped silently. After adoption and sync, setup
  shares what `wenlan rules share` would (commands, subagents, MCP servers and
  rule lines) for a person in a terminal without asking again: the same Undo
  takes it back. Only when the plan holds hooks, which run commands, does it
  show the preview and ask; a no leaves sharing for `wenlan rules share` and
  setup continues. `--details` shows the preview with the numbered rule lines and
  `--keep-rule N[,N]` keeps selected lines in their own tools. Servers with literal keys stay in
  their original tools (UX-SKILL-27), one line each. AI and non-interactive setup never share, including with
  `--yes`; when skills came in, another AI tool is connected and none of them got a skill, one line names `wenlan rules share`. A plan that
  cannot be previewed completely, or that Wenlan refuses to adopt, is left
  alone with one line saying so and setup still succeeds. The switch is a
  `rulesync.on` file in the data root, so the daemon and the CLI agree and a
  service reinstall keeps it; `wenlan rules on` and `wenlan rules off` change
  it from the person's own terminal, `wenlan rules restore` does not, and
  `WENLAN_RULESYNC=1` or `0` overrides it. Outside setup, an AI tool still
  shows the preview and runs `wenlan rules adopt --confirm <plan id>` only
  after a yes.
  原文（2026-11-22）：「第一次用戶體驗就是，只要設置跑一次，就全部都弄好，看到一個同步好的簡短報告。」
  Tests `ux_cli_8_setup_turns_sync_on_adopts_and_reports_the_counts`,
  `ux_cli_8_setup_says_what_each_tool_got_from_the_others`,
  `ux_cli_8_setup_text_wraps_without_splitting_words`,
  `ux_cli_8_setup_share_requires_person_tty_and_successful_adoption`,
  `ux_cli_8_setup_share_previews_numbered_rules_and_uses_one_yes`,
  `ux_cli_8_the_line_wenlan_writes_is_not_one_of_your_rules`,
  `ux_cli_8_setup_shares_without_asking_unless_there_are_hooks`,
  `ux_cli_8_setup_noninteractive_yes_never_requests_share`,
  `ux_cli_8_adoption_does_not_create_an_empty_rule_file_for_an_installed_tool`,
  `ux_cli_8_empty_rule_target_is_journaled_without_creating_a_file_then_delivered_and_restored`,
  `ux_cli_8_empty_rule_target_preserves_a_user_created_file_for_review`,
  `ux_cli_8_whitespace_only_shared_rules_leave_missing_files_absent`,
  `setup_says_nothing_about_undo_or_sharing_when_nothing_changed`,
  `an_empty_adoption_preview_shows_no_plan_id`,
  `setup_report_names_only_tools_that_end_up_managed`,
  `setup_json_carries_the_same_counts`, `second_setup_does_not_adopt_again_or_touch_files`,
  `setup_leaves_a_blocked_plan_alone_and_still_succeeds`,
  `rules_switch_persists_and_environment_overrides_it` and
  `rules_switch_survives_a_service_reinstall`.

- **UX-CLI-9** `shipped` `wenlan open` prints the address and returns. With no
  desktop session to open a browser in (no display and no `BROWSER`; WSL
  counts as having one) it says so in one line and does not wait; otherwise it
  waits up to a minute for the browser to read its launcher file, says so if
  none did, and leaves no folder behind. On Windows, when an AI
  tool runs it, or when Wenlan gives no pass, there is no launcher file: it opens the address directly and does not wait
  (as built, proposed by the agents, not yet confirmed by Qi-Xuan). Tests
  `ux_cli_9_a_headless_linux_session_opens_no_browser` and
  `a_launcher_nobody_reads_is_removed_when_the_wait_ends`.
  原文：UX 稽核 2026-11（journey 1-2 S7）。
- **UX-CLI-10** `shipped` A new user's first rules commands say what happens
  next. `wenlan rules adopt` asks before it writes, even when it only writes
  new tool files; with nothing to bring in it says so and how to save a first
  rule. After bringing tools in, it says to run `wenlan rules share` when
  there are rules or skills to share. `wenlan rules` with no rules from pages
  says the rules in the tools' own files are under `wenlan rules status`.
  Tests `ux_cli_10_adopt_asks_when_it_only_writes_new_tool_files` and
  `ux_cli_10_with_no_space_the_heading_and_the_empty_line_name_no_space`; the share
  hint is checked by the new-user walk.
- **UX-CLI-11** `shipped` The terminal answers rule cards the way the app
  does. `wenlan rules review <id>` takes the start of an ID when no other
  item starts the same way; an ID that matches nothing, or a start more than
  one item shares, says so and names the IDs. The confirm question names the
  file and the tool ("Keep the change in .claude/CLAUDE.md for Claude Code
  only?"). A plan that waits for the person's yes, such as taking out the
  older heading, is answered with just its ID: the person types yes or no in
  their own terminal, never from an AI session or piped input. No turns any
  waiting rule change down, as No on the Rules page does, and Enter leaves it
  waiting. `wenlan rules
  status` lists a tool that gets the rules when it asks as "on request".
  The list (`wenlan rules review` with no id) cuts an item's first line to
  two rows of the terminal and its change to one screen, and names
  `wenlan rules review <id>` to show the item whole. It cuts only for a
  person at their own terminal whose size can be read; an AI session or
  piped output gets the list whole. `wenlan rules review <id>` with no
  answer, run by the person in their own terminal, shows that item whole
  and exits zero (it used to stop with an error that named the answers); an
  item nobody can answer yet still says so. The ID of a rule change that was
  already applied says "Already applied on Dec 27 at 08:00. Nothing is left to
  answer." The JSON list gives each waiting rule change's `diff`, not the
  whole rules before and after it, and `wenlan rules shared propose --format
  json` prints the plan as JSON.
  Tests `ux_cli_11_no_turns_a_waiting_rule_change_down`,
  `ux_cli_11_no_in_the_terminal_sends_the_refusal`,
  `ux_cli_11_review_takes_the_start_of_an_id`,
  `ux_cli_11_the_json_list_shows_what_changes_not_the_whole_rules`,
  `ux_cli_11_an_applied_id_says_it_was_applied`,
  `ux_cli_11_review_confirm_names_the_file_and_the_tool`,
  `ux_cli_11_status_lists_the_tools_that_get_rules_on_request`,
  `heading_card_can_be_kept_from_the_terminal`,
  `ux_cli_11_review_list_uses_two_rows_and_one_screen`,
  `ux_cli_11_review_list_is_cut_only_for_a_person_at_a_sized_terminal`,
  `ux_cli_11_plan_cut_notes_follow_each_change`,
  `ux_cli_11_review_of_an_id_alone_shows_the_item_or_asks`,
  `ux_cli_11_review_of_one_item_is_never_cut`,
  `ux_cli_11_a_short_review_list_is_unchanged`,
  `ux_cli_11_piped_and_ai_review_lists_keep_long_items_whole` and
  `ux_cli_11_one_item_view_is_for_the_persons_own_terminal`.
- **UX-CLI-12** `shipped` A tool connected after setup gets your rules
  without a second step. `wenlan connect <tool>`, when not run from an AI
  session, sends the rules already brought in to that tool in the same step
  and says "Your rules are now in <tool>." When they did not arrive (the
  tool's file is out of date, blocked, over its limit or its folder is
  missing, or the send failed) it says they are not there yet and names
  `wenlan rules status`; a quiet connect, as from setup or init, says that in
  one line on stderr. Only this tool's own state is reported, never another
  tool's. A tool that gets no rule file (Claude Desktop, VS Code) is told
  nothing about rules. From an AI session, or a shell an AI tool opened,
  nothing is sent: the line says that
  if your rules are not in the tool yet, run `wenlan rules sync` from your own
  terminal, and setup run by an AI tool prints it for a tool it newly connects. When nothing has been brought in
  yet, connect keeps its note on how to bring it in.
  原文：真實環境測試 2026-12，維護者同意「a tool connected after setup gets your rules without a second step」（2026-12-09 00:11Z）。
  Tests `ux_cli_12_connect_sends_adopted_rules_in_the_same_step`,
  `ux_cli_12_connect_says_when_the_rules_did_not_arrive`,
  `ux_cli_12_connect_says_when_this_tools_file_is_blocked`,
  `ux_cli_12_connect_reports_only_this_tools_delivery_row`,
  `ux_cli_12_connecting_a_tool_that_gets_no_rule_file_says_nothing_about_rules`,
  `ux_cli_12_quiet_connect_syncs_without_output`,
  `ux_cli_12_quiet_connect_says_one_line_on_stderr_when_the_rules_did_not_arrive`,
  `ux_cli_12_connect_from_an_ai_session_does_not_sync_and_says_who_can`,
  `ux_cli_12_connect_from_an_ai_tools_shell_does_not_sync`,
  `ux_cli_12_ai_run_setup_names_rules_sync_for_a_newly_connected_tool` and
  `ux_cli_12_connect_keeps_the_adopt_note_when_nothing_was_brought_in`.
- **UX-CLI-13** `shipped` `wenlan lint` says in plain words what each check
  that needs a look is about, how many, and what to do next; the check's id
  comes last, for an AI tool or a bug report, and what is fine is only counted.
  A choice still open, such as a model, stands under "Optional", never as something to do.
  Test `the_model_source_checks_render_with_a_plain_sentence_and_no_findings`.
  Test `ux_cli_13_a_finding_says_what_it_looked_at_and_what_to_do`. On a new library it is clean. With no
  pages folder yet and no page in the library, the pages check is complete
  and empty and the command exits zero. A missing pages folder with pages in
  the library, or a pages folder the person chose themselves, still reports
  the check as incomplete. A folder connected since Wenlan started, a file left
  out on purpose and a file waiting for a model are not problems. Neither is a
  page made from a connected file having no page file of its own. Memories that
  only wait for the search model are said to wait, with no repair offered.
  原文：真實環境測試 2026-12（新用戶第一次跑 `wenlan lint`）。
  Tests `ux_cli_13_an_empty_default_pages_report_exits_zero`,
  `files_left_out_or_waiting_for_a_model_are_not_findings`,
  `lint_knows_a_folder_added_since_the_start`,
  `a_page_made_from_a_connected_file_needs_no_page_file`,
  `lint_says_memories_without_a_vector_wait_for_the_search_model`,
  `missing_default_pages_root_is_a_clean_empty_library`,
  `missing_default_pages_root_with_active_pages_stays_incomplete`,
  `missing_default_pages_root_through_symlink_stays_incomplete` and
  `explicit_page_root_clears_default_flag`.
- **UX-CLI-21** `shipped` `wenlan lint`, and lint in any AI tool, ends by
  naming the pages an AI wrote that need a look, by title under their main
  reason in plain words, the most common reason first, using the same check a new page must pass
  (UX-MEM-13), and says how to fix one. It changes no page, leaves out pages
  the person wrote or edited and the rules pages Wenlan keeps itself, tells two pages of one title apart by their Space, and says nothing when every page is fine. It
  does not count as a finding: the exit code stays as it was. `--format json`
  holds the same list as `odd_pages`. What only a
  reader can tell, such as two subjects on one page, is not in this list. The deep lint
  of an AI tool returns its own report without this list (as built, proposed by the agents, not yet confirmed by Qi-Xuan).
  原文："It's a great way to fix the pages (lint) and meta improve the lint process itself from first principles"（2026-12-24 19:02Z）。
- **UX-CLI-14** `planned` `wenlan open` is the one everyday command. It
  starts Wenlan if it is off (with its menu bar icon), then opens the page,
  one line per step: `Starting Wenlan…` only when it had to start it, then
  `Wenlan is running at <address>`, then `Opened it in your browser.` If
  Wenlan cannot start, one line names the next command (`wenlan start`,
  `wenlan doctor`) and nothing opens. `wenlan open --default auto|app|web`
  saves where the menu bar icon opens Wenlan and opens nothing. In
  `wenlan --help`, `open` comes first; `start` and `stop` sit in a lower
  group for servers and login.
  原文：「wenlan open isn't saying opening website or the daemon, daemon come
  first than website」（2026-12-09，經協調者轉述）；選擇卡「Yes: `wenlan open`
  is the one」（2026-12-09 17:57Z）。
- **UX-CLI-15** `planned` The menu bar icon belongs to Wenlan itself. Wenlan's
  background service shows it in a desktop session and removes it when it
  stops; there is no separate icon command. `wenlan start` and `wenlan stop`
  start and stop both and print one line for each. `wenlan start
  --no-menubar` hides the icon until a plain `wenlan start`, and
  `wenlan status` says whether it is on, shown by the app, hidden, off or
  not installed. With the desktop app open there is still one icon. No
  terminal window appears.
  原文：「icon on is a confusing name tbh」「isn't menu bar tied to the
  daemon?」「We should not see the terminal at all」「Why they're not the same
  daemon program, confusing?」（2026-12-09，經協調者轉述）。
- **UX-CLI-16** `planned` An icon that is still coming up is never reported as
  a failure. `wenlan start` waits up to 10 seconds and then says
  `Menu bar icon is starting.` and exits successfully. The background
  service keeps trying to show the icon; Wenlan itself keeps running.
  原文：「the icon could not start: timed out after 5 seconds」誤報（2026-12-09，
  經協調者轉述）。
- **UX-CLI-17** `shipped` `wenlan open --target` takes the same addresses as
  the browser (UX-FIND-8): `page/ID`, `memory/ID`, `skill/NAME`, `rule/KEY`,
  `activity`, `skills`, `review`, `search` and `capture`. A name or key may
  hold spaces and any language; anything it cannot open is refused with the
  list of what it takes. Test
  `ux_cli_17_target_parsing_and_url_fragments`.
  原文：同 UX-FIND-8（2026-12-16）。

- **UX-CLI-18** `shipped` Terminal receipts cover `capture`, `rules add/remove`,
  `pages write/rename/move/restore/delete`, `memories confirm/forget/decide`,
  `skills save/install/import/share/undo-share/remove` and `skills review … accept`.
  Saves of rules, pages, skills and memories use the AI tool's wording
  (UX-CHAT-16, UX-CHAT-22). Open uses the connected web address; for another
  computer it gives a plain address to open on the computer running Wenlan.
  Removed items have no Open line. JSON receipts carry the undo code when available,
  as `undo`, the command to type (test `ux_cli_18_json_receipts_carry_the_undo`).
  Applying a whole reviewed rules plan, team decisions,
  locks and source imports keep their own output; undoing a change is
  UX-CLI-19. Tests
  `ux_cli_18_receipts_have_one_wording` and `ux_cli_18_terminal_receipts_match_the_ai_tool`.
  A page command says what actually changed, including when nothing changed
  or a file could not be updated, and a command that did nothing ends as a
  failure, also with `--quiet` (proposed by the agents, not yet confirmed by
  Qi-Xuan). Tests `unchanged_page_and_folder_moves_and_renames_say_so`,
  `page_writers_do_not_claim_a_write_that_did_not_happen` and
  `unsuccessful_page_delete_and_memory_confirm_fail_even_when_quiet`.
  原文：「Sounds good, let's go build, you as the lead」（2026-12-16，經協調者轉述）。

- **UX-CLI-19** `shipped` A receipt ends with `Undo wenlan undo CODE` when that
  exact change has an undo today: a page an AI tool or the terminal updated, an
  archived page, a forgotten memory, a removed skill, a rule an AI tool
  changed. New items, waiting changes, page text
  the person asked for in their own words (UX-WHO-2), a rename, a page's move to another
  Space (a whole Space's move will have one, UX-SPACE-7), a waiting change the person accepted, and changes without an undo show no such line
  (a link Wenlan updated after a rename is new text, so it has one). `wenlan undo CODE` runs the undo
  the item already had, with its questions and person-only checks, and prints a
  receipt ("page put back"). The code is made from the item and the change;
  nothing new is stored. The code an AI tool's reply gives for a skill it saved is
  the one the list shows. `wenlan undo` alone lists what can still be undone,
  newest first, with its name and how long; `--find TEXT` narrows it. It covers the
  100 pages changed last, forgotten memories, and the rules and skills changes
  `wenlan rules review` lists. A change that was already undone, changed again or
  is not found says so with the next step, and nothing is undone. One with only an
  archive and a put back after it says that. No AI tool (MCP)
  can undo; the person's own press on the card can (UX-CHAT-29). Receipts show a command only when it can reach the local
  daemon from that terminal, so an AI tool connected to another address on this
  computer shows none; remote daemons, team members and waiting items
  have no Undo line. Restoring a forgotten memory or archived page requires the
  person at a terminal, with no AI identity or session and both input and output
  connected to a terminal. Forgotten memories remain findable regardless of the
  general Activity limit, which is between 1 and 1000. For a
  Wenlan on another address of this computer, the printed command is followed by
  that address in words. Tests
  `ux_cli_19_a_page_writes_undo_names_another_address`,
  `ux_cli_19_receipt_shows_undo_only_when_available`,
  `ux_cli_19_only_the_newest_page_change_is_undone`,
  `ux_cli_19_a_rename_a_move_and_an_accepted_change_offer_no_undo`,
  `ux_cli_19_forgotten_memory_is_listed_until_it_is_back`,
  `ux_cli_19_a_skill_save_is_undone_by_the_code_its_reply_gave`,
  `ux_cli_19_codes_are_never_guessed_and_the_list_says_the_next_step`.
  原文：「Sounds good, let's go build, you as the lead」（2026-12-16，經協調者轉述）。
- **UX-CLI-20** `shipped` `wenlan activity` shows in the terminal what the web
  Activity screen holds: Changed, Read, and Reported by a tool, newest first
  in each, and a part with nothing is left out; reads never push a change out. An entry says what happened, the
  item's name in quotes, the tool as the person knows it and the time (a
  request that named no tool, from the bare `wenlan` command, a hook or a
  script alike, reads "a tool with no name" in the terminal and on the web,
  never "the terminal", "API" or "System": the daemon cannot tell them
  apart; an act recorded as the person's own reads "you" in both); a read
  says "read", never "used", and a tool saying a rule changed its approach stands
  only under Reported by a tool. A change also has the receipt's Open line where
  the item has an address, and its Undo line (UX-CLI-19) only on the exact change
  that code undoes; when two changes cannot be told apart, the Undo line stands
  on a line of its own. A page published to a team the person is on stands under
  Changed with who published it and where, and a team whose server can't be
  reached is said; an AI tool is told that these show only in the person's own
  terminal. A change to a rule or skill shows while Wenlan keeps its
  undo, and a longer span says so. The same item read again by the same tool within a minute is
  one line, and nothing is counted. It shows today; `--days N` (1 to 90, today
  included) and `--kind page|rule|skill|memory` change that. A terminal limited
  to one Space (`WENLAN_SPACE`) is refused `activity` and `undo`, which read
  every Space, and every `spaces` command but `list` and `show`, which change
  Spaces; its `curate`, `entities`, `pages lock` and `spaces list` keep to
  that Space. An empty result says
  what would show there and how to look further back; what could not be read, or
  is too much to list, is said, on the web too: its list ends by saying that it
  holds only the newest events. Tests
  `a_terminal_limited_to_one_space_keeps_to_it`,
  `ux_cli_20_today_and_cut_note`,
  `ux_cli_20_sections_are_split_and_newest_first`,
  `ux_cli_20_undo_stands_only_on_the_change_it_undoes`,
  `ux_cli_20_a_doubtful_undo_is_not_put_on_another_tools_change`,
  `ux_cli_20_an_archived_page_has_no_open_line`,
  `ux_cli_20_a_rename_names_no_tool_and_an_accept_is_yours`,
  `ux_cli_20_the_same_read_again_is_one_line`,
  `ux_cli_20_the_list_says_where_it_stops`,
  `ux_cli_20_kind_shows_only_that_kind`,
  `ux_cli_20_a_page_published_to_a_team_is_listed_by_who_published_it`,
  `ux_cli_20_what_a_team_published_is_only_for_the_persons_own_terminal`,
  `ux_cli_20_an_empty_result_says_what_shows_here`.
  原文：「Sounds good, let's go build, you as the lead」（2026-12-16，經協調者轉述）。
  Qi-Xuan, 2026-12-24 ("OK" to "Show changes first in Activity, with what your tools read behind a filter").
- **UX-CLI-22** `shipped` Once a day, when something changed, Wenlan keeps a
  dated backup of the pages, memories, rules, skills and the files added in the app, apart from the library.
  `wenlan backup` lists them; `wenlan backup restore` goes back to the newest or
  to a named one, also when a damaged library keeps Wenlan from starting. Going
  back is the person's own: it says what will happen and asks in their terminal,
  and an AI tool is told the command to pass on. What was there is kept, and the
  receipt names the command that undoes it. The pages, rules and skills of a team
  kept on this computer are in it too. They never go back by themselves, so a page
  taken back since is never shown to teammates again. The receipt says where the older
  copy is, and a page from it is shared again by hand for now. Who is in the team is in
  no backup, nor are the folders of Spaces an older Wenlan hosted for a team, which name
  everyone in them (proposed by the agents, 2027-01-01). A pages folder that overlaps one
  a team shares gets no backup, and Wenlan says why. Saved keys, sign-ins and settings are
  in no backup and stay as they are: rules sync that was turned off stays off,
  and so does a tool that was turned off, or whose notes Wenlan was told not to
  read; memories from those notes that the backup holds come back with it.
  A skill copy gone from a tool since the backup goes back there too.
  Those settings go back only in an undo, or
  when the library that was there can't be read; the receipt says so. A backup that can't be used changes nothing
  and says why, and a restore that stopped part way keeps the library closed
  until the same command finishes it. Seven are kept, plus any that hold more
  than twice as much as the newest, so a library that came back empty never
  pushes out the whole ones. When all rules, all skills or all added files are gone, the
  newest copy that has them stays too. One file deleted among others that stay is kept
  for the seven backups, no longer. `wenlan status` names the last one, and why the last
  try failed when it did. Settings says it too while the last try has failed, with the reason and the day of the
  newest backup, where it shows the library's folder, and says nothing about backups when it worked. A page left open
  follows within a minute. When Wenlan can't be read at that moment, Settings says nothing about backups, because an old failure is not shown as today's. Tests
  `ux_cli_22_a_damaged_library_comes_back_whole_and_the_restore_can_be_undone`,
  `going_back_keeps_which_tools_are_on_and_can_be_undone`,
  `going_back_keeps_what_the_person_stopped_wenlan_from_reading`,
  `ux_cli_22_skills_gone_since_the_backup_go_back_to_the_tools`,
  `team_skills_test_an_installed_skill_gone_since_the_backup_goes_back`,
  `a_restore_that_stopped_part_way_is_finished_by_running_it_again`,
  `a_backup_that_cannot_be_restored_changes_nothing`,
  `a_week_is_kept_and_a_shrunken_library_pushes_nothing_out`,
  `ux_cli_22_a_file_added_in_the_app_comes_back`,
  `ux_cli_22_added_files_are_copied_after_the_database`,
  `the_list_says_what_there_is_and_how_to_go_back`,
  `ux_cli_22_the_backup_holds_the_teams_pages`,
  `cleanup_failure_does_not_note_a_failed_backup`,
  `UX-CLI-22: settings says that the last daily backup failed, and why`,
  `UX-CLI-22: a page left open shows a new failure while offline`,
  `UX-CLI-22: a failed refresh hides an old failure until it can be read again`.
  原文：card "Yes, in this order"（2026-12-24），item 3 "A daily backup you can
  restore: one copy a day, and one step to go back".

## Adding to Wenlan

- **UX-ADD-1** `planned` There is one "Add to Wenlan" in the app; the shortcut,
  the menu bar and Settings all open the same one.
  原文：app 裡只有一個「加進文瀾」，其他地方（快捷鍵、選單列、設定）都打開同一個。
- **UX-ADD-2** `planned` Files, folders, chat exports and links can all be
  dropped in without first asking what kind they are.
  原文：檔案、資料夾、對話匯出、連結拖進去都收，不先問你是哪一類。
- **UX-ADD-3** `shipped` An Obsidian folder that has never used Wenlan works
  when connected, without installing a plugin.
  原文：接上一個沒用過文瀾的 Obsidian 資料夾，不裝外掛就能用。
- **UX-ADD-4** `shipped` An imported chat is kept as the conversation's
  original. Its turns are conversation text, not your memories: they are never
  typed or counted as your fact, preference, identity or decision, never wait
  in review for you to confirm, and are labelled 「對話」 ("Conversation"),
  with nothing to confirm, on memory cards and rows, in a
  memory's details and in a page's sources. Confirming one, or giving it a
  type, is refused with a message saying it is conversation text.
  Turns imported before this rule are flagged the same way, and nothing is
  deleted or rewritten: the flag is the only change, so clearing it puts each
  turn back exactly as it was, and pages and topics that cite them keep their
  sources.
  原文：「都同意，請根據這去解決根本問題」（2026-11-08，回覆信任檢查第 5 條：「對話原文存成「原文」，記憶只放提煉出的結論；現有這 1,047 筆先標出來，不直接刪」）；標籤叫法：「叫对话吧，我还是觉得要留着」（2026-11-08）
- **UX-ADD-5** `planned` The memories an imported chat adds are only the
  conclusions distilled from it, each pointing back to the lines it came from.
  原文：同 UX-ADD-4：「記憶只放提煉出的結論」（2026-11-08）
- **UX-ADD-6** `shipped` Once the first chats of an export are in, the screen
  says how many of them are ("120 of 400"). An import that waits behind
  another one says only that it is importing.
  Proposed by an agent (2026-12-29), not yet settled by the maintainer. Tests
  `bulk_import_flushes_only_at_conversation_boundaries` and
  `UX-ADD-6 says how many chats are in while an import runs`.
- **UX-ADD-7** `shipped` What a person forgot stays forgotten when its file or
  chat comes in again, until they restore it. A folder note that is edited or
  read again keeps its forgotten part out of search and lists, also when that
  part moved or was partly reworded; restoring it brings back the text the note has
  now. New text in the same note comes in as usual. A newer export adds nothing
  to a forgotten chat, and the import's result says how many chats were left
  out and that restoring them and importing again brings them in. A note file
  that is renamed or moved counts as a new note, so its text comes in again.
  Proposed by the agents, not yet confirmed by Qi-Xuan.
- **UX-ADD-8** `shipped` Wenlan says "Synced" or "Imported" only for what came
  in. A source whose folder is missing, can't be read or is Wenlan's own export
  is an error with the reason, in the terminal a failure, in Settings a short
  message, and for one that follows changes a row that says it couldn't be synced, and what Wenlan took from it before stays. An
  import says how many chats came in without all their files. Joining a team says
  how many pages were edited here too, where the team's version was taken and the
  person's is in the page's history or on a page of its own, and how many could not be
  taken yet.
  Proposed by an agent (2027-01-01), not yet settled by the maintainer. Tests
  `UX-ADD-8 a folder that is gone is not shown as synced`,
  `UX-ADD-8 says when a chat came in without all its files`,
  `UX-ADD-8 joining a team says what did not come in` and
  `ux_add_8_joining_a_team_says_what_did_not_come_in`.

## Signing in to sync

- **UX-SIGN-1** `shipped` Signing in is how a person turns on syncing. With
  GitHub they type a short code on GitHub's own page and pick there what Wenlan
  may use. Wenlan says who is signed in, why a code did not work, and when to
  sign in again. It is optional: nothing else waits for it.
  原文：「I'd like to make this as the way to for wenlan sign-in, theres no way it can't be」（2026-12-27 06:04Z）；選擇卡「Yes, plan the build」（2026-12-27 06:38Z，對象：sign-in 草圖）
- **UX-SIGN-2** `shipped` Only the person signs in or out. An AI tool can do
  neither, and is not shown the code. What GitHub gave is kept in a file only
  the person's account can read, and is never shown.
  原文：同 UX-SIGN-1 的選擇卡。
- **UX-SIGN-3** `shipped` A connected notes folder and its private GitHub
  repository stay the same by themselves. Notes and attachments go only to that
  repository, and only while GitHub says it is private. Files whose name starts
  with a dot, such as Obsidian's settings, are not sent by Wenlan. One
  the person saved in Git by hand goes along, since that was their own act
  (as built, proposed by the agents, not yet confirmed by Qi-Xuan).
  原文：選擇卡「Yes, notes folder first」（2026-12-26 19:48Z）
- **UX-SIGN-4** `shipped` When Wenlan cannot sync a folder safely, it changes
  nothing on either side and says why in one line. When many files went at
  once, a yes to deleting them on the other side covers only the number shown.
  原文：同 UX-SIGN-1 的選擇卡。
- **UX-SIGN-5** `shipped` When both sides changed the same note, both versions
  are kept: GitHub's keeps the name, and the other goes beside it with "other
  version" and the date in its name, as its own page. Attachments too. A note
  changed on one side and deleted on the other stays.
  原文：同 UX-SIGN-1 的選擇卡。
- **UX-SIGN-6** `shipped` Connecting, seeing where it stands and stopping all
  work from the terminal: `wenlan github`. Before the first send it says what
  goes where and waits for the person's yes.
  原文：同 UX-SIGN-1 的選擇卡。
- **UX-SIGN-7** `shipped` Settings › Account, the first section, shows the
  library and each linked notes folder that belongs to a GitHub repository as
  one line with one button for what the line waits for; a small Stop may sit
  beside it (as built in #2120, named here 2026-12-31, proposed by the agents,
  not yet confirmed by Qi-Xuan). Connecting shows one step at a time: what is sent
  and where, the short code once, making the repository if there is none,
  picking it on GitHub. A person who must sign in again is asked once, not on
  every line.
  原文：「text heavy and multi lines of isnt the design style I like」（2026-12-27 06:09Z）；選擇卡「Yes, plan the build」（2026-12-27 06:38Z，對象：sign-in 草圖 4）
- **UX-SIGN-8** `shipped` Once signed in, Wenlan shows the person's picture and
  name. Both are taken from GitHub at sign-in only, and kept on this computer.
  When the person has set no name or picture of their own, the name is also the
  one people they share with see, and Settings shows both already filled in.
  原文：「And I don't see like your integration with we sign in. And the avatar stuff.」（2026-12-27 16:30Z）
- **UX-SIGN-9** `shipped` The whole library can live in a private GitHub
  repository of the person's own, `<name>/wenlan` when they pick nothing else,
  and each computer signed in with it has the same pages and memories.
  `wenlan github library` turns it on. Wenlan uses only a private repository
  that is empty or already holds a Wenlan library, never one beside another way
  the library syncs, and never syncs a notes folder with that repository. Edits
  on two computers come together. When an AI tool made one of two edits of the
  same page, the newest one is shown, the other stays in the revision history of
  the computer it was made on, and the page says so there once, with a button
  that opens it against the page as it is now, so that everything only that
  version has is marked. Signing out leaves every page here and on
  GitHub. When the same person signs in again here, the library comes back to
  the same repository by itself, unless they had stopped it, also when GitHub
  cannot be reached just then or Wenlan restarts. While it waits, Settings and
  `wenlan github` say it is tried again, and it can be stopped, which comes
  before picking another repository. While they set up another one, the old one
  stays away until they sign in again, also after Wenlan restarts. After a stop
  no upload starts; one that is already going out finishes. AI tools can see
  where the library is kept and how it stands, in `wenlan github`, and cannot
  change it.
  Tests: `ux_sign_9_the_old_library_stays_away_after_a_restart`,
  `ux_sign_9_a_line_typed_before_an_ai_edit_stays_in_the_history_and_is_told`,
  `ux_sign_9 says once that another of the person's computers won, and opens what was here`.
  原文：「simple one's better」（2026-12-27 06:53Z，對象：儲存庫名字）；選擇卡「In your own Google or GitHub」（2026-12-27 16:56Z）
- **UX-SIGN-10** `planned` The Wenlan account knows how a person signs in, where
  their library is and which computers they use, and never holds a page. On a
  second computer, signing in finds the library waiting, and one button brings
  it there. The person can sign another computer out from any of them, and
  delete the account; pages stay on the computers and in GitHub. When the
  account's service cannot be reached, signing in and syncing work as before.
  Only the person signs a computer in: when the account's sign-in there runs
  out, Settings asks for it once more and syncing goes on meanwhile.
  Built, and off until the service is live.
  原文：「But I do want the Wenlan account. Don't you understand? I mean Wenlan.」（2026-12-27 16:52Z）；選擇卡「In your own Google or GitHub」（2026-12-27 16:56Z）；「And that's use your like your feedback then.」（2026-12-27 17:35Z，對象：帳號草圖 8）
- **UX-SIGN-11** `shipped` The bottom of the sidebar is one row. Signed out it
  says Sign in, with a gear for Settings at its right. Signed in it is the
  person's picture and name, and a click anywhere on it opens Settings, where
  Account comes first and About you right after it (UX-YOU-4). There is no menu: in the desktop app, an app update,
  what your AI can do and About are at the foot of Settings.
  原文：「Can we combine the avatar and the setting? Like,」（2026-12-27 17:31Z）；「And that's use your like your feedback then.」（2026-12-27 17:35Z，對象：帳號草圖 8）
- **UX-SIGN-12** `shipped` The person's rules come along with the library: the
  shared ones, the ones for one tool, the ones read when needed, and what they
  took back. A change on one computer reaches the other's AI tools by itself,
  only where Wenlan writes their rules. When both sides changed, both changes
  stay. When both changed which AI tools a rule is for, what either
  added or took out counts, and a sync never gives it to a tool the person did
  not choose; when no tool is left, each computer keeps its own until the person makes them the same (planned: the newer counts and the other is kept in the archive, also when the words or when it applies differ, UX-ANYWHERE-12). While a text of rules holds what looks like a key or hidden characters,
  that text is not sent or taken, and a computer that suddenly has no rules
  deletes none elsewhere.
  原文：「Yes, but I mean, pages/skills/rules, if they sync the gdrive, how is it different than wenlan's account」（2026-12-27 16:44Z）；「We'll still need to handle the integration of accounts and metadata and logic beyond pages/memories/and all the data」（2026-12-27 16:59Z）
- **UX-SIGN-13** `shipped` The skills the person gives every AI tool come along
  with the library, and so does a change to one. A plain skill goes to the AI
  tools on the other computer by itself, listed with Undo, and one that can run
  something asks there first, the same as when an AI tool saves it
  (UX-SKILL-50). Undo takes back one change. Changes made on
  both computers come together. Where they touch the same lines of a file, the
  newest is used and the library keeps the other text, with the computer it
  came from, until the person says which one stays; the AI tools get only the
  one in use. `planned`: a way to see both texts and say which one stays; until
  it is built the newest stays in use and the other is only kept. A text the person let go does not come back. Two different skills that already had
  the same name both stay until one of them is changed, and a skill taken out on
  one computer stays on the others and comes back only when it changes there. That is taking it from the AI tools of that computer, not deleting it from the library (planned: a delete, UX-ANYWHERE-12).
  原文：「Yes, but I mean, pages/skills/rules, if they sync the gdrive, how is it different than wenlan's account」（2026-12-27 16:44Z）；「We'll still need to handle the integration of accounts and metadata and logic beyond pages/memories/and all the data」（2026-12-27 16:59Z）
- **UX-SIGN-14** `shipped` What does not come along with the library is said once,
  in one line under the library in Settings and in `wenlan github`: which
  picture, rules or skill, and why, such as over 20 MB or may hold a
  key. The same for rules and skills from another computer that could not be
  saved here yet, for a rule that stays in this computer's own version because
  the other computer has another one that can't be joined with it, and for rules that stopped
  syncing because all of them were gone here at once. It asks nothing, and goes
  away when it no longer holds. A skill meant for only some tools, or installed from an author, is not listed.
  Tests: `a_picture_that_does_not_fit_stays_and_nothing_is_written_over` (also a
  synced picture drawn over outside Wenlan),
  `ux_sign_14_a_rule_for_no_ai_tool_in_common_stays_apart_and_is_said`,
  `ux_sign_14_rules_all_gone_at_once_are_not_removed_elsewhere_and_it_is_said`.
  原文：（尚無本人原話；2026-12-28 夜間由協調者提出「Nothing stays behind silently」，待本人看過）
- **UX-SIGN-16** `shipped` The person's own order of the sidebar (UX-FIND-4)
  comes along with the library, once people can sign in (UX-SIGN-17): Spaces,
  folders, what is under More, and the folders inside a folder. The newest move wins, whole, whichever computer
  synced first; the order inside a folder that only one computer arranged
  stays too. Only a move counts: renaming or deleting something on one
  computer never undoes a move made on another. A Space that has not arrived
  yet takes its place when it does.
  原文：「I should be able to drag and move around, right? Like my own order, not just A to Z.」（2026-12-27）；「We'll still need to handle the integration of accounts and metadata and logic beyond pages/memories/and all the data」（2026-12-27 16:59Z）
- **UX-SIGN-15** `shipped` When Wenlan cannot read whether the library syncs, or
  which team this computer is on, Settings says so and keeps trying. It never
  shows that as off or as no team, and offers nothing to start over it.
  原文：（尚無本人原話；2026-12-28 夜間檢查發現，待本人看過）
- **UX-SIGN-18** `planned` The place where a person signs in says what they get from
  it, for themselves and for a team, before it asks how. Proposed by the agents, not
  yet confirmed by Qi-Xuan, the words: for one person "Your pages in every AI app, on
  any computer, even with this one off", shown only once that works (UX-ANYWHERE-6),
  and until then what is there today; for a team "Your team's pages, in your own AI
  apps. Your own pages stay private".
  Test to write: `ux_sign_18_the_sign_in_screen_says_what_signing_in_gives`.
  原文：「We should be clear what the sign-in benefits communication to our users」（2026-12-31 23:35Z）；「Sure, people clear what the sign-in help for both personal and team?」（2026-12-31 23:35Z）
- **UX-SIGN-17** `shipped` Nobody is asked to sign in before Wenlan's account
  service is live. Until then the bottom row is Settings alone, Settings has
  Sync, with the cloud folder, where Account will be, and the terminal and AI
  tools name no way to sign in. Whoever is signed in on a computer already keeps
  their row and their syncing. A library kept in a cloud folder takes along
  what it did before, without rules, skills or the sidebar's order. All of it
  opens with the one update that carries the service's address (as built, proposed by the agents, not yet confirmed by Qi-Xuan).
  原文：「If things like sign in to cross-device, then that's the bigger release. Later. For now, I think if the sign is ready, then we can publish the next big release. If not, we can have some smaller like fixed improvements on features」（2026-12-29 07:24Z）

## History

- **UX-HIST-1** `shipped` One history per page, with three kinds of change in
  one list: what you changed, what the AI changed, and a source it cites that
  changed. Renames, moves and locking are not listed, in the app, the terminal
  or an AI tool. However long the history, an old change stays listed. Tests:
  `ux_hist_1_an_ai_edit_the_changelog_dropped_is_still_listed`,
  `ux_hist_1_a_rename_and_a_move_are_not_listed_for_an_ai_tool`,
  `ux_hist_1_a_stopped_pages_history_leaves_out_a_rename_too`,
  `ux_hist_1_a_member_is_told_a_rename_is_a_rename`. Putting an earlier
  version back is listed as "restored version N", and a change you asked an
  AI tool for shows your words.
  An earlier version comes back with its source links, so its numbers point to
  the sources they had then. A source deleted or forgotten since stays gone,
  and no source the page has now is taken off. However many edits of
  your own a page has, they never push what an AI changed out of the list
  (proposed by the agents, not yet confirmed by Qi-Xuan). Tests:
  `restoring_in_the_app_brings_back_links_and_numbers_point_where_they_did`,
  `restoring_from_an_ai_tool_brings_back_links_but_not_a_forgotten_source`,
  `ux_hist_1_an_ai_edit_stays_listed_among_many_person_edits`.
  原文：一頁一本歷史，三種變動在同一個列表。選擇卡「你改的、AI 改的、来源变了」（2026-10-31 17:34）
- **UX-HIST-2** `shipped` Every entry opens to show what changed.
  原文：每筆都能打開看改了什麼。
- **UX-HIST-3** `shipped` Your saves within one 10-minute stretch are listed
  as one change, because the editor saves at every pause. Every version is
  still kept under its own number; only the list is shorter.
  原文：把短時間內連續的存檔合成一個版本？「都可以」（2026-11-09 20:46）

## Review

- **UX-REVIEW-1** `planned` Review lists only real decisions: two sources
  that disagree, a page to merge, keep or archive, a classification or research
  dispute, and a Source repair a person must finish (the one a repair in
  progress is bound to). Everything else Wenlan finds (fuzzy duplicate entity
  merges, new vocabulary terms, entity and memory-duplicate suggestions,
  cross-space links, other source repair) is not a decision and has no safe Undo
  today, so it is not applied and not asked. Activity lists it as "found, not
  applied", with a filter by kind (Duplicates, New terms, Source repair,
  Related) and a search on what was found, where the person can dismiss each.
  Wenlan applying it itself, with Undo, comes later and needs an Undo that
  works first. One daemon rule decides which is which (`is_review_decision`).
  Maintainer 2026-12-09 18:03Z: "fix the second". Summary (not his words): move
  the housekeeping out of Review into Activity, apply nothing automatically.
- **UX-REVIEW-2** `planned` Every count of what the person has to decide is
  the same number: the Review header "N to decide", the "All" chip, and
  Activity's "ready for review" count (also in Settings and Diagnostics). On the
  Review screen, each chip counts exactly the rows its filter shows, "All" is
  the sum of the chips, and the header is the "All" number. Pages counts the
  page decisions and the notes whose source note or code changed. Pages that are
  only out of date are nobody's decision (UX-HAND-16) and count nowhere: one
  quiet line under the decisions says how many there are, with the true total
  from the daemon ("54 pages may be out of date."), and Show opens the list,
  where a page can still be updated. Nothing else to decide reads as all caught
  up, also when that line is there. That they count nowhere is proposed by the
  agents, shown to Qi-Xuan as a picture on 2027-01-01. Test
  `ux_review_2_pages_only_out_of_date_are_one_line_and_not_counted`. Each section heading counts only its own rows.
  A "+" shows only when a total is genuinely unknown. Known gap, not yet equal
  with Activity: notes whose code changed count in Review only (that
  re-reads the files behind every code basis and depends on the everyday model,
  so Activity cannot count them without doing that work on every refresh). The
  AI-tool listing (`list_refinements`) lists only the proposals waiting for a
  decision; it does not include memory or note revisions, notes with a changed
  source or code, or pages to refresh, and it leaves what Wenlan found out
  unless `action` names it. There is no terminal listing of the queue and no
  sidebar count. The dialog's "3 of N" counts only the items the dialog walks
  (the decisions; opened from the out-of-date list, that list), so it is lower than "All" by the notes with
  a changed source or code, which are decided on the note.
  Summary of the maintainer's 2026-12-09 ask (not his words): the same number
  everywhere on one screen.

## About you

One short page of facts about the person, `USER.md` (Qi-Xuan 2026-12-28: "the md
focuses on AGENT rule, not about the HUMAN themselves"; "Let's go", 08:06Z, on the
sketch /mnt/project-files/about-you/about-you-sketch.png). The rule text was
written by AI.

- **UX-YOU-1** `shipped` Every connected AI tool of the person's gets the page in
  the one read that starts a chat (UX-HAND-14), marked as facts and not as
  instructions, to use only when they help. What the person says in the chat
  comes first, then this page, then a saved memory that says otherwise about
  them (Qi-Xuan 2026-12-28: "user preference/identity as the higher priority"). A
  choice saved for one project still stands. The page is one Markdown file,
  `USER.md`, in Wenlan's folder; an edit made to it in any editor stands. It has
  two sections: who the person is, and what is on right now.
  Claude Code and Codex on the person's own computer also get it with the text
  Wenlan's start hook prints, since on a small task they make no read: what the
  person has not heard yet, then as many facts as fit in 2,000 characters. The
  hook runs again when a chat is resumed, cleared or shortened. Web apps,
  directory connections and teammates have no such text. A chat held to one
  Space gets it too: the page is about the person, not about a Space.
  Tests `ux_you_1_the_start_text_holds_what_fits_and_what_is_untold_first`,
  `plugin/hooks/test-brief-context.sh`, `ux_you_1_facts_are_kept_in_user_md_with_plans_below`,
  `ux_you_1_the_page_comes_before_a_saved_memory`,
  `ux_you_1_the_page_read_alone_says_it_comes_before_a_memory` and
  `ux_you_1_the_start_read_says_who_the_person_is_as_facts`.
- **UX-YOU-2** `shipped` When the person says a lasting fact about themself, the
  AI tool puts it on the page with their words behind it (an app on the web sends
  only the fact, UX-CLOUD-8), and says so in one line. A new fact takes the old one's place, a plan drops off after its last
  day, one already over is refused rather than told as added, and "undo" takes a change back without losing what came after it.
  A plan that undo brings back still has its last day.
  Tests `ux_you_2_a_plan_already_over_is_refused_and_not_told_as_added`,
  `ux_you_2_a_plan_undo_brings_back_still_ends`,
  `ux_you_2_undo_gives_a_plan_the_last_day_it_had_when_it_went`,
  `ux_you_2_a_fact_undo_brings_back_gets_no_last_day`,
  `ux_you_2_a_fact_that_was_a_plan_once_stays`,
  `ux_you_2_a_fact_typed_back_loses_the_last_day_it_had`,
  `ux_you_2_a_new_fact_takes_the_old_ones_place_and_undo_puts_it_back` and
  `ux_you_2_a_fact_said_in_a_chat_is_added_with_the_persons_words`.
- **UX-YOU-3** `shipped` At night Wenlan adds what the person typed about
  themself in chats that did not save it, and starts an empty page from what
  they said before. Only their own typed lines count, never a guess. A line
  taken off does not come back from an old chat, and an older chat does not
  replace a newer line. A fact that a newer one replaced comes back only when
  the person said later that it is true again. Health, money and family stay
  out unless the person asks an AI tool to add them; what the night's answer
  marks private, or does not say the kind of, is dropped. The next AI tool tells the
  person once, with undo, in its first answer, whatever they asked, and says so
  to Wenlan. Until one does, up to three chats are asked to, about
  one change at a time and only its lines that are still on the page; reads
  within ten minutes count as one chat.
  After the third none is asked again: the change stays on the page, where it
  stands under the text with Undo as long as it is the last one (UX-YOU-4).
  Tests `ux_you_3_what_a_night_added_is_told_in_the_first_answer`,
  `ux_you_3_a_tool_that_told_the_person_reports_it`,
  `ux_you_3_a_change_no_chat_passed_on_is_asked_for_in_three_chats`,
  `ux_you_3_a_line_taken_off_before_a_chat_is_not_told`,
  `ux_you_3_a_night_adds_only_what_the_person_typed_themself`,
  `ux_you_3_a_private_or_unlabeled_fact_stays_off_the_page`,
  `ux_you_3_a_line_taken_off_is_shown_as_never_again_and_refused` and
  `ux_you_3_what_was_true_before_can_be_true_again`.
- **UX-YOU-4** `shipped` "About you" is the first row under Pages, and also in
  Settings right under Account, so a click on the person's picture leads to it
  (UX-SIGN-11). Both are the same page. Neither a team's library nor the example
  has it. It looks and
  types like a page and saves as the person types. What an AI tool or Wenlan
  changed last stands under it with Undo. A line an AI tool adds while the
  person types stays; a line both changed reads as the person typed it. What
  could not be saved is kept and tried again, and the page says why. Closing or
  hiding the tab saves the last words at once.
  `wenlan about-you` shows and changes the same page in the terminal.
  Tests `ux_you_4_typing_while_a_tool_writes_loses_nothing` and
  `ux_you_4_about_you_is_in_settings_right_under_account`.
  原文：「I feel like about you page is a bit different? maybe in the avatar one of the places just like how Claude & ChatGPT? still keep the about you page in the left sidebar though」（2026-12-30 19:44Z）
- **UX-YOU-5** `shipped` The page is never shared. A team Space, a shared page, search, export and library sync do not hold it.
  Going to the person's own other computers is decided and not built (UX-ANYWHERE-28), and so is its place in the one
  folder (UX-ANYWHERE-25). Of what is said here, only library sync changes with that.
  A teammate, a teammate's AI tool, a web connection limited to one Space and
  the search-only connection are refused, and a night reading that writes to a
  Space other people see is not shown it.
  Tests `ux_you_5_a_teams_reading_never_sees_the_page` and
  `ux_you_5_nobody_elses_tool_reads_or_changes_the_page`.

## Working in the background

- **UX-QUIET-1** `shipped` Wenlan does its own work only when the computer
  can spare it, so it never makes the computer hot, slow or flat while you
  use it. Heavy work Wenlan starts by itself (linking records to the map,
  growing pages, checking sources) waits until all of these hold, and checks
  them again before every item:
  1. Background AI is on (Automatic).
  2. Nobody has touched the keyboard, mouse or trackpad for 3 minutes
     (BOINC's default, which also holds GPU work while the computer is in
     use; KDE's file indexer uses 1 minute, Windows Task Scheduler about 4).
     A coffee break or a meeting is enough.
  3. The battery is not low: plugged in, or above 20% (resuming at 25%),
     Android's default low-battery level, which its "battery not low" job
     condition uses; Windows Battery Saver also turns on at 20%. BOINC and
     KDE stop on any battery, Folding@home and GNOME's indexer run on it;
     you asked for "run while there is enough charge". A cloud model may
     run on any battery level.
  4. The computer is not warm: macOS reports its thermal state as nominal
     (Apple: "fair" may start reducing work; we stop one step early, our
     choice).
  5. The rest of the system is quiet: CPU under 20% busy on two samples 30
     seconds apart (Windows Task Scheduler's idle test since Windows 8; BOINC
     stops at 25% from other programs), and at least 2 GB or 15% of memory
     free, plus 2 GB more for a model on this
     computer (no published benchmark; the 2 GB is the memory one local
     inference was measured to add on the reference Mac).

  Between two items the processor is read over one second without Wenlan's own
  use (tests `ux_quiet_1_each_item_of_a_lap_rechecks_all_of_them` and
  `ux_quiet_1_own_use_is_measured_over_the_second_between_items`).

  There is no rest between items: while the computer stays free, Wenlan keeps
  going, and it stops as soon as one of these no longer holds. BOINC, KDE's
  indexer and Folding@home work the same way; the earlier "rest four times as
  long as the item ran" was our own guess, not a benchmark.

  Light work runs while you work: reading your AI conversations keeps
  "Working on" current, so it skips 2 and 5's CPU limit, and only stops
  when the computer is warm, short of memory, or low on battery. What you just
  asked for (an import, "steep now", a search, a save from your AI tool) runs
  at once and skips 2, 3 and 5, but still stops when the computer is warm or
  short of memory. `wenlan steep run` checks before each step, and
  between pages while writing or refreshing them; a short list already under
  way (pages fixed for one decision, the review queue, entities, recaps,
  decision logs) finishes first. Then it starts nothing more and says which
  of the two stopped it; heat or memory that cannot be read holds nothing
  back. Keeping your computers the same (the library, shared Spaces)
  is not held back by heat or low memory: it copies changes, makes them
  findable and runs no language model, and such a computer would otherwise fall
  behind for hours without a word. There it goes easy: it takes the library's
  new pages for 10 seconds at a time, so a large first copy arrives in turns,
  Settings says Syncing until all are there, and memories that arrived become
  findable by meaning once the computer has room.
  Where a condition cannot be read (today: 2 and 4 on Windows and Linux, 3 on
  Windows and Linux) the others still apply, and the gap is named, never treated
  as fine.
  原文：「我们当时加是因为了要就是确保说它不是用占用整个电脑的资源，让用户的就是整个电脑很烫，然后导致它的体验很糟」（2026-11-04）；選擇卡「写规格并补上缺口」（2026-11-04 18:02）；「如果它的电够的话，跑本地模型也没有问题啊」「读 AI 对话的那部分工作，你打字它也会跑，这很正常啊」（2026-11-04 19:50）；「能不能一些數字不要自己猜，看別人有沒有實測過的基準」（21:02）「那不能看其他開源項目怎麼決定？」（21:34）；選擇卡「拿掉,跟开源项目一样」（22:15）；「memory 要是太多会抢到其他原本正在做的事情…就会变得很卡」（22:16）；選擇卡「Yes, keep syncing」（2026-12-29 06:56Z，問的是電腦熱或記憶體不足時要不要繼續同步）
- **UX-QUIET-2** `shipped` An item an AI tool is working on is not listed as
  set aside, so nothing is counted twice. The menu bar panel is titled Wenlan,
  so its main button says only "Open".
  Test `an_item_an_ai_tool_holds_is_not_listed_as_set_aside`,
  `UX-QUIET-2 names the main button Open`.
  原文：「Open only, Wenlan's move away in the button」（2026-12-26 06:37Z）；「Part of
  the same fix thread」（06:38Z，回覆 583 queued 那則）.
