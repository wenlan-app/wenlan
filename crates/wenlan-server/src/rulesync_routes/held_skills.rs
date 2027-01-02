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
use wenlan_core::rulesync_personal::{personal_target, PersonalTarget, PERSONAL_TARGETS};
use wenlan_core::rulesync_skill::SkillFiles;
use wenlan_core::rulesync_team::skills::ToAllTools;
use wenlan_core::skill_registry::{self, HeldRegistrySkills};
use wenlan_types::held_skills::{
    HeldSkillFileEntry, HeldSkillRead, HeldSkillReadRequest, HeldSkillScope, HeldSkillStore,
    HeldSkillSummary, HeldSkillsAutoShare, HeldSkillsList, SkillSetBy, HELD_SKILL_MAX_FILE_BYTES,
};
use wenlan_types::personal_rules::WebSuggestionState;
use wenlan_types::shared_space::{NotSynced, NotSyncedKind, NotSyncedWhy};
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
/// Longest file, in bytes, whose text the person reads on this computer. The
/// smaller limit is for an AI tool's context, not for a person's screen.
const PERSON_MAX_FILE_BYTES: usize = 1024 * 1024;
const FILE_TOO_LONG: &str = "held_skill_file_too_long: That file is over 1 MB, too long to show \
     here. Your AI tools still have it.";
const UNAVAILABLE: &str = "Wenlan could not read the held skills.";
const WITHHELD: &str = "held_skill_withheld: That skill's text is not returned: Wenlan does not \
     update it in your tools; its line in the list says why. Remove it, or install it again once \
     its check passes.";
/// The tile's line for an installed skill whose safety check did not pass:
/// what happened, and what the person can do next on any surface. Copies an
/// earlier delivery left in the tools may still be there, so it never says
/// no tool has it.
pub(super) const CHECK_FAILED_REASON: &str = "Its safety check did not pass, so Wenlan does not \
     update it in your tools. Remove it, or install it again once its check passes.";
/// The tile's line for an installed skill whose stored files Wenlan cannot
/// read whole.
pub(super) const UNREADABLE_REASON: &str = "Wenlan could not read its stored files whole (too \
     large, or changed since it was installed), so Wenlan does not update it in your tools. Remove \
     it, or install it again.";
const WENLAN_OWN_SKILLS: &[&str] = &[
    "wenlan",
    "brief",
    "capture",
    "handoff",
    "recall",
    "how-i-work",
];
const WENLAN_OWN_SKILL_SOURCES: &[(&str, &str)] = &[
    (
        "wenlan",
        include_str!("../../../../plugin/skills/wenlan/SKILL.md"),
    ),
    (
        "brief",
        include_str!("../../../../plugin/skills/brief/SKILL.md"),
    ),
    (
        "capture",
        include_str!("../../../../plugin/skills/capture/SKILL.md"),
    ),
    (
        "handoff",
        include_str!("../../../../plugin/skills/handoff/SKILL.md"),
    ),
    (
        "recall",
        include_str!("../../../../plugin/skills/recall/SKILL.md"),
    ),
    (
        "how-i-work",
        include_str!("../../../../plugin/skills/how-i-work/SKILL.md"),
    ),
];

fn kimi_code_target(target: &str) -> bool {
    matches!(target, "kimi_code" | "kimi-code")
}

fn kimi_desktop_target(target: &str) -> bool {
    matches!(target, "kimi_desktop" | "kimi-desktop")
}

fn kimi_skill_roots(home: &Path, config_dir: Option<&Path>, target: &str) -> Vec<PathBuf> {
    if kimi_code_target(target) {
        vec![home.join(".agents/skills")]
    } else if kimi_desktop_target(target) {
        config_dir
            .map(|config| vec![config.join("kimi-desktop/daimon-share/daimon/skills")])
            .unwrap_or_default()
    } else {
        Vec::new()
    }
}

fn has_managed_wenlan_bundle(root: &Path) -> bool {
    WENLAN_OWN_SKILLS.iter().any(|name| {
        wenlan_bundle_copy_name(name).is_some_and(|copy| {
            let skill = root.join(copy);
            skill.join("SKILL.md").is_file() && skill.join(".wenlan-managed").is_file()
        })
    })
}

fn managed_targets(
    home: &Path,
    config_dir: Option<&Path>,
    enrolled: impl Iterator<Item = &'static str>,
) -> Vec<&'static str> {
    let mut managed: Vec<_> = enrolled.collect();
    if has_managed_wenlan_bundle(&home.join(".agents/skills")) && !managed.contains(&"kimi_code") {
        managed.push("kimi_code");
    }
    if config_dir.is_some_and(|config| {
        has_managed_wenlan_bundle(&config.join("kimi-desktop/daimon-share/daimon/skills"))
    }) && !managed.contains(&"kimi_desktop")
    {
        managed.push("kimi_desktop");
    }
    managed
}

fn personal_config_dir() -> Option<PathBuf> {
    if let Some(state) = std::env::var_os("WENLAN_DEV_STATE_DIR").filter(|path| !path.is_empty()) {
        return Some(PathBuf::from(state).join("ai-tools/config"));
    }
    wenlan_core::config::may_write_tool_files()
        .then(dirs::config_dir)
        .flatten()
}

pub(super) fn canonical_wenlan_copy(name: &str, files: &SkillFiles) -> Option<&'static str> {
    let marker = files.get(Path::new(".wenlan-managed"))?;
    let marker = std::str::from_utf8(marker).ok()?.trim();
    if marker.len() != 16 || !marker.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    canonical_wenlan_name(name)
}

fn adopted_wenlan_copy(skill: &AdoptedSkill) -> Option<&'static str> {
    canonical_wenlan_copy(&skill.name, &skill.files).or_else(|| {
        super::share::is_old_wenlan_copy(skill)
            .then(|| canonical_wenlan_name(&skill.name))
            .flatten()
    })
}

fn has_credential_like_file(files: &SkillFiles) -> bool {
    let marker = files
        .get(Path::new(".wenlan-managed"))
        .map(|bytes| bytes.as_slice());
    files.iter().any(|(path, bytes)| {
        contains_credential_bytes(bytes)
            && !wenlan_core::rulesync_adopt::shipped_bundle_resolver(path, bytes, marker)
    })
}

/// An old Wenlan copy of a built-in folds into the built-in's name; any
/// other skill keeps its own name.
pub(super) fn listed_adopted_name(skill: &AdoptedSkill) -> String {
    if super::share::is_old_wenlan_copy(skill) {
        if let Some(name) = adopted_wenlan_copy(skill) {
            return name.to_owned();
        }
    }
    skill.name.clone()
}

pub(super) fn canonical_wenlan_name(name: &str) -> Option<&'static str> {
    let mut candidate = name;
    loop {
        if let Some(owned) = WENLAN_OWN_SKILLS
            .iter()
            .copied()
            .find(|owned| candidate == *owned)
        {
            return Some(owned);
        }
        candidate = candidate.strip_prefix("wenlan-")?;
    }
}

fn wenlan_bundle_copy_name(name: &str) -> Option<String> {
    WENLAN_OWN_SKILLS.contains(&name).then(|| {
        if name == "wenlan" {
            "wenlan".into()
        } else {
            format!("wenlan-{name}")
        }
    })
}

