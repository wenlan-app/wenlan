// SPDX-License-Identifier: Apache-2.0
//! `wenlan undo`: one short code for the undos Wenlan already has. The code
//! only finds the item and the change; the undo itself, with every check it
//! makes, is the one the item had before.

use anyhow::{bail, ensure, Result};
use serde::Serialize;
use wenlan_types::receipt::{OpenItem, UpdatedItem, UpdatedKind};
use wenlan_types::responses::{ListPageRevisionsResponse, PageHistoryItem, PageHistoryKind};
use wenlan_types::rulesync::{
    AppliedChangeKind, AppliedChangeLine, RuleLinesSharedLine, RulesReviewList, SkillRemovedLine,
    SkillUpdatedLine, ToolChangeSentLine, UNDO_KEPT_SECS,
};
use wenlan_types::undo::{shared_rule_code, undo_code};
use wenlan_types::{PageChange, PageChangeKind};

use super::rulesync;
use super::skills::one_line;
use super::tool::{Caller, Session};
use crate::client::{WenlanClient, RECENT_PAGES};
use crate::output::ResolvedFormat;

/// The only activity rows that can represent an undoable forgotten memory.
const ACTIVITY_ACTIONS: &str = "forget,memory_restore";

#[derive(Debug, Clone)]
pub(super) enum Change {
    Page {
        id: String,
        version: i64,
    },
    /// A rename or a move to another Space: a new version with the same text.
    PageSettled {
        id: String,
    },
    ArchivedPage {
        id: String,
        version: i64,
    },
    Memory {
        id: String,
    },
    SkillUpdated(SkillUpdatedLine),
    SkillSent(ToolChangeSentLine),
    SkillRemoved(SkillRemovedLine),
    RuleShared(RuleLinesSharedLine),
    RuleApplied(AppliedChangeLine),
}

/// Why a change that has a code cannot be undone any more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Closed {
    AlreadyUndone,
    ChangedAgain,
    /// Nothing but an archive and a put back came after it.
    PutBack,
    Archived,
    NoEarlierText,
    /// The title changed, not the text.
    Renamed,
    /// The Space changed, not the text.
    Moved,
    /// The person asked for it in their own words, so it is their text now.
    PersonAsked,
    DeletedForGood,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Until {
    ChangesAgain,
    NoLimit,
    Time(i64),
}

#[derive(Debug, Clone)]
pub(super) struct Candidate {
    pub(super) code: String,
    /// Another code this change was given, which undoes it too.
    pub(super) also: Option<String>,
    pub(super) what: &'static str,
    pub(super) name: String,
    /// Who made the change, as the daemon names it.
    pub(super) by: Option<String>,
    /// Unix seconds.
    pub(super) at: i64,
    pub(super) until: Until,
    pub(super) change: Change,
    pub(super) closed: Option<Closed>,
}

#[derive(Serialize)]
struct ListedChange<'a> {
    code: &'a str,
    what: &'a str,
    name: &'a str,
    at: i64,
    until: String,
}

#[derive(Serialize)]
struct UndoList<'a> {
    changes: Vec<ListedChange<'a>>,
    more: usize,
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    not_read: &'a [String],
}

#[derive(Serialize)]
struct Undone<'a> {
    undone: bool,
    code: &'a str,
    what: &'a str,
    name: &'a str,
}

/// `wenlan undo [CODE]`.
#[allow(clippy::too_many_arguments)]
pub async fn run(
    client: &WenlanClient,
    caller: &Caller,
    session: Option<&wenlan_types::sessions::SessionRef>,
    code: Option<&str>,
    find: Option<&str>,
    limit: usize,
    format: ResolvedFormat,
    quiet: bool,
) -> Result<()> {
    let rules = WenlanClient::for_local_rules_with_identity(caller.agent_name.as_deref(), session);
    let Found {
        changes: mut found,
        mut not_read,
        ..
    } = changes(client, rules.as_ref().ok()).await?;
    let person = caller.agent_name.is_none()
        && session.is_none()
        && !super::page_tools::in_an_ai_tools_shell();
    if !person {
        // The daemon answers an AI tool with an empty list, not a refusal.
        // It cannot see that an AI tool opened this terminal, so its rows go here.
        found.retain(|change| {
            matches!(
                change.change,
                Change::Page { .. }
                    | Change::PageSettled { .. }
                    | Change::ArchivedPage { .. }
                    | Change::Memory { .. }
            )
        });
        let why = format!(
            "rules and skills: only you can undo those, from your own terminal outside an AI session.{}",
            super::page_tools::opened_by_an_ai_tool()
        );
        // The line it goes into ends with its own full stop.
        not_read.push(why.trim_end_matches('.').to_string());
    }
    let Some(code) = code else {
        if !quiet {
            print!("{}", listed(&found, &not_read, find, limit, format)?);
        }
        return Ok(());
    };
    let candidate = pick(&found, code, &not_read)?;
    if matches!(
        &candidate.change,
        Change::Memory { .. } | Change::ArchivedPage { .. }
    ) {
        use std::io::IsTerminal;
        confirm_undo_person(
            person,
            std::io::stdin().is_terminal(),
            std::io::stdout().is_terminal(),
            &candidate.code,
        )?;
    }
    ensure!(
        person || matches!(candidate.change, Change::Page { .. }),
        "Only you can undo this change. Run `wenlan undo {}` from your own terminal outside an AI session.{}",
        candidate.code,
        super::page_tools::opened_by_an_ai_tool()
    );
    let Some((item, said)) = undo(client, rules, caller, candidate)
        .await
        .map_err(rulesync::terminal_error)?
    else {
        return Ok(());
    };
    eprint!("{}", super::page_tools::warnings_in(&said));
    if quiet {
        return Ok(());
    }
    if format == ResolvedFormat::Json {
        println!(
            "{}",
            serde_json::to_string_pretty(&Undone {
                undone: true,
                code: &candidate.code,
                what: candidate.what,
                name: &candidate.name,
            })?
        );
        return Ok(());
    }
    if let Some(item) = item {
        println!("{}", super::receipt::text(vec![item]));
    }
    for line in said
        .split_inclusive('\n')
        .filter(|line| !line.starts_with("warning: "))
    {
        print!("{line}");
    }
    Ok(())
}

