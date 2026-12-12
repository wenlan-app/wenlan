// SPDX-License-Identifier: Apache-2.0
//! A teammate's computer offers a change to one of a team's Rules pages:
//! the whole new text goes to the team server with the member key, and
//! waits there for the owner's decision. Nothing changes before the owner
//! accepts. The offer names the page version it changes, from the team
//! Rules this computer last received ([`super::received_rules`]); when the
//! page moved on since, the server refuses it as out of date, and this
//! computer reads the team's Rules once more so the refusal carries the
//! current text to redraft from.

use std::path::Path;

use wenlan_types::team::{
    team_choice, TeamRulesHostDecision, TeamRulesHostProposal, TeamRulesOffer,
    TeamRulesOfferAnswer, TeamRulesOfferCode, TeamRulesOfferOutcome,
};

use super::read_settings;
use super::received_rules::{self, choose_team, hosted_team_id, load};
use super::remote::{self, OfferReply, ReviewReply, SyncError};
use crate::error::WenlanError;
use crate::rulesync_team;

/// The refusal on the computer that hosts the team: its Rules change there.
pub use wenlan_types::team::team_choice::OFFER_ON_THE_HOST;

/// The team membership an offer goes through.
pub(super) struct Chosen {
    pub(super) url: String,
    pub(super) name: Option<String>,
    pub(super) key: String,
    pub(super) member_id: String,
}

/// The team `team` names (by name or address), among the teams this
/// computer is on as a member; with no name, the only one. With `offer_id`
/// and no name, the team whose received list holds that offer is chosen
/// first. The team this computer hosts is not one of them: naming it, or
/// naming none on a host that is on no other team, is refused with
/// [`OFFER_ON_THE_HOST`]. A host that is also on another team offers there.
pub(super) fn choose(
    settings_path: &Path,
    team: Option<&str>,
    offer_id: Option<&str>,
) -> Result<Chosen, WenlanError> {
    let store = read_settings(settings_path)?;
    let hosted = hosted_team_id(settings_path);
    let hosted_name = hosted
        .is_some()
        .then(|| crate::team::read_team(&rulesync_team::team_path(settings_path)).ok())
        .flatten()
        .and_then(|file| file.name);
    let mut teams = Vec::new();
    let mut hosted_url = None;
    for url in store.memberships.keys() {
        let info = store.teams.get(url);
        if info.is_some_and(|info| Some(&info.id) == hosted.as_ref()) {
            hosted_url = Some(url.clone());
            continue;
        }
        teams.push((url.clone(), info.and_then(|info| info.name.clone())));
    }
    let named = team.map(str::trim).filter(|team| !team.is_empty());
    if named.is_none() {
        if let Some(id) = offer_id {
            let holding: Vec<_> = teams
                .iter()
                .filter(|(url, _)| {
                    load(settings_path, url)
                        .ok()
                        .flatten()
                        .is_some_and(|kept| kept.has_offer(id))
                })
                .cloned()
                .collect();
            if holding.len() == 1 {
                teams = holding;
            }
        }
    }
    let on_the_host = || WenlanError::Validation(OFFER_ON_THE_HOST.into());
    if teams.is_empty() && (hosted.is_some() || hosted_url.is_some()) {
        return Err(on_the_host());
    }
    let (url, name) = match choose_team(&teams, named) {
        Err(WenlanError::NotFound(_))
            if named.is_some_and(|wanted| {
                let same_name = |name: &str| name.trim().eq_ignore_ascii_case(wanted);
                hosted_name.as_deref().is_some_and(same_name)
                    || hosted_url.as_deref().is_some_and(|url| {
                        url.trim_end_matches('/') == wanted.trim_end_matches('/')
                            || store
                                .teams
                                .get(url)
                                .and_then(|info| info.name.as_deref())
                                .is_some_and(same_name)
                    })
            }) =>
        {
            return Err(on_the_host())
        }
        chosen => chosen?,
    };
    let membership = &store.memberships[&url];
    Ok(Chosen {
        key: membership.key.clone(),
        member_id: membership.member_id.clone(),
        url,
        name,
    })
}

/// `space` as the team server names the page: `everyone` (also written
/// `Everywhere`) for the team-wide page, else a received Space's name in
/// its own case.
fn page_name<'a>(received: impl Iterator<Item = &'a str> + Clone, space: &str) -> String {
    let space = space.trim();
    if received.clone().any(|name| name == space) {
        return space.to_string();
    }
    if space.eq_ignore_ascii_case(rulesync_team::SPACE) || space.eq_ignore_ascii_case("everywhere")
    {
        return rulesync_team::SPACE.to_string();
    }
    let alike: Vec<_> = received
        .filter(|name| name.eq_ignore_ascii_case(space))
        .collect();
    match alike.as_slice() {
        [one] => one.to_string(),
        _ => space.to_string(),
    }
}

