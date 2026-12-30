// SPDX-License-Identifier: Apache-2.0
//! A question about the local owner's team. Only the daemon keeps the plan.

use super::*;
use unicode_normalization::UnicodeNormalization;
use wenlan_types::team::{TeamChange, TeamChangeReply};

pub struct TeamChangePlan {
    pub version: String,
    pub lines: Vec<String>,
    snapshot: String,
    address: Option<String>,
    change: TeamChange,
    member_id: String,
}

/// Said once the team and the person are known to be fine.
pub const NO_INVITE_ADDRESS: &str = "No usable invite address is set.";

fn refuse(message: &str) -> WenlanError {
    WenlanError::Validation(format!("{message} Use Wenlan's People screen."))
}

fn visible(name: &str) -> Result<&str, WenlanError> {
    if name.trim().is_empty()
        || name.contains(['\n', '\r', '“', '”'])
        || name
            .chars()
            .any(|c| c.is_control() || crate::skill_registry::is_invisible(c))
        || crate::rulesync_team::name_looks_secret(name)
    {
        return Err(refuse("This name can't be shown safely here."));
    }
    Ok(name)
}

fn name_key(name: &str) -> String {
    name.chars()
        .filter(|&c| !crate::skill_registry::is_invisible(c))
        .collect::<String>()
        .trim()
        .to_lowercase()
        .nfc()
        .collect()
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
    pub fn prepare(
        path: &Path,
        change: TeamChange,
        address: Option<String>,
    ) -> Result<Self, WenlanError> {
        let _team = lock_team(path)?;
        let _settings =
            shared_space::lock_settings(&path.with_file_name(shared_space::SETTINGS_FILE))?;
        let file = read_team(path)?;
        let team = file
            .name
            .as_deref()
            .ok_or_else(|| WenlanError::Validation("No team runs on this computer. To start one, open Settings, then Team, in Wenlan. For a team on another server, use wenlan team invite <NAME> --access \"<SPACE>:read\" in your own terminal.".into()))?;
        if !file
            .members
            .iter()
            .any(|m| m.is_active() && m.role == TeamRole::Owner && m.key_sha256.is_none())
        {
            return Err(refuse(
                "Only the owner on this computer can change the team here.",
            ));
        }
        let (snapshot, available) = snapshot(path, &file)?;
        let (person, spaces) = match &change {
            TeamChange::Invite { person, spaces } | TeamChange::ChangeSpaces { person, spaces } => {
                (person, spaces.as_slice())
            }
            TeamChange::Remove { person } => (person, &[][..]),
        };
        let person = clean_name(person)?;
        visible(&person)?;
        let wanted = name_key(&person);
        let mut matches = file
            .members
            .iter()
            .filter(|m| m.is_active() && name_key(&m.name) == wanted);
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
            if name.is_empty() {
                return Err(WenlanError::Validation(
                    "A Space name is empty. Ask for the exact name of a shared Space.".into(),
                ));
            }
            if !available.contains_key(name) {
                return Err(WenlanError::Validation(format!(
                    "No Space shared with the team is called “{}”. Ask for the exact name of a shared Space.",
                    visible(name)?
                )));
            }
            if entry.id.is_some() || grants.insert(name, entry.access).is_some() {
                return Err(WenlanError::Validation("Name each Space once.".into()));
            }
        }
        let address = address
            .map(|url| {
                reqwest::Url::parse(&url)
                    .map(|parsed| parsed.as_str().trim_end_matches('/').to_owned())
                    .map_err(|_| refuse("Check the team's invite address."))
            })
            .transpose()?;
        if invite {
            let base = address
                .as_deref()
                .ok_or_else(|| WenlanError::Validation(NO_INVITE_ADDRESS.into()))?;
            lines.push(format!("Link for {}.", visible(base)?));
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
        for grant in [TeamAccess::Read, TeamAccess::Write] {
            let names = grants
                .iter()
                .filter(|(_, mode)| **mode == grant)
                .map(|(name, _)| visible(name).map(|n| format!("“{n}”")))
                .collect::<Result<Vec<_>, _>>()?;
            if !names.is_empty() {
                let when = if grant == TeamAccess::Write {
                    " after signing in"
                } else {
                    ""
                };
                lines.push(format!(
                    "Can {} {}{when}.",
                    if grant == TeamAccess::Read {
                        "read"
                    } else {
                        "edit"
                    },
                    names.join(", ")
                ));
            }
        }
        let mut old = member.map(Member::space_grants).unwrap_or_default();
        if let Some(member) = member {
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
            let mut lost = Vec::new();
            let mut editing = Vec::new();
            for (name, &grant) in &old {
                match grants.get(name.as_str()) {
                    None => lost.push(format!("“{}” ({})", visible(name)?, access(grant))),
                    Some(TeamAccess::Read) if grant == TeamAccess::Write => {
                        editing.push(format!("“{}”", visible(name)?));
                    }
                    _ => {}
                }
            }
            if !lost.is_empty() {
                lines.push(format!("Loses {}.", lost.join(", ")));
            }
            if !editing.is_empty() {
                lines.push(format!("Loses editing in {}.", editing.join(", ")));
            }
            if matches!(change, TeamChange::Remove { .. }) {
                lines.push("Loses all access. Copies already saved stay.".into());
            } else {
                if grants.is_empty() {
                    lines.push("No Spaces left.".into());
                }
                if !member.space_only {
                    lines.push("Only these Spaces. No future access from the team.".into());
                }
            }
        } else {
            lines.push(
                "Copies link to clipboard. Anyone with it can join until you remove them.".into(),
            );
        }
        // Check each distinct name in the question against the other names
        // shown and against the catalog. A grant can outlive its shared Space.
        let shown: HashSet<_> = grants
            .keys()
            .copied()
            .chain(old.keys().map(String::as_str))
            .collect();
        let mut names = HashSet::new();
        if shown.iter().any(|name| !names.insert(name_key(name)))
            || available
                .keys()
                .any(|name| !shown.contains(name.as_str()) && names.contains(&name_key(name)))
        {
            return Err(refuse("Two Spaces have names that look alike."));
        }
        let version = version::sha256_hex(&serde_json::to_vec(&(
            &snapshot, &change, &lines, &address,
        ))?);
        Ok(Self {
            version,
            snapshot,
            address,
            lines,
            change,
            member_id: member.map(|m| m.id.clone()).unwrap_or_default(),
        })
    }

    /// Recheck under the same locks as the write. Never look up a name again
    /// or take a new list of Spaces from the answer.
    pub fn apply(self, path: &Path) -> Result<(TeamChangeReply, Option<String>), WenlanError> {
        let mut settings_lock = None;
        change_team(path, |file| {
            // Hold the settings lock through the atomic replacement of team.json.
            settings_lock = Some(shared_space::lock_settings(
                &path.with_file_name(shared_space::SETTINGS_FILE),
            )?);
            if snapshot(path, file)?.0 != self.snapshot {
                return Err(WenlanError::Conflict("The team changed. Ask again.".into()));
            }
            let team = file.name.as_deref().unwrap_or_default().to_owned();
            let (message, link, removed) = match self.change {
                TeamChange::Invite { person, spaces } => {
                    let base = self
                        .address
                        .ok_or_else(|| refuse("Check the team's invite address."))?;
                    let (member, key) = add_member_in(file, &person, &spaces, !spaces.is_empty())?;
                    let link = wenlan_types::team::invite_link(&base, &key);
                    (
                        format!("Invited {} to {team}", member.name),
                        Some(link),
                        None,
                    )
                }
                TeamChange::ChangeSpaces { spaces, .. } => {
                    let member =
                        update_member_in(file, &self.member_id, None, Some(&spaces), true)?;
                    (
                        format!("Changed {}'s Spaces on {team}.", member.name),
                        None,
                        None,
                    )
                }
                TeamChange::Remove { .. } => {
                    let member = remove_member_in(file, &self.member_id)?;
                    (
                        format!("Removed {} from {team}.", member.name),
                        None,
                        Some(member.id),
                    )
                }
            };
            Ok((TeamChangeReply { message, link }, removed))
        })
    }
}
