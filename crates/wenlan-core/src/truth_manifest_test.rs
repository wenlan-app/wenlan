// SPDX-License-Identifier: Apache-2.0
//! Teeth for the M5 reader manifest.
//!
//! The source-side positive control is deliberately **not** here. A test that
//! re-scans `crates/wenlan-server/src` for `.route(` would be a second, weaker
//! copy of `TrackedRouter`, which is the exact hand-copied-canonical-thing
//! pattern that produced three wrong route counts during Stage 0. `TrackedRouter`
//! already fails closed on both sides -- `route()` refuses an unclassified path,
//! `finish()` asserts set equality -- so building the router *is* the scan, and
//! it runs in `wenlan-server`'s own tests where the router lives.
//!
//! What is left for this file is what `TrackedRouter` cannot see: that the
//! committed inventory document still describes this table, and that the
//! classification columns obey their own rules.

use super::*;
use std::collections::BTreeSet;

/// The inventory document, compiled in so it cannot be edited out from under
/// the table without this test noticing.
const INVENTORY: &str = include_str!("../contracts/m5-reader-manifest-inventory.md");

fn clean(cell: &str) -> String {
    cell.replace(['*', '`'], "").trim().to_string()
}

/// Rows of the markdown table whose header starts with `header` and has `ncols`
/// columns. Stops at the first non-table line, so prose between tables is never
/// absorbed -- an earlier extraction keyed on line numbers and swallowed a
/// prose table's cells.
fn doc_table(header: &str, ncols: usize) -> Vec<Vec<String>> {
    let lines: Vec<&str> = INVENTORY.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        if !line.starts_with('|') {
            continue;
        }
        let cells: Vec<String> = line
            .trim()
            .trim_matches('|')
            .split('|')
            .map(clean)
            .collect();
        if cells.first().map(String::as_str) != Some(header) || cells.len() != ncols {
            continue;
        }
        let mut rows = Vec::new();
        let mut j = i + 1;
        // Skip the |---|---| separator.
        if lines
            .get(j)
            .is_some_and(|l| l.starts_with('|') && l.chars().all(|c| matches!(c, '|' | '-' | ' ')))
        {
            j += 1;
        }
        while let Some(line) = lines.get(j) {
            if !line.starts_with('|') {
                break;
            }
            let cells: Vec<String> = line
                .trim()
                .trim_matches('|')
                .split('|')
                .map(clean)
                .collect();
            if cells.len() != ncols {
                break;
            }
            rows.push(cells);
            j += 1;
        }
        return rows;
    }
    panic!("inventory table with header {header:?} and {ncols} columns not found");
}

fn method_name(m: ReaderMethod) -> &'static str {
    match m {
        ReaderMethod::Get => "GET",
        ReaderMethod::Post => "POST",
        ReaderMethod::Put => "PUT",
        ReaderMethod::Delete => "DELETE",
        ReaderMethod::Patch => "PATCH",
    }
}

fn builder_name(b: Builder) -> &'static str {
    match b {
        Builder::Main => "main",
        Builder::Repair => "repair",
        Builder::MainAndRepair => "main + repair",
    }
}

fn bearing_name(p: PageBearing) -> &'static str {
    match p {
        PageBearing::Yes => "yes",
        PageBearing::No => "no",
    }
}

fn class_name(c: TruthClass) -> &'static str {
    match c {
        TruthClass::Automatic => "automatic",
        TruthClass::NotApplicable => "not_applicable",
    }
}

fn shape_name(s: MarkerShape) -> &'static str {
    match s {
        MarkerShape::None => "none",
        MarkerShape::Collection => "collection",
        MarkerShape::NamedPage => "named_page",
        MarkerShape::CollectionAndNamedPage => "collection + named_page",
    }
}

/// Positive control, document side: the table and the committed inventory must
/// describe the same set, cell for cell. Extra and missing both fail.
///
/// Weakening this (comparing counts, or only one direction) lets the document
/// rot into a snapshot while the table moves, which is what it exists to prevent.
#[test]
fn http_table_equals_inventory_document() {
    let doc: BTreeSet<Vec<String>> = doc_table("Method", 8).into_iter().collect();
    let table: BTreeSet<Vec<String>> = HTTP_READERS
        .iter()
        .map(|r| {
            vec![
                method_name(r.method).to_string(),
                r.path.to_string(),
                builder_name(r.builder).to_string(),
                bearing_name(r.page_bearing).to_string(),
                class_name(r.class).to_string(),
                shape_name(r.marker_shape).to_string(),
                r.adapter.to_string(),
                r.evidence.to_string(),
            ]
        })
        .collect();

    let only_doc: Vec<_> = doc.difference(&table).collect();
    let only_table: Vec<_> = table.difference(&doc).collect();
    assert!(
        only_doc.is_empty() && only_table.is_empty(),
        "HTTP manifest drifted from the inventory document.\n\
         only in document: {only_doc:#?}\nonly in table: {only_table:#?}"
    );
}

#[test]
fn mcp_table_equals_inventory_document() {
    let doc: BTreeSet<Vec<String>> = doc_table("Tool", 5).into_iter().collect();
    let table: BTreeSet<Vec<String>> = MCP_READERS
        .iter()
        .map(|r| {
            vec![
                r.tool.to_string(),
                bearing_name(r.page_bearing).to_string(),
                class_name(r.class).to_string(),
                shape_name(r.marker_shape).to_string(),
                r.adapter.to_string(),
            ]
        })
        .collect();
    assert_eq!(
        doc, table,
        "MCP manifest drifted from the inventory document"
    );
}