fn has_managed_wenlan_copy(home: &Path, target: &PersonalTarget, name: &str) -> bool {
    let Some(copy_name) = wenlan_bundle_copy_name(name) else {
        return false;
    };
    target.skill_roots().any(|root| {
        let folder = home.join(root).join(&copy_name);
        folder.join("SKILL.md").is_file()
            && std::fs::read(folder.join(".wenlan-managed"))
                .ok()
                .is_some_and(|bytes| {
                    let marker = String::from_utf8_lossy(&bytes);
                    let marker = marker.trim();
                    marker.len() == 16 && marker.bytes().all(|byte| byte.is_ascii_hexdigit())
                })
    })
}

fn add_observed_wenlan_skills(
    home: &Path,
    codex_home: Option<&Path>,
    config_dir: Option<&Path>,
    managed: &[&str],
    skills: &mut Vec<HeldSkill>,
) {
    let default_codex_home = home.join(".codex");
    for (name, text) in WENLAN_OWN_SKILL_SOURCES {
        let existing = skills.iter().position(|skill| {
            skill.wenlan_owned && canonical_wenlan_name(&skill.summary.name) == Some(*name)
        });
        let mut listed_name = (*name).to_owned();
        while existing.is_none() && skills.iter().any(|skill| skill.summary.name == listed_name) {
            listed_name = format!("wenlan-{listed_name}");
        }
        if let Some(index) = existing {
            listed_name = skills[index].summary.name.clone();
        }
        let plugin_observed = managed.iter().any(|target_id| {
            plugin_enabled_at(home, codex_home.unwrap_or(&default_codex_home), target_id)
        });
        let observed = plugin_observed
            || managed.iter().any(|target_id| {
                let regular_copy = PERSONAL_TARGETS
                    .iter()
                    .find(|target| target.id == *target_id)
                    .is_some_and(|target| has_managed_wenlan_copy(home, target, name));
                let kimi_copy = wenlan_bundle_copy_name(name).is_some_and(|copy| {
                    kimi_skill_roots(home, config_dir, target_id)
                        .iter()
                        .any(|root| {
                            let folder = root.join(&copy);
                            folder.join("SKILL.md").is_file()
                                && folder.join(".wenlan-managed").is_file()
                        })
                });
                regular_copy || kimi_copy
            });
        if !observed
            || existing.is_some_and(|index| !plugin_observed || !skills[index].exact_builtin_copy)
        {
            continue;
        }
        let mut files = BTreeMap::from([(PathBuf::from("SKILL.md"), text.as_bytes().to_vec())]);
        if *name == "wenlan" {
            files.insert(
                PathBuf::from("references/status.md"),
                include_bytes!("../../../../plugin/skills/wenlan/references/status.md").to_vec(),
            );
            files.insert(
                PathBuf::from("references/team.md"),
                include_bytes!("../../../../plugin/skills/wenlan/references/team.md").to_vec(),
            );
        }
        if let Some(skill) = one_skill(
            listed_name,
            HeldSkillStore::Builtin,
            HeldSkillScope::Every,
            files,
            None,
            false,
        ) {
            if let Some(index) = existing {
                skills[index] = skill;
            } else {
                skills.push(skill);
            }
        }
    }
    skills.sort_by(|left, right| left.summary.name.cmp(&right.summary.name));
}