fn confirm_undo_person(person: bool, input: bool, output: bool, code: &str) -> Result<()> {
    if !super::page_tools::confirm_is_the_persons(!person, input, output) {
        if person {
            bail!("This undo works only when you run it in a terminal. Run `wenlan undo {code}` again without a pipe or redirect.");
        }
        bail!(
            "Only you can undo this change. Run `wenlan undo {code}` from your own terminal outside an AI session.{}",
            super::page_tools::opened_by_an_ai_tool()
        );
    }
    Ok(())
}

/// Every change the daemon still holds an undo for, newest first.
pub(super) struct Found {
    pub(super) changes: Vec<Candidate>,
    /// The parts that could not be read.
    pub(super) not_read: Vec<String>,
    /// Unix seconds: the daemon lists only so many pages, so the changes of a
    /// page that last changed before this are not here.
    pub(super) pages_since: Option<i64>,
}

pub(super) async fn changes(client: &WenlanClient, rules: Option<&WenlanClient>) -> Result<Found> {
    let mut found = Vec::new();
    let mut not_read = Vec::new();
    // The first read also says when Wenlan is not running.
    let pages = client.recent_page_changes().await?;
    let pages_since = (pages.len() >= RECENT_PAGES)
        .then(|| pages.iter().map(|page| page.changed_at_ms / 1000).min())
        .flatten();
    for page in pages {
        if page.change_kind == PageChangeKind::Created {
            continue;
        }
        match client.page_revisions(&page.page_id).await {
            Ok(revisions) => found.extend(page_changes(&page, &revisions)),
            Err(error) => not_read.push(format!("the page \"{}\" ({error:#})", page.title)),
        }
    }
    match client.activities(ACTIVITY_ACTIONS).await {
        Ok(rows) => found.extend(memory_changes(&rows)),
        Err(error) => not_read.push(format!("forgotten memories ({error:#})")),
    }
    match rules {
        Some(rules) => match rules.rules_setup_review().await {
            Ok(review) => found.extend(rule_changes(review)),
            Err(error) => not_read.push(format!("rules and skills ({error:#})")),
        },
        None => not_read.push("rules and skills (undo them on the computer running Wenlan)".into()),
    }
    found.sort_by_key(|change| std::cmp::Reverse(change.at));
    Ok(Found {
        changes: found,
        not_read,
        pages_since,
    })
}