/// A send the team server did not take, as one fixed sentence with the
/// next step: the server's own words name its address, so they stay in the
/// log.
fn failed(error: SyncError) -> WenlanError {
    log::warn!("[shared_space] team rules offer not sent: {error}");
    WenlanError::Validation(
        match error {
            SyncError::Revoked(_) => team_choice::MEMBER_KEY_REVOKED,
            // Only a server from before members' offers refuses the paths.
            SyncError::Refused(_) => team_choice::TEAM_SERVER_TOO_OLD,
            SyncError::Unavailable(_) | SyncError::OutdatedHost(_) => {
                team_choice::TEAM_SERVER_UNREACHABLE
            }
        }
        .into(),
    )
}

/// Offers `markdown` as the whole new text of `space`'s Rules page
/// (`everyone` for the team-wide page) of the team `team` names. The page
/// version it changes is the one this computer last received. `by_ai_tool`
/// says the person's AI tool sends it (a label for the owner). On an
/// out-of-date refusal this computer reads the team's Rules once more and
/// the refusal carries the page's text now.
pub async fn offer_team_rules(
    settings_path: &Path,
    team: Option<&str>,
    space: &str,
    markdown: &str,
    by_ai_tool: bool,
) -> Result<TeamRulesOfferAnswer, WenlanError> {
    let chosen = choose(settings_path, team, None)?;
    let kept =
        load(settings_path, &chosen.url)?.filter(|kept| kept.member_id() == chosen.member_id);
    let space = match &kept {
        Some(kept) => page_name(kept.spaces(), space),
        None => page_name(std::iter::empty(), space),
    };
    let base = kept
        .as_ref()
        .and_then(|kept| kept.scope(&space))
        .map(|scope| scope.revision.clone())
        .filter(|revision| !revision.is_empty());
    let offer = TeamRulesOffer {
        space: space.clone(),
        base,
        markdown: markdown.to_string(),
        by_ai_tool,
    };
    let reply = remote::offer_rules(&chosen.url, &chosen.key, &offer)
        .await
        .map_err(failed)?;
    // What the member sees next (their offer, or the page now) comes from
    // the team's Rules read again.
    received_rules::refresh(settings_path, &chosen.url, &chosen.key, &chosen.member_id).await;
    let outcome = match reply {
        OfferReply::Done(receipt) => TeamRulesOfferOutcome::Sent {
            id: receipt.id,
            space: receipt.space,
        },
        OfferReply::Refused(refusal) => {
            let current_markdown = (refusal.code == TeamRulesOfferCode::Stale)
                .then(|| load(settings_path, &chosen.url).ok().flatten())
                .flatten()
                .filter(|kept| kept.member_id() == chosen.member_id)
                .and_then(|kept| kept.scope(&space).map(|scope| scope.markdown.clone()));
            TeamRulesOfferOutcome::Refused {
                code: refusal.code,
                error: refusal.error,
                current_markdown,
            }
        }
    };
    Ok(TeamRulesOfferAnswer {
        team: chosen.name,
        url: chosen.url,
        by_ai_tool,
        outcome,
    })
}

/// Takes back the member's own offer `id` that still waits for the owner.
/// `team` may be left out when this computer is on one team, or when the
/// offer is in the list this computer last received.
pub async fn withdraw_team_offer(
    settings_path: &Path,
    team: Option<&str>,
    id: &str,
    by_ai_tool: bool,
) -> Result<TeamRulesOfferAnswer, WenlanError> {
    let chosen = choose(settings_path, team, Some(id))?;
    let reply = remote::withdraw_rules_offer(&chosen.url, &chosen.key, id)
        .await
        .map_err(failed)?;
    received_rules::refresh(settings_path, &chosen.url, &chosen.key, &chosen.member_id).await;
    let outcome = match reply {
        OfferReply::Done(receipt) => TeamRulesOfferOutcome::Withdrawn {
            id: receipt.id,
            space: receipt.space,
        },
        OfferReply::Refused(refusal) => TeamRulesOfferOutcome::Refused {
            code: refusal.code,
            error: refusal.error,
            current_markdown: None,
        },
    };
    Ok(TeamRulesOfferAnswer {
        team: chosen.name,
        url: chosen.url,
        by_ai_tool,
        outcome,
    })
}

// ── The owner or an admin decides offered changes from their own computer

