// SPDX-License-Identifier: Apache-2.0
//! `wenlan activity`: what changed and what AI tools read, in the terminal.
use std::collections::{HashMap, HashSet};

use anyhow::Result;
use chrono::{Local, TimeZone};
use serde::Serialize;
use wenlan_types::personal_rules::PersonalRuleLayer;
use wenlan_types::receipt::{OpenItem, Opener};
use wenlan_types::sessions::SessionRef;
use wenlan_types::{ActivityOpenKind, AgentActivityRow};

use super::skills::one_line;
use super::undo::{short, Candidate, Change};
use crate::client::WenlanClient;
use crate::output::ResolvedFormat;

/// The most rows `/api/activities` returns.
const ROWS: usize = 1000;
const RULES_KEPT_DAYS: u32 = (wenlan_core::rule_auto::SHOWN_FOR_SECS / 86_400) as u32;
const SKILLS_KEPT_DAYS: u64 = wenlan_types::rulesync::UNDO_KEPT_SECS / 86_400;
/// An activity row is written just after the change it names.
const SAME_CHANGE_SECS: i64 = 5;
/// The web Activity screen folds the same read within this time too.
const SAME_READ_SECS: i64 = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Page,
    Rule,
    Skill,
    Memory,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct Entry {
    what: &'static str,
    /// Empty when Wenlan kept no name for it.
    name: String,
    kind: Kind,
    /// Empty when who did it is not recorded, as for a rename.
    tool: String,
    /// Unix seconds.
    at: i64,
    open: Option<String>,
    undo: Option<String>,
    /// The team, and the Space in it, a page was published to.
    #[serde(skip_serializing_if = "Option::is_none")]
    published_to: Option<String>,
    /// The item's id, to tell two with one title apart.
    #[serde(skip)]
    id: String,
    /// The receipt's lines for `open` and `undo`.
    #[serde(skip)]
    lines: Vec<String>,
    #[serde(skip)]
    action: String,
    /// A teammate's own actor id (empty for anyone else), so two teammates
    /// shown under one label are still two actors.
    #[serde(skip)]
    actor: String,
}

#[derive(Debug, Default, Serialize)]
struct Activity {
    changed: Vec<Entry>,
    read: Vec<Entry>,
    reported: Vec<Entry>,
    not_read: Vec<String>,
    /// Incomplete activity or unread team pages rule out "Nothing".
    #[serde(skip)]
    cut: bool,
}

/// `wenlan activity`.
pub async fn run(
    client: &WenlanClient,
    agent_name: Option<&str>,
    session: Option<&SessionRef>,
    days: u32,
    kind: Option<Kind>,
    format: ResolvedFormat,
    quiet: bool,
) -> Result<()> {
    let (rows, since, mut not_read) = listed(
        |since, query: String| async move { client.activities_since(since, ROWS, &query).await },
        since(days),
        days,
        kind,
    )
    .await?;
    let mut was_cut = !not_read.is_empty();
    let tools = match client.list_agents().await {
        Ok(agents) => agents
            .into_iter()
            .filter_map(|agent| Some((agent.name.to_lowercase(), agent.display_name?)))
            .collect(),
        Err(_) => HashMap::new(),
    };
    let rules = WenlanClient::for_local_rules_with_identity(agent_name, session);
    let mut changes = Vec::new();
    match super::undo::changes(client, rules.as_ref().ok()).await {
        Ok(found) => {
            changes = found.changes;
            not_read.extend(found.not_read);
            let pages = matches!(kind, None | Some(Kind::Page));
            if let Some(from) = found.pages_since.filter(|from| pages && *from > since) {
                not_read.push(format!(
                    "every page update, with its Undo, from before {} (too many pages changed)",
                    clock(from, true)
                ));
            }
        }
        Err(error) => not_read.push(format!("changes that can be undone ({error:#})")),
    }
    if agent_name.is_some() || session.is_some() {
        // The daemon leaves these out for an AI tool without saying so.
        not_read.push("every change to rules and skills: only you can see them all, from your own terminal outside an AI session".into());
    }
    if let Some(kind) = kind {
        not_read.retain(|part| {
            (!part.starts_with("the page ") || kind == Kind::Page)
                && (!part.starts_with("forgotten memories") || kind == Kind::Memory)
                && (!part.starts_with("rules and skills")
                    || matches!(kind, Kind::Rule | Kind::Skill))
                && (!part.starts_with("every change to rules and skills")
                    || matches!(kind, Kind::Rule | Kind::Skill))
        });
    }
    if days > RULES_KEPT_DAYS && !matches!(kind, Some(Kind::Page | Kind::Memory)) {
        not_read.push(format!("every older change to rules and skills: Wenlan keeps a rule change for {RULES_KEPT_DAYS} days and a skill change for {SKILLS_KEPT_DAYS}"));
    }
    changes.retain(|change| change.at >= since);
    let (published, unread) = if matches!(kind, None | Some(Kind::Page)) {
        super::activity_team::published(client, since).await
    } else {
        (Vec::new(), Vec::new())
    };
    was_cut |= !unread.is_empty();
    not_read.extend(unread);
    let mut found = gather(
        &rows,
        changes,
        &tools,
        &super::receipt::opener(client.base_url()),
        kind,
    );
    found.changed.extend(published);
    newest_first(&mut found.changed);
    found.not_read = not_read;
    found.cut = was_cut;
    if !quiet {
        print!("{}", shown(&found, days, kind, format)?);
    }
    Ok(())
}

