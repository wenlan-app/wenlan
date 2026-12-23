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
//! without its text.
//!
//! The team-wide page of each team ([`everywhere_layers`]) is written by the
//! daemon into the person's own tool rule files, last, unless the person
//! switched that team's Everywhere rules off on this computer
//! ([`set_everywhere`], kept in [`EVERYWHERE_OFF`]). The groups the team
//! locked ([`locked_everywhere_layers`]) are written after every team's
//! part and stay there with the switch off. Each team Space's page
//! ([`project_layers`]) goes into the local rule files Wenlan keeps for a
//! copy of that Space's repository.
//!
//! The skills the team's owner shared come in the same answer. Those shared
//! Everywhere ([`everywhere_skills`]) go into each AI tool's own skills
//! folder under the same Everywhere switch; those shared in one team Space
//! ([`project_skills`]) go into a copy of that Space's repository. A skill
//! outside the shared text format, or with a line that looks like a key, is
//! kept out with the reason and without its name or text.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use wenlan_types::team::{
    TeamMemberRulesScope, TeamMemberSkillScope, TeamRulesOwnOffer, TeamRulesPlace,
    TeamRulesProject, TeamRulesReceived, TeamRulesReceivedScope, TeamRulesReceivedSkill,
    TeamRulesReceivedTeam, TeamRulesRefusal, TeamRulesRefusedScope, TeamRulesRefusedSkill,
    TeamRulesRepository, TeamSharedSkill, TeamSkillOwnOffer, TeamSkillRefusal,
};

use super::remote::{self, RulesAnswer, SyncError};
use super::{change_settings, read_settings};
use crate::error::WenlanError;
use crate::rulesync_team::{self, TeamRuleLayer};

/// The folder, beside the sharing settings, that holds one file per team.
pub(super) const DIR: &str = "team-rules-received";

/// The file, beside the sharing settings in the data root, naming (by a
/// digest of the address, one per line) each team whose Everywhere rules
/// the person keeps out of this computer's AI tools. No file: every team's
/// are in.
pub const EVERYWHERE_OFF: &str = "team-everywhere.off";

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
    /// This member's own offers to the team's Rules, as last received.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    offers: Vec<TeamRulesOwnOffer>,
    /// This member's own offers of a change to a shared skill, as last
    /// received.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    skill_offers: Vec<TeamSkillOwnOffer>,
    /// The skills the team's owner shared, by place, as last received and
    /// checked.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    skill_scopes: Vec<TeamMemberSkillScope>,
    /// Shared skills kept out, with why; never their names or files.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    refused_skills: Vec<RefusedSkill>,
}

impl ReceivedRules {
    /// The page for `space`, as last received.
    pub(super) fn scope(&self, space: &str) -> Option<&TeamMemberRulesScope> {
        self.scopes.iter().find(|scope| scope.space == space)
    }

    /// The Space names of the pages received, as the server names them.
    pub(super) fn spaces(&self) -> impl Iterator<Item = &str> + Clone {
        self.scopes.iter().map(|scope| scope.space.as_str())
    }

    /// The member these were received as.
    pub(super) fn member_id(&self) -> &str {
        &self.member_id
    }

    /// Whether the member's own offer `id` is among those last received.
    pub(super) fn has_offer(&self, id: &str) -> bool {
        self.offers.iter().any(|offer| offer.id == id)
            || self.skill_offers.iter().any(|offer| offer.id == id)
    }

    /// The shared skill `name`, as last received and kept.
    pub(super) fn skill(&self, name: &str) -> Option<&TeamSharedSkill> {
        self.skill_scopes
            .iter()
            .flat_map(|scope| scope.skills.iter())
            .find(|skill| skill.name == name)
    }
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

/// A shared skill kept out: where it applies and why, never its name or
/// files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct RefusedSkill {
    space: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    space_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    repo_id: Option<String>,
    reason: TeamSkillRefusal,
}

/// One shared skill to put on this computer, with the team it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceivedSkill {
    /// A digest of the team's address: which team placed it.
    pub team: String,
    /// The team's name, or its address before it is named.
    pub team_name: String,
    /// The team Space's name, or `everyone` for Everywhere.
    pub space: String,
    /// The repository a Space's skill goes to (by
    /// [`rulesync_team::repo_identity`]); `None` for Everywhere.
    pub repo_id: Option<String>,
    pub skill: TeamSharedSkill,
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}

