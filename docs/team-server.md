# Team server

A team server is one Wenlan that stays on (a small Linux box, a Mac mini, a
Docker container) and hosts some of its Spaces for a team. Everyone connects
to it with their own key:

```text
Amy's Wenlan app ──┐                   ┌── Wenlan on the server
Bo's Wenlan app  ──┼── team listener ──┤   (its own routes stay on the server)
Cy's AI tool     ──┘   /team/v1, /mcp  └── team-spaces/<Space>/
```

- **Legacy shared-Space members** keep a local copy. Every ~30 seconds their
  Wenlan exchanges page versions with the server; it works offline and catches
  up later. This is the old writable-copy workflow.
- **Team-library members** read published pages live from the team server. They
  see those pages in their app right after joining; they do not wait for a sync
  loop or keep a writable copy locally. The library is read-only for pages.
  A member who may read a team Rules page can offer a change to it; the owner
  accepts it or says not now (see *Team rules*, below). A member offers from
  their terminal (`wenlan team rules offer`) or their AI tool
  (`offer_team_rule_change`); offering from the app comes in a later step.
  A change to a skill the team shares is offered the same way
  (`wenlan team skills offer`, `offer_team_skill_change`).
- **AI-tool-only members** (no Wenlan installed) open their invite link in a
  browser. It shows the server address and setup for Claude Code, Codex and
  Cursor. What their AI tool changes is recorded as theirs ("Cy's AI tool").
- **One person, many computers**: every computer and AI tool of one person
  uses the same key and is the same member, so their sentences stay theirs
  on every computer.

For two people, or one person's own computers, a shared folder in Google
Drive or iCloud is enough (Space menu, *Share with people…*). A server adds
real per-person keys, removal and read-only members.

## What is and is not reachable

The team listener is a second listener, separate from the daemon's own port.
It serves only:

| Path | What |
|---|---|
| `GET /health` | `{"status":"ok"}`, no key needed |
| `GET /join` | where an invite link opens in a browser: the team's name and what to do with the link, no key needed |
| `GET /team/v1/me` | who the key belongs to and their Spaces |
| `/team/v1/admin…` | the owner only (403 for anyone else): the team's people, name, invites and new Spaces, for an owner who manages a server nobody sits at from their own computer |
| `GET /team/v1/spaces/{space}/files`, `…/file?path=` | the Space's page versions |
| `GET /team/v1/library/rules` | the team's approved Rules pages the member can read, and where each of their own offers stands |
| `POST /team/v1/library/rules/offers` | a member offers new text for one of those Rules pages; it waits for the owner or an admin |
| `POST /team/v1/library/rules/offers/{id}/withdraw` | a member takes back their own offer still waiting |
| `POST /team/v1/library/skills/offers` | a member offers a new copy of a skill the team shares with them; it waits for the owner |
| `POST /team/v1/library/skills/offers/{id}/withdraw` | a member takes back their own skill offer still waiting |
| `GET /team/v1/library/rules/review` | the owner or an admin only (403 for anyone else): the changes waiting on the Rules pages they can read |
| `POST /team/v1/library/rules/review/{id}/decision` | the owner or an admin accepts a waiting change, or sets it aside (`{"accept": true}`), recorded as theirs |
| `POST /team/v1/library/rules/locks` | the owner or an admin locks one `##` rule group on a Rules page they can read, for `safety` or `permissions`, recorded as theirs |
| `POST /team/v1/library/rules/unlock` | the owner or an admin who can read the page takes a lock off, whoever set it |
| `PUT /team/v1/spaces/{space}/versions/{page}/{sha}.wlv` | refused for members once the team library is on; Rules proposals for a hosted Space still go through (the older way; team-library members offer changes with the route above) |
| `/mcp`, `/mcp/{space}` | MCP for AI tools, pinned to that Space |
| `/app`, `/auth/…`, `/team/v1/account/…` | with sign-in on (see *Sign in with Google or GitHub*): the team's pages in a browser, signing in, a member's own AI tools |

Every request except `/health`, `/join` and signing in needs a member key
(`Authorization: Bearer <key>`) or, in a browser, a signed-in session.
A member can only see the Spaces given to them and can read the published pages
the team library opens to them. Page uploads through the legacy versions route
are refused once the team library is on; Rules proposals for a hosted Space
still go through. Team-library members offer Rules changes through
`/team/v1/library/rules/offers` instead, and skill changes through
`/team/v1/library/skills/offers`. A member key may change nothing in
the team library except sending those offers and taking one back, and, for
the owner or an admin, deciding a rule offer and locking or unlocking a rule;
every other team-library change needs a person's signed-in browser session, and
an AI tool's own key reaches no
team-library route.
The daemon's own routes (settings, other Spaces, memories, shutdown) are never
served on the team listener.