/// One candidate for each version an AI tool wrote, and one for each time the
/// page was archived. Only the newest can be open.
fn page_changes(page: &PageChange, revisions: &ListPageRevisionsResponse) -> Vec<Candidate> {
    let archived_now = page.change_kind == PageChangeKind::Archived;
    let history = &revisions.history;
    let newest_archive = history
        .iter()
        .filter(|item| item.kind == PageHistoryKind::Archived)
        .map(|item| item.at)
        .max();
    let candidate = |change, what, item: &PageHistoryItem, until, closed, code| Candidate {
        code,
        also: None,
        what,
        name: page.title.clone(),
        by: match item.edited_by.as_deref() {
            // Wenlan updates links itself when a page or heading is renamed.
            Some("link_rename") => Some("wenlan".into()),
            by => item.agent.clone().or_else(|| by.map(Into::into)),
        },
        at: item.at,
        until,
        change,
        closed,
    };
    history
        .iter()
        .filter_map(|item| match item.kind {
            PageHistoryKind::AiEdit => {
                let version = item.version?;
                // Putting a version back is an undo itself, and a first
                // version has nothing before it.
                if item.restored_from.is_some() || version <= 1 {
                    return None;
                }
                let by = item.edited_by.as_deref().unwrap_or_default();
                // The accept has its own Activity row. Its text counts as the
                // person's, so the daemon refuses to change or drop it for an
                // undo; the page's history still puts an earlier version back.
                if by == "revision_accept" {
                    return None;
                }
                // These wrote a version but no new text, so putting the
                // earlier text back would change nothing. Who did it is not
                // recorded.
                let settled = match by {
                    "title_rename" => Some(("page renamed", Closed::Renamed)),
                    "space_move" => Some(("page moved to another Space", Closed::Moved)),
                    _ => None,
                };
                if let Some((what, closed)) = settled {
                    let mut change = candidate(
                        Change::PageSettled {
                            id: page.page_id.clone(),
                        },
                        what,
                        item,
                        Until::NoLimit,
                        Some(closed),
                        undo_code("page", &page.page_id, version),
                    );
                    change.by = item.agent.clone();
                    return Some(change);
                }
                let closed = match page_undo(history, revisions.current_version, version) {
                    // No version of an archived page can be put back.
                    Ok(_) | Err(Closed::ChangedAgain | Closed::PutBack) if archived_now => {
                        Some(Closed::Archived)
                    }
                    Ok(_) => None,
                    Err(closed) => Some(closed),
                };
                Some(candidate(
                    Change::Page {
                        id: page.page_id.clone(),
                        version,
                    },
                    "page updated",
                    item,
                    Until::ChangesAgain,
                    closed,
                    undo_code("page", &page.page_id, version),
                ))
            }
            PageHistoryKind::Archived => {
                let version = item.version.unwrap_or(revisions.current_version);
                let open = archived_now && Some(item.at) == newest_archive;
                Some(candidate(
                    Change::ArchivedPage {
                        id: page.page_id.clone(),
                        version: revisions.current_version,
                    },
                    "page archived",
                    item,
                    Until::NoLimit,
                    (!open).then_some(Closed::AlreadyUndone),
                    undo_code("page-archived", &page.page_id, version),
                ))
            }
            _ => None,
        })
        .collect()
}

/// The version to put back so that `version` is undone.
fn page_undo(
    history: &[PageHistoryItem],
    current_version: i64,
    version: i64,
) -> Result<i64, Closed> {
    // A source's new version carries this page's version without changing it.
    let written = |item: &&PageHistoryItem| {
        matches!(
            item.kind,
            PageHistoryKind::PersonEdit | PageHistoryKind::AiEdit
        )
    };
    if current_version != version {
        let undone = history.iter().filter(written).any(|item| {
            item.version.is_some_and(|newer| newer > version)
                && item.restored_from.is_some_and(|old| old < version)
        });
        let edited = history
            .iter()
            .filter(written)
            .any(|item| item.version.is_some_and(|newer| newer > version));
        let put_back = history.iter().any(|item| {
            item.kind == PageHistoryKind::Restored
                && item.version.is_some_and(|newer| newer > version)
        });
        return Err(if undone {
            Closed::AlreadyUndone
        } else if put_back && !edited {
            Closed::PutBack
        } else {
            Closed::ChangedAgain
        });
    }
    if history
        .iter()
        .filter(written)
        .any(|item| item.version == Some(version) && item.person_asked.is_some())
    {
        return Err(Closed::PersonAsked);
    }
    history
        .iter()
        .filter(written)
        .filter(|item| item.text.is_some())
        .filter_map(|item| item.version)
        .filter(|older| *older < version)
        .max()
        .ok_or(Closed::NoEarlierText)
}

fn memory_changes(rows: &[wenlan_types::AgentActivityRow]) -> Vec<Candidate> {
    let mut rows: Vec<_> = rows.iter().collect();
    // Two rows can share a second.
    rows.sort_by_key(|row| std::cmp::Reverse((row.timestamp, row.id)));
    let mut seen = std::collections::HashSet::new();
    // The code names the memory, so only its newest forgetting counts.
    let mut forgotten = std::collections::HashSet::new();
    let mut found = Vec::new();
    // Newest first: the first row about a memory says how it stands now.
    for row in rows {
        let forgot = row.action == "forget";
        if !forgot && row.action != "memory_restore" {
            continue;
        }
        let Some(id) = row.memory_ids.as_deref().map(str::trim) else {
            continue;
        };
        let newest = seen.insert(id);
        let Some(detail) = row.detail.as_deref().filter(|_| forgot) else {
            continue;
        };
        // A memory destroyed for good has no undo, but its code still counts:
        // an old receipt must never reach another memory with the same code.
        let destroyed = detail.strip_prefix("destroyed ");
        let Some(said) = destroyed.or_else(|| detail.strip_prefix("forgot ")) else {
            continue;
        };
        if !forgotten.insert(id) {
            continue;
        }
        found.push(Candidate {
            code: undo_code("memory", id, 0),
            also: None,
            what: "memory forgotten",
            name: match said {
                "a memory" => "A memory".into(),
                title => title.trim_matches('"').to_owned(),
            },
            by: Some(row.agent_name.clone()),
            at: row.timestamp,
            until: Until::NoLimit,
            change: Change::Memory { id: id.to_owned() },
            closed: match destroyed {
                Some(_) => Some(Closed::DeletedForGood),
                None => (!newest).then_some(Closed::AlreadyUndone),
            },
        });
    }
    found
}