/// A digest of a team's address, which names its files.
fn digest(url: &str) -> String {
    format!("{:x}", Sha256::digest(url.as_bytes()))
}

/// The file of the team at `url`: a digest of the address, never its text.
fn file_for(settings_path: &Path, url: &str) -> PathBuf {
    settings_path
        .with_file_name(DIR)
        .join(format!("{}.json", digest(url)))
}

/// The digests of the teams whose Everywhere rules are off here.
fn everywhere_off(settings_path: &Path) -> Result<BTreeSet<String>, WenlanError> {
    match std::fs::read_to_string(settings_path.with_file_name(EVERYWHERE_OFF)) {
        Ok(text) => Ok(text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_string)
            .collect()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(BTreeSet::new()),
        Err(error) => Err(error.into()),
    }
}

/// Whether the Everywhere rules of the team at `url` go into this
/// computer's AI tools' files (the default).
pub fn everywhere_on(settings_path: &Path, url: &str) -> Result<bool, WenlanError> {
    Ok(!everywhere_off(settings_path)?.contains(&digest(url)))
}

/// One team on this computer, named the way the person may name it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EverywhereSwitch {
    pub team: Option<String>,
    pub url: String,
    pub on: bool,
}

/// Keeps the Everywhere rules of one team this computer is on in its AI
/// tools' files (`on`) or out of them. `team` is the team's name or address,
/// and may be left out when this computer is on one team. The rules stay
/// received and listed either way; the next delivery round adds or removes
/// the team's part.
pub fn set_everywhere(
    settings_path: &Path,
    team: Option<&str>,
    on: bool,
) -> Result<EverywhereSwitch, WenlanError> {
    change_settings(settings_path, |store| {
        let mut teams: Vec<(String, Option<String>)> = store
            .memberships
            .keys()
            .map(|url| {
                (
                    url.clone(),
                    store.teams.get(url).and_then(|info| info.name.clone()),
                )
            })
            .collect();
        // A team reached only through a Space linked to its server.
        for host in store
            .spaces
            .values()
            .filter_map(|share| share.host.as_ref())
        {
            let Some(layer) = store
                .team_rules
                .get(&host.url)
                .and_then(|layers| layers.get(&host.space))
                .filter(|layer| layer.project.is_none())
            else {
                continue;
            };
            if teams.iter().all(|(url, _)| url != &host.url) {
                teams.push((host.url.clone(), Some(layer.name.clone())));
            }
        }
        let chosen = choose_team(&teams, team);
        let (url, name) = match chosen {
            Ok(chosen) => chosen,
            Err(error) => return (false, Err(error)),
        };
        let written = (|| {
            let mut off = everywhere_off(settings_path)?;
            let changed = if on {
                off.remove(&digest(&url))
            } else {
                off.insert(digest(&url))
            };
            if changed {
                write_everywhere_off(settings_path, &off)?;
            }
            Ok(EverywhereSwitch {
                team: name,
                url,
                on,
            })
        })();
        (false, written)
    })?
}

/// How many rule groups of the team at `url`'s team-wide page, as this
/// computer last received it, are locked: they stay in the AI tools' files
/// whatever the Everywhere switch says (UX-RULE-SHARE-9).
pub fn locked_everywhere_count(settings_path: &Path, url: &str) -> Result<usize, WenlanError> {
    let store = read_settings(settings_path)?;
    let Some(membership) = store.memberships.get(url) else {
        return Ok(0);
    };
    // The team this computer hosts gets no locked section, as in
    // [`locked_everywhere_layers`].
    let hosted = hosted_team_id(settings_path);
    if store
        .teams
        .get(url)
        .is_some_and(|info| Some(&info.id) == hosted.as_ref())
    {
        return Ok(0);
    }
    let Some(kept) =
        load(settings_path, url)?.filter(|kept| kept.member_id == membership.member_id)
    else {
        return Ok(0);
    };
    Ok(kept
        .scopes
        .iter()
        .filter(|scope| scope.space == rulesync_team::SPACE && scope.space_id.is_none())
        .map(|scope| rulesync_team::locks_in_force(&scope.markdown, &scope.locked).len())
        .sum())
}

