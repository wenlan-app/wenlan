---
name: capture
description: >
  Save a memory to Wenlan in flow, or save something from this conversation as
  one page when the user asks for a page. Use proactively when the user states
  a preference, makes a decision, corrects you, or shares a durable fact.
  Invoked as `/capture <content>`.
argument-hint: "<content>"
allowed-tools: ["Bash", "mcp__wenlan__capture", "mcp__wenlan__save_source", "mcp__wenlan__keep_original", "mcp__wenlan__recall", "mcp__wenlan__create_entity", "mcp__wenlan__create_relation", "mcp__wenlan__list_rejections", "mcp__wenlan__list_pages", "mcp__wenlan__read_page", "mcp__wenlan__write_page"]
user-invocable: true
---

# /capture

Capture a single memory in the moment. Active verb: agent captures the
moment of insight, like a photograph.

Run `echo $CODEX_THREAD_ID` once; when it is non-empty, pass
`session: "codex:<that id>"` on `capture` and `write_page`.

## Resolve the active space

The `/capture` skill accepts one optional inline token of the form
`space:<name>` anywhere in the argument string. The bundled resolver strips it
and returns the rest as the content. It prints the resolved Space line itself:

```bash
raw_args="<the full argument string passed to /capture>"
# The resolver ships inside the installed plugin; the relative path only
# exists in a wenlan checkout.
resolver="$(find "$HOME/.codex/plugins/cache" -path '*/wenlan/*/bin/resolve-space.sh' 2>/dev/null | head -1)"
resolved="$("${resolver:-plugin-codex/bin/resolve-space.sh}" --cwd "$PWD" --args "$raw_args")"
space="$(printf '%s\n' "$resolved" | cut -f1)"
source_layer="$(printf '%s\n' "$resolved" | cut -f2)"
content="$(printf '%s\n' "$resolved" | cut -f3-)"
```

If `content` is empty, ask the user what they want to capture before calling
the tool. Pass `space="$space"` to the `capture` MCP tool only when `space` is
non-empty.

The resolver line reports the proposed client context. After capture, relay
the tool's returned `space`, `space_source`, and `write_outcome`; those fields
describe what the daemon actually persisted and are authoritative.

Unknown spaces are not auto-created. Register one through the resolved CLI
binary, or omit `space` to store uncategorized:

```bash
W="$(PATH="$PATH:$HOME/.wenlan/bin:$HOME/.local/bin:$HOME/AppData/Local/Programs/Wenlan/bin"; command -v wenlan || echo "$HOME/.wenlan/bin/wenlan")"
"$W" spaces add <space>
```

## Memory or page

Default to one memory. Save a page instead only when the user asks for one in
their own words: "save this as a page", "save this as a note", "write this up",
"存成頁面", "存成筆記", "寫成一頁", or `/capture` text that starts with "page:" or
"note:". Proactive captures are always memories; never create a page on your
own initiative, and never save the same thing as both a memory and a page in
one turn. Turning many memories into pages is a different job: that is
`$wenlan steep`.

To save a page, follow "Save a page" below and skip the memory steps.

## A diagram you drew

A diagram, map, chart or HTML page you made in this conversation (an ASCII
drawing in your reply too) is kept with `keep_original`, never captured as a
memory or rewritten as a page. Pass `structure` and `session`. When to keep one
without being asked is in that tool's description.

## Something from another app or the web

When the user wants to keep something you read in another app or on the web
(an email, a Notion or Drive page, a Slack thread, an issue, an article), save
the original with `save_source` instead of capturing it. Pass its permanent
link as `url`, its title, the text as you read it (not a summary), a
`source_label` such as `gmail`, `notion`, `drive`, `slack`, `github` or `web`,
and `space` when it is non-empty. Never make up a link: if you have no link to
the original, capture the insight as a memory instead. Save only what the user
asked to keep; never copy a whole inbox or channel.

The saved copy does not update on its own. When the original changes and the
user wants Wenlan to follow, save it again with the same link; pages built on
it are then marked for refresh. Report the link and the Space the result names.

## How to invoke

Call the `wenlan` MCP server's `capture` tool with the user's content as a
complete, self-contained statement. Attach `topic` from cwd or the
conversation — don't make the user type it.

Write it in the main language of the user's message, not in English by habit,
and keep names and terms as they wrote them. If they ask for another language,
use that one.

```
capture(content="<args, written as a full sentence with WHY>",
        memory_type="<picked from the 6 types>",
        entity="<primary entity name, if any>",
        entity_type="<person, project, tool, ...>",
        said=[{"speaker": "you", "text": "<the user's words it came from>"}],
        space=<resolved if non-empty>)
```

Pass `said` on every capture: the one to three lines of this conversation the
memory comes from, copied word for word (usually the user's own message, plus
your reply when the point is in it). When someone later opens a sentence built
on this memory, Wenlan shows these lines; in a web chat they are the only
original it has.

Set `memory_type` and `entity` yourself on every capture, whether Steep runs
automatically or on demand. You already know both from the conversation, so
this is a one-word choice, not extra work; nothing later may classify or link
the memory for you.

### `memory_type` — agent picks one of 6

Pick the type from the content itself with this mapping:

| Type | Use for |
|---|---|
| `identity` | Durable facts about the user (role, company, language preference) |
| `preference` | "I prefer X because Y" — a habit, a correction, a stylistic choice |
| `decision` | "Going with A over B because C" — a specific choice with rationale |
| `lesson` | Root cause found, workaround discovered, technical insight earned |
| `gotcha` | Sharp edge, surprising behavior, a thing to watch out for |
| `fact` | Durable info about people, projects, tools — anchor to `entity` when possible |

If two types fit, pick the one closest to *why the memory matters*. A
decision *also* implies a preference, but `decision` is more specific.

### `entity` — extract the anchor

Pick the single most important named thing in the content: a person,
project, tool, place. Use the exact full name, and say what it is in
`entity_type`. Example: "Alice Chen prefers TDD because…" →
`entity="Alice Chen", entity_type="person"`. A name Wenlan already knows
links; a new name is created and linked. If the content has no named anchor,
omit both.

When the name matches more than one entity, nothing is stored and the reply
lists them with their ids. Capture again with `entity_id` set to the one the
user means; when you cannot tell, ask the user, or capture without `entity`.

### Space inference

- cwd inside a repo → repo name (e.g. `~/Repos/wenlan/...` → `"wenlan"`).
- Outside configured or registered repo context → omit the client Space and
  let the daemon Default decide the write.
- Pass `space` only when scope is known. If uncertain, omit it or inspect the
  registered spaces first:

```bash
W="$(PATH="$PATH:$HOME/.wenlan/bin:$HOME/.local/bin:$HOME/AppData/Local/Programs/Wenlan/bin"; command -v wenlan || echo "$HOME/.wenlan/bin/wenlan")"
"$W" spaces list
```

### Multiple entities or relations

Ordinary captures stop after `capture`: pass the single most important named
anchor through `capture.entity` with its `entity_type`. Do not call
`create_entity` for ordinary captures. Never infer a
relation the user did not state.

Use the explicit KG tools only when the user explicitly states a durable relation:

1. Call `create_entity` for both named endpoints first and collect their stable
   ids. This is idempotent and may return an existing id.
2. Call `capture` with the complete relation statement and pass the primary
   entity name as `entity` so the memory resolves and links to it.
3. Call `create_relation` with `from_entity_id`, `to_entity_id`,
   `relation_type`, and the capture result's required `source_memory_id`.

For a durable named entity explicitly established by the user, `create_entity`
may also be used alone when its stable id is needed. Its `Entity <id> ready`
result does not imply that a new row was created.

## Save a page

1. Resolve the Space exactly as above.
2. New page: call `write_page` with a short noun-phrase `title`, the page as
   Markdown `content` written from this conversation, and `space` when it is
   non-empty. `source_memory_ids` are optional; pass them only when the page
   is built from memories you can name by id.
3. Updating a page the user named: confirm the exact title with `list_pages`
   for the Space (never fuzzy-match), call `read_page`, keep `page.version`
   and `page.source_memory_ids`, edit the current body, then call
   `write_page` with `page_id`, the edited `content`, `expected_version` set
   to that version, and the existing `source_memory_ids`.
4. A refusal saying the page moved means it changed after your read: read it
   again and redo the edit once. A refusal that the user wrote or edited the
   page, or a `gated` result, means it is protected: stop and tell the user it
   is waiting for their review, not that it was saved.
5. Report the page's title and the path or id the result returns.

## What to capture, what to skip, how to write it

The `capture` tool description is the single source for this policy: what to
store proactively, what never to store (tool output, agent operating rules,
transient state, world facts), one atomic idea per call, and declarative
wording. Follow it as written; do not keep a second copy here.

## When to use

- User explicitly says "remember this", "save that", "capture this".
- User asks to save something from this conversation as a page.
- User asks to keep an email, page, thread, or article you read elsewhere:
  `save_source`, as above.
- User states a durable preference / decision / correction proactively (no
  ask required — that's the floor, not the trigger).

## When NOT to use

- Hand-off requests (the person says 交接 or hand off) → `/handoff`; it writes the Brief, never memory.
- Pulling memories back out → use `/recall`.

If a capture the user expected is missing or the user explicitly asks why it
was rejected, call `list_rejections` to diagnose the quality gate. Do not list
rejections after successful ordinary captures.

## Read the capture receipt

The daemon does not resolve contradictions at capture time. The receipt
carries three signals worth acting on; everything else is informational.

### `gated: true` (write staged for human review)

The result opens with `Staged <id> for review. Not live yet.` This happens only
when the call carried `supersedes` and this agent's trust level is below full.
The memory it would replace keeps answering searches. Tell the user in one line
that the correction is waiting in the review queue (`/brief` shows the top
three; `$wenlan curate revisions` walks the full queue). Do not accept or dismiss the
staged revision from this skill: the gate exists because a person downgraded
this agent, so the decision is theirs.

### `near_duplicate: <id> (<similarity>)`

The daemon stored the memory anyway and names the closest existing one. If
the new capture restates that memory, capture again with
`supersedes=<id>` so the pair collapses with history preserved, or leave both
when they are genuinely distinct facts. Do not call `forget` on either without
the user's say-so.

### `Warnings:`

Schema-validation notes on `structured_fields`, and notes about the entity
(not linked because the name was new and had no `entity_type`, or could not
be created). Fix the fields and capture again only when a warning says a
field was dropped. Pass `entity_type` on later captures when a warning says
the name was new.

A receipt with none of these stored cleanly; report `Stored <id>` and move on.