/// The teams this computer decides offered changes for, hosted elsewhere:
/// its owner manages the team from here, or the owner made this person an
/// admin, as the team server last said. The server checks again on every
/// call, so a flag out of date here only asks for a list it then refuses.
/// The team this computer hosts decides on its own files, not here.
fn governed(settings_path: &Path) -> Result<Vec<Chosen>, WenlanError> {
    let store = read_settings(settings_path)?;
    let hosted = hosted_team_id(settings_path);
    Ok(store
        .memberships
        .iter()
        .filter(|(url, membership)| {
            (membership.owner || membership.admin)
                && store
                    .teams
                    .get(*url)
                    .is_none_or(|info| Some(&info.id) != hosted.as_ref())
        })
        .map(|(url, membership)| Chosen {
            url: url.clone(),
            // Every offer from a team hosted elsewhere carries a name, so
            // it is never taken for one hosted here: the server's host
            // stands in for a team with none, as when following a Space.
            name: Some(
                store
                    .teams
                    .get(url)
                    .and_then(|info| info.name.as_deref())
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| {
                        reqwest::Url::parse(url)
                            .ok()
                            .and_then(|parsed| parsed.host_str().map(str::to_string))
                            .unwrap_or_else(|| url.clone())
                    }),
            ),
            key: membership.key.clone(),
            member_id: membership.member_id.clone(),
        })
        .collect())
}

/// Whether this computer decides offered changes for a team hosted
/// elsewhere.
pub fn decides_elsewhere(settings_path: &Path) -> Result<bool, WenlanError> {
    Ok(!governed(settings_path)?.is_empty())
}

/// A review call the team server did not answer, as one fixed sentence.
fn review_failed(error: SyncError) -> WenlanError {
    log::warn!("[shared_space] team rules review not reached: {error}");
    WenlanError::Validation(
        match error {
            SyncError::Revoked(_) => team_choice::REVIEW_KEY_REVOKED,
            SyncError::Refused(_) => team_choice::TEAM_SERVER_TOO_OLD_TO_DECIDE,
            SyncError::Unavailable(_) | SyncError::OutdatedHost(_) => {
                team_choice::REVIEW_UNREACHABLE
            }
        }
        .into(),
    )
}

/// The server's own refusal of a decision, by its status.
fn review_refused(status: u16, error: String) -> WenlanError {
    use wenlan_types::team::team_review;
    // Only Wenlan's own sentences reach the person; a team server's other
    // words are logged.
    let error = if team_review::is_known(&error) {
        error
    } else {
        log::warn!("[shared_space] team rules review refused ({status}): {error}");
        match status {
            403 => team_review::NOT_GOVERNOR,
            404 => team_review::NO_SUCH_CHANGE,
            _ => team_review::NOT_ACCEPTABLE,
        }
        .to_string()
    };
    match status {
        404 => WenlanError::NotFound(error),
        409 => WenlanError::Conflict(error),
        _ => WenlanError::Validation(error),
    }
}

/// Call only after the daemon checked the person. The changes waiting on
/// each team this computer decides for from here, one answer per team, each
/// change carrying its team's name. A team that no longer counts this
/// person as its owner or an admin answers none.
pub async fn governed_proposals(
    settings_path: &Path,
) -> Result<Vec<Result<Vec<TeamRulesHostProposal>, WenlanError>>, WenlanError> {
    let mut answers = Vec::new();
    for team in governed(settings_path)? {
        let answer = match remote::rules_review(&team.url, &team.key).await {
            Ok(ReviewReply::Done(mut list)) => {
                for proposal in &mut list {
                    proposal.team = team.name.clone();
                }
                Ok(list)
            }
            Ok(ReviewReply::Refused { status: 403, .. }) => {
                log::info!("[shared_space] a team no longer counts this person as its admin");
                Ok(Vec::new())
            }
            // A team server that keeps no team library has no offers.
            Ok(ReviewReply::Refused { status: 404, .. }) => Ok(Vec::new()),
            Ok(ReviewReply::Refused { status, error }) => Err(review_refused(status, error)),
            Err(error) => Err(review_failed(error)),
        };
        answers.push(answer);
    }
    Ok(answers)
}