fn rule_changes(review: RulesReviewList) -> Vec<Candidate> {
    let mut found = Vec::new();
    let mut add = |id: &str, at: u64, kept: u64, what, name: String, by: Option<String>, change| {
        found.push(Candidate {
            code: match &change {
                Change::RuleShared(line) => shared_rule_code(id, line.at),
                _ => undo_code("rules", id, 0),
            },
            also: None,
            what,
            name,
            by,
            at: at as i64,
            until: Until::Time((at + kept) as i64),
            change,
            closed: None,
        });
    };
    for line in review.updated {
        let name = line.name.clone();
        add(
            &line.id.clone(),
            line.at,
            UNDO_KEPT_SECS,
            "skill updated",
            name,
            None,
            Change::SkillUpdated(line),
        );
    }
    for line in review.sent {
        let name = line.name.clone();
        add(
            &line.id.clone(),
            line.at,
            UNDO_KEPT_SECS,
            if line.from_ai_tool && line.added || line.answer.as_deref() == Some("added") {
                "skill added"
            } else if line.answer.as_deref() == Some("dismissed") {
                "skill change left out"
            } else {
                "skill change sent"
            },
            name,
            (!line.tool.is_empty()).then(|| line.tool.clone()),
            Change::SkillSent(line),
        );
    }
    for line in review.removed {
        let name = line.name.clone();
        add(
            &line.id.clone(),
            line.at,
            UNDO_KEPT_SECS,
            "skill removed",
            name,
            None,
            Change::SkillRemoved(line),
        );
    }
    for line in review.shared_lines {
        let name = rule_names(&line.lines);
        add(
            &line.id.clone(),
            line.at,
            UNDO_KEPT_SECS,
            "rule shared",
            name,
            Some(line.tool.clone()),
            Change::RuleShared(line),
        );
    }
    for line in review.applied {
        let name = if line.texts.is_empty() {
            rulesync::applied_result_line(&line)
        } else {
            rule_names(&line.texts)
        };
        let what = match line.kind {
            AppliedChangeKind::Added => "rules added",
            AppliedChangeKind::TakenOut => "rules taken out",
            AppliedChangeKind::Changed => "rules changed",
        };
        let kept = wenlan_core::rule_auto::SHOWN_FOR_SECS as u64;
        add(
            &line.id.clone(),
            line.at,
            kept,
            what,
            name,
            match line.kind {
                AppliedChangeKind::Changed => line.by.clone(),
                _ => Some("wenlan".into()),
            },
            Change::RuleApplied(line),
        );
    }
    // The person may have either code: the AI tool's reply gave its own, and
    // the list shows that one.
    for change in &mut found {
        if let Change::SkillSent(line) = &change.change {
            if let Some(code) = line.undo_code.clone() {
                change.also = Some(std::mem::replace(&mut change.code, code));
            }
        }
    }
    found
}

fn rule_names(lines: &[String]) -> String {
    lines
        .iter()
        .map(|line| one_line(line.trim().trim_start_matches(['-', '*', '+']).trim()))
        .collect::<Vec<_>>()
        .join("; ")
}

/// The one change `code` names, if it can still be undone.
fn pick<'a>(found: &'a [Candidate], code: &str, not_read: &[String]) -> Result<&'a Candidate> {
    let code = one_line(code.trim());
    let mut matches = found.iter().filter(|change| {
        let given = std::iter::once(&change.code).chain(&change.also);
        given.into_iter().any(|own| own.eq_ignore_ascii_case(&code))
    });
    let Some(change) = matches.next() else {
        let mut said = format!("No change that can still be undone has the code {code}. It may be mistyped, too old, or already undone. Run `wenlan undo` to see what can be undone.");
        for part in not_read {
            said.push_str(&format!("\nCould not read {}.", one_line(part)));
        }
        bail!(said);
    };
    // Two changes may share a code by chance; never guess between them.
    ensure!(
        matches.next().is_none(),
        "More than one change has the code {code}, so nothing was undone. Undo it in the Wenlan app or web page instead."
    );
    let name = one_line(&change.name);
    match &change.closed {
        None => Ok(change),
        Some(Closed::AlreadyUndone) => bail!("That change to \"{name}\" was already undone. Run `wenlan undo` to see what can be undone."),
        Some(Closed::ChangedAgain) => bail!("\"{name}\" changed again since, so that change can't be undone on its own. See its versions with `wenlan pages history {0}`, then put one back with `wenlan pages restore {0} VERSION`.", page_word(change)),
        Some(Closed::PutBack) => bail!("\"{name}\" was archived and put back since, so that change can't be undone on its own. See its versions with `wenlan pages history {0}`, then put one back with `wenlan pages restore {0} VERSION`.", page_word(change)),
        Some(Closed::Archived) => bail!("\"{name}\" was archived since. Put it back first: run `wenlan undo` to see its code."),
        Some(Closed::NoEarlierText) => bail!("Wenlan did not keep the text \"{name}\" had before that change, so it can't be undone."),
        Some(Closed::Renamed) => bail!("That change renamed \"{name}\", so no code undoes it. Give it another title with `wenlan pages rename {0} TITLE`.", page_word(change)),
        Some(Closed::Moved) => bail!("That change moved \"{name}\" to another Space, so no code undoes it. Ask your AI tool to move it back to the Space you want."),
        Some(Closed::DeletedForGood) => bail!("\"{name}\" was deleted for good, so it can't be undone. Run `wenlan undo` to see what can be undone."),
        Some(Closed::PersonAsked) => bail!("That change to \"{name}\" is one you asked an AI tool for in your own words, so no code undoes it. Edit the page, or ask the AI tool to put the earlier version back."),
    }
}