#[test]
fn cli_table_equals_inventory_document() {
    let doc: BTreeSet<Vec<String>> = doc_table("Subcommand", 5).into_iter().collect();
    let table: BTreeSet<Vec<String>> = CLI_READERS
        .iter()
        .map(|r| {
            vec![
                r.subcommand.to_string(),
                bearing_name(r.page_bearing).to_string(),
                class_name(r.class).to_string(),
                shape_name(r.marker_shape).to_string(),
                r.adapter.to_string(),
            ]
        })
        .collect();
    assert_eq!(
        doc, table,
        "CLI manifest drifted from the inventory document"
    );
}

/// The counts the binding spec states, asserted rather than trusted. Three
/// earlier enumerations were wrong; a bare count is the cheapest thing that
/// catches a bulk edit.
#[test]
fn manifest_counts_match_the_spec() {
    // 167, not the 162 the Stage 0 document was generated with: PR #399 added
    // the three `/api/spaces/default` routes and PR #407 added POST/PATCH
    // `/api/brief`. The outbox PR added GET `/api/outbox/status` and POST
    // `/api/outbox/drain`. The router coverage assertion caught every drift. Then
    // 165 after the dead recent-relations, entity-suggestions and community
    // proposal/page-assignment routes were deleted (KG review 2026-08-16). Then
    // 162 after the uncalled GET `/api/ping` and the redundant GET/PUT
    // `/api/config/skip-apps` pair were deleted (audit 2026-08-22), then 164
    // after the entity merge/alias surface added POST
    // `/api/memory/entities/{id}/merge` and POST
    // `/api/memory/entities/{id}/aliases` (2026-08-22). Then 166 after GET
    // `/api/ambient/status` and POST `/api/ambient/sweep` were added
    // (force-sweep + status surface for the ambient scheduler). Then 170 after
    // the four `/api/pages/drafts` editor routes were wired (audit server#0).
    // Then 173 after #708 added POST `/api/memory/entities/query`, `/archive`
    // and `/restore` (detected-entities index). Then 175 after the import
    // batch-status lane added GET `/api/import/batches/active` and GET
    // `/api/import/batches/{batch_id}/status`. Then 178 after the activity
    // status lane added GET `/api/activity` (counts-only, not page-bearing).
    // Then 177 after the debug pipeline diagnostic route was removed
    // (Diagnostics migrated to `/api/activity`).
    // The public webpage preview adds one main-only, non-page-bearing route.
    // Then 201 after PUT `/api/pages/{id}/review-required` (the page review
    // lock; a flag receipt, not page-bearing).
    // POST `/api/agents` (register a connected tool) adds another.
    // Then 207 after the agent-session routes: POST `/api/sessions`, GET
    // `/api/sessions/{id}`, and GET `/api/pages/{id}/sessions`. Then 215
    // after both those and the three code basis routes landed together.
    // Then 217 after PATCH `/api/sources/{id}` (sync or import-once switch).
    // Then 220 after the three steep-on-demand routes, and 223 after the
    // three steep new-page routes. Then 224 after POST `/api/pages/lock-edited`
    // (lock my pages backfill; a count receipt, not page-bearing). Then 229
    // after the five routes of a Space bound to a repository, and 230 after
    // the route suggesting which repository to bind, and 231 after the route
    // taking fixes to the repository's own docs, and 233 after the two
    // routes setting up a daily update on GitHub. Then 234 after POST
    // `/api/attachments` (copies a media file into the pages folder), 235
    // after POST `/api/knowledge/path` (asks to move the pages folder), and
    // 242 after the seven routes for the person's own vault notes (the AI
    // changes setting and proposals the person accepts). Then 243 after
    // POST `/api/steep/new/organize` (organize a new-page claim's sources; a
    // count receipt, not page-bearing), and 244 after POST
    // `/api/steep/new/links` (a claim's fresh link titles; not page-bearing),
    // and 245 after POST `/api/steep/new/tasks` (a claim's organize tasks for
    // its helper; memory text, not page-bearing). Then 246 after POST
    // `/api/pages/{id}/restore` (puts an archived page back; names one page).
    // Then 249 after the three palace layout routes (GET/PUT
    // `/api/palace/layout`, POST `/api/palace/layout/revert`; positions and
    // the person's own labels, not page-bearing). Then 255 after the six
    // `/api/pages/{id}/sentences` routes (who wrote each sentence, sentence
    // proposals, the person's flag, one-sentence recheck; the flag is a
    // receipt, not page-bearing). Then 254 after POST `/api/pages/lock-edited`
    // was removed with "Lock pages I've written". Then 256 after POST
    // `/api/check` and `/api/check/context` (the in-chat check; cited page
    // titles). Then 257 after GET `/api/pages/{id}/original` (where a page
    // kept from an imported chat's artifact came from; provenance, not
    // page-bearing). Then 258 after GET `/api/attachments/resolve` (where an
    // `![[embed]]` file is; a path receipt, not page-bearing). Then 259 after
    // POST `/api/pages/{id}/sentences/revert` (the person's Undo of one AI
    // write; a receipt, not page-bearing). Then 263 after the four things
    // routes: GET `/api/things`, GET and PATCH `/api/things/{id}`, POST
    // `/api/sessions/{id}/things/move` (only the GET of one thing lists page
    // titles). Then 264 after GET `/api/things/{id}/map` (a thing's points;
    // map labels and conversation ids, not page-bearing). Then 265 after POST
    // `/api/sessions/{id}/saved-in` (a thing title for the saved-in line),
    // 266 after POST `/api/things/{id}/map/ops` (changes the map, returns it).
    // Then 268 after GET `/api/conversations/search` and GET
    // `/api/sessions/{id}/lines` (transcript sentences, not page-bearing).
    // Then 269 after POST `/api/things/{id}/hide` (takes a thing off home,
    // returns its summary). Then 270 after POST
    // `/api/memory/relations/preserve` (preserves a source-backed existing
    // relation through the MCP write path). Then 272 after POST
    // `/api/things/{id}/merge` and `/api/things/{id}/keep-apart` (the person
    // answers a merge proposal). Then 273 after POST
    // `/api/things/{id}/dream/undo` (takes a night's points back, returns the
    // thing's summary). Then 278 after local Zotero collection/document/PDF
    // routes and atomic document-tag patch; read_source makes 46 MCP tools.
    // Then 279 after GET `/api/things/points` (night points for the big map).
    // Then 281 after POST `/api/things/points/connect` and `/connect/undo`
    // (one-time old night-point links; counts only).
    // Research adds 22 exact HTTP routes (19 source/run/decision readers and
    // receipts, plus three Page-bearing version-export routes) and five MCP
    // tools. Declaration/handler inventory tests independently check the set.
    // Then 310 after the seven `/api/themes` routes (custom app themes; local
    // appearance settings, no memory or page content) and 52 tools with `theme`.
    // Then 311 after GET `/api/memories/{source_id}/said` (the transcript
    // lines one memory came from; not page-bearing).
    // Then 312 after POST `/api/things/nights/undo` (takes back every night
    // since a time; two counts only).
    // Then 313 after POST `/api/memory/restore/{source_id}` (brings a
    // forgotten memory back; two flags only).
    // Then 314 after POST `/api/spaces/{name}/shared/sync` (one sync pass of
    // a shared Space's folder; counts only).
    // Then 315 after GET `/api/spaces/{name}/shared` (how a Space is shared
    // and its last sync pass; no page text).
    // Then 321 after the rest of sharing: DELETE `/api/spaces/{name}/shared`,
    // POST `/api/pages/{id}/shared/sync`, GET and DELETE
    // `/api/pages/{id}/shared`, GET `/api/shared` and POST
    // `/api/shared/folder` (receipts, names and counts; no page text).
    // Then 323 after GET `/api/trust/scan` (the nightly trust scan report;
    // page titles and excerpts) and POST `/api/pages/{id}/citations/requeue`
    // (a receipt), and 324 after POST `/api/originals` (keeps a session's HTML
    // as its own page; returns its id and title only) and 53 tools with
    // `keep_original`.
    // Then 325 after POST `/api/things/{id}/tidy/{memory_id}/undo` (takes
    // back one tidy of a night; the thing's summary only).
    // Then 328 after GET/POST `/api/things/old-pass` and POST `/undo` (the
    // one-time pass over old memories; a time and counts only).
    // Then 332 after GET/POST/DELETE `/api/linked-vaults` and POST
    // `/api/linked-vaults/ai-edits` (Obsidian vaults linked into the Wiki;
    // folder paths and a count only).
    // Then 333 after POST `/api/pages/{id}/space` (moves one page into a
    // Space; its Space and source positions only) and 54 tools with
    // `set_page_space`.
    // Then 334 after POST `/api/pages/{id}/restore-version` (puts an earlier
    // version of one page back as a new version) and 55 tools with
    // `restore_page_version`.
    // Then 336 after GET `/api/steep/new/set-aside` (the groups Automatic set
    // aside; item titles, not page-bearing) and POST
    // `/api/steep/new/set-aside/release` (gives them back; a count).
    // Then 337 after GET `/api/brief/plain` (a Space's Brief in plain
    // lines, rewritten from Brief text; not page-bearing).
    // Then 344 after the seven `/api/team` routes (the team server's member
    // list, keys shown once, hosting a Space and joining one; no page text).
    // Then 347 after GET/POST `/api/import/ai-memory` and POST `/undo`
    // (following AI tools' memory; a time and counts only), and 348 after
    // PUT `/api/team` (names the team; its id and name only). Then 352
    // after starting and stopping a team here and keeping or forgetting a
    // team joined (statuses and receipts only).
    // Then 355 after POST `/api/library/shared/sync`, GET and DELETE
    // `/api/library/shared` (the whole library shared between one person's
    // own computers; receipts, names and counts, no page text).
    // Then 356 after POST `/api/library/shared/main` (which computer of the
    // library is the main one; names and a status, no page text).
    // Then 362 after the six page look routes (GET/PUT/DELETE
    // `/api/pages/{id}/look`, POST `/look/restore` and `/look/error`, and GET
    // `/look/data`, the only page-bearing one), 57 tools with `read_page_look`
    // and `set_page_look`, then `read_space_rules` and the structured-only
    // `report_space_rule_use` as the 58th and 59th tools.
    // Then 363 after GET `/api/team/firewall` (whether Windows Firewall lets
    // teammates in; a status, no page text).
    // Then 364 after GET `/api/sources/{id}/unreadable-files` (paths and a
    // skip reason only).
    // Then 365 after GET `/api/team/membership` (the teams this computer
    // joined: addresses, names and ownership; no key, no page text).
    // Then 377 after the twelve `/api/skills/*` routes (refresh, approved
    // rules, per-Space suggestions and person actions, existing-skill
    // suggestions and actions, and Space-filtered borrowing records).
    // Then 378 after GET `/api/skills/delivery` (how the rules reach each AI
    // tool: names, file paths, states and a count; no rule or page text).
    // Then 386 after the eight `/api/skills/registry/*` routes (search,
    // preview, the held skills, the scan of this computer, and the three
    // person-only changes: other people's SKILL.md folders, no page text).
    // Then 387 after saving and removing a rule the person asked for
    // (UX-SKILL-14): two receipts, with no page text.
    // Then 388 after POST `/api/person/browser-pass` (a one-time pass for
    // `wenlan open`; never the person key, no page text).
    // Personal adoption, settings, checkout and skill routes, and project review/opt-in.
    // Then 411 after the four hosted team sign-in routes (POST
    // `/api/team/invites`, `/api/team/members/{id}/invite`, `/approve` and
    // `/compromised`): invite and account changes, no page text.
    // Then 415 after a member's AI tools: the owner's list and removal
    // (`/api/team/members/{id}/keys`) and this person's own on the teams
    // they joined (`/api/team/my-tools`). Names and dates, never a key.
    // Then 416 after POST `/api/handoff` (the canonical Brief write contract).
    // Then 417 after POST `/api/rules/setup/review/preview` (personal command
    // and subagent review preview; no page text). GET setup status adds one.
    // Then 419 after POST `/api/team/library/terminal` (the person-key-gated
    // team publication review, which echoes the supplied draft).
    // The personal review queue and release-notice dismissal bring this to 421.
    // Sharing items with every tool and its preview bring it to 423.
    // POST `/api/pages/{id}/code-basis/lines` (the cited code lines then and
    // now, no note prose) brings it to 424.
    // Personal-rule plans and history add seven local routes, and moving
    // existing page rules adds a preview and a dismissal. Listing and
    // deciding tool-file team edits add two more. The person-key-gated
    // team-library draft and Spaces reads (host shares from the app) bring it to 437;
    // a member's joined-team library and page reads bring it to 439.
    // The team host's own Rules review (list, propose, decide) brings it to 442.
    // The read-only list of the rules every tool gets brings it to 443.
    // Listing and reading the person's held skills brings it to 445.
    // A web app's rule and skill suggestions bring it to 446.
    // Where the owner sent a personal page on its team brings it to 447.
    // One tool using the shared rules again (preview, apply) brings it to 449.
    // The AI tool's list of waiting page-move offers and its relayed answer
    // (UX-CHAT-17) bring it to 451. The same pair for a skill an AI tool
    // proposed (UX-CHAT-20) brings it to 453. Showing and taking an adopted
    // skill's new version (UX-SKILL-41) bring it to 455. GET
    // `/api/fs/folder-check` (whether a typed path is a folder; person only,
    // no page text) brings it to 456, and `/api/person/here`
    // (whether a tab counts as the person) to 457. Undo of a skill update
    // Wenlan took by itself (UX-SKILL-43) brings it to 458. The five
    // person-key Remote Link status, reload, stop, test and notice routes bring it to 463.
    // The team owner's shared Rules read, share and take back bring it to 466.
    // The team Rules a teammate's computer received bring it to 467, and
    // its switch for one team's Everywhere rules to 468.
    // The skill-removal preflight reader brings it to 469. The list of rule
    // changes Wenlan made by itself and Undo of one (UX-SKILL-51) bring it
    // to 471. A teammate's offer to a team's Rules and taking one back bring
    // it to 473. The team owner's shared skills read, share and stop bring
    // it to 476. A teammate's skill offer, taking one back and the owner's
    // decision on one bring it to 479. Undo of what following brought in from one AI
    // tool, and following that tool again (UX-MEM-9; counts only), bring it to 481.
    // The owner making a member an admin, or an ordinary member again, brings it to 482.
    // Three personal skill share/Undo/dismiss receipts and one Bring in rule Undo
    // bring it to 486. Asking whether this surface is the one to tell the person
    // that following brought something in (UX-MEM-9; a count and tool names)
    // brings it to 487. Locking and unlocking a team rule bring it to 489. An AI tool and a web app
    // taking back their own waiting skill suggestions bring it to 491. AI-tool
    // rule review waiting and answer bring it to 493. A conversation reading the
    // tools' notes adds two (UX-MEM-14), one checking pages two more (UX-HAND-9).
    // UX-TEAM-1 adds the question and its answer.
    assert_eq!(
        HTTP_READERS.len(),
        540, // +2: what the person was not told yet; +1: Undo of an AI tool's own rule or skill change; +4: the person's About you page; +4: a material card's original files; +2: the person's own order of the sidebar; +4: the Wenlan account; +3: the library on GitHub; +3: connecting a folder to GitHub; +4: the person's GitHub sign-in (state only); +2: a conversation checking pages; +2: a conversation reading the tools' notes; +1: the pages that need a look, by title; +3 Fix now, what it came from, and its Undo; +2: renaming and deleting a folder; memory source readers; sorting a project into topics; +3 the web app's files as bytes
        "registered (method, path, handler) triples"
    );
    // 61 tools with the read-only `list_skills` and `search_skills`; 63
    // with `add_rule` and `remove_rule`, 64 with `save_skill`, and 65 with
    // the canonical `handoff` Brief writer, 67 with personal rule read and propose,
    // and 68 with `read_skill`; 70 with `ask_to_sync_rules` and the card's
    // `answer_rule_plan`; 71 with `offer_team_rule_change`; 72 with
    // `offer_team_skill_change`; 74 with `ai_memory` and `decide_held_memory`; 75 with `withdraw_skill`;
    // 78 with `rename_folder` and `delete_folder`; 79 with `page_files`;
    // 80 with the card's `card_click`; 81 with `about_you`; 82 with its `card_undo`;
    // 83 with `show_changes`, listed only in the Claude app.
    // 84 with `ask_to_change_team`.
    assert_eq!(MCP_READERS.len(), 84, "#[tool( declarations");
    // No hand-bumped CLI count here: `wenlan-cli`'s
    // `catalog_tests::truth_manifest_cli_rows_match_clap_subcommands` derives
    // the expected set from clap's `Commands` enum, which this crate cannot see.

    let entries: Vec<_> = runtime_entries().collect();
    assert_eq!(
        entries.len(),
        552, // +2: what the person was not told yet; +1: Undo of an AI tool's own rule or skill change; +4: the person's About you page; +4: a material card's original files; +2: the person's own order of the sidebar; +4: the Wenlan account; +3: the library on GitHub; +3: connecting a folder to GitHub; +4: the person's GitHub sign-in (state only); +2: a conversation checking pages; +2: a conversation reading the tools' notes; +1: the pages that need a look, by title; +3 Fix now, what it came from, and its Undo; +2: renaming and deleting a folder; memory source readers; sorting a project into topics
        "(builder, method, path) runtime entries"
    );
    assert_eq!(
        entries
            .iter()
            .filter(|(b, _, _)| *b == Builder::Main)
            .count(),
        535, // +2: what the person was not told yet; +1: Undo of an AI tool's own rule or skill change; +4: the person's About you page; +4: a material card's original files; +2: the person's own order of the sidebar; +4: the Wenlan account; +3: the library on GitHub; +3: connecting a folder to GitHub; +4: the person's GitHub sign-in; +2: a conversation checking pages; +2: a conversation reading the tools' notes; +1: the pages that need a look, by title; +1: the person asks their Claude Code to fix one stretch of a page; +2: renaming and deleting a folder; +3: files as bytes for the web app; +1: who may use the hosted team-library Spaces; +1: sort a project into topics; +1: whole-memory reader; +2: AI-tool rule review waiting and answer; +2: an AI tool and a web app taking back their own waiting skill suggestions;  +2: locking and unlocking a team rule; +1: asking to be the surface that tells what following brought in; +4: three personal skill share receipts and one Bring in rule Undo; +1: the owner makes a member an admin of the team; +2: undo one AI tool's memories and follow it again; +3: a teammate's skill offer, taking one back and the owner's decision; +3: the team owner's shared skills read, share and stop; +2: a teammate's offer to a team's Rules and taking one back; +2: the changes Wenlan made by itself and Undo of one (UX-SKILL-51); +1: skill removal preflight; +1: one team's Everywhere rules switched on this computer; +1: the team Rules a teammate's computer received; +3: the team owner's shared Rules read, share and take back; +1: undo of a skill update Wenlan took by itself (UX-SKILL-43); +1: whether a tab counts as the person; +1: the person's folder check; +2 a skill's new version shown and taken; +2: team-library draft and Spaces reads; +2: joined-team library and page reads; +3: team host Rules review; +1: rules every tool gets; +2: held skills list and read; +1: web app suggestions; +1: where a page was sent; +2: one tool using the shared rules again; +2: AI-tool waiting offers and answer; +2: AI-tool waiting skills and answer; +2: a skill's new version shown and taken; +5: Remote Link status, reload, stop, test and notice
        "main builder entries"
    );
    assert_eq!(
        entries
            .iter()
            .filter(|(b, _, _)| *b == Builder::Repair)
            .count(),
        17,
        "repair builder entries"
    );

    let bearing = HTTP_READERS
        .iter()
        .filter(|r| r.page_bearing == PageBearing::Yes)
        .count();
    // +2: the in-chat check (two routes). +1: GET `/api/things/{id}` (the
    // titles of its conversations' pages). +1: GET `/api/trust/scan`. +1:
    // POST `/api/pages/{id}/space` (names the page it moves).
    // +7: skill candidate/rule readers and existing-skill suggestions (the
    // rules, Space suggestions, suggestion list and its three actions, plus
    // GET `/api/skills/record`).
    // +1: POST `/api/pages/{id}/restore-version`. +1: GET `/api/pages/{id}/look/data`.
    // +1: POST `/api/team/library/terminal`. +3: the page rule preview, the
    // plan lookup and the review queue that can carry that preview.
    // +1: GET `/api/team/library/draft` (the personal page text under review).
    // +2: a member's joined-team library (page titles) and page reads.
    // +1: POST `/api/team/rules/proposals` (the proposed Rules text).
    // +1: GET `/api/team/rules/shared` (the approved Rules text).
    // +1: GET `/api/team/rules/received` (the received Rules text).
    // +1: POST `/api/team/rules/offer` (an out-of-date offer carries the
    // received Rules text).
    // +1: POST `/api/pages/{id}/fix` (the rewritten stretch of one page).
    // +1: GET `/api/pages/odd` (page titles).
    // +1: POST `/api/steep/sentences/next` (one page's sentences).
    // +1: GET `/api/pages/{id}/files` (other pages that use the same original).
    // +1: GET `/api/changes/untold` (titles and changed sentences of pages).
    // +2: POST `/api/pages/{id}/fix/source` and its undo (titles of a page's sources).
    // +3: a page's waiting change by id, their list and the refinement queue
    // (page titles and bodies).
    assert_eq!(bearing, 132, "page-bearing HTTP routes");
}

