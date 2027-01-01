# Decisions

The big choices behind Wenlan: what was chosen, why, and what was turned down.
Read it before reopening one. Newest first.

**Add an entry** when a choice is hard to undo, or when someone will reasonably
ask "why not the other way?". Keep it to a few lines and link its source. If the
reason was never written down, say so instead of guessing. When a choice is
reversed, add a new entry and mark the old one "Replaced by"; do not delete it.
Leave out private notes, names of people outside the project and anything not
already public.

## 2027-01-01: One visible folder holds the library, one folder per Space

Planned. Nothing has moved yet: today pages, About you, saved skills and some of the rules
are in the hidden `~/.wenlan`, beside the program, and the other rules in the data folder.

- **Chosen:** `~/Wenlan/` with `spaces/<Space>/` holding that Space's `pages`, `memories`,
  `rules` and `skills`, the same four folders at the top for what is in no Space or counts
  everywhere, `BRIEF.md` and `handoffs/` in each Space's folder to read where its jobs stand (「Yes!」, 2027-01-01 18:44Z), `agents` and `connectors` (never a key in them) once there are any, `USER.md` for About you, and a hidden `.wenlan/` inside it for Wenlan's own
  files. A new shared copy in GitHub or Drive gets the same folders, without what stays on one
  computer. When one that exists gets the new names is open. The program moves to `~/.local/bin` on Mac and Linux. A new install never gets the old `~/.wenlan`, one that is there stays while
  older tools look in it (「Sounds good」, 2027-01-01 08:20Z). One person has one library with Spaces.
- **How:** first a version that understands both layouts and moves nothing, then one
  question and one move of everything.
- **Why:** a person can find and open what is theirs, and a Space is one folder that can be
  looked at, copied or given to a team as a whole, without its Brief and handoffs, which a team Space does not get.
- **Turned down**, by the maintainer the second and the last, by the agents the others:
  - A folder per kind with the Spaces under each, the layout of today's `pages/`. One Space would be
    spread over four places.
  - `.wenlan` beside `Wenlan` in the home folder for good. It is less work, but leaves two places to
    understand.
  - Several libraries or vaults for one person, as in Obsidian. Spaces already keep things apart,
    and an AI tool can look across them.
  - `Documents/Wenlan`. Many people let iCloud or OneDrive sync that folder, and two programs would
    then sync the same files.
  - Memories as files that take edits. What a restore depends on would be where anyone can
    change it, so they are there to read.
  - Folders for hooks, plugins, `DESIGN.md` and `AGENTS.md`. The maintainer agreed to the reasons, which are in
    UX-ANYWHERE-24 with what still has no place.
  - For the folder of saved versions: `Sync data`, `System (do not edit)` and `versions`.
- **The cost:** one level more to open, and everything that reads pages has to learn to leave
  the other folders alone.
- **Later, a direction and not a plan yet:** a team gets a place of its own with the same shape,
  and no folder per member. Whether a team Space that only some may see gets its own repository is open.
