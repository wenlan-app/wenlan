# Threat model

**Status: draft, waiting for the maintainer's corrections.** Until he confirms it,
treat it as a description of what the code does today, not as settled policy.

This page says what Wenlan protects, from whom, and what it does not try to stop.
Reviewers and coding agents use it to decide whether a security concern is a
finding:

- It breaks a line under "In scope": a finding. Fix it or hold the PR.
- It is listed under "Out of scope": not a finding. Do not add code for it.
- It is under "Not decided yet", or in no list: ask the maintainer once, then
  add the answer here.

How to report a vulnerability is in `.github/SECURITY.md`. What leaves the machine
and what is kept is in `docs/PRIVACY.md`; this page does not repeat it.

## What Wenlan protects

1. **The library.** Memories, pages, sources and the record of searches stay on
   the person's computer unless they turn on a way to send them.
2. **The person's own yes.** Some actions are the person's alone. An AI tool must
   not be able to take them by only saying it is the person.
3. **Other tools' folders.** Wenlan writes rules, skills and connection settings
   into AI tools' own folders. Those writes stay where they belong and can be undone.
4. **Saved keys.** Model provider keys, team keys, connection tokens, the
   GitHub sign-in and the Wenlan account's session.
5. **Edges between people.** A team member reaches only the Spaces their key
   covers. A web or phone AI app reaches only what the person allowed.
6. **What an AI tool takes as instructions.** Text from outside is data. Only the
   person's own rules are instructions.

## Who is on the other side

| Who | Trusted for | Not trusted for |
|---|---|---|
| The person at this computer (the app, a browser opened with `wenlan open`, a terminal) | Everything | |
| A local AI tool the person connected (MCP or CLI) | Reading and writing the library, proposing changes | The person-only actions below |
| A page from another site, open in the person's browser | Opening Wenlan's own page in a tab, which holds nothing of the person's | Reading from or writing to the daemon |
| Another device on the network | Nothing, on a default install | |
| A web or phone AI app, through Web access | What the person allowed: one Space or the whole library, search only or search and write | Anything beyond that; anything after it is removed |
| Wenlan's web service and its host | Carrying requests. It can read what passes through. It is not designed to keep the library or what passes through; `docs/PRIVACY.md` says that is not a guarantee about its hosts | |
| Wenlan's account service (`relay/src/account/`, not live yet) | How a person signs in, where their library is, which computers they use. It is handed a GitHub token at each sign-in to learn whose it is, and neither keeps nor logs it. That token could open the repositories the person allowed for up to eight hours, so whoever controls the service while someone signs in could use it | A page, a memory or a rule: it is never sent one. It cannot make a computer sync somewhere without that person's yes there |
| A team member | The Spaces their key covers | Other Spaces, other teams |
| Whoever runs a team server | All content on that server | |
| Text from outside: imported files, web pages, a teammate's pages, text an AI tool saved | Being shown and searched | Becoming a rule, a skill or an instruction without the person |
| A program running under the person's own account that sets out to act as them | Out of scope, see below | |

Person-only actions today include: deleting a page or memory permanently, accepting
review cards, installing a skill from outside, turning an AI tool on or off,
stopping or reloading Web access, signing in to GitHub or out, and seeing or
changing the Wenlan account. The daemon tells the person from an AI tool by a key file
made private to the person's account (on Windows it has its folder's access) (`crates/wenlan-core/src/person_key.rs`,
`crates/wenlan-server/src/person_key.rs`); the CLI also needs a real terminal and
no AI session around it.

For the team owner on this computer, `ask_to_change_team` can ask about an
invite, a replacement list of Spaces or a removal. The daemon checks the
same local peer, bind address, caller and browser, proxy and team headers
as the rules answer on both `POST /api/team/ai-tool/question` and
`POST /api/team/ai-tool/answer`. The first keeps the proposed change in
memory. The second takes only a host prompt answer for that caller, id and
version, once. Wenlan checks the team and Spaces again under the write lock.
The MCP server accepts only the person's yes in the host's question box.
Wenlan keeps the key's hash. The daemon sends the link separately to the
local MCP server, which writes it to the clipboard through standard input.
The link never enters the chat, logs, Activity or memory through this flow.
Any program on this computer can read the clipboard. Anyone with the link
can join until the member's key is replaced or the member is removed.
See `crates/wenlan-server/src/team_routes/ai_tool.rs`,
`crates/wenlan-core/src/team/change.rs` and `crates/wenlan-mcp/src/team_change_tool.rs`.