#[test]
fn brief_routes_have_explicit_truth_shapes() {
    let post = HTTP_READERS
        .iter()
        .find(|row| row.method == ReaderMethod::Post && row.path == "/api/brief")
        .expect("POST /api/brief manifest row");
    assert_eq!(post.page_bearing, PageBearing::Yes);
    assert_eq!(post.class, TruthClass::Automatic);
    assert_eq!(post.marker_shape, MarkerShape::None);

    let patch = HTTP_READERS
        .iter()
        .find(|row| row.method == ReaderMethod::Patch && row.path == "/api/brief")
        .expect("PATCH /api/brief manifest row");
    assert_eq!(patch.page_bearing, PageBearing::No);
    assert_eq!(patch.class, TruthClass::NotApplicable);
    assert_eq!(patch.marker_shape, MarkerShape::None);
}

#[test]
fn skill_rules_readers_are_page_bearing_without_page_markers() {
    for path in ["/api/skills/rules", "/api/skills/spaces/suggestions"] {
        let row = HTTP_READERS
            .iter()
            .find(|row| row.method == ReaderMethod::Get && row.path == path)
            .unwrap_or_else(|| panic!("GET {path} manifest row"));
        assert_eq!(row.page_bearing, PageBearing::Yes, "GET {path}");
        assert_eq!(row.class, TruthClass::Automatic, "GET {path}");
        assert_eq!(row.marker_shape, MarkerShape::None, "GET {path}");
    }
}

