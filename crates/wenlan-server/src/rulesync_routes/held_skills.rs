// SPDX-License-Identifier: Apache-2.0
//! Read-only view of every skill the person holds, for `read_skill`: the
//! adopted personal setup, the saved and accepted skills, and registry
//! skills that passed their checks. Errors carry a fixed reason code and
//! text; they never echo a request or a file.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path};

use axum::{http::HeaderMap, Json};
use sha2::{Digest, Sha256};
use wenlan_core::rulesync_adopt::AdoptedSkill;
use wenlan_core::rulesync_personal::credentials::contains_credential_bytes;
use wenlan_core::rulesync_personal::PERSONAL_TARGETS;
use wenlan_core::rulesync_skill::SkillFiles;
use wenlan_core::skill_registry::{self, HeldRegistrySkills};
use wenlan_types::held_skills::{
    HeldSkillFileEntry, HeldSkillRead, HeldSkillReadRequest, HeldSkillScope, HeldSkillStore,
    HeldSkillSummary, HeldSkillsList, HELD_SKILL_MAX_FILE_BYTES,
};
use wenlan_types::personal_rules::WebSuggestionState;
use wenlan_types::skill_registry::Scope;

use super::personal_rules::require_local_reader;
use super::Setup;
use crate::error::ServerError;

const DESCRIPTION_MAX_CHARS: usize = 300;
const PATH_MAX_BYTES: usize = 512;

const UNKNOWN: &str = "held_skill_unknown: No such skill.";
const FILE_UNKNOWN: &str = "held_skill_file_unknown: No such file in that skill.";
const FILE_UNREADABLE: &str = "held_skill_file_unreadable: That file is not returned: only text \
     files of at most 64 KiB that cannot run are read.";
const UNAVAILABLE: &str = "Wenlan could not read the held skills.";

/// One listed skill and the bytes of its files, by listed path.
#[derive(Debug, Clone)]
pub(super) struct HeldSkill {
    summary: HeldSkillSummary,
    bytes: BTreeMap<String, Vec<u8>>,
}

/// Merge the three stores. A name is listed once: the personal setup wins,
/// then the saved skills, then the registry. A name the registry withholds,
/// or that holds a credential-shaped file in any store, is left out of every
/// store, since a copy of it may have reached a tool folder.
#[cfg(test)]
pub(super) fn held_skills(
    personal: &[AdoptedSkill],
    saved: Vec<(String, HeldSkillScope, SkillFiles)>,
    registry: HeldRegistrySkills,
    states: &BTreeMap<String, WebSuggestionState>,
) -> Vec<HeldSkill> {
    held_and_key_like(personal, saved, registry, states).0
}

/// [`held_skills`], and the names left out because a file in some store
/// looks like a password or key.
fn held_and_key_like(
    personal: &[AdoptedSkill],
    saved: Vec<(String, HeldSkillScope, SkillFiles)>,
    registry: HeldRegistrySkills,
    states: &BTreeMap<String, WebSuggestionState>,
) -> (Vec<HeldSkill>, BTreeSet<String>) {
    let mut candidates: Vec<(String, HeldSkillStore, HeldSkillScope, SkillFiles)> = Vec::new();

    let mut picked: BTreeMap<&str, &AdoptedSkill> = BTreeMap::new();
    for skill in personal {
        let keep = picked
            .get(skill.name.as_str())
            .is_none_or(|old| !old.shared && skill.shared);
        if keep {
            picked.insert(&skill.name, skill);
        }
    }
    for (name, skill) in picked {
        let scope = if skill.shared {
            HeldSkillScope::Every
        } else {
            HeldSkillScope::Tools {
                tools: skill.targets.iter().cloned().collect(),
            }
        };
        candidates.push((
            name.to_string(),
            HeldSkillStore::Personal,
            scope,
            skill.files.clone(),
        ));
    }
    for (name, scope, files) in saved {
        candidates.push((name, HeldSkillStore::Saved, scope, files));
    }
    let mut blocked: BTreeSet<String> = registry.withheld;
    for (record, files) in registry.ready {
        let scope = match record.scope {
            Scope::All => HeldSkillScope::Every,
            Scope::Space { name } => HeldSkillScope::Space { name },
        };
        candidates.push((record.name, HeldSkillStore::Registry, scope, files));
    }
    let mut key_like = BTreeSet::new();
    for (name, _, _, files) in &candidates {
        if files.values().any(|bytes| contains_credential_bytes(bytes)) {
            blocked.insert(name.clone());
            key_like.insert(name.clone());
        }
    }

    let mut held: BTreeMap<String, HeldSkill> = BTreeMap::new();
    for (name, store, scope, files) in candidates {
        if blocked.contains(&name) || held.contains_key(&name) {
            continue;
        }
        let state = states.get(&name).cloned();
        if let Some(skill) = one_skill(name.clone(), store, scope, files, state) {
            held.insert(name, skill);
        }
    }
    (held.into_values().collect(), key_like)
}

