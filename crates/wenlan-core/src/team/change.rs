// SPDX-License-Identifier: Apache-2.0
//! A question about the local owner's team. Only the daemon keeps the plan.

use super::*;
use wenlan_types::team::TeamChange;

pub struct TeamChangePlan {
    pub version: String,
    pub lines: Vec<String>,
    change: TeamChange,
    member_id: String,
}

fn refuse(message: &str) -> WenlanError {
    WenlanError::Validation(format!("{message} Use Wenlan's People screen."))
}

fn visible(name: &str) -> Result<&str, WenlanError> {
    if name.trim().is_empty()
        || name.contains(['\n', '\r', '“', '”'])
        || name.chars().any(|c| c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}'))
        || crate::rulesync_team::name_looks_secret(name)
    {
        return Err(refuse("This name can't be shown safely here."));
    }
    Ok(name)
}

fn access(grant: TeamAccess) -> &'static str {
    match grant {
        TeamAccess::Read => "can read",
        TeamAccess::Write => "can edit",
    }
}

/// A Space can be hosted, in the team library, or both after migration.
/// A whole-team grant covers unrestricted groups, even ones added later.
fn snapshot(path: &Path, file: &TeamFile) -> Result<(String, BTreeMap<String, bool>), WenlanError> {
    let settings = path.with_file_name(shared_space::SETTINGS_FILE);
    let hosted = hosted_spaces(&settings)?;
    let paused = paused_spaces(&settings)?;
    let groups = crate::team_library::groups_in(path, file)?;
    let version = version::sha256_hex(&serde_json::to_vec(&(file, &hosted, &paused, &groups))?);
    let mut spaces = BTreeMap::new();
    for group in groups {
        spaces.insert(group.name, group.restricted);
    }
    for (name, _) in hosted {
        spaces.entry(name).or_insert(true);
    }
    Ok((version, spaces))
}

