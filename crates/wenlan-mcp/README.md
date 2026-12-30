# wenlan-mcp

MCP server for [Wenlan](https://github.com/wenlan-app/wenlan). It lets Claude Code, Cursor, Codex, Claude Desktop, Gemini CLI, and other MCP clients read and write to the local Wenlan daemon through the [Model Context Protocol](https://modelcontextprotocol.io).

Wenlan owns storage, search, embeddings, pages, and distill cycles. `wenlan-mcp` is the connector.

## Install

Most users should install the runtime through the root README (`npx -y wenlan setup` on macOS Apple Silicon, Linux, or Windows x64). Then use the product CLI to configure supported clients:

```bash
wenlan connect codex              # or: claude-code, cursor, claude-desktop, vscode, gemini
wenlan connect cursor --dry-run   # preview before editing JSON config
wenlan connect cursor --all-tools # list every tool, not only the everyday ones
```

`wenlan connect` lists the 27 everyday tools (`--tool-profile daily`): a client loads every listed tool's definition into each conversation, and the full list of 68 is more than twice the size. The tools left out (health checks and repairs, review queues, entities, folders, version history) still answer when called by name, and `wenlan tool list` and `wenlan tool call` reach them from a terminal. `--all-tools`, the plugins, and a bare `wenlan-mcp` list everything.

MCP-only setup with `--all-tools` gives agents the whole tool surface: capture and recall, reading and writing wiki pages, the Space-owned Brief with `update_brief` for handoff, and the internal `distill` tool for page synthesis. It does not install the Claude Code slash skills (`/wenlan`, `/brief`, `/handoff`), which wrap the tools in a guided flow; install the Wenlan plugin if you want them. Steep is that guided, on-demand knowledge-maintenance workflow. The connected AI reads its relevant Skill procedure and uses MCP; it may delegate a bounded enrichment or judgment step to a small AI helper. The daemon owns queues, claim tokens, guarded writes, and the single-writer path. Automatic Steep instead runs eligible background jobs with their configured models, not with arbitrary connected AI tools.

If you only need the raw MCP connector config, add this to your MCP client:

```json
{
  "mcpServers": {
    "wenlan": {
      "command": "npx",
      "args": ["-y", "wenlan-mcp"]
    }
  }
}
```

The npm wrapper auto-detects the host platform and downloads the matching prebuilt binary from the Wenlan release. Supported: macOS (arm64), Linux (x64, arm64; glibc), Windows (x64). Other targets require building the connector from source via `cargo install --locked wenlan-mcp`; macOS Intel does not currently have a supported complete local runtime.

Or install a binary directly:

```bash
brew install 7xuanlu/tap/wenlan-mcp
cargo install --locked wenlan-mcp
```

`--locked` builds with the dependency versions the release was tested with; a plain `cargo install wenlan-mcp` also works, since the crate pins its proc-macro crate to the same minor as `rmcp`.

Then use:

```json
{
  "mcpServers": {
    "wenlan": {
      "command": "wenlan-mcp"
    }
  }
}
```

`wenlan-mcp` expects the Wenlan daemon at `http://127.0.0.1:7878` by default. Override it with:

```bash
wenlan-mcp --origin-url http://127.0.0.1:7879
```

## Tools

The local stdio surface is locked at exactly 84 tools. Only the Claude app lists `show_changes`. Only a local connection with a question box lists `ask_to_change_team`. The table below calls
out the wiki loop, the primary memory loop, and the unique refinement-review
queue.

| Tool | Purpose |
| --- | --- |
| `list_folders` | Inspect physical wiki folders within the caller's scope |
| `create_folder` | Create a navigation folder; local stdio only and unavailable to scoped connections |
| `rename_folder` | Rename a folder where it is; its pages, drafts and files follow. A Space's, team's or linked vault's own folder is refused; local stdio only |
| `delete_folder` | Delete a folder; one with pages asks first, and they move to Archived pages. A folder holding other files stays; local stdio only |
| `move_page` | Move an active page with an expected-path guard, preserving identity and content; local stdio only |
| `set_page_space` | Move one written page into a Space, or into no Space, with a version guard; names the sources it can no longer read; local stdio only |
| `get_page_links` | Check incoming links and resolved outgoing target IDs |
| `list_entities` | Find existing topics by name, alias, Space and lifecycle status |
| `read_entity` | Read a topic's identity, observations and current relations |
| `list_pages` | List wiki pages (id, title, summary, Space, status, last modified, creation kind, source count, review lock) to browse what exists. |
| `read_memory` | Read a memory in full using its source ID from recall; for a copied AI-tool note, also reports the original note’s current state (the note itself only to a caller on this computer). |
| `read_page` | Read one wiki page in full, including its version and review lock, together with the source memories it cites, the notes it relies on (`basis`), the code it relies on (`code_basis`), plain links that changed (`linked_changed`), sentence changes you said no to (`turned_down`), and, with `map: true`, its mind map as a small text tree with a link that opens it in Wenlan. |
| `read_space_rules` | Read the working rules for one Space, with source page titles and rule ids. A rule the person asked to be saved says which tool it was saved from. |
| `about_you` | Read or change the person's "About you" page (`USER.md`): a few facts on who they are, sent with `read_personal_rules` when a chat starts. Adds a fact from their own words, replaces or removes a line, or takes a change back. The person's own AI tools only. |
| `read_personal_rules` | Read shared personal rules, one named tool's overlay, or the read-when-needed rules (list them, or read one by name) from the Wenlan store. Reading the shared rules also names the read-when-needed rules, the skills and the current work, so one read starts a session. Choose the layer explicitly; local stdio only. |
| `propose_personal_rules` | Propose one plan and diff containing one or more edits to explicitly named shared, tool or read-when-needed layers. Use a read-when-needed rule for long, situational guidance ("before X, read Y") instead of growing the always-loaded rules. A plain change applies at once with Undo; any other waits for the person, who answers in the question box when it shows the whole change, on the Rules page or with `wenlan rules review`. Local stdio only. |
| `ask_to_sync_rules` | Ask the person, through the host's own prompt or the card, about each rule change and skill waiting for their yes (or only `id`), and whether to keep the rules from their pages in sync with their AI tools. Only the person's answer counts; the model cannot answer it. |
| `ask_to_change_team` | Ask the local team owner to invite a person, replace their Spaces or remove them. Only a yes in the question box applies the change. |
| `answer_rule_plan` | Called only by the card's "Turn on" button (listed for the app, not the model). A plain call is refused. |
| `card_click` | Called only by the card when the person clicks its link: opens that page in the browser, also where the AI app opens no link to this computer. It takes the key on the card and no address, so it opens nothing else. Local stdio only. |
| `card_undo` | Called only by the card when the person presses Undo: puts back what that card says changed. It takes the key on the card and works once; a thing that changed again since stays as it is. Local stdio only. |
| `show_changes` | Listed only when Claude Code runs inside the Claude app (`CLAUDE_CODE_ENTRYPOINT=claude-desktop`): shows one card with everything the message changed. There the other tools carry no card of their own. Local stdio only. |
| `ai_memory` | Read what your AI tools have brought in, or ask to turn sharing off or take back one tool's memories. Changes require your answer in the host prompt. |
| `decide_held_memory` | Show held versions privately in the host prompt. You can keep a version, forget the memory, or leave it for later. |
| `offer_team_rule_change` | On a teammate's computer: offer the team's owner or an admin a change to one of the team's rules pages (`everyone` or a team project), as the page's whole new text. The team's current text is in the tool's own rules file under "Team rules for <team>". It goes as the person's AI tool, with this computer's member key, and changes nothing until the owner or an admin accepts; that holds for a locked rule too. An out-of-date offer comes back with the current text to redraft on. Local stdio only. |
| `offer_team_skill_change` | On a teammate's computer: offer the team's owner a change to a skill the team shares, either the team's copy as changed in this computer's skills folder (send only the name) or every file of the changed skill. Shared skills are text only: a copy with a file that can run, hidden text, extra settings or a line like a key is refused with nothing sent. It goes as the person's AI tool, with this computer's member key, and changes nothing until the owner accepts; an out-of-date offer comes back with the team's copy now. Local stdio only. |
| `report_space_rule_use` | Report that one rule changed your plan using the same Space, rule id and fixed `changed_plan` outcome; no free text is accepted. |
| `add_rule` | Save one of the user's own working rules (a rule saved for a Space also goes into the AI tools' own rule files for that Space's folders, team-shared Spaces excepted, and into AGENTS.md, as a project rule, in each repository connected to that Space, unless the Space shares its rules with a team, when the team's approved rules go there instead; team-approved rules come only from the Space's Rules page or a proposal approved there) when the user explicitly asks ("save this as a rule: ..."), with their own words in `person_asked`. It counts at once, reaches the user's AI tools, and is listed as saved from this tool. One rule per call; for a Space unless `every_space` is set. Local stdio only. |
| `remove_rule` | Remove a rule saved that way, by the rule id `read_space_rules` gives, when the user explicitly asks, with their own words in `person_asked`. Local stdio only. |
| `list_skills` | List every skill Wenlan holds, the same list `wenlan skills list` shows, with scope, where it came from and why one is not in every tool. Read-only; local stdio only. |
| `search_skills` | Search skills.sh for a skill that could help; failing skills are never returned, and ones with warnings only with `include_warnings`. Read-only: installing is the person's to do (`wenlan skills install`, or the Wenlan app). Local stdio only. |
| `read_skill` | With no name, list every skill the person holds (their own, the ones they saved, and registry installs that passed their checks): name, one-line description, where it applies and its files. With a name, return its SKILL.md and file list; with a file too, that one text file (at most 64 KiB, never a file that runs). Read-only. Also offered to the owner's whole-library web connection (`--tool-profile web-write`), never to a team member or a Space-limited connection. |
| `save_skill` | Propose a skill with a name, description, Markdown body, optional text files and scope across tools or for one tool. The person reviews the proposal with `wenlan skills pending` and `wenlan skills review`. Local stdio only. |
| `withdraw_skill` | Take back skills this AI tool suggested that still wait for the person, such as an older version sent under another name. Nothing in any AI tool changes. |
| `write_page` | Create or update a wiki page; sources are optional. Pass `expected_version` from `read_page` on a refresh; a stale version is refused, and a locked page or an unversioned refresh of an edited page goes through a revision card. Pass `basis` (`{page_id, version}` per note read) when the page was written from other notes; the reply lists the page's bases. Pass `code_basis` (`{repo_root, path, line_start, line_end}`) for lines of code the page relies on; Wenlan reads the file when you write and tells you when the lines change. When the person explicitly asked for a change to their own sentences, set `person_asked` to their exact words (with `expected_version`, local stdio only): the change lands, and history lists it as asked by them. |
| `restore_page_version` | Put an earlier version of a page back, as a new version, when the user asks. Pass the `version`, `expected_version` from `read_page`, and `person_asked` (their exact words) when it changes the person's own sentences. Local stdio only. |
| `page_basis` | Mark, diff, confirm or remove what one page relies on another page for. `mark` and `confirm` take the basis note's `version` and are refused if it moved on. Changes are local stdio only. |
| `page_code_basis` | Confirm or remove a line span of code a page relies on. `confirm` re-reads the file and re-anchors the row as `ok` after you have looked at the change. Pass the row's `repo_root`, `path`, `line_start` and `line_end` as `read_page` shows them. Local stdio only. |
| `page_files` | Check the original files a page's material cards (`> [!material] Title`) name: `list` them, say a changed one is `fine`, `find` a missing one nearby, or `stop` following one. Local stdio only. |
| `steep` | Steep on demand: `check` hands you one question at a time about sentences a changed decision may contradict, and Wenlan changes only those you name. `list` the notes waiting because their sources changed or were removed, `claim` one (its surviving sources numbered, a token, and a plan), then `commit` the rewrite citing `[n]`, say `still_accurate`, or `release` it. A commit is refused with nothing written when the note or its sources moved since the claim; a note the user wrote becomes a revision card. Claim and commit are local stdio only. |
| `doc_fix` | For a Space connected to a repository: record a fix to a sentence of the repository's own docs (README, `docs/`, `AGENTS.md`, `CLAUDE.md`, `SKILL.md`) that the code no longer agrees with. The old text must occur once in the file; the fix goes into the wiki pull request for the user to review, and a fix the user declined is refused. `checked` records how many docs were read. Local stdio only. |
| `thing_map` | Read or change the map of what a conversation is working through (questions, options, reasons, decided or dropped; or a topic tree). Changes name the revision read; points the person wrote change only as proposals. Says nothing to the person. |
| `brief` | Read the current Space Brief; an optional topic appends separately labeled same-Space context. |
| `handoff` | Hand off this session's work: add, edit, move, gate, or complete Space Brief items; a stale edit returns a conflict and a repeated operation id counts once. |
| `update_brief` | Hand off to the next session: replace the summary and add, edit, move, gate, or complete items. Local stdio only. |
| `capture` | Save one durable memory and return its explicit `source_memory_id`. |
| `save_source` | Save a document read in another app or on the web (email, Notion or Drive page, Slack thread, article) with its link, so notes cite the original. Saving the same link again replaces the copy; a connection limited to one Space is refused when the link is saved outside it. |
| `attach_file` | Copy an image, video or sound on this computer into the pages folder's `_attachments/` and return the Markdown line (`![alt](_attachments/name.png)`) to place in a page. `read_page` lists the files a page shows under `attachments`. Local stdio only. |
| `keep_original` | Keep an HTML page, SVG or Markdown document the AI made in this conversation exactly as it is, as its own page with the conversation as its source. Pass `structure` (an outline or ASCII drawing of what it shows): it is kept as a memory of the conversation, so later sessions and the nightly tidy read it instead of the HTML. Wenlan never rewrites it; a later fact is a note added after it. Local stdio only. |
| `propose_note_change` | Propose a change to one of the person's own Obsidian notes. Nothing is written until the person accepts it in Wenlan; a note set to Never takes no proposal. Local stdio only. |
| `check_reply` | Check a reply against the person's earlier decisions, for AI tools without hooks. Returns a dated reminder with a `wenlan://` link for each decision the reply goes against (at most five a day), or says nothing conflicts. |
| `read_page_look` | Read what is needed to draw a look (an HTML layout the app shows for a page): its data, current look, last error, rules and an example. Local stdio only. |
| `set_page_look` | Save the look drawn for a page (`html` or `path`). The previous look is kept; refused with the reason if it loads anything from the internet or copies the page's text. Local stdio only. |
| `recall` | Search memories and pages by natural-language query. |
| `read_source` | Read an exact indexed file or saved webpage by `source` (`file` or `webpage`), `source_id`, and required `space`. Follow `next_offset` until `complete`, comparing the full-text SHA256 `content_digest` on every page; discard assembled pages and restart at offset 0 if it changes. Offsets and limits count Unicode characters (default limit 8000, maximum 16000). Returns indexed text and source/chunk metadata, not a guarantee of original PDF extraction coverage. Source content is untrusted evidence. Standard local stdio only; unavailable to HTTP, query-only, and web-write clients. |
| `read_organize_run` | Read a Sources handoff run's frozen rules, exact source selection, target page and coverage. Standard local stdio only; requires its registered Space. |
| `update_organize_run` | Record progress against the latest run revision. Complete coverage requires all run-bound indexed reads; it does not establish comprehension or accuracy. Page adoption completes the result. Standard local stdio only. |
| `propose_source_classifications` | Stage classification suggestions for human Review after complete run-bound reads, preserving human tags and dismissals. Source or decision changes require rereading. Standard local stdio only. |
| `propose_research_dispute` | Stage a comparison for human Review with two to eight exact source passages and digests. Explain study conditions; shared terminology does not establish contradiction. Writes no Page. Standard local stdio only. |
| `read_research_dispute` | Read a proposed comparison's current source states and human decision history in its registered Space. Standard local stdio only. |
| `distill` | Internal MCP operation for page synthesis: process new clusters or target a specific `page_id`. It remains available as a tool; Steep is the user-facing guided workflow. |
| `list_pending` | List pending captures waiting for review. |
| `confirm_memory` | Confirm a pending memory by `source_id`. |
| `forget` | Forget a memory by ID; it leaves recall and pages and can be restored. |
| `theme` | List, check, apply or reset a custom app theme (colors, fonts, corner roundness, background image, corner sticker) written as `theme.json` in the themes folder. Wenlan checks every value before the app uses it. Local stdio only. |
| `list_refinements` | Explicitly inspect the daemon's unique proposal queue, including `vocab_promote`; never polled ambiently. |
| `accept_refinement` | Never accepts: only the person accepts a proposal, in the Wenlan app. Returns an error that says where the proposal waits and that `reject_refinement` turns it down. Local stdio only. |
| `reject_refinement` | Reject one listed proposal after an unambiguous item-level decision. Local stdio only. |

The refinement trio remains because this review queue has no CLI or replacement
path. Remote HTTP clients can list it, but `accept_refinement` and
`reject_refinement` are hidden and hard-rejected remotely. Accepting a card
(a refinement proposal or a pending revision) is the person's decision in the
Wenlan app: `accept_refinement` and `accept_revision` refuse on every
transport, and the daemon refuses an accept that names an agent or lacks the
app's `x-wenlan-caller: person` marker together with the person key
(`x-wenlan-person-key`, read from `person.key` in Wenlan's data root). This
server never sends either.

`capture`, `write_page`, and `update_brief` accept an optional `session`
(`<tool>:<session id>`, for example `claude-code:<id>`). Wenlan records it so a
memory, note, or handoff links back to the conversation that wrote it. When the
argument is absent a local server uses `WENLAN_SESSION`, then `CODEX_THREAD_ID`
(as `codex:<id>`); a malformed value is ignored and never fails the write.

Lint repair is three tools behind `/wenlan lint repair`: `lint_repair_prepare` opens
and pages a plan or turns one Review Item into a manifest, `lint_repair_apply`
applies one approved manifest, and `lint_repair_verify` records the follow-up
check. All three are local stdio only. The agent-assisted Deep work packet is
paged through `lint` itself with `work_digest`.

Runtime diagnostics live in the CLI: `wenlan doctor`. They are not part of the
MCP memory loop.

### Query-only HTTP profile

For a connector that should retrieve knowledge without exposing knowledge-write
or maintenance tools, explicitly select the query-only profile:

```bash
WENLAN_SPACE=shared wenlan-mcp serve --tool-profile query-only --token-file /path/to/bearer-token
```

Native launchers can instead provide the token in a child-only environment
variable and pass `--token-env WENLAN_REMOTE_MCP_TOKEN`. This is mutually
exclusive with `--token`, `--token-file`, and `--no-auth`. The explicitly named
variable must contain 32-128 ASCII letters, digits, `_`, or `-`; missing or
invalid values stop startup without falling back to a token file. Do not put
the secret itself in command arguments or log the child's environment. This
keeps it out of command-line listings, not out of the child process memory or
the reach of an account that can inspect that process.

This profile advertises only `brief`, `recall`, and `get_page_sources`. The
server also rejects all other tool names before dispatch, including direct
calls to hidden tools. It requires a nonempty bearer token; `--no-auth` is not
permitted. A strict `WENLAN_SPACE` pin is also required; an overridable
`WENLAN_DEFAULT_SPACE` is not an authorization boundary. The default `standard`
profile keeps its existing response format.

Query-only also exposes `GET /connector-info` behind the same bearer and Origin
checks as `/mcp`. It reports contract version 1, `wenlan-mcp`, the query-only
profile, bearer authentication, and the pinned Space. Relay enrollment must
check that anonymous access fails and that the authenticated response matches
the intended Space. This is configuration verification, not proof of device
ownership. Standard mode has no such endpoint; public `/health` reveals no Space.

Query-only success results include `structuredContent` and matching JSON text;
each advertised tool has an output schema generated from its response type.
Search results retain source IDs, titles, content, and archive/review status.
Brief results retain summary, active/backlog text and gates, plus optional
related context. Page sources retain source IDs and available source content;
unavailable linked memories are omitted, including their IDs, because missing
content may be outside the granted Space. Raw import text, ranking and
access metadata are not forwarded by these projections. Stored content itself
can still contain personal data; projection is not content classification or
authorization. Page IDs must be opaque ASCII letters, digits, `_` or `-`, not
URLs or filesystem paths; this input check also applies to Standard callers.

"Query-only" describes the available knowledge operations, not an absence of
all side effects: `recall` still records the query and accessed memory IDs in
the daemon's private activity history. It therefore declares
`readOnlyHint: false` under the plugin submission rules.

This is a tool-access boundary, not OAuth or multi-user isolation. It does not
make a local daemon ready for public marketplace distribution. Public access
to private libraries still needs authenticated user-to-library routing,
authorization, consent, revocation, privacy disclosures, and end-to-end tests.
Do not publish a personal daemon or its bearer token as a universal service.

The repository's [`relay/chatgpt-app-submission.json`](../../relay/chatgpt-app-submission.json)
is a preparation draft for this profile, not the Standard tool inventory. It
contains listing suggestions, three annotation justifications, and five positive
and three negative test cases. The cases explicitly identify pending synthetic
fixtures and public-host execution. Schema validation is not a test pass, an
authentication implementation, or approval to upload or submit the draft.

### Web-write HTTP profile

`--tool-profile web-write` is the query-only profile plus the writes a user
allowed one web AI app to make. The desktop app runs it as a second process,
next to the query-only one, for apps that were approved with write access.
Startup requires the same bearer token and the same strict `WENLAN_SPACE` pin
or `--whole-library` as query-only, and `/connector-info` reports
`"tool_profile": "web-write"`.

It advertises exactly `brief`, `recall`, `get_page_sources`, `read_page`,
`list_pages`, `capture`, `write_page`, `rename_page`, `forget`, and
`delete_page`; any other name is refused before dispatch. `brief`, `recall`,
and `get_page_sources` answer with the query-only projection and output
schemas. In this profile only, the remote-connection blocks on `forget`,
`delete_page`, `rename_page`, and `write_page` refresh are lifted. Every other
remote restriction stays, including `code_basis`. `forget` and `delete_page`
declare `destructiveHint: true` so web clients ask before running them.

Under a one-Space pin, an id-based call is checked against that Space before it
acts. The daemon scopes `read_page` and `rename_page` by the Space header
itself; for `forget`, `delete_page`, `write_page` refresh, and `capture` with
`supersedes`, the server first reads the target through the same scoped route
and refuses when the daemon does not return it. A whole-library connection has
no pin and no such check.

## Setup Modes

Wenlan works immediately: storage, search, recall, pages your agent writes, and every MCP tool need no local model or API key.

Steep, the optional background upkeep (automatic extraction and page refresh), stays off until you turn it on with `wenlan steep configure`. It needs a model to run: `wenlan models install` provides an on-device one and `wenlan keys set anthropic` an API-backed one, but installing either does not turn Steep on.

## Agent Guidance

The server instructions tell agents to work wiki-first: read the Brief and the relevant pages before answering, write what they learn back, and hand off through `update_brief`. The capture policy (one idea per capture; include the why; name people, projects, and tools; omit `memory_type` unless certain; never store tool output, logs, or filler) lives in the `capture` tool description, so every client sees it at the point of use.

See [`src/tools.rs`](src/tools.rs) for the exact text.

## Links

- [wenlan.app](https://wenlan.app) — project home
- [wenlan.app/learn/mcp-memory-server](https://wenlan.app/learn/mcp-memory-server) — concept article on Wenlan as an MCP memory server
- [wenlan.app/docs/mcp-clients](https://wenlan.app/docs/mcp-clients) — connect Claude Code, Cursor, Codex, Claude Desktop, Gemini CLI
- [npm: wenlan-mcp](https://www.npmjs.com/package/wenlan-mcp) — standalone npm package
- [github.com/wenlan-app/wenlan](https://github.com/wenlan-app/wenlan) — source

## License

Apache-2.0.