/// No runtime identity may be registered twice. `(method, path)` alone collides
/// legitimately across builders, so this keys on the full triple -- if this ever
/// fails, `http_reader` would be resolving a route to an arbitrary one of two
/// classifications.
#[test]
fn runtime_entries_are_unique() {
    let mut seen = BTreeSet::new();
    for entry in runtime_entries() {
        assert!(seen.insert(entry), "duplicate runtime entry: {entry:?}");
    }
}

/// Teeth 6: `explicit` is a per-call signal and never a route property.
///
/// The enum has no `Explicit` variant, so the interesting half is the pairing:
/// a page-bearing reader is `automatic` (something must gate it) and a
/// non-page-bearing one is `not_applicable` (there is nothing to gate). A row
/// that says "carries prose" and "needs no adapter" is a contradiction.
#[test]
fn class_agrees_with_page_bearing_on_every_surface() {
    for r in HTTP_READERS {
        let expected = match r.page_bearing {
            PageBearing::Yes => TruthClass::Automatic,
            PageBearing::No => TruthClass::NotApplicable,
        };
        assert_eq!(
            r.class,
            expected,
            "{} {} class disagrees with page_bearing",
            method_name(r.method),
            r.path
        );
    }
    for r in MCP_READERS {
        let expected = match r.page_bearing {
            PageBearing::Yes => TruthClass::Automatic,
            PageBearing::No => TruthClass::NotApplicable,
        };
        assert_eq!(r.class, expected, "mcp {} class disagrees", r.tool);
    }
    for r in CLI_READERS {
        let expected = match r.page_bearing {
            PageBearing::Yes => TruthClass::Automatic,
            PageBearing::No => TruthClass::NotApplicable,
        };
        assert_eq!(r.class, expected, "cli {} class disagrees", r.subcommand);
    }
}