impl TeamChangePlan {
    pub fn prepare(path: &Path, change: TeamChange) -> Result<Self, WenlanError> {
        let _team = lock_team(path)?;
        let _settings =
            shared_space::lock_settings(&path.with_file_name(shared_space::SETTINGS_FILE))?;
        let file = read_team(path)?;
        let team = file
            .name
            .as_deref()
            .ok_or_else(|| refuse("There's no named team here."))?;
        if !file
            .members
            .iter()
            .any(|m| m.is_active() && m.role == TeamRole::Owner && m.key_sha256.is_none())
        {
            return Err(refuse(
                "Only the owner on this computer can change the team here.",
            ));
        }
        let (version, available) = snapshot(path, &file)?;
        let (person, spaces) = match &change {
            TeamChange::Invite { person, spaces } | TeamChange::ChangeSpaces { person, spaces } => {
                (person, spaces.as_slice())
            }
            TeamChange::Remove { person } => (person, &[][..]),
        };
        let person = clean_name(person)?;
        let wanted = person.to_lowercase();
        let mut matches = file
            .members
            .iter()
            .filter(|m| m.is_active() && m.name.trim().to_lowercase() == wanted);
        let member = matches.next();
        if matches.next().is_some() {
            return Err(refuse("Two or more people have that name."));
        }
        let invite = matches!(change, TeamChange::Invite { .. });
        if invite && member.is_some() {
            return Err(refuse("Someone with that name is already on the team."));
        }
        if !invite && member.is_none() {
            return Err(refuse("No one on the team has that name."));
        }
        if member.is_some_and(|m| m.role == TeamRole::Owner) {
            return Err(refuse(
                "The team owner can't be removed or limited to certain Spaces.",
            ));
        }
        if member.is_some_and(Member::is_admin) && !matches!(change, TeamChange::Remove { .. }) {
            return Err(refuse(
                "An admin can use the whole team. Change their role first.",
            ));
        }
        let person = visible(member.map_or(person.as_str(), |m| &m.name))?;
        let team = visible(team)?;
        let mut lines = vec![match &change {
            TeamChange::Invite { .. } => format!("Invite “{person}” to “{team}”?"),
            TeamChange::ChangeSpaces { .. } => format!("Change “{person}”'s Spaces on “{team}”?"),
            TeamChange::Remove { .. } => format!("Remove “{person}” from “{team}”?"),
        }];
        let mut grants = BTreeMap::new();
        for entry in spaces {
            let name = entry.space.trim();
            if entry.id.is_some()
                || !available.contains_key(name)
                || grants.insert(name, entry.access).is_some()
            {
                return Err(refuse("Use each Space's exact name once."));
            }
        }
        if invite {
            let base = file
                .url
                .as_deref()
                .ok_or_else(|| refuse("Set the team's invite address first."))?;
            shared_space::remote::check_url(base)
                .map_err(|_| refuse("Check the team's invite address."))?;
            if grants.is_empty() {
                lines.push("Whole team, including future shared Spaces: can read.".into());
                for (name, restricted) in &available {
                    if !restricted {
                        grants.insert(name, TeamAccess::Read);
                    }
                }
                for (name, grant) in &file.everyone {
                    grants.insert(name, *grant);
                }
            }
        }
        for (name, grant) in &grants {
            let when = if *grant == TeamAccess::Write {
                " after signing in"
            } else {
                ""
            };
            lines.push(format!(
                "In “{}” they {}{when}.",
                visible(name)?,
                access(*grant)
            ));
        }
        if let Some(member) = member {
            let mut old = member.space_grants();
            if member.is_admin() {
                lines.push("Loses admin rights.".into());
            }
            if let Some(wide) = member.library_access() {
                lines.push(format!("Loses whole-team access ({}).", access(wide)));
                for (name, restricted) in &available {
                    if !restricted {
                        old.insert(name.clone(), wide);
                    }
                }
            }
            for (name, grant) in old {
                match grants.get(name.as_str()) {
                    None => lines.push(format!("Loses “{}” ({}).", visible(&name)?, access(grant))),
                    Some(TeamAccess::Read) if grant == TeamAccess::Write => {
                        lines.push(format!("Loses editing in “{}”.", visible(&name)?));
                    }
                    _ => {}
                }
            }
            if matches!(change, TeamChange::Remove { .. }) {
                lines.push("Loses all access. Copies already saved stay.".into());
            } else if grants.is_empty() {
                lines.push("No Spaces left.".into());
            }
        } else {
            lines.push("Anyone with the link can join until you replace it or remove them.".into());
        }
        Ok(Self {
            version,
            lines,
            change,
            member_id: member.map(|m| m.id.clone()).unwrap_or_default(),
        })
    }

    /// Recheck under the same locks as the write. Never look up a name again
    /// or take a new list of Spaces from the answer.
    pub fn apply(self, path: &Path) -> Result<(String, Option<String>), WenlanError> {
        let mut settings_lock = None;
        change_team(path, |file| {
            // Hold the settings lock through the atomic replacement of team.json.
            settings_lock = Some(shared_space::lock_settings(
                &path.with_file_name(shared_space::SETTINGS_FILE),
            )?);
            if snapshot(path, file)?.0 != self.version {
                return Err(WenlanError::Conflict("The team changed. Ask again.".into()));
            }
            let team = file.name.as_deref().unwrap_or_default().to_owned();
            match self.change {
                TeamChange::Invite { person, spaces } => {
                    let base = file
                        .url
                        .as_deref()
                        .and_then(|url| shared_space::remote::check_url(url).ok())
                        .ok_or_else(|| refuse("Check the team's invite address."))?;
                    let (member, key) = add_member_in(file, &person, &spaces, !spaces.is_empty())?;
                    let link = wenlan_types::team::invite_link(&base, &key);
                    Ok((
                        format!(
                            "Invited {} to {team}. Send this link privately to them. {link}",
                            member.name
                        ),
                        None,
                    ))
                }
                TeamChange::ChangeSpaces { spaces, .. } => {
                    let member =
                        update_member_in(file, &self.member_id, None, Some(&spaces), true)?;
                    Ok((format!("Changed {}'s Spaces on {team}.", member.name), None))
                }
                TeamChange::Remove { .. } => {
                    let member = remove_member_in(file, &self.member_id)?;
                    Ok((
                        format!("Removed {} from {team}.", member.name),
                        Some(member.id),
                    ))
                }
            }
        })
    }
}