/// The one team of `teams` (address, name) that `wanted` names by name or
/// address; with no name, the only team. Several teams with the name are
/// told apart by address.
pub(super) fn choose_team(
    teams: &[(String, Option<String>)],
    wanted: Option<&str>,
) -> Result<(String, Option<String>), WenlanError> {
    use wenlan_types::team::team_choice;
    match wanted.map(str::trim) {
        None | Some("") if teams.len() == 1 => Ok(teams[0].clone()),
        None | Some("") if teams.is_empty() => {
            Err(WenlanError::Validation(team_choice::ON_NO_TEAM.into()))
        }
        None | Some("") => Err(WenlanError::Validation(team_choice::SEVERAL_TEAMS.into())),
        Some(wanted) => {
            let matches: Vec<_> = teams
                .iter()
                .filter(|(url, name)| {
                    url.trim_end_matches('/') == wanted.trim_end_matches('/')
                        || name
                            .as_deref()
                            .is_some_and(|name| name.trim().eq_ignore_ascii_case(wanted))
                })
                .cloned()
                .collect();
            match matches.len() {
                1 => Ok(matches[0].clone()),
                0 => Err(WenlanError::NotFound(team_choice::NO_SUCH_TEAM.into())),
                _ => Err(WenlanError::Validation(team_choice::NAME_CLASH.into())),
            }
        }
    }
}

/// Writes the off list in one step, or removes it when empty. Call only
/// under the settings lock.
fn write_everywhere_off(settings_path: &Path, off: &BTreeSet<String>) -> Result<(), WenlanError> {
    use std::io::Write;
    let file = settings_path.with_file_name(EVERYWHERE_OFF);
    if off.is_empty() {
        return match std::fs::remove_file(&file) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        };
    }
    let dir = file
        .parent()
        .ok_or_else(|| WenlanError::Validation(format!("no folder for {}", file.display())))?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    for line in off {
        writeln!(tmp, "{line}")?;
    }
    tmp.flush()?;
    tmp.persist(&file)
        .map_err(|error| WenlanError::Io(error.error))?;
    Ok(())
}

/// The id of the team this computer hosts, if it hosts one.
pub(super) fn hosted_team_id(settings_path: &Path) -> Option<String> {
    crate::team::read_team(&rulesync_team::team_path(settings_path))
        .ok()
        .and_then(|file| file.id)
}

/// What this computer keeps from each team it is on now, as the member it
/// is now, with the team's id and name. A team this computer hosts is left
/// out: its rules here are the host's own.
fn current_teams(
    settings_path: &Path,
) -> Result<Vec<(String, Option<String>, ReceivedRules)>, WenlanError> {
    let store = read_settings(settings_path)?;
    let hosted = hosted_team_id(settings_path);
    let mut out = Vec::new();
    for (url, membership) in &store.memberships {
        let info = store.teams.get(url);
        if info.is_some_and(|info| Some(&info.id) == hosted.as_ref()) {
            continue;
        }
        let Some(kept) =
            load(settings_path, url)?.filter(|kept| kept.member_id == membership.member_id)
        else {
            continue;
        };
        let id = info.map_or_else(|| format!("team:{}", digest(url)), |info| info.id.clone());
        out.push((id, info.and_then(|info| info.name.clone()), kept));
    }
    Ok(out)
}

/// A received page as a rule layer, with the id the same page has when it
/// comes through a Space linked to the team server.
fn as_layer(
    team_id: &str,
    team_name: Option<&str>,
    fetched_at: Option<&str>,
    scope: &TeamMemberRulesScope,
) -> TeamRuleLayer {
    let project = scope.space_id.as_ref().map(|space_id| TeamRulesProject {
        space: scope.space.clone(),
        space_id: space_id.clone(),
        repo_id: scope.repo_id.clone(),
    });
    TeamRuleLayer {
        id: rulesync_team::layer_id(team_id, project.as_ref()),
        name: team_name.unwrap_or("Team").to_string(),
        markdown: scope.markdown.clone(),
        revision: scope.revision.clone(),
        synced_at: fetched_at
            .or(scope.approved_at.as_deref())
            .unwrap_or_default()
            .to_string(),
        project,
        skills: Vec::new(),
        proposal_decisions: BTreeMap::new(),
        approved_at: scope.approved_at.clone(),
        locked: rulesync_team::locks_in_force(&scope.markdown, &scope.locked),
    }
}