fn one_skill(
    name: String,
    store: HeldSkillStore,
    scope: HeldSkillScope,
    files: SkillFiles,
    last_suggestion: Option<WebSuggestionState>,
) -> Option<HeldSkill> {
    let bytes: BTreeMap<String, Vec<u8>> = files
        .into_iter()
        .filter_map(|(path, bytes)| listed_path(&path).map(|path| (path, bytes)))
        .collect();
    let skill_md = std::str::from_utf8(bytes.get("SKILL.md")?).ok();
    let description = skill_md
        .and_then(|text| skill_registry::front_matter_field(text, "description"))
        .map(|text| one_line(&text))
        .filter(|text| !text.is_empty());
    let files = bytes
        .iter()
        .map(|(path, bytes)| HeldSkillFileEntry {
            path: path.clone(),
            readable: bytes.len() <= HELD_SKILL_MAX_FILE_BYTES
                && std::str::from_utf8(bytes).is_ok()
                && !skill_registry::is_runnable(path, bytes),
        })
        .collect();
    let version = listed_version(&bytes);
    Some(HeldSkill {
        summary: HeldSkillSummary {
            name,
            description,
            store,
            scope,
            files,
            version,
            last_suggestion,
            delivered: None,
        },
        bytes,
    })
}

fn listed_version(bytes: &BTreeMap<String, Vec<u8>>) -> String {
    let mut hash = Sha256::new();
    for (path, bytes) in bytes {
        hash.update(path.as_bytes());
        hash.update(b"\0");
        hash.update(bytes.len().to_string().as_bytes());
        hash.update(b"\0");
        hash.update(bytes);
    }
    super::sync_version(hash)
}

/// The version `read_skill` shows for these files.
pub(super) fn files_version(files: &SkillFiles) -> String {
    let bytes: BTreeMap<String, Vec<u8>> = files
        .iter()
        .filter_map(|(path, bytes)| listed_path(path).map(|path| (path, bytes.clone())))
        .collect();
    listed_version(&bytes)
}

/// The `/`-separated path an AI tool sees, or `None` for a file that is not
/// listed: hidden (any part starts with `.`, which covers Wenlan's own
/// `.wenlan` folder and marker) or not a plain relative UTF-8 path.
fn listed_path(path: &Path) -> Option<String> {
    let mut parts = Vec::new();
    for component in path.components() {
        let Component::Normal(part) = component else {
            return None;
        };
        let part = part.to_str()?;
        if part.starts_with('.') || part.contains('\\') {
            return None;
        }
        parts.push(part);
    }
    let joined = parts.join("/");
    safe_request_path(&joined).then_some(joined)
}

fn one_line(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= DESCRIPTION_MAX_CHARS {
        return line;
    }
    let mut cut: String = line.chars().take(DESCRIPTION_MAX_CHARS).collect();
    cut.push('…');
    cut
}

/// A path an AI tool may ask for. It is only ever looked up among the listed
/// paths, never opened.
fn safe_request_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= PATH_MAX_BYTES
        && !path.contains('\\')
        && !path.chars().any(char::is_control)
        && path
            .split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.'))
}

pub(super) fn read_held(
    skills: &[HeldSkill],
    request: HeldSkillReadRequest,
) -> Result<HeldSkillRead, ServerError> {
    let refuse = |reason: &'static str| ServerError::ValidationError(reason.into());
    let skill = skills
        .iter()
        .find(|skill| skill.summary.name == request.name)
        .ok_or_else(|| refuse(UNKNOWN))?;
    let file = request.file.unwrap_or_else(|| "SKILL.md".to_string());
    if !safe_request_path(&file) {
        return Err(refuse(FILE_UNKNOWN));
    }
    let entry = skill
        .summary
        .files
        .iter()
        .find(|entry| entry.path == file)
        .ok_or_else(|| refuse(FILE_UNKNOWN))?;
    if !entry.readable {
        return Err(refuse(FILE_UNREADABLE));
    }
    let text = skill
        .bytes
        .get(&file)
        .and_then(|bytes| String::from_utf8(bytes.clone()).ok())
        .ok_or_else(|| refuse(FILE_UNREADABLE))?;
    let summary = skill.summary.clone();
    Ok(HeldSkillRead {
        name: summary.name,
        description: summary.description,
        store: summary.store,
        scope: summary.scope,
        file,
        text,
        files: summary.files,
        version: summary.version,
        last_suggestion: summary.last_suggestion,
    })
}

