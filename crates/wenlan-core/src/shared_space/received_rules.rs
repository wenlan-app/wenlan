// SPDX-License-Identifier: Apache-2.0
//! The team Rules a teammate's computer receives: after each round that
//! follows a team ([`super::follow::follow_teams`]), this computer asks the
//! team server for the team's approved Rules pages this member may read and
//! keeps the answer in a file of its own per team under the data root
//! ([`DIR`]), named from a digest of the team's address. The file is
//! written and removed only under the sharing settings' lock, and only while
//! the membership it was fetched for is still the current one.
//!
//! The last answer is kept while the server cannot be reached, and dropped
//! when the server refuses the member key or the person leaves the team.
//! A page with a line that looks like a password or key, or one larger
//! than a stored page version may be, is kept out, with the reason and
//! without its text. Nothing here is written into AI tools' files.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use wenlan_types::team::{
    TeamMemberRulesScope, TeamRulesPlace, TeamRulesReceived, TeamRulesReceivedScope,
    TeamRulesReceivedTeam, TeamRulesRefusal, TeamRulesRefusedScope, TeamRulesRepository,
};

use super::remote::{self, RulesAnswer, SyncError};
use super::{change_settings, read_settings};
use crate::error::WenlanError;
use crate::rulesync_team;

/// The folder, beside the sharing settings, that holds one file per team.
pub(super) const DIR: &str = "team-rules-received";

/// One team's Rules as this computer last received them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct ReceivedRules {
    /// The team server's address, so a file is only read for its own team.
    url: String,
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

/// The file of the team at `url`: a digest of the address, never its text.
fn file_for(settings_path: &Path, url: &str) -> PathBuf {
    settings_path
        .with_file_name(DIR)
        .join(format!("{:x}.json", Sha256::digest(url.as_bytes())))
}

/// What this computer keeps from the team at `url`, if anything. A file
/// that cannot be read as one is treated as none.
fn load(settings_path: &Path, url: &str) -> Result<Option<ReceivedRules>, WenlanError> {
    let file = file_for(settings_path, url);
    let text = match std::fs::read_to_string(&file) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    match serde_json::from_str::<ReceivedRules>(&text) {
        Ok(kept) if kept.url == url => Ok(Some(kept)),
        Ok(_) => Ok(None),
        Err(error) => {
            log::warn!("[shared_space] team {url}: received team Rules unreadable: {error}");
            Ok(None)
        }
    }
}

/// Writes `kept` as the team's file, in one step. Call only under the
/// settings lock.
fn write(settings_path: &Path, kept: &ReceivedRules) -> Result<(), WenlanError> {
    use std::io::Write;
    let file = file_for(settings_path, &kept.url);
    let dir = file
        .parent()
        .ok_or_else(|| WenlanError::Validation(format!("no folder for {}", file.display())))?;
    std::fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(serde_json::to_string_pretty(kept)?.as_bytes())?;
    tmp.flush()?;
    tmp.persist(&file)
        .map_err(|error| WenlanError::Io(error.error))?;
    Ok(())
}

/// Asks the team server at `url` for the team's Rules, as `member_id` with
/// `key`, and keeps the answer. Called only after the server just answered
/// who `key` belongs to.
pub(super) async fn refresh(settings_path: &Path, url: &str, key: &str, member_id: &str) {
    let etag = load(settings_path, url)
        .ok()
        .flatten()
        .filter(|kept| kept.member_id == member_id)
        .and_then(|kept| kept.etag);
    let answer = remote::library_rules(url, key, etag.as_deref()).await;
    if let Err(error) = &answer {
        log::debug!("[shared_space] team {url}: team Rules not received this time: {error}");
    }
    if let Err(error) = keep(settings_path, url, key, member_id, answer, now()) {
        log::warn!("[shared_space] team {url}: received team Rules not kept: {error}");
    }
}

/// Keeps what the server at `url` answered to `key` as `member_id`, only
/// while this computer is still on the team with that key as that member:
/// an answer that arrives after the person left, joined again or became
/// another member is dropped.
fn keep(
    settings_path: &Path,
    url: &str,
    key: &str,
    member_id: &str,
    answer: Result<RulesAnswer, SyncError>,
    at: String,
) -> Result<(), WenlanError> {
    change_settings(settings_path, |store| {
        let current = store
            .memberships
            .get(url)
            .is_some_and(|membership| membership.key == key && membership.member_id == member_id);
        if !current {
            return (false, Ok(()));
        }
        let kept = (|| {
            let before = load(settings_path, url)?.filter(|before| before.member_id == member_id);
            match keep_answer(before.as_ref(), url, member_id, answer, at) {
                Some(next) if before.as_ref() == Some(&next) => Ok(()),
                Some(next) => write(settings_path, &next),
                None => forget(settings_path, url).map(|_| ()),
            }
        })();
        (false, kept)
    })?
}