pub(super) fn plugin_enabled_at(home: &Path, codex_home: &Path, target: &str) -> bool {
    match target {
        "claudecode" => std::fs::read(home.join(".claude/settings.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .and_then(|value| value.get("enabledPlugins").cloned())
            .and_then(|value| value.as_object().cloned())
            .is_some_and(|plugins| {
                plugins
                    .iter()
                    .any(|(key, value)| key.starts_with("wenlan@") && value.as_bool() == Some(true))
            }),
        "codexcli" => std::fs::read_to_string(codex_home.join("config.toml"))
            .ok()
            .and_then(|text| text.parse::<toml::Value>().ok())
            .and_then(|value| value.get("plugins").cloned())
            .and_then(|value| value.as_table().cloned())
            .is_some_and(|plugins| {
                plugins.iter().any(|(key, value)| {
                    key.starts_with("wenlan@")
                        && value.get("enabled").and_then(toml::Value::as_bool) == Some(true)
                })
            }),
        _ => false,
    }
}

/// One listed skill and the bytes of its files, by listed path.
#[derive(Debug, Clone)]
pub(super) struct HeldSkill {
    pub(super) summary: HeldSkillSummary,
    bytes: BTreeMap<String, Vec<u8>>,
    wenlan_owned: bool,
    exact_builtin_copy: bool,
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
    held_and_key_like(personal, saved, &BTreeSet::new(), registry, states, None).0
}

/// How a team share reads the person's skills.
pub(super) struct ForTeam<'a> {
    /// The tools `wenlan rules share` gives skills to.
    pub(super) every: Vec<&'static PersonalTarget>,
    /// The files of the skill folder at this path under home, as a tool
    /// holds it now; `None` when there is none or it can't be read.
    pub(super) on_disk: &'a dyn Fn(&Path) -> Option<SkillFiles>,
}

// Adopted targets use rulesync IDs (claudecode). Saved variants use
// SavedSkillTool's wire names (claude_code). Accept both forms.
fn saved_for_target(tools: &[String], id: &str) -> bool {
    tools.iter().any(|tool| tool == id)
        || personal_target(id).is_some_and(|target| {
            serde_json::to_value(target.tool)
                .is_ok_and(|name| tools.iter().any(|tool| name == tool.as_str()))
        })
}

/// [`held_skills`], and the names left out because a file in some store
/// looks like a password or key. With `team`, a copy saved in Wenlan wins
/// over an adopted one, since that is the copy the tools get, and an adopted
/// skill each tool `wenlan rules share` gives skills to holds is kept for
/// every tool (see [`in_every_tool`]).
fn held_and_key_like(
    personal: &[AdoptedSkill],
    saved: Vec<(String, HeldSkillScope, SkillFiles)>,
    restored: &BTreeSet<String>,
    registry: HeldRegistrySkills,
    states: &BTreeMap<String, WebSuggestionState>,
    team: Option<&ForTeam>,
) -> (Vec<HeldSkill>, BTreeSet<String>) {
    let mut candidates: Vec<(String, HeldSkillStore, HeldSkillScope, SkillFiles, bool)> =
        Vec::new();
    let saved_names: BTreeSet<String> = saved.iter().map(|(name, ..)| name.clone()).collect();
    // A change saved in Wenlan goes to every tool from the saved copy, and the
    // adopted one stays as it was brought in. Whoever reads the skill gets the
    // words the tools have, or an edit of the old ones would undo the change.
    // After a restore the saved copy may be the older one, until it is given
    // out again.
    let in_the_tools: BTreeMap<String, (HeldSkillScope, SkillFiles)> = saved
        .iter()
        .filter(|(name, ..)| !restored.contains(name))
        .map(|(name, scope, files)| (name.clone(), (scope.clone(), files.clone())))
        .collect();
    let saved: Vec<_> = saved
        .into_iter()
        .map(|(name, scope, files)| (name, HeldSkillStore::Saved, scope, files, false))
        .collect();
    // Who set each personal and installed skill, by name.
    let mut first_found: BTreeMap<String, SkillSetBy> = BTreeMap::new();
    let mut sources: BTreeMap<String, String> = BTreeMap::new();
    // A team share reads a saved copy first: it is the copy the tools get.
    let (saved_first, saved_after) = match team {
        Some(_) => (saved, Vec::new()),
        None => (Vec::new(), saved),
    };
    candidates.extend(saved_first);

    // A Wenlan plugin copy of one of its own skills is listed by its own
    // name, unless the person has a skill of that name.
    let person_names: BTreeSet<_> = personal
        .iter()
        .filter(|skill| !super::share::is_old_wenlan_copy(skill))
        .map(|skill| skill.name.as_str())
        .chain(saved_names.iter().map(String::as_str))
        .chain(
            registry
                .ready
                .iter()
                .map(|(record, _)| record.name.as_str()),
        )
        .collect();
    let listed_name = |skill: &AdoptedSkill| match adopted_wenlan_copy(skill) {
        Some(name) => {
            let mut name = name.to_owned();
            while person_names.contains(name.as_str()) {
                name = format!("wenlan-{name}");
            }
            name
        }
        None => skill.name.clone(),
    };
    let mut by_name: BTreeMap<String, Vec<&AdoptedSkill>> = BTreeMap::new();
    // A key in any adopted copy keeps the name out, whichever copy is read.
    let mut adopted_keys: BTreeSet<String> = BTreeSet::new();
    for skill in personal {
        let name = listed_name(skill);
        if has_credential_like_file(&skill.files) {
            adopted_keys.insert(name.clone());
        }
        by_name.entry(name).or_default().push(skill);
    }
    for (name, records) in by_name {
        // A copy in the shared folder wins, then one every tool holds. A
        // team share reads a saved copy instead, so it is not looked for.
        let in_every = |skill: &AdoptedSkill| {
            !skill.shared
                && !saved_names.contains(&name)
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
        // Wenlan's own skills reach every tool through its plugin.
        let scope = if rank != (false, false) || adopted_wenlan_copy(skill).is_some() {
            HeldSkillScope::Every
        } else {
            HeldSkillScope::Tools {
                tools: skill.targets.iter().cloned().collect(),
            }
        };
        // Where it was first found, when only one tool ever held it; a
        // share's own record says it better (see `gather_in`).
        if records.len() == 1 && skill.targets.len() == 1 && !skill.shared {
            if let Some(tool) = skill.targets.first() {
                first_found.insert(
                    name.clone(),
                    SkillSetBy::PersonInTool {
                        tool: tool.clone(),
                        also: Vec::new(),
                    },
                );
            }
        }
        candidates.push((
            name.to_string(),
            if adopted_wenlan_copy(skill).is_some() {
                HeldSkillStore::Builtin
            } else {
                HeldSkillStore::Personal
            },
            scope,
            in_the_tools
                .get(&name)
                .filter(|(kept_for, _)| {
                    adopted_wenlan_copy(skill).is_none()
                        && match kept_for {
                            HeldSkillScope::Every => true,
                            // Kept for the only tools that have it.
                            HeldSkillScope::Tools { tools } => {
                                !skill.shared
                                    && !skill.targets.is_empty()
                                    && skill.targets.iter().all(|id| saved_for_target(tools, id))
                            }
                            HeldSkillScope::Space { .. } => false,
                        }
                })
                .map_or(&skill.files, |(_, files)| files)
                .clone(),
            adopted_wenlan_copy(skill).is_some(),
        ));
    }
    candidates.extend(saved_after);
    let mut blocked: BTreeSet<String> = registry.withheld;
    let unchecked = registry.unchecked;
    let unreadable = registry.unreadable;
    for (record, files) in registry.ready {
        let scope = match record.scope {
            Scope::All => HeldSkillScope::Every,
            Scope::Space { name } => HeldSkillScope::Space { name },
        };
        sources.entry(record.name.clone()).or_insert(record.source);
        candidates.push((record.name, HeldSkillStore::Registry, scope, files, false));
    }
    let mut key_like = BTreeSet::new();
    for name in adopted_keys {
        blocked.insert(name.clone());
        key_like.insert(name);
    }
    for (name, _, _, files, _) in &candidates {
        if has_credential_like_file(files) {
            blocked.insert(name.clone());
            key_like.insert(name.clone());
        }
    }

    let mut held: BTreeMap<String, HeldSkill> = BTreeMap::new();
    for (name, store, scope, files, owned) in candidates {
        if blocked.contains(&name) || held.contains_key(&name) {
            continue;
        }
        let state = states.get(&name).cloned();
        if let Some(mut skill) = one_skill(name.clone(), store, scope, files, state, owned) {
            if !skill.wenlan_owned {
                skill.summary.set_by = match store {
                    HeldSkillStore::Saved => Some(SkillSetBy::Saved { by: None }),
                    HeldSkillStore::Registry => {
                        sources.get(&name).map(|source| SkillSetBy::Installed {
                            source: source.clone(),
                        })
                    }
                    HeldSkillStore::Personal => first_found.get(&name).cloned(),
                    HeldSkillStore::Builtin => None,
                };
            }
            held.insert(name, skill);
        }
    }
    // An installed skill whose safety check did not pass, or whose stored
    // files cannot be read whole, is still the person's: it is listed under
    // its own name (every list counts it, the Skills page as well), though
    // no other copy of the name is. Only its name, description and why: no
    // files, so nothing reads or shares it.
    let withheld = unchecked
        .into_iter()
        .filter(|(_, files)| !files.values().any(|bytes| contains_credential_bytes(bytes)))
        .map(|(record, _)| (record, CHECK_FAILED_REASON))
        .chain(
            unreadable
                .into_iter()
                .map(|record| (record, UNREADABLE_REASON)),
        );
    for (record, reason) in withheld {
        if held.contains_key(&record.name) || key_like.contains(&record.name) {
            continue;
        }
        let state = states.get(&record.name).cloned();
        held.insert(record.name.clone(), withheld_skill(record, reason, state));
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
    owned: bool,
) -> Option<HeldSkill> {
    let wenlan_owned = store == HeldSkillStore::Builtin || owned;
    let exact_builtin_copy = wenlan_owned
        && canonical_wenlan_name(&name)
            .is_some_and(|canonical| super::skill_remove::is_exact_builtin_copy(canonical, &files));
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
            readable: bytes.len() <= HELD_SKILL_MAX_FILE_BYTES && is_plain_text(path, bytes),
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
            shared: false,
            reason: None,
            old_copy: false,
            only_tool_id: None,
            only_tool: None,
            withheld: false,
            left_out: Vec::new(),
            set_by: wenlan_owned.then_some(SkillSetBy::Wenlan),
        },
        bytes,
        wenlan_owned,
        exact_builtin_copy,
    })
}

