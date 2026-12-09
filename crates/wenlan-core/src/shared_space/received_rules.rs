// SPDX-License-Identifier: Apache-2.0
//! The team Rules a teammate's computer receives: after each round that
//! follows a team ([`super::follow::follow_teams`]), this computer asks the
//! team server for the team's approved Rules pages this member may read and
//! keeps the answer, one per team, in the settings store.
//!
//! The last answer is kept while the server cannot be reached, and dropped
//! when the server refuses the member key or the person leaves the team.
//! A page with a line that looks like a password or key, or one past what
//! this computer keeps, is kept out, with the reason and without its text.
//! Nothing here is written into AI tools' files.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};
use wenlan_types::team::{
    TeamMemberRulesScope, TeamRulesPlace, TeamRulesReceived, TeamRulesReceivedScope,
    TeamRulesReceivedTeam, TeamRulesRefusal, TeamRulesRefusedScope, TeamRulesRepository,
};

use super::remote::{self, RulesAnswer, SyncError};
use super::{change_settings, read_settings, SettingsStore};
use crate::error::WenlanError;
use crate::rulesync_team;

/// The most bytes of team Rules text this computer keeps for one team, all
/// its pages together. The team-wide page counts first, then each Space's
/// page by name; a page past it is kept out.
pub const RECEIVED_RULES_TOTAL_MAX: usize = 256 * 1024;

/// One team's Rules as this computer last received them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct ReceivedRules {
    /// The member they were received as; another member's are not shown.
    member_id: String,
    /// The server's ETag of the pages received, sent back to ask whether
    /// anything changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    etag: Option<String>,
    /// When the server last answered with the team's Rules.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fetched_at: Option<String>,
    /// Whether the server could be reached the last time it was asked.
    #[serde(default)]
    reachable: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    scopes: Vec<TeamMemberRulesScope>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    refused: Vec<RefusedScope>,
}

/// A page kept out: where it applies and why, never its text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct RefusedScope {
    space: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    space_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    repo_id: Option<String>,
    reason: TeamRulesRefusal,
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}

/// Asks the team server at `url` for the team's Rules, as `member_id` with
/// `key`, and keeps the answer. Called only after the server just answered
/// who `key` belongs to.
pub(super) async fn refresh(settings_path: &Path, url: &str, key: &str, member_id: &str) {
    let etag = read_settings(settings_path).ok().and_then(|store| {
        store
            .received_rules
            .get(url)
            .filter(|kept| kept.member_id == member_id)
            .and_then(|kept| kept.etag.clone())
    });
    let answer = remote::library_rules(url, key, etag.as_deref()).await;
    if let Err(error) = &answer {
        log::debug!("[shared_space] team {url}: team Rules not received this time: {error}");
    }
    let kept = change_settings(settings_path, |store| {
        // A newer key for this team (joined again) wins over this answer.
        if store
            .memberships
            .get(url)
            .is_some_and(|membership| membership.key != key)
        {
            return (false, ());
        }
        let changed = keep_answer(store, url, member_id, answer, now());
        (changed, ())
    });
    if let Err(error) = kept {
        log::warn!("[shared_space] team {url}: received team Rules not kept: {error}");
    }
}

/// Puts what the server answered into `store`; whether anything changed.
fn keep_answer(
    store: &mut SettingsStore,
    url: &str,
    member_id: &str,
    answer: Result<RulesAnswer, SyncError>,
    at: String,
) -> bool {
    let fresh = |etag: Option<String>, scopes: Vec<TeamMemberRulesScope>| {
        let (scopes, refused) = screen(scopes);
        ReceivedRules {
            member_id: member_id.to_string(),
            etag: etag.filter(|etag| is_plain_tag(etag)),
            fetched_at: Some(at.clone()),
            reachable: true,
            scopes,
            refused,
        }
    };
    let next = match answer {
        Ok(RulesAnswer::Rules(rules)) => fresh(Some(rules.etag), rules.scopes),
        Ok(RulesAnswer::NotServed) => fresh(None, Vec::new()),
        Ok(RulesAnswer::Unchanged) => {
            let Some(mut kept) = store
                .received_rules
                .get(url)
                .filter(|kept| kept.member_id == member_id)
                .cloned()
            else {
                return false;
            };
            kept.fetched_at = Some(at);
            kept.reachable = true;
            kept
        }
        Err(SyncError::Revoked(_) | SyncError::Refused(_)) => {
            return store.received_rules.remove(url).is_some();
        }
        Err(_) => {
            let mut kept = store
                .received_rules
                .get(url)
                .filter(|kept| kept.member_id == member_id)
                .cloned()
                .unwrap_or_else(|| ReceivedRules {
                    member_id: member_id.to_string(),
                    etag: None,
                    fetched_at: None,
                    reachable: false,
                    scopes: Vec::new(),
                    refused: Vec::new(),
                });
            kept.reachable = false;
            kept
        }
    };
    if store.received_rules.get(url) == Some(&next) {
        return false;
    }
    store.received_rules.insert(url.to_string(), next);
    true
}

/// The team server at `url` could not be reached: what was received before
/// stays, marked as such.
pub(super) fn mark_unreachable(settings_path: &Path, url: &str) {
    let marked = change_settings(settings_path, |store| {
        let Some(kept) = store.received_rules.get_mut(url) else {
            return (false, ());
        };
        let changed = kept.reachable;
        kept.reachable = false;
        (changed, ())
    });
    if let Err(error) = marked {
        log::warn!("[shared_space] team {url}: received team Rules not marked: {error}");
    }
}