/// The page as the `wenlan pages` commands take it: titles can repeat.
fn page_word(change: &Candidate) -> &str {
    match &change.change {
        Change::Page { id, .. } | Change::PageSettled { id } | Change::ArchivedPage { id, .. } => {
            id
        }
        _ => &change.name,
    }
}

/// Run the undo the item already has. `None` when the person said no.
async fn undo(
    client: &WenlanClient,
    rules: Result<WenlanClient>,
    caller: &Caller,
    candidate: &Candidate,
) -> Result<Option<(Option<UpdatedItem>, String)>> {
    let opener = super::receipt::opener(client.base_url());
    let receipt = |kind, title: String, action: &str, open: Option<OpenItem<'_>>| {
        let mut item = UpdatedItem::new(kind, title, "Terminal");
        item.action = Some(action.into());
        if let Some(open) = open {
            (item.open_url, item.open_line) = opener.open_parts(&open);
        }
        item
    };
    let name = candidate.name.clone();
    let put_back = "put back";
    Ok(Some(match &candidate.change {
        Change::Page { id, version } => {
            // Read again: the page may have changed while the list was read.
            let now = client.page_revisions(id).await?;
            let Ok(earlier) = page_undo(&now.history, now.current_version, *version) else {
                bail!("\"{}\" changed again just now, so nothing was undone. Run `wenlan undo` to see what can be undone.", one_line(&name));
            };
            use std::io::IsTerminal;
            let (said, source) = if super::person_way::is_the_persons(caller)
                && super::page_tools::confirm_is_the_persons(
                    client.names_an_agent() || client.session().is_some(),
                    std::io::stdin().is_terminal(),
                    std::io::stdout().is_terminal(),
                )
                && client.is_local()
                && client.person_key().await.is_some()
            {
                let text = now
                    .history
                    .iter()
                    .find(|item| {
                        item.version == Some(earlier) && item.kind != PageHistoryKind::SourceUpdate
                    })
                    .and_then(|item| item.text.as_ref())
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "Wenlan did not keep the earlier text, so nothing was undone."
                        )
                    })?;
                let path = format!(
                    "/api/memory/{}/update-page",
                    crate::client::page_id_in_path(id)?
                );
                let request = serde_json::json!({
                    "content": text, "source_memory_ids": [], "expected_version": version,
                    "caller_id": "wenlan-cli", "operation_id": uuid::Uuid::new_v4().to_string(),
                    "restored_from": earlier
                });
                let saved = client.put_back_page(&path, &request).await?;
                ensure!(saved.ok, "Nothing was undone.");
                let source = match saved.sources_put_back {
                    Some(source) if !source.left.is_empty() => format!(
                        "warning: The page is back as it was, but this couldn't be put back: {}{}\n",
                        super::fix::source_names(&source.left),
                        if source.left_may_be_incomplete { ". Wenlan was stopped during the fix, so this may not be all. Check pages that use it too." } else { "" }
                    ),
                    Some(source) if source.left_may_be_incomplete => "warning: The page is back as it was. Wenlan was stopped during the fix, so something else may have changed too. Check pages that say the same.\n".into(),
                    _ => String::new(),
                };
                (format!("Restored version {earlier} of page {id}\n"), source)
            } else {
                let said = Session::start_for_pages(caller)?.call_text(
                    "restore_page_version",
                    serde_json::json!({ "page_id": id, "version": earlier, "expected_version": version }),
                )?;
                ensure!(said.starts_with("Restored version "), "{said}");
                let by_ai = now.history.iter().any(|item| {
                    item.version == Some(*version)
                        && item.edited_by.as_deref() == Some("agent_refresh")
                });
                let source = if by_ai {
                    "warning: Only the page was put back. If Fix now also changed where the words came from, that stays changed.\n".into()
                } else {
                    String::new()
                };
                (said, source)
            };
            let mut item = receipt(UpdatedKind::Page, name, put_back, Some(OpenItem::Page(id)));
            item.scope = Some(format!("version {earlier}"));
            let mut warnings = super::page_tools::warnings_in(&said);
            warnings.push_str(&source);
            (Some(item), warnings)
        }
        Change::ArchivedPage { id, version } => {
            let restored = client.restore_archived_page(id, *version).await?;
            let item = receipt(
                UpdatedKind::Page,
                restored.title,
                put_back,
                Some(OpenItem::Page(id)),
            );
            (
                Some(item),
                restored
                    .projection_error
                    .map(|error| {
                        format!("warning: The page's file could not be updated: {error}\n")
                    })
                    .unwrap_or_default(),
            )
        }
        Change::Memory { id } => {
            ensure!(
                client.restore_memory(id).await?,
                "That memory is already back, or was deleted for good. Nothing was changed."
            );
            let item = receipt(
                UpdatedKind::Memory,
                name,
                put_back,
                Some(OpenItem::Memory(id)),
            );
            (Some(item), String::new())
        }
        change => {
            let client = rules?;
            let skill = |name: &str| {
                receipt(
                    UpdatedKind::Skill,
                    name.to_owned(),
                    put_back,
                    Some(OpenItem::Skill(name)),
                )
            };
            match change {
                Change::SkillUpdated(line) => {
                    if !rulesync::confirm(&rulesync::updated_undo_question(line))? {
                        return Ok(None);
                    }
                    let undone = client.undo_rules_skill_update(&line.id).await?;
                    (Some(skill(&undone.name)), rulesync::updated_undone(&undone))
                }
                Change::SkillSent(line) => {
                    if !rulesync::confirm(&rulesync::sent_undo_question(line))? {
                        return Ok(None);
                    }
                    let undone = client.undo_rules_skill_update(&line.id).await?;
                    let said = rulesync::sent_undone(line, &undone);
                    let item = match line.answer.as_deref() {
                        // Only the suggestion is back; no tool changed.
                        Some("dismissed") => None,
                        // The skill is gone, so there is nothing to open.
                        Some("added") => Some(receipt(
                            UpdatedKind::Skill,
                            undone.name.clone(),
                            "removed",
                            None,
                        )),
                        None if line.from_ai_tool && line.added => Some(receipt(
                            UpdatedKind::Skill,
                            undone.name.clone(),
                            "removed",
                            None,
                        )),
                        _ => Some(skill(&undone.name)),
                    };
                    (item, said)
                }
                Change::SkillRemoved(line) => {
                    if !rulesync::confirm(&rulesync::removed_undo_question(line))? {
                        return Ok(None);
                    }
                    let undone = client.undo_rules_skill_update(&line.id).await?;
                    (Some(skill(&undone.name)), rulesync::removed_undone(&undone))
                }
                Change::RuleShared(line) => {
                    if !rulesync::confirm(&rulesync::shared_undo_question(line))? {
                        return Ok(None);
                    }
                    let undone = client.undo_rules_skill_update(&line.id).await?;
                    let item = receipt(UpdatedKind::Rule, name, "taken out", None);
                    (Some(item), rulesync::shared_undone(&undone))
                }
                Change::RuleApplied(line) => {
                    let undone = client.undo_rules_applied(&line.id).await?;
                    // A change that still waited, or whose lines all stayed,
                    // moved no rule: the sentence alone says so.
                    let moved = !undone.waiting
                        && (undone.kind != AppliedChangeKind::Added || undone.count > 0);
                    // No address opens the rules list, so there is no Open line.
                    let item = moved.then(|| match undone.kind {
                        AppliedChangeKind::Added => {
                            receipt(UpdatedKind::Rule, name, "taken out", None)
                        }
                        AppliedChangeKind::TakenOut => {
                            receipt(UpdatedKind::Rule, name, put_back, None)
                        }
                        // The lines named are the new ones, which just went.
                        AppliedChangeKind::Changed => {
                            receipt(UpdatedKind::Rule, name, "change undone", None)
                        }
                    });
                    (item, rulesync::undone_message(&undone))
                }
                _ => unreachable!("pages and memories are handled above"),
            }
        }
    }))
}