/// An installed skill no tool gets, as the lists name it: in no tool, with
/// why, and with no files or text.
fn withheld_skill(
    record: wenlan_types::skill_registry::InstalledSkill,
    reason: &str,
    last_suggestion: Option<WebSuggestionState>,
) -> HeldSkill {
    HeldSkill {
        summary: HeldSkillSummary {
            description: record
                .description
                .as_deref()
                .map(one_line)
                .filter(|text| !text.is_empty()),
            version: listed_version(&BTreeMap::new()),
            name: record.name,
            store: HeldSkillStore::Registry,
            scope: HeldSkillScope::Tools { tools: Vec::new() },
            files: Vec::new(),
            last_suggestion,
            delivered: None,
            shared: false,
            reason: Some(reason.into()),
            old_copy: false,
            only_tool_id: None,
            only_tool: None,
            withheld: true,
            left_out: Vec::new(),
            set_by: Some(SkillSetBy::Installed {
                source: record.source.clone(),
            }),
        },
        bytes: BTreeMap::new(),
        wenlan_owned: false,
        exact_builtin_copy: false,
    }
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
pub(crate) fn files_version(files: &SkillFiles) -> String {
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

/// Whether a file is text that cannot run, whatever its length.
fn is_plain_text(path: &str, bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes).is_ok() && !skill_registry::is_runnable(path, bytes)
}

/// One file of a held skill. `person`: read by the person on this computer,
/// who may open a longer file than an AI tool is given.
pub(super) fn read_held(
    skills: &[HeldSkill],
    request: HeldSkillReadRequest,
    person: bool,
) -> Result<HeldSkillRead, ServerError> {
    let refuse = |reason: &'static str| ServerError::ValidationError(reason.into());
    let skill = skills
        .iter()
        .find(|skill| skill.summary.name == request.name)
        .ok_or_else(|| refuse(UNKNOWN))?;
    if skill.summary.withheld {
        return Err(refuse(WITHHELD));
    }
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
        let long_text = skill
            .bytes
            .get(&file)
            .filter(|bytes| person && is_plain_text(&file, bytes))
            .ok_or_else(|| refuse(FILE_UNREADABLE))?;
        if long_text.len() > PERSON_MAX_FILE_BYTES {
            return Err(refuse(FILE_TOO_LONG));
        }
    }
    let text = skill
        .bytes
        .get(&file)
        .and_then(|bytes| String::from_utf8(bytes.clone()).ok())
        .ok_or_else(|| refuse(FILE_UNREADABLE))?;
    let summary = skill.summary.clone();
    let description = if file == "SKILL.md" {
        skill_registry::front_matter_field(&text, "description")
            .map(|value| value.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|value| !value.is_empty())
            .or(summary.description)
    } else {
        summary.description
    };
    Ok(HeldSkillRead {
        name: summary.name,
        description,
        store: summary.store,
        scope: summary.scope,
        file,
        text,
        files: summary.files,
        version: summary.version,
        last_suggestion: summary.last_suggestion,
        set_aside: None,
    })
}

/// Which managed tools hold each listed skill on disk now, and the managed
/// tools themselves. A skill kept for every tool may still sit in only some
/// of their folders, so the Skills page groups by what is on disk. Only
/// reads: a folder that can't be read counts as not holding the skill.
#[cfg(test)]
pub(super) fn place_on_disk(
    home: &Path,
    managed: &[&str],
    adopted: &[AdoptedSkill],
    skills: &mut [HeldSkillSummary],
) -> Vec<String> {
    place_on_disk_at(home, None, None, managed, adopted, skills)
}

fn place_on_disk_at(
    home: &Path,
    codex_home: Option<&Path>,
    config_dir: Option<&Path>,
    managed: &[&str],
    adopted: &[AdoptedSkill],
    skills: &mut [HeldSkillSummary],
) -> Vec<String> {
    let managed: Vec<_> = managed.to_vec();
    for skill in skills.iter_mut() {
        // No tool gets a skill whose safety check did not pass: its row
        // says so, whatever a tool's folder holds under the name.
        if skill.withheld {
            continue;
        }
        let canonical_name = canonical_wenlan_name(&skill.name);
        let all_adopted = adopted;
        let adopted = adopted
            .iter()
            .find(|held| {
                skill.store == HeldSkillStore::Personal
                    && listed_adopted_name(held) == skill.name
                    && !super::share::is_old_wenlan_copy(held)
            })
            .or_else(|| {
                (skill.store == HeldSkillStore::Builtin)
                    .then(|| {
                        adopted
                            .iter()
                            .find(|held| adopted_wenlan_copy(held) == canonical_name)
                    })
                    .flatten()
            });
        let mixed_name = adopted.is_some_and(|selected| {
            all_adopted
                .iter()
                .any(|held| held.name == selected.name && !super::share::is_old_wenlan_copy(held))
                && all_adopted.iter().any(|held| {
                    held.name == selected.name && super::share::is_old_wenlan_copy(held)
                })
        });
        let owned = if skill.store == HeldSkillStore::Builtin {
            canonical_name
        } else {
            adopted.and_then(adopted_wenlan_copy)
        };
        let managed: Vec<_> = managed
            .iter()
            .copied()
            .filter(|target| {
                owned.is_some()
                    || PERSONAL_TARGETS
                        .iter()
                        .any(|personal| personal.id == *target)
            })
            .collect();
        // A Space's skill is listed by its Space; a name that isn't one plain
        // folder name is never looked up.
        if let HeldSkillScope::Space { name } = &skill.scope {
            skill.reason = Some(format!("This skill is only for the {name} Space."));
            continue;
        }
        if !safe_request_path(&skill.name) || skill.name.contains('/') {
            continue;
        }
        let holds = |folder: &Path| home.join(folder).join("SKILL.md").is_file();
        let delivered: Vec<String> = managed
            .iter()
            .filter(|target_id| {
                let default_codex_home = home.join(".codex");
                let plugin_delivers = owned.is_some()
                    && plugin_enabled_at(
                        home,
                        codex_home.unwrap_or(&default_codex_home),
                        target_id,
                    );
                let target = PERSONAL_TARGETS
                    .iter()
                    .find(|target| target.id == **target_id);
                let bundle_delivers = owned.and_then(wenlan_bundle_copy_name).is_some_and(|copy| {
                    target.is_some_and(|target| {
                        target.skill_roots().any(|root| {
                            let folder = Path::new(root).join(&copy);
                            holds(&folder) && home.join(&folder).join(".wenlan-managed").is_file()
                        })
                    })
                });
                let kimi_delivers = owned.and_then(wenlan_bundle_copy_name).is_some_and(|copy| {
                    kimi_skill_roots(home, config_dir, target_id)
                        .iter()
                        .any(|root| {
                            let folder = root.join(&copy);
                            folder.join("SKILL.md").is_file()
                                && folder.join(".wenlan-managed").is_file()
                        })
                });
                let same_copy =
                    !mixed_name || adopted.is_some_and(|held| held.targets.contains(**target_id));
                plugin_delivers
                    || bundle_delivers
                    || kimi_delivers
                    || same_copy
                        && target.is_some_and(|target| {
                            target.skill_roots().any(|root| {
                                holds(
                                    &Path::new(root).join(
                                        adopted
                                            .map(|held| held.name.as_str())
                                            .unwrap_or(&skill.name),
                                    ),
                                )
                            })
                        })
                    || adopted
                        .and_then(|held| held.locations.get(**target_id))
                        .is_some_and(|folders| folders.iter().any(|folder| holds(folder)))
            })
            .map(|target| target.to_string())
            .collect();
        skill.shared = !managed.is_empty() && delivered.len() == managed.len();
        // In every tool: kept for every tool too, so `scope` and `shared`
        // never disagree.
        if skill.shared {
            skill.scope = HeldSkillScope::Every;
        }
        if !skill.shared && !managed.is_empty() {
            let previous_reason = skill.reason.clone();
            // Only a skill kept for every tool is copied to the rest by a
            // sync; one the setup holds for some tools stays where it is.
            let some_tools_only = adopted.is_some_and(|held| !held.shared);
            skill.reason = Some(if delivered.is_empty() {
                NOT_IN_ANY_TOOL.into()
            } else if some_tools_only {
                IN_SOME_TOOLS_ONLY.into()
            } else {
                NOT_IN_EVERY_TOOL.into()
            });
            if let HeldSkillScope::Tools { tools } = &skill.scope {
                if tools.len() == 1 {
                    skill.only_tool_id = tools.first().cloned();
                    skill.only_tool = skill.only_tool_id.as_deref().and_then(|id| {
                        PERSONAL_TARGETS
                            .iter()
                            .find(|target| target.id == id)
                            .map(|target| target.tool.display_name().to_owned())
                    });
                    if skill.only_tool_id.is_some() {
                        skill.reason = Some(SHARED_ON_NEXT_SYNC.into());
                    }
                }
            }
            // Wenlan's own skills reach a tool when it is connected, never
            // by a sync or a share.
            if owned.is_some() {
                if skill.store == HeldSkillStore::Builtin {
                    skill.reason = previous_reason;
                } else {
                    skill.reason = Some(super::share::WENLAN_OWN_SKILL_REASON.into());
                }
                skill.set_by = Some(SkillSetBy::Wenlan);
            }
        }
        if !skill.shared && managed.is_empty() {
            skill.reason = Some("Set up your AI tools to see where this skill is used.".into());
        }
        skill.delivered = Some(delivered);
    }
    managed.iter().map(|target| (*target).to_owned()).collect()
}