/// Call only after the daemon checked the person. Accepts the waiting
/// change `id`, or sets it aside, on the team that lists it among its own
/// waiting changes, with that team's member key; the decision is recorded
/// as this person's. The ID goes only to that team, never to the others
/// this computer decides for. `None` when no such team lists it. After a
/// decision this computer reads the team's Rules again.
pub async fn decide_governed(
    settings_path: &Path,
    id: &str,
    accept: bool,
) -> Result<Option<TeamRulesHostDecision>, WenlanError> {
    let mut failed = None;
    for team in governed(settings_path)? {
        match remote::rules_review(&team.url, &team.key).await {
            Ok(ReviewReply::Done(list)) if list.iter().any(|change| change.proposal.id == id) => {}
            Ok(ReviewReply::Done(_)) => continue,
            // This team keeps no team library, or no longer counts the
            // person as its admin: it holds nothing they decide.
            Ok(ReviewReply::Refused {
                status: 403 | 404, ..
            }) => continue,
            Ok(ReviewReply::Refused { status, error }) => {
                failed = Some(review_refused(status, error));
                continue;
            }
            Err(error) => {
                failed = Some(review_failed(error));
                continue;
            }
        }
        return match remote::rules_decide(&team.url, &team.key, id, accept).await {
            Ok(ReviewReply::Done(decision)) => {
                received_rules::refresh(settings_path, &team.url, &team.key, &team.member_id).await;
                Ok(Some(decision))
            }
            Ok(ReviewReply::Refused { status, error }) => Err(review_refused(status, error)),
            Err(error) => Err(review_failed(error)),
        };
    }
    failed.map_or(Ok(None), Err)
}

// ── The owner or an admin locks a team rule from their own computer ───

/// Where a lock or an unlock asked on this computer is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockPlace {
    /// On the team this computer hosts, as its owner.
    Here,
    /// On a team hosted elsewhere that this person owns or is an admin of,
    /// through its server with the member key.
    Elsewhere,
}

/// The one team hosted elsewhere that `team` names (by name or address)
/// among those this person governs; with no name, the only one. `None`
/// when no such team is governed from here.
fn governed_team(settings_path: &Path, team: Option<&str>) -> Result<Option<Chosen>, WenlanError> {
    let governed = governed(settings_path)?;
    let named = team.map(str::trim).filter(|team| !team.is_empty());
    let mut found: Vec<Chosen> = governed
        .into_iter()
        .filter(|chosen| {
            named.is_none_or(|wanted| {
                chosen.url.trim_end_matches('/') == wanted.trim_end_matches('/')
                    || chosen
                        .name
                        .as_deref()
                        .is_some_and(|name| name.trim().eq_ignore_ascii_case(wanted))
            })
        })
        .collect();
    match found.len() {
        0 => Ok(None),
        1 => Ok(found.pop()),
        _ if named.is_some() => Err(WenlanError::Validation(team_choice::NAME_CLASH.into())),
        _ => Err(WenlanError::Validation(team_choice::SEVERAL_TEAMS.into())),
    }
}

/// Call only after the daemon checked the person. Where a lock (or unlock)
/// for `team` goes: the team this computer hosts (`hosting`), or the one
/// team hosted elsewhere this person owns or is an admin of. With no team
/// named, a computer that hosts a team locks there; one that governs
/// several teams elsewhere asks for the name. A computer that governs no team is refused: one on no team is
/// told so, one on a team only as a member is told who may lock.
pub fn lock_place(
    settings_path: &Path,
    hosting: bool,
    team: Option<&str>,
) -> Result<LockPlace, WenlanError> {
    let named = team.map(str::trim).filter(|team| !team.is_empty());
    if let (true, Some(wanted)) = (hosting, named) {
        let hosted = crate::team::read_team(&rulesync_team::team_path(settings_path))?;
        if hosted
            .name
            .as_deref()
            .is_some_and(|name| name.trim().eq_ignore_ascii_case(wanted))
        {
            // A team governed elsewhere with the same name is told apart
            // by its address.
            return match governed_team(settings_path, named)? {
                Some(_) => Err(WenlanError::Validation(team_choice::NAME_CLASH.into())),
                None => Ok(LockPlace::Here),
            };
        }
    }
    match (governed_team(settings_path, named)?, hosting, named) {
        (Some(_), false, _) | (Some(_), true, Some(_)) => Ok(LockPlace::Elsewhere),
        // With no name, the team this computer hosts: another team is
        // always reached by naming it.
        (_, true, None) => Ok(LockPlace::Here),
        (None, _, Some(wanted)) => {
            let store = read_settings(settings_path)?;
            if store.memberships.keys().any(|url| {
                url.trim_end_matches('/') == wanted.trim_end_matches('/')
                    || store
                        .teams
                        .get(url)
                        .and_then(|info| info.name.as_deref())
                        .is_some_and(|name| name.trim().eq_ignore_ascii_case(wanted))
            }) {
                Err(WenlanError::Validation(
                    wenlan_types::team::team_lock::NOT_GOVERNOR.into(),
                ))
            } else {
                Err(WenlanError::NotFound(team_choice::NO_SUCH_TEAM.into()))
            }
        }
        (None, false, None) => {
            let on_a_team = !read_settings(settings_path)?.memberships.is_empty();
            Err(WenlanError::Validation(
                if on_a_team {
                    wenlan_types::team::team_lock::NOT_GOVERNOR
                } else {
                    team_choice::ON_NO_TEAM
                }
                .into(),
            ))
        }
    }
}

