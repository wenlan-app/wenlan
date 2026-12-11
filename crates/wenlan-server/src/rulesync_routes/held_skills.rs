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
use wenlan_core::skill_registry::{self, HeldRegistrySkills};
use wenlan_types::held_skills::{
    HeldSkillFileEntry, HeldSkillRead, HeldSkillReadRequest, HeldSkillScope, HeldSkillStore,
    HeldSkillSummary, HeldSkillsAutoShare, HeldSkillsList, HELD_SKILL_MAX_FILE_BYTES,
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

fn canonical_wenlan_copy(name: &str, files: &SkillFiles) -> Option<&'static str> {
    let marker = files.get(Path::new(".wenlan-managed"))?;
    let marker = std::str::from_utf8(marker).ok()?.trim();
    if marker.len() != 16 || !marker.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    canonical_wenlan_name(name)
}

fn canonical_wenlan_name(name: &str) -> Option<&'static str> {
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
        if skills.iter().any(|skill| {
            skill.wenlan_owned && canonical_wenlan_name(&skill.summary.name) == Some(*name)
        }) {
            continue;
        }
        let mut listed_name = (*name).to_owned();
        while skills.iter().any(|skill| skill.summary.name == listed_name) {
            listed_name = format!("wenlan-{listed_name}");
        }
        let observed = managed.iter().any(|target_id| {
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
            plugin_enabled_at(home, codex_home.unwrap_or(&default_codex_home), target_id)
                || regular_copy
                || kimi_copy
        });
        if !observed {
            continue;
        }
        let files = BTreeMap::from([(PathBuf::from("SKILL.md"), text.as_bytes().to_vec())]);
        if let Some(skill) = one_skill(
            listed_name,
            HeldSkillStore::Builtin,
            HeldSkillScope::Every,
            files,
            None,
        ) {
            skills.push(skill);
        }
    }
    skills.sort_by(|left, right| left.summary.name.cmp(&right.summary.name));
}

fn plugin_enabled_at(home: &Path, codex_home: &Path, target: &str) -> bool {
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

    let person_names: BTreeSet<_> = personal
        .iter()
        .filter(|skill| canonical_wenlan_copy(&skill.name, &skill.files).is_none())
        .map(|skill| skill.name.as_str())
        .chain(saved.iter().map(|(name, _, _)| name.as_str()))
        .chain(
            registry
                .ready
                .iter()
                .map(|(record, _)| record.name.as_str()),
        )
        .collect();
    let mut picked: BTreeMap<String, &AdoptedSkill> = BTreeMap::new();
    for skill in personal {
        let name = match canonical_wenlan_copy(&skill.name, &skill.files) {
            Some(name) => {
                let mut name = name.to_owned();
                while person_names.contains(name.as_str()) {
                    name = format!("wenlan-{name}");
                }
                name
            }
            None => skill.name.clone(),
        };
        let keep = picked
            .get(&name)
            .is_none_or(|old| !old.shared && skill.shared);
        if keep {
            picked.insert(name, skill);
        }
    }
    for (name, skill) in picked {
        let scope = if skill.shared || canonical_wenlan_copy(&skill.name, &skill.files).is_some() {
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
    let wenlan_owned =
        store == HeldSkillStore::Builtin || canonical_wenlan_copy(&name, &files).is_some();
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
            shared: false,
            reason: None,
            only_tool_id: None,
            only_tool: None,
        },
        bytes,
        wenlan_owned,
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
        let canonical_name = canonical_wenlan_name(&skill.name);
        let adopted = (skill.store == HeldSkillStore::Personal)
            .then(|| {
                adopted
                    .iter()
                    .find(|held| {
                        held.name == skill.name
                            && canonical_wenlan_copy(&held.name, &held.files).is_none()
                    })
                    .or_else(|| adopted.iter().find(|held| held.name == skill.name))
                    .or_else(|| {
                        canonical_name.and_then(|name| {
                            adopted.iter().find(|held| {
                                canonical_wenlan_copy(&held.name, &held.files) == Some(name)
                            })
                        })
                    })
            })
            .flatten();
        let owned = if skill.store == HeldSkillStore::Builtin {
            canonical_name
        } else {
            adopted.and_then(|held| canonical_wenlan_copy(&held.name, &held.files))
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
                plugin_delivers
                    || bundle_delivers
                    || kimi_delivers
                    || target.is_some_and(|target| {
                        target
                            .skill_roots()
                            .any(|root| holds(&Path::new(root).join(&skill.name)))
                    })
                    || adopted
                        .and_then(|held| held.locations.get(**target_id))
                        .is_some_and(|folders| folders.iter().any(|folder| holds(folder)))
            })
            .map(|target| target.to_string())
            .collect();
        skill.shared = !managed.is_empty() && delivered.len() == managed.len();
        if !skill.shared && !managed.is_empty() {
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
                skill.reason = Some(super::share::WENLAN_OWN_SKILL_REASON.into());
            }
        }
        if !skill.shared && managed.is_empty() {
            skill.reason = Some("Set up your AI tools to see where this skill is used.".into());
        }
        skill.delivered = Some(delivered);
    }
    managed.iter().map(|target| (*target).to_owned()).collect()
}