/// Which managed tools hold each listed skill on disk now, and the managed
/// tools themselves. A skill kept for every tool may still sit in only some
/// of their folders, so the Skills page groups by what is on disk. Only
/// reads: a folder that can't be read counts as not holding the skill.
pub(super) fn place_on_disk(
    home: &Path,
    managed: &[&str],
    adopted: &[AdoptedSkill],
    skills: &mut [HeldSkillSummary],
) -> Vec<String> {
    let managed: Vec<_> = PERSONAL_TARGETS
        .iter()
        .filter(|target| managed.contains(&target.id))
        .collect();
    for skill in skills.iter_mut() {
        // A Space's skill is listed by its Space; a name that isn't one plain
        // folder name is never looked up.
        if matches!(skill.scope, HeldSkillScope::Space { .. })
            || !safe_request_path(&skill.name)
            || skill.name.contains('/')
        {
            continue;
        }
        let adopted = adopted.iter().find(|held| held.name == skill.name);
        let holds = |folder: &Path| home.join(folder).join("SKILL.md").is_file();
        let delivered = managed
            .iter()
            .filter(|target| {
                target
                    .skill_roots()
                    .any(|root| holds(&Path::new(root).join(&skill.name)))
                    || adopted
                        .and_then(|held| held.locations.get(target.id))
                        .is_some_and(|folders| folders.iter().any(|folder| holds(folder)))
            })
            .map(|target| target.id.to_owned())
            .collect();
        skill.delivered = Some(delivered);
    }
    managed.iter().map(|target| target.id.to_owned()).collect()
}

/// The person's skills as a team share reads them.
pub(crate) struct TeamHeld {
    /// Every skill the person holds, by name: where it is used and its
    /// listed files.
    pub(crate) skills: BTreeMap<String, wenlan_core::rulesync_team::skills::HeldSkill>,
    /// Names the person holds that are left out of their skills because a
    /// file looks like a password or key.
    pub(crate) key_like: BTreeSet<String>,
}

/// Every skill the person holds, as a team share reads it. A read error is
/// an error, never an empty list, so a share is not refused as "not yours"
/// by mistake.
pub(crate) fn held_for_team() -> anyhow::Result<TeamHeld> {
    let (held, _, key_like) = gather_with(false)?;
    let skills = held
        .into_iter()
        .map(|skill| {
            (
                skill.summary.name.clone(),
                wenlan_core::rulesync_team::skills::HeldSkill {
                    scope: skill.summary.scope,
                    files: skill.bytes,
                },
            )
        })
        .collect();
    Ok(TeamHeld { skills, key_like })
}

fn gather_with(with_disk: bool) -> anyhow::Result<(Vec<HeldSkill>, Vec<String>, BTreeSet<String>)> {
    // Read-only: no entry recovery, so a read never removes a pending file.
    let setup = Setup::system_read_only()?;
    let manifest = setup.load_if_present()?;
    let personal = manifest
        .as_ref()
        .map(|manifest| manifest.master.skills.as_slice())
        .unwrap_or_default();
    let saved = crate::rulesync_registry::kept_skill_sources(&setup.data)?;
    let states = super::web_suggestions::skill_states(&setup)?;
    let registry = skill_registry::held_ready_skills(&skill_registry::default_wenlan_root())?;
    let (mut held, key_like) = held_and_key_like(personal, saved, registry, &states);
    let tools = match manifest.as_ref().filter(|_| with_disk) {
        Some(manifest) => {
            let mut summaries: Vec<_> = held.iter().map(|skill| skill.summary.clone()).collect();
            let managed: Vec<&str> = PERSONAL_TARGETS
                .iter()
                .map(|target| target.id)
                .filter(|id| manifest.master.enrolls_target(id))
                .collect();
            let tools = place_on_disk(&setup.home, &managed, personal, &mut summaries);
            for (skill, summary) in held.iter_mut().zip(summaries) {
                skill.summary = summary;
            }
            tools
        }
        None => Vec::new(),
    };
    Ok((held, tools, key_like))
}

async fn gathered(headers: &HeaderMap) -> Result<Vec<HeldSkill>, ServerError> {
    gathered_with(headers, false).await.map(|(held, _)| held)
}

async fn gathered_with(
    headers: &HeaderMap,
    with_disk: bool,
) -> Result<(Vec<HeldSkill>, Vec<String>), ServerError> {
    // Like the personal rules, these belong to no Space: the route is
    // Global, and the MCP server and relay refuse Space-bound callers.
    require_local_reader(headers)?;
    tokio::task::spawn_blocking(move || {
        gather_with(with_disk).map(|(held, tools, _)| (held, tools))
    })
    .await
    .map_err(|_| ServerError::Internal(UNAVAILABLE.into()))?
    .map_err(|error| {
        tracing::warn!(error = %error, "held skills could not be read");
        ServerError::Internal(UNAVAILABLE.into())
    })
}

pub(super) async fn list(headers: HeaderMap) -> Result<Json<HeldSkillsList>, ServerError> {
    let (skills, tools) = gathered_with(&headers, true).await?;
    Ok(Json(HeldSkillsList {
        skills: skills.into_iter().map(|skill| skill.summary).collect(),
        tools,
    }))
}

pub(super) async fn read(
    headers: HeaderMap,
    Json(request): Json<HeldSkillReadRequest>,
) -> Result<Json<HeldSkillRead>, ServerError> {
    let skills = gathered(&headers).await?;
    read_held(&skills, request).map(Json)
}

#[cfg(test)]
#[path = "held_skills_tests.rs"]
mod tests;
