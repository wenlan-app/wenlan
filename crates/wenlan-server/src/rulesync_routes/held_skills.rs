// SPDX-License-Identifier: Apache-2.0
//! Read-only view of every skill the person holds, for `read_skill`: the
//! adopted personal setup, the saved and accepted skills, and registry
//! skills that passed their checks. Errors carry a fixed reason code and
//! text; they never echo a request or a file.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

use axum::{http::HeaderMap, Json};
use sha2::{Digest, Sha256};
use wenlan_core::rulesync_adopt::AdoptedSkill;
use wenlan_core::rulesync_personal::credentials::contains_credential_bytes;
use wenlan_core::rulesync_personal::{PersonalTarget, PERSONAL_TARGETS};
use wenlan_core::rulesync_skill::SkillFiles;
use wenlan_core::rulesync_team::skills::ToAllTools;
use wenlan_core::skill_registry::{self, HeldRegistrySkills};
use wenlan_types::held_skills::{
    HeldSkillFileEntry, HeldSkillRead, HeldSkillReadRequest, HeldSkillScope, HeldSkillStore,
    HeldSkillSummary, HeldSkillsList, HELD_SKILL_MAX_FILE_BYTES,
};
use wenlan_types::personal_rules::WebSuggestionState;
use wenlan_types::skill_registry::Scope;

use super::personal_rules::require_local_reader;
use super::{Setup, Snapshot};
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
    held_and_key_like(personal, saved, registry, states, None).0
}

/// How a team share reads the person's skills.
pub(super) struct ForTeam<'a> {
    /// The tools `wenlan rules share` gives skills to.
    pub(super) every: Vec<&'static PersonalTarget>,
    /// The files of the skill folder at this path under home, as a tool
    /// holds it now; `None` when there is none or it can't be read.
    pub(super) on_disk: &'a dyn Fn(&Path) -> Option<SkillFiles>,
}