/// The reason each tile states, after where its skill is on disk is known:
/// the person's Keep only, then nothing for a skill in every tool, then a
/// copy that lost its main file, then the reason a share saved.
pub(super) fn stated_reasons(
    home: &Path,
    data: &Path,
    manifest: &super::Manifest,
    summaries: &mut [HeldSkillSummary],
) {
    for summary in summaries {
        if manifest.skill_keep_only.contains(&summary.name) {
            summary.reason = summary
                .only_tool
                .as_ref()
                .map(|tool| format!("You chose to keep this skill only in {tool}."));
        } else if summary.shared {
            // In every tool: a reason saved before it got there (a saved
            // skill of that name copied it, say) is stale.
            summary.reason = None;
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
    }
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
            let config_dir = personal_config_dir();
            let managed = managed_targets(
                &setup.home,
                config_dir.as_deref(),
                PERSONAL_TARGETS
                    .iter()
                    .map(|target| target.id)
                    .filter(|id| manifest.master.enrolls_target(id)),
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
    // Auto-sharing is performed by the setup sync worker. Listing only reads
    // the durable Undo receipts, so opening Skills can never initiate writes.
    let auto_shared = if crate::memory_routes::caller_is_person(&headers) {
        let receipts = tokio::task::spawn_blocking(|| {
            let (_, enrolled) =
                crate::rulesync_routes::unreasoned_unshared_skill_names().map_err(|error| {
                    ServerError::Internal(format!("could not read skill share state: {error:#}"))
                })?;
            let names = crate::rulesync_routes::pending_skill_share_names().map_err(|error| {
                ServerError::Internal(format!("could not read skill share state: {error:#}"))
            })?;
            let receipts = each_receipt(names, |name| {
                let tools = crate::rulesync_routes::skill_holders(std::slice::from_ref(&name))
                    .remove(&name)
                    .unwrap_or_default();
                let source = crate::rulesync_routes::skill_share_source_tool(&name)
                    .map_err(|error| format!("{error:#}"))?
                    .ok_or_else(|| "the skill share has no undo source".to_owned())?;
                crate::skill_registry_routes::auto_share_receipt(
                    name,
                    tools,
                    source,
                    enrolled.len(),
                    None,
                )
                .map_err(|error| error.to_string())
            });
            Ok::<_, ServerError>(receipts)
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
    let scanned = crate::skill_registry_routes::local_skills_now()
        .await
        .inspect_err(|error| tracing::warn!(%error, "[skills] tool folders could not be scanned"))
        .unwrap_or_default();
    let mut list = skills_list(skills, tools, auto_shared, &BTreeMap::new());
    list.not_held = not_held(&list.skills, scanned);
    Ok(Json(list))
}

/// The skills found in a tool's folder that are not held, each once by name
/// (the first tool's copy), in name order.
pub(crate) fn not_held(
    held: &[HeldSkillSummary],
    scanned: Vec<wenlan_types::skill_registry::LocalSkill>,
) -> Vec<wenlan_types::held_skills::NotHeldSkill> {
    let held: BTreeSet<&str> = held.iter().map(|skill| skill.name.as_str()).collect();
    let mut found = BTreeMap::new();
    for skill in scanned {
        if held.contains(skill.name.as_str()) {
            continue;
        }
        found
            .entry(skill.name.clone())
            .or_insert(wenlan_types::held_skills::NotHeldSkill {
                name: skill.name,
                description: skill.description,
                tool: skill.tool,
                too_large: skill.too_large,
            });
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
    }
}

pub(super) async fn read(
    headers: HeaderMap,
    Json(request): Json<HeldSkillReadRequest>,
) -> Result<Json<HeldSkillRead>, ServerError> {
    let (skills, _) = gathered_with(&headers, true).await?;
    read_held(&skills, request).map(Json)
}

#[cfg(test)]
#[path = "held_skills_tests.rs"]
mod tests;