fn listed(
    found: &[Candidate],
    not_read: &[String],
    find: Option<&str>,
    limit: usize,
    format: ResolvedFormat,
) -> Result<String> {
    let word = find.map(|word| word.trim().to_lowercase());
    let open: Vec<_> = found
        .iter()
        .filter(|change| change.closed.is_none())
        .filter(|change| {
            word.as_deref().is_none_or(|word| {
                change.name.to_lowercase().contains(word) || change.what.contains(word)
            })
        })
        .collect();
    let more = open.len().saturating_sub(limit);
    let shown = &open[..open.len() - more];
    if format == ResolvedFormat::Json {
        let list = UndoList {
            changes: shown
                .iter()
                .map(|change| ListedChange {
                    code: &change.code,
                    what: change.what,
                    name: &change.name,
                    at: change.at,
                    until: until(&change.until),
                })
                .collect(),
            more,
            not_read,
        };
        return Ok(format!("{}\n", serde_json::to_string_pretty(&list)?));
    }
    let mut out = String::new();
    if shown.is_empty() {
        out.push_str(&match find {
            Some(word) => format!("Nothing that can be undone matches \"{}\". Run `wenlan undo` to see everything.\n", one_line(word)),
            None => "Nothing to undo right now. Changes to pages, memories, rules and skills show here when they can be undone.\n".to_owned(),
        });
    } else {
        out.push_str("Can be undone, newest first. Undo one with `wenlan undo CODE`.\n\n");
    }
    for change in shown {
        out.push_str(&format!(
            "{}  {} · {}\n        \"{}\" · {}\n",
            change.code,
            change.what,
            day(change.at),
            short(&one_line(&change.name)),
            until(&change.until)
        ));
    }
    if more > 0 {
        out.push_str(&format!("\n{more} more. Narrow it with `wenlan undo --find WORD`, or see more with `--limit {}`.\n", open.len()));
    }
    for part in not_read {
        out.push_str(&format!("\nCould not read {}.\n", one_line(part)));
    }
    Ok(out)
}