**Removing a member** stops their key at once. Copies of pages already on
their computer stay there; no sync system can take those back.

## Encryption

Members who join with only an invite link can read but not write. To write,
they add Google or GitHub sign-in on the team's web page, and sign-in needs
an `https://` address (a Tailscale `http://` address is not enough). So with
Tailscale alone, everyone but the owner reads only. For a team where members
write, use HTTPS from the start: the Docker setup's `https` profile (see
*More options* below), then *Sign in with Google or GitHub*.

The team listener speaks plain HTTP. Do one of these:

- **Tailscale (simplest, members read only)**: put the server and every
  member on the same tailnet and use `http://<server>.<tailnet>.ts.net:7879`
  or its `100.x` address. Traffic is encrypted by Tailscale.
- **HTTPS**: put a reverse proxy (Caddy, nginx, Cloudflare Tunnel) in front
  and use `https://wenlan.example.com`. The Docker setup below has one built
  in (see *More options* below): Caddy gets the certificate and renews it,
  and invite links use `https://wenlan.example.com`.

A member's Wenlan refuses a plain `http://` address unless it is inside a
private network (this computer, a LAN address, `.local`, Tailscale). Put
the team listener on the open internet only behind one of these: on its
own it does not time out slow or idle connections.

## Set up the server

There are two ways. Both end the same way: people open an invite link.

### A computer that stays on, with the Wenlan app (Mac mini, office PC)

In Settings › Team, choose **Start a team on this computer…**, then type the
team's name, your own name (everyone sees it beside what you write) and the
address others reach this computer at. Wenlan suggests one: the computer's
Tailscale address first, else its address on the local network. Choose
**Start**.

The team listener is on from then on, after restarts too, on port 7879. Turn
it off (and on again) in the same place; the team, its people and Spaces
stay. Invite people from the switch at the top left (**Invite someone…**),
and make team Spaces with **+ New** on the team's side; open each one to
everyone, or to some people, from the line under its title.

On Windows, Windows asks once when the team starts (its own security
alert, naming `wenlan-server`). Choose **Allow**. If the alert is missed or
cancelled, Windows Firewall blocks teammates, and Settings › Team says
other computers can't connect yet, with an **Allow** button. It asks
Windows' administrator prompt to remove the block rules Windows made for
`wenlan-server.exe` and add one inbound rule, **Wenlan team**, for that
program on TCP: private and domain networks, and public ones when the
computer is on one.

### A box nobody sits at (Docker on a NAS or a small cloud machine)

1. On the box, start it with the address people reach it at:

   ```bash
   docker run -d --name wenlan --restart unless-stopped -p 7879:7879 \
     -v wenlan-data:/data ghcr.io/wenlan-app/wenlan-server team https://wenlan.example.com
   docker logs wenlan
   ```

   The address goes in every invite link: the box's `https://` address
   behind a reverse proxy, or its Tailscale address such as
   `http://nas.tailnet.ts.net:7879`. Inside a container Wenlan cannot see
   the box's own address, so give it. Only the team port (7879) is
   published; the daemon's own port listens only inside the container.

   Easier: Settings › Team › *Run it on a server* makes the line for you,
   ending in `--owner <SHA-256>`: your Wenlan makes the owner's key, keeps
   it, and puts only its SHA-256 in the line, so the key is never on the
   server's command line. Once the server is up, that window joins it by
   itself, and step 2 is done.

2. Started with just the address, the first start prints **the owner's
   invite link** once, in the logs. Open it in your own Wenlan (Settings ›
   Team › Join with an invite link). You are the team's owner: from your
   own computer you name the team, invite people,
   and make team Spaces (**+ New** on the team's side). The server makes the
   Space and your Wenlan syncs it like everyone else's. A new Space is only
   yours until you open it to everyone, or to some people, from the line
   under its title. The team sees you by the name in your Wenlan profile.

   Lost the link? Start the container once with
   `-e WENLAN_TEAM_NEW_OWNER_LINK=1` and just the address: a new one is
   printed and the old one stops working.

**More options** with [`docker/team/compose.yaml`](../docker/team/compose.yaml):

- *Automatic HTTPS.* Point a domain at the box, open ports 80 and 443, then
  `WENLAN_DOMAIN=wenlan.example.com docker compose --profile https up -d`.
  Caddy gets the certificate and renews it.
- *Data in a folder on the box* (a NAS share) rather than Docker's own
  volume: swap the volume line in the compose file for the folder and
  uncomment `user:`, set to the folder owner's ids from `ls -n` (with
  `docker run`: `--user <uid>:<gid>`). The image's own user cannot write a
  folder that belongs to someone else on the host; without it the server
  stops at start and says so.