- **Source:** the maintainer, 2027-01-01; [UX spec](ux/spec.md#your-library-from-anywhere),
  UX-ANYWHERE-25 to 30.
- **Checked by a second reader, 2027-01-01:** the whole design was read against the code before building. The
  choices above stayed. What changed is the order: the guards come before the writers, a Space gets an id
  before its folders, and the names in an existing shared copy stay as they are for now.

## 2026-12-31: Five rules of simple design, and a check before a rule

- **Chosen:** five rules for every change, in `AGENTS.md` under "Writing changes":
  build only what is needed today; pick the simplest thing that works; do not
  generalize before the third case; use something proven before writing our own,
  and prefer deleting to adding; one home for every fact or rule. And for instructions to agents: a machine for
  what must never go wrong, a short rule with its reason for what needs judgment
  ([how we check](how-we-check.md#a-check-or-a-rule)).
- **Why:** the maintainer wants "only the sufficiently and necessary custom code"
  on our side, so the project stays safe and easy to maintain.
- **Sources:** "You aren't gonna need it" is from Extreme Programming, and it
  "does not apply to effort to make the software easier to modify"
  ([Fowler, Yagni](https://www.martinfowler.com/bliki/Yagni.html)). The order of
  the second rule is Kent Beck's rules of simple design
  ([Fowler, Beck Design Rules](https://www.martinfowler.com/bliki/BeckDesignRules.html)).
  The third is the
  [rule of three](https://en.wikipedia.org/wiki/Rule_of_three_(computer_programming)),
  which Fowler's *Refactoring* (1999) credits to Don Roberts; it speaks of repeated code. The fourth follows Dan McKinley's
  [Choose Boring Technology](https://mcfunley.com/choose-boring-technology) (2015)
  for "proven"; "prefer deleting to adding" is the maintainer's own.
  The fifth is "Don't repeat yourself" from Hunt and Thomas, *The Pragmatic
  Programmer* (1999): "Every piece of knowledge must have a single, unambiguous,
  authoritative representation within a system"
  ([summary](https://en.wikipedia.org/wiki/Don%27t_repeat_yourself)). It is about
  knowledge, so it does not ask for joining two pieces of code that only look
  alike; the third rule covers those.
- **Turned down:** a longer list. A dependency is also a cost, so "proven" does
  not mean "always add a library".

## 2026-12-31: Proven parts carry sync, our own code only says what a page version is

Planned, not built. Today Git carries a library to GitHub, Google's and Apple's own apps
carry a synced folder, and the line merge is our own.

- **Chosen:** Git keeps carrying a library to GitHub. Every other storage place (Google
  Drive first, then OneDrive and Dropbox) and the online service reach storage through
  [Apache OpenDAL](https://github.com/apache/opendal), built into Wenlan. One file per
  page version stays the one format in every place. Our own line merge is replaced by a
  proven merge library, and a true clash still keeps both pages. One test plays random
  edits, deletes, power cuts and restarts between three copies for pages, memories,
  rules, skills, pictures and order.
- **The standard a storage library is picked by:** pages stay plain Markdown in the
  person's own storage. It runs inside Wenlan on Mac, Windows, Linux and the web version
  with no second program. It is proven and maintained, and its license can ship in an
  open-source app. It covers the places people use. Running on Cloudflare is wanted,
  not required.
- **Why:** less of sync should be code only we keep alive.
- **Turned down:** rclone (a second program to ship, sign and update), Syncthing
  (computer to computer, nothing in the person's GitHub or Drive), a CRDT library (the
  stored file would be its format, not readable Markdown), one adapter of our own per
  place.
- **Agreed 2027-01-01** (「Sounds good」): Git for GitHub, OpenDAL for Google Drive and
  later places, one shared way of working above them. Why not OpenDAL for GitHub: it
  saves one file per request there, and a save of many pages is one step with Git.
- **Proposed 2027-01-01, not yet confirmed:** the merge library is Git's own, through
  [libgit2](https://github.com/libgit2/libgit2). On 3,000 random pairs of edits it gave
  the same answer as the git program each time and lost no changed line. Not tried: our
  sync tests, and fetching and sending through it so that nobody installs Git. Turned
  down by the maintainer: diffy, too few people use it.
- **Proposed 2027-01-01, not yet confirmed:** two versions of a page may lie side by side
  in the storage, and any computer that sees them joins them by the same rules. Turned
  down: letting a computer send only on top of the newest version, because it writes its
  version before it sends. The online service, which never joins, does work that way: it
  saves on top of the newest or the AI tool reads again. No computer is special. Three
  separate reviews read this (Fable, Astra and Muse) before anything was built.
- **Asked for 2027-01-01** (03:27Z): nobody should need Google's Drive app, and one clean
  layer for every place. OpenDAL gives the first: it was run without the app against
  Google's own address (which refused the made-up sign-in) and against a stand-in for
  Drive, not yet with a real account.
- **Proposed 2027-01-01, not yet confirmed:** one part per place, the same on a computer
  and in the online service: OpenDAL for Google Drive, GitHub's own web interface for
  GitHub. This would replace "Git for GitHub", agreed the same day, and for GitHub also
  the service's way through OpenDAL above, so that Git only joins texts. Why: GitHub's web interface takes many files in one save, refuses a
  save that is not on top of the newest, and needs no Git program or Git folder.
  Reading through it was tried, saving was not. It is an experiment: Git stays the way until the other is tested
  against it and the maintainer chooses. Turned down for the online service: libgit2
  (not shown to run on Cloudflare, which keeps no lasting disk, and not needed, since the
  service only reads and adds).
- **Later:** session handoffs and the Brief also sync (the maintainer, 2027-01-01).
- **Not yet shown:** OpenDAL's Google Drive on all three systems and in the web version.
  A try comes before anything is built on it.
- **Source:** the maintainer, 2026-12-31.

## 2026-12-29: A small online service, not Wenlan in the cloud

Planned, not built. For reading it ends "the computer must be online" in "Web access goes
through our own relay" (2026-09-23).

- **Chosen:** one small online service handles sign-in, the account and its devices,
  syncing, and reading and saving for AI tools on the web. The library stays in the
  person's own GitHub or Google Drive, and the app and the web version run on their
  computer. The host, the storage and the other parts can each be swapped. It
  should start on Cloudflare's free version.
- **Why:** people should reach their library from any device and tool while one of
  their computers is asleep, and a service this size does not need the full app.
- **Turned down:** running the full app in the cloud to do this. Left for later: a
  web version in the cloud, with storage Wenlan provides.
- **Decided 2026-12-31:** the service may read the library of a person who switches
  this on, and never change it. Turned down: letting each AI tool read the
  repository with its own GitHub connection. It would have to be added to every chat
  in Claude, and rules and limits per Space would not come along.
- **Decided 2026-12-31:** saving while the computer is off is planned with reading. The
  service still never changes the library itself. Settled the same day: such a save
  can be read by the person's AI tools at once, and end-to-end encryption is a setting
  for people who want it, with its limit said. The open points are in the spec.
- **Decided 2026-12-31, later the same day:** for people who connect a web AI
  tools, the service reads and saves while the computer is off. This replaces "never
  change it" above for those people. The person picks between that and end-to-end
  encryption, under which web AI tools cannot read. For now the service works in
  the person's own GitHub or Google Drive and Wenlan keeps no copy. An encrypted copy
  kept by Wenlan may come later. Upkeep is done by the person's own AI, in chats or on
  a schedule. Not built.
- **Source:** [UX spec](ux/spec.md#your-library-from-anywhere), UX-ANYWHERE-1 to 21.

## 2026-12-28: About you is one file, not a page of the library

- **Chosen:** facts about the person live in `USER.md`, a file of their own beside
  the library, and reach their AI tools through the read that starts a chat.
- **Why:** everything that shares, searches, exports or tidies pages works on the page
  database. A page that is not in it cannot leak through any of them, now or later.
  Rules stay apart because AI tools obey rules, and a fact is not an order.
- **Turned down:** an ordinary page in no Space, with a check in every place that
  shares pages. One forgotten check would give a team someone's private facts. The cost
  is that the page does not follow library sync to the person's other computers yet.
- **Decided 2027-01-01** (「Yes」, 08:04Z), not built: it goes to the person's own other computers
  too, as a file of its own kind in their private shared copy, so it still is no page (UX-ANYWHERE-28).
- **Source:** [UX-YOU-1 to UX-YOU-5](ux/spec.md#about-you).

## 2026-12-26: Mac tests run once a night

- **Chosen:** no Mac test runs before or after a merge. All of them run once a night
  on main, and a release needs a night of the last 48 hours where they all passed.
  The release itself still builds the Mac download and checks that it starts.
- **Why:** in three weeks of December the Mac tests found no confirmed Mac-only fault,
  one in four got no machine, and they were the longest wait of a release.
- **Turned down:** requiring them on the exact commit that is released. The cost is
  that a Mac-only fault in shared code, merged after that night, can ship; code
  written for the Mac still needs a new run.
- **Source:** [the macOS tests](RELEASING.md#the-macos-tests).

## 2026-12-11: Rules come only from the person's own words

- **Chosen:** a rule is a line the person typed, told an AI tool, wrote or accepted
  on a page, or accepted from their team. Sentences an AI wrote never become rules.
- **Why:** AI tools obey rules, so text nobody chose must not turn into one.
- **Turned down:** making rules from sentences an AI wrote on a page.
- **Source:** [UX spec](ux/spec.md), "Product goal" and UX-SKILL-51; [threat model](threat-model.md).

## 2026-12-10: Shared keys are never copied

- **Chosen:** a tool connection with a key pasted in stays in its own tool. One that
  names its key by environment variable is shared.
- **Why:** the reason was not recorded with the rule. The effect is that a key
  stays in one place.
- **Turned down:** copying the key into each tool's settings.
- **Source:** [UX spec](ux/spec.md), "Product goal" and UX-SKILL-27.

## 2026-11-05: Mac checks do not run on every pull request

Replaced by "Mac tests run once a night" (2026-12-26) for what runs after a merge.

- **Chosen:** Mac checks run after merge and on the release. Windows checks also run
  before merge when native code changes. This came in steps: Mac checks left pull
  requests on 2026-11-05 and the merge queue on 2026-11-19, Windows was limited on
  2026-12-02, and a Linux compile check for the app was added on 2026-12-11.
- **Why:** only five Mac machines run at once, and the usual wait for one had
  reached 26 minutes.
- **Turned down:** running every check on every push. The cost is that a Mac-only
  break can show up after merge.
- **Source:** [#1173](https://github.com/wenlan-app/wenlan/pull/1173),
  [#1329](https://github.com/wenlan-app/wenlan/pull/1329),
  [#1465](https://github.com/wenlan-app/wenlan/pull/1465),
  [#1598](https://github.com/wenlan-app/wenlan/pull/1598), [AGENTS.md](../AGENTS.md).

## 2026-11-04: Files are the source of truth, the database is an index

- **Chosen:** every change to lasting data is written to a log file before the
  database accepts it, and a readable file copy follows.
- **Why:** a lost database can be rebuilt with nothing missing, the last write
  included.
- **Turned down:** the database as the only copy. `WENLAN_FILES_MIRROR=0` still
  allows it.
- **Source:** [#1146](https://github.com/wenlan-app/wenlan/pull/1146),
  [ARCHITECTURE.md](../ARCHITECTURE.md).

## 2026-10-31: An AI does not rewrite a person's sentences

- **Chosen:** AI tools update the sentences they wrote. For a sentence the person
  wrote, edited or accepted, they propose, unless the person asked for the change.
- **Why:** only a sentence that is yours counts as decided.
- **Turned down:** a mode that lets an AI edit everything directly.
- **Source:** [UX spec](ux/spec.md), UX-WHO-2 and "Words".

## 2026-09-23: Web access goes through our own relay

Still how it works. "A small online service, not Wenlan in the cloud" (2026-12-29) is
planned to end the need for the computer to be online, for reading.

- **Chosen:** the computer opens a connection out to `relay.wenlan.app`, with
  consent for each app. The library stays on the computer, which must be online.
- **Why:** the reason for the switch was not recorded in the pull request.
- **Turned down:** the earlier `cloudflared` tunnel shipped with the app.
- **Source:** [#777](https://github.com/wenlan-app/wenlan/pull/777).

## 2026-07-20: The desktop app lives in this repository

- **Chosen:** the app was folded back in after about ten weeks on its own.
- **Why:** the reason was not recorded.
- **Turned down:** a separate app repository, tried from 2026-05-07.
- **Source:** [history](history.md).

## 2026-06-22: Search re-ranking uses a fixed number of candidates

- **Chosen:** when re-ranking is on, it looks at a fixed pool of candidates.
- **Why:** a pool that grows when scores are close did no better in our tests and
  took longer.
- **Turned down:** the adaptive pool, removed before it shipped.
- **Source:** [#280](https://github.com/wenlan-app/wenlan/pull/280),
  which has the larger test, and the earlier [sweep results](eval-sweep-results.md).