/// The team-wide page of each team this computer is on and does not host,
/// whose Everywhere rules are on here: one layer per team, named after the
/// team, by name. A Space-only member receives no team-wide page.
pub fn everywhere_layers(settings_path: &Path) -> Result<Vec<TeamRuleLayer>, WenlanError> {
    let off = everywhere_off(settings_path)?;
    let mut layers = Vec::new();
    let teams = current_teams(settings_path)?;
    let received: BTreeSet<&str> = teams.iter().map(|(_, _, kept)| kept.url.as_str()).collect();
    for (id, name, kept) in &teams {
        if off.contains(&digest(&kept.url)) {
            continue;
        }
        let name = name
            .clone()
            .unwrap_or_else(|| format!("the team at {}", kept.url));
        layers.extend(
            kept.scopes
                .iter()
                .filter(|scope| scope.space == rulesync_team::SPACE && scope.space_id.is_none())
                .filter(|scope| !scope.markdown.trim().is_empty())
                .map(|scope| as_layer(id, Some(&name), kept.fetched_at.as_deref(), scope)),
        );
    }
    // A team reached only through a Space linked to its server: its
    // team-wide page goes here too, under the same switch.
    let hosted = hosted_team_id(settings_path).map(|id| rulesync_team::layer_id(&id, None));
    for (url, layer) in super::linked_team_wide_layers(settings_path)? {
        if received.contains(url.as_str())
            || off.contains(&digest(&url))
            || layer.markdown.trim().is_empty()
            || hosted.as_ref() == Some(&layer.id)
            || layers
                .iter()
                .any(|kept: &TeamRuleLayer| kept.id == layer.id)
        {
            continue;
        }
        if let Err(error) = rulesync_team::check_markdown(&layer.markdown)
            .and_then(|()| rulesync_team::check_markdown(&layer.name))
        {
            log::warn!("[shared_space] team {url}: linked team Rules left out: {error}");
            continue;
        }
        layers.push(layer);
    }
    layers.sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
    Ok(layers)
}

/// The team-wide page of each team this computer is on and does not host
/// that locked some of its rules, whether or not its Everywhere rules are
/// on here: locked rules stay in the AI tools' files (UX-RULE-SHARE-9). One
/// layer per team, by name, holding only its locked groups. A Space-only
/// member receives no team-wide page, so no team-wide locks; a team reached
/// only through a linked Space sends none.
pub fn locked_everywhere_layers(settings_path: &Path) -> Result<Vec<TeamRuleLayer>, WenlanError> {
    let mut layers = Vec::new();
    for (id, name, kept) in current_teams(settings_path)? {
        let name = name.unwrap_or_else(|| format!("the team at {}", kept.url));
        for scope in kept
            .scopes
            .iter()
            .filter(|scope| scope.space == rulesync_team::SPACE && scope.space_id.is_none())
        {
            let mut layer = as_layer(&id, Some(&name), kept.fetched_at.as_deref(), scope);
            let (_, locked) = rulesync_team::split_locked(&layer.markdown, &layer.locked);
            if locked.trim().is_empty() {
                continue;
            }
            layer.markdown = locked;
            layers.push(layer);
        }
    }
    layers.sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
    Ok(layers)
}

/// Each team Space's page received from each team this computer is on and
/// does not host, as project layers that go to a copy of the Space's
/// repository. The Everywhere switch does not apply to them.
pub fn project_layers(settings_path: &Path) -> Result<Vec<TeamRuleLayer>, WenlanError> {
    let mut layers = Vec::new();
    for (id, name, kept) in current_teams(settings_path)? {
        layers.extend(
            kept.scopes
                .iter()
                .filter(|scope| scope.space_id.is_some())
                // A page with no rules writes nothing.
                .filter(|scope| !scope.markdown.trim().is_empty())
                .map(|scope| as_layer(&id, name.as_deref(), kept.fetched_at.as_deref(), scope)),
        );
    }
    Ok(layers)
}