- *No internet on the box.* Bring the image over as a file: on a machine
  with internet, `docker pull ghcr.io/wenlan-app/wenlan-server` and
  `docker save ghcr.io/wenlan-app/wenlan-server -o wenlan-server.tar`; on
  the box, `docker load -i wenlan-server.tar`, then the same `docker run`.
  The server works without the internet from then on. Its search model
  (about 210 MB) is downloaded on first use; until it is there, search is
  by keywords only. To bring it over too, copy the `fastembed_cache` folder
  of any Wenlan that has it (`~/.local/share/wenlan/memorydb/` on Linux,
  `%LOCALAPPDATA%\wenlan\memorydb\` on Windows) into the container and
  restart it:
  `docker cp fastembed_cache wenlan:/data/wenlan/memorydb/ && docker restart wenlan`.
- *Built from source* instead of the image: run `pnpm build:web` before
  building `wenlan-server`. Without it the binary carries no web app, and `/`
  and `/app` answer 503 with a page saying so.

### Keep it running

A restart of the box brings the server back by itself. Two things still
need a person:

- **Updates.** The server does not update itself. When a new Wenlan is out,
  pull the image and start the container again with the same line:

  ```bash
  docker pull ghcr.io/wenlan-app/wenlan-server
  docker rm -f wenlan
  # then the same docker run line as above
  ```

  With the compose file: `docker compose pull && docker compose up -d`.
  The team, its people and pages live in the `wenlan-data` volume and stay.
- **Backups.** Everything is in the `wenlan-data` volume on that box. Back it
  up with the host's own snapshots, or copy the volume. Legacy shared
  Spaces may also have local member copies; live team-library pages do not.

### Going back to an older Wenlan

The first time the team holds something older versions can't (a member who
signed in with Google or GitHub, an email invite, an AI tool key), the
server keeps a copy of `team.json` as `team.json.v1.bak` and writes the new
format. Wenlan 0.22.2 and later read both. Wenlan 0.22.1 and older refuse
the new one, and the team stops answering.

To go back anyway: stop the server, put `team.json.v1.bak` in place of
`team.json`, and start the older version. Everything since that copy is
lost: members added after it, linked Google and GitHub accounts, email
invites and AI tool keys. Pages are not affected.

An older server also ignores `team-rule-locks.json` beside `team.json`: it
sends every team rule unlocked, and nothing can be locked or unlocked there.
The file stays, and the locks are back when the newer Wenlan runs again.

### If the owner loses access

- **The owner's computer or invite link is lost** (a server nobody sits
  at): start the container once with `-e WENLAN_TEAM_NEW_OWNER_LINK=1`. A
  new owner link is printed and the old owner key stops working.
- **The owner's Google or GitHub account was taken over**: first secure it
  at Google or GitHub. Then restart the server with no sign-in set up
  (move `team-auth.json` aside, or drop the variables): a restart ends every
  browser session, and with sign-in off nobody can start a new one. Start it
  once more with `WENLAN_TEAM_NEW_OWNER_LINK=1` and join with the new link.
  Remove the owner's AI tools with `wenlan team keys` and
  `wenlan team revoke-key`. Turn sign-in back on when the account is safe.
  If you'd rather not use that account again, unlink it from the web under
  your name › **Google and GitHub**.

### From a terminal

Everything above can be done with commands on the computer that runs the
team:

```bash
wenlan team start "Acme" --as "Qi"
wenlan team create-space "Product"
wenlan team publish page <PAGE_ID> --space-id <SPACE_ID>
wenlan team invite "Amy"
wenlan team invite "Bo" --access Product:read
```

`start` turns the team listener on, now and after restarts, and picks the
address for invite links (the computer's Tailscale address first, else its
address on the local network); give another with `--url https://wenlan.example.com`.
To share a page from an existing personal Space, the person uses the app's
**Share → With Acme** flow. It creates the team Space as needed and lets the
person review each page and its cited memories before publishing. From a
terminal, the person can instead run `create-space`, then `publish page` with
the destination Space ID; `publish` shows the draft and requires that person
to type `yes` before anything is published. Each `invite` prints an invite link
once, such as `https://wenlan.example.com/join#wlt_…`. Send it to that person
privately. The key stays after `#`, so a browser opening the link never sends
it to the server. Older links without `/join` still work.

`wenlan team status` shows the team, its Spaces and its people.
On the computer that hosts the team, the owner can share one `##` group of
their own rules with the team from its tile on the Rules page: everywhere
(the team-wide Rules page) or in one team Space. The owner's one yes is the
review: the rule goes into the team's Rules right away, with no review step,
and the owner's own rule stays as it is. The share names the version of the
team's Rules page the owner read and the rule's text as the owner saw it,
and is refused if either changed since. "Stop sharing" on the team's tile
takes it back ("Remove from team" on a team rule that is none of the
owner's own). A share is
refused, and nothing changes, while another change to that Rules page waits
for a decision. From a terminal: `wenlan team rules shared` prints the team's
approved Rules (never a waiting change), `wenlan team rules share --rule
"Writing"` shares the group headed `## Writing` everywhere, and `wenlan team
rules unshare --rule "Writing"` takes it back; add `--space Roadmap` for one
team Space. Both ask once at a terminal and refuse AI tools. A shared rule
becomes part of the team's approved Rules, as an accepted change does.

A teammate's Wenlan asks the team server for the team's approved Rules on
each sync pass (about every 30 seconds), with their member key
(`GET /team/v1/library/rules`); read access is enough. It gets the
team-wide Rules and the Rules of each team Space they can read; a member
who was given only some Spaces gets only those Spaces' Rules, not the
team-wide ones. Changes still waiting for a decision, and empty Rules
pages, are never sent. The last Rules received stay on the teammate's
computer while the server cannot be reached, in a file per team under the
data folder (`team-rules-received/`), and are dropped when their key is
removed or they leave the team. A page with a line that looks like a
password or key, or larger than one stored page version (8 MB), is not
kept; one answer is read up to that same 8 MB.
`wenlan team rules received` shows, for each team, when its Rules last
arrived, whether the server answered last time, and each page with where
it applies: everywhere, or one project and whether this computer has that
project's repository. On the computer that hosts the team it says so and
points to `wenlan team rules shared`, since the host receives nothing from
its own team.

### Sharing skills with the team

On the computer that hosts the team, the owner can share one of their own
skills with the team, everywhere or in one team Space, with one yes and no
review step: `wenlan team skills share ship --everywhere` (or `--space
Roadmap`). Sharing it again sends the team the owner's current copy, and
`wenlan team skills unshare ship` stops sharing it; the owner's own copy
stays as it is either way. A skill is shared in one place at a time. Only
the person at the host's own terminal can do this (AI tools are refused),
through `GET /api/team/skills/shared` and `POST /api/team/skills/share` and
`/api/team/skills/unshare` on the host's own daemon; the team server never
serves these routes.

Only text skills are shared: `.md` and `.txt` files whose `SKILL.md` sets
only its name and description. A skill with a file that can run (a script,
a program, or text starting `#!`), another kind of file, a line that looks
like a password or key, characters a reader cannot see, extra settings in
`SKILL.md` (such as `allowed-tools`), more than 32 files, more than 64 KB in
one file or 512 KB in all is refused with the reason; nothing is taken out
of it to make it fit. A skill the owner keeps for one AI tool, or for one
Space, is refused too: use it in all tools first. One place holds at most
32 shared skills and 512 KB of them.

The team's copy is kept on the host beside the team's Rules
(`teams/<team id>/skills/<everyone or Space id>/`), each version written and
locked by the owner as a person; stopping a share writes an archived
version. An edit the owner saves through Wenlan updates the team's copy by
itself. A change made in an AI tool's own skills folder does not: `wenlan
team skills shared` lists that skill as "changed since shared" with the
command that updates the team's copy.

Teammates' computers receive shared skills with the team's Rules
(`GET /team/v1/library/rules`, under `skill_scopes`, one entry per place
apart from the Rules pages): a member with the whole team library gets the
team-wide skills and those of each Space they can read; a member given only
some Spaces gets only those Spaces'. A place with skills and no rules sends
no Rules page, so a computer on an older Wenlan, which ignores
`skill_scopes`, writes nothing for it. A received skill that fails the same
checks is left out, and `wenlan team rules received` lists it as not kept
with the reason, never by name.

A teammate's computer puts the skills it received where the AI tools read
them, with no review (UX-SKILL-SHARE-2):

- Everywhere skills go into each AI tool's own skills folder (for example
  `~/.claude/skills/ship` and `~/.agents/skills/ship`) through tool sync,
  each file recorded as a team-skill delivery, so Restore takes them out
  too. The same per-team switch as the Everywhere rules covers them:
  `wenlan team rules everywhere off --team NAME` takes them out, `on` puts
  them back. Nothing reaches the tools while tool sync is off.
- One project's skills go into each copy of the repository the team linked
  that Space to (a checkout Wenlan keeps rules for), in `.claude/skills` and
  `.agents/skills`, and are listed in the repository's local Git exclude
  (`.git/info/exclude`, between `# Wenlan team skills` lines).
- The person's own skill of the same name always wins: the team's is not
  put beside it, and `wenlan team rules received` says "yours is used here".
  Two teams (or two Spaces for one repository) sharing one name: neither is
  put there, and the list says why. A linked or unreadable skills folder
  holds back only the skills it touches, as a read problem; Bring in never
  takes a team's skill as the person's own.
- When the owner stops sharing a skill, the switch goes off or the person
  leaves the team, Wenlan takes out only what it placed and only when it is
  unchanged. A copy the person changed stays as theirs; one changed while
  still shared is left alone with the step to get the team's copy back.

#### A teammate offers a change to a shared skill

A member can offer the owner a new copy of a skill the team shares with
them (UX-SKILL-SHARE-4): `wenlan team skills offer ship` on their own
computer sends their own skill of that name, else the team's copy they
changed in an AI tool's skills folder (several changed copies must be
alike), and `--from FOLDER` sends the folder they name instead; `--team
NAME` picks the team when they are on more than one. Their AI tool sends
the same with the MCP tool `offer_team_skill_change` (the name, and the
files when it has them); it goes as their AI tool. The offer names the
team's copy this computer last received
(`POST /team/v1/library/skills/offers`), and nothing changes until the
owner accepts it.

The offered copy is checked the way a share is, on the member's computer
and again on the team server: only text skills, within the same limits,
with no file that can run, hidden characters, extra settings or a line
that looks like a password or key. The server refuses, and writes nothing,
when the team shares no skill of that name the member may read (the same
"not found" for both), when the team's copy changed since (the answer
carries the team's copy now, to make the change on), when the copy is the
team's already, or when the place would hold more than it may. A newer
offer by the same member on the same skill replaces their earlier one
still waiting; the same copy again answers the same offer. A member's own
key may send these offers and take one back
(`POST /team/v1/library/skills/offers/{id}/withdraw`); an AI tool's own key
is refused. `wenlan team rules received` lists the member's own skill offers
and where each stands. The computer that hosts the team changes its skills
with `wenlan team skills share` instead.

On the host, `wenlan team skills shared` lists each waiting change: who
offers it, which skill and where, and each file before and after; `wenlan
team skills decide ID --accept` makes the offered copy the team's copy and
`--not-now` sets it aside. The web Skills page shows each as a team tile
with Accept and Not now. A change offered on a copy that changed since can
only be set aside. Accepting changes the team's copy only, never the
owner's own skill; after it, an edit the owner saves through Wenlan no
longer replaces the team's copy by itself, and sharing again sends the
owner's copy.

A member can offer a change to a team Rules page they can read (read access
is enough): the team-wide page with access to the whole team library, a
team Space's page with access to that Space
(`POST /team/v1/library/rules/offers` with the Space, the page's version
they read, and the whole new text; no version, or an empty one, for a page
they received no rules from, which matches a page that has none). Nothing changes until the team's owner
or an admin accepts it. The server refuses, and writes nothing, when the page is not
there or the member may not read it (the same "not found" for both), when
the page's Rules changed since that version (it answers the version now),
when the text is already the Rules (empty text on a page with no Rules yet
counts), when a line looks like a password or key, when the change is larger
than a team Rules page may be (make it shorter), or when part of the page is
not on the team server yet (try again in a minute). Offering the same text again answers the same offer; a newer offer by
the same member on the same page replaces their earlier one still waiting.
A member's own key may send an offer and take one back, and so may their
signed-in browser session on the team's web page (see *Sign in with Google
or GitHub*), which always counts as the person. A member key may send
nothing else to the team library. An offer sent with the member key may say
the member's AI tool wrote it (`by_ai_tool`); the owner then sees "Amy's AI
tool offers a change". That label is the member's own word, not a proof, and
the offer still changes nothing until the owner accepts it. An AI tool's own
key (one made with `wenlan team keys`) is refused.