/// A lock or an unlock, as sent to a team server.
#[derive(Debug, Clone)]
pub enum LockChange {
    Lock(wenlan_types::team::TeamRuleLockRequest),
    Unlock(wenlan_types::team::TeamRuleUnlockRequest),
}

/// A lock call the team server did not answer, as one fixed sentence.
fn lock_failed(error: SyncError) -> WenlanError {
    use wenlan_types::team::team_lock;
    log::warn!("[shared_space] team rule lock not reached: {error}");
    WenlanError::Validation(
        match error {
            SyncError::Revoked(_) => team_choice::REVIEW_KEY_REVOKED,
            SyncError::Refused(_) => team_lock::TEAM_SERVER_TOO_OLD,
            SyncError::Unavailable(_) | SyncError::OutdatedHost(_) => {
                team_choice::TEAM_SERVER_UNREACHABLE
            }
        }
        .into(),
    )
}

/// The server's own refusal of a lock, by its status. Only Wenlan's own
/// sentences reach the person; a team server's other words are logged.
fn lock_refused(status: u16, error: String) -> WenlanError {
    use wenlan_types::team::team_lock;
    let error = if team_lock::is_known(&error) {
        error
    } else {
        log::warn!("[shared_space] team rule lock refused ({status}): {error}");
        match status {
            403 => team_lock::NOT_GOVERNOR,
            404 => team_lock::NO_RULES_THERE,
            409 => team_lock::STALE,
            _ => team_lock::NOT_ON_PAGE,
        }
        .to_string()
    };
    match status {
        404 => WenlanError::NotFound(error),
        409 => WenlanError::Conflict(error),
        _ => WenlanError::Validation(error),
    }
}

/// Call only after the daemon checked the person, and after [`lock_place`]
/// answered [`LockPlace::Elsewhere`] for the same `team`. Locks or unlocks
/// on that team's server with its member key, recorded as this person's;
/// the server checks again that they are its owner or an admin and may
/// read the page. Afterwards this computer reads the team's Rules again.
pub async fn lock_elsewhere(
    settings_path: &Path,
    team: Option<&str>,
    change: LockChange,
) -> Result<wenlan_types::team::TeamRuleLockAnswer, WenlanError> {
    let chosen = governed_team(settings_path, team)?
        .ok_or_else(|| WenlanError::NotFound(team_choice::NO_SUCH_TEAM.into()))?;
    // The receipt names what was asked, never what a server says it was.
    let (space, heading) = match &change {
        LockChange::Lock(request) => (request.space.clone(), request.heading.clone()),
        LockChange::Unlock(request) => (request.space.clone(), request.heading.clone()),
    };
    // The team's name stays on this computer.
    let reply = match change {
        LockChange::Lock(mut request) => {
            request.team = None;
            remote::rules_lock(&chosen.url, &chosen.key, &request).await
        }
        LockChange::Unlock(mut request) => {
            request.team = None;
            remote::rules_unlock(&chosen.url, &chosen.key, &request).await
        }
    };
    match reply {
        Ok(ReviewReply::Done(mut answer)) => {
            if !answer.unchanged {
                received_rules::refresh(settings_path, &chosen.url, &chosen.key, &chosen.member_id)
                    .await;
            }
            // Only Wenlan's own note reaches the person.
            answer.note = answer
                .note
                .filter(|note| note == wenlan_types::team::team_lock::OLDER_MEMBERS);
            answer.space = space;
            answer.heading = heading;
            answer.team = chosen.name;
            Ok(answer)
        }
        Ok(ReviewReply::Refused { status, error }) => {
            // The page or the lock is not as this computer last received
            // it: read the team's Rules again first, so the person's next
            // look (and their next try) is as the team server has it.
            if status == 409 {
                received_rules::refresh(settings_path, &chosen.url, &chosen.key, &chosen.member_id)
                    .await;
            }
            Err(lock_refused(status, error))
        }
        Err(error) => Err(lock_failed(error)),
    }
}

#[cfg(test)]
#[path = "team_offer_test.rs"]
mod tests;
