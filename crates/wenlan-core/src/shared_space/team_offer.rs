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
    team_choice, TeamRulesOffer, TeamRulesOfferAnswer, TeamRulesOfferCode, TeamRulesOfferOutcome,
};

use super::read_settings;
use super::received_rules::{self, choose_team, hosted_team_id, load};
use super::remote::{self, OfferReply, SyncError};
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

#[cfg(test)]
#[path = "team_offer_test.rs"]
mod tests;