fn kept_tool_reason(
    home: &Path,
    manifest: &super::Manifest,
    tools: &[wenlan_types::rulesync_skill::SavedSkillTool],
) -> String {
    let names: Vec<&str> = tools
        .iter()
        .filter(|tool| {
            !PERSONAL_TARGETS.iter().any(|target| {
                target.tool == **tool && super::absent_kept_own_tool(home, manifest, target)
            })
        })
        .map(|tool| tool.display_name())
        .collect();
    let tools = match names.as_slice() {
        [] => {
            return "Wenlan cannot find the folders of the tools you chose for this skill.".into()
        }
        [one] => (*one).to_owned(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    };
    format!("You chose to keep this skill only in {tools}.")
}

/// The reason each tile states, after where its skill is on disk is known:
/// the person's Keep only, then nothing for a skill in every tool, then a
/// copy the person removed by hand from some tools or left out of them (with
/// every enabled tool that lacks it in `left_out`), then a copy that lost its
/// main file, then the reason a share
/// saved. A withheld skill keeps its own reason.
pub(super) fn stated_reasons(
    home: &Path,
    data: &Path,
    manifest: &super::Manifest,
    summaries: &mut [HeldSkillSummary],
) {
    // A skill the person kept for one tool from its card: that choice is
    // why it is there, whatever a share said since.
    let kept_for = crate::rulesync_registry::kept_for_tools_only(data).unwrap_or_default();
    let removed = crate::rulesync_registry::removed_by_hand_folders(data).unwrap_or_default();
    let ignored = crate::rulesync_registry::ignored_skill_folders(data).unwrap_or_default();
    for summary in summaries {
        if summary.withheld {
            continue;
        }
        // Wenlan's own skill, known from a saved share refusal: Wenlan set it,
        // wherever a copy was first found.
        if manifest
            .skill_share_reasons
            .get(&summary.name)
            .map(String::as_str)
            == Some(super::share::WENLAN_OWN_SKILL_REASON)
        {
            summary.set_by = Some(SkillSetBy::Wenlan);
        }
        // Set when the reason already names every tool the skill is left
        // out of: the skip line below would say it twice.
        let mut named_left_out = false;
        if manifest.skill_keep_only.contains(&summary.name) {
            summary.reason = summary
                .only_tool
                .as_ref()
                .map(|tool| format!("You chose to keep this skill only in {tool}."));
        } else if let Some(tools) = kept_for.get(&summary.name).filter(|_| !summary.shared) {
            summary.reason = Some(kept_tool_reason(home, manifest, tools));
        } else if summary.shared {
            // In every tool: a reason saved before it got there (a saved
            // skill of that name copied it, say) is stale.
            summary.reason = None;
        } else if let Some((reason, tools)) =
            not_in_tools(home, &removed, &ignored, manifest, summary)
        {
            summary.reason = Some(reason);
            summary.left_out = tools;
            named_left_out = true;
        } else if let Some(reason) = main_file_missing(home, &manifest.master.skills, &summary.name)
        {
            summary.reason = Some(reason);
        } else if let Some(reason) = manifest.skill_share_reasons.get(&summary.name) {
            summary.reason = Some(reason.clone());
        } else if summary.reason.as_deref() == Some(SHARED_ON_NEXT_SYNC)
            && still_trying(data, manifest, &summary.name)
        {
            summary.reason = Some(STILL_TRYING.into());
        }
        let skipped: Vec<&str> = PERSONAL_TARGETS
            .iter()
            .filter(|target| super::active_skill_target(home, manifest, target))
            .filter(|target| {
                let roots: Vec<_> = target.skill_roots().collect();
                !roots.iter().any(|root| {
                    home.join(root)
                        .join(&summary.name)
                        .join("SKILL.md")
                        .is_file()
                }) && roots.iter().any(|root| {
                    let folder = Path::new(root).join(&summary.name);
                    ignored.contains(&folder) && !removed.contains(&folder)
                })
            })
            .map(|target| target.tool.display_name())
            .collect();
        if !skipped.is_empty() && !named_left_out {
            let skip = super::share::left_out_reason(&skipped);
            let reason = summary.reason.get_or_insert_with(String::new);
            if reason == SHARED_ON_NEXT_SYNC {
                reason.clear();
            }
            if !reason.is_empty() {
                reason.push(' ');
            }
            reason.push_str(&skip);
        }
        // Only when every copy under this name is an old Wenlan copy, so
        // the line never points Remove at a person's own skill.
        let mut copies = manifest
            .master
            .skills
            .iter()
            .filter(|skill| listed_adopted_name(skill) == summary.name)
            .peekable();
        if summary.store == HeldSkillStore::Personal
            && copies.peek().is_some()
            && copies.all(super::share::is_old_wenlan_copy)
        {
            summary.reason = Some(super::share::OLD_WENLAN_COPY_REASON.into());
            summary.old_copy = true;
        }
        if summary.store == HeldSkillStore::Builtin
            && summary.reason.as_deref() == Some(super::share::WENLAN_OWN_SKILL_REASON)
        {
            summary.reason = None;
        }
    }
}

/// Why a held skill is not in some enabled tools, when the person removed
/// its copy there by hand or left it out there (their skip list): one plain
/// sentence per cause, naming every enabled tool that lacks it. With the
/// reason, those tools' ids, which Use in all tools puts it back in. Only for
/// the person's own skills from their tools; Wenlan's own skills say why
/// they are where they are themselves.
fn not_in_tools(
    home: &Path,
    removed: &BTreeSet<PathBuf>,
    ignored: &BTreeSet<PathBuf>,
    manifest: &super::Manifest,
    summary: &HeldSkillSummary,
) -> Option<(String, Vec<String>)> {
    let own = matches!(
        summary.store,
        HeldSkillStore::Personal | HeldSkillStore::Saved
    );
    if !own || summary.set_by == Some(SkillSetBy::Wenlan) {
        return None;
    }
    let name = summary.name.as_str();
    let gone = |folder: &Path| !home.join(folder).join("SKILL.md").is_file();
    let enabled: Vec<&PersonalTarget> = PERSONAL_TARGETS
        .iter()
        .filter(|target| super::active_skill_target(home, manifest, target))
        .collect();
    // Only enabled tools: a tool the person turned off lacks nothing.
    let saved = super::saved_skill_folders(manifest);
    let removed_in: BTreeSet<&str> = manifest
        .master
        .skills
        .iter()
        .filter(|skill| skill.name == name)
        .flat_map(|skill| skill.locations.iter())
        .filter(|(_, folders)| {
            folders
                .iter()
                .any(|folder| removed.contains(folder) && gone(folder))
        })
        .map(|(target, _)| target.as_str())
        .chain(
            saved
                .iter()
                .filter(|(folder, saved)| {
                    *saved == name && removed.contains(*folder) && gone(folder)
                })
                .filter_map(|(folder, _)| super::personal_target_holding(folder))
                .map(|target| target.id),
        )
        .filter(|id| enabled.iter().any(|target| target.id == *id))
        .collect();
    // A folder on the skip list that is not a hand removal, and no longer
    // holds the skill: the person chose to leave it out of that tool.
    let left_in: BTreeSet<&str> = enabled
        .iter()
        .filter(|target| !removed_in.contains(target.id))
        .filter(|target| {
            target.skill_roots().any(|root| {
                let folder = Path::new(root).join(name);
                ignored.contains(&folder) && !removed.contains(&folder) && gone(&folder)
            })
        })
        .map(|target| target.id)
        .collect();
    let nothing_left_out = summary.store == HeldSkillStore::Saved || left_in.is_empty();
    if removed_in.is_empty() && nothing_left_out {
        return None;
    }
    let delivered = summary.delivered.as_deref().unwrap_or_default();
    let names = |pick: &dyn Fn(&str) -> bool| -> Vec<&'static str> {
        enabled
            .iter()
            .filter(|target| pick(target.id))
            .map(|target| target.tool.display_name())
            .collect()
    };
    let removed_names = names(&|id| removed_in.contains(id));
    let left_names = names(&|id| left_in.contains(id));
    let other_names = names(&|id| {
        !removed_in.contains(id) && !left_in.contains(id) && !delivered.iter().any(|t| t == id)
    });
    let mut causes = Vec::new();
    if !removed_names.is_empty() {
        causes.push(format!(
            "{} because you removed it there",
            super::share::tool_list(&removed_names)
        ));
    }
    if !left_names.is_empty() {
        causes.push(format!(
            "{} because you chose to leave it out there",
            super::share::tool_list(&left_names)
        ));
    }
    let mut reason = format!("Not in {}.", causes.join(", and not in "));
    if !other_names.is_empty() {
        let tools = super::share::tool_list(&other_names);
        // Wenlan copies a skill on from a tool that holds it; it does not
        // spread one the person took out of every tool that had it.
        reason.push_str(&if delivered.is_empty() {
            format!(
                " Not in {tools} because it is in none of your tools now, so Wenlan does not add it there."
            )
        } else {
            format!(" Not in {tools} yet.")
        });
    }
    let tools = enabled
        .iter()
        .map(|target| target.id)
        .filter(|id| !delivered.iter().any(|t| t == id))
        .map(str::to_owned)
        .collect();
    Some((reason, tools))
}