/// The skills shared Everywhere by each team this computer is on and does
/// not host, whose Everywhere switch is on here: they go into each AI
/// tool's own skills folder. The same switch as the team's Everywhere rules
/// covers them. A Space-only member receives none.
pub fn everywhere_skills(settings_path: &Path) -> Result<Vec<ReceivedSkill>, WenlanError> {
    let off = everywhere_off(settings_path)?;
    let mut skills = Vec::new();
    for (_, name, kept) in current_teams(settings_path)? {
        if off.contains(&digest(&kept.url)) {
            continue;
        }
        skills.extend(received_skills(&kept, name.as_deref(), true));
    }
    Ok(skills)
}

/// The skills shared in a team Space by each team this computer is on and
/// does not host, whose Space the team linked to a repository: they go into
/// a copy of that repository. The Everywhere switch does not apply to them.
pub fn project_skills(settings_path: &Path) -> Result<Vec<ReceivedSkill>, WenlanError> {
    let mut skills = Vec::new();
    for (_, name, kept) in current_teams(settings_path)? {
        skills.extend(
            received_skills(&kept, name.as_deref(), false).filter(|skill| skill.repo_id.is_some()),
        );
    }
    Ok(skills)
}

/// The skills of one team's places: Everywhere's, or every Space's.
fn received_skills<'a>(
    kept: &'a ReceivedRules,
    team_name: Option<&'a str>,
    everywhere: bool,
) -> impl Iterator<Item = ReceivedSkill> + 'a {
    let team = digest(&kept.url);
    let team_name = team_name.map_or_else(|| format!("the team at {}", kept.url), str::to_string);
    kept.skill_scopes
        .iter()
        .filter(move |place| place.space_id.is_none() == everywhere)
        .flat_map(move |place| {
            let (team, team_name) = (team.clone(), team_name.clone());
            place.skills.iter().map(move |skill| ReceivedSkill {
                team: team.clone(),
                team_name: team_name.clone(),
                space: place.space.clone(),
                repo_id: place.repo_id.clone(),
                skill: skill.clone(),
            })
        })
}