On the member's computer, `wenlan team rules offer --space NAME [--team
NAME] FILE` sends the whole new text of a page (`everyone` for the team-wide
page; `-` reads it from standard input), on the version that computer last
received, and `wenlan team rules offer --withdraw ID` takes one back. The
person's AI tool sends the same with the MCP tool `offer_team_rule_change`;
it goes as their AI tool. When the page changed since, the computer reads
the team's Rules once more and the refusal carries the text now, to redraft
on. `wenlan team rules received` lists the member's own offers and where
each stands. On the computer that hosts the team, change its Rules with
`wenlan team rules propose` instead; that computer can still offer changes
to another team it is a member of.
The member takes back an offer still waiting with
`POST /team/v1/library/rules/offers/{id}/withdraw`, and sees where each of
their offers stands (waiting, accepted, not now, or out of date) in
`GET /team/v1/library/rules`.

On the host, `wenlan team rules proposals` lists each waiting change: who
offers it and where ("Amy offers a change to Everywhere"), each group of
rules it changes, before and after, and when the team's Rules changed after
it was offered, that it can no longer be accepted ("choose Not now and ask
Amy to offer again"). `wenlan team rules proposals decide ID --accept` makes
it the Rules; `--not-now` sets it aside and leaves the Rules as they are.

**Admins.** The owner can make a member an admin (`wenlan team role Amy
admin`, or *Make admin* in the person's menu on the Team page) and take it
back (`wenlan team role Amy member`). An admin decides offered changes to the
team's Rules from their own computer, with the same commands and the same
offer tiles on the Rules page as the host; so does an owner whose team runs
on a server elsewhere. Their own Wenlan takes the request only from the
person, then sends it with their member key to
`/team/v1/library/rules/review`; the server checks that they are the owner
or an admin and shows only the pages they can read. An admin's decision is
recorded as theirs. An admin cannot manage people, invites, Spaces or other
admins: everything under `/team/v1/admin…` stays the owner's. The older
per-Space route (`/team/v1/spaces/{space}/rules/proposals/{id}/decision`)
also takes only the owner or an admin with Write on that Space; Write alone
no longer decides there. A team server on an older Wenlan ignores the
`admin` flag (an admin there is an ordinary member) and has no review
routes, so the admin's computer says the server is too old.

**Locked rules.** The owner or an admin can lock one `##` rule group on a
team Rules page, for one of two reasons: `safety` or `permissions` (for
example "Never push to main"). They do it as the person from their own
Wenlan (`POST /api/team/rules/locks` with the page, the heading, the reason
and the approved version they read; `POST /api/team/rules/unlock` to take it
off); an admin's or a remote owner's Wenlan sends it with their member key
to the team server, which checks again that they are the owner or an admin
and can read that page. Wenlan takes a lock or an unlock only from the
person, and there is no MCP tool for it. As with deciding offers, the team
server cannot tell the person from a program that holds their member key,
so an AI tool that can read that key on an admin's computer could call the
team server directly; every lock names who locked it, and the owner can
unlock it and take admin back. Only a heading on the page's approved version can be locked
(the text before the first heading cannot), at most one line of 200
characters and not one that looks like a key; a page that changed since it
was read is refused. Skills cannot be locked.