/// An ETag is sent back in a header: only a plain digest is kept.
fn is_plain_tag(tag: &str) -> bool {
    !tag.is_empty() && tag.len() <= 128 && tag.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

/// Keeps out a page whose text (or Space name) looks like a password or
/// key, and the pages past [`RECEIVED_RULES_TOTAL_MAX`]. The team-wide page
/// counts first, then the Spaces' pages by name. A page whose place does not
/// make sense (the team-wide page with a Space id, a Space's without one)
/// or that repeats a place is dropped.
fn screen(mut scopes: Vec<TeamMemberRulesScope>) -> (Vec<TeamMemberRulesScope>, Vec<RefusedScope>) {
    scopes.sort_by(|a, b| {
        (a.space != rulesync_team::SPACE, &a.space, &a.space_id).cmp(&(
            b.space != rulesync_team::SPACE,
            &b.space,
            &b.space_id,
        ))
    });
    let mut places = BTreeSet::new();
    let mut total = 0usize;
    let mut kept = Vec::new();
    let mut refused = Vec::new();
    for scope in scopes {
        let everywhere = scope.space == rulesync_team::SPACE;
        if everywhere == scope.space_id.is_some() || !places.insert(scope.space_id.clone()) {
            log::warn!("[shared_space] a received team Rules page with no clear place was dropped");
            continue;
        }
        let reason = if rulesync_team::name_looks_secret(&scope.space)
            || crate::rulesync_personal::reject_secret_lines(&scope.markdown).is_err()
        {
            Some(TeamRulesRefusal::KeyLike)
        } else if total + scope.markdown.len() > RECEIVED_RULES_TOTAL_MAX {
            Some(TeamRulesRefusal::TooLarge)
        } else {
            None
        };
        match reason {
            Some(reason) => refused.push(RefusedScope {
                // A key-like Space name is not kept either.
                space: if rulesync_team::name_looks_secret(&scope.space) {
                    String::new()
                } else {
                    scope.space
                },
                space_id: scope.space_id,
                repo_id: scope.repo_id,
                reason,
            }),
            None => {
                total += scope.markdown.len();
                kept.push(scope);
            }
        }
    }
    (kept, refused)
}

/// Removes what was received from the team at `url`; whether there was any.
pub(super) fn forget(store: &mut SettingsStore, url: &str) -> bool {
    store.received_rules.remove(url).is_some()
}

/// The team Rules this computer last received from each team it is on, and
/// where each page applies. `repos_here` are the repositories (by
/// [`rulesync_team::repo_identity`]) this computer has a copy of; Spaces
/// bound to a repository here are added to them.
pub fn received_rules_at(
    settings_path: &Path,
    repos_here: &BTreeSet<String>,
) -> Result<TeamRulesReceived, WenlanError> {
    let store = read_settings(settings_path)?;
    let mut repos = repos_here.clone();
    repos.extend(
        crate::repo_wiki::load_bindings_at(&settings_path.with_file_name("repo-wiki.json"))
            .unwrap_or_default()
            .into_iter()
            .filter_map(|binding| {
                binding
                    .remote_url
                    .as_deref()
                    .and_then(rulesync_team::repo_identity)
            }),
    );
    let mut teams: BTreeMap<&str, Option<&ReceivedRules>> = store
        .memberships
        .keys()
        .map(|url| (url.as_str(), None))
        .collect();
    for (url, kept) in &store.received_rules {
        let current = store
            .memberships
            .get(url)
            .is_none_or(|membership| membership.member_id == kept.member_id);
        if current {
            teams.insert(url.as_str(), Some(kept));
        }
    }
    let place = |space: &str, repo_id: Option<&str>| {
        if space == rulesync_team::SPACE {
            return TeamRulesPlace::Everywhere;
        }
        TeamRulesPlace::Project {
            space: space.to_string(),
            repository: match repo_id {
                None => TeamRulesRepository::NotLinked,
                Some(id) if repos.contains(id) => TeamRulesRepository::Here,
                Some(_) => TeamRulesRepository::NotHere,
            },
        }
    };
    let teams = teams
        .into_iter()
        .map(|(url, kept)| TeamRulesReceivedTeam {
            team: store.teams.get(url).and_then(|team| team.name.clone()),
            url: url.to_string(),
            fetched_at: kept.and_then(|kept| kept.fetched_at.clone()),
            reachable: kept.is_some_and(|kept| kept.reachable),
            scopes: kept
                .map(|kept| kept.scopes.as_slice())
                .unwrap_or_default()
                .iter()
                .map(|scope| TeamRulesReceivedScope {
                    place: place(&scope.space, scope.repo_id.as_deref()),
                    markdown: scope.markdown.clone(),
                    approved_at: scope.approved_at.clone(),
                })
                .collect(),
            refused: kept
                .map(|kept| kept.refused.as_slice())
                .unwrap_or_default()
                .iter()
                .map(|scope| TeamRulesRefusedScope {
                    place: if scope.space_id.is_none() {
                        TeamRulesPlace::Everywhere
                    } else {
                        place(&scope.space, scope.repo_id.as_deref())
                    },
                    reason: scope.reason,
                })
                .collect(),
        })
        .collect();
    Ok(TeamRulesReceived { teams })
}

#[cfg(test)]
#[path = "received_rules_test.rs"]
mod tests;
