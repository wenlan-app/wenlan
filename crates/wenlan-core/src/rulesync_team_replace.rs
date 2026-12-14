// SPDX-License-Identifier: Apache-2.0
//! What sharing one of the owner's own rules again would replace in the
//! team's copy: the change from the team's copy to the owner's text, and
//! each teammate's change the owner accepted there that it would drop
//! (UX-RULE-SHARE-1). The terminal and the web read the same answer.

use std::collections::{BTreeSet, HashMap};

use wenlan_types::team::{TeamRuleGroupChange, TeamRuleReplace, TeamRuleUndone};

use super::{approved_proposal, check_approved, group_changes, rule_groups, HostSharedScope};
use crate::shared_space::version;
use crate::team::TeamFile;

/// A teammate's offer the owner accepted into a Rules page: who, when, and
/// each group of rules it changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcceptedChange {
    pub author_name: Option<String>,
    pub accepted_at: String,
    pub changes: Vec<TeamRuleGroupChange>,
}

/// The teammates' offers accepted into `page`, oldest first. The owner's
/// own changes (shares and proposals) are not teammates' changes.
pub(super) fn accepted_changes(
    file: &TeamFile,
    owner: &str,
    history: &version::FolderRead,
    page: &str,
) -> Vec<AcceptedChange> {
    let versions = history
        .pages
        .get(page)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let proposals = history
        .proposals
        .get(page)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let bodies: HashMap<&str, &str> = versions
        .iter()
        .map(|version| (version.sha.as_str(), version.page.body.as_str()))
        .collect();
    let body_of = |sha: &str| bodies.get(sha).copied();
    let mut accepted: Vec<AcceptedChange> = versions
        .iter()
        .filter(|version| check_approved(version, page).is_ok())
        .filter_map(|version| {
            let id = approved_proposal(version)?;
            let proposal = proposals.iter().find(|proposal| proposal.sha == id)?;
            let author = &proposal.meta.author.member;
            if author == owner {
                return None;
            }
            let before = body_of(proposal.meta.parent.as_deref()?)?;
            Some(AcceptedChange {
                author_name: file
                    .members
                    .iter()
                    .find(|member| &member.id == author)
                    .map(|member| member.name.clone()),
                accepted_at: version.meta.ts.clone(),
                changes: group_changes(before, &proposal.page.body),
            })
        })
        .collect();
    // By time, not by how the time is written; a time that cannot be read
    // goes last.
    accepted.sort_by_key(|change| {
        let at = version::ts_key(&change.accepted_at);
        (at.is_none(), at)
    });
    accepted
}

/// For each of the person's own rules (`personal`) whose heading the
/// team's page in `scope` has once, with other text: what sharing it again
/// would replace.
pub fn replacing(scope: &HostSharedScope, personal: &str) -> Vec<TeamRuleReplace> {
    let team = rule_groups(&scope.markdown);
    rule_groups(personal)
        .into_iter()
        .filter_map(|group| {
            let heading = group.heading?;
            let mut there = team
                .iter()
                .filter(|team| team.heading.as_deref() == Some(heading.as_str()));
            let copy = match (there.next(), there.next()) {
                (Some(copy), None) => copy,
                _ => return None,
            };
            (copy.body != group.body)
                .then(|| replace(&heading, &copy.body, &group.body, &scope.accepted))
        })
        .collect()
}

/// What putting `text` in place of the team's copy `copy` of the rule
/// under `heading` replaces.
pub fn replace(
    heading: &str,
    copy: &str,
    text: &str,
    accepted: &[AcceptedChange],
) -> TeamRuleReplace {
    let ended = |text: &str| {
        if text.is_empty() || text.ends_with('\n') {
            text.to_string()
        } else {
            format!("{text}\n")
        }
    };
    let diff = crate::rulesync_personal::describe_personal_file_change(
        DIFF_LABEL,
        &ended(copy),
        &ended(text),
    );
    let undoes = accepted
        .iter()
        .filter(|change| {
            change
                .changes
                .iter()
                .any(|group| group.heading.as_deref() == Some(heading) && drops(group, copy, text))
        })
        .map(|change| TeamRuleUndone {
            author_name: change.author_name.clone(),
            accepted_at: change.accepted_at.clone(),
        })
        .collect();
    TeamRuleReplace {
        heading: heading.to_string(),
        text: text.to_string(),
        diff,
        undoes,
    }
}

/// The name the diff gives the text it changes. The Rules page's diff
/// view shows no file name for it.
const DIFF_LABEL: &str = "shared";

/// The lines of a rules text that say something, as they read.
fn said(text: &str) -> BTreeSet<&str> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect()
}

/// Whether putting `text` in place of the team's copy `copy` drops what
/// the accepted `change` did there: the copy holds a line the change
/// added that `text` has not, or lacks a line the change took out that
/// `text` brings back; for a change that only moved lines, the copy still
/// reads as it left it and `text` reads otherwise.
fn drops(change: &TeamRuleGroupChange, copy: &str, text: &str) -> bool {
    let (before, after) = (said(&change.before), said(&change.after));
    // A change that only moved lines (the same lines before and after) is
    // dropped when the copy still reads as it left it and `text` does not.
    if before == after && !after.is_empty() {
        return change.after.trim() == copy.trim() && copy.trim() != text.trim();
    }
    let (copy, text) = (said(copy), said(text));
    after
        .difference(&before)
        .any(|line| copy.contains(line) && !text.contains(line))
        || before
            .difference(&after)
            .any(|line| !copy.contains(line) && text.contains(line))
}

/// The terminal's line for a teammate's change a share again would drop:
/// "This undoes Amy's change you accepted on Dec 9." The web says the same
/// in the person's language.
pub fn undone_sentence(undone: &TeamRuleUndone) -> String {
    let who = match undone.author_name.as_deref() {
        Some(name) => format!("{name}'s"),
        None => "a teammate's".to_string(),
    };
    match chrono::DateTime::parse_from_rfc3339(&undone.accepted_at) {
        Ok(when) => {
            let when = when.with_timezone(&chrono::Local);
            let date =
                if when.format("%Y").to_string() == chrono::Local::now().format("%Y").to_string() {
                    when.format("%b %-d").to_string()
                } else {
                    when.format("%b %-d, %Y").to_string()
                };
            format!("This undoes {who} change you accepted on {date}.")
        }
        Err(_) => format!("This undoes {who} change you accepted earlier."),
    }
}

#[cfg(test)]
#[path = "rulesync_team_replace_test.rs"]
mod tests;