/// A reader that carries no page prose has nothing to gate, so it must not
/// carry a marker shape either. The converse is not asserted: a page-bearing
/// route is `none` by default and that is the fail-closed direction.
#[test]
fn only_page_bearing_readers_carry_a_marker_shape() {
    for r in HTTP_READERS {
        if r.page_bearing == PageBearing::No {
            assert_eq!(
                r.marker_shape,
                MarkerShape::None,
                "{} {} is not page-bearing but carries a marker shape",
                method_name(r.method),
                r.path
            );
        }
    }
}

/// Teeth 7: the marker-shape allowlist is fail-closed.
///
/// Every route not named here must be `none`. Adding a route cannot grant it a
/// shape by accident -- the new row defaults to `none` and this test keeps it
/// there until someone edits this list on purpose.
#[test]
fn marker_shape_allowlist_is_fail_closed() {
    // `/api/pages/recent` and `/api/pages/recent-changes` were `collection`
    // until PR-C and are deliberately not any more. `Collection` is documented
    // as being only for item types that can carry a page identity *and* both
    // axes, never prose -- and `RecentActivityItem` carries a prose `snippet`
    // with no axes at all, `PageChange` a bare title. The shape promised a
    // carve-out their wire types cannot honour, which is a trap rather than a
    // leak: the adapters are Full-only, so nothing over-exposed, but the next
    // person to "fix" them to honour the promise would reduce a page into a
    // struct with nowhere to put the axes. `none` is the honest shape until
    // those types grow them.
    //
    // `GET /api/pages/{id}/map` left `NAMED_PAGE` for the same reason in the
    // ceremony PR: `PageMapNode`/`PageMapEdge` carry a bare `label` and neither
    // axis, and hiding a page inside a map is a graph transformation (incident
    // edges are keyed by node ids) rather than a filter. `none` refuses; it does
    // not downgrade.
    const COLLECTION: &[(ReaderMethod, &str)] = &[
        (ReaderMethod::Get, "/api/pages"),
        (ReaderMethod::Post, "/api/pages/search"),
    ];
    const NAMED_PAGE: &[(ReaderMethod, &str)] = &[
        (ReaderMethod::Get, "/api/pages/{id}"),
        (ReaderMethod::Get, "/api/pages/{id}/links"),
        (ReaderMethod::Get, "/api/pages/{id}/revisions"),
        (ReaderMethod::Get, "/api/pages/{id}/sources"),
        // Restore names the archived page it puts back. A person restoring a
        // page they browsed to with the explicit marker may restore one an
        // automatic reader cannot see; the response is title metadata only,
        // and the projection still takes the automatic `page_write_permit`.
        (ReaderMethod::Post, "/api/pages/{id}/restore"),
        // Moving a page into a Space names that one page; the receipt is its
        // Space and source positions, never source text or Space names.
        (ReaderMethod::Post, "/api/pages/{id}/space"),
        // Restoring an earlier version reads that page's history, so it takes
        // the same named-page truth filter as its revisions.
        (ReaderMethod::Post, "/api/pages/{id}/restore-version"),
        // Fix now reads and rewrites one stretch of one named page.
        (ReaderMethod::Post, "/api/pages/{id}/fix"),
        (ReaderMethod::Post, "/api/pages/{id}/fix/source"),
        (ReaderMethod::Post, "/api/pages/{id}/fix/source/undo"),
    ];

    for r in HTTP_READERS {
        let key = (r.method, r.path);
        let expected = if COLLECTION.contains(&key) {
            MarkerShape::Collection
        } else if NAMED_PAGE.contains(&key) {
            MarkerShape::NamedPage
        } else {
            MarkerShape::None
        };
        assert_eq!(
            r.marker_shape,
            expected,
            "{} {} marker shape is not fail-closed",
            method_name(r.method),
            r.path
        );
    }

    assert_eq!(
        HTTP_READERS
            .iter()
            .filter(|r| r.marker_shape == MarkerShape::Collection)
            .count(),
        2
    );
    assert_eq!(
        HTTP_READERS
            .iter()
            .filter(|r| r.marker_shape == MarkerShape::NamedPage)
            .count(),
        11 // main and repair each have a distinct page-detail adapter; +1 restore, +1 space move; +1 restore-version; +1 fix
    );
    assert_eq!(
        HTTP_READERS
            .iter()
            .filter(|r| r.marker_shape == MarkerShape::None)
            .count(),
        527 // +2: what the person was not told yet, and the mark of it; +1: Undo of an AI tool's own rule or skill change; +4: the person's About you page; +4: a material card's original files (titles, paths and states, no prose); +2: the person's own order of the sidebar; +4: the Wenlan account; +3: the library on GitHub; +3: connecting a folder to GitHub; +4: the person's GitHub sign-in (state only); +2: a conversation checking pages; +2: a conversation reading the tools' notes; +2: renaming and deleting a folder; +1: sort a project into topics (counts only); +1: whole-memory reader; +2: AI-tool rule review waiting and answer; +2: an AI tool and a web app taking back their own waiting skill suggestions;  +2: locking and unlocking a team rule; +1: asking to be the surface that tells what following brought in (a count and tool names); +4: three personal skill share receipts and one Bring in rule Undo, which carry no page markers; +1: the owner makes a member an admin of the team; +2: undo one AI tool's memories and follow it again (counts only); +3: a teammate's skill offer, taking one back and the owner's decision; +3: the team owner's shared skills read, share and stop; +2: a teammate's offer to a team's Rules and taking one back; +2: the changes Wenlan made by itself and Undo of one (UX-SKILL-51); +1: skill removal preflight; +1: one team's Everywhere rules switched on this computer; +1: the team Rules a teammate's computer received; +3: the team owner's shared Rules read, share and take back; +1: undo of a skill update Wenlan took by itself (UX-SKILL-43); +1 whether a tab counts as the person (a yes or no); +1 the person's folder check. The two page rule move routes and the two shared-edit routes also have no page markers; +2 team-library draft and Spaces reads; +2 joined-team reads; +3 team host Rules review; +1 rules every tool gets; +2 held skills list and read; +1 web app rule and skill suggestions; +1 where a page was sent; +2 one tool using the shared rules again; +2 AI-tool waiting offers and answer; +2 AI-tool waiting skills and answer; +2 a skill's new version shown and taken; +5 Remote Link status, reload, stop, test and notice.
    );
}