/// The rows to show, how far back they reach, and what could not be read.
async fn listed<F, Fut>(
    fetch: F,
    since: i64,
    days: u32,
    kind: Option<Kind>,
) -> Result<(Vec<AgentActivityRow>, i64, Vec<String>)>
where
    F: Fn(i64, String) -> Fut,
    Fut: std::future::Future<Output = Result<Vec<AgentActivityRow>>>,
{
    let actions = match kind {
        Some(Kind::Rule) => "&actions=skill_read,personal_rules_read,skill_reported",
        Some(Kind::Skill) => "&actions=held_skill_read",
        _ => "",
    };
    // Reads far outnumber changes, so they come in a list of their own: they
    // cannot push a change past the row limit, and only changes set the cutoff.
    let rows = fetch(since, format!("{actions}&changes_only=true")).await?;
    let (since, note) = cut(&rows, since, days, kind, "what happened");
    let mut not_read: Vec<String> = note.into_iter().collect();
    match fetch(since, actions.into()).await {
        Ok(all) => {
            not_read.extend(cut(&all, since, days, kind, "what AI tools read").1);
            Ok((with_reads(rows, all), since, not_read))
        }
        Err(error) => {
            not_read.push(format!("what AI tools read ({error:#})"));
            Ok((rows, since, not_read))
        }
    }
}

/// The changes, then every row of `all` they do not already hold.
fn with_reads(
    mut changes: Vec<AgentActivityRow>,
    all: Vec<AgentActivityRow>,
) -> Vec<AgentActivityRow> {
    let ids: HashSet<i64> = changes.iter().map(|row| row.id).collect();
    changes.extend(all.into_iter().filter(|row| !ids.contains(&row.id)));
    changes
}

fn cut(
    rows: &[AgentActivityRow],
    since: i64,
    days: u32,
    kind: Option<Kind>,
    what: &str,
) -> (i64, Option<String>) {
    if rows.len() < ROWS {
        return (since, None);
    }
    let oldest = rows
        .iter()
        .map(|row| row.timestamp)
        .min()
        .unwrap_or(since)
        .max(since);
    let hint = if days > 1 {
        "; use a smaller --days"
    } else if kind.is_none() {
        "; use --kind rule or --kind skill to list those alone"
    } else {
        "; `wenlan undo` lists what can still be undone"
    };
    (
        oldest,
        Some(format!(
            "{what} before {} (there is too much to list{hint})",
            clock(oldest, true)
        )),
    )
}

/// Local midnight `days - 1` days ago, so one day is today.
fn since(days: u32) -> i64 {
    let first = Local::now().date_naive() - chrono::Days::new(u64::from(days.max(1) - 1));
    // Where the clocks change at midnight, the day starts an hour later.
    (0..=1)
        .filter_map(|hour| first.and_hms_opt(hour, 0, 0))
        .find_map(|start| Local.from_local_datetime(&start).earliest())
        .map_or(0, |start| start.timestamp())
}

fn gather(
    rows: &[AgentActivityRow],
    changes: Vec<Candidate>,
    tools: &HashMap<String, String>,
    opener: &Opener<'_>,
    kind: Option<Kind>,
) -> Activity {
    let mut found = Activity::default();
    for row in rows {
        match row.action.as_str() {
            "read" | "search" => found.read.extend(looked_up(row, tools)),
            "skill_reported" => found.reported.extend(one_item(row, tools, opener)),
            "page_read" | "skill_read" | "held_skill_read" | "personal_rules_read" => {
                found.read.extend(one_item(row, tools, opener))
            }
            _ => found.changed.extend(one_item(row, tools, opener)),
        }
    }
    // Whatever closed an older undo, an archived page has no address.
    let archived: HashSet<String> = changes
        .iter()
        .filter(|change| change.closed.is_none())
        .filter_map(|change| match &change.change {
            Change::ArchivedPage { id, .. } => Some(id.clone()),
            _ => None,
        })
        .collect();
    let mut entries: Vec<_> = changes
        .iter()
        .map(|change| {
            (
                from_change(change, tools, opener, &archived),
                &change.change,
            )
        })
        .collect();
    let near = |one: &Entry, other: &Entry| {
        one.id == other.id && (one.at - other.at).abs() <= SAME_CHANGE_SECS
    };
    // The row the daemon wrote for the same change, if it wrote one. A row
    // does not say which version it is about, so a doubt leaves both lines.
    let matching: Vec<Vec<usize>> = entries
        .iter()
        .map(|(entry, change)| {
            (0..found.changed.len())
                .filter(|at| {
                    let row = &found.changed[*at];
                    near(row, entry) && same_change(change, row.what)
                })
                .collect()
        })
        .collect();
    let rows: Vec<Option<usize>> = entries
        .iter()
        .enumerate()
        .map(|(at, (entry, _))| {
            // The changes that could take the same rows. When there are as
            // many rows as changes, each change takes its own row in time
            // order; otherwise no two changes may take the same one.
            let mine = &matching[at];
            let mut rivals: Vec<usize> = (0..entries.len())
                .filter(|other| !mine.is_empty() && matching[*other] == *mine)
                .collect();
            if rivals.len() != mine.len() {
                return None;
            }
            rivals.sort_by_key(|other| (entries[*other].0.at, *other));
            let mut taken = mine.clone();
            taken.sort_by_key(|row| (found.changed[*row].at, *row));
            let rank = rivals.iter().position(|other| *other == at)?;
            let row = taken[rank];
            let alone = entries
                .iter()
                .enumerate()
                .filter(|(other, (entry, change))| {
                    let row = &found.changed[row];
                    near(entry, row) && same_change(change, row.what) && matching[*other] != *mine
                })
                .count()
                == 0;
            // Wenlan's own writing names the tool it came from in the row,
            // and a teammate's change only joins that teammate's own row.
            let by = (entry.tool == found.changed[row].tool
                || (entry.tool == "Wenlan" && found.changed[row].action == "page_grow"))
                && entry.actor == found.changed[row].actor;
            (alone && by).then_some(row)
        })
        .collect();
    for ((mut entry, _), row) in entries.drain(..).zip(rows) {
        match row {
            Some(row) => {
                let row = &mut found.changed[row];
                row.undo = entry.undo.take();
                row.lines
                    .extend(entry.lines.pop().filter(|_| row.undo.is_some()));
            }
            None => found.changed.push(entry),
        }
    }
    // A forgotten memory's own rows have lost its name; its undo still has it.
    let names: HashMap<String, String> = found
        .changed
        .iter()
        .filter(|entry| !entry.id.is_empty() && !entry.name.is_empty())
        .map(|entry| (entry.id.clone(), entry.name.clone()))
        .collect();
    for entry in &mut found.changed {
        if let Some(name) = names.get(&entry.id).filter(|_| entry.name.is_empty()) {
            entry.name.clone_from(name);
        }
    }
    for list in [&mut found.changed, &mut found.read, &mut found.reported] {
        list.retain(|entry| kind.is_none_or(|kind| entry.kind == kind));
        newest_first(list);
    }
    let mut last: HashMap<(Kind, String, String, String), i64> = HashMap::new();
    found.read.retain(|entry| {
        let item = if entry.id.is_empty() {
            &entry.name
        } else {
            &entry.id
        };
        let key = (
            entry.kind,
            item.clone(),
            entry.tool.clone(),
            entry.actor.clone(),
        );
        let again = last
            .get(&key)
            .is_some_and(|newer| newer - entry.at <= SAME_READ_SECS);
        if !again {
            last.insert(key, entry.at);
        }
        !again
    });
    found
}