/// [`held_skills`], and the names left out because a file in some store
/// looks like a password or key. With `team`, a copy saved in Wenlan wins
/// over an adopted one, since that is the copy the tools get, and an adopted
/// skill each tool `wenlan rules share` gives skills to holds is kept for
/// every tool (see [`in_every_tool`]).
fn held_and_key_like(
    personal: &[AdoptedSkill],
    saved: Vec<(String, HeldSkillScope, SkillFiles)>,
    registry: HeldRegistrySkills,
    states: &BTreeMap<String, WebSuggestionState>,
    team: Option<&ForTeam>,
) -> (Vec<HeldSkill>, BTreeSet<String>) {
    let mut candidates: Vec<(String, HeldSkillStore, HeldSkillScope, SkillFiles)> = Vec::new();
    let saved_names: BTreeSet<String> = saved.iter().map(|(name, ..)| name.clone()).collect();
    let saved: Vec<_> = saved
        .into_iter()
        .map(|(name, scope, files)| (name, HeldSkillStore::Saved, scope, files))
        .collect();
    // A team share reads a saved copy first: it is the copy the tools get.
    let (saved_first, saved_after) = match team {
        Some(_) => (saved, Vec::new()),
        None => (Vec::new(), saved),
    };
    candidates.extend(saved_first);

    let mut by_name: BTreeMap<&str, Vec<&AdoptedSkill>> = BTreeMap::new();
    // A key in any adopted copy keeps the name out, whichever copy is read.
    let mut adopted_keys: BTreeSet<String> = BTreeSet::new();
    for skill in personal {
        by_name.entry(&skill.name).or_default().push(skill);
        if skill
            .files
            .values()
            .any(|bytes| contains_credential_bytes(bytes))
        {
            adopted_keys.insert(skill.name.clone());
        }
    }
    for (name, records) in by_name {
        // A copy in the shared folder wins, then one every tool holds. A
        // team share reads a saved copy instead, so it is not looked for.
        let in_every = |skill: &AdoptedSkill| {
            !skill.shared
                && !saved_names.contains(name)
                && team.is_some_and(|team| in_every_tool(&records, skill, team))
        };
        let mut picked: Option<(&AdoptedSkill, (bool, bool))> = None;
        for skill in &records {
            let rank = (skill.shared, in_every(skill));
            if picked.is_none_or(|(_, old)| old < rank) {
                picked = Some((skill, rank));
            }
        }
        let Some((skill, rank)) = picked else {
            continue;
        };
        let scope = if rank != (false, false) {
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
    candidates.extend(saved_after);
    let mut blocked: BTreeSet<String> = registry.withheld;
    for (record, files) in registry.ready {
        let scope = match record.scope {
            Scope::All => HeldSkillScope::Every,
            Scope::Space { name } => HeldSkillScope::Space { name },
        };
        candidates.push((record.name, HeldSkillStore::Registry, scope, files));
    }
    let mut key_like = BTreeSet::new();
    for name in adopted_keys {
        blocked.insert(name.clone());
        key_like.insert(name);
    }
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

/// Whether each tool `wenlan rules share` gives skills to holds this
/// adopted skill: the setup gave it there (after `wenlan rules share` or Use
/// in all tools, or each tool had it when the setup was taken in), or the
/// tool's folder holds the same skill (see [`same_skill`]). With no such
/// tool, nothing is.
fn in_every_tool(personal: &[&AdoptedSkill], skill: &AdoptedSkill, team: &ForTeam) -> bool {
    let mine = as_adopted(skill.files.clone());
    let same = |files: &SkillFiles| same_skill(&as_adopted(files.clone()), &mine);
    let plain = safe_request_path(&skill.name) && !skill.name.contains('/');
    !team.every.is_empty()
        && team.every.iter().all(|target| {
            personal.iter().any(|other| {
                other.name == skill.name && other.targets.contains(target.id) && same(&other.files)
            }) || plain
                && (team.on_disk)(&Path::new(target.skills.destination).join(&skill.name))
                    .map(as_adopted)
                    .is_some_and(|files| {
                        same(&files)
                            && !files.values().any(|bytes| contains_credential_bytes(bytes))
                    })
        })
}

/// A tool folder's files as taking the setup in reads them: without the
/// local tool state, version control and caches it leaves out (`.DS_Store`
/// and the like).
fn as_adopted(files: SkillFiles) -> SkillFiles {
    files
        .into_iter()
        .filter(|(path, _)| {
            !path.components().any(|part| {
                part.as_os_str().to_str().is_some_and(|part| {
                    wenlan_core::rulesync_adopt::skip_skill_asset(part)
                        || part.starts_with("._")
                        || part.eq_ignore_ascii_case("thumbs.db")
                        || part.eq_ignore_ascii_case("desktop.ini")
                        || part.eq_ignore_ascii_case(".ds_store")
                })
            })
        })
        .collect()
}

/// Whether two copies are the same skill as a tool reads it. Copying a
/// skill to a tool rewrites its SKILL.md front matter (quoting, folding,
/// blank lines after it), so `wenlan rules share` finds such a copy already
/// there: the same front matter settings with the same values, the same
/// text after it and the same other files count as the same skill.
fn same_skill(first: &SkillFiles, second: &SkillFiles) -> bool {
    let skill_md = Path::new("SKILL.md");
    super::skill_files_equal_ignoring_blank_lines(first, second)
        || first.len() == second.len()
            && first
                .iter()
                .all(|(path, bytes)| path == skill_md || second.get(path) == Some(bytes))
            && read_skill_md(first).is_some_and(|read| read_skill_md(second) == Some(read))
}

/// Front matter settings by key, with each value as a reader takes it (or
/// its raw lines, for a value that is not text).
type FrontMatter = BTreeMap<String, Option<String>>;

/// Each top-level front matter setting of the SKILL.md in `files`, with its
/// value as a reader takes it, and the text after the front matter; `None`
/// without a front matter that names the skill.
fn read_skill_md(files: &SkillFiles) -> Option<(FrontMatter, Vec<u8>)> {
    let bytes = files.get(Path::new("SKILL.md"))?;
    let (front, _, body) = super::split_skill_frontmatter(bytes)?;
    let (front, text) = (
        std::str::from_utf8(front).ok()?,
        std::str::from_utf8(bytes).ok()?,
    );
    // Each top-level key with the raw lines of its value, for a value a
    // reader does not take as text (a list, a map, true or a number).
    let mut raw: Vec<(String, Vec<&str>)> = Vec::new();
    for line in front.lines().skip(1) {
        if line.starts_with([' ', '\t', '-']) {
            if let Some((_, value)) = raw.last_mut() {
                value.push(line.trim_end());
            }
        } else if line.starts_with('#') {
            continue;
        } else if let Some((key, value)) = line.split_once(':') {
            raw.push((key.trim().to_string(), vec![value.trim()]));
        }
    }
    let settings: FrontMatter = raw
        .into_iter()
        .map(|(key, value)| {
            let read = skill_registry::front_matter_field(text, &key)
                .or_else(|| Some(value.join("\n")).filter(|_| key != "name"));
            (key, read)
        })
        .collect();
    settings
        .get("name")
        .is_some_and(Option::is_some)
        .then(|| (settings, body.to_vec()))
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
    // Read-only: no entry recovery, so a read never removes a pending file.
    held_for_team_in(
        &Setup::system_read_only()?,
        &skill_registry::default_wenlan_root(),
    )
}

/// [`held_for_team`] for the setup `setup` and the registry at `registry`.
pub(super) fn held_for_team_in(setup: &Setup, registry: &Path) -> anyhow::Result<TeamHeld> {
    let (held, _, key_like) = gather_in(setup, registry, false, true)?;
    // `wenlan rules share` passes over the names saved in Wenlan or held
    // for a review that was cut off.
    let (kept, held_for_review) = crate::rulesync_registry::kept_and_held_skill_names(&setup.data)?;
    let manifest = setup.load_if_present()?;
    let every = match &manifest {
        Some(manifest) => setup.share_targets(manifest),
        None => Vec::new(),
    };
    let adopted = manifest
        .as_ref()
        .map(|manifest| manifest.master.skills.as_slice())
        .unwrap_or_default();
    let root = setup.home_files().ok();
    // A tool that already holds another skill or folder of the name: `wenlan
    // rules share` leaves it there and so passes the name over.
    // The tools with another copy, and whether the setup keeps any apart.
    let own_copies = |skill: &HeldSkill| -> (Vec<String>, bool) {
        let (HeldSkillScope::Tools { tools }, HeldSkillStore::Personal, Some(root)) =
            (&skill.summary.scope, skill.summary.store, root.as_ref())
        else {
            return (Vec::new(), false);
        };
        let name = &skill.summary.name;
        if !safe_request_path(name) || name.contains('/') {
            return (Vec::new(), false);
        }
        // The adopted copy this skill is: the record kept for these tools.
        let listed: SkillFiles = skill
            .bytes
            .iter()
            .map(|(path, bytes)| (PathBuf::from(path), bytes.clone()))
            .collect();
        let mine = adopted
            .iter()
            .find(|record| {
                record.name == *name
                    && record.targets.len() == tools.len()
                    && tools.iter().all(|id| record.targets.contains(id))
            })
            .map_or(&listed, |record| &record.files);
        let mine = as_adopted(mine.clone());
        let mut named: Vec<String> = Vec::new();
        let mut kept_apart = false;
        for target in every
            .iter()
            .filter(|target| !tools.iter().any(|id| id == target.id))
        {
            let folder = Path::new(target.skills.destination).join(name);
            // The setup records this path: removing a folder there by hand
            // does not free it for `wenlan rules share`.
            let recorded = || {
                adopted
                    .iter()
                    .any(|record| record.name == *name && record.targets.contains(target.id))
                    || manifest.as_ref().is_some_and(|manifest| {
                        super::path_blocked(&manifest.unmanaged_skills, &folder)
                            || super::share::owned_by_setup(root, manifest, &folder).unwrap_or(true)
                    })
            };
            let (other, apart) = match root.read(&folder, false) {
                Ok(Snapshot::Absent) => (recorded(), true),
                // Another skill or an empty folder of the tool's own.
                Ok(snapshot) if snapshot.is_directory() => {
                    let same = super::share::disk_tree(root, &folder)
                        .ok()
                        .flatten()
                        .map(as_adopted)
                        .is_some_and(|own| !own.is_empty() && same_skill(&own, &mine));
                    (!same, recorded())
                }
                // A link, a file, or a path that can't be read: never one to
                // ask the person to remove.
                _ => (true, true),
            };
            if other {
                kept_apart |= apart;
                let tool = target.tool.display_name().to_string();
                if !named.contains(&tool) {
                    named.push(tool);
                }
            }
        }
        (named, kept_apart)
    };
    let to_all_tools = |skill: &HeldSkill| {
        let name = &skill.summary.name;
        if held_for_review.contains(name) {
            ToAllTools::FinishReview
        } else if kept.contains(name) {
            ToAllTools::SaveAgain
        } else {
            match own_copies(skill) {
                (tools, _) if tools.is_empty() => ToAllTools::RulesShare,
                (tools, kept_apart) => ToAllTools::OwnCopy { tools, kept_apart },
            }
        }
    };
    let skills = held
        .into_iter()
        .map(|skill| {
            (
                skill.summary.name.clone(),
                wenlan_core::rulesync_team::skills::HeldSkill {
                    to_all_tools: to_all_tools(&skill),
                    scope: skill.summary.scope,
                    files: skill.bytes,
                },
            )
        })
        .collect();
    Ok(TeamHeld { skills, key_like })
}

fn gather_with(with_disk: bool) -> anyhow::Result<(Vec<HeldSkill>, Vec<String>)> {
    // Read-only: no entry recovery, so a read never removes a pending file.
    let setup = Setup::system_read_only()?;
    let registry = skill_registry::default_wenlan_root();
    gather_in(&setup, &registry, with_disk, false).map(|(held, tools, _)| (held, tools))
}

/// With `for_team`, an adopted skill given to every tool `wenlan rules
/// share` reaches counts as kept for every tool, so the owner can share it
/// with the team; the person's own lists keep naming its tools.
fn gather_in(
    setup: &Setup,
    registry: &Path,
    with_disk: bool,
    for_team: bool,
) -> anyhow::Result<(Vec<HeldSkill>, Vec<String>, BTreeSet<String>)> {
    let manifest = setup.load_if_present()?;
    let personal = manifest
        .as_ref()
        .map(|manifest| manifest.master.skills.as_slice())
        .unwrap_or_default();
    let saved = crate::rulesync_registry::kept_skill_sources(&setup.data)?;
    let states = super::web_suggestions::skill_states(setup)?;
    let registry = skill_registry::held_ready_skills(registry)?;
    // A home Wenlan can't open holds no tool's copy.
    let root = for_team.then(|| setup.home_files().ok()).flatten();
    let on_disk = |folder: &Path| {
        let root = root.as_ref()?;
        super::share::disk_tree(root, folder).ok().flatten()
    };
    let team = match (&manifest, for_team) {
        (Some(manifest), true) => Some(ForTeam {
            every: setup.share_targets(manifest),
            on_disk: &on_disk,
        }),
        _ => None,
    };
    let (mut held, mut key_like) =
        held_and_key_like(personal, saved, registry, &states, team.as_ref());
    // A key in any saved copy of a name keeps it out too, not only in the
    // copy listed.
    let saved_keys = crate::rulesync_registry::kept_skill_key_names(&setup.data)?;
    held.retain(|skill| !saved_keys.contains(&skill.summary.name));
    key_like.extend(saved_keys);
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
    tokio::task::spawn_blocking(move || gather_with(with_disk))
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