From a terminal: `wenlan team rules lock "Never push to main" --space
everyone --reason safety` (add `--team NAME` on a computer on more than one
team) shows the rule, says what a lock does and asks for a typed yes;
`wenlan team rules unlock "Never push to main" --space everyone` takes it
off the same way. Both refuse without a terminal and refuse an AI tool, and
each ends with the command that undoes it. `wenlan team rules shared` on the
host, and `wenlan team rules received` on an admin's computer, list each
locked rule with why, who and when. Every lock and unlock request names the
lock the person saw (`undo`: when it was set, or `""` for none) and is
refused when the lock is no longer like that. A lock whose page no longer
splits cleanly is listed by the host as inactive (`inactive`), not locked.
On the web Rules page a team's rules show one tile per heading, and the team
rule's tab offers Lock… (For safety or For permissions, over the rule's
text) or Unlock, each with Undo.

The locks are kept in `team-rule-locks.json` beside `team.json`, written
whole in one step, never in the page, so a lock makes no new version and
leaves waiting offers as they are. Each page goes to members with its locks:
the heading, the reason, who locked it and when; a lock or an unlock reaches
them at their next round. A member who cannot read a page gets neither the
page nor its locks. A locks file that cannot be read is refused rather than
read as no locks: nothing can be locked, unlocked or accepted, and members
get no new Rules until the owner puts it right.