fn newest_first(list: &mut [Entry]) {
    // Within one second, an item was made before it changed.
    list.sort_by_key(|entry| {
        let made = matches!(entry.what, "page created" | "memory saved");
        (std::cmp::Reverse(entry.at), made)
    });
}

/// The memories and pages one search or lookup gave a tool.
fn looked_up(row: &AgentActivityRow, tools: &HashMap<String, String>) -> Vec<Entry> {
    row.opens
        .iter()
        .map(|item| {
            let (what, kind) = match item.kind {
                ActivityOpenKind::Page => ("page read", Kind::Page),
                ActivityOpenKind::Memory => ("memory read", Kind::Memory),
            };
            Entry {
                what,
                name: item.title.clone(),
                kind,
                tool: tool_name(Some(&row.agent_name), tools),
                at: row.timestamp,
                open: None,
                undo: None,
                published_to: None,
                id: item.id.clone(),
                lines: Vec::new(),
                action: row.action.clone(),
                actor: actor_id(Some(&row.agent_name)),
            }
        })
        .collect()
}

/// A row about one item, or none for what only Wenlan itself needs to know.
fn one_item(
    row: &AgentActivityRow,
    tools: &HashMap<String, String>,
    opener: &Opener<'_>,
) -> Option<Entry> {
    let id = row
        .memory_ids
        .as_deref()
        .and_then(|ids| ids.split(',').next())
        .unwrap_or_default()
        .trim();
    let item = row.opens.iter().find(|item| item.id == id);
    let on_page = item.map_or(id.starts_with("page_"), |item| {
        item.kind == ActivityOpenKind::Page
    });
    let detail = row.detail.as_deref().unwrap_or_default();
    let (what, kind) = match row.action.as_str() {
        "store" => ("memory saved", Kind::Memory),
        "refine" => ("memory updated", Kind::Memory),
        "forget" if detail.starts_with("destroyed") => ("memory deleted for good", Kind::Memory),
        "forget" => ("memory forgotten", Kind::Memory),
        "memory_restore" => ("memory put back", Kind::Memory),
        "page_create" => ("page created", Kind::Page),
        "page_update" | "page_grow" | "page_attach" => ("page updated", Kind::Page),
        "page_archive" => ("page archived", Kind::Page),
        "page_delete" => ("page deleted", Kind::Page),
        "revision_accept" if on_page => ("page change accepted", Kind::Page),
        "revision_accept" => ("memory change accepted", Kind::Memory),
        "revision_dismiss" if on_page => ("page change turned down", Kind::Page),
        "revision_dismiss" => ("memory change turned down", Kind::Memory),
        "page_read" => ("page read", Kind::Page),
        "held_skill_read" => ("skill read", Kind::Skill),
        "skill_read" | "personal_rules_read" => ("rules read", Kind::Rule),
        "skill_reported" => ("said it changed its approach after reading", Kind::Rule),
        _ => return None,
    };
    let name = item
        .map(|item| item.title.clone())
        .filter(|title| !title.is_empty())
        .or_else(|| name_in(detail))
        .unwrap_or_default();
    let mut entry = Entry {
        what,
        name,
        kind,
        tool: match row.agent_name.as_str() {
            // Only the person can accept a waiting change (UX-WHO-2).
            "" | "unknown" if row.action == "revision_accept" => "you".into(),
            agent => tool_name(Some(agent), tools),
        },
        at: row.timestamp,
        open: None,
        undo: None,
        published_to: None,
        id: id.to_owned(),
        lines: Vec::new(),
        action: row.action.clone(),
        actor: actor_id(Some(&row.agent_name)),
    };
    let reads = row.action.ends_with("_read") || row.action == "skill_reported";
    if let Some(item) = item.filter(|_| !reads) {
        let target = match item.kind {
            ActivityOpenKind::Page => OpenItem::Page(&item.id),
            ActivityOpenKind::Memory => OpenItem::Memory(&item.id),
        };
        entry.set_open(opener, &target);
    }
    Some(entry)
}

/// The name the daemon wrote in a row's detail, in each form it writes.
fn name_in(detail: &str) -> Option<String> {
    if let Ok(detail) = serde_json::from_str::<serde_json::Value>(detail) {
        if let Some(name) = ["page_title", "skill_name"]
            .iter()
            .find_map(|key| detail.get(key)?.as_str())
        {
            return Some(name.to_owned());
        }
        let layer: PersonalRuleLayer = serde_json::from_value(detail.get("layer")?.clone()).ok()?;
        return Some(match layer {
            PersonalRuleLayer::Shared => "Shared rules".into(),
            PersonalRuleLayer::Tool { tool } => {
                format!("{} rules", tool_name(Some(&tool), &HashMap::new()))
            }
            PersonalRuleLayer::ReadWhenNeeded { name } => name,
        });
    }
    if let Some(rest) = detail.strip_prefix("title=") {
        return rest.rsplit_once(", sources=").map(|(name, _)| name.into());
    }
    let (_, rest) = detail.split_once('"')?;
    rest.rsplit_once('"').map(|(name, _)| name.into())
}