/// What to keep after the server answered, given what was kept `before`;
/// `None` when nothing is to be kept.
fn keep_answer(
    before: Option<&ReceivedRules>,
    url: &str,
    member_id: &str,
    answer: Result<RulesAnswer, SyncError>,
    at: String,
) -> Option<ReceivedRules> {
    let empty = || ReceivedRules {
        url: url.to_string(),
        member_id: member_id.to_string(),
        etag: None,
        fetched_at: None,
        reachable: false,
        scopes: Vec::new(),
        refused: Vec::new(),
    };
    let fresh = |etag: Option<String>, scopes: Vec<TeamMemberRulesScope>| {
        let (scopes, refused) = screen(scopes);
        ReceivedRules {
            etag: etag.filter(|etag| is_plain_tag(etag)),
            fetched_at: Some(at.clone()),
            reachable: true,
            scopes,
            refused,
            ..empty()
        }
    };
    match answer {
        Ok(RulesAnswer::Rules(rules)) => Some(fresh(Some(rules.etag), rules.scopes)),
        Ok(RulesAnswer::NotServed) => Some(fresh(None, Vec::new())),
        Ok(RulesAnswer::Unchanged) => {
            // A 304 to a tag this computer no longer has: nothing to keep.
            let mut kept = before?.clone();
            kept.fetched_at = Some(at);
            kept.reachable = true;
            Some(kept)
        }
        Err(SyncError::Revoked(_) | SyncError::Refused(_)) => None,
        Err(_) => {
            let mut kept = before.cloned().unwrap_or_else(empty);
            kept.reachable = false;
            Some(kept)
        }
    }
}

/// The team server at `url` could not be reached: what was received before
/// stays, marked as such.
pub(super) fn mark_unreachable(settings_path: &Path, url: &str) {
    let marked = change_settings(settings_path, |_| {
        let marked = (|| match load(settings_path, url)? {
            Some(mut kept) if kept.reachable => {
                kept.reachable = false;
                write(settings_path, &kept)
            }
            _ => Ok(()),
        })();
        (false, marked)
    });
    if let Err(error) = marked.and_then(|marked| marked) {
        log::warn!("[shared_space] team {url}: received team Rules not marked: {error}");
    }
}

/// An ETag is sent back in a header: only a plain digest is kept.
fn is_plain_tag(tag: &str) -> bool {
    !tag.is_empty() && tag.len() <= 128 && tag.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

/// Keeps out a page whose text (or Space name) looks like a password or
/// key, and a page larger than a stored page version may be
/// ([`remote::MAX_VERSION_BYTES`]). The team-wide page comes first, then
/// the Spaces' pages by name. A page whose place does not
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
        } else if scope.markdown.len() > remote::MAX_VERSION_BYTES {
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
            None => kept.push(scope),
        }
    }
    (kept, refused)
}

/// Removes what was received from the team at `url`; whether there was any.
/// Call only under the settings lock.
pub(super) fn forget(settings_path: &Path, url: &str) -> Result<bool, WenlanError> {
    match std::fs::remove_file(file_for(settings_path, url)) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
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
    // Only the teams this computer is on now, each with what it received
    // as the member it is now.
    let mut teams: BTreeMap<&str, Option<ReceivedRules>> = BTreeMap::new();
    for (url, membership) in &store.memberships {
        let kept = load(settings_path, url)?.filter(|kept| kept.member_id == membership.member_id);
        teams.insert(url.as_str(), kept);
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
            fetched_at: kept.as_ref().and_then(|kept| kept.fetched_at.clone()),
            reachable: kept.as_ref().is_some_and(|kept| kept.reachable),
            scopes: kept
                .as_ref()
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
                .as_ref()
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
    Ok(TeamRulesReceived {
        teams,
        hosts_team: false,
    })
}

#[cfg(test)]
#[path = "received_rules_test.rs"]
mod tests;