/// Why a held skill cannot reach the rest: a tool's copy that Wenlan keeps
/// up to date lost its main file, and a sync refuses to guess what the
/// person meant. The sync's own notice says the same; this is the tile's.
fn main_file_missing(home: &Path, personal: &[AdoptedSkill], name: &str) -> Option<String> {
    let tools: BTreeSet<&str> = personal
        .iter()
        .filter(|skill| skill.name == name)
        .flat_map(|skill| skill.locations.iter())
        .filter(|(_, folders)| {
            folders.iter().any(|folder| {
                let folder = home.join(folder);
                folder.is_dir() && !folder.join("SKILL.md").is_file()
            })
        })
        .filter_map(|(target, _)| {
            PERSONAL_TARGETS
                .iter()
                .find(|personal| personal.id == target)
                .map(|personal| personal.tool.display_name())
        })
        .collect();
    let tools: Vec<&str> = tools.into_iter().collect();
    let tools = match tools.as_slice() {
        [] => return None,
        [one] => (*one).to_owned(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    };
    Some(format!(
        "Not in every tool because the copy in {tools} is missing its main file. Copy that file back from another tool's copy, then sync your tools."
    ))
}

/// Why a skill meant for every tool is not in every tool's folder. Plain
/// words that fit the app, the terminal and an AI tool; the terminal adds its
/// own command.
pub(super) const NOT_IN_ANY_TOOL: &str =
    "This skill is not in any AI tool's folder yet. Syncing your tools copies it there.";
pub(super) const NOT_IN_EVERY_TOOL: &str =
    "This skill is not in every AI tool's folder yet. Syncing your tools copies it to the rest.";
/// A skill the setup holds for some tools only, which no sync copies on.
pub(super) const IN_SOME_TOOLS_ONLY: &str =
    "This skill is only in some of your AI tools. Wenlan does not copy it to the others by itself.";
/// A one-tool skill with no reason to stay: the next sync shares it.
pub(super) const SHARED_ON_NEXT_SYNC: &str = "Will be shared to every tool on the next sync.";

/// A one-tool skill whose automatic share keeps failing for a passing cause:
/// the next sync is no promise, and nothing about the skill is to blame.
pub(super) const STILL_TRYING: &str =
    "Wenlan could not copy it to every tool yet. It will try again.";

/// Whether Wenlan's own share of this skill failed often enough in a row that
/// [`SHARED_ON_NEXT_SYNC`] would mislead.
pub(super) fn still_trying(data: &Path, manifest: &super::Manifest, name: &str) -> bool {
    manifest
        .master
        .skills
        .iter()
        .find(|skill| skill.name == name)
        .is_some_and(|skill| {
            super::auto_share_retry::failures(data, name, &files_version(&skill.files))
                >= super::auto_share_retry::STILL_TRYING_AFTER
        })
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
    let (mut held, _, key_like) = gather_in(setup, registry, false, true)?;
    // A skill whose safety check did not pass is never shared with a team.
    held.retain(|skill| !skill.summary.withheld);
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
                            || super::share::owned_by_setup(root, manifest, &folder, true)
                                .unwrap_or(true)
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

/// The version `read_skill` gives of the skill `name` now.
pub(crate) fn shown_version(setup: &Setup, name: &str) -> anyhow::Result<Option<String>> {
    let registry = skill_registry::default_wenlan_root();
    let (held, ..) = gather_in(setup, &registry, false, false)?;
    let skill = held.iter().find(|skill| skill.summary.name == name);
    Ok(skill.map(|skill| listed_version(&skill.bytes)))
}

/// Whether there is any skill here that did not come with Wenlan, also one
/// that stays on this computer or can't be read.
pub(super) fn holds_a_skill(setup: &Setup, registry: &Path) -> anyhow::Result<bool> {
    let from_others = skill_registry::held_ready_skills(registry)?;
    if !from_others.withheld.is_empty() {
        return Ok(true);
    }
    let (held, _, key_like) = gather_in(setup, registry, false, true)?;
    Ok(!key_like.is_empty() || held.iter().any(|skill| !skill.wenlan_owned))
}

/// The person's own skills, for the library: the ones every tool gets go
/// along to the other computers. One for some tools, one from an author, one
/// with a file that is not text, one another computer would refuse to show,
/// and one that looks like it holds a key stay here.
pub(super) fn skills_for_library(
    setup: &Setup,
    registry: &Path,
) -> anyhow::Result<wenlan_core::shared_space::skills::Mine> {
    let (held, _, key_like) = gather_in(setup, registry, false, true)?;
    let manifest = setup.load_if_present()?;
    let from_author: BTreeSet<&str> = manifest
        .iter()
        .flat_map(|manifest| &manifest.master.skills)
        .filter(|skill| skill.upstream.is_some())
        .map(|skill| skill.name.as_str())
        .collect();
    // Why one the person would expect on the other computers stays here.
    let why_not = |skill: &HeldSkill| {
        let files: SkillFiles = skill
            .bytes
            .iter()
            .map(|(path, bytes)| (PathBuf::from(path), bytes.clone()))
            .collect();
        let refused = wenlan_core::rulesync_skill::preview(&skill.summary.name, &files).is_err();
        wenlan_core::shared_space::skills::why_not(&files, refused)
    };
    let expected = |skill: &HeldSkill| {
        let summary = &skill.summary;
        let own = matches!(
            summary.store,
            HeldSkillStore::Personal | HeldSkillStore::Saved
        );
        summary.scope == HeldSkillScope::Every
            && own
            && !summary.withheld
            && !skill.wenlan_owned
            && !from_author.contains(summary.name.as_str())
    };
    let stays = |name, why| NotSynced {
        kind: NotSyncedKind::Skill,
        name,
        why,
    };
    let mut mine = wenlan_core::shared_space::skills::Mine {
        not_synced: key_like
            .iter()
            .map(|name| stays(name.clone(), NotSyncedWhy::LooksLikeKey))
            .collect(),
        stay: key_like,
        ..Default::default()
    };
    for skill in held {
        let expected = expected(&skill);
        let why = expected.then(|| why_not(&skill)).flatten();
        if let Some(why) = why {
            let name = skill.summary.name.clone();
            mine.not_synced.push(stays(name, why));
        }
        let texts = (expected && why.is_none())
            .then(|| {
                skill
                    .bytes
                    .into_iter()
                    .map(|(path, bytes)| Some((path, String::from_utf8(bytes).ok()?)))
                    .collect::<Option<_>>()
            })
            .flatten();
        match texts {
            Some(texts) => drop(mine.travel.insert(skill.summary.name, texts)),
            None => drop(mine.stay.insert(skill.summary.name)),
        }
    }
    Ok(mine)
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
    let restored = crate::rulesync_registry::restored_skills(&setup.data)?;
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
        held_and_key_like(personal, saved, &restored, registry, &states, team.as_ref());
    // A key in any saved copy of a name keeps it out too, not only in the
    // copy listed.
    let saved_keys = crate::rulesync_registry::kept_skill_key_names(&setup.data)?;
    held.retain(|skill| !saved_keys.contains(&skill.summary.name));
    // A skill Wenlan shared to every tool came from the tool its share
    // records: the person added it there. Without that record, the one tool
    // it is in now may not be where it was added: when the person removed it
    // from another tool, or left it out there, nothing is said.
    let ignored = crate::rulesync_registry::ignored_skill_folders(&setup.data)?;
    let mut savers = crate::rulesync_registry::kept_skill_savers(&setup.data)?;
    for skill in &mut held {
        if let Some(SkillSetBy::Saved { by }) = &mut skill.summary.set_by {
            *by = savers.remove(&skill.summary.name);
        }
        let personal = skill.summary.store == HeldSkillStore::Personal && !skill.wenlan_owned;
        let shared_from = manifest
            .as_ref()
            .and_then(|manifest| manifest.skill_share_undo.get(&skill.summary.name));
        // Bring in found it in several tools: that says more than which copy a
        // later share took, or where it is left now.
        let found_in = manifest
            .as_ref()
            .and_then(|manifest| manifest.skill_found_in.get(&skill.summary.name))
            .and_then(|tools| {
                let mut tools = tools.iter().cloned();
                tools.next().map(|tool| (tool, tools.collect()))
            });
        if let Some((tool, also)) = found_in.filter(|_| personal) {
            skill.summary.set_by = Some(SkillSetBy::PersonInTool { tool, also });
        } else if let Some(undo) = shared_from.filter(|_| personal) {
            skill.summary.set_by = Some(SkillSetBy::PersonInTool {
                tool: undo.source_tool.clone(),
                also: Vec::new(),
            });
        } else if let Some(SkillSetBy::PersonInTool { tool, .. }) = &skill.summary.set_by {
            let own: Vec<&str> = PERSONAL_TARGETS
                .iter()
                .filter(|target| target.id == tool)
                .flat_map(PersonalTarget::skill_roots)
                .collect();
            let elsewhere = PERSONAL_TARGETS
                .iter()
                .filter(|target| target.id != tool)
                .flat_map(PersonalTarget::skill_roots)
                .filter(|root| !own.contains(root))
                .any(|root| ignored.contains(&Path::new(root).join(&skill.summary.name)));
            if elsewhere {
                skill.summary.set_by = None;
            }
        }
    }
    key_like.extend(saved_keys);
    let tools = match manifest.as_ref().filter(|_| with_disk) {
        Some(manifest) => {
            let config_dir = personal_config_dir();
            let managed = managed_targets(
                &setup.home,
                config_dir.as_deref(),
                PERSONAL_TARGETS
                    .iter()
                    .filter(|target| super::active_skill_target(&setup.home, manifest, target))
                    .map(|target| target.id),
            );
            let isolated =
                std::env::var_os("WENLAN_DEV_STATE_DIR").is_some_and(|path| !path.is_empty());
            let codex_home = (!isolated)
                .then(|| std::env::var_os("CODEX_HOME").map(PathBuf::from))
                .flatten();
            add_observed_wenlan_skills(
                &setup.home,
                codex_home.as_deref(),
                config_dir.as_deref(),
                &managed,
                &mut held,
            );
            let mut summaries: Vec<_> = held.iter().map(|skill| skill.summary.clone()).collect();
            let tools = place_on_disk_at(
                &setup.home,
                codex_home.as_deref(),
                config_dir.as_deref(),
                &managed,
                personal,
                &mut summaries,
            );
            stated_reasons(&setup.home, &setup.data, manifest, &mut summaries);
            for (skill, summary) in held.iter_mut().zip(summaries) {
                skill.summary = summary;
            }
            tools
        }
        None => Vec::new(),
    };
    Ok((held, tools, key_like))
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
    // Auto-sharing is performed by the setup sync worker. Listing only reads
    // the durable Undo receipts, so opening Skills can never initiate writes.
    let auto_shared = if crate::memory_routes::caller_is_person(&headers) {
        let receipts = tokio::task::spawn_blocking(|| {
            let setup = Setup::system_read_only().map_err(|error| {
                ServerError::Internal(format!("could not read skill share state: {error:#}"))
            })?;
            let manifest = setup.load_if_present().map_err(|error| {
                ServerError::Internal(format!("could not read skill share state: {error:#}"))
            })?;
            let Some(manifest) = manifest else {
                return Ok(Vec::new());
            };
            Ok::<_, ServerError>(auto_share_receipts(&setup, &manifest))
        })
        .await
        .map_err(|error| error.to_string())
        .and_then(|result| result.map_err(|error| error.to_string()));
        receipts_or_empty(receipts)
    } else {
        Vec::new()
    };
    let (skills, tools) = gathered_with(&headers, true).await?;
    // The skills a tool has that Wenlan does not hold yet are the person's
    // skills too: the same scan the Skills page lists them from. A scan that
    // fails leaves them out; the held skills still show.
    let (inventory, scanned) = tokio::join!(
        plugin_skills::for_caller(&headers),
        crate::skill_registry_routes::local_skills_now(true),
    );
    let scanned = scanned
        .inspect_err(|error| tracing::warn!(%error, "[skills] tool folders could not be scanned"))
        .unwrap_or_default();
    let person = inventory.is_some();
    let mut list = tokio::task::spawn_blocking(move || {
        let icons = if person {
            plugin_skills::held_icons(&skills)
        } else {
            BTreeMap::new()
        };
        let mut list = skills_list(skills, tools, auto_shared, &BTreeMap::new());
        list.skill_icons = icons;
        list
    })
    .await
    .map_err(|_| ServerError::Internal(UNAVAILABLE.into()))?;
    list.not_held = not_held(&list.skills, scanned);
    if let Some((plugins, connectors)) = inventory {
        list.plugin_skills = Some(plugins);
        list.connectors = connectors;
    }
    Ok(Json(list))
}

/// Builds all person-facing Undo receipts from the one manifest snapshot used
/// by the Skills list. Per-skill receipt failures leave the remaining rows.
pub(super) fn auto_share_receipts(
    setup: &Setup,
    manifest: &super::Manifest,
) -> Vec<HeldSkillsAutoShare> {
    let names = super::pending_skill_share_names_from_manifest(manifest);
    let holders = super::skill_holders_in(&setup.home, manifest, &names);
    let enrolled_count = PERSONAL_TARGETS
        .iter()
        .filter(|target| super::active_skill_target(&setup.home, manifest, target))
        .count();
    each_receipt(names, |name| {
        let tools = holders.get(&name).cloned().unwrap_or_default();
        let source = manifest
            .skill_share_undo
            .get(&name)
            .map(|undo| undo.source_tool.clone())
            .ok_or_else(|| "the skill share has no undo source".to_owned())?;
        crate::skill_registry_routes::auto_share_receipt(name, tools, source, enrolled_count, None)
            .map_err(|error| error.to_string())
    })
}

/// The skills found in a tool's folder that are not held, each once by name
/// with every tool that has a copy, in name order. The first copy's
/// description stands for the name; it is too large if any copy is.
pub(crate) fn not_held(
    held: &[HeldSkillSummary],
    scanned: Vec<wenlan_types::skill_registry::LocalSkill>,
) -> Vec<wenlan_types::held_skills::NotHeldSkill> {
    let held: BTreeSet<&str> = held.iter().map(|skill| skill.name.as_str()).collect();
    let mut found: BTreeMap<String, wenlan_types::held_skills::NotHeldSkill> = BTreeMap::new();
    for skill in scanned {
        if held.contains(skill.name.as_str()) {
            continue;
        }
        let row = found.entry(skill.name.clone()).or_insert_with(|| {
            wenlan_types::held_skills::NotHeldSkill {
                name: skill.name.clone(),
                description: None,
                tools: Vec::new(),
                too_large: false,
                too_large_in: Vec::new(),
            }
        });
        if row.description.is_none() {
            row.description = skill.description;
        }
        if let Some(tool) = skill.tool.as_ref().filter(|tool| !row.tools.contains(tool)) {
            row.tools.push(tool.clone());
        }
        if skill.too_large {
            row.too_large = true;
            if let Some(tool) = skill.tool.filter(|tool| !row.too_large_in.contains(tool)) {
                row.too_large_in.push(tool);
            }
        }
    }
    found.into_values().collect()
}

/// One Undo receipt per name. A receipt that cannot be read is logged and
/// left out; the others still show.
fn each_receipt(
    names: Vec<String>,
    mut receipt: impl FnMut(String) -> Result<HeldSkillsAutoShare, String>,
) -> Vec<HeldSkillsAutoShare> {
    names
        .into_iter()
        .filter_map(|name| {
            receipt(name.clone())
                .inspect_err(|error| {
                    tracing::warn!(skill = %name, error, "skill share Undo receipt could not be read");
                })
                .ok()
        })
        .collect()
}

fn receipts_or_empty(
    receipts: Result<Vec<HeldSkillsAutoShare>, String>,
) -> Vec<HeldSkillsAutoShare> {
    match receipts {
        Ok(receipts) => receipts,
        Err(error) => {
            tracing::warn!(error, "skill share Undo receipts could not be read");
            Vec::new()
        }
    }
}

fn skills_list(
    mut skills: Vec<HeldSkill>,
    tools: Vec<String>,
    auto_shared: Vec<HeldSkillsAutoShare>,
    reasons: &BTreeMap<String, String>,
) -> HeldSkillsList {
    for skill in &mut skills {
        if let Some(reason) = reasons.get(&skill.summary.name) {
            skill.summary.reason = Some(reason.clone());
        }
    }
    let shared_count = skills.iter().filter(|skill| skill.summary.shared).count();
    HeldSkillsList {
        skills: skills.into_iter().map(|skill| skill.summary).collect(),
        tools,
        shared_count,
        auto_shared,
        not_held: Vec::new(),
        plugin_skills: None,
        skill_icons: Default::default(),
        connectors: None,
    }
}

/// A folder, from the home folder, where one of the person's tools has this
/// skill now, so they can open a file too long to show.
fn tool_folder_of(setup: &Setup, name: &str) -> anyhow::Result<Option<PathBuf>> {
    Ok(setup
        .load()?
        .into_iter()
        .flat_map(|manifest| manifest.master.skills)
        .filter(|skill| skill.name == name)
        .flat_map(|skill| skill.locations.into_values().flatten())
        .find(|folder| setup.home.join(folder).join("SKILL.md").is_file()))
}

/// The refusal, ending with the file to open when its folder is known. The
/// app reads the folder from the end of it.
fn too_long_words(folder: Option<&Path>) -> String {
    match folder {
        Some(folder) => format!(
            "{FILE_TOO_LONG} To read it, open SKILL.md in ~/{}.",
            folder.to_string_lossy().replace('\\', "/")
        ),
        None => format!("{FILE_TOO_LONG} Open its SKILL.md on this computer to read it."),
    }
}

pub(super) async fn read(
    axum::extract::State(state): axum::extract::State<crate::state::SharedState>,
    headers: HeaderMap,
    Json(request): Json<HeldSkillReadRequest>,
) -> Result<Json<HeldSkillRead>, ServerError> {
    let (skills, _) = gathered_with(&headers, true).await?;
    let person = super::require_local_person(&headers).is_ok();
    let (name, whole) = (request.name.clone(), request.file.is_none());
    let mut skill = match read_held(&skills, request, person) {
        Err(ServerError::ValidationError(reason)) if whole && reason == FILE_TOO_LONG => {
            let folder = tokio::task::spawn_blocking(move || {
                tool_folder_of(&Setup::system_read_only()?, &name)
            })
            .await
            .map_err(|_| ServerError::Internal(UNAVAILABLE.into()))?
            .unwrap_or_else(|error| {
                tracing::warn!(%error, "[rules] could not find a long skill's folder");
                None
            });
            return Err(ServerError::ValidationError(too_long_words(
                folder.as_deref(),
            )));
        }
        read => read?,
    };
    if skill.file == "SKILL.md" && person {
        let name = skill.name.clone();
        skill.set_aside = tokio::task::spawn_blocking(move || {
            let setup = Setup::system_read_only()?;
            crate::rulesync_registry::outdated_skill_for(&setup, &name)
        })
        .await
        .map_err(|_| ServerError::Internal(UNAVAILABLE.into()))?
        // An extra line: the skill itself still opens without it.
        .unwrap_or_else(|error| {
            tracing::warn!(%error, "[rules] could not read set-aside skill suggestions");
            None
        });
    }
    if !crate::memory_routes::caller_is_person(&headers) {
        let tool = crate::memory_routes::extract_agent_name(&headers, None);
        let detail = serde_json::json!({"skill_name": skill.name}).to_string();
        let db = {
            let state = state.read().await;
            state.db.clone()
        };
        if let Some(db) = db {
            if let Err(error) = db
                .record_tool_read(&tool, "held_skill_read", &[], &detail)
                .await
            {
                tracing::warn!(%error, "could not record held skill read");
            }
        }
    }
    Ok(Json(skill))
}

#[cfg(test)]
#[path = "held_skills_tests.rs"]
mod tests;

#[path = "plugin_skills.rs"]
mod plugin_skills;