/// What this computer keeps from the team at `url`, if anything. A file
/// that cannot be read as one is treated as none.
pub(super) fn load(settings_path: &Path, url: &str) -> Result<Option<ReceivedRules>, WenlanError> {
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

/// Keeps `rules` as just received from the team at `url`, for tests of
/// other crates that need a teammate's computer with team rules on it.
#[cfg(any(test, feature = "scratch-config"))]
pub fn keep_received_for_test(
    settings_path: &Path,
    url: &str,
    key: &str,
    member_id: &str,
    rules: wenlan_types::team::TeamMemberRules,
) -> Result<(), WenlanError> {
    keep(
        settings_path,
        url,
        key,
        member_id,
        Ok(RulesAnswer::Rules(rules)),
        now(),
    )
}

/// The record of a server that was asked and has given nothing.
fn nothing_received(url: &str, member_id: &str) -> ReceivedRules {
    ReceivedRules {
        url: url.to_string(),
        member_id: member_id.to_string(),
        etag: None,
        fetched_at: None,
        reachable: false,
        scopes: Vec::new(),
        refused: Vec::new(),
        offers: Vec::new(),
        skill_offers: Vec::new(),
        skill_scopes: Vec::new(),
        refused_skills: Vec::new(),
    }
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
    let empty = || nothing_received(url, member_id);
    let fresh = |etag: Option<String>,
                 scopes: Vec<TeamMemberRulesScope>,
                 offers: Vec<TeamRulesOwnOffer>,
                 skill_offers: Vec<TeamSkillOwnOffer>,
                 skill_scopes: Vec<TeamMemberSkillScope>| {
        let (scopes, refused) = screen(scopes);
        let (skill_scopes, refused_skills) = screen_skills(skill_scopes);
        ReceivedRules {
            etag: etag.filter(|etag| is_plain_tag(etag)),
            fetched_at: Some(at.clone()),
            reachable: true,
            scopes,
            refused,
            offers,
            skill_offers,
            skill_scopes,
            refused_skills,
            ..empty()
        }
    };
    match answer {
        Ok(RulesAnswer::Rules(rules)) => Some(fresh(
            Some(rules.etag),
            rules.scopes,
            rules.offers,
            rules.skill_offers,
            rules.skill_scopes,
        )),
        Ok(RulesAnswer::NotServed) => {
            Some(fresh(None, Vec::new(), Vec::new(), Vec::new(), Vec::new()))
        }
        Ok(RulesAnswer::Unchanged) => {
            // A 304 to a tag this computer no longer has: nothing to keep.
            let mut kept = before?.clone();
            kept.fetched_at = Some(at);
            kept.reachable = true;
            Some(kept)
        }
        // Asked and refused: nothing of the team's is kept.
        Err(SyncError::Revoked(_) | SyncError::Refused(_)) => Some(empty()),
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
    let marked = change_settings(settings_path, |store| {
        let marked = (|| match (load(settings_path, url)?, store.memberships.get(url)) {
            (Some(mut kept), _) if kept.reachable => {
                kept.reachable = false;
                write(settings_path, &kept)
            }
            // Asked, though nothing was ever received.
            (None, Some(membership)) => {
                write(settings_path, &nothing_received(url, &membership.member_id))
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

/// Keeps only the shared skills a team may send: text files, no key-like
/// lines, within the limits, in a place that makes sense (Everywhere with
/// no Space id, a Space with one, each place once) and whose name does not
/// look like a key. One that is not is kept out alone, with the reason and
/// without its name; a place left with no skills is dropped. One place
/// holds at most as many skills, and as much text, as the team server lets
/// one place share ([`rulesync_team::skills::PLACE_LIMITS`]).
fn screen_skills(
    mut places: Vec<TeamMemberSkillScope>,
) -> (Vec<TeamMemberSkillScope>, Vec<RefusedSkill>) {
    places.sort_by(|a, b| {
        (a.space != rulesync_team::SPACE, &a.space, &a.space_id).cmp(&(
            b.space != rulesync_team::SPACE,
            &b.space,
            &b.space_id,
        ))
    });
    let (most_skills, most_bytes) = rulesync_team::skills::PLACE_LIMITS;
    let mut seen = BTreeSet::new();
    let mut kept = Vec::new();
    let mut refused = Vec::new();
    for mut place in places {
        let everywhere = place.space == rulesync_team::SPACE;
        if everywhere == place.space_id.is_some()
            || !seen.insert(place.space_id.clone())
            || rulesync_team::name_looks_secret(&place.space)
        {
            log::warn!("[shared_space] received team skills with no clear place were dropped");
            continue;
        }
        let mut names = BTreeSet::new();
        let mut bytes = 0;
        let mut taken = Vec::new();
        for skill in std::mem::take(&mut place.skills) {
            let reason = if rulesync_team::skills::received_looks_like_key(&skill) {
                Some(TeamSkillRefusal::KeyLike)
            } else {
                match rulesync_team::skills::received_size(&skill) {
                    Err(_) => Some(TeamSkillRefusal::NotText),
                    Ok(_) if !names.insert(skill.name.clone()) => {
                        log::warn!(
                            "[shared_space] a received team skill repeats a name and was dropped"
                        );
                        continue;
                    }
                    Ok(size) if taken.len() == most_skills || bytes + size > most_bytes => {
                        Some(TeamSkillRefusal::PlaceFull)
                    }
                    Ok(size) => {
                        bytes += size;
                        None
                    }
                }
            };
            match reason {
                Some(reason) => {
                    log::warn!("[shared_space] a received team skill was kept out: {reason:?}");
                    refused.push(RefusedSkill {
                        space: place.space.clone(),
                        space_id: place.space_id.clone(),
                        repo_id: place.repo_id.clone(),
                        reason,
                    });
                }
                None => taken.push(skill),
            }
        }
        place.skills = taken;
        if !place.skills.is_empty() {
            kept.push(place);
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
    let off = everywhere_off(settings_path)?;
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
    let mut teams: Vec<TeamRulesReceivedTeam> = teams
        .into_iter()
        .map(|(url, kept)| TeamRulesReceivedTeam {
            team: store.teams.get(url).and_then(|team| team.name.clone()),
            url: url.to_string(),
            fetched_at: kept.as_ref().and_then(|kept| kept.fetched_at.clone()),
            reachable: kept.as_ref().is_some_and(|kept| kept.reachable),
            not_asked: kept.is_none(),
            link_ended: store
                .memberships
                .get(url)
                .is_some_and(|membership| membership.link_ended),
            scopes: kept
                .as_ref()
                .map(|kept| kept.scopes.as_slice())
                .unwrap_or_default()
                .iter()
                .filter(|scope| !scope.markdown.trim().is_empty())
                .map(|scope| {
                    let locked = rulesync_team::locks_in_force(&scope.markdown, &scope.locked);
                    // An owner or admin still sees a lock that does not
                    // hold, to take it off.
                    let governs = store
                        .memberships
                        .get(url)
                        .is_some_and(|member| member.owner || member.admin);
                    let inactive = scope
                        .locked
                        .iter()
                        .filter(|lock| governs && !locked.contains(lock))
                        .cloned()
                        .collect();
                    TeamRulesReceivedScope {
                        place: place(&scope.space, scope.repo_id.as_deref()),
                        markdown: scope.markdown.clone(),
                        approved_at: scope.approved_at.clone(),
                        revision: Some(scope.revision.clone()).filter(|rev| !rev.is_empty()),
                        locked,
                        inactive,
                    }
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
            everywhere_off: off.contains(&digest(url)),
            offers: kept
                .as_ref()
                .map(|kept| kept.offers.clone())
                .unwrap_or_default(),
            skill_offers: kept
                .as_ref()
                .map(|kept| kept.skill_offers.clone())
                .unwrap_or_default(),
            skills: kept
                .as_ref()
                .map(|kept| kept.skill_scopes.as_slice())
                .unwrap_or_default()
                .iter()
                .flat_map(|scope| {
                    let place = place(&scope.space, scope.repo_id.as_deref());
                    scope.skills.iter().map(move |skill| {
                        let text = skill
                            .files
                            .iter()
                            .find(|file| file.path == "SKILL.md")
                            .map(|file| file.text.clone());
                        TeamRulesReceivedSkill {
                            name: skill.name.clone(),
                            place: place.clone(),
                            held: None,
                            description: text.as_deref().and_then(|text| {
                                crate::skill_registry::front_matter_field(text, "description")
                                    .filter(|description| !description.is_empty())
                            }),
                            text,
                            approved_at: skill.approved_at.clone(),
                            repo_id: scope.repo_id.clone(),
                        }
                    })
                })
                .collect(),
            refused_skills: kept
                .as_ref()
                .map(|kept| kept.refused_skills.as_slice())
                .unwrap_or_default()
                .iter()
                .map(|scope| TeamRulesRefusedSkill {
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
    // A team reached only through a Space linked to its server: its
    // team-wide page, as everywhere_layers delivers it.
    let hosted = hosted_team_id(settings_path).map(|id| rulesync_team::layer_id(&id, None));
    for (url, layer) in super::linked_team_wide_layers(settings_path)? {
        if layer.markdown.trim().is_empty()
            || hosted.as_ref() == Some(&layer.id)
            || teams.iter().any(|team| team.url == url)
        {
            continue;
        }
        teams.push(TeamRulesReceivedTeam {
            team: store
                .teams
                .get(&url)
                .and_then(|team| team.name.clone())
                .or_else(|| Some(layer.name.clone()).filter(|name| !name.is_empty())),
            fetched_at: Some(layer.synced_at.clone()).filter(|at| !at.is_empty()),
            reachable: true,
            not_asked: false,
            link_ended: false,
            scopes: vec![TeamRulesReceivedScope {
                place: TeamRulesPlace::Everywhere,
                markdown: layer.markdown.clone(),
                approved_at: layer.approved_at.clone(),
                revision: None,
                locked: Vec::new(),
                inactive: Vec::new(),
            }],
            refused: Vec::new(),
            everywhere_off: off.contains(&digest(&url)),
            offers: Vec::new(),
            skill_offers: Vec::new(),
            skills: Vec::new(),
            refused_skills: Vec::new(),
            url,
        });
    }
    Ok(TeamRulesReceived {
        teams,
        hosts_team: false,
        tool_sync_off: false,
    })
}

#[cfg(test)]
#[path = "received_rules_test.rs"]
mod tests;