While a rule is locked, its text can still change (an accepted offer, the
owner sharing it again), and the lock stays on the new text. A change that
takes the rule off the page, or renames its heading, is refused until it is
unlocked: "This change takes out the locked rule "Never push to main".
Unlock it first, then accept." Wenlan never unlocks a rule by itself.
Teammates on an older Wenlan get a locked rule as an ordinary team rule
until they update.

On a teammate's computer a locked rule is written last: in each AI tool's
own rule file, after every team's section, in a section headed "Team rules
for <team> (locked)" that says these rules win over the person's own and
over every other rule in the file; in a copy of a team Space's repository,
after every project section (Claude Code and Codex). It stays written when
the person switches that team's Everywhere rules off, and no switch, Undo or
hide in Wenlan takes it out. A hand edit to the section in a tool's file
stops Wenlan writing that file until it is put back; in a repository's
local files the next sync puts the approved text back. Restore, tool sync
off and leaving the team take it out like every other team rule. A lock is
text an AI tool reads, not a gate: to block a push outright, also protect
the branch on GitHub.

Where the received Rules go on a teammate's computer:

- **Everywhere** (the team-wide Rules): into the person's own rule file of
  each AI tool their Wenlan keeps in sync, at the end, one section per team
  ("Team rules for" and the team's name). The section says the person's own
  rules above it win when the two disagree. Wenlan rewrites it on each sync
  and finds it by the exact text it wrote; every other line is the person's
  own and is kept (a line written after the section moves above it). If an
  AI tool changed part of the section, Wenlan leaves that file alone and says
  to put the team rules back or remove them all. The team's text is never
  kept as the person's own rule: a tool's own version never holds the
  section, and a file brought in from another computer drops every section
  Wenlan wrote, of any version, before the current one is added. Restore
  gives the tool files back as they were before Wenlan. A team this
  computer reaches only through a Space linked to its server gets its
  team-wide Rules here too, and `received` lists it.
- **One project** (a team Space's Rules): into the local rule files Wenlan
  keeps for a copy of the repository the team linked to that Space
  (`wenlan repo rules-checkout`), not into the tool files of every project.
  Checkouts no longer get the team-wide Rules; those are in the tool files
  already.

`wenlan team rules everywhere off --team "Our team"` keeps that team's
Everywhere rules out of this computer's AI tools (they are still received
and listed); `on` puts them back. With one team, `--team` may be left out.
The next sync adds or removes the section. Only the person can switch it,
from a terminal or the local daemon; AI tools cannot. Nothing reaches the
tool files while tool sync is off (`wenlan rules on` turns it on; Wenlan
never does by itself), and `received` says so. A member given only some
Spaces gets no team-wide Rules, and the computer that hosts the team keeps
none of its own team's received Rules, so its owner's shared rules are not
written twice.

`wenlan team update Amy --access Product` makes that all someone can use
(team-wide access and Spaces given to everyone end too; `wenlan team grant
Amy read` gives them back; an admin has to stop being one first),
`wenlan team remove Amy` removes them, and `wenlan team new-key Amy` replaces
a lost link. People are named by their name; when two people have the same
name the command says so and lists their ids. `wenlan team stop` turns the
listener off and keeps the team, its people and Spaces; starting it again
uses the same address and port unless you give others. Pages sent to a
hosted Space leave the team only when you delete that Space or take it off
the team. If this computer's library is replaced and the Space is gone, or
another one has its name, the team cannot open the Space, but its pages and
people are kept. Renaming a hosted
Space renames it for the whole team: access goes with it, and members'
copies follow by themselves. A desktop install can also set
`WENLAN_TEAM_ADDR` for the background service instead of `wenlan team start`.

## Sign in with Google or GitHub

Without this, people join with an invite link, and the link is their key.
With it, they sign in with Google or GitHub instead: in a browser at
`https://wenlan.example.com/app`, with no Wenlan installed; an owner can
invite someone by email; and `wenlan login` connects an AI tool with a short
code (see *Join*). People who joined with a link keep working, and can add
Google or GitHub from their account menu.

It needs two things, and is off until both are there:

- **An `https://` address** for the team (`WENLAN_TEAM_URL`, or the address
  it was started with). A Tailscale `http://` address is not enough: the
  sign-in cookie only works over HTTPS. Behind Caddy (the `https` profile
  above) this is already true. Google refuses a bare IP address, even over
  HTTPS, so use a name.
- **Google, GitHub or both** set up as below. Either one alone is enough.

### Google

1. In the [Google Cloud console](https://console.cloud.google.com/), make
   a project (or pick one), then open *APIs & Services › OAuth consent
   screen*. Choose **External**, give the app a name people will recognize
   (the team's), and add yourself as a test user while you try it.
   Publish it when other people should sign in.
2. Open *Credentials › Create credentials › OAuth client ID*. Choose **Web
   application** and add this **authorized redirect URI**, with your own
   address:

   ```text
   https://wenlan.example.com/auth/callback/google
   ```

3. Copy the client ID and the client secret.

Wenlan asks Google only for `openid` and `email`.

### GitHub

1. On GitHub, open *Settings › Developer settings › OAuth Apps › New OAuth
   App* (or the same under an organization).
2. Homepage URL: `https://wenlan.example.com`. Authorization callback URL:

   ```text
   https://wenlan.example.com/auth/callback/github
   ```

3. Register it, then make a client secret. Copy the client ID and the
   secret.

Wenlan asks GitHub only to read the profile and the email addresses
(`read:user user:email`). A GitHub account is kept by its number, so a
renamed account still signs in.

### Give them to the server

Either way works; the environment wins when both are set.

- **A file** next to `team.json` in the data folder, named
  `team-auth.json` (in Docker: `/data/wenlan/team-auth.json` in the
  volume). Make it readable by the server's user only (`chmod 600`); the
  server warns when others can read it.

  ```json
  {
    "google": { "client_id": "…apps.googleusercontent.com", "client_secret": "…" },
    "github": { "client_id": "Ov23…", "client_secret": "…" }
  }
  ```

- **Environment variables**: `WENLAN_TEAM_GOOGLE_CLIENT_ID`,
  `WENLAN_TEAM_GOOGLE_CLIENT_SECRET`, `WENLAN_TEAM_GITHUB_CLIENT_ID`,
  `WENLAN_TEAM_GITHUB_CLIENT_SECRET`. With Docker, keep them in a file
  only you can read and pass `--env-file wenlan.env` (with the compose
  file: `env_file: wenlan.env`), so the secrets are not on the command
  line.

Restart the server. Its log says `[team] sign-in is on`, and
`https://wenlan.example.com/auth/providers` lists the ones it offers. If
only one half of a pair is given, the log names the missing one. The
invite page and `/app` then show the sign-in buttons, and the owner's
**Invite someone…** asks for an email.

### Try it on one computer first

Google and GitHub both accept `https://localhost`, so a test needs no
domain. With [mkcert](https://github.com/FiloSottile/mkcert) and Caddy:

```bash
mkcert -install && mkcert localhost      # makes localhost.pem and localhost-key.pem
cat > Caddyfile <<'CADDY'
localhost:8443 {
	tls localhost.pem localhost-key.pem
	reverse_proxy 127.0.0.1:7879
}
CADDY
caddy run &
```

Start the team with `https://localhost:8443` as its address, and use
`https://localhost:8443/auth/callback/google` (and `…/github`) as the
redirect URIs of a separate test OAuth app. Then open
`https://localhost:8443/app`.

### What signing in does and doesn't do

- A browser session lasts until sign-out, **Sign out everywhere**, or a
  restart of the server: sessions are kept in memory, so a restart signs
  everyone out of the browser (AI tools and desktop apps keep working).
- Making something that lasts (an AI tool key, a desktop link) asks the
  person to sign in again first if their last sign-in is more than five
  minutes old. Google is asked to make them type their password again;
  GitHub has no way to ask that, so with GitHub it only proves the account
  is still theirs.
- Signing in is rate limited per address. Behind a reverse proxy everyone
  comes from the proxy's address and shares one limit.
- Turning an account off at Google or GitHub does not remove the member.
  Remove them in Wenlan.
- Anyone can unlink their Google or GitHub account from the web, under
  their name › **Google and GitHub**. Their only way to sign in can't be
  unlinked.

If a member's Google or GitHub account was taken over, the owner chooses
**Account taken over…** in that member's menu: every browser session and AI
tool key of theirs stops, their linked accounts are dropped, and the owner
gets a new invite link to send them, so they can start again.

## Join

- **Desktop app**: in Settings › Team, choose "Join with an invite link" and paste it:
  one "Join Acme" joins every legacy shared Space opened to you, and Spaces
  opened to you later follow by themselves. Team-library pages are read live
  in the app right after joining; they are not copied here. From a terminal,
  `wenlan team join <invite link>` likewise syncs only legacy shared Spaces.
  A Space of your own with the same name is left alone, and the team's copy
  goes beside it as `Product (Acme)`.
  `wenlan team join <invite link> --list` only shows what the link opens,
  `--server-space Product --as <name>` takes one Space under another name,
  `wenlan team status` shows the teams this computer joined, and
  `wenlan team leave` leaves one (the pages already on the computer stay).
- **An AI tool, with sign-in on**: in the AI tool's terminal, run

  ```bash
  wenlan login https://wenlan.example.com --tool claude-code   # or codex, cursor
  ```

  It prints a short code and the address to type it at,
  `https://wenlan.example.com/app/device`. Open it, type the code, check what the tool asks for, and choose **Allow**.
  Wenlan then writes the tool's MCP settings itself (`~/.claude.json`,
  `~/.codex/config.toml` or `~/.cursor/mcp.json`) with a key for that tool
  alone, kept in a file only you can read. Each tool has its own key: see or
  remove them from the account menu (**AI tools**), or with
  `wenlan team keys` and `wenlan team revoke-key <id>`. A removed key stops
  at its next request. The owner sees how many AI tools each member has and
  can remove them.
- **AI tool only, with an invite link**: add a remote MCP server with URL
  `https://wenlan.example.com/mcp` (or `/mcp/<Space>` when you have more than
  one Space) and header `Authorization: Bearer wlt_…`. With the link alone
  the member reads only (see *Encryption*). Members who may write, after
  signing in with Google or GitHub, get the web-write tools (search, read, write, rename and delete pages,
  capture); read-only members get search only (`brief`, `recall`,
  `get_page_sources`). To change an existing page, the AI tool must pass the
  version it last read, so it never writes over a teammate's newer edit.

## Limits in this version

- Not real-time co-editing: changes arrive within about 30 seconds. Two
  people editing the same page at the same time: the later edit is shown,
  and the other stays in the page's history with a note to its writer.
- Only pages are shared. Memories, sources and other Spaces stay on each
  computer.
- A read-only member can still type in their own copy; those edits are not
  sent, and the team's version replaces them on the next sync.