impl Entry {
    /// A page published to a team, which has no address of its own here.
    pub(super) fn published(id: &str, name: &str, at: i64, by: String, to: String) -> Self {
        Self {
            what: "page published",
            name: name.into(),
            kind: Kind::Page,
            tool: by,
            at,
            open: None,
            undo: None,
            lines: vec![format!("To {to}")],
            published_to: Some(to),
            id: id.into(),
            action: String::new(),
            actor: String::new(),
        }
    }

    fn set_open(&mut self, opener: &Opener<'_>, item: &OpenItem<'_>) {
        let (url, line) = opener.open_parts(item);
        self.open = url;
        self.lines.extend(line);
    }
}

/// A change `wenlan undo` knows, as its own entry. Its Undo line is last.
fn from_change(
    change: &Candidate,
    tools: &HashMap<String, String>,
    opener: &Opener<'_>,
    archived: &HashSet<String>,
) -> Entry {
    let (id, kind, open) = match &change.change {
        Change::Page { id, .. } | Change::PageSettled { id } => {
            (id, Kind::Page, Some(OpenItem::Page(id)))
        }
        Change::ArchivedPage { id, .. } => (id, Kind::Page, None),
        Change::Memory { id } => (id, Kind::Memory, None),
        Change::SkillUpdated(line) => (&line.id, Kind::Skill, Some(OpenItem::Skill(&line.name))),
        // A command or a subagent has no page of its own.
        Change::SkillSent(line) => (
            &line.id,
            Kind::Skill,
            line.from_ai_tool.then_some(OpenItem::Skill(&line.name)),
        ),
        Change::SkillRemoved(line) => (&line.id, Kind::Skill, None),
        Change::RuleShared(line) => (&line.id, Kind::Rule, None),
        Change::RuleApplied(line) => (&line.id, Kind::Rule, None),
    };
    let mut entry = Entry {
        what: change.what,
        name: change.name.clone(),
        kind,
        tool: match (&change.change, change.by.as_deref()) {
            // Who renamed or moved a page is not recorded, so nobody is named.
            (Change::PageSettled { .. }, None) => String::new(),
            (_, by) => tool_name(by, tools),
        },
        at: change.at,
        open: None,
        undo: None,
        published_to: None,
        id: id.clone(),
        lines: Vec::new(),
        action: String::new(),
        actor: actor_id(change.by.as_deref()),
    };
    // A page archived since has no address that shows it.
    let archived = change.closed == Some(super::undo::Closed::Archived) || archived.contains(id);
    if let Some(open) = open.filter(|_| !archived) {
        entry.set_open(opener, &open);
    }
    if change.closed.is_none() {
        if let Some(line) = opener.undo_line(&change.code) {
            entry.undo = Some(change.code.clone());
            entry.lines.push(line);
        }
    }
    entry
}

fn same_change(change: &Change, what: &str) -> bool {
    match change {
        Change::Page { .. } => what == "page updated",
        Change::ArchivedPage { .. } => what == "page archived",
        Change::Memory { .. } => matches!(what, "memory forgotten" | "memory deleted for good"),
        _ => false,
    }
}

/// Wenlan's own workers, shown as "Wenlan". Keep in step with
/// `WENLAN_WORKER_IDS` in `app/ui/lib/agents.ts`; `origin-…` names count too.
pub(super) const WENLAN_WORKERS: &[&str] = &[
    "wenlan",
    "wenlan-app",
    "origin",
    "daemon",
    "auto",
    "steep",
    "refinery",
    "distill",
    "re_distill",
    "re-distill",
    "page_growth",
    "page-growth",
    "doc-enrich",
    "post_ingest",
    "post-ingest",
    "citation_backfill",
    "page_merge",
    "refinery_merge",
];

/// How a teammate's change reads, from `shared_person:<id>` or
/// `shared-person:<id>` (and `shared_ai:` / `shared-ai:` for their AI tool);
/// the id is not shown. It is one id of letters, digits, `_` and `-`: anything
/// else, such as `shared-ai:a:b`, is not a teammate.
fn teammate(agent: &str) -> Option<&'static str> {
    let spelled = agent.trim().to_lowercase().replace('-', "_");
    let (kind, id) = spelled.split_once(':')?;
    if id.is_empty()
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    {
        return None;
    }
    match kind {
        "shared_person" => Some("a teammate"),
        "shared_ai" => Some("a teammate's AI tool"),
        _ => None,
    }
}

/// A teammate's own actor id, empty for anyone else. Two teammates share one
/// label but not one id, so their rows are never folded together. The prefix is
/// spelled one way, as page history and Activity spell it differently.
fn actor_id(agent: Option<&str>) -> String {
    let agent = agent.unwrap_or_default().trim();
    match (teammate(agent), agent.split_once(':')) {
        (Some(_), Some((kind, id))) => format!("{}:{id}", kind.to_lowercase().replace('-', "_")),
        _ => String::new(),
    }
}