/// The shapes D3 excludes unconditionally. A marker must never do anything at
/// automatic context, search, or an export -- these are the routes whose whole
/// purpose is feeding an agent without a human in the loop.
#[test]
fn context_search_and_exports_refuse_every_marker() {
    for path in [
        "/api/context",
        "/api/brief",
        "/api/search",
        "/api/memory/search",
        "/api/pages/export",
        "/api/pages/{id}/export",
    ] {
        let rows: Vec<_> = HTTP_READERS.iter().filter(|r| r.path == path).collect();
        assert!(!rows.is_empty(), "{path} is not in the manifest at all");
        for r in rows {
            assert_eq!(
                r.marker_shape,
                MarkerShape::None,
                "{} {} must refuse a marker",
                method_name(r.method),
                r.path
            );
        }
    }
}

/// Teeth 12: `collection` is conditional on the item type carrying a page
/// identity **and** both truth axes. `OrphanLink { label, count }` carries
/// neither, so the route stays `none` -- it was on the allowlist for one draft.
#[test]
fn orphan_links_is_not_a_collection() {
    let row = HTTP_READERS
        .iter()
        .find(|r| r.path == "/api/pages/orphan-links")
        .expect("orphan-links must be in the manifest");
    assert_eq!(
        row.marker_shape,
        MarkerShape::None,
        "OrphanLink carries no page id and no axes, so it cannot receive a collection grant"
    );
}