## In scope: a gap here is a finding

- **A web page reaches the daemon.** Cross-site reads and writes, and a site that
  pretends to be a local address, are refused (`crates/wenlan-server/src/security.rs`).
  From a browser, only Wenlan's own page and the desktop app are let in.
- **Another device reaches a default install.** The daemon listens on this
  computer only (`127.0.0.1:7878`).
- **A caller that only claims to be the person gets a person-only action.** The
  claim counts only with the key.
- **An AI tool that is turned off still reads or writes under its name.**
- **Text from outside becomes a rule or a skill, or comes back to an AI tool
  framed as instructions, without the person.** `docs/ux/spec.md` ("A rule comes
  only from the person's own words") is the rule.
- **Someone who can write to the library's private repository or folder changes
  the rules on the person's computers.** Rules come along with the library, so
  its place must be the person's alone: Wenlan checks that a GitHub repository is
  private, not whom the person let in, nor who can open a cloud folder.
  Hidden characters and saved keys are refused
  (`crates/wenlan-core/src/shared_space/rules.rs`). A skill that can run
  something waits for the person on each computer; a plain one does not.
- **A Web access app goes past what was allowed**: another Space, writing with a
  search-only grant, or working after it was removed or the key was renewed.
- **A team member or outsider reaches a Space their key does not cover**, or
  one Space's content shows up in a call limited to another Space.
- **A key or token shows up where it should not**: a log, a page, a rule or
  skill leaving a tool, usage statistics, an error message; or a saved key is
  sent to a different address than the one it was saved for.
- **A connected notes folder or the library reaches the wrong place**: another repository or
  address than the one the person connected, or one that is not private when
  Wenlan sends (`crates/wenlan-core/src/github_folder.rs`).
- **A write into another tool's folder goes wrong**: it follows a link out of
  the folder, overwrites the person's hand edit, or leaves no way to undo.
- **Public web fetch reaches a private or local address**, follows a redirect to
  one, or sends credentials (`crates/wenlan-server/src/web_fetch.rs`).
- **Captured content leaves the computer with nothing turned on.** The one known
  exception is remote images in a page (`docs/PRIVACY.md`).
- **Permanent delete leaves text where `docs/PRIVACY.md` says it is removed.**
- **A desktop app update installs without a valid signature.**

## Out of scope: not a finding, do not add code

- **A program already running under the person's account that goes after
  Wenlan on purpose.** It can read the key file, or write the AI-tool marker
  itself, and then act as the person. The code says so plainly
  (`crates/wenlan-server/src/person_key.rs`,
  `crates/wenlan-server/src/rulesync_routes/personal_rules/ai_tool.rs`,
  `crates/wenlan-core/src/presence.rs`). The key stops callers that only *claim*
  to be the person; it is not a wall against malware. Decided by the
  maintainer on 2026-12-24: Wenlan adds no further locks against such a program (confirm
  codes, extra secrets, process checks).
- **A computer the person removed from their account that never comes online
  with Wenlan again.** Removing asks that computer to stop, and it does at its
  next look. Its GitHub sign-in stays good until then. For a lost computer the
  person removes Wenlan on GitHub, which ends it everywhere.
- **Someone who has the computer itself**: administrator access, another
  person at the unlocked computer, or a stolen disk. Wenlan does not encrypt
  the library itself; that protection is left to the operating system's login
  and disk encryption, where the person has them on. Decided by the maintainer on 2026-12-24: accepted, and no
  library encryption is planned.
- **A local program slowing Wenlan down or stopping it.** A program on the
  person's computer can use up the machine or stop other programs; Wenlan does
  not try to prevent that. Decided by the maintainer on 2026-12-24.
- **A daemon someone chose to open to the network** (`WENLAN_BIND_ADDR`, the
  Docker image). Whoever did that owns the access control; the Docker file warns
  about it.
- **What an AI tool's provider, or a cloud model provider, does with text it
  was sent.** Their terms decide (`docs/PRIVACY.md`).
- **The web service and its host reading what passes through** while Web access
  is on. It is stated to the person; it is not end-to-end encrypted.
- **A team member reading what their key covers, a program that holds a
  member's key acting as that member, and whoever runs the team server reading
  its content** (`docs/team-server.md`).
- **A team server reached over plain HTTP outside a private network.** The
  client refuses it; setting up HTTPS or Tailscale is the operator's job.

## Not decided yet: ask the maintainer

The code and docs do not settle these. Until the maintainer answers, treat a
concern here as a question for him, not as a finding and not as accepted.

- **May the planned online service hold lasting access to a person's library**, read
  the pages that pass through it, and write there (GitHub gives write access to a
  whole repository, not one folder), so web AI tools work while the computer
  is asleep? Not built; [UX-ANYWHERE](ux/spec.md#your-library-from-anywhere) and
  the [decision of 2026-12-29](decisions.md) wait for this answer.

A concern that is in no list on this page
still goes to the maintainer once, and its answer is added to the page.

## Limits the project already states

These are known and written down where they live. Raising them again is not a
finding; changing them is a product decision for the maintainer.

- The local API has no sign-in; being on this computer is the access
  (`crates/wenlan-server/src/security.rs`).
  A local program can impersonate the MCP server and relay a made-up yes.
  The caller marker tells Wenlan which path to use. It cannot prove a person
  answered the host's question.
- An AI tool's name is whatever it says it is; turning a tool off stops a
  well-behaved tool, not one that lies about its name or leaves its name out.
- Model provider keys are kept in a settings file, not in the system keychain.
  On macOS and Linux the file is saved with owner-only permissions; on Windows
  it has its folder's access (`crates/wenlan-core/src/config.rs`).
- On Windows, the key file's protection is its folder's
  (`crates/wenlan-core/src/person_key.rs`). The GitHub sign-in and
  the account's session are protected the same way, and signing in is refused
  when the data folder is outside the person's profile
  (`crates/wenlan-core/src/github_sign_in.rs`).
- Signing out of GitHub deletes the sign-in here but cannot end it at GitHub,
  which takes that only from an app with a secret. The person ends it at once by
  removing Wenlan on GitHub. Otherwise the access ends within eight hours; a copy
  of the file made before signing out could be renewed for up to half a year.
- Skills a teammate shares are placed for AI tools without a review step, after
  checks that refuse scripts, hidden characters and keys (`docs/team-server.md`).
- The install script checks the download against a checksum from the same
  release. The macOS app is signed and notarized; Windows and command-line
  downloads are not signed (`docs/code-signing.md`).
- Pasting a copied image can make the desktop app download it from the web
  address the clipboard names. Wenlan does not check where that address points;
  it keeps the reply only if it is an image
  (`app/src/page_attachments.rs`). Accepted by the maintainer on 2026-12-25.
- Opening or reading a page makes the daemon look at the files it names by full
  path: anything on a material card, pictures, videos and sounds anywhere in the
  text. It keeps a file's size, date and fingerprint, and the names and sizes of
  what is in a folder. It never sends a file's content to an AI tool, only its
  state and the names that changed. A path that itself starts at a server
  (`\\server`, `//server`) is refused; a share that is already mounted is not
  (`crates/wenlan-core/src/page_files.rs`).
- A page design an AI tool drew can show the pictures the page names, so code the
  tool wrote gets their content. It runs in a frame with no network. A design that
  names sites gets no files, and while one shows such a picture its error text is
  not passed on and it cannot tick checklist items
  (`app/ui/components/memory/page/look/LookView.tsx`).

## Which changes wait for the maintainer

`.github/maintainer-gate.txt` lists the files and removed checks that make a PR
wait for his yes. This page is not in that file, so the check does not hold a
PR that moves a line here; the reviewer does, by asking the maintainer.