/// The tool as the person knows it.
pub(super) fn tool_name(agent: Option<&str>, tools: &HashMap<String, String>) -> String {
    let agent = agent.unwrap_or_default().trim().to_lowercase();
    if let Some(label) = teammate(&agent) {
        return label.into();
    }
    let slug = without_session(&agent);
    match slug {
        // No tool name: the bare `wenlan` command, a hook or a script alike;
        // the daemon cannot tell them apart.
        "" | "unknown" | "api" | "system" | "test-agent" | "smoke-test" | "agent_refresh"
        | "agent-refresh" => return "a tool with no name".into(),
        // Page history spells these with underscores, activity with hyphens.
        "person" | "human" | "manual_edit" | "manual-edit" | "fs_edit" | "fs-edit"
        | "own_device" | "own-device" => return "you".into(),
        _ if WENLAN_WORKERS.contains(&slug) || slug.starts_with("origin-") => {
            return "Wenlan".into()
        }
        // Wenlan's own workers, such as `wenlan-skills`.
        _ if slug.starts_with("wenlan-") && slug != "wenlan-cli" => return "Wenlan".into(),
        _ => {}
    }
    if let Some(name) = tools.get(&agent).or_else(|| tools.get(slug)) {
        return name.clone();
    }
    if let Some(name) = wenlan_core::db::known_client_display_name(slug) {
        return name.into();
    }
    slug.split(['-', '_', ' '])
        .filter(|word| !word.is_empty())
        .map(|word| match word {
            "mcp" | "cli" | "api" | "ai" => word.to_uppercase(),
            _ => {
                let mut letters = word.chars();
                let first = letters.next().map(|c| c.to_uppercase().to_string());
                first.unwrap_or_default() + letters.as_str()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// `claude-code` for `claude-code:<session id>`.
fn without_session(agent: &str) -> &str {
    let Some(cut) = agent.len().checked_sub(36) else {
        return agent;
    };
    match (agent.get(..cut), agent.get(cut..)) {
        (Some(slug), Some(id))
            if id.bytes().enumerate().all(|(at, byte)| match at {
                8 | 13 | 18 | 23 => byte == b'-',
                _ => byte.is_ascii_hexdigit(),
            }) =>
        {
            slug.trim_end_matches([':', '-', '_', ' '])
        }
        _ => agent,
    }
}

fn clock(at: i64, with_day: bool) -> String {
    let form = if with_day { "%b %-d, %H:%M" } else { "%H:%M" };
    chrono::DateTime::from_timestamp(at, 0)
        .map(|time| time.with_timezone(&Local).format(form).to_string())
        .unwrap_or_default()
}

fn shown(
    found: &Activity,
    days: u32,
    kind: Option<Kind>,
    format: ResolvedFormat,
) -> Result<String> {
    if format == ResolvedFormat::Json {
        return Ok(format!("{}\n", serde_json::to_string_pretty(found)?));
    }
    let mut parts = Vec::new();
    for (title, entries) in [
        ("Changed", &found.changed),
        ("Read", &found.read),
        ("Reported by a tool", &found.reported),
    ] {
        if entries.is_empty() {
            continue;
        }
        let mut part = format!("{title}\n");
        let mut above = (String::new(), String::new());
        for entry in entries {
            let mut head = format!("  {}  {}", clock(entry.at, days > 1), entry.what);
            if !entry.tool.is_empty() {
                head.push_str(&format!(" · {}", one_line(&entry.tool)));
            }
            head.push('\n');
            // What one lookup read stands under one line, but never across two actors.
            if head != above.0
                || entry.actor != above.1
                || !entry.lines.is_empty()
                || entry.name.is_empty()
            {
                part.push_str(&head);
            }
            if !entry.name.is_empty() {
                part.push_str(&format!("      \"{}\"\n", short(&one_line(&entry.name))));
            }
            for line in &entry.lines {
                part.push_str(&format!("      {}\n", one_line(line)));
            }
            above = if entry.lines.is_empty() {
                (head, entry.actor.clone())
            } else {
                (String::new(), String::new())
            };
        }
        parts.push(part);
    }
    if parts.is_empty() && !found.cut {
        parts.push(nothing(days, kind));
    }
    for part in &found.not_read {
        parts.push(format!("Could not read {}.\n", one_line(part)));
    }
    Ok(parts.join("\n"))
}

fn nothing(days: u32, kind: Option<Kind>) -> String {
    let (about, here) = match kind {
        None => ("", "Pages, memories, rules and skills show here when they change or an AI tool reads them."),
        Some(Kind::Page) => (" for pages", "Pages show here when they change or an AI tool reads them."),
        Some(Kind::Rule) => (" for rules", "Rules show here when an AI tool reads them, and a change to them while it can be undone."),
        Some(Kind::Skill) => (" for skills", "Skills show here when an AI tool reads them, and a change to them while it can be undone."),
        Some(Kind::Memory) => (" for memories", "Memories show here when they change or an AI tool reads them."),
    };
    let (span, next) = match days {
        1 => (
            "today".to_owned(),
            " Run `wenlan activity --days 7` to look further back.",
        ),
        90 => ("in the last 90 days".to_owned(), ""),
        _ => (
            format!("in the last {days} days"),
            " Use a larger `--days` to look further back.",
        ),
    };
    format!("Nothing{about} {span}. {here}{next}\n")
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_wenlan_worker_shows_as_wenlan() {
        // The same entries as WENLAN_WORKER_IDS in the web app (app/ui/lib/agents.ts).
        assert_eq!(
            super::WENLAN_WORKERS,
            &[
                "wenlan",
                "wenlan-app",
                "origin",
                "daemon",
                "auto",
                "steep",
                "refinery",
                "distill",
                "re_distill",
                "re-distill",
                "page_growth",
                "page-growth",
                "doc-enrich",
                "post_ingest",
                "post-ingest",
                "citation_backfill",
                "page_merge",
                "refinery_merge"
            ]
        );
        let tools = std::collections::HashMap::new();
        for worker in super::WENLAN_WORKERS
            .iter()
            .copied()
            .chain(["origin-mcp", "Doc-Enrich"])
        {
            assert_eq!(super::tool_name(Some(worker), &tools), "Wenlan", "{worker}");
        }
        // The daemon's name for a request that named no tool: not only the
        // bare `wenlan` command, so no actor is guessed.
        assert_eq!(
            super::tool_name(Some("unknown"), &tools),
            "a tool with no name"
        );
        for person in ["person", "own_device", "own-device", "manual-edit"] {
            assert_eq!(super::tool_name(Some(person), &tools), "you", "{person}");
        }
    }

    #[test]
    fn a_teammate_reads_as_a_teammate() {
        let tools = std::collections::HashMap::new();
        for person in ["shared_person:m_amy", "shared-person:m-amy"] {
            assert_eq!(
                super::tool_name(Some(person), &tools),
                "a teammate",
                "{person}"
            );
        }
        for ai in ["shared_ai:m_amy", "shared-ai:m-amy"] {
            assert_eq!(
                super::tool_name(Some(ai), &tools),
                "a teammate's AI tool",
                "{ai}"
            );
        }
    }

    use super::super::undo::{Closed, Until};
    use super::*;
    use serde_json::json;

    const OPENER: Opener<'static> = Opener {
        base_url: "http://127.0.0.1:7878",
        over_web: false,
        team_member: false,
        in_terminal: true,
    };

    fn row(at: i64, agent: &str, action: &str, id: &str, title: &str) -> AgentActivityRow {
        let kind = if id.starts_with("page_") {
            "page"
        } else {
            "memory"
        };
        serde_json::from_value(json!({
            "id": at, "timestamp": at, "agent_name": agent, "action": action,
            "memory_ids": id, "query": null, "detail": null, "memory_titles": [],
            "opens": [{"kind": kind, "id": id, "title": title}],
        }))
        .unwrap()
    }

    fn page_change(at: i64, code: &str, closed: Option<Closed>) -> Candidate {
        Candidate {
            code: code.into(),
            also: None,
            what: "page updated",
            name: "Harbour lamp rota".into(),
            by: Some("claude-code".into()),
            at,
            until: Until::ChangesAgain,
            change: Change::Page {
                id: "page_a".into(),
                version: 2,
            },
            closed,
        }
    }

    fn text(rows: &[AgentActivityRow], changes: Vec<Candidate>, kind: Option<Kind>) -> String {
        let found = gather(rows, changes, &HashMap::new(), &OPENER, kind);
        shown(&found, 1, kind, ResolvedFormat::Table).unwrap()
    }

    #[test]
    fn reads_cannot_push_a_change_out() {
        let start = since(1);
        let change = row(start + 1, "codex", "store", "mem_1", "Kept change");
        let reads: Vec<_> = (0..ROWS as i64)
            .map(|at| row(start + 10 + at, "codex", "search", "mem_2", "Looked up"))
            .collect();
        // The newest rows are all reads; the change comes in its own list.
        let rows = with_reads(vec![change.clone()], reads.clone());
        assert_eq!(rows.len(), ROWS + 1);
        assert_eq!(with_reads(vec![change.clone()], vec![change]).len(), 1);
        let (_, note) = cut(&reads, start, 1, None, "what AI tools read");
        assert!(note.unwrap().starts_with("what AI tools read before"));
        let out = text(&rows, Vec::new(), None);
        assert!(
            out.contains("Kept change") && out.contains("Looked up"),
            "{out}"
        );
    }

    /// A daemon that answers a changes-only list without reads.
    fn daemon(
        rows: Vec<AgentActivityRow>,
        reads_fail: bool,
    ) -> impl Fn(i64, String) -> std::future::Ready<Result<Vec<AgentActivityRow>>> {
        move |since, query| {
            let only = query.contains("changes_only=true");
            if reads_fail && !only {
                return std::future::ready(Err(anyhow::anyhow!("connection reset")));
            }
            std::future::ready(Ok(rows
                .iter()
                .filter(|row| row.timestamp >= since)
                .filter(|row| !only || !row.action.ends_with("_read"))
                .cloned()
                .collect()))
        }
    }

    #[tokio::test]
    async fn a_kinds_reads_cannot_push_its_changes_out() {
        let start = since(1);
        let mut rows: Vec<_> = (0..ROWS as i64)
            .map(|at| row(start + 10 + at, "codex", "skill_read", "page_r", "Rules"))
            .collect();
        rows.push(row(start + 1, "codex", "skill_reported", "page_r", "Rules"));
        let (listed, cutoff, _) = listed(daemon(rows, false), start, 1, Some(Kind::Rule))
            .await
            .unwrap();
        // The change, and every undo record from the day, are still listed.
        assert_eq!(cutoff, start);
        assert!(listed.iter().any(|row| row.action == "skill_reported"));
    }

    #[tokio::test]
    async fn the_changes_stay_when_the_reads_cannot_be_read() {
        let start = since(1);
        let rows = vec![row(start + 1, "codex", "store", "mem_1", "Kept change")];
        let (listed, _, not_read) = listed(daemon(rows, true), start, 1, None).await.unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(
            not_read,
            vec!["what AI tools read (connection reset)".to_string()]
        );
    }

    #[test]
    fn ux_cli_20_today_and_cut_note() {
        let start = since(1);
        assert_eq!(
            Local.timestamp_opt(start, 0).single().unwrap().date_naive(),
            Local::now().date_naive()
        );
        assert_eq!(
            Local.timestamp_opt(start, 0).single().unwrap().time(),
            chrono::NaiveTime::from_hms_opt(0, 0, 0).unwrap()
        );
        let rows = vec![row(start + 10, "codex", "store", "mem_1", "Name"); ROWS];
        let (cutoff, note) = cut(&rows, start, 1, None, "what happened");
        assert_eq!(cutoff, start + 10);
        assert!(note.unwrap().contains("--kind rule or --kind skill"));
        assert!(cut(&rows, start, 2, None, "what happened")
            .1
            .unwrap()
            .contains("smaller --days"));
        let (_, note) = cut(&rows, start, 1, Some(Kind::Page), "what happened");
        let found = Activity {
            not_read: note.into_iter().collect(),
            cut: true,
            ..Activity::default()
        };
        let out = shown(&found, 1, Some(Kind::Page), ResolvedFormat::Table).unwrap();
        assert!(
            out.contains("`wenlan undo`") && !out.contains("Nothing"),
            "{out}"
        );
    }

    #[test]
    fn ux_cli_20_sections_are_split_and_newest_first() {
        let out = text(
            &[
                row(1_000, "codex", "store", "mem_1", "Gate code"),
                row(2_000, "claude-code", "page_create", "page_b", "Tide table"),
                row(3_000, "api", "page_read", "page_b", "Tide table"),
                row(4_000, "codex", "skill_reported", "page_c", "How I work"),
                row(5_000, "origin", "vocab_heal_receipt", "mem_9", "Hidden"),
            ],
            vec![],
            None,
        );
        let places: Vec<_> = [
            "Changed\n",
            "page created · Claude Code\n      \"Tide table\"\n      Open http://127.0.0.1:7878/#/page/page_b\n",
            "memory saved · ChatGPT / Codex\n      \"Gate code\"",
            "\nRead\n",
            "page read · a tool with no name\n      \"Tide table\"\n",
            "\nReported by a tool\n",
            "said it changed its approach after reading · ChatGPT / Codex\n      \"How I work\"",
        ]
        .iter()
        .map(|part| out.find(part).unwrap_or_else(|| panic!("{part} in {out}")))
        .collect();
        assert!(places.is_sorted(), "{out}");
        let found = gather(
            &[row(1000, "codex", "store", "mem_1", "Gate code")],
            vec![],
            &HashMap::new(),
            &OPENER,
            None,
        );
        let value = serde_json::to_value(found).unwrap();
        assert_eq!(
            value
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>(),
            vec!["changed", "not_read", "read", "reported"]
        );
        assert_eq!(
            value["changed"][0]
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>(),
            vec!["at", "kind", "name", "open", "tool", "undo", "what"]
        );
        for never in ["used", "Hidden", "vocab", "page_read", "skill_reported"] {
            assert!(!out.contains(never), "{never} in {out}");
        }
    }

    #[test]
    fn ux_cli_20_undo_stands_only_on_the_change_it_undoes() {
        let out = text(
            &[
                row(1_000, "codex", "page_grow", "page_a", "Harbour lamp rota"),
                row(
                    9_000,
                    "claude-code",
                    "page_grow",
                    "page_a",
                    "Harbour lamp rota",
                ),
                row(9_001, "codex", "page_create", "page_a", ""),
            ],
            vec![
                page_change(9_001, "new222", None),
                page_change(5_000, "old111", Some(Closed::ChangedAgain)),
            ],
            None,
        );
        assert_eq!(out.matches("page updated").count(), 3, "{out}");
        assert_eq!(out.matches("Undo ").count(), 1, "{out}");
        let newest = out.split("page updated").nth(1).unwrap();
        assert!(newest.contains("Undo wenlan undo new222"), "{out}");
        assert!(
            out.contains("page created · ChatGPT / Codex\n      \"Harbour lamp rota\""),
            "a lost name comes from the item's other rows: {out}"
        );
    }

    #[test]
    fn ux_cli_20_a_doubtful_undo_is_not_put_on_another_tools_change() {
        let rows = [row(
            9_000,
            "codex",
            "page_update",
            "page_a",
            "Harbour lamp rota",
        )];
        let out = text(&rows, vec![page_change(9_001, "new222", None)], None);
        let codex = out
            .split("page updated")
            .find(|part| part.contains("ChatGPT / Codex"))
            .unwrap();
        assert!(!codex.contains("Undo"), "{out}");
        assert!(out.contains("Undo wenlan undo new222"), "{out}");

        let mut automatic = page_change(9_001, "auto22", None);
        automatic.by = Some("wenlan".into());
        let out = text(&rows, vec![automatic.clone()], None);
        assert_eq!(out.matches("page updated").count(), 2, "{out}");
        let growth = [row(
            9_000,
            "codex",
            "page_grow",
            "page_a",
            "Harbour lamp rota",
        )];
        let out = text(&growth, vec![automatic], None);
        assert_eq!(out.matches("page updated").count(), 1, "{out}");
        assert!(out.contains("Undo wenlan undo auto22"), "{out}");

        // One row between two changes of the same tool belongs to neither.
        let rows = [row(
            1_004,
            "claude-code",
            "page_update",
            "page_a",
            "Harbour lamp rota",
        )];
        let changes = vec![
            page_change(1_008, "new222", None),
            page_change(1_000, "old111", Some(Closed::ChangedAgain)),
        ];
        let out = text(&rows, changes, None);
        assert_eq!(out.matches("page updated").count(), 3, "{out}");
        assert_eq!(out.matches("Undo ").count(), 1, "{out}");

        // Two edits by one tool within seconds: each change takes its own row.
        let rows = [
            row(
                1_000,
                "claude-code",
                "page_update",
                "page_a",
                "Harbour lamp rota",
            ),
            row(
                1_003,
                "claude-code",
                "page_update",
                "page_a",
                "Harbour lamp rota",
            ),
        ];
        let changes = vec![
            page_change(1_003, "new222", None),
            page_change(1_000, "old111", Some(Closed::ChangedAgain)),
        ];
        let out = text(&rows, changes, None);
        assert_eq!(out.matches("page updated").count(), 2, "{out}");
        assert_eq!(out.matches("Undo ").count(), 1, "{out}");
        let newest = out.split("page updated").nth(1).unwrap();
        assert!(newest.contains("Undo wenlan undo new222"), "{out}");
    }

    #[test]
    fn ux_cli_20_a_rename_names_no_tool_and_an_accept_is_yours() {
        let mut renamed = page_change(5_000, "ren111", Some(Closed::Renamed));
        renamed.what = "page renamed";
        renamed.by = None;
        renamed.change = Change::PageSettled {
            id: "page_1".into(),
        };
        let accepted = row(4_000, "unknown", "revision_accept", "page_1", "Tea");
        let said = text(&[accepted], vec![renamed], None);
        assert!(said.contains("page renamed\n"), "{said}");
        assert!(said.contains("page change accepted · you\n"), "{said}");
        assert!(!said.contains("Undo "), "{said}");
    }

    #[test]
    fn ux_cli_20_an_archived_page_has_no_open_line() {
        let archive = Candidate {
            what: "page archived",
            change: Change::ArchivedPage {
                id: "page_a".into(),
                version: 3,
            },
            ..page_change(9_000, "arc333", None)
        };
        let undone = page_change(5_000, "old111", Some(Closed::AlreadyUndone));
        let changes = vec![archive, undone];
        let out = text(&[], changes.clone(), None);
        assert!(!out.contains("Open "), "{out}");
        assert!(out.contains("Undo wenlan undo arc333"), "{out}");
        let elsewhere = Opener {
            base_url: "http://wenlan.example:7878",
            ..OPENER
        };
        let found = gather(&[], changes, &HashMap::new(), &elsewhere, None);
        let lines: Vec<_> = found
            .changed
            .iter()
            .flat_map(|entry| &entry.lines)
            .collect();
        assert!(!lines.iter().any(|line| line.contains("Open")), "{lines:?}");
    }

    #[test]
    fn ux_cli_20_the_same_read_again_is_one_line() {
        let read = |at, agent| row(at, agent, "page_read", "page_a", "Harbour lamp rota");
        let out = text(
            &[
                read(1_000, "codex"),
                read(1_050, "codex"),
                read(1_050, "cursor"),
                read(5_000, "codex"),
            ],
            vec![],
            None,
        );
        assert_eq!(out.matches("page read").count(), 3, "{out}");
    }

    #[test]
    fn a_tool_named_shared_ai_is_not_a_teammate() {
        let tools = HashMap::from([("shared-ai".to_owned(), "My Tool".to_owned())]);
        assert_eq!(super::tool_name(Some("shared-ai"), &tools), "My Tool");
        assert_eq!(
            super::tool_name(Some("shared-ai"), &HashMap::new()),
            "Shared AI"
        );
        assert_eq!(
            super::tool_name(Some("shared-person"), &HashMap::new()),
            "Shared Person"
        );
        for odd in [
            "shared-ai:local:dev",
            "shared-ai:local:0123abcd-0123-4abc-8abc-0123456789ab",
            "shared_person:",
            "shared-person:a b",
        ] {
            assert!(
                !super::tool_name(Some(odd), &tools).starts_with("a teammate"),
                "{odd}"
            );
            assert_eq!(super::actor_id(Some(odd)), "", "{odd}");
        }
    }

    #[test]
    fn a_teammates_undo_stays_on_their_own_change() {
        let edit = |at, by: &str, code: &str| Candidate {
            by: Some(by.into()),
            ..page_change(at, code, None)
        };
        let rows = [
            row(
                9_000,
                "shared_ai:m_amy",
                "page_update",
                "page_a",
                "Harbour lamp rota",
            ),
            row(
                9_003,
                "shared_ai:m_bob",
                "page_update",
                "page_a",
                "Harbour lamp rota",
            ),
        ];
        let own = vec![
            edit(9_000, "shared_ai:m_amy", "amy111"),
            edit(9_003, "shared_ai:m_bob", "bob222"),
        ];
        let out = text(&rows, own, None);
        assert_eq!(out.matches("page updated").count(), 2, "{out}");
        assert_eq!(out.matches("Undo ").count(), 2, "{out}");
        // One archive is `shared_person:m-amy` in history, `shared-person:m-amy` in Activity.
        let archive = [row(
            9_000,
            "shared-person:m-amy",
            "page_update",
            "page_a",
            "Harbour lamp rota",
        )];
        let out = text(
            &archive,
            vec![edit(9_001, "shared_person:m-amy", "amy111")],
            None,
        );
        assert_eq!(out.matches("page updated").count(), 1, "{out}");
        assert_eq!(out.matches("Undo ").count(), 1, "{out}");
        // Bob's change is logged before Amy's: by time and label alone they would swap.
        let crossed = vec![
            edit(9_001, "shared_ai:m_bob", "bob222"),
            edit(9_002, "shared_ai:m_amy", "amy111"),
        ];
        let out = text(&rows, crossed, None);
        assert_eq!(out.matches("page updated").count(), 4, "{out}");
        assert_eq!(out.matches("Undo ").count(), 2, "{out}");
    }

    #[test]
    fn two_teammates_reading_one_page_stay_two_lines() {
        let read = |at, agent| row(at, agent, "page_read", "page_a", "Harbour lamp rota");
        for (amy, bob) in [
            ("shared_ai:m_amy", "shared_ai:m_bob"),
            ("shared-ai:m-amy", "shared-ai:m-bob"),
            ("shared_person:m_amy", "shared_person:m_bob"),
        ] {
            let out = text(
                &[
                    read(1_000, amy),
                    read(1_020, amy),
                    read(1_030, bob),
                    read(1_040, bob),
                ],
                vec![],
                None,
            );
            assert_eq!(out.matches("page read").count(), 2, "{amy} {bob}: {out}");
            assert!(!out.contains("m_amy") && !out.contains("m-bob"), "{out}");
        }
    }

    #[test]
    fn ux_cli_20_kind_shows_only_that_kind() {
        let rows = [
            row(1_000, "codex", "search", "mem_1", "Gate code"),
            row(2_000, "codex", "skill_read", "page_c", "How I work"),
        ];
        let rules = text(
            &rows,
            vec![page_change(3_000, "new222", None)],
            Some(Kind::Rule),
        );
        assert!(rules.contains("rules read"), "{rules}");
        assert!(
            !rules.contains("Gate code") && !rules.contains("Harbour"),
            "{rules}"
        );
        let memories = text(&rows, vec![], Some(Kind::Memory));
        assert!(memories.contains("\"Gate code\"") && !memories.contains("How I work"));
    }

    #[test]
    fn ux_cli_20_an_empty_result_says_what_shows_here() {
        assert_eq!(
            text(&[], vec![], None),
            "Nothing today. Pages, memories, rules and skills show here when they change or an AI tool reads them. Run `wenlan activity --days 7` to look further back.\n"
        );
        assert_eq!(
            nothing(7, Some(Kind::Skill)),
            "Nothing for skills in the last 7 days. Skills show here when an AI tool reads them, and a change to them while it can be undone. Use a larger `--days` to look further back.\n"
        );
    }
}