/// MCP has no human gesture behind it -- the agent is the caller -- so no tool
/// may carry a shape. This is the hard half of the per-surface rule; the
/// transmission half is tested on the MCP surface itself.
#[test]
fn no_mcp_tool_carries_a_marker_shape() {
    for r in MCP_READERS {
        assert_eq!(
            r.marker_shape,
            MarkerShape::None,
            "mcp tool {} must not carry a marker shape",
            r.tool
        );
    }
}

/// `wenlan pages` is the only compound shape, and it is compound because one
/// subcommand both lists and opens. Pinning it here means a second compound row
/// has to be argued for rather than copied.
#[test]
fn wenlan_pages_is_the_only_compound_cli_shape() {
    let compound: Vec<_> = CLI_READERS
        .iter()
        .filter(|r| r.marker_shape == MarkerShape::CollectionAndNamedPage)
        .map(|r| r.subcommand)
        .collect();
    assert_eq!(compound, vec!["wenlan pages"]);
}

/// The adapter column is an enforcement address, not a note. A cell that does
/// not look like a function name (the `move` a closure produced, an empty cell
/// on a page-bearing row) is the drift this catches; resolving it to a real
/// symbol is teeth 4, which needs the language server and lands with the
/// adapters themselves.
#[test]
fn page_bearing_rows_carry_an_adapter_address() {
    for r in HTTP_READERS {
        match r.page_bearing {
            PageBearing::Yes => {
                assert!(
                    !r.adapter.is_empty() && r.adapter != "—" && r.adapter != "move",
                    "{} {} is page-bearing but its adapter cell is {:?}",
                    method_name(r.method),
                    r.path,
                    r.adapter
                );
                assert!(
                    r.adapter
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == ':'),
                    "{} {} adapter {:?} is not a symbol",
                    method_name(r.method),
                    r.path,
                    r.adapter
                );
            }
            PageBearing::No => {}
        }
        assert!(
            !r.evidence.is_empty(),
            "{} {} carries no evidence for its classification",
            method_name(r.method),
            r.path
        );
    }
}