pub(super) fn short(name: &str) -> String {
    const WIDTH: usize = 80;
    if name.chars().count() <= WIDTH {
        return name.to_owned();
    }
    let cut: String = name.chars().take(WIDTH - 1).collect();
    format!("{}…", cut.trim_end())
}

fn until(until: &Until) -> String {
    match until {
        Until::ChangesAgain => "until it changes again".into(),
        Until::NoLimit => "no time limit".into(),
        Until::Time(at) => format!("until {}", day(*at)),
    }
}

fn day(at: i64) -> String {
    chrono::DateTime::from_timestamp(at, 0)
        .map(|time| {
            time.with_timezone(&chrono::Local)
                .format("%b %-d, %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn undo_refusal_names_the_cause() {
        assert_eq!(confirm_undo_person(true, false, true, "abc").unwrap_err().to_string(), "This undo works only when you run it in a terminal. Run `wenlan undo abc` again without a pipe or redirect.");
        assert!(confirm_undo_person(false, true, true, "abc").unwrap_err().to_string().starts_with("Only you can undo this change. Run `wenlan undo abc` from your own terminal outside an AI session."));
    }

    fn item(version: i64, kind: &str, text: bool, from: Option<i64>) -> PageHistoryItem {
        serde_json::from_value(json!({
            "kind": kind, "version": version, "at": version * 10,
            "text": text.then_some("text"), "restored_from": from
        }))
        .unwrap()
    }

    fn row(action: &str, detail: &str, at: i64) -> wenlan_types::AgentActivityRow {
        serde_json::from_value(json!({
            "id": at, "timestamp": at, "agent_name": "a", "action": action,
            "memory_ids": "mem_1", "detail": detail, "memory_titles": []
        }))
        .unwrap()
    }

    #[test]
    fn ux_ask_5_a_shared_rule_has_the_code_its_card_uses() {
        let review = serde_json::from_value(json!({
            "items": [], "review_tools": {}, "shared_lines": [{
                "id": "sent:rule:1", "tool": "Claude Code", "tools": ["Codex"],
                "lines": ["- Use pnpm."], "at": 7
            }]
        }));
        let found = rule_changes(review.unwrap());
        assert_eq!(found[0].code, shared_rule_code("sent:rule:1", 7));
    }

    #[test]
    fn ux_cli_19_only_the_newest_page_change_is_undone() {
        let mut history = vec![
            item(2, "source_update", false, None),
            item(2, "ai_edit", true, None),
            item(1, "ai_edit", true, None),
        ];
        assert_eq!(page_undo(&history, 2, 2), Ok(1));
        history.push(item(3, "person_edit", true, None));
        assert_eq!(page_undo(&history, 3, 2), Err(Closed::ChangedAgain));
        history.push(item(4, "ai_edit", true, Some(1)));
        assert_eq!(page_undo(&history, 4, 2), Err(Closed::AlreadyUndone));
        let put_back = [
            item(4, "restored", true, None),
            item(3, "archived", false, None),
            item(2, "ai_edit", true, None),
            item(1, "ai_edit", true, None),
        ];
        assert_eq!(page_undo(&put_back, 4, 2), Err(Closed::PutBack));
        history[1].person_asked = Some("Put the lamps up.".into());
        assert_eq!(page_undo(&history, 2, 2), Err(Closed::PersonAsked));
        let only = [
            item(1, "ai_edit", false, None),
            item(2, "ai_edit", true, None),
        ];
        assert_eq!(page_undo(&only, 2, 2), Err(Closed::NoEarlierText));
    }

    #[test]
    fn ux_cli_19_a_rename_a_move_and_an_accepted_change_offer_no_undo() {
        let page: PageChange = serde_json::from_value(json!({
            "page_id": "page_1", "title": "Tea", "change_kind": "revised",
            "changed_at_ms": 60_000
        }))
        .unwrap();
        let changes = |writer: &str| {
            let mut history = vec![
                item(2, "ai_edit", true, None),
                item(1, "ai_edit", true, None),
            ];
            history[0].edited_by = Some(writer.into());
            history[1].edited_by = Some("agent_create".into());
            let mut revisions: ListPageRevisionsResponse = serde_json::from_value(json!({
                "page_id": "page_1", "current_version": 2, "user_edited": false, "entries": []
            }))
            .unwrap();
            revisions.history = history;
            page_changes(&page, &revisions)
        };
        for (writer, what, closed, next) in [
            (
                "title_rename",
                "page renamed",
                Closed::Renamed,
                "wenlan pages rename page_1",
            ),
            (
                "space_move",
                "page moved to another Space",
                Closed::Moved,
                "Ask your AI tool",
            ),
        ] {
            let found = changes(writer);
            assert_eq!((found.len(), found[0].what), (1, what));
            assert_eq!(found[0].by, None);
            assert_eq!(found[0].closed, Some(closed));
            let refused = pick(&found, &found[0].code, &[]).unwrap_err().to_string();
            assert!(refused.contains(next), "{refused}");
        }
        // A link that followed a rename is new text, so its undo stays.
        let links = changes("link_rename");
        assert_eq!(
            (links[0].by.as_deref(), &links[0].closed),
            (Some("wenlan"), &None)
        );
        assert!(changes("revision_accept").is_empty());
        assert_eq!(changes("agent_refresh")[0].closed, None);
    }

    #[test]
    fn ux_cli_19_forgotten_memory_is_listed_until_it_is_back() {
        let forgot = row("forget", "forgot \"Tea order\"", 1);
        let open = memory_changes(std::slice::from_ref(&forgot));
        assert_eq!((open.len(), open[0].name.as_str()), (1, "Tea order"));
        assert_eq!(open[0].closed, None);
        let back = memory_changes(&[row("memory_restore", "", 2), forgot.clone()]);
        assert_eq!(back[0].closed, Some(Closed::AlreadyUndone));
        let again = memory_changes(&[
            row("forget", "forgot \"Tea order\"", 3),
            row("memory_restore", "", 2),
            forgot.clone(),
        ]);
        assert_eq!((again.len(), again[0].closed.clone()), (1, None));
        let gone = memory_changes(&[row("forget", "destroyed \"Tea order\"", 2), forgot.clone()]);
        assert_eq!(
            (gone.len(), gone[0].closed.clone()),
            (1, Some(Closed::DeletedForGood))
        );
        // In the same second, the later row counts.
        let mut back = row("memory_restore", "", 1);
        back.id = forgot.id + 1;
        let back = memory_changes(&[forgot.clone(), back]);
        assert_eq!(back[0].closed, Some(Closed::AlreadyUndone));
        // Two memories whose codes are the same: neither is guessed.
        let twins = ["mem_000000001386", "mem_0000000074e8"].map(|id| {
            let mut row = forgot.clone();
            row.memory_ids = Some(id.into());
            row
        });
        let found = memory_changes(&twins);
        assert!(pick(&found, &found[0].code, &[]).is_err());
        // Also when one of them was deleted for good since.
        let mut gone = twins[0].clone();
        (gone.id, gone.timestamp) = (9, 9);
        gone.detail = Some("destroyed \"Tea order\"".into());
        let found = memory_changes(&[gone, twins[0].clone(), twins[1].clone()]);
        assert_eq!(found.len(), 2);
        let refused = pick(&found, &found[0].code, &[]).unwrap_err().to_string();
        assert!(refused.contains("More than one change"), "{refused}");
    }

    #[test]
    fn ux_cli_19_codes_are_never_guessed_and_the_list_says_the_next_step() {
        let mut found = memory_changes(&[row("forget", "forgot \"Tea order\"", 1)]);
        let code = found[0].code.clone();
        assert!(pick(&found, &format!(" {} ", code.to_uppercase()), &[]).is_ok());
        let unknown = pick(&found, "zzzzzz", &[]).unwrap_err().to_string();
        assert!(unknown.contains("Run `wenlan undo` to see"), "{unknown}");
        found.push(found[0].clone());
        assert!(pick(&found, &code, &[]).is_err());
        let table = ResolvedFormat::Table;
        let one = listed(&found, &[], None, 1, table).unwrap();
        assert!(
            one.contains(&code) && one.contains("no time limit"),
            "{one}"
        );
        assert!(one.contains("1 more. Narrow it"), "{one}");
        let none = listed(&found, &[], Some("coffee"), 20, table).unwrap();
        assert!(
            none.contains("Nothing that can be undone matches"),
            "{none}"
        );
    }

    /// The code an AI tool's reply gave for its skill save is the one listed,
    /// and the one other receipts print undoes the same change.
    #[test]
    fn ux_cli_19_a_skill_save_is_undone_by_the_code_its_reply_gave() {
        let id = "sent:skill:save:pack-light";
        let line = serde_json::json!({
            "id": id, "undo_code": "qd4yha", "name": "pack-light", "tool": "",
            "tools": ["Codex"], "from_ai_tool": true, "added": true, "at": 1,
        });
        let found = super::rule_changes(wenlan_types::rulesync::RulesReviewList {
            sent: vec![serde_json::from_value(line).unwrap()],
            ..Default::default()
        });
        assert_eq!(found[0].code, "qd4yha");
        for code in ["qd4yha", &super::undo_code("rules", id, 0)] {
            assert_eq!(super::pick(&found, code, &[]).unwrap().name, "pack-light");
        }
    }
}