/// A `MainAndRepair` call site answers for both builders; a `Main` one does not
/// answer for `repair`. Getting this backwards would make the drift assert in
/// `finish_restricted` vacuous.
#[test]
fn builder_membership_is_exact() {
    assert!(Builder::Main.installs_into(Builder::Main));
    assert!(!Builder::Main.installs_into(Builder::Repair));
    assert!(Builder::Repair.installs_into(Builder::Repair));
    assert!(!Builder::Repair.installs_into(Builder::Main));
    assert!(Builder::MainAndRepair.installs_into(Builder::Main));
    assert!(Builder::MainAndRepair.installs_into(Builder::Repair));

    // These handlers are installed in both main and repair routers.
    let both: BTreeSet<(&str, &str)> = HTTP_READERS
        .iter()
        .filter(|r| r.builder == Builder::MainAndRepair)
        .map(|r| (method_name(r.method), r.path))
        .collect();
    assert_eq!(
        both,
        BTreeSet::from([
            ("GET", "/api/lint"),
            ("GET", "/api/repairs/recovery/{review_id}"),
            ("GET", "/api/repairs/runtime"),
            ("GET", "/api/setup/status"),
            ("POST", "/api/lint"),
            ("POST", "/api/repairs/apply"),
            ("POST", "/api/repairs/status"),
            ("POST", "/api/repairs/cancel"),
            ("POST", "/api/repairs/prepare-operation/status"),
            ("POST", "/api/repairs/prepare-operation/cancel"),
            ("POST", "/api/repairs/runtime/resume"),
            ("POST", "/api/repairs/verify"),
        ]),
        "the set of call sites installed into both builders changed"
    );
}

/// Lookup resolves per builder, so a repair-only route is invisible from main.
#[test]
fn http_reader_lookup_respects_builder() {
    let health = http_reader(Builder::Main, ReaderMethod::Get, "/api/health");
    assert!(health.is_some(), "/api/health must resolve in main");

    for (builder, method, path) in runtime_entries() {
        assert!(
            http_reader(builder, method, path).is_some(),
            "{builder:?} {method:?} {path} is a runtime entry but does not resolve"
        );
    }
}

#[test]
fn entity_type_update_is_classified_as_non_page_prose() {
    let row = http_reader(
        Builder::Main,
        ReaderMethod::Put,
        "/api/memory/entities/{id}/type",
    )
    .expect("entity type update must be present in the truth manifest");
    assert_eq!(row.page_bearing, PageBearing::No);
    assert_eq!(row.class, TruthClass::NotApplicable);
    assert_eq!(row.marker_shape, MarkerShape::None);
    assert_eq!(row.evidence, "updates entity type metadata only");
}
