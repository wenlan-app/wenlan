// SPDX-License-Identifier: Apache-2.0
//! Remove for every skill (UX-SKILL-42). A skill only one AI tool has, or
//! one Wenlan took in for every tool, leaves the person's tools when they
//! say so. Wenlan sets each folder aside, unchanged, in its own data folder,
//! so the review list can offer Undo for a while. Then it deletes them.

use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::{Component, Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{bail, ensure, Context, Result};
use base64::Engine as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};
use wenlan_core::{
    rulesync_adopt::AdoptedSkill,
    rulesync_personal::{personal_target, PersonalTarget, PERSONAL_TARGETS},
    rulesync_skill::SkillFiles,
    skill_locations::AGENT_SKILLS_DIR,
    skill_registry,
};
use wenlan_types::{
    rulesync::{SkillRemovedLine, SkillUpdateTaken},
    skill_registry::SkillRemoveResponse,
};

use super::{storage::remove_skill_paths, Delivery, Kind, Manifest, Setup, SkillPackages};
use crate::{
    rulesync_apply::{ApplyOutcome, FileRoot, Snapshot},
    rulesync_registry,
};

const ID: &str = "removed:skill:";
/// Private to Wenlan, beside the setup it describes.
const RECORD: &str = "skills-removed.json";
/// 2: each folder is set aside in [`AREA`]. 1: an earlier Wenlan copied
/// each folder's bytes into the record; those still undo from it.
const RECORD_FORMAT: u32 = 2;
const COPIED_FORMAT: u32 = 1;
/// Wenlan's own folder beside the record, private like it: one folder per
/// removal, holding each tool folder as it was (`0`, `1`, ...) and, for a
/// skill Wenlan held, the bytes it held (`held/<sha256>`). Nothing scans it
/// for skills or syncs it to a tool.
const AREA: &str = "skills-removed";
const HELD: &str = "held";
/// How long a removal can be undone.
const KEPT_FOR_SECS: u64 = wenlan_types::rulesync::UNDO_KEPT_SECS;
/// The record now holds paths and the names of held bytes, not the skill;
/// only removals an earlier Wenlan copied in can make it large. Wenlan reads
/// no private file over 32 MiB back, so it never writes one.
const MOST_RECORD_BYTES: usize = 24 * 1024 * 1024;
const NOT_UNDOABLE: &str =
    "This removal can no longer be undone. Reinstall or import the skill again.";

fn validate_adopted_skill_locations(skill: &AdoptedSkill) -> Result<()> {
    ensure!(
        !skill.locations.is_empty(),
        "adopted skill {} has no recorded tool locations",
        skill.name
    );
    for (tool, folders) in &skill.locations {
        let target = personal_target(tool)
            .with_context(|| format!("adopted skill {} names an unknown tool", skill.name))?;
        let expected: BTreeSet<PathBuf> = target
            .skill_roots()
            .map(|root| Path::new(root).join(&skill.name))
            .collect();
        ensure!(
            !folders.is_empty() && folders.iter().all(|folder| expected.contains(folder)),
            "adopted skill {} has an invalid location for {}",
            skill.name,
            target.tool.display_name()
        );
    }
    Ok(())
}

pub(super) fn is_exact_builtin_copy(name: &str, files: &SkillFiles) -> bool {
    // The legacy digests are the plugin at public commit 5a7b097ba0 after
    // its two deterministic adapter substitutions. Only exact copies qualify.
    let (current, legacy) = match name {
        "brief" => (
            include_bytes!("../../../../plugin/skills/brief/SKILL.md").as_slice(),
            "471ed8cfdb0f9443be96855156d511d7db626c0998cf2043f9cf5a69177a6b14",
        ),
        "capture" => (
            include_bytes!("../../../../plugin/skills/capture/SKILL.md").as_slice(),
            "0b9e2016b8a3c2d06f763a99434b1d3fd270c22319cfd2c77d24ba60ee9fc8f5",
        ),
        "handoff" => (
            include_bytes!("../../../../plugin/skills/handoff/SKILL.md").as_slice(),
            "8b6762c5bf884f39f5317f9ec2eabb6d363f64e6bae78c85e6e1c860d2b87299",
        ),
        "recall" => (
            include_bytes!("../../../../plugin/skills/recall/SKILL.md").as_slice(),
            "8251da3bc7f787527f46d4d081adcbd46e8cba4d5b143b5504deffe41914cc55",
        ),
        _ => return false,
    };
    files.len() == 1
        && files.get(Path::new("SKILL.md")).is_some_and(|bytes| {
            bytes == current || format!("{:x}", Sha256::digest(bytes)) == legacy
        })
}

/// A removal Wenlan refused before it took anything away. The words are for
/// the person.
#[derive(Debug)]
pub(crate) struct RemoveRefused(pub(crate) String);

impl std::fmt::Display for RemoveRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for RemoveRefused {}

fn refuse<T>(words: String) -> Result<T> {
    Err(RemoveRefused(words).into())
}

/// Names a skill folder the person deleted by hand in one tool, for Undo.
const BY_HAND_ID: &str = "removed:by-hand:";

pub(crate) fn is_removed_by_hand(id: &str) -> bool {
    id.starts_with(BY_HAND_ID)
}

pub(crate) fn is_removed(id: &str) -> bool {
    id.starts_with(ID)
}

/// File bytes kept in a format-1 record as text.
#[derive(Debug, Clone, PartialEq, Eq)]
struct B64(Vec<u8>);

impl Serialize for B64 {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&base64::engine::general_purpose::STANDARD.encode(&self.0))
    }
}

impl<'de> Deserialize<'de> for B64 {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        base64::engine::general_purpose::STANDARD
            .decode(text)
            .map(B64)
            .map_err(serde::de::Error::custom)
    }
}

/// Bytes Wenlan held, kept in the removal's `held/` folder under their
/// SHA-256.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
struct Hash(String);

impl Hash {
    fn of(bytes: &[u8]) -> Self {
        Self(hex::encode(Sha256::digest(bytes)))
    }

    fn name(&self) -> Result<&str> {
        ensure!(
            self.0.len() == 64 && self.0.bytes().all(|byte| byte.is_ascii_hexdigit()),
            "{RECORD} names held bytes wrongly"
        );
        Ok(&self.0)
    }
}

/// One tool folder Wenlan set aside. `folder` is relative to the AI-tool
/// home, `aside` to Wenlan's rulesync data folder.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct SetAside {
    /// The tool's id (`claudecode`, `musecode`, ...).
    tool: String,
    folder: PathBuf,
    /// Where it was, for the person to read.
    location: PathBuf,
    aside: PathBuf,
}

/// One tool folder an earlier Wenlan took away, entry by entry, parents
/// first. Paths are relative to the AI-tool home.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(bound(deserialize = "Content: Deserialize<'de>"))]
struct Copy<Content = Vec<u8>> {
    tool: String,
    folder: PathBuf,
    location: PathBuf,
    entries: BTreeMap<PathBuf, Snapshot<Content>>,
}

trait Place {
    fn tool(&self) -> &str;
    fn location(&self) -> &Path;
}

impl Place for SetAside {
    fn tool(&self) -> &str {
        &self.tool
    }

    fn location(&self) -> &Path {
        &self.location
    }
}

impl<Content> Place for Copy<Content> {
    fn tool(&self) -> &str {
        &self.tool
    }

    fn location(&self) -> &Path {
        &self.location
    }
}

/// A copy Wenlan left in a tool because the person changed it there.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Kept {
    tool: String,
    folder: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[serde(bound(deserialize = "Content: Deserialize<'de>"))]
enum Held<Content = Vec<u8>> {
    /// Only this tool had it; Wenlan did not hold it.
    Local {
        tool: String,
        /// The folder was on the skip list, so Undo leaves it out again.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        left_out: bool,
    },
    /// Wenlan had taken it in: what it held, so Undo can hold it again.
    Adopted {
        skills: Vec<AdoptedSkill<Content>>,
        delivered: BTreeMap<PathBuf, Delivery<Content>>,
        backup: BTreeMap<PathBuf, Snapshot<Content>>,
        kept: Vec<Kept>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        skill_share_undo: Option<Box<super::SkillShareUndo>>,
        #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
        skill_found_in: BTreeSet<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        skill_keep_only: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        skill_share_reason: Option<String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(bound(deserialize = "Content: Deserialize<'de>, Copies: Deserialize<'de>"))]
struct Removed<Content, Copies> {
    id: String,
    name: String,
    /// Seconds since 1970.
    at: u64,
    /// `None` is a legacy record whose completion was never proven. Keep its
    /// recovery area indefinitely rather than expiring a possible only copy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    complete: Option<bool>,
    /// A displaced tree may contain a concurrent write. Keep its record and
    /// area indefinitely; it is no longer an Undo action once restoration won.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    residual: bool,
    held: Held<Content>,
    copies: Vec<Copies>,
}

type SetAsideRemoval = Removed<Hash, SetAside>;
type CopiedRemoval<Content = Vec<u8>> = Removed<Content, Copy<Content>>;

#[derive(Debug, Default, Serialize, Deserialize)]
struct Records {
    format: u32,
    removed: Vec<SetAsideRemoval>,
    /// Removals an earlier Wenlan copied into the record (format 1).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    copied: Vec<CopiedRemoval<B64>>,
    /// Malformed individual entries are retained verbatim so one bad record
    /// cannot block valid removals or cause an unowned recovery area to sweep.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    invalid: Vec<serde_json::Value>,
}

impl Records {
    fn retain_from(&mut self, oldest: u64, home: &FileRoot, root: &FileRoot) {
        self.removed.retain(|removed| {
            !removal_has_no_restorable_data(home, root, removed)
                && (removed.residual
                    || removed.at >= oldest
                    || !removal_has_terminal_layout(home, root, removed))
        });
        self.copied
            .retain(|removed| removed.at >= oldest || removed.complete == Some(false));
    }

    fn is_empty(&self) -> bool {
        self.removed.is_empty() && self.copied.is_empty() && self.invalid.is_empty()
    }
}

/// Expire a removal only when its layout on disk is terminal: every folder is
/// gone from its tool with its set-aside copy present (a set-aside copy is
/// verified whole before its source is deleted, and a removal that stopped part
/// way stays marked incomplete), or, for a tool-only removal, every folder is
/// back with nothing set aside. Mixed, missing, unreadable or colliding paths
/// stay recoverable whatever the completion mark says.
fn removal_has_terminal_layout(
    home: &FileRoot,
    root: &FileRoot,
    removed: &SetAsideRemoval,
) -> bool {
    let Ok(area) = area(&removed.id) else {
        return false;
    };
    let Ok(children) = root.children(&area) else {
        return false;
    };
    if children.iter().any(|path| {
        !(removed.copies.iter().any(|copy| copy.aside == *path)
            || matches!(removed.held, Held::Adopted { .. }) && *path == area.join(HELD))
    }) {
        return false;
    }
    if removed.copies.is_empty() {
        return removed.complete != Some(false);
    }
    let mut all_set_aside = true;
    let mut all_returned = true;
    let mut all_absent = true;
    for copy in &removed.copies {
        let source = home.read(&copy.folder, true);
        let aside = root.read(&copy.aside, true);
        match (source, aside) {
            (Ok(Snapshot::Absent), Ok(Snapshot::Directory { .. })) => {
                all_returned = false;
                all_absent = false;
            }
            (Ok(Snapshot::Directory { .. }), Ok(Snapshot::Absent)) => {
                all_set_aside = false;
                all_absent = false;
            }
            (Ok(Snapshot::Absent), Ok(Snapshot::Absent)) => {
                all_set_aside = false;
                all_returned = false;
                if has_partial_recovery_quarantine(home, copy).unwrap_or(true) {
                    all_absent = false;
                }
                let displaced = partial_recovery_path(copy);
                let recovery_live = displaced.with_extension("recovery-live");
                if !matches!(home.read(&displaced, true), Ok(Snapshot::Absent))
                    || !matches!(home.read(&recovery_live, true), Ok(Snapshot::Absent))
                {
                    all_absent = false;
                }
            }
            _ => return false,
        }
    }
    (all_set_aside && removed.complete != Some(false))
        || (all_returned && matches!(removed.held, Held::Local { .. }))
        || (all_absent && held_bytes_absent(root, &area, &removed.held))
}

/// A removal with no source, set-aside, held, displaced, or quarantined bytes
/// has no Undo action. Unknown area entries deliberately fail this check.
fn removal_has_no_restorable_data(
    home: &FileRoot,
    root: &FileRoot,
    removed: &SetAsideRemoval,
) -> bool {
    let Ok(area) = area(&removed.id) else {
        return false;
    };
    let Ok(children) = root.children(&area) else {
        return false;
    };
    if children.iter().any(|path| {
        !(removed.copies.iter().any(|copy| copy.aside == *path)
            || matches!(removed.held, Held::Adopted { .. }) && *path == area.join(HELD))
    }) {
        return false;
    }
    if !held_bytes_absent(root, &area, &removed.held) {
        return false;
    }
    removed.copies.iter().all(|copy| {
        matches!(home.read(&copy.folder, true), Ok(Snapshot::Absent))
            && matches!(root.read(&copy.aside, true), Ok(Snapshot::Absent))
            && !has_partial_recovery_quarantine(home, copy).unwrap_or(true)
            && matches!(
                home.read(&partial_recovery_path(copy), true),
                Ok(Snapshot::Absent)
            )
            && matches!(
                home.read(
                    &partial_recovery_path(copy).with_extension("recovery-live"),
                    true
                ),
                Ok(Snapshot::Absent)
            )
    })
}

fn held_bytes_absent(root: &FileRoot, area: &Path, held: &Held<Hash>) -> bool {
    if !matches!(held, Held::Adopted { .. }) {
        return true;
    }
    let held = area.join(HELD);
    match root.read(&held, true) {
        Ok(Snapshot::Absent) => true,
        Ok(Snapshot::Directory { .. }) => root
            .children(&held)
            .is_ok_and(|children| children.is_empty()),
        _ => false,
    }
}

fn map_snapshot<From, To>(
    snapshot: &Snapshot<From>,
    map: &mut impl FnMut(&From) -> Result<To>,
) -> Result<Snapshot<To>> {
    Ok(match snapshot {
        Snapshot::SettingsDigest { .. } => bail!("unexpected settings receipt in a skill"),
        Snapshot::Absent => Snapshot::Absent,
        Snapshot::Directory { mode } => Snapshot::Directory { mode: *mode },
        Snapshot::File { bytes, mode } => Snapshot::File {
            bytes: map(bytes)?,
            mode: *mode,
        },
        Snapshot::Symlink { target, directory } => Snapshot::Symlink {
            target: target.clone(),
            directory: *directory,
        },
    })
}

fn map_held<From, To>(
    held: &Held<From>,
    mut map: impl FnMut(&From) -> Result<To>,
) -> Result<Held<To>> {
    let map = &mut map;
    Ok(match held {
        Held::Local { tool, left_out } => Held::Local {
            tool: tool.clone(),
            left_out: *left_out,
        },
        Held::Adopted {
            skills,
            delivered,
            backup,
            kept,
            skill_share_undo,
            skill_found_in,
            skill_keep_only,
            skill_share_reason,
        } => Held::Adopted {
            skills: skills
                .iter()
                .map(|skill| {
                    Ok(AdoptedSkill {
                        name: skill.name.clone(),
                        shared: skill.shared,
                        targets: skill.targets.clone(),
                        locations: skill.locations.clone(),
                        files: skill
                            .files
                            .iter()
                            .map(|(path, bytes)| Ok((path.clone(), map(bytes)?)))
                            .collect::<Result<_>>()?,
                        upstream: skill.upstream.clone(),
                    })
                })
                .collect::<Result<_>>()?,
            delivered: delivered
                .iter()
                .map(|(path, delivery)| {
                    Ok((
                        path.clone(),
                        Delivery {
                            kind: delivery.kind.clone(),
                            delivered: map_snapshot(&delivery.delivered, map)?,
                            observed: delivery
                                .observed
                                .as_ref()
                                .map(|observed| map_snapshot(observed, map))
                                .transpose()?,
                            reviewed: delivery.reviewed,
                            at: delivery.at,
                            rule_revision: delivery.rule_revision.clone(),
                        },
                    ))
                })
                .collect::<Result<_>>()?,
            backup: backup
                .iter()
                .map(|(path, snapshot)| Ok((path.clone(), map_snapshot(snapshot, map)?)))
                .collect::<Result<_>>()?,
            kept: kept.clone(),
            skill_share_undo: skill_share_undo.clone(),
            skill_found_in: skill_found_in.clone(),
            skill_keep_only: *skill_keep_only,
            skill_share_reason: skill_share_reason.clone(),
        },
    })
}

fn b64(bytes: &B64) -> Result<Vec<u8>> {
    Ok(bytes.0.clone())
}

fn decode_copied(removed: &CopiedRemoval<B64>) -> Result<CopiedRemoval> {
    Ok(Removed {
        id: removed.id.clone(),
        name: removed.name.clone(),
        at: removed.at,
        complete: removed.complete,
        residual: removed.residual,
        held: map_held(&removed.held, b64)?,
        copies: removed
            .copies
            .iter()
            .map(|copy| {
                Ok(Copy {
                    tool: copy.tool.clone(),
                    folder: copy.folder.clone(),
                    location: copy.location.clone(),
                    entries: copy
                        .entries
                        .iter()
                        .map(|(path, snapshot)| {
                            Ok((path.clone(), map_snapshot(snapshot, &mut b64)?))
                        })
                        .collect::<Result<_>>()?,
                })
            })
            .collect::<Result<_>>()?,
    })
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

fn new_id() -> String {
    format!(
        "{ID}{}-{}",
        now(),
        &uuid::Uuid::new_v4().simple().to_string()[..12]
    )
}

/// The removal's own folder in [`AREA`].
fn area(id: &str) -> Result<PathBuf> {
    let key = id.strip_prefix(ID).unwrap_or_default();
    ensure!(
        !key.is_empty()
            && key
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-'),
        "{RECORD} names a removal wrongly"
    );
    Ok(Path::new(AREA).join(key))
}

fn tool_name(id: &str) -> &str {
    personal_target(id).map_or(id, |target| target.tool.display_name())
}

fn holder<Content>(held: &Held<Content>) -> String {
    match held {
        Held::Local { tool, .. } => tool_name(tool).to_owned(),
        Held::Adopted { .. } => "Wenlan".to_owned(),
    }
}

/// `A`, `A and B`, `A, B and C`.
fn and_list(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// Tool display names in Wenlan's tool order, each once.
fn tool_names<'a>(ids: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let ids: BTreeSet<&str> = ids.into_iter().collect();
    PERSONAL_TARGETS
        .iter()
        .filter(|target| ids.contains(target.id))
        .map(|target| target.tool.display_name().to_owned())
        .collect()
}

fn candidate_folders(paths: impl IntoIterator<Item = PathBuf>) -> Vec<String> {
    let mut paths: Vec<_> = paths
        .into_iter()
        .map(|path| path.display().to_string())
        .collect();
    paths.sort();
    paths.dedup();
    paths
}

fn shared_folder(path: &Path) -> bool {
    path.parent()
        .is_some_and(|parent| parent.ends_with(Path::new(AGENT_SKILLS_DIR)))
}

fn check_expected_folders(
    expected: Option<&[String]>,
    paths: &[PathBuf],
    include_shared: bool,
    name: &str,
) -> Result<()> {
    let has_shared = paths.iter().any(|path| shared_folder(path));
    if has_shared && !include_shared {
        return refuse("Confirm the shared skills folder before removing it.".into());
    }
    let expected = expected.ok_or_else(|| {
        RemoveRefused(format!(
            "Open {name} to check its folders, then rerun `wenlan skills remove {name}`."
        ))
    })?;
    let actual = candidate_folders(paths.iter().cloned());
    let mut expected = expected.to_vec();
    expected.sort();
    expected.dedup();
    ensure!(
        actual == expected,
        RemoveRefused(
            "The skill folders changed since you checked them. Check again before removing the skill.".into()
        )
    );
    Ok(())
}

pub(crate) fn validate_expected_skill_folders(
    expected: Option<&[String]>,
    paths: &[PathBuf],
    include_shared: bool,
) -> Result<()> {
    let name = paths
        .first()
        .and_then(|path| path.file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "this skill".to_owned());
    check_expected_folders(expected, paths, include_shared, &name)
}

fn line<Content, Copies: Place>(
    removed: &Removed<Content, Copies>,
    recovery_pending: bool,
) -> SkillRemovedLine {
    SkillRemovedLine {
        id: removed.id.clone(),
        name: removed.name.clone(),
        tools: tool_names(removed.copies.iter().map(Place::tool)),
        folders: removed
            .copies
            .iter()
            .map(|copy| copy.location().display().to_string())
            .collect(),
        at: removed.at,
        recovery_pending,
        by_hand: false,
    }
}

/// The tool a caller named, by id or display name.
fn named_tool(tool: &str) -> Option<&'static PersonalTarget> {
    let tool = tool.trim();
    PERSONAL_TARGETS.iter().find(|target| {
        target.id.eq_ignore_ascii_case(tool)
            || target.tool.display_name().eq_ignore_ascii_case(tool)
    })
}

pub(crate) fn is_skill_name(name: &str) -> bool {
    if name.is_empty() || name.starts_with('.') || name.contains('\\') {
        return false;
    }
    let mut parts = Path::new(name).components();
    matches!(parts.next(), Some(Component::Normal(part)) if part == name) && parts.next().is_none()
}

fn validate_stored_copy(id: &str, name: &str, tool: &str, folder: &Path) -> Result<()> {
    area(id)?;
    ensure!(is_skill_name(name), "{RECORD} names a skill wrongly");
    let target = personal_target(tool).context("{RECORD} names an unknown tool")?;
    ensure!(
        target
            .skill_roots()
            .any(|root| folder == Path::new(root).join(name)),
        "{RECORD} names a tool folder wrongly"
    );
    Ok(())
}

fn validate_set_aside(removed: &SetAsideRemoval) -> Result<()> {
    let root = area(&removed.id)?;
    ensure!(
        is_skill_name(&removed.name),
        "{RECORD} names a skill wrongly"
    );
    for (index, copy) in removed.copies.iter().enumerate() {
        validate_stored_copy(&removed.id, &removed.name, &copy.tool, &copy.folder)?;
        ensure!(
            copy.aside == root.join(index.to_string()),
            "{RECORD} names a recovery folder wrongly"
        );
    }
    Ok(())
}

fn validate_copied<Content>(removed: &CopiedRemoval<Content>) -> Result<()> {
    area(&removed.id)?;
    ensure!(
        is_skill_name(&removed.name),
        "{RECORD} names a skill wrongly"
    );
    for copy in &removed.copies {
        validate_stored_copy(&removed.id, &removed.name, &copy.tool, &copy.folder)?;
        ensure!(
            matches!(
                copy.entries.get(&copy.folder),
                Some(Snapshot::Directory { .. })
            ),
            "{RECORD} has no recovery root"
        );
        for path in copy.entries.keys() {
            let relative = path
                .strip_prefix(&copy.folder)
                .context("{RECORD} contains a path outside its tool folder")?;
            ensure!(
                relative
                    .components()
                    .all(|component| matches!(component, Component::Normal(_))),
                "{RECORD} contains a wrongly formed recovery path"
            );
        }
    }
    Ok(())
}

/// A tool folder holding this skill, found fresh on disk.
struct Found {
    target: &'static PersonalTarget,
    folder: PathBuf,
    link: bool,
}

/// Every tool folder named `name`, read without following links. A folder
/// the legacy installer manages belongs to the registry, not the tool.
fn holders(home: &FileRoot, name: &str) -> Vec<Found> {
    let mut found = Vec::new();
    for target in PERSONAL_TARGETS {
        for root in target.skill_roots() {
            let folder = Path::new(root).join(name);
            match home.read(&folder, true) {
                Ok(Snapshot::Symlink { .. }) => found.push(Found {
                    target,
                    folder,
                    link: true,
                }),
                Ok(Snapshot::Directory { .. }) => {
                    let entry = |leaf: &str| home.read(&folder.join(leaf), true);
                    // A SKILL.md too large to read is still one.
                    let skill = match entry("SKILL.md") {
                        Ok(snapshot) => {
                            matches!(snapshot, Snapshot::File { .. } | Snapshot::Symlink { .. })
                        }
                        Err(error) => error.kind() == io::ErrorKind::FileTooLarge,
                    };
                    if skill
                        && matches!(entry(skill_registry::MANAGED_MARKER), Ok(Snapshot::Absent))
                    {
                        found.push(Found {
                            target,
                            folder,
                            link: false,
                        });
                    }
                }
                Ok(_) => {}
                Err(error) => {
                    tracing::debug!(%error, folder = %folder.display(), "Skill folder unreadable")
                }
            }
        }
    }
    found
}

#[cfg(test)]
mod hooks {
    use std::cell::Cell;

    thread_local! {
        /// Every move acts as if the data folder were on another volume.
        pub(super) static CROSS_DEVICE: Cell<bool> = const { Cell::new(false) };
        /// Setting aside the folder with this index stops the removal.
        pub(super) static STOP_AT: Cell<Option<usize>> = const { Cell::new(None) };
        /// The final record write fails after all folders moved.
        pub(super) static FAIL_MARK_COMPLETE: Cell<bool> = const { Cell::new(false) };
        /// The completion record is applied, then its directory sync fails.
        pub(super) static FAIL_MARK_COMPLETE_SYNC: Cell<bool> = const { Cell::new(false) };
        pub(super) static COLLIDE_AFTER_ROLLBACK_FAILURE: Cell<bool> = const { Cell::new(false) };
    }
}

fn rename(from: &FileRoot, path: &Path, to: &FileRoot, to_path: &Path) -> io::Result<()> {
    #[cfg(test)]
    if hooks::CROSS_DEVICE.get() {
        return Err(io::ErrorKind::CrossesDevices.into());
    }
    from.move_entry(path, to, to_path)
}

/// Setting aside one folder stopped after its deletion began, and its
/// deleted entries could not be put back from the set-aside copy.
#[derive(Debug)]
struct Stranded(String);

impl std::fmt::Display for Stranded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Stranded {}

/// Moves the person's folder into Wenlan's area: one rename on one volume.
/// Across volumes Wenlan copies it, checks the copy, then deletes the
/// folder; if the deletion stops, what it deleted comes back from the copy.
/// A process already holding a file open can still write after the copy was
/// checked and before deletion. OS-level locks cannot portably fence handles
/// owned by another process, so this narrow concurrent-write window remains
/// a known limitation of cross-device moves.
fn set_aside(home: &FileRoot, root: &FileRoot, copy: &SetAside) -> Result<()> {
    let location = copy.location.display();
    match rename(home, &copy.folder, root, &copy.aside) {
        Ok(()) => return Ok(()),
        Err(error) if error.kind() == io::ErrorKind::CrossesDevices => {}
        Err(error) => {
            // A directory sync can fail after rename has already moved the
            // only copy. Confirm both names before deciding it did not move.
            let moved = matches!(home.read(&copy.folder, true), Ok(Snapshot::Absent))
                && matches!(root.read(&copy.aside, true), Ok(Snapshot::Directory { .. }));
            if moved {
                let rollback = bring_back(home, root, copy);
                let original_restored =
                    matches!(
                        home.read(&copy.folder, true),
                        Ok(Snapshot::Directory { .. })
                    ) && matches!(root.read(&copy.aside, true), Ok(Snapshot::Absent));
                if rollback.is_ok() && original_restored {
                    return Err(error).with_context(|| format!("Cannot move {location}"));
                }
                return Err(Stranded(format!(
                    "Wenlan could not sync the move of {location} ({error}) or confirm its rollback ({rollback:?}). Its recovery record stays for a retry.",
                ))
                .into());
            }
            return Err(error).with_context(|| format!("Cannot move {location}"));
        }
    }
    let incoming = copy.aside.with_extension("incoming");
    let copied = home
        .copy_tree(&copy.folder, root, &incoming)
        .and_then(|()| home.same_tree(&copy.folder, root, &incoming));
    let moved = match copied {
        Ok(true) => root.move_entry(&incoming, root, &copy.aside),
        Ok(false) => Err(io::Error::other(format!(
            "{location} changed while Wenlan copied it"
        ))),
        Err(error) => Err(error),
    };
    if let Err(error) = moved {
        if let Err(left) = root.remove_tree(&incoming, true) {
            tracing::warn!(error = %left, "A partial skill copy stays until the next removal");
        }
        return Err(error).with_context(|| format!("Cannot copy {location}"));
    }
    let Err(error) = home.remove_tree(&copy.folder, false) else {
        return Ok(());
    };
    let partial = matches!(
        home.read(&copy.folder, true),
        Ok(Snapshot::Directory { .. })
    );
    let displaced = partial_recovery_path(copy);
    let restored = (|| {
        if partial {
            ensure!(
                root.contains_unchanged_tree(&copy.aside, home, &copy.folder)?,
                "the remaining tool files changed after the recovery copy was made"
            );
            match home.move_entry(&copy.folder, home, &displaced) {
                Ok(()) => {}
                Err(error)
                    if matches!(home.read(&copy.folder, true), Ok(Snapshot::Absent))
                        && matches!(
                            home.read(&displaced, true),
                            Ok(Snapshot::Directory { .. })
                        ) =>
                {
                    tracing::warn!(error = %error, path = %location, "Moved partial skill folder needs a later directory sync");
                }
                Err(error) => return Err(error.into()),
            }
        }
        root.copy_tree(&copy.aside, home, &copy.folder)?;
        ensure!(
            root.same_tree(&copy.aside, home, &copy.folder)?,
            "restored folder differs from its recovery copy"
        );
        if partial {
            ensure!(
                root.contains_unchanged_tree(&copy.aside, home, &displaced)?,
                "the displaced tool files changed during recovery"
            );
            return Err(io::Error::other(format!(
                "the skill was restored and its interrupted-removal copy remains at {}",
                displaced.display()
            ))
            .into());
        }
        Ok(())
    })();
    match restored {
        Ok(()) => {
            if let Err(left) = root.remove_tree(&copy.aside, true) {
                tracing::warn!(error = %left, "A skill copy stays until the next removal");
            }
            Err(error).with_context(|| format!("Cannot delete {location}"))
        }
        Err(fill) => Err(Stranded(format!(
            "Wenlan could not delete all of {location} ({error}), nor safely put it back ({fill}). Its full copy is in {}",
            copy.aside.display()
        ))
        .into()),
    }
}

/// Deterministic sibling used while replacing a matching partial tool folder.
/// Its name can be reconstructed from the durable set-aside record after a
/// crash, and the incomplete record keeps the recovery area from expiring.
fn partial_recovery_path(copy: &SetAside) -> PathBuf {
    let parent = copy.folder.parent().unwrap_or_else(|| Path::new(""));
    let area = copy
        .aside
        .parent()
        .and_then(Path::file_name)
        .unwrap_or_default()
        .to_string_lossy();
    let index = copy.aside.file_name().unwrap_or_default().to_string_lossy();
    parent.join(format!(".wenlan-recovery-{area}-{index}"))
}

fn partial_recovery_quarantine_prefix(copy: &SetAside) -> PathBuf {
    let parent = copy.folder.parent().unwrap_or_else(|| Path::new(""));
    let area = copy
        .aside
        .parent()
        .and_then(Path::file_name)
        .unwrap_or_default()
        .to_string_lossy();
    let index = copy.aside.file_name().unwrap_or_default().to_string_lossy();
    parent.join(format!(".wenlan-recovery-{area}-{index}-pending-"))
}

fn partial_recovery_quarantine(copy: &SetAside) -> PathBuf {
    let prefix = partial_recovery_quarantine_prefix(copy);
    let name = prefix.file_name().unwrap_or_default().to_string_lossy();
    prefix.with_file_name(format!("{name}{}", uuid::Uuid::new_v4().simple()))
}

fn partial_recovery_quarantines(home: &FileRoot, copy: &SetAside) -> Result<Vec<PathBuf>> {
    let prefix = partial_recovery_quarantine_prefix(copy);
    let prefix_name = prefix.file_name().unwrap_or_default().to_string_lossy();
    let parent = copy.folder.parent().unwrap_or_else(|| Path::new(""));
    Ok(home
        .children(parent)?
        .into_iter()
        .filter(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with(prefix_name.as_ref()))
        })
        .collect())
}

fn partial_recovery_artifacts(home: &FileRoot, copy: &SetAside) -> Result<Vec<PathBuf>> {
    let mut paths = vec![
        partial_recovery_path(copy),
        partial_recovery_path(copy).with_extension("recovery-live"),
    ];
    paths.extend(partial_recovery_quarantines(home, copy)?);
    paths.sort();
    paths.dedup();
    paths.retain(|path| !matches!(home.read(path, true), Ok(Snapshot::Absent)));
    Ok(paths)
}

fn has_partial_recovery_quarantine(home: &FileRoot, copy: &SetAside) -> Result<bool> {
    Ok(!partial_recovery_quarantines(home, copy)?.is_empty())
}

fn has_partial_recovery_residual(root: &FileRoot, copy: &SetAside) -> Result<bool> {
    let area = copy.aside.parent().unwrap_or_else(|| Path::new(AREA));
    let prefix = format!(
        "residual-{}-",
        copy.aside.file_name().unwrap_or_default().to_string_lossy()
    );
    Ok(root.children(area)?.iter().any(|path| {
        path.file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with(&prefix))
    }))
}

/// Keeps a concurrent edit to an interrupted-removal folder under Wenlan's
/// private removal area. Unchanged copies are redundant and can be deleted.
fn finish_partial_recovery(home: &FileRoot, root: &FileRoot, copy: &SetAside) -> Result<bool> {
    let index = copy.aside.file_name().unwrap_or_default().to_string_lossy();
    let old_paths = [
        partial_recovery_path(copy),
        partial_recovery_path(copy).with_extension("recovery-live"),
    ];
    let parent = copy.folder.parent().unwrap_or_else(|| Path::new(""));
    let prefix = partial_recovery_quarantine_prefix(copy);
    let prefix_name = prefix.file_name().unwrap_or_default().to_string_lossy();
    let mut held: Vec<PathBuf> = old_paths.to_vec();
    held.extend(home.children(parent)?.into_iter().filter(|path| {
        path.file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with(prefix_name.as_ref()))
    }));
    let mut retained = false;
    for (n, original) in held.iter().enumerate() {
        let mut path = original.clone();
        if !matches!(home.read(&path, true)?, Snapshot::Directory { .. }) {
            continue;
        }
        if old_paths.contains(original) {
            let quarantine = partial_recovery_quarantine(copy);
            home.move_entry(&path, home, &quarantine).with_context(|| {
                format!(
                    "Cannot isolate the interrupted recovery folder at {}",
                    path.display()
                )
            })?;
            path = quarantine;
        }
        // The hidden sibling is private from path-based writers. An already
        // open handle can still change its renamed inode after this check and
        // before deletion; that residual race cannot be closed by path rename.
        if root.contains_unchanged_tree(&copy.aside, home, &path)? {
            home.remove_tree(&path, true)?;
            ensure!(matches!(home.read(&path, true)?, Snapshot::Absent));
            continue;
        }
        let parent = copy.aside.parent().unwrap_or_else(|| Path::new(AREA));
        let mut preserved = false;
        for slot in n..1024 {
            let candidate = parent.join(format!("residual-{index}-{slot}"));
            match root.read(&candidate, true)? {
                Snapshot::Absent => {}
                Snapshot::Directory { .. } => {
                    if root.contains_unchanged_tree(&candidate, home, &path)? {
                        home.remove_tree(&path, false)?;
                        ensure!(matches!(home.read(&path, true)?, Snapshot::Absent));
                        preserved = true;
                        break;
                    }
                    if home.contains_unchanged_tree(&path, root, &candidate)? {
                        root.remove_tree(&candidate, true)?;
                    } else {
                        continue;
                    }
                }
                Snapshot::File { .. }
                | Snapshot::Symlink { .. }
                | Snapshot::SettingsDigest { .. } => continue,
            }
            let incoming = candidate.with_extension("incoming");
            if !matches!(root.read(&incoming, true)?, Snapshot::Absent) {
                // The source is still present, so an interrupted staging copy
                // is disposable and will be rebuilt from the original.
                root.remove_tree(&incoming, true)?;
            }
            match rename(home, &path, root, &candidate) {
                Ok(()) => {}
                Err(error)
                    if matches!(home.read(&path, true), Ok(Snapshot::Absent))
                        && matches!(
                            root.read(&candidate, true),
                            Ok(Snapshot::Directory { .. })
                        ) =>
                {
                    tracing::warn!(error = %error, path = %candidate.display(), "Moved recovery folder needs a later directory sync");
                }
                Err(error) if error.kind() == io::ErrorKind::CrossesDevices => {
                    home.copy_tree(&path, root, &incoming)?;
                    ensure!(
                        home.same_tree(&path, root, &incoming)?,
                        "the changed folder at {} changed while it was being preserved",
                        path.display()
                    );
                    match root.move_entry(&incoming, root, &candidate) {
                        Ok(()) => {}
                        Err(error)
                            if matches!(
                                root.read(&candidate, true),
                                Ok(Snapshot::Directory { .. })
                            ) =>
                        {
                            tracing::warn!(error = %error, path = %candidate.display(), "Preserved skill folder needs a later directory sync");
                        }
                        Err(error) => return Err(error.into()),
                    }
                    ensure!(
                        home.same_tree(&path, root, &candidate)?,
                        "the changed folder at {} changed while it was being preserved",
                        path.display()
                    );
                    home.remove_tree(&path, false).with_context(|| {
                        format!("Cannot remove the verified copy of {}", path.display())
                    })?;
                }
                Err(error) => {
                    return Err(error).with_context(|| {
                        format!("Cannot preserve the changed folder from {}", path.display())
                    });
                }
            }
            preserved = true;
            break;
        }
        ensure!(
            preserved,
            "Wenlan could not find space to preserve a changed skill folder"
        );
        retained = true;
    }
    Ok(retained)
}

fn bring_back_partial(home: &FileRoot, root: &FileRoot, copy: &SetAside) -> Result<()> {
    let displaced = partial_recovery_path(copy);
    let second = displaced.with_extension("recovery-live");
    let source_present = matches!(
        home.read(&copy.folder, true),
        Ok(Snapshot::Directory { .. })
    );
    let displaced_present = matches!(home.read(&displaced, true), Ok(Snapshot::Directory { .. }));
    let second_present = matches!(home.read(&second, true), Ok(Snapshot::Directory { .. }));
    let full_live = source_present && root.same_tree(&copy.aside, home, &copy.folder)?;
    if full_live {
        return Ok(());
    }
    if source_present {
        ensure!(
            root.contains_unchanged_tree(&copy.aside, home, &copy.folder)?,
            "the live skill folder contains changes that are not in its recovery copy"
        );
        let target = if !displaced_present {
            &displaced
        } else if !second_present {
            &second
        } else {
            bail!("both recovery locations are occupied")
        };
        match home.move_entry(&copy.folder, home, target) {
            Ok(()) => {}
            Err(error)
                if matches!(home.read(&copy.folder, true), Ok(Snapshot::Absent))
                    && matches!(home.read(target, true), Ok(Snapshot::Directory { .. })) =>
            {
                tracing::warn!(error = %error, path = %copy.location.display(), "Moved partial skill folder during Undo; directory sync needs retry");
            }
            Err(error) => return Err(error.into()),
        }
    }
    root.copy_tree(&copy.aside, home, &copy.folder)?;
    ensure!(
        root.same_tree(&copy.aside, home, &copy.folder)?,
        "restored skill folder differs from its recovery copy"
    );
    Ok(())
}

/// Moves a set-aside folder back to where it was, by the same rule.
fn bring_back(home: &FileRoot, root: &FileRoot, copy: &SetAside) -> Result<()> {
    let location = copy.location.display();
    match rename(root, &copy.aside, home, &copy.folder) {
        Ok(()) => return Ok(()),
        Err(error) if error.kind() == io::ErrorKind::CrossesDevices => {}
        Err(error) => return Err(error).with_context(|| format!("Cannot move back {location}")),
    }
    let copied = root
        .copy_tree(&copy.aside, home, &copy.folder)
        .and_then(|()| root.same_tree(&copy.aside, home, &copy.folder));
    match copied {
        Ok(true) => {
            if let Err(left) = root.remove_tree(&copy.aside, true) {
                tracing::warn!(error = %left, "A skill copy stays until the next removal");
            }
            Ok(())
        }
        // Something else took the place first: it is not Wenlan's to delete.
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            Err(error).with_context(|| format!("Cannot copy back {location}"))
        }
        copied => {
            if let Err(left) = home.remove_tree(&copy.folder, true) {
                tracing::warn!(error = %left, "A partial skill copy stays in the tool");
            }
            match copied {
                Err(error) => Err(error).with_context(|| format!("Cannot copy back {location}")),
                _ => bail!("{location} changed while Wenlan copied it back"),
            }
        }
    }
}

/// Makes the removal's own folder, so its folders can be set aside.
fn open_area(root: &FileRoot, area: &Path, name: &str) -> Result<()> {
    let refused = |why: String| {
        refuse(format!(
            "Wenlan cannot set {name} aside for Undo, so it won't remove it. {why}"
        ))
    };
    match root.apply(
        area,
        &Snapshot::Absent,
        &Snapshot::private_directory(),
        false,
    ) {
        Ok(ApplyOutcome::Applied) => Ok(()),
        Ok(outcome) => refused(format!("{} is in use ({outcome:?})", area.display())),
        Err(error) => refused(error.to_string()),
    }
}

/// Keeps the bytes Wenlan held in the removal's `held/` folder.
fn keep_held(root: &FileRoot, area: &Path, held: &Held) -> Result<Held<Hash>> {
    let folder = area.join(HELD);
    let mut kept = BTreeSet::new();
    map_held(held, |bytes: &Vec<u8>| {
        let hash = Hash::of(bytes);
        if kept.insert(hash.clone()) {
            let path = folder.join(hash.name()?);
            let outcome = root.apply(
                &path,
                &Snapshot::Absent,
                &Snapshot::file(bytes.clone()),
                false,
            )?;
            ensure!(
                outcome == ApplyOutcome::Applied,
                "{} changed",
                path.display()
            );
        }
        Ok(hash)
    })
}

fn read_held(root: &FileRoot, area: &Path, held: &Held<Hash>) -> Result<Held> {
    let folder = area.join(HELD);
    map_held(held, |hash: &Hash| {
        let unreadable = || RemoveRefused(NOT_UNDOABLE.into());
        match root.read(&folder.join(hash.name()?), false) {
            Ok(Snapshot::File { bytes, .. }) if Hash::of(&bytes) == *hash => Ok(bytes),
            Ok(_) => Err(unreadable().into()),
            Err(error) => {
                tracing::warn!(%error, "Held skill bytes unreadable");
                Err(unreadable().into())
            }
        }
    })
}

/// Every entry under `folder`, links kept as links: a format-1 copy.
fn walk(home: &FileRoot, folder: &Path) -> Result<BTreeMap<PathBuf, Snapshot>> {
    let mut entries = BTreeMap::new();
    let mut next = vec![folder.to_path_buf()];
    while let Some(path) = next.pop() {
        let entry = home
            .read(&path, true)
            .with_context(|| format!("Cannot read {}", path.display()))?;
        match &entry {
            Snapshot::Absent => bail!("{} changed while Wenlan read it", path.display()),
            Snapshot::Directory { .. } => next.extend(
                home.children(&path)
                    .with_context(|| format!("Cannot read {}", path.display()))?,
            ),
            _ => {}
        }
        entries.insert(path, entry);
    }
    Ok(entries)
}

/// Put a format-1 copy back as it was. Entries already back are left
/// alone, so this also finishes an interrupted Undo.
fn put_back(home: &FileRoot, copy: &Copy) -> Result<()> {
    let at = |path: &Path| {
        copy.location
            .join(path.strip_prefix(&copy.folder).unwrap_or(path))
    };
    for (path, want) in &copy.entries {
        let now = home.read(path, true)?;
        match (want, &now) {
            (Snapshot::Directory { mode }, Snapshot::Absent) => {
                let open = Snapshot::directory_with_permissions(mode.with_child_writes());
                ensure!(
                    home.apply(path, &now, &open, true)? == ApplyOutcome::Applied,
                    "{} changed while it was put back",
                    at(path).display()
                );
            }
            (Snapshot::Directory { .. }, Snapshot::Directory { mode })
                if !mode.permits_child_writes() =>
            {
                let open = Snapshot::directory_with_permissions(mode.with_child_writes());
                ensure!(
                    home.apply(path, &now, &open, true)? == ApplyOutcome::Applied,
                    "{} changed while it was put back",
                    at(path).display()
                );
            }
            (Snapshot::Directory { .. }, Snapshot::Directory { .. }) => {}
            (_, Snapshot::Absent) => ensure!(
                home.apply(path, &now, want, true)? == ApplyOutcome::Applied,
                "{} changed while it was put back",
                at(path).display()
            ),
            _ if now == *want => {}
            _ => bail!(
                "Something is already at {}. Move or rename that folder, then try Undo again.",
                at(path).display()
            ),
        }
    }
    // Folder permissions last, deepest first, once their files are in.
    for (path, want) in copy.entries.iter().rev() {
        if want.is_directory() {
            let now = home.read(path, true)?;
            if now != *want {
                ensure!(
                    home.apply(path, &now, want, true)? == ApplyOutcome::Applied,
                    "{} changed while it was put back",
                    at(path).display()
                );
            }
        }
    }
    if let Some(parent) = copy.folder.parent() {
        home.sync_directory(parent)?;
    }
    Ok(())
}

/// Before a format-1 Undo: a folder now at the copy's place must be the
/// copy itself (an Undo that stopped part way), or nothing.
fn check_place(home: &FileRoot, copy: &Copy) -> Result<()> {
    let taken = || {
        refuse(format!(
            "Something is already at {}. Move or rename that folder, then try Undo again.",
            copy.location.display()
        ))
    };
    match home.read(&copy.folder, true) {
        Ok(Snapshot::Absent) => Ok(()),
        Ok(Snapshot::Directory { .. }) => match walk(home, &copy.folder) {
            Ok(entries)
                if entries.iter().all(|(path, entry)| {
                    copy.entries.get(path).is_some_and(|want| {
                        want == entry || (want.is_directory() && entry.is_directory())
                    })
                }) =>
            {
                Ok(())
            }
            _ => taken(),
        },
        _ => taken(),
    }
}

/// What Wenlan delivered to this folder and nothing else is there: every
/// file and link has its receipt, and every receipt is still on disk.
/// Folder permissions do not count. It stops at the first entry with no
/// receipt, so only files Wenlan delivered are read; a file past Wenlan's
/// read limit cannot be one of them.
fn delivered_as_is(
    home: &FileRoot,
    folder: &Path,
    delivered: &BTreeMap<PathBuf, Delivery>,
) -> Result<bool> {
    let receipts: BTreeMap<&PathBuf, &Delivery> = delivered
        .iter()
        .filter(|(path, delivery)| path.starts_with(folder) && !is_rule(&delivery.kind))
        .collect();
    let mut seen = BTreeSet::new();
    let mut next = vec![folder.to_path_buf()];
    while let Some(path) = next.pop() {
        let receipt = receipts.get(&path).map(|receipt| &receipt.delivered);
        let folder_here = receipt.is_none_or(Snapshot::is_directory);
        if folder_here {
            // Not a folder (or one Wenlan cannot open): not as delivered.
            let Ok(children) = home.children(&path) else {
                return Ok(false);
            };
            next.extend(children);
        } else {
            match home.read(&path, true) {
                Ok(entry) if Some(&entry) == receipt => {}
                Ok(_) => return Ok(false),
                Err(error) if error.kind() == io::ErrorKind::FileTooLarge => return Ok(false),
                Err(error) => {
                    return Err(error).with_context(|| format!("Cannot read {}", path.display()));
                }
            }
        }
        seen.insert(path);
    }
    Ok(receipts.iter().all(|(path, receipt)| {
        matches!(receipt.delivered, Snapshot::Absent) || seen.contains(*path)
    }))
}

fn is_rule(kind: &Kind) -> bool {
    matches!(kind, Kind::Rule { .. } | Kind::RuleRevocation { .. })
}

impl Setup {
    fn obsolete_builtin_version_locked(
        &self,
        registry_root: &Path,
        manifest: &Manifest,
        name: &str,
    ) -> Result<Option<String>> {
        let conflicts = |names: &BTreeSet<String>| {
            names
                .iter()
                .any(|candidate| super::held_skills::canonical_wenlan_name(candidate) == Some(name))
        };
        let isolated =
            std::env::var_os("WENLAN_DEV_STATE_DIR").is_some_and(|path| !path.is_empty());
        let codex_home = (!isolated)
            .then(|| std::env::var_os("CODEX_HOME"))
            .flatten()
            .map(PathBuf::from)
            .unwrap_or_else(|| self.home.join(".codex"));
        if super::held_skills::canonical_wenlan_name(name) != Some(name)
            || !PERSONAL_TARGETS.iter().any(|target| {
                super::active_skill_target(&self.home, manifest, target)
                    && super::held_skills::plugin_enabled_at(&self.home, &codex_home, target.id)
            })
            || !manifest.pending.is_empty()
            || !manifest.stages.is_empty()
            || !manifest.extension_paths.is_empty()
            || !manifest.recovery_issues.is_empty()
            || manifest.rule_share.is_some()
            || manifest.personal_rule_journal.is_some()
            || manifest.settings_batch.is_some()
            || !manifest.keys.intents.is_empty()
            || !manifest.keys.writes.is_empty()
            || conflicts(&rulesync_registry::kept_skill_names(&self.data)?)
            || conflicts(&rulesync_registry::with_sources_lock(|| {
                let mut names = skill_registry::held_personal_names(registry_root)?;
                names.extend(
                    skill_registry::list_installed(registry_root)
                        .into_iter()
                        .map(|skill| skill.name),
                );
                Ok::<_, anyhow::Error>(names)
            })??)
        {
            return Ok(None);
        }
        let matches: Vec<_> = manifest
            .master
            .skills
            .iter()
            .filter(|skill| super::held_skills::canonical_wenlan_name(&skill.name) == Some(name))
            .collect();
        let [skill] = matches.as_slice() else {
            return Ok(None);
        };
        if skill.name != name
            || skill.shared
            || skill.upstream.is_some()
            || skill.files.len() != 1
            || !skill.files.contains_key(Path::new("SKILL.md"))
            || !is_exact_builtin_copy(name, &skill.files)
        {
            return Ok(None);
        }
        validate_adopted_skill_locations(skill)?;
        let home = self.home_files()?;
        let folders = skill
            .locations
            .values()
            .flatten()
            .cloned()
            .chain(
                PERSONAL_TARGETS
                    .iter()
                    .flat_map(|target| target.skill_roots().map(|root| Path::new(root).join(name))),
            )
            .collect::<BTreeSet<_>>();
        for folder in folders {
            if !matches!(home.read(&folder, true)?, Snapshot::Absent) {
                return Ok(None);
            }
        }
        Ok(Some(format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(skill)?)
        )))
    }

    pub(crate) fn preview_obsolete_builtin(
        &self,
        registry_root: &Path,
        name: &str,
    ) -> Result<Option<String>> {
        let _lock = self.lock()?;
        let Some(manifest) = self.load()?.filter(|manifest| manifest.adopted) else {
            return Ok(None);
        };
        self.obsolete_builtin_version_locked(registry_root, &manifest, name)
    }
    fn removed_root(&self) -> Result<FileRoot> {
        Ok(self.data_files()?.with_private_directories())
    }

    fn read_removed(&self, root: &FileRoot) -> Result<(Snapshot, Records)> {
        let seen = root.read(Path::new(RECORD), false).map_err(|_| {
            RemoveRefused(
                "Remove and Undo are paused so nothing set aside is lost: Wenlan cannot read its list of removed skills. Restart Wenlan and try again. If this keeps happening, report it to Wenlan and do not delete the list, because the set-aside copies depend on it.".into(),
            )
        })?;
        let mut records = Records {
            format: RECORD_FORMAT,
            ..Records::default()
        };
        let Snapshot::File { bytes, .. } = &seen else {
            ensure!(
                seen == Snapshot::Absent,
                "Remove and Undo are paused so nothing set aside is lost: Wenlan cannot read its list of removed skills. Restart Wenlan and try again. If this keeps happening, report it to Wenlan and do not delete the list, because the set-aside copies depend on it."
            );
            return Ok((seen, records));
        };
        let document: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| {
            RemoveRefused(
                "Remove and Undo are paused so nothing set aside is lost: Wenlan cannot read its list of removed skills. Restart Wenlan and try again. If this keeps happening, report it to Wenlan and do not delete the list, because the set-aside copies depend on it.".into(),
            )
        })?;
        let format = document
            .get("format")
            .and_then(serde_json::Value::as_u64)
            .ok_or_else(|| {
                RemoveRefused(
                    "Remove and Undo are paused so nothing set aside is lost: Wenlan cannot read its list of removed skills. Restart Wenlan and try again. If this keeps happening, report it to Wenlan and do not delete the list, because the set-aside copies depend on it.".into(),
                )
            })?;
        ensure!(
            format == u64::from(RECORD_FORMAT) || format == u64::from(COPIED_FORMAT),
            "This skill-removal recovery list needs a newer version of Wenlan. Update Wenlan and try again."
        );
        let format = u32::try_from(format).map_err(|_| {
            RemoveRefused(
                "Remove and Undo are paused so nothing set aside is lost: Wenlan cannot read its list of removed skills. Restart Wenlan and try again. If this keeps happening, report it to Wenlan and do not delete the list, because the set-aside copies depend on it.".into(),
            )
        })?;
        if let Some(invalid) = document.get("invalid") {
            if let Some(invalid) = invalid.as_array() {
                if !invalid.is_empty() {
                    tracing::warn!(
                        count = invalid.len(),
                        "Malformed skill-removal recovery entries remain isolated and preserved"
                    );
                }
                records.invalid.extend(invalid.iter().cloned());
            } else {
                tracing::warn!(
                    "Malformed skill-removal recovery entries remain isolated and preserved"
                );
                records.invalid.push(invalid.clone());
            }
        }
        let entries = document
            .get("removed")
            .and_then(serde_json::Value::as_array);
        if let Some(entries) = entries {
            if format == COPIED_FORMAT {
                for entry in entries {
                    match serde_json::from_value::<CopiedRemoval<B64>>(entry.clone()) {
                        Ok(mut removed) if validate_copied(&removed).is_ok() => {
                            for copy in &mut removed.copies {
                                copy.location = self.home.join(&copy.folder);
                            }
                            records.copied.push(removed);
                        }
                        _ => {
                            tracing::warn!(
                                "Ignoring one malformed skill-removal recovery entry; its data is preserved"
                            );
                            records.invalid.push(entry.clone());
                        }
                    }
                }
            } else {
                for entry in entries {
                    match serde_json::from_value::<SetAsideRemoval>(entry.clone()) {
                        Ok(mut removed) if validate_set_aside(&removed).is_ok() => {
                            for copy in &mut removed.copies {
                                copy.location = self.home.join(&copy.folder);
                            }
                            records.removed.push(removed);
                        }
                        _ => {
                            tracing::warn!(
                                "Ignoring one malformed skill-removal recovery entry; its data is preserved"
                            );
                            records.invalid.push(entry.clone());
                        }
                    }
                }
            }
        } else if let Some(raw) = document.get("removed") {
            records.invalid.push(raw.clone());
        } else {
            tracing::warn!(
                "Skill-removal recovery list has no entries array; preserving it unchanged"
            );
            records.invalid.push(document.clone());
        }
        if format == RECORD_FORMAT {
            if let Some(entries) = document.get("copied").and_then(serde_json::Value::as_array) {
                for entry in entries {
                    match serde_json::from_value::<CopiedRemoval<B64>>(entry.clone()) {
                        Ok(mut removed) if validate_copied(&removed).is_ok() => {
                            for copy in &mut removed.copies {
                                copy.location = self.home.join(&copy.folder);
                            }
                            records.copied.push(removed);
                        }
                        _ => {
                            tracing::warn!(
                                "Ignoring one malformed skill-removal recovery entry; its data is preserved"
                            );
                            records.invalid.push(entry.clone());
                        }
                    }
                }
            } else if let Some(raw) = document.get("copied") {
                records.invalid.push(raw.clone());
            }
        }
        Ok((seen, records))
    }

    /// Writes the records, leaving out the ones too old to undo, and deletes
    /// every set-aside folder no record points to. Called under the setup
    /// lock.
    fn write_removed(&self, root: &FileRoot, seen: &Snapshot, mut records: Records) -> Result<()> {
        let home = self.home_files()?;
        records.retain_from(now().saturating_sub(KEPT_FOR_SECS), &home, root);
        records.format = RECORD_FORMAT;
        let path = Path::new(RECORD);
        let next = if records.is_empty() {
            Snapshot::Absent
        } else {
            let bytes = serde_json::to_vec(&records)?;
            ensure!(
                bytes.len() <= MOST_RECORD_BYTES,
                RemoveRefused(
                    "Wenlan's list of removed skills is full. Try again once older removals can no longer be undone.".into()
                )
            );
            Snapshot::file(bytes)
        };
        if *seen != next {
            ensure!(
                root.apply(path, seen, &next, false)? == ApplyOutcome::Applied,
                "{RECORD} changed during the operation"
            );
            root.sync_directory(Path::new(""))?;
        }
        sweep(root, &records);
        Ok(())
    }

    fn keep_removed(&self, root: &FileRoot, removed: &SetAsideRemoval) -> Result<()> {
        let (seen, mut records) = self.read_removed(root)?;
        records.removed.push(removed.clone());
        self.write_removed(root, &seen, records)
    }

    fn mark_removed_complete(&self, root: &FileRoot, id: &str) -> Result<()> {
        #[cfg(test)]
        if hooks::FAIL_MARK_COMPLETE.replace(false) {
            bail!("injected completion record write failure");
        }
        let (seen, mut records) = self.read_removed(root)?;
        let removed = records
            .removed
            .iter_mut()
            .find(|removed| removed.id == id)
            .ok_or_else(|| anyhow::anyhow!("{RECORD} lost removal {id}"))?;
        removed.complete = Some(true);
        #[cfg(test)]
        let copies = removed.copies.clone();
        #[cfg(test)]
        if hooks::FAIL_MARK_COMPLETE_SYNC.replace(false) {
            crate::rulesync_apply::inject_next_directory_sync_failure_at_write();
        }
        let result = self.write_removed(root, &seen, records);
        #[cfg(test)]
        if result.is_err() && hooks::COLLIDE_AFTER_ROLLBACK_FAILURE.replace(false) {
            for copy in &copies {
                let collision = self.home.join(&copy.folder);
                std::fs::create_dir_all(&collision)?;
                std::fs::write(collision.join("external-change"), "kept")?;
            }
        }
        result
    }

    fn mark_removed_incomplete(&self, root: &FileRoot, id: &str) -> Result<()> {
        let (seen, mut records) = self.read_removed(root)?;
        let removed = records
            .removed
            .iter_mut()
            .find(|removed| removed.id == id)
            .ok_or_else(|| anyhow::anyhow!("{RECORD} lost removal {id}"))?;
        removed.complete = Some(false);
        self.write_removed(root, &seen, records)
    }

    fn mark_removed_restored(&self, root: &FileRoot, id: &str) -> Result<()> {
        let (seen, mut records) = self.read_removed(root)?;
        let removed = records
            .removed
            .iter_mut()
            .find(|removed| removed.id == id)
            .ok_or_else(|| anyhow::anyhow!("{RECORD} lost removal {id}"))?;
        removed.complete = Some(true);
        removed.at = now();
        removed.residual = true;
        self.write_removed(root, &seen, records)
    }

    fn drop_removed(&self, root: &FileRoot, id: &str) -> Result<()> {
        let (seen, mut records) = self.read_removed(root)?;
        records.removed.retain(|removed| removed.id != id);
        records.copied.retain(|removed| removed.id != id);
        self.write_removed(root, &seen, records)
    }

    /// Forgets a removal that took nothing away, with its folder.
    fn discard(&self, root: &FileRoot, id: &str) -> Result<()> {
        self.drop_removed(root, id)?;
        root.remove_tree(&area(id)?, true)?;
        Ok(())
    }

    /// The tool folders a removal or its Undo has not finished with: a
    /// record that is residual or not proven complete. A copy gone from one
    /// of these is Wenlan's own unfinished work, never one the person
    /// removed by hand (see `Setup::gone_copy`). Read only.
    pub(super) fn unfinished_removal_folders(&self) -> Result<BTreeSet<PathBuf>> {
        if !self.data.try_exists()? {
            return Ok(BTreeSet::new());
        }
        let (_, records) = self.read_removed(&self.removed_root()?)?;
        let open = |residual: bool, complete: Option<bool>| residual || complete != Some(true);
        Ok(records
            .removed
            .iter()
            .filter(|removed| open(removed.residual, removed.complete))
            .flat_map(|removed| removed.copies.iter().map(|copy| copy.folder.clone()))
            .chain(
                records
                    .copied
                    .iter()
                    .filter(|removed| open(removed.residual, removed.complete))
                    .flat_map(|removed| removed.copies.iter().map(|copy| copy.folder.clone())),
            )
            .collect())
    }

    /// Skills the person lately deleted by hand from one tool, which Wenlan
    /// leaves out of that tool: told once, each can be put back (UX-SKILL-46).
    pub(crate) fn removed_by_hand_lines(&self) -> Result<Vec<SkillRemovedLine>> {
        let oldest = now().saturating_sub(KEPT_FOR_SECS);
        let times = rulesync_registry::removed_by_hand_times(&self.data)?;
        let Some(manifest) = self.load_if_present()?.filter(|_| !times.is_empty()) else {
            return Ok(Vec::new());
        };
        // One no longer held in Wenlan has nothing to be put back from.
        // A tool may hold it under another folder name, so the name is Wenlan's.
        let mut held = super::saved_skill_folders(&manifest);
        held.extend(manifest.master.skills.iter().flat_map(|skill| {
            let folders = skill.locations.values().flatten();
            folders.map(move |folder| (folder.clone(), skill.name.clone()))
        }));
        Ok(times
            .into_iter()
            .filter(|(_, at)| *at >= oldest)
            .filter_map(|(folder, at)| {
                let name = held.get(&folder)?.clone();
                let parent = folder.parent()?;
                let tools = tool_names(
                    PERSONAL_TARGETS
                        .iter()
                        .filter(|target| target.skill_roots().any(|root| parent == Path::new(root)))
                        .map(|target| target.id),
                );
                let folder = folder.display().to_string();
                let digest = hex::encode(Sha256::digest(format!("{at}:{folder}")));
                Some(SkillRemovedLine {
                    id: format!("{BY_HAND_ID}{}", &digest[..16]),
                    name,
                    tools,
                    folders: vec![folder],
                    at,
                    recovery_pending: false,
                    by_hand: true,
                })
            })
            .collect())
    }

    /// Undo of a skill deleted by hand from one tool: it is put back there,
    /// and nowhere else.
    pub(crate) fn undo_removed_by_hand(
        &self,
        id: &str,
        render: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
    ) -> Result<SkillUpdateTaken> {
        let Some(line) = self
            .removed_by_hand_lines()?
            .into_iter()
            .find(|line| line.id == id)
        else {
            return refuse(NOT_UNDOABLE.into());
        };
        let only: BTreeSet<PathBuf> = line.folders.iter().map(PathBuf::from).collect();
        if !self.put_back_removed_copies(&line.name, Some(&only), &render)? {
            return refuse(NOT_UNDOABLE.into());
        }
        Ok(SkillUpdateTaken {
            name: line.name,
            to: String::new(),
            tools: line.tools,
            waiting: Vec::new(),
        })
    }

    /// The removals that can still be undone, newest first. Ones past their
    /// time are deleted here too, when no other rules step is running.
    pub(crate) fn removed_lines(&self) -> Result<Vec<SkillRemovedLine>> {
        if !self.data.try_exists()? {
            return Ok(Vec::new());
        }
        let root = self.removed_root()?;
        let (_, mut records) = self.read_removed(&root)?;
        let home = self.home_files()?;
        let oldest = now().saturating_sub(KEPT_FOR_SECS);
        let expired = records.removed.iter().any(|removed| removed.at < oldest)
            || records.copied.iter().any(|removed| removed.at < oldest)
            || records
                .removed
                .iter()
                .any(|removed| removal_has_no_restorable_data(&home, &root, removed));
        if expired {
            if let Ok(_lock) = self.lock_for(std::time::Duration::ZERO) {
                match self
                    .read_removed(&root)
                    .and_then(|(seen, current)| self.write_removed(&root, &seen, current))
                {
                    Ok(()) => records = self.read_removed(&root)?.1,
                    Err(error) => {
                        tracing::warn!(error = %format!("{error:#}"), "Old removed skills stay for now");
                    }
                }
            }
        }
        let mut lines: Vec<_> = records
            .removed
            .iter()
            .filter(|removed| {
                removed.residual
                    || removed.at >= oldest
                    || !removal_has_terminal_layout(&home, &root, removed)
            })
            .map(|removed| {
                line(
                    removed,
                    removed.residual || !removal_has_terminal_layout(&home, &root, removed),
                )
            })
            .chain(
                records
                    .copied
                    .iter()
                    .filter(|removed| removed.at >= oldest || removed.complete == Some(false))
                    .map(|removed| line(removed, removed.complete == Some(false))),
            )
            .collect();
        lines.sort_by_key(|line| std::cmp::Reverse(line.at));
        Ok(lines)
    }

    pub(crate) fn preview_remove_skill(
        &self,
        registry_root: &Path,
        name: &str,
        tool: Option<&str>,
    ) -> Result<Option<Vec<String>>> {
        if !is_skill_name(name) {
            return Ok(None);
        }
        if tool.is_none()
            && wenlan_core::rulesync_personal::enabled()
            && skill_registry::list_installed(registry_root)
                .iter()
                .any(|skill| skill.name == name)
        {
            return Ok(Some(Vec::new()));
        }
        if tool.is_none() && rulesync_registry::kept_skill_names(&self.data)?.contains(name) {
            return Ok(Some(Vec::new()));
        }
        if tool.is_none() {
            if let Some(folders) = self.preview_adopted_skill(name)? {
                return Ok(Some(folders));
            }
        }
        self.preview_local_skill(registry_root, name, tool)
    }

    fn preview_local_skill(
        &self,
        registry_root: &Path,
        name: &str,
        tool: Option<&str>,
    ) -> Result<Option<Vec<String>>> {
        let target = match tool {
            Some(tool) => Some(named_tool(tool).ok_or_else(|| {
                RemoveRefused(format!("Wenlan does not know a tool called {tool}."))
            })?),
            None => None,
        };
        let _lock = self.lock()?;
        let home = self.home_files()?;
        let mut found = holders(&home, name);
        if let Some(target) = target {
            found.retain(|found| found.target.id == target.id);
        }
        if found.is_empty() {
            return Ok(None);
        }
        let held =
            rulesync_registry::with_sources_lock(|| skill_registry::list_installed(registry_root))?
                .iter()
                .any(|skill| skill.name == name)
                || rulesync_registry::kept_skill_names(&self.data)?.contains(name)
                || self.adopted_skill_names()?.contains(name);
        if held {
            return refuse(format!(
                "Wenlan keeps {name} for every tool. Remove it without naming a tool, and it leaves them all."
            ));
        }
        let names = tool_names(found.iter().map(|found| found.target.id));
        if names.len() > 1 {
            return refuse(format!(
                "{name} is in {}. Say which one to remove.",
                and_list(&names.iter().map(String::as_str).collect::<Vec<_>>())
            ));
        }
        if found.iter().any(|found| found.link) {
            let found = found.iter().find(|found| found.link).expect("checked link");
            return refuse(format!(
                "{name} in {} is a link to another folder, so Wenlan won't remove it. Remove the link yourself: {}",
                found.target.tool.display_name(),
                self.home.join(&found.folder).display()
            ));
        }
        Ok(Some(candidate_folders(
            found.iter().map(|found| self.home.join(&found.folder)),
        )))
    }

    /// A skill only the person's tools have, never held by Wenlan, leaves
    /// the tool folder (or, with `tool`, the one tool) it is in. `Ok(None)`:
    /// no tool has it.
    pub(crate) fn remove_local_skill(
        &self,
        registry_root: &Path,
        name: &str,
        tool: Option<&str>,
        include_shared: bool,
        expected_folders: Option<&[String]>,
    ) -> Result<Option<SkillRemoveResponse>> {
        if !is_skill_name(name) {
            return Ok(None);
        }
        let target = match tool {
            Some(tool) => Some(named_tool(tool).ok_or_else(|| {
                RemoveRefused(format!("Wenlan does not know a tool called {tool}."))
            })?),
            None => None,
        };
        // The registry's own lock is never taken under the setup lock.
        let in_registry =
            rulesync_registry::with_sources_lock(|| skill_registry::list_installed(registry_root))?
                .iter()
                .any(|skill| skill.name == name);
        let _lock = self.lock()?;
        let home = self.home_files()?;
        let mut found = holders(&home, name);
        if let Some(target) = target {
            found.retain(|found| found.target.id == target.id);
        }
        if found.is_empty() {
            return Ok(None);
        }
        let held = in_registry
            || rulesync_registry::kept_skill_names(&self.data)?.contains(name)
            || self.adopted_skill_names()?.contains(name);
        if held {
            return refuse(format!(
                "Wenlan keeps {name} for every tool. Remove it without naming a tool, and it leaves them all."
            ));
        }
        let tools: Vec<&str> = found.iter().map(|found| found.target.id).collect();
        let names = tool_names(tools.iter().copied());
        if names.len() > 1 {
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            return refuse(format!(
                "{name} is in {}. Say which one to remove.",
                and_list(&names)
            ));
        }
        if let Some(found) = found.iter().find(|found| found.link) {
            return refuse(format!(
                "{name} in {} is a link to another folder, so Wenlan won't remove it. Remove the link yourself: {}",
                found.target.tool.display_name(),
                self.home.join(&found.folder).display()
            ));
        }
        check_expected_folders(
            expected_folders,
            &found
                .iter()
                .map(|found| self.home.join(&found.folder))
                .collect::<Vec<_>>(),
            include_shared,
            name,
        )?;
        let folders: Vec<PathBuf> = found.iter().map(|found| found.folder.clone()).collect();
        let skipped = rulesync_registry::ignored_skill_folders(&self.data)?;
        let left_out = folders.iter().any(|folder| skipped.contains(folder));
        let id = new_id();
        let area = area(&id)?;
        let removed = Removed {
            at: now(),
            complete: Some(false),
            residual: false,
            name: name.to_owned(),
            held: Held::Local {
                tool: found[0].target.id.to_owned(),
                left_out,
            },
            copies: found
                .iter()
                .enumerate()
                .map(|(n, found)| SetAside {
                    tool: found.target.id.to_owned(),
                    folder: found.folder.clone(),
                    location: self.home.join(&found.folder),
                    aside: area.join(n.to_string()),
                })
                .collect(),
            id,
        };
        let root = self.removed_root()?;
        open_area(&root, &area, name)?;
        if let Err(error) = self.keep_removed(&root, &removed) {
            let _ = root.remove_tree(&area, true);
            return Err(error);
        }
        let held = Held::Local {
            tool: found[0].target.id.to_owned(),
            left_out,
        };
        self.set_aside_all(&root, &home, &removed, &held)?;
        // The copy is gone, so a later skill of this name may use its place.
        // The removal is done either way, so a failure here is not its failure.
        if let Err(error) = rulesync_registry::take_back_kept_copies(&self.data, &folders) {
            tracing::warn!(error = %format!("{error:#}"), "A removed copy's place stays left out");
        }
        Ok(Some(SkillRemoveResponse {
            removed: name.to_owned(),
            undo_id: Some(removed.id),
            kept: Vec::new(),
            folders: removed
                .copies
                .iter()
                .map(|copy| copy.location.display().to_string())
                .collect(),
        }))
    }

    /// Sets every folder aside. If one cannot go, every folder comes back,
    /// a skill Wenlan held is held again, the record is dropped, and the
    /// removal is refused.
    fn set_aside_all(
        &self,
        root: &FileRoot,
        home: &FileRoot,
        removed: &SetAsideRemoval,
        held: &Held,
    ) -> Result<()> {
        let mut moved = 0;
        let stopped: Result<()> = removed.copies.iter().enumerate().try_for_each(|(n, copy)| {
            #[cfg(test)]
            if hooks::STOP_AT.get() == Some(n) {
                bail!("stopped by the test");
            }
            let _ = n;
            set_aside(home, root, copy)?;
            moved += 1;
            Ok(())
        });
        let Err(error) = stopped else {
            if let Err(mark) = self.mark_removed_complete(root, &removed.id) {
                let rollback = (|| {
                    for copy in removed.copies.iter().rev() {
                        bring_back(home, root, copy)?;
                    }
                    let manifest = self.manifest_to_hold(&removed.name, held)?;
                    self.hold_again(manifest, held)?;
                    Ok::<_, anyhow::Error>(())
                })();
                if let Err(rollback) = rollback {
                    if let Err(rewrite) = self.mark_removed_incomplete(root, &removed.id) {
                        tracing::warn!(error = %format!("{rewrite:#}"), "Could not rewrite the unfinished skill removal record");
                    }
                    return Err(Stranded(format!(
                        "Wenlan finished moving {}, but could not save its completion record ({mark}) or safely roll it back ({rollback}). Its recovery record stays for a retry.",
                        removed.name
                    ))
                    .into());
                }
                self.discard(root, &removed.id)?;
                return refuse(format!(
                    "Wenlan could not finish removing {}, so it put everything back. {mark}",
                    removed.name
                ));
            }
            return Ok(());
        };
        tracing::warn!(error = %format!("{error:#}"), name = %removed.name, "Skill removal stopped");
        let stuck = || {
            format!(
                "Removing {} stopped part way ({error:#}), and putting it back failed. Undo it from the review list",
                removed.name
            )
        };
        if error.downcast_ref::<Stranded>().is_some() {
            let stuck = stuck();
            return Err(error).context(stuck);
        }
        removed.copies[..moved]
            .iter()
            .rev()
            .try_for_each(|copy| bring_back(home, root, copy))
            .and_then(|()| {
                let manifest = self.manifest_to_hold(&removed.name, held)?;
                self.hold_again(manifest, held)
            })
            .with_context(stuck)?;
        self.discard(root, &removed.id)?;
        refuse(format!(
            "Wenlan could not remove {}, so it left everything as it was. {error:#}",
            removed.name
        ))
    }

    /// The setup a skill Wenlan held goes back into, checked before
    /// anything comes back.
    fn manifest_to_hold(&self, name: &str, held: &Held) -> Result<Option<Manifest>> {
        let Held::Adopted { .. } = held else {
            return Ok(None);
        };
        let manifest = self
            .load()?
            .filter(|manifest| manifest.adopted)
            .ok_or_else(|| RemoveRefused(NOT_UNDOABLE.into()))?;
        ensure!(
            !manifest
                .master
                .skills
                .iter()
                .any(|skill| skill.name == name),
            RemoveRefused(format!(
                "Wenlan already has {name} again. Remove that newer copy, then try Undo again."
            ))
        );
        Ok(Some(manifest))
    }

    fn hold_again(&self, manifest: Option<Manifest>, held: &Held) -> Result<()> {
        let (
            Some(mut manifest),
            Held::Adopted {
                skills,
                delivered,
                backup,
                kept,
                skill_share_undo,
                skill_found_in,
                skill_keep_only,
                skill_share_reason,
            },
        ) = (manifest, held)
        else {
            return Ok(());
        };
        manifest.master.skills.extend(skills.iter().cloned());
        for (path, delivery) in delivered {
            manifest
                .delivered
                .entry(path.clone())
                .or_insert_with(|| delivery.clone());
        }
        for (path, snapshot) in backup {
            manifest
                .backup
                .entry(path.clone())
                .or_insert_with(|| snapshot.clone());
        }
        if let Some(undo) = skill_share_undo {
            manifest.skill_share_undo.insert(
                skills
                    .first()
                    .context("the removed skill record has no held skill")?
                    .name
                    .clone(),
                undo.as_ref().clone(),
            );
        }
        if let Some(skill) = skills.first() {
            if !skill_found_in.is_empty() {
                manifest
                    .skill_found_in
                    .insert(skill.name.clone(), skill_found_in.clone());
            }
            if *skill_keep_only {
                manifest.skill_keep_only.insert(skill.name.clone());
            }
            if let Some(reason) = skill_share_reason {
                manifest
                    .skill_share_reasons
                    .insert(skill.name.clone(), reason.clone());
            }
        }
        let folders: Vec<PathBuf> = kept.iter().map(|kept| kept.folder.clone()).collect();
        rulesync_registry::take_back_kept_copies(&self.data, &folders)?;
        self.save(&manifest)
    }

    fn preview_adopted_skill(&self, name: &str) -> Result<Option<Vec<String>>> {
        if !is_skill_name(name) || !self.data.try_exists()? {
            return Ok(None);
        }
        let _lock = self.lock()?;
        rulesync_registry::check_skill_format(&self.data)?;
        let Some(manifest) = self.load()?.filter(|manifest| manifest.adopted) else {
            return Ok(None);
        };
        let skills: Vec<_> = manifest
            .master
            .skills
            .iter()
            .filter(|skill| skill.name == name)
            .collect();
        if skills.is_empty() {
            return Ok(None);
        }
        for skill in &skills {
            validate_adopted_skill_locations(skill)?;
        }
        let home = self.home_files()?;
        let mut folders = BTreeMap::<PathBuf, &str>::new();
        for skill in &skills {
            for (tool, places) in &skill.locations {
                for folder in places {
                    folders.insert(folder.clone(), tool.as_str());
                }
            }
        }
        for target in PERSONAL_TARGETS {
            for root in target.skill_roots() {
                let folder = Path::new(root).join(name);
                if !folders.contains_key(&folder)
                    && manifest.delivered.iter().any(|(path, delivery)| {
                        path.starts_with(&folder) && !is_rule(&delivery.kind)
                    })
                {
                    folders.insert(folder, target.id);
                }
            }
        }
        let mut candidates = Vec::new();
        for (folder, _) in folders {
            match home.read(&folder, true)? {
                Snapshot::Directory { .. }
                    if delivered_as_is(&home, &folder, &manifest.delivered)? =>
                {
                    candidates.push(self.home.join(folder));
                }
                Snapshot::Absent | Snapshot::Directory { .. } | Snapshot::Symlink { .. } => {}
                _ => {}
            }
        }
        Ok(Some(candidate_folders(candidates)))
    }

    /// A skill Wenlan took in leaves Wenlan and every tool it delivered to.
    /// A tool copy the person changed stays and is named in `kept`.
    /// `Ok(None)`: Wenlan did not take in a skill by this name.
    pub(crate) fn remove_adopted_skill(
        &self,
        name: &str,
        include_shared: bool,
        expected_folders: Option<&[String]>,
    ) -> Result<Option<SkillRemoveResponse>> {
        self.remove_adopted_skill_checked(name, include_shared, expected_folders, None)
    }

    pub(crate) fn remove_obsolete_builtin(
        &self,
        registry_root: &Path,
        name: &str,
        version: &str,
    ) -> Result<Option<SkillRemoveResponse>> {
        self.remove_adopted_skill_checked(name, false, Some(&[]), Some((registry_root, version)))
    }

    fn remove_adopted_skill_checked(
        &self,
        name: &str,
        include_shared: bool,
        expected_folders: Option<&[String]>,
        obsolete: Option<(&Path, &str)>,
    ) -> Result<Option<SkillRemoveResponse>> {
        if !is_skill_name(name) || !self.data.try_exists()? {
            return Ok(None);
        }
        let _lock = self.lock()?;
        rulesync_registry::check_skill_format(&self.data)?;
        let Some(mut manifest) = self.load()?.filter(|manifest| manifest.adopted) else {
            return Ok(None);
        };
        if !manifest
            .master
            .skills
            .iter()
            .any(|skill| skill.name == name)
        {
            return Ok(None);
        }
        for skill in manifest
            .master
            .skills
            .iter()
            .filter(|skill| skill.name == name)
        {
            validate_adopted_skill_locations(skill)?;
        }
        let home = self.home_files()?;
        if let Some((registry_root, version)) = obsolete {
            if self
                .obsolete_builtin_version_locked(registry_root, &manifest, name)?
                .as_deref()
                != Some(version)
            {
                return refuse(format!(
                    "{name} changed since the preview. Refresh and try again."
                ));
            }
        } else {
            self.recover(&home, &mut manifest)?;
        }
        let skills: Vec<AdoptedSkill> = manifest
            .master
            .skills
            .iter()
            .filter(|skill| skill.name == name)
            .cloned()
            .collect();
        let mut folders: BTreeMap<PathBuf, &str> = BTreeMap::new();
        for skill in &skills {
            for (tool, places) in &skill.locations {
                for folder in places {
                    folders.insert(folder.clone(), tool.as_str());
                }
            }
        }
        // A tool Wenlan delivered the skill to without naming the folder
        // among its locations: its receipts say so.
        for target in PERSONAL_TARGETS {
            for root in target.skill_roots() {
                let folder = Path::new(root).join(name);
                if !folders.contains_key(&folder)
                    && manifest.delivered.iter().any(|(path, delivery)| {
                        path.starts_with(&folder) && !is_rule(&delivery.kind)
                    })
                {
                    folders.insert(folder, target.id);
                }
            }
        }
        let id = new_id();
        let area = area(&id)?;
        let (mut copies, mut kept) = (Vec::new(), Vec::new());
        for (folder, tool) in &folders {
            let as_delivered = match home.read(folder, true) {
                Ok(Snapshot::Absent) => continue,
                Ok(Snapshot::Directory { .. }) => {
                    delivered_as_is(&home, folder, &manifest.delivered)?
                }
                // Not what Wenlan delivered there: it stays.
                Ok(_) => false,
                Err(error) => {
                    return Err(error).with_context(|| format!("Cannot read {}", folder.display()));
                }
            };
            if as_delivered {
                copies.push(SetAside {
                    tool: (*tool).to_owned(),
                    folder: folder.clone(),
                    location: self.home.join(folder),
                    aside: area.join(copies.len().to_string()),
                });
            } else {
                kept.push(Kept {
                    tool: (*tool).to_owned(),
                    folder: folder.clone(),
                });
            }
        }
        check_expected_folders(
            expected_folders,
            &copies
                .iter()
                .map(|copy| copy.location.clone())
                .collect::<Vec<_>>(),
            include_shared,
            name,
        )?;
        let paths: BTreeSet<PathBuf> = folders.keys().cloned().collect();
        let belongs = |path: &Path| paths.iter().any(|folder| path.starts_with(folder));
        let held = Held::Adopted {
            skills,
            delivered: manifest
                .delivered
                .iter()
                .filter(|(path, delivery)| belongs(path) && !is_rule(&delivery.kind))
                .map(|(path, delivery)| (path.clone(), delivery.clone()))
                .collect(),
            backup: manifest
                .backup
                .iter()
                .filter(|(path, _)| belongs(path))
                .map(|(path, snapshot)| (path.clone(), snapshot.clone()))
                .collect(),
            kept: kept.clone(),
            skill_share_undo: manifest.skill_share_undo.remove(name).map(Box::new),
            skill_found_in: manifest.skill_found_in.remove(name).unwrap_or_default(),
            skill_keep_only: manifest.skill_keep_only.remove(name),
            skill_share_reason: manifest.skill_share_reasons.remove(name),
        };
        let root = self.removed_root()?;
        open_area(&root, &area, name)?;
        let stored = match keep_held(&root, &area, &held) {
            Ok(stored) => stored,
            Err(error) => {
                let _ = root.remove_tree(&area, true);
                return refuse(format!(
                    "Wenlan cannot set {name} aside for Undo, so it won't remove it. {error:#}"
                ));
            }
        };
        let removed = Removed {
            id,
            name: name.to_owned(),
            at: now(),
            complete: Some(false),
            residual: false,
            held: stored,
            copies,
        };
        if let Err(error) = self.keep_removed(&root, &removed) {
            let _ = root.remove_tree(&area, true);
            return Err(error);
        }
        manifest.master.skills.retain(|skill| skill.name != name);
        remove_skill_paths(&mut manifest, &paths);
        // An update Wenlan made by itself cannot be undone once it is gone.
        manifest
            .flowed_skill_updates
            .retain(|flowed| flowed.name != name);
        let kept_folders: Vec<(PathBuf, _)> = kept
            .iter()
            .filter_map(|kept| {
                personal_target(&kept.tool).map(|target| (kept.folder.clone(), target.tool))
            })
            .collect();
        let saved =
            rulesync_registry::leave_kept_copies(&self.home, &self.data, name, &kept_folders)
                .and_then(|()| self.save(&manifest));
        if let Err(error) = saved {
            let folders: Vec<PathBuf> = kept.iter().map(|kept| kept.folder.clone()).collect();
            rulesync_registry::take_back_kept_copies(&self.data, &folders)?;
            self.discard(&root, &removed.id)?;
            return Err(error);
        }
        self.set_aside_all(&root, &home, &removed, &held)?;
        Ok(Some(SkillRemoveResponse {
            removed: name.to_owned(),
            undo_id: Some(removed.id),
            kept: tool_names(kept.iter().map(|kept| kept.tool.as_str())),
            folders: removed
                .copies
                .iter()
                .map(|copy| copy.location.display().to_string())
                .collect(),
        }))
    }

    /// A skill Wenlan installed or saved is being removed, and the person's
    /// tools may hold their own copy under its name. That copy stays where it
    /// is and no sync gives it to the other tools, or removing the skill would
    /// put it in every tool. Returns the tools that hold one. Called before
    /// the removal, so no sync in between shares the copy, and again once the
    /// tools' folders are as they were before Wenlan wrote in them.
    pub(super) fn leave_own_copies(&self, name: &str) -> Result<Vec<String>> {
        if !self.data.try_exists()? {
            return Ok(Vec::new());
        }
        let _lock = self.lock()?;
        let Some(mut manifest) = self.load()?.filter(|manifest| manifest.adopted) else {
            return Ok(Vec::new());
        };
        let home = self.home_files()?;
        let mut forgotten = false;
        for target in PERSONAL_TARGETS {
            for root in target.skill_roots() {
                let folder = Path::new(root).join(name);
                forgotten |=
                    super::share::forget_empty_skill_backups(&home, &mut manifest, &folder);
            }
        }
        if forgotten {
            self.save(&manifest)?;
        }
        let taken_in: BTreeSet<String> = manifest
            .master
            .skills
            .iter()
            .filter(|skill| skill.name == name)
            .flat_map(|skill| skill.locations.keys().cloned())
            .collect();
        let is_taken_in = manifest
            .master
            .skills
            .iter()
            .any(|skill| skill.name == name);
        let mut own = Vec::new();
        let mut not_held = Vec::new();
        for found in holders(&self.home_files()?, name) {
            match manifest.delivered.get(&found.folder).map(|at| &at.kind) {
                None => not_held.push((found.folder, found.target.tool)),
                Some(Kind::Skill | Kind::Directory) if is_taken_in => {}
                // Wenlan's own copy, or a team's.
                Some(_) => continue,
            }
            own.push(found.target.id);
        }
        rulesync_registry::leave_kept_copies(&self.home, &self.data, name, &not_held)?;
        let everywhere = self
            .share_targets(&manifest)
            .iter()
            .all(|target| taken_in.contains(target.id));
        if is_taken_in && !everywhere && manifest.skill_keep_only.insert(name.to_owned()) {
            self.save(&manifest)?;
        }
        Ok(tool_names(own))
    }

    /// After [`Self::leave_own_copies`] found no folder: a skill Wenlan also
    /// took in, whose folders are all gone, is no longer held either.
    pub(super) fn drop_taken_in_without_folders(&self, name: &str) -> Result<()> {
        self.remove_adopted_skill(name, false, Some(&[])).map(drop)
    }

    /// Undo of a removal: every folder back as it was, and a skill Wenlan
    /// had taken in is held again.
    pub(crate) fn undo_removed_skill(&self, id: &str) -> Result<SkillUpdateTaken> {
        let _lock = self.lock()?;
        let root = self.removed_root()?;
        let (_, records) = self.read_removed(&root)?;
        let oldest = now().saturating_sub(KEPT_FOR_SECS);
        let home = self.home_files()?;
        if let Some(removed) = records.removed.iter().find(|removed| {
            removed.id == id && removal_has_no_restorable_data(&home, &root, removed)
        }) {
            let name = removed.name.clone();
            let missing = removed
                .copies
                .first()
                .map(|copy| copy.location.display().to_string())
                .unwrap_or_else(|| name.clone());
            self.drop_removed(&root, id)?;
            return refuse(format!(
                "{name} can no longer be undone because its tool folder and recovery copy are missing at {missing}. Refresh the skills list."
            ));
        }
        let (undone, to, retained_residual, warning) = if let Some(removed) =
            records.removed.iter().find(|removed| {
                removed.id == id
                    && !removed.residual
                    && (removed.at >= oldest || !removal_has_terminal_layout(&home, &root, removed))
            }) {
            let (retained, warning) = self.undo_set_aside(&root, &home, removed)?;
            (
                line(removed, removed.complete != Some(true)),
                holder(&removed.held),
                retained,
                warning,
            )
        } else if let Some(removed) = records.copied.iter().find(|removed| {
            removed.id == id && (removed.at >= oldest || removed.complete == Some(false))
        }) {
            self.undo_copied(&home, &decode_copied(removed)?)?;
            (
                line(removed, removed.complete == Some(false)),
                holder(&removed.held),
                false,
                None,
            )
        } else if let Some(removed) = records
            .removed
            .iter()
            .find(|removed| removed.id == id && removed.residual)
        {
            let recovery = self.data.join(area(id)?);
            let prefix = "residual-";
            let missing: Vec<String> = removed
                .copies
                .iter()
                .filter(|copy| {
                    !matches!(
                        home.read(&copy.folder, true),
                        Ok(Snapshot::Directory { .. })
                    )
                })
                .map(|copy| copy.location.display().to_string())
                .collect();
            if !missing.is_empty() {
                return refuse(format!(
                    "The restored skill {} is still missing from {}. Restore that folder, then try Undo again.",
                    removed.name,
                    missing.join(", ")
                ));
            }
            let still_pending = root.children(&area(id)?)?.iter().any(|path| {
                path.file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with(prefix))
            });
            if !still_pending {
                let name = removed.name.clone();
                let to = holder(&removed.held);
                self.drop_removed(&root, id)?;
                return Ok(SkillUpdateTaken {
                    name,
                    to,
                    tools: Vec::new(),
                    waiting: Vec::new(),
                });
            }
            return refuse(format!(
                "The skill is restored, but a changed leftover is still pending recovery at {}. Save or move any files you need from that folder, then remove it to clear this pending item.",
                recovery.display()
            ));
        } else {
            return refuse(NOT_UNDOABLE.into());
        };
        if retained_residual {
            self.mark_removed_restored(&root, id)?;
        } else {
            self.drop_removed(&root, id)?;
        }
        if let Some(warning) = warning {
            return refuse(warning);
        }
        Ok(SkillUpdateTaken {
            name: undone.name,
            to,
            tools: undone.tools,
            waiting: Vec::new(),
        })
    }

    fn undo_set_aside(
        &self,
        root: &FileRoot,
        home: &FileRoot,
        removed: &SetAsideRemoval,
    ) -> Result<(bool, Option<String>)> {
        let mut back = Vec::new();
        let mut missing_folders = Vec::new();
        let mut retained = false;
        for copy in &removed.copies {
            let aside = match root.read(&copy.aside, true)? {
                Snapshot::Absent => false,
                Snapshot::Directory { .. } => true,
                _ => bail!("{} is not a folder", copy.aside.display()),
            };
            let there = match home.read(&copy.folder, true) {
                Ok(Snapshot::Absent) => false,
                Ok(_) => true,
                Err(error) => {
                    return Err(error).with_context(|| {
                        format!(
                            "Cannot check the tool folder {} before Undo",
                            copy.location.display()
                        )
                    });
                }
            };
            let artifacts = partial_recovery_artifacts(home, copy)?;
            match (aside, there) {
                (true, false) => {
                    let displaced = partial_recovery_path(copy);
                    if !artifacts.is_empty()
                        || (removed.complete != Some(true)
                            && matches!(
                                home.read(&displaced, true),
                                Ok(Snapshot::Directory { .. })
                            ))
                    {
                        back.push((copy, Some(true), None));
                    } else {
                        back.push((copy, Some(false), None));
                    }
                }
                (true, true) => {
                    let recovery_pending = has_partial_recovery_quarantine(home, copy)?
                        || has_partial_recovery_residual(root, copy)?;
                    if !recovery_pending
                        && (removed.complete == Some(true)
                            || !root.contains_unchanged_tree(&copy.aside, home, &copy.folder)?)
                    {
                        return refuse(format!(
                            "Something is already at {}. Move or rename that folder, then try Undo again.",
                            copy.location.display()
                        ));
                    }
                    back.push((copy, Some(true), None));
                }
                // An earlier Undo already restored the folder. If it left a
                // quarantine, keep that item visible and ask for a retry.
                (false, true) if artifacts.is_empty() => {
                    back.push((copy, None, None));
                }
                (false, true) => {
                    return refuse(format!(
                        "The recovery copy for {} is missing at {}, while the tool folder is already occupied. Move or rename {} and the interrupted folder at {}, then try Undo again.",
                        removed.name,
                        copy.location.display(),
                        copy.location.display(),
                        self.home.join(&artifacts[0]).display()
                    ));
                }
                (false, false) if artifacts.len() == 1 => {
                    let quarantine = artifacts[0].clone();
                    ensure!(
                        matches!(home.read(&quarantine, true)?, Snapshot::Directory { .. }),
                        "The recovery copy for {} is missing at {}; the remaining interrupted folder at {} is not a folder. Leave it in place and inspect it before retrying.",
                        removed.name,
                        copy.location.display(),
                        self.home.join(&quarantine).display()
                    );
                    back.push((copy, None, Some(quarantine)));
                }
                (false, false) if !artifacts.is_empty() => {
                    let paths = artifacts
                        .iter()
                        .map(|path| self.home.join(path).display().to_string())
                        .collect::<Vec<_>>()
                        .join(", ");
                    return refuse(format!(
                        "The recovery copy for {} is missing at {}, and multiple interrupted folders remain at {paths}. Move or combine those folders, then try Undo again.",
                        removed.name,
                        copy.location.display()
                    ));
                }
                (false, false) => {
                    missing_folders.push(copy.location.display().to_string());
                    back.push((copy, None, None));
                    retained = true;
                }
            }
        }
        let held = read_held(root, &area(&removed.id)?, &removed.held)?;
        let manifest = self.manifest_to_hold(&removed.name, &held)?;
        let mut warnings = Vec::new();
        if let Some(path) = missing_folders.first() {
            warnings.push(format!(
                "Recovery copy missing for {}. Tool folder: `{path}`. {} tool folder(s) could not be restored; restore the missing skill manually, then retry Undo to clear this item.",
                removed.name,
                missing_folders.len()
            ));
        }
        for (n, (copy, partial, quarantine)) in back.iter().enumerate() {
            if let Some(quarantine) = quarantine {
                ensure!(
                    matches!(home.read(&copy.folder, true)?, Snapshot::Absent),
                    "Something is already at {}. Move or rename that folder, then try Undo again.",
                    copy.location.display()
                );
                home.move_entry(quarantine, home, &copy.folder)
                    .with_context(|| {
                        format!(
                            "Cannot restore the interrupted files for {} from {}",
                            removed.name,
                            quarantine.display()
                        )
                    })?;
                retained = true;
                warnings.push(format!(
                    "Recovery copy missing for {}. Tool folder: `{}`. Partial files restored there; inspect it, then try Undo again.",
                    removed.name,
                    copy.location.display()
                ));
                continue;
            }
            let Some(partial) = partial else {
                continue;
            };
            let restored = if *partial {
                bring_back_partial(home, root, copy)
            } else {
                bring_back(home, root, copy)
            };
            if let Err(error) = restored {
                for (copy, partial, quarantine) in back[..n].iter().rev() {
                    if quarantine.is_some() || partial.is_none() {
                        continue;
                    }
                    let again = set_aside(home, root, copy);
                    if let Err(again) = again {
                        tracing::warn!(error = %format!("{again:#}"), "An undone skill folder stays back");
                    }
                }
                return Err(error);
            }
        }
        for (copy, partial, quarantine) in &back {
            if partial == &Some(true) && quarantine.is_none() {
                retained |= finish_partial_recovery(home, root, copy)?;
                let area = area(&removed.id)?;
                let prefix = format!(
                    "residual-{}-",
                    copy.aside.file_name().unwrap_or_default().to_string_lossy()
                );
                retained |= root.children(&area)?.iter().any(|path| {
                    path.file_name()
                        .is_some_and(|name| name.to_string_lossy().starts_with(&prefix))
                });
            }
        }
        self.hold_again(manifest, &held)?;
        // Undoing the skill's own removal first may have put it back in
        // Wenlan's hands; its folder is then Wenlan's to keep current.
        let held_again = self.load()?.is_some_and(|manifest| {
            let mut skills = manifest.master.skills.iter();
            skills.any(|skill| skill.name == removed.name)
        });
        if matches!(held, Held::Local { left_out: true, .. }) && !held_again {
            let folders: Vec<_> = removed
                .copies
                .iter()
                .filter_map(|copy| {
                    personal_target(&copy.tool).map(|target| (copy.folder.clone(), target.tool))
                })
                .collect();
            rulesync_registry::leave_kept_copies(&self.home, &self.data, &removed.name, &folders)?;
        }
        let warning = if warnings.is_empty() {
            None
        } else {
            Some(warnings.join("\n"))
        };
        Ok((retained, warning))
    }

    fn undo_copied(&self, home: &FileRoot, removed: &CopiedRemoval) -> Result<()> {
        for copy in &removed.copies {
            check_place(home, copy)?;
        }
        let manifest = self.manifest_to_hold(&removed.name, &removed.held)?;
        for copy in &removed.copies {
            put_back(home, copy)?;
        }
        self.hold_again(manifest, &removed.held)
    }
}

/// Deletes every set-aside folder no record points to: a removal past its
/// time, undone, or refused. One that won't go is tried again next time.
fn sweep(root: &FileRoot, records: &Records) {
    let mut live: BTreeSet<PathBuf> = records
        .removed
        .iter()
        .filter_map(|removed| area(&removed.id).ok())
        .collect();
    let mut all_invalid_areas_named = true;
    for invalid in &records.invalid {
        all_invalid_areas_named &= collect_invalid_areas(invalid, &mut live);
    }
    if !all_invalid_areas_named {
        tracing::warn!(
            count = records.invalid.len(),
            "Malformed removed skill record has no safe recovery-area id; recovery folders are not swept"
        );
        return;
    }
    if !records.invalid.is_empty() {
        tracing::warn!(
            count = records.invalid.len(),
            "Malformed removed skill records are isolated; only their named recovery folders are preserved"
        );
    }
    let folders = match root.children(Path::new(AREA)) {
        Ok(folders) => folders,
        Err(error) => {
            tracing::warn!(%error, "Removed skills folder unreadable");
            return;
        }
    };
    for folder in folders.difference(&live) {
        if let Err(error) = root.remove_tree(folder, true) {
            tracing::warn!(%error, folder = %folder.display(), "A removed skill stays until next time");
        }
    }
}

fn collect_invalid_areas(value: &serde_json::Value, live: &mut BTreeSet<PathBuf>) -> bool {
    collect_invalid_areas_from(value, live, false)
}

fn collect_invalid_areas_from(
    value: &serde_json::Value,
    live: &mut BTreeSet<PathBuf>,
    known_area: bool,
) -> bool {
    match value {
        serde_json::Value::Object(fields) => {
            let mut has_area = known_area;
            if let Some(id) = fields.get("id").and_then(serde_json::Value::as_str) {
                if let Ok(area) = area(id) {
                    live.insert(area);
                    has_area = true;
                }
            }
            if let Some(aside) = fields
                .get("aside")
                .and_then(serde_json::Value::as_str)
                .map(Path::new)
            {
                let mut parts = aside.components();
                let root = parts.next();
                let key = parts.next();
                let index = parts.next();
                if matches!(root, Some(Component::Normal(part)) if part == AREA)
                    && matches!(index, Some(Component::Normal(part)) if part.to_string_lossy().bytes().all(|byte| byte.is_ascii_digit()))
                    && parts.next().is_none()
                {
                    if let Some(Component::Normal(key)) = key {
                        let id = format!("{ID}{}", key.to_string_lossy());
                        if let Ok(area) = area(&id) {
                            live.insert(area);
                            has_area = true;
                        }
                    }
                }
            }
            let mut complete = true;
            let mut had_children = false;
            for key in ["removed", "copied", "copies", "invalid"] {
                if let Some(child) = fields.get(key) {
                    had_children = true;
                    complete &= collect_invalid_areas_from(child, live, has_area);
                }
            }
            has_area || (had_children && complete)
        }
        serde_json::Value::Array(values) => {
            if values.is_empty() {
                return known_area;
            }
            let mut complete = true;
            for child in values {
                complete &= collect_invalid_areas_from(child, live, known_area);
            }
            complete
        }
        _ => known_area,
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::{fs, os::unix::fs::PermissionsExt as _};

    use super::*;
    use crate::rulesync_routes::{review_list::local_queue, tests::Fixture};

    const MUSE: &str = ".config/muse/skills/forget";
    const SKILL: &str = "---\nname: forget\ndescription: Forget a memory\n---\nSay which one.\n";

    fn skill(f: &Fixture, folder: &str) {
        fs::create_dir_all(f.setup.home.join(folder).join("scripts")).unwrap();
        f.write(&format!("{folder}/SKILL.md"), SKILL);
        f.write(&format!("{folder}/scripts/run.sh"), "#!/bin/sh\necho hi\n");
        fs::set_permissions(
            f.setup.home.join(folder).join("scripts/run.sh"),
            fs::Permissions::from_mode(0o755),
        )
        .unwrap();
    }

    /// More than the old limits: over 100 files, over 5 MiB in all, files
    /// over 1 MiB and a program.
    fn large(f: &Fixture, folder: &str) {
        skill(f, folder);
        fs::create_dir_all(f.setup.home.join(folder).join("notes")).unwrap();
        for n in 0..120 {
            f.write(&format!("{folder}/notes/{n}.md"), &format!("note {n}\n"));
        }
        for n in 0..4 {
            let bytes: Vec<u8> = (0..1536 * 1024)
                .map(|at| ((at * 7 + n) % 251) as u8)
                .collect();
            fs::write(
                f.setup.home.join(folder).join(format!("data-{n}.bin")),
                bytes,
            )
            .unwrap();
        }
    }

    /// [`large`] with a link inside. Wenlan does not take in a skill with
    /// one, so only a tool's own skill has it.
    fn large_with_a_link(f: &Fixture, folder: &str) {
        large(f, folder);
        std::os::unix::fs::symlink("SKILL.md", f.setup.home.join(folder).join("README.md"))
            .unwrap();
    }

    fn remove(f: &Fixture, tool: Option<&str>) -> Result<Option<SkillRemoveResponse>> {
        let folders = f
            .setup
            .preview_remove_skill(&f.setup.data.join("registry"), "forget", tool)?
            .unwrap_or_default();
        let shared = folders.iter().any(|folder| {
            Path::new(folder)
                .parent()
                .is_some_and(|parent| parent.ends_with(Path::new(AGENT_SKILLS_DIR)))
        });
        f.setup.remove_local_skill(
            &f.setup.data.join("registry"),
            "forget",
            tool,
            shared,
            Some(&folders),
        )
    }

    #[test]
    fn ux_skill_42_missing_expected_folders_tells_the_person_how_to_retry() {
        let f = Fixture::plain();
        skill(&f, MUSE);
        let before = f.entries("");
        let words = refused(f.setup.remove_local_skill(
            &f.setup.data.join("registry"),
            "forget",
            None,
            false,
            None,
        ));
        assert!(
            words.contains("Open forget to check its folders"),
            "{words}"
        );
        assert!(words.contains("wenlan skills remove forget"), "{words}");
        assert_eq!(f.entries(""), before);
        assert!(f.setup.removed_lines().unwrap().is_empty());
    }

    #[test]
    fn ux_skill_42_recorded_location_is_display_only() {
        let f = Fixture::plain();
        skill(&f, MUSE);
        let removed = remove(&f, None).unwrap().unwrap();
        let id = removed.undo_id.unwrap();
        let outside = f.setup.data.parent().unwrap().join("outside");
        let record_path = f.setup.data.join(RECORD);
        let mut record: serde_json::Value =
            serde_json::from_slice(&fs::read(&record_path).unwrap()).unwrap();
        record["removed"][0]["copies"][0]["location"] =
            outside.join("SKILL.md").display().to_string().into();
        fs::write(&record_path, serde_json::to_vec(&record).unwrap()).unwrap();

        let lines = f.setup.removed_lines().unwrap();
        assert_eq!(lines.len(), 1);
        assert_eq!(
            lines[0].folders,
            vec![f.setup.home.join(MUSE).display().to_string()]
        );
        f.setup.undo_removed_skill(&id).unwrap();
        assert!(f.setup.home.join(MUSE).is_dir());
        assert!(!outside.exists());
    }

    #[test]
    fn ux_skill_42_skill_names_cannot_be_paths_or_hidden_names() {
        fn snapshot(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
            fn walk(root: &Path, at: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
                let mut entries: Vec<_> = fs::read_dir(at)
                    .unwrap()
                    .map(|entry| entry.unwrap())
                    .collect();
                entries.sort_by_key(|entry| entry.file_name());
                for entry in entries {
                    let path = entry.path();
                    let relative = path.strip_prefix(root).unwrap().to_path_buf();
                    let kind = entry.file_type().unwrap();
                    if kind.is_dir() {
                        out.insert(relative, b"directory".to_vec());
                        walk(root, &path, out);
                    } else if kind.is_file() {
                        out.insert(relative, fs::read(path).unwrap());
                    } else if kind.is_symlink() {
                        out.insert(
                            relative,
                            fs::read_link(path)
                                .unwrap()
                                .display()
                                .to_string()
                                .into_bytes(),
                        );
                    }
                }
            }
            let mut out = BTreeMap::new();
            if root.exists() {
                walk(root, root, &mut out);
            }
            out
        }

        let f = Fixture::plain();
        let before = f.entries("");
        let before_data = snapshot(&f.setup.data);
        for name in ["", ".", "..", "../x", "a/b", "/abs", "a\\b", ".hidden"] {
            assert!(
                f.setup
                    .remove_local_skill(&f.setup.data.join("registry"), name, None, false, None)
                    .unwrap()
                    .is_none(),
                "accepted {name:?}"
            );
            assert!(f
                .setup
                .remove_adopted_skill(name, false, None)
                .unwrap()
                .is_none());
        }
        assert_eq!(f.entries(""), before, "invalid names changed fake trees");
        assert_eq!(
            snapshot(&f.setup.data),
            before_data,
            "invalid names changed data"
        );
    }

    #[test]
    fn ux_skill_42_codex_shared_root_requires_opt_in_and_undo_restores_each_folder() {
        let f = Fixture::plain();
        let folders = [".agents/skills/forget", ".codex/skills/forget"];
        for folder in folders {
            skill(&f, folder);
        }
        let before: Vec<_> = folders.iter().map(|folder| f.entries(folder)).collect();
        let refusal = f.setup.remove_local_skill(
            &f.setup.data.join("registry"),
            "forget",
            Some("codexcli"),
            false,
            None,
        );
        assert!(refused(refusal).contains("shared skills folder"));
        for folder in folders {
            assert_eq!(
                f.entries(folder),
                before[if folder.starts_with(".agents") { 0 } else { 1 }]
            );
        }
        assert!(refused(f.setup.remove_local_skill(
            &f.setup.data.join("registry"),
            "forget",
            Some("codexcli"),
            true,
            Some(&[]),
        ))
        .contains("changed since you checked"));

        let expected: Vec<String> = folders
            .iter()
            .map(|folder| f.setup.home.join(folder).display().to_string())
            .collect();
        let removed = f
            .setup
            .remove_local_skill(
                &f.setup.data.join("registry"),
                "forget",
                Some("codexcli"),
                true,
                Some(&expected),
            )
            .unwrap()
            .unwrap();
        assert_eq!(removed.folders.len(), 2);
        for folder in folders {
            assert!(!f.setup.home.join(folder).exists());
        }
        let area = area(removed.undo_id.as_deref().unwrap()).unwrap();
        assert!(!f
            .setup
            .data
            .join(AREA)
            .join(area.file_name().unwrap())
            .join("SKILL.md")
            .exists());
        f.setup
            .undo_removed_skill(removed.undo_id.as_deref().unwrap())
            .unwrap();
        for (folder, expected) in folders.iter().zip(before) {
            assert_eq!(f.entries(folder), expected);
        }
    }

    #[test]
    fn ux_skill_42_codex_only_removal_leaves_another_shared_skill_untouched() {
        let f = Fixture::plain();
        skill(&f, ".codex/skills/forget");
        skill(&f, ".agents/skills/other");
        let other_before = f.entries(".agents/skills/other");

        let removed = remove(&f, Some("codexcli"))
            .unwrap()
            .expect("Codex skill removed");
        assert_eq!(removed.folders.len(), 1);
        assert!(removed.folders[0].ends_with("/.codex/skills/forget"));
        assert_eq!(f.entries(".agents/skills/other"), other_before);

        f.setup
            .undo_removed_skill(removed.undo_id.as_deref().unwrap())
            .unwrap();
        assert_eq!(f.entries(".agents/skills/other"), other_before);
    }

    #[test]
    fn ux_skill_42_unlisted_set_aside_copy_survives_expiry() {
        let f = Fixture::plain();
        skill(&f, MUSE);
        remove(&f, None).unwrap().unwrap();
        let copy = set_aside(&f)[0].join("0/SKILL.md");
        let record = f.setup.data.join(RECORD);
        let mut json: serde_json::Value =
            serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
        json["removed"][0]["copies"] = serde_json::json!([]);
        fs::write(&record, serde_json::to_vec(&json).unwrap()).unwrap();
        age(&f, 30);
        f.setup.removed_lines().unwrap();
        assert!(copy.is_file());
        assert!(record.is_file());
    }

    #[test]
    fn ux_skill_42_tampered_record_is_isolated_from_valid_removals() {
        for (field, value) in [
            ("folder", "../outside"),
            ("folder", "../../outside"),
            ("folder", "/outside"),
            ("folder", ".claude/skills/forget"),
            ("aside", "../../outside"),
            ("id", "removed:../../outside"),
        ] {
            let f = Fixture::plain();
            skill(&f, MUSE);
            skill(&f, ".codex/skills/forget");
            let invalid_id = remove(&f, Some("codexcli"))
                .unwrap()
                .unwrap()
                .undo_id
                .unwrap();
            let valid_id = remove(&f, None).unwrap().unwrap().undo_id.unwrap();
            let record_path = f.setup.data.join(RECORD);
            let mut record: serde_json::Value =
                serde_json::from_slice(&fs::read(&record_path).unwrap()).unwrap();
            if field == "id" {
                record["removed"][0][field] = value.into();
            } else {
                record["removed"][0]["copies"][0][field] = value.into();
            }
            let invalid_entry = record["removed"][0].clone();
            fs::write(&record_path, serde_json::to_vec(&record).unwrap()).unwrap();
            let orphan = f.setup.data.join(AREA).join("unowned-scratch");
            fs::create_dir_all(&orphan).unwrap();
            fs::write(orphan.join("keep-unless-swept"), "scratch\n").unwrap();
            let aside = f
                .setup
                .data
                .join(AREA)
                .join(area(&invalid_id).unwrap().file_name().unwrap());
            let lines = f.setup.removed_lines().unwrap();
            assert_eq!(lines.len(), 1, "{field}={value}");
            assert_eq!(lines[0].id, valid_id);

            f.setup.undo_removed_skill(&valid_id).unwrap();
            assert!(!orphan.exists(), "unreferenced recovery area was not swept");
            skill(&f, ".claude/skills/forget");
            let next = remove(&f, Some("claudecode")).unwrap().unwrap();
            assert!(next.undo_id.is_some(), "valid removal blocked by {field}");

            let rewritten: serde_json::Value =
                serde_json::from_slice(&fs::read(&record_path).unwrap()).unwrap();
            assert_eq!(rewritten["invalid"], serde_json::json!([invalid_entry]));
            assert!(
                aside.is_dir(),
                "invalid recovery area was swept: {field}={value}"
            );
        }
    }

    #[test]
    fn ux_skill_42_unattributed_invalid_records_disable_recovery_sweep() {
        for malformed_top_level in [false, true] {
            let f = Fixture::plain();
            skill(&f, MUSE);
            let removed = remove(&f, None).unwrap().unwrap();
            let recovery = f
                .setup
                .data
                .join(area(removed.undo_id.as_deref().unwrap()).unwrap());
            let record_path = f.setup.data.join(RECORD);
            let mut record: serde_json::Value =
                serde_json::from_slice(&fs::read(&record_path).unwrap()).unwrap();
            if malformed_top_level {
                record["removed"] = serde_json::json!({"unrecognized": true});
            } else {
                record["removed"][0]["id"] = "removed:../../outside".into();
                record["removed"][0]["copies"][0]["aside"] = "../../outside".into();
            }
            fs::write(&record_path, serde_json::to_vec(&record).unwrap()).unwrap();
            let orphan = f.setup.data.join(AREA).join("unattributed-orphan");
            fs::create_dir_all(&orphan).unwrap();
            fs::write(orphan.join("keep"), "keep\n").unwrap();

            skill(&f, ".claude/skills/other");
            let folders = f
                .setup
                .preview_remove_skill(&f.setup.data.join("registry"), "other", None)
                .unwrap()
                .unwrap();
            f.setup
                .remove_local_skill(
                    &f.setup.data.join("registry"),
                    "other",
                    None,
                    false,
                    Some(&folders),
                )
                .unwrap()
                .unwrap();

            assert!(recovery.is_dir(), "unattributed record area was swept");
            assert!(
                orphan.is_dir(),
                "unattributed invalid data must fail closed"
            );
        }
    }

    fn refused(result: Result<Option<SkillRemoveResponse>>) -> String {
        let error = result.unwrap_err();
        assert!(error.downcast_ref::<RemoveRefused>().is_some(), "{error:#}");
        error.to_string()
    }

    /// The removals' own folders in Wenlan's area.
    fn set_aside(f: &Fixture) -> Vec<PathBuf> {
        match fs::read_dir(f.setup.data.join(AREA)) {
            Ok(entries) => {
                let mut found: Vec<_> = entries.map(|entry| entry.unwrap().path()).collect();
                found.sort();
                found
            }
            Err(_) => Vec::new(),
        }
    }

    fn mode(path: &Path) -> u32 {
        fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777
    }

    /// Dates every removal `days` back.
    fn age(f: &Fixture, days: u64) {
        let path = f.setup.data.join(RECORD);
        let mut records: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        for list in ["removed", "copied"] {
            let list = records
                .get_mut(list)
                .and_then(serde_json::Value::as_array_mut);
            for removed in list.into_iter().flatten() {
                removed["at"] = (now() - days * 24 * 60 * 60).into();
            }
        }
        fs::write(&path, serde_json::to_vec(&records).unwrap()).unwrap();
    }

    struct Hooked;

    impl Hooked {
        fn cross_device() -> Self {
            hooks::CROSS_DEVICE.set(true);
            Self
        }

        fn stop_at(n: usize) -> Self {
            hooks::STOP_AT.set(Some(n));
            Self
        }

        fn fail_mark_complete() -> Self {
            hooks::FAIL_MARK_COMPLETE.set(true);
            Self
        }

        fn fail_mark_complete_sync() -> Self {
            hooks::FAIL_MARK_COMPLETE_SYNC.set(true);
            hooks::COLLIDE_AFTER_ROLLBACK_FAILURE.set(true);
            Self
        }
    }

    impl Drop for Hooked {
        fn drop(&mut self) {
            hooks::CROSS_DEVICE.set(false);
            hooks::STOP_AT.set(None);
            hooks::FAIL_MARK_COMPLETE.set(false);
            hooks::FAIL_MARK_COMPLETE_SYNC.set(false);
            hooks::COLLIDE_AFTER_ROLLBACK_FAILURE.set(false);
        }
    }

    #[test]
    fn ux_skill_42_a_muse_code_skill_is_removed_and_undo_brings_it_back_exactly() {
        let f = Fixture::plain();
        skill(&f, MUSE);
        fs::set_permissions(
            f.setup.home.join(MUSE).join("scripts"),
            fs::Permissions::from_mode(0o750),
        )
        .unwrap();
        let before = f.entries(MUSE);

        let removed = remove(&f, None).unwrap().expect("removed");
        assert_eq!(removed.removed, "forget");
        assert!(removed.kept.is_empty());
        let id = removed.undo_id.expect("undo id");
        assert!(id.starts_with("removed:skill:"), "{id}");
        assert!(!f.setup.home.join(MUSE).exists());
        let lines = f.setup.removed_lines().unwrap();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].id, id);
        assert_eq!(lines[0].name, "forget");
        assert_eq!(lines[0].tools, ["Muse Code"]);
        assert_eq!(
            mode(&f.setup.data.join(RECORD)) & 0o077,
            0,
            "the record is private"
        );
        let record = fs::read_to_string(f.setup.data.join(RECORD)).unwrap();
        assert!(record.contains("\"format\":2"), "{record}");
        assert!(
            !record.contains("echo hi"),
            "no bytes in the record: {record}"
        );

        let taken = f.setup.undo_removed_skill(&id).unwrap();
        assert_eq!(taken.name, "forget");
        assert_eq!(taken.to, "Muse Code");
        assert_eq!(taken.tools, ["Muse Code"]);
        assert_eq!(f.entries(MUSE), before);
        assert!(f.setup.removed_lines().unwrap().is_empty());
        assert!(!f.setup.data.join(RECORD).exists());
        assert!(set_aside(&f).is_empty());
        assert!(refused(f.setup.undo_removed_skill(&id).map(|_| None)).contains(NOT_UNDOABLE));
    }

    #[test]
    fn ux_skill_42_a_large_skill_is_set_aside_and_undo_brings_it_back_exactly() {
        let f = Fixture::plain();
        large_with_a_link(&f, MUSE);
        let before = f.entries(MUSE);
        assert!(before.len() > 100);
        let total: usize = before.values().map(|(_, bytes, _)| bytes.len()).sum();
        assert!(total > 5 * 1024 * 1024);

        let removed = remove(&f, None).unwrap().expect("removed");
        assert!(!f.setup.home.join(MUSE).exists());
        let [area] = &set_aside(&f)[..] else {
            panic!("{:?}", set_aside(&f));
        };
        assert_eq!(
            mode(&f.setup.data.join(AREA)) & 0o077,
            0,
            "the area is private"
        );
        assert_eq!(mode(area) & 0o077, 0, "the removal's folder is private");
        assert_eq!(
            fs::read_to_string(area.join("0/SKILL.md")).unwrap(),
            SKILL,
            "set aside unchanged"
        );
        assert_eq!(mode(&area.join("0/scripts/run.sh")), 0o755);
        assert_eq!(
            fs::read_link(area.join("0/README.md")).unwrap(),
            Path::new("SKILL.md")
        );

        f.setup
            .undo_removed_skill(&removed.undo_id.unwrap())
            .unwrap();
        assert_eq!(f.entries(MUSE), before);
        assert!(set_aside(&f).is_empty());
    }

    #[test]
    fn ux_skill_42_a_name_in_two_tools_needs_the_tool() {
        let f = Fixture::plain();
        skill(&f, MUSE);
        skill(&f, ".claude/skills/forget");
        let before = f.entries("");

        let words = refused(remove(&f, None));
        assert_eq!(
            words,
            "forget is in Claude Code and Muse Code. Say which one to remove."
        );
        assert_eq!(f.entries(""), before);
        assert!(f.setup.removed_lines().unwrap().is_empty());

        let removed = remove(&f, Some("musecode")).unwrap().expect("removed");
        assert!(!f.setup.home.join(MUSE).exists());
        assert!(f
            .setup
            .home
            .join(".claude/skills/forget/SKILL.md")
            .is_file());
        assert_eq!(f.setup.removed_lines().unwrap()[0].tools, ["Muse Code"]);
        f.setup
            .undo_removed_skill(&removed.undo_id.unwrap())
            .unwrap();
        assert_eq!(f.entries(""), before);
        // A tool that does not have it: nothing to remove there.
        assert!(remove(&f, Some("Cursor")).unwrap().is_none());
        assert!(refused(remove(&f, Some("notepad"))).contains("notepad"));
    }

    #[test]
    fn ux_skill_42_a_linked_skill_folder_is_refused_and_left_alone() {
        let f = Fixture::plain();
        let elsewhere = f.setup.home.join("elsewhere/forget");
        fs::create_dir_all(&elsewhere).unwrap();
        fs::write(elsewhere.join("SKILL.md"), SKILL).unwrap();
        fs::create_dir_all(f.setup.home.join(".config/muse/skills")).unwrap();
        std::os::unix::fs::symlink(&elsewhere, f.setup.home.join(MUSE)).unwrap();
        let before = f.entries("");

        let words = refused(remove(&f, None));
        assert!(words.contains("is a link to another folder"), "{words}");
        assert!(words.contains(&f.setup.home.join(MUSE).display().to_string()));
        assert_eq!(f.entries(""), before);
        assert!(!f.setup.data.join(RECORD).exists());
        assert!(set_aside(&f).is_empty());
    }

    #[test]
    fn ux_skill_42_a_link_inside_is_removed_as_a_link_and_undo_restores_it() {
        let f = Fixture::plain();
        skill(&f, MUSE);
        let outside = f.setup.home.join("notes.md");
        fs::write(&outside, "keep me\n").unwrap();
        std::os::unix::fs::symlink(&outside, f.setup.home.join(MUSE).join("notes.md")).unwrap();
        std::os::unix::fs::symlink(
            f.setup.home.join(".config"),
            f.setup.home.join(MUSE).join("config"),
        )
        .unwrap();
        let before = f.entries(MUSE);

        let removed = remove(&f, None).unwrap().expect("removed");
        assert!(!f.setup.home.join(MUSE).exists());
        assert_eq!(fs::read_to_string(&outside).unwrap(), "keep me\n");
        assert!(f.setup.home.join(".config/muse/skills").is_dir());

        f.setup
            .undo_removed_skill(&removed.undo_id.unwrap())
            .unwrap();
        assert_eq!(f.entries(MUSE), before);
        assert_eq!(
            fs::read_link(f.setup.home.join(MUSE).join("notes.md")).unwrap(),
            outside
        );
    }

    #[test]
    fn ux_skill_42_nothing_is_removed_when_the_undo_record_cannot_be_kept() {
        let f = Fixture::plain();
        skill(&f, MUSE);
        fs::create_dir(f.setup.data.join(RECORD)).unwrap();
        let before = f.entries("");
        assert!(remove(&f, None).is_err());
        assert_eq!(f.entries(""), before);
        assert!(set_aside(&f).is_empty());
    }

    #[test]
    fn ux_skill_42_nothing_is_removed_when_wenlan_cannot_set_it_aside() {
        let f = Fixture::plain();
        skill(&f, MUSE);
        fs::write(f.setup.data.join(AREA), "not a folder").unwrap();
        let before = f.entries("");
        let words = refused(remove(&f, None));
        assert!(
            words.starts_with("Wenlan cannot set forget aside for Undo, so it won't remove it."),
            "{words}"
        );
        assert_eq!(f.entries(""), before);
        assert!(!f.setup.data.join(RECORD).exists());
    }

    #[test]
    fn ux_skill_42_across_volumes_it_is_copied_checked_and_then_deleted() {
        let f = Fixture::plain();
        large_with_a_link(&f, MUSE);
        fs::set_permissions(
            f.setup.home.join(MUSE).join("scripts"),
            fs::Permissions::from_mode(0o750),
        )
        .unwrap();
        let before = f.entries(MUSE);
        let _hooked = Hooked::cross_device();

        let removed = remove(&f, None).unwrap().expect("removed");
        assert!(!f.setup.home.join(MUSE).exists());
        let [area] = &set_aside(&f)[..] else {
            panic!("{:?}", set_aside(&f));
        };
        let names: Vec<_> = fs::read_dir(area)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, ["0"], "no partial copy is left");
        assert_eq!(mode(&area.join("0/scripts")), 0o750);

        f.setup
            .undo_removed_skill(&removed.undo_id.unwrap())
            .unwrap();
        assert_eq!(f.entries(MUSE), before);
        assert!(set_aside(&f).is_empty());
    }

    #[test]
    fn ux_skill_42_across_volumes_a_folder_that_cannot_be_deleted_is_put_back() {
        let f = Fixture::plain();
        skill(&f, MUSE);
        // Deleted in name order: `SKILL.md` goes, then the read-only `a/`
        // stops the deletion, and `SKILL.md` comes back from the copy.
        fs::create_dir(f.setup.home.join(MUSE).join("a")).unwrap();
        f.write(&format!("{MUSE}/a/x.md"), "inside\n");
        let locked = f.setup.home.join(MUSE).join("a");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o500)).unwrap();
        let before = f.entries(MUSE);
        let _hooked = Hooked::cross_device();

        let words = format!("{:#}", remove(&f, None).unwrap_err());
        let after = f.entries(MUSE);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(words.contains("review list"), "{words}");
        assert_eq!(after, before);
        assert_eq!(f.setup.removed_lines().unwrap().len(), 1);
        assert_eq!(set_aside(&f).len(), 1);
    }

    #[test]
    fn ux_skill_42_a_partial_delete_restores_only_matching_leftovers() {
        let f = Fixture::plain();
        skill(&f, MUSE);
        f.write(&format!("{MUSE}/z.md"), "recorded\n");
        let before = f.entries(MUSE);
        let _cross_device = Hooked::cross_device();
        let changed = f.setup.home.join(MUSE).join("z.md");
        crate::rulesync_apply::inject_remove_tree_failure_after(0, move || {
            fs::write(changed, "unrecorded\n").unwrap();
        });

        let words = format!("{:#}", remove(&f, None).unwrap_err());
        assert!(words.contains("review list"), "{words}");
        assert_eq!(
            fs::read(f.setup.home.join(MUSE).join("z.md")).unwrap(),
            b"unrecorded\n"
        );
        let [set_aside_area] = &set_aside(&f)[..] else {
            panic!("the only complete copy must survive: {:?}", set_aside(&f));
        };
        assert_eq!(
            fs::read(set_aside_area.join("0/z.md")).unwrap(),
            b"recorded\n"
        );
        let changed_and_backup = f.entries("");
        let id_before_repair: serde_json::Value =
            serde_json::from_slice(&fs::read(f.setup.data.join(RECORD)).unwrap()).unwrap();
        let id_before_repair = id_before_repair["removed"][0]["id"].as_str().unwrap();
        let undo_error = format!(
            "{:#}",
            f.setup.undo_removed_skill(id_before_repair).unwrap_err()
        );
        assert!(
            undo_error.contains("Something is already at"),
            "{undo_error}"
        );
        assert_eq!(f.entries(""), changed_and_backup, "Undo kept both versions");
        assert_eq!(f.setup.removed_lines().unwrap().len(), 1);
        age(&f, 30);
        assert_eq!(
            f.setup.removed_lines().unwrap().len(),
            1,
            "unfinished recovery never expires"
        );
        let record_path = f.setup.data.join(RECORD);
        let mut legacy: serde_json::Value =
            serde_json::from_slice(&fs::read(&record_path).unwrap()).unwrap();
        legacy["removed"][0]
            .as_object_mut()
            .unwrap()
            .remove("complete");
        fs::write(&record_path, serde_json::to_vec(&legacy).unwrap()).unwrap();
        assert_eq!(
            f.setup.removed_lines().unwrap().len(),
            1,
            "ambiguous legacy recovery stays available"
        );
        let record: serde_json::Value =
            serde_json::from_slice(&fs::read(&record_path).unwrap()).unwrap();
        let id = record["removed"][0]["id"].as_str().unwrap().to_owned();
        let copy: SetAside =
            serde_json::from_value(record["removed"][0]["copies"][0].clone()).unwrap();
        let residual = partial_recovery_path(&copy);
        fs::rename(f.setup.home.join(MUSE), f.setup.home.join(&residual)).unwrap();
        let root = f.setup.removed_root().unwrap();
        let home = f.setup.home_files().unwrap();
        root.copy_tree(&copy.aside, &home, &copy.folder).unwrap();
        let twin = residual.with_extension("recovery-live");
        fs::create_dir_all(f.setup.home.join(&twin)).unwrap();
        fs::write(f.setup.home.join(&twin).join("z.md"), "recorded\n").unwrap();
        let recovery_area = f.setup.data.join(area(&id).unwrap());
        let stale_stage = recovery_area.join("residual-0-0.incoming");
        fs::create_dir_all(&stale_stage).unwrap();
        fs::write(stale_stage.join("partial"), "interrupted copy\n").unwrap();
        let partial_destination = recovery_area.join("residual-0-0");
        fs::create_dir_all(&partial_destination).unwrap();
        fs::write(partial_destination.join("z.md"), "unrecorded\n").unwrap();
        f.setup.undo_removed_skill(&id).unwrap();
        assert_eq!(f.entries(MUSE), before);
        let pending = f.setup.removed_lines().unwrap();
        assert_eq!(pending.len(), 1);
        assert!(pending[0].recovery_pending);
        assert!(!f.setup.home.join(&residual).exists());
        assert!(!f.setup.home.join(&twin).exists());
        let retained: serde_json::Value =
            serde_json::from_slice(&fs::read(&record_path).unwrap()).unwrap();
        assert_eq!(retained["removed"][0]["residual"], true);
        let pending_message = format!("{:#}", f.setup.undo_removed_skill(&id).unwrap_err());
        assert!(
            pending_message.contains("pending recovery"),
            "{pending_message}"
        );
        assert!(pending_message.contains(&recovery_area.display().to_string()));
        for entry in fs::read_dir(&recovery_area).unwrap().filter_map(Result::ok) {
            if entry.file_name().to_string_lossy().starts_with("residual-") {
                fs::remove_dir_all(entry.path()).unwrap();
            }
        }
        f.setup.undo_removed_skill(&id).unwrap();
        assert!(f.setup.removed_lines().unwrap().is_empty());
    }

    #[test]
    fn ux_skill_42_recovery_cleanup_does_not_delete_a_write_to_the_old_path() {
        let f = Fixture::plain();
        let copy = SetAside {
            tool: "musecode".into(),
            folder: PathBuf::from(MUSE),
            location: f.setup.home.join(MUSE),
            aside: PathBuf::from("skills-removed/test/0"),
        };
        let home = f.setup.home_files().unwrap();
        let root = f.setup.removed_root().unwrap();
        let old = partial_recovery_path(&copy);
        open_area(&root, copy.aside.parent().unwrap(), "forget").unwrap();
        fs::create_dir_all(f.setup.home.join(&old)).unwrap();
        fs::write(f.setup.home.join(&old).join("same.md"), "same\n").unwrap();
        home.copy_tree(&old, &root, &copy.aside).unwrap();
        let raced = f.setup.home.join(&old).join("late-write.md");
        crate::rulesync_apply::inject_after_contains_unchanged(move || {
            fs::create_dir_all(raced.parent().unwrap()).unwrap();
            fs::write(raced, "keep this\n").unwrap();
        });

        finish_partial_recovery(&home, &root, &copy).unwrap();

        assert_eq!(
            fs::read(f.setup.home.join(&old).join("late-write.md")).unwrap(),
            b"keep this\n"
        );
    }

    #[test]
    fn ux_skill_42_recovery_cleanup_retries_after_quarantine_rename_sync_failure() {
        let f = Fixture::plain();
        let copy = SetAside {
            tool: "musecode".into(),
            folder: PathBuf::from(MUSE),
            location: f.setup.home.join(MUSE),
            aside: PathBuf::from("skills-removed/test/0"),
        };
        let home = f.setup.home_files().unwrap();
        let root = f.setup.removed_root().unwrap();
        let old = partial_recovery_path(&copy);
        open_area(&root, copy.aside.parent().unwrap(), "forget").unwrap();
        fs::create_dir_all(f.setup.home.join(&old)).unwrap();
        fs::write(f.setup.home.join(&old).join("same.md"), "same\n").unwrap();
        home.copy_tree(&old, &root, &copy.aside).unwrap();
        crate::rulesync_apply::inject_move_directory_sync_failures(1);

        assert!(finish_partial_recovery(&home, &root, &copy).is_err());
        assert!(matches!(home.read(&old, true).unwrap(), Snapshot::Absent));
        assert!(has_partial_recovery_quarantine(&home, &copy).unwrap());

        assert!(!finish_partial_recovery(&home, &root, &copy).unwrap());
        assert!(!has_partial_recovery_quarantine(&home, &copy).unwrap());
    }

    #[test]
    fn ux_skill_42_a_changed_partial_folder_mode_is_preserved_for_undo() {
        let f = Fixture::plain();
        skill(&f, MUSE);
        let _cross_device = Hooked::cross_device();
        let folder = f.setup.home.join(MUSE);
        let original_mode = mode(&folder);
        let changed = folder.clone();
        crate::rulesync_apply::inject_remove_tree_failure_after(0, move || {
            fs::set_permissions(&changed, fs::Permissions::from_mode(0o500)).unwrap();
        });

        let words = format!("{:#}", remove(&f, None).unwrap_err());
        assert!(words.contains("review list"), "{words}");
        assert_eq!(mode(&folder), 0o500);
        assert_eq!(set_aside(&f).len(), 1);
        assert_eq!(f.setup.removed_lines().unwrap().len(), 1);
        fs::set_permissions(&folder, fs::Permissions::from_mode(original_mode)).unwrap();
        let record: serde_json::Value =
            serde_json::from_slice(&fs::read(f.setup.data.join(RECORD)).unwrap()).unwrap();
        let copy: SetAside =
            serde_json::from_value(record["removed"][0]["copies"][0].clone()).unwrap();
        let residual = partial_recovery_path(&copy);
        f.setup
            .undo_removed_skill(record["removed"][0]["id"].as_str().unwrap())
            .unwrap();
        assert!(f.setup.home.join(MUSE).exists());
        assert!(f.setup.removed_lines().unwrap().is_empty());
        assert!(!f.setup.home.join(residual).exists());
        assert!(f.setup.removed_lines().unwrap().is_empty());
    }

    #[test]
    fn ux_skill_42_a_rename_followed_by_sync_failure_rolls_back() {
        let f = Fixture::plain();
        skill(&f, MUSE);
        let before = f.entries(MUSE);
        crate::rulesync_apply::inject_next_directory_sync_failure();

        let words = refused(remove(&f, None));
        assert!(words.contains("left everything as it was"), "{words}");
        assert_eq!(f.entries(MUSE), before);
        assert!(set_aside(&f).is_empty());
        assert!(f.setup.removed_lines().unwrap().is_empty());
    }

    #[test]
    fn ux_skill_42_a_completion_record_failure_rolls_back_the_removal() {
        let f = Fixture::plain();
        skill(&f, MUSE);
        let before = f.entries(MUSE);
        let _hooked = Hooked::fail_mark_complete();

        let words = refused(remove(&f, None));
        assert!(words.contains("put everything back"), "{words}");
        assert_eq!(f.entries(MUSE), before);
        assert!(f.setup.removed_lines().unwrap().is_empty());
        assert!(set_aside(&f).is_empty());
    }

    #[test]
    fn ux_skill_42_failed_rollback_sync_keeps_the_incomplete_record() {
        let f = Fixture::plain();
        skill(&f, MUSE);
        let before = f.entries(MUSE);
        crate::rulesync_apply::inject_move_directory_sync_failures(2);

        let words = format!("{:#}", remove(&f, None).unwrap_err());
        assert!(words.contains("review list"), "{words}");
        assert_eq!(f.entries(MUSE), before);
        assert_eq!(f.setup.removed_lines().unwrap().len(), 1);
        assert_eq!(set_aside(&f).len(), 1, "the incomplete record area stays");
    }

    #[test]
    fn ux_skill_42_completion_sync_and_rollback_failure_keep_mixed_layout_past_expiry() {
        let f = Fixture::plain();
        skill(&f, MUSE);
        let _hooked = Hooked::fail_mark_complete_sync();

        let words = format!("{:#}", remove(&f, None).unwrap_err());
        assert!(
            words.contains("recovery record stays for a retry"),
            "{words}"
        );
        assert_eq!(f.setup.removed_lines().unwrap().len(), 1);
        assert!(f.setup.home.join(MUSE).join("external-change").is_file());
        let [area] = &set_aside(&f)[..] else {
            panic!("the set-aside copy stays: {:?}", set_aside(&f));
        };
        assert!(area.join("0/SKILL.md").is_file());
        let record: serde_json::Value =
            serde_json::from_slice(&fs::read(f.setup.data.join(RECORD)).unwrap()).unwrap();
        assert_eq!(record["removed"][0]["complete"], false);
        age(&f, 30);

        let lines = f.setup.removed_lines().unwrap();
        assert_eq!(lines.len(), 1, "the mixed layout needs recovery");
        assert_eq!(set_aside(&f).len(), 1);
    }

    #[test]
    fn ux_skill_42_across_volumes_a_copy_that_fails_changes_nothing() {
        let f = Fixture::plain();
        skill(&f, MUSE);
        let secret = f.setup.home.join(MUSE).join("scripts/run.sh");
        let before = f.entries(MUSE);
        fs::set_permissions(&secret, fs::Permissions::from_mode(0o000)).unwrap();
        let _hooked = Hooked::cross_device();

        let words = refused(remove(&f, None));
        fs::set_permissions(&secret, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(words.contains("left everything as it was"), "{words}");
        assert_eq!(f.entries(MUSE), before);
        assert!(f.setup.removed_lines().unwrap().is_empty());
        assert!(set_aside(&f).is_empty());
    }

    #[test]
    fn ux_skill_42_undo_is_refused_when_something_took_the_place() {
        let f = Fixture::plain();
        skill(&f, MUSE);
        let removed = remove(&f, None).unwrap().expect("removed");
        fs::create_dir_all(f.setup.home.join(MUSE)).unwrap();
        f.write(
            &format!("{MUSE}/SKILL.md"),
            "---\nname: forget\n---\nNew.\n",
        );
        let before = f.entries("");

        let id = removed.undo_id.unwrap();
        let words = refused(f.setup.undo_removed_skill(&id).map(|_| None));
        assert_eq!(
            words,
            format!(
                "Something is already at {}. Move or rename that folder, then try Undo again.",
                f.setup.home.join(MUSE).display()
            )
        );
        assert_eq!(f.entries(""), before);
        assert_eq!(f.setup.removed_lines().unwrap().len(), 1);
        let [area] = &set_aside(&f)[..] else {
            panic!("{:?}", set_aside(&f));
        };
        assert_eq!(
            fs::read_to_string(area.join("0/SKILL.md")).unwrap(),
            SKILL,
            "the set-aside folder stays"
        );
    }

    #[test]
    fn ux_skill_42_an_expired_removal_with_a_missing_setaside_copy_expires() {
        let f = Fixture::plain();
        skill(&f, MUSE);
        skill(&f, ".config/muse/skills/other");
        remove(&f, None).unwrap().expect("removed");
        f.setup
            .remove_local_skill(
                &f.setup.data.join("registry"),
                "other",
                None,
                false,
                Some(
                    &f.setup
                        .preview_remove_skill(&f.setup.data.join("registry"), "other", None)
                        .unwrap()
                        .unwrap(),
                ),
            )
            .unwrap()
            .expect("removed");
        let areas = set_aside(&f);
        assert_eq!(areas.len(), 2);
        // One set-aside folder is already gone: the other still goes.
        fs::remove_dir_all(areas[1].join("0")).unwrap();

        age(&f, 13);
        assert_eq!(
            f.setup.removed_lines().unwrap().len(),
            1,
            "the empty recovery entry is removed immediately"
        );
        assert_eq!(
            set_aside(&f).len(),
            1,
            "only the complete recovery area remains before expiry"
        );
        age(&f, 15);
        assert!(f.setup.removed_lines().unwrap().is_empty());
        assert!(set_aside(&f).is_empty());
        assert!(!f.setup.data.join(RECORD).exists());
    }

    #[test]
    fn ux_skill_42_a_finished_removal_expires_after_fourteen_days() {
        for unmarked in [false, true] {
            let f = Fixture::plain();
            skill(&f, MUSE);
            remove(&f, None).unwrap().expect("removed");
            let path = f.setup.data.join(RECORD);
            if unmarked {
                let mut record: serde_json::Value =
                    serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
                record["removed"][0]
                    .as_object_mut()
                    .unwrap()
                    .remove("complete");
                fs::write(&path, serde_json::to_vec(&record).unwrap()).unwrap();
            }
            age(&f, 13);
            assert_eq!(
                f.setup.removed_lines().unwrap().len(),
                1,
                "kept for 14 days"
            );
            assert_eq!(set_aside(&f).len(), 1);
            age(&f, 30);

            assert!(
                f.setup.removed_lines().unwrap().is_empty(),
                "unmarked={unmarked}"
            );
            assert!(set_aside(&f).is_empty(), "unmarked={unmarked}");
            assert!(!path.exists(), "unmarked={unmarked}");
        }
    }

    #[test]
    fn ux_skill_42_an_empty_record_is_dropped_before_expiry() {
        let f = Fixture::plain();
        skill(&f, MUSE);
        let removed = remove(&f, None).unwrap().expect("removed");
        let recovery_path = f
            .setup
            .data
            .join(area(removed.undo_id.as_deref().unwrap()).unwrap());
        let recovery = set_aside(&f).pop().unwrap();
        fs::remove_dir_all(recovery.join("0")).unwrap();
        age(&f, 1);

        assert!(f.setup.removed_lines().unwrap().is_empty());
        assert!(!f.setup.data.join(RECORD).exists());
        assert!(!recovery_path.exists());
    }

    #[test]
    fn ux_skill_42_undo_race_with_no_remaining_bytes_names_the_skill_and_missing_folder() {
        let f = Fixture::plain();
        skill(&f, MUSE);
        let removed = remove(&f, None).unwrap().expect("removed");
        let id = removed.undo_id.unwrap();
        let area = area(&id).unwrap();
        fs::remove_dir_all(f.setup.data.join(&area).join("0")).unwrap();

        let words = refused(f.setup.undo_removed_skill(&id).map(|_| None));
        assert!(words.contains("forget can no longer be undone"), "{words}");
        assert!(
            words.contains(&f.setup.home.join(MUSE).display().to_string()),
            "{words}"
        );
        assert!(!f.setup.data.join(RECORD).exists());
        assert!(!f.setup.data.join(area).exists());
    }

    #[test]
    fn ux_skill_42_undo_restores_a_lone_quarantine_and_reports_the_missing_folder() {
        let f = Fixture::plain();
        skill(&f, MUSE);
        let removed = remove(&f, None).unwrap().expect("removed");
        let id = removed.undo_id.unwrap();
        let record: serde_json::Value =
            serde_json::from_slice(&fs::read(f.setup.data.join(RECORD)).unwrap()).unwrap();
        let copy: SetAside =
            serde_json::from_value(record["removed"][0]["copies"][0].clone()).unwrap();
        let recovery = f.setup.data.join(area(&id).unwrap());
        fs::remove_dir_all(recovery.join("0")).unwrap();
        let quarantine = partial_recovery_quarantine(&copy);
        fs::create_dir_all(f.setup.home.join(&quarantine)).unwrap();
        fs::write(
            f.setup.home.join(&quarantine).join("remaining.md"),
            "only remaining bytes\n",
        )
        .unwrap();

        let words = refused(f.setup.undo_removed_skill(&id).map(|_| None));
        assert!(
            words.contains("Recovery copy missing for forget"),
            "{words}"
        );
        assert!(
            words.contains(&f.setup.home.join(MUSE).display().to_string()),
            "{words}"
        );
        assert_eq!(
            fs::read(f.setup.home.join(MUSE).join("remaining.md")).unwrap(),
            b"only remaining bytes\n"
        );
        let lines = f.setup.removed_lines().unwrap();
        assert_eq!(lines.len(), 1);
        assert!(lines[0].recovery_pending);
    }

    #[test]
    fn ux_skill_42_undo_restores_remaining_tools_when_one_folder_copy_is_missing() {
        let f = adopted();
        let removed = remove_adopted(&f, "forget").unwrap().expect("removed");
        let id = removed.undo_id.unwrap();
        let record: serde_json::Value =
            serde_json::from_slice(&fs::read(f.setup.data.join(RECORD)).unwrap()).unwrap();
        let copies: Vec<SetAside> =
            serde_json::from_value(record["removed"][0]["copies"].clone()).unwrap();
        assert_eq!(copies.len(), 2);
        let missing = &copies[0];
        let restored = &copies[1];
        fs::remove_dir_all(f.setup.data.join(&missing.aside)).unwrap();

        let words = refused(f.setup.undo_removed_skill(&id).map(|_| None));
        assert!(
            words.contains("Recovery copy missing for forget"),
            "{words}"
        );
        assert!(
            words.contains(&f.setup.home.join(&missing.folder).display().to_string()),
            "{words}"
        );
        assert!(!f.setup.home.join(&missing.folder).exists());
        assert_eq!(
            fs::read_to_string(f.setup.home.join(&restored.folder).join("SKILL.md")).unwrap(),
            SKILL
        );
        assert!(f.setup.adopted_skill_names().unwrap().contains("forget"));
        assert_eq!(f.setup.removed_lines().unwrap().len(), 1);

        let retry = refused(f.setup.undo_removed_skill(&id).map(|_| None));
        assert!(retry.contains("still missing from"), "{retry}");
        assert!(
            retry.contains(&f.setup.home.join(&missing.folder).display().to_string()),
            "{retry}"
        );
        assert_eq!(f.setup.removed_lines().unwrap().len(), 1);

        // The folder this Undo could not bring back is Wenlan's own
        // unfinished work: a sync puts it back from what Wenlan holds, and
        // never calls it removed by the person (UX-SKILL-46).
        assert!(f
            .setup
            .unfinished_removal_folders()
            .unwrap()
            .contains(&missing.folder));
        f.sync_with("");
        assert_eq!(
            fs::read_to_string(f.setup.home.join(&missing.folder).join("SKILL.md")).unwrap(),
            SKILL
        );
        assert!(
            crate::rulesync_registry::removed_by_hand_folders(&f.setup.data)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn ux_skill_42_absent_copies_with_a_recovery_quarantine_stay_recoverable() {
        let f = Fixture::plain();
        skill(&f, MUSE);
        let removed = remove(&f, None).unwrap().expect("removed");
        let id = removed.undo_id.unwrap();
        let record: serde_json::Value =
            serde_json::from_slice(&fs::read(f.setup.data.join(RECORD)).unwrap()).unwrap();
        let copy: SetAside =
            serde_json::from_value(record["removed"][0]["copies"][0].clone()).unwrap();
        let recovery = f.setup.data.join(area(&id).unwrap());
        fs::remove_dir_all(recovery.join("0")).unwrap();
        let quarantine = partial_recovery_quarantine(&copy);
        fs::create_dir_all(f.setup.home.join(&quarantine)).unwrap();
        fs::write(f.setup.home.join(&quarantine).join("held.txt"), "keep\n").unwrap();
        age(&f, 15);

        let lines = f.setup.removed_lines().unwrap();
        assert_eq!(lines.len(), 1);
        assert!(lines[0].recovery_pending);
        assert!(f.setup.data.join(RECORD).is_file());
        assert!(recovery.is_dir());
        assert!(f.setup.home.join(quarantine).is_dir());
    }

    #[test]
    fn ux_skill_42_absent_tool_copies_do_not_expire_while_held_bytes_remain() {
        let f = adopted();
        let removed = remove_adopted(&f, "forget").unwrap().expect("removed");
        let id = removed.undo_id.unwrap();
        let recovery = f.setup.data.join(area(&id).unwrap());
        let record: serde_json::Value =
            serde_json::from_slice(&fs::read(f.setup.data.join(RECORD)).unwrap()).unwrap();
        let copies: Vec<SetAside> =
            serde_json::from_value(record["removed"][0]["copies"].clone()).unwrap();
        assert!(!copies.is_empty());
        for copy in copies {
            fs::remove_dir_all(f.setup.data.join(copy.aside)).unwrap();
        }
        let held = recovery.join(HELD);
        assert!(fs::read_dir(&held).unwrap().next().is_some());
        age(&f, 15);

        let lines = f.setup.removed_lines().unwrap();
        assert_eq!(lines.len(), 1);
        assert!(lines[0].recovery_pending);
        assert!(recovery.is_dir());
        assert!(fs::read_dir(&held).unwrap().next().is_some());

        let words = refused(f.setup.undo_removed_skill(&id).map(|_| None));
        assert!(
            words.contains("Recovery copy missing for forget"),
            "{words}"
        );
        assert!(f.setup.adopted_skill_names().unwrap().contains("forget"));
        assert!(fs::read_dir(&held).unwrap().next().is_some());
        assert_eq!(f.setup.removed_lines().unwrap().len(), 1);
    }

    #[test]
    fn ux_skill_42_a_completed_adopted_removal_with_no_tool_copies_expires() {
        let f = adopted();
        for tool in [".claude", ".agents"] {
            f.write(
                &format!("{tool}/skills/forget/SKILL.md"),
                "---\nname: forget\n---\nChanged locally.\n",
            );
        }
        let removed = remove_adopted(&f, "forget").unwrap().expect("removed");
        let id = removed.undo_id.unwrap();
        let mut record: serde_json::Value =
            serde_json::from_slice(&fs::read(f.setup.data.join(RECORD)).unwrap()).unwrap();
        assert!(record["removed"][0]["copies"]
            .as_array()
            .unwrap()
            .is_empty());
        record["removed"][0]["complete"] = true.into();
        fs::write(
            f.setup.data.join(RECORD),
            serde_json::to_vec(&record).unwrap(),
        )
        .unwrap();

        age(&f, 15);
        assert!(f.setup.removed_lines().unwrap().is_empty(), "{id}");
        assert!(set_aside(&f).is_empty());
    }

    #[test]
    fn ux_skill_42_a_removal_an_earlier_wenlan_copied_still_undoes() {
        let f = Fixture::plain();
        skill(&f, MUSE);
        let before = f.entries(MUSE);
        let home = f.setup.home_files().unwrap();
        let entries = walk(&home, Path::new(MUSE))
            .unwrap()
            .into_iter()
            .map(|(path, snapshot)| {
                let snapshot =
                    map_snapshot(&snapshot, &mut |bytes: &Vec<u8>| Ok(B64(bytes.clone())));
                (path, snapshot.unwrap())
            })
            .collect();
        let id = format!("{ID}{}-abcdef012345", now());
        let removed: CopiedRemoval<B64> = Removed {
            id: id.clone(),
            name: "forget".into(),
            at: now().saturating_sub(15 * 24 * 60 * 60),
            complete: Some(false),
            residual: false,
            held: Held::Local {
                tool: "musecode".into(),
                left_out: false,
            },
            copies: vec![Copy {
                tool: "musecode".into(),
                folder: MUSE.into(),
                location: f.setup.home.join(MUSE),
                entries,
            }],
        };
        let record = serde_json::json!({ "format": COPIED_FORMAT, "removed": [removed] });
        let path = f.setup.data.join(RECORD);
        fs::write(&path, serde_json::to_vec(&record).unwrap()).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        fs::remove_dir_all(f.setup.home.join(MUSE)).unwrap();
        assert_eq!(f.setup.removed_lines().unwrap()[0].tools, ["Muse Code"]);

        let taken = f.setup.undo_removed_skill(&id).unwrap();
        assert_eq!(taken.to, "Muse Code");
        assert_eq!(f.entries(MUSE), before);
        assert!(!path.exists());
    }

    #[tokio::test]
    async fn ux_skill_42_an_ai_tool_cannot_undo_a_removal() {
        let mut headers = axum::http::HeaderMap::new();
        headers.insert("x-agent-name", "claude-code".parse().unwrap());
        let state = std::sync::Arc::new(tokio::sync::RwLock::new(
            crate::state::ServerState::default(),
        ));
        let refused = super::super::skill_update::undo(
            axum::extract::State(state),
            headers,
            axum::Json(wenlan_types::rulesync::DismissSkillUpdate {
                id: format!("{ID}1-abc"),
            }),
        )
        .await
        .unwrap_err();
        assert!(
            matches!(refused, crate::error::ServerError::ValidationError(_)),
            "{refused:?}"
        );
    }

    #[test]
    fn ux_skill_42_removed_lines_are_listed_for_the_person_only() {
        let mut queue = wenlan_types::rulesync::RulesReviewList {
            removed: vec![SkillRemovedLine {
                id: format!("{ID}1-abc"),
                name: "forget".into(),
                tools: vec!["Muse Code".into()],
                folders: vec!["~/.config/muse/skills/forget".into()],
                at: 1,
                recovery_pending: false,
                by_hand: false,
            }],
            ..Default::default()
        };
        let listed = serde_json::to_value(&queue).unwrap();
        assert_eq!(listed["removed"][0]["id"], format!("{ID}1-abc"));
        assert_eq!(listed["removed"][0]["tools"][0], "Muse Code");
        super::super::review_list::for_an_ai_tool(&mut queue);
        let listed = serde_json::to_value(&queue).unwrap();
        assert!(listed.get("removed").is_none(), "{listed}");
    }

    // A skill Wenlan took in from two tools.
    fn adopted_with(fill: impl Fn(&Fixture, &str)) -> Fixture {
        let f = Fixture::new();
        for tool in [".claude", ".agents"] {
            fill(&f, &format!("{tool}/skills/forget"));
        }
        f.adopt_from_plan();
        assert!(f.setup.adopted_skill_names().unwrap().contains("forget"));
        f
    }

    fn adopted() -> Fixture {
        adopted_with(|f, folder| {
            fs::create_dir_all(f.setup.home.join(folder)).unwrap();
            f.write(&format!("{folder}/SKILL.md"), SKILL);
        })
    }

    #[test]
    fn obsolete_builtin_removal_rechecks_record_and_live_folders() {
        let f = Fixture::new();
        fs::create_dir_all(f.setup.home.join(".claude")).unwrap();
        f.adopt_from_plan();
        f.write(
            ".claude/settings.json",
            r#"{"enabledPlugins":{"wenlan@7xuanlu-wenlan":true}}"#,
        );
        let old = AdoptedSkill {
            name: "brief".into(),
            shared: false,
            targets: BTreeSet::from(["claudecode".into()]),
            locations: BTreeMap::from([(
                "claudecode".into(),
                BTreeSet::from([PathBuf::from(".claude/skills/brief")]),
            )]),
            files: BTreeMap::from([(
                PathBuf::from("SKILL.md"),
                include_bytes!("../../../../plugin/skills/brief/SKILL.md").to_vec(),
            )]),
            upstream: None,
        };
        let mut manifest = f.setup.load().unwrap().unwrap();
        manifest.master.skills = vec![old.clone()];
        f.setup.save(&manifest).unwrap();
        let registry = f.setup.data.join("registry");
        let version = f
            .setup
            .preview_obsolete_builtin(&registry, "brief")
            .unwrap()
            .unwrap();

        manifest
            .extension_paths
            .insert(PathBuf::from(".claude/pending"));
        f.setup.save(&manifest).unwrap();
        assert!(f
            .setup
            .preview_obsolete_builtin(&registry, "brief")
            .unwrap()
            .is_none());
        assert!(f
            .setup
            .remove_obsolete_builtin(&registry, "brief", &version)
            .is_err());
        assert!(f
            .setup
            .load()
            .unwrap()
            .unwrap()
            .extension_paths
            .contains(Path::new(".claude/pending")));
        manifest.extension_paths.clear();
        f.setup.save(&manifest).unwrap();

        manifest.master.skills[0]
            .files
            .get_mut(Path::new("SKILL.md"))
            .unwrap()
            .extend_from_slice(b"\nPersonal replacement\n");
        f.setup.save(&manifest).unwrap();
        assert!(f
            .setup
            .remove_obsolete_builtin(&registry, "brief", &version)
            .is_err());
        assert_eq!(
            f.setup.load().unwrap().unwrap().master.skills,
            manifest.master.skills
        );

        manifest.master.skills = vec![old.clone()];
        f.setup.save(&manifest).unwrap();
        fs::create_dir_all(f.setup.home.join(".claude/skills/brief")).unwrap();
        f.write(".claude/skills/brief/SKILL.md", "Personal replacement");
        assert!(f
            .setup
            .remove_obsolete_builtin(&registry, "brief", &version)
            .is_err());
        assert_eq!(
            f.text(".claude/skills/brief/SKILL.md"),
            "Personal replacement"
        );
        fs::rename(
            f.setup.home.join(".claude/skills/brief"),
            f.setup.home.join("preserved-personal-brief"),
        )
        .unwrap();

        manifest.master.skills.push(AdoptedSkill {
            files: BTreeMap::from([(PathBuf::from("SKILL.md"), b"Personal".to_vec())]),
            ..old
        });
        f.setup.save(&manifest).unwrap();
        assert!(f
            .setup
            .remove_obsolete_builtin(&registry, "brief", &version)
            .is_err());
        assert_eq!(f.setup.load().unwrap().unwrap().master.skills.len(), 2);
        manifest.master.skills.pop();
        f.setup.save(&manifest).unwrap();
        let removed = f
            .setup
            .remove_obsolete_builtin(&registry, "brief", &version)
            .unwrap()
            .unwrap();
        assert!(removed.folders.is_empty());
        assert!(f.setup.load().unwrap().unwrap().master.skills.is_empty());
        assert!(f.setup.home.join(".claude/settings.json").is_file());
        assert_eq!(
            f.text("preserved-personal-brief/SKILL.md"),
            "Personal replacement"
        );
    }

    fn remove_adopted(f: &Fixture, name: &str) -> Result<Option<SkillRemoveResponse>> {
        let folders = f
            .setup
            .preview_remove_skill(&f.setup.data.join("registry"), name, None)?
            .unwrap_or_default();
        let shared = folders.iter().any(|folder| {
            Path::new(folder)
                .parent()
                .is_some_and(|parent| parent.ends_with(Path::new(AGENT_SKILLS_DIR)))
        });
        f.setup.remove_adopted_skill(name, shared, Some(&folders))
    }

    #[test]
    fn ux_skill_45_removing_kept_skill_does_not_keep_a_new_same_named_skill() {
        use crate::rulesync_routes::tests::fixture_skill_renderer;

        let f = Fixture::new();
        fs::create_dir_all(f.setup.home.join(".claude/skills/forget")).unwrap();
        fs::create_dir_all(f.setup.home.join(".cursor/skills")).unwrap();
        f.write(".claude/skills/forget/SKILL.md", SKILL);
        f.adopt_from_plan();
        assert!(f.sync_with("").blocked.is_empty());
        f.setup
            .undo_one_skill_share("forget", &fixture_skill_renderer)
            .unwrap();
        assert!(f
            .setup
            .load()
            .unwrap()
            .unwrap()
            .skill_keep_only
            .contains("forget"));

        let removed = remove_adopted(&f, "forget").unwrap().unwrap();
        assert!(removed.kept.is_empty(), "{removed:?}");
        assert!(!f
            .setup
            .load()
            .unwrap()
            .unwrap()
            .skill_keep_only
            .contains("forget"));
        assert!(!f.setup.home.join(".claude/skills/forget").exists());

        fs::create_dir_all(f.setup.home.join(".claude/skills/forget")).unwrap();
        let replacement = "---\nname: forget\ndescription: A different skill\n---\nNew work.\n";
        f.write(".claude/skills/forget/SKILL.md", replacement);
        let synced = f.sync_with("");
        assert!(synced.blocked.is_empty(), "{synced:?}");
        let (shared, _) = crate::rulesync_registry::share_tool_skills(
            &f.setup,
            vec!["forget".into()],
            fixture_skill_renderer,
        );
        assert_eq!(shared.imported, ["forget"], "{shared:?}");
        assert_eq!(f.text(".agents/skills/forget/SKILL.md"), replacement);
    }

    #[test]
    fn ux_skill_45_undo_removed_kept_skill_restores_its_preference() {
        let f = Fixture::new();
        fs::create_dir_all(f.setup.home.join(".claude/skills/forget")).unwrap();
        f.write(".claude/skills/forget/SKILL.md", SKILL);
        f.adopt_from_plan();
        assert!(f.sync_with("").blocked.is_empty());
        f.setup
            .undo_one_skill_share(
                "forget",
                &crate::rulesync_routes::tests::fixture_skill_renderer,
            )
            .unwrap();
        let removed = remove_adopted(&f, "forget").unwrap().unwrap();
        assert!(!f
            .setup
            .load()
            .unwrap()
            .unwrap()
            .skill_keep_only
            .contains("forget"));

        f.setup
            .undo_removed_skill(removed.undo_id.as_deref().unwrap())
            .unwrap();
        let manifest = f.setup.load().unwrap().unwrap();
        assert!(manifest.skill_keep_only.contains("forget"));
        assert_eq!(f.text(".claude/skills/forget/SKILL.md"), SKILL);
    }

    #[test]
    fn ux_skill_42_auto_share_undo_survives_remove_refresh_and_undo() {
        let f = Fixture::new();
        for tool in [".codex", ".cursor"] {
            fs::create_dir_all(f.setup.home.join(tool)).unwrap();
        }
        fs::create_dir_all(f.setup.home.join(".claude/skills/forget")).unwrap();
        f.write(".claude/skills/forget/SKILL.md", SKILL);
        f.adopt_from_plan();
        assert!(f
            .setup
            .share_one_skill(
                "forget",
                &crate::rulesync_routes::tests::fixture_skill_renderer,
            )
            .unwrap());

        let removed = remove_adopted(&f, "forget").unwrap().unwrap();
        f.setup
            .prune_stale_skill_share_undo(&crate::rulesync_routes::tests::fixture_skill_renderer)
            .unwrap();
        let pruned = f.setup.load().unwrap().unwrap();
        assert!(!pruned.skill_share_undo.contains_key("forget"));

        f.setup
            .undo_removed_skill(removed.undo_id.as_deref().unwrap())
            .unwrap();
        assert_eq!(
            f.setup
                .undo_one_skill_share(
                    "forget",
                    &crate::rulesync_routes::tests::fixture_skill_renderer,
                )
                .unwrap(),
            "claudecode"
        );
        assert!(f
            .setup
            .home
            .join(".claude/skills/forget/SKILL.md")
            .is_file());
        assert!(!f.setup.home.join(".agents/skills/forget").exists());
        assert!(!f.setup.home.join(".cursor/skills/forget").exists());
    }

    #[test]
    fn ux_skill_42_adopted_preview_names_every_folder_and_shared_needs_opt_in() {
        let f = adopted();
        let folders = f
            .setup
            .preview_remove_skill(&f.setup.data.join("registry"), "forget", None)
            .unwrap()
            .unwrap();
        assert_eq!(folders.len(), 2);
        assert!(folders
            .iter()
            .any(|folder| folder.ends_with(".agents/skills/forget")));
        assert!(refused(
            f.setup
                .remove_adopted_skill("forget", false, Some(&folders))
        )
        .contains("shared skills folder"));
        let removed = f
            .setup
            .remove_adopted_skill("forget", true, Some(&folders))
            .unwrap()
            .unwrap();
        assert_eq!(removed.folders, folders);
        f.setup
            .undo_removed_skill(removed.undo_id.as_deref().unwrap())
            .unwrap();
        assert!(f.setup.adopted_skill_names().unwrap().contains("forget"));
    }

    fn held_skill(manifest: &super::super::Manifest) -> serde_json::Value {
        serde_json::to_value(
            manifest
                .master
                .skills
                .iter()
                .filter(|skill| skill.name == "forget")
                .collect::<Vec<_>>(),
        )
        .unwrap()
    }

    #[test]
    fn ux_skill_42_tampered_adopted_skill_location_is_refused_before_mutation() {
        let f = adopted();
        let mut manifest = f.setup.load().unwrap().unwrap();
        let skill = manifest
            .master
            .skills
            .iter_mut()
            .find(|skill| skill.name == "forget")
            .unwrap();
        skill.locations.insert(
            "claudecode".into(),
            BTreeSet::from([PathBuf::from(".claude/skills/other")]),
        );
        f.setup.save(&manifest).unwrap();

        let result = f.setup.remove_adopted_skill("forget", false, None);
        assert!(result.is_err(), "tampered manifest should be refused");
        assert!(f.setup.home.join(".claude/skills/forget").is_dir());
        assert!(f.setup.home.join(".agents/skills/forget").is_dir());
        assert!(f.setup.adopted_skill_names().unwrap().contains("forget"));
        assert!(f.setup.removed_lines().unwrap().is_empty());
        assert!(set_aside(&f).is_empty());
    }

    fn receipts(manifest: &super::super::Manifest) -> Vec<(PathBuf, Snapshot)> {
        manifest
            .delivered
            .iter()
            .filter(|(path, _)| path.to_string_lossy().contains("forget"))
            .map(|(path, delivery)| (path.clone(), delivery.delivered.clone()))
            .collect()
    }

    #[test]
    fn ux_skill_42_a_taken_in_skill_is_removed_and_undo_holds_it_again() {
        let f = adopted();
        let before = f.entries("");
        let held = f.setup.load().unwrap().unwrap();

        let removed = remove_adopted(&f, "forget").unwrap().expect("removed");
        assert!(removed.kept.is_empty(), "{removed:?}");
        assert!(!f.setup.home.join(".claude/skills/forget").exists());
        assert!(!f.setup.home.join(".agents/skills/forget").exists());
        assert!(!f.setup.adopted_skill_names().unwrap().contains("forget"));
        let lines = f.setup.removed_lines().unwrap();
        assert_eq!(lines[0].tools, ["Claude Code", "Codex"]);

        let taken = f
            .setup
            .undo_removed_skill(&removed.undo_id.unwrap())
            .unwrap();
        assert_eq!(taken.to, "Wenlan");
        assert_eq!(taken.tools, ["Claude Code", "Codex"]);
        assert_eq!(f.entries(""), before);
        let back = f.setup.load().unwrap().unwrap();
        assert_eq!(held_skill(&back), held_skill(&held));
        assert_eq!(receipts(&back), receipts(&held));
        assert!(f.setup.removed_lines().unwrap().is_empty());
        assert!(set_aside(&f).is_empty());
        // Who set it is known again too (UX-SKILL-28).
        assert_eq!(held.skill_found_in["forget"].len(), 2);
        assert_eq!(back.skill_found_in, held.skill_found_in);
    }

    #[test]
    fn ux_skill_42_a_large_taken_in_skill_is_set_aside_and_undo_holds_it_again() {
        let f = adopted_with(large);
        let before = f.entries("");
        assert!(before.len() > 200);
        let held = f.setup.load().unwrap().unwrap();

        let removed = remove_adopted(&f, "forget").unwrap().expect("removed");
        assert!(removed.kept.is_empty(), "{removed:?}");
        assert!(!f.setup.home.join(".claude/skills/forget").exists());
        assert!(!f.setup.home.join(".agents/skills/forget").exists());
        let [area] = &set_aside(&f)[..] else {
            panic!("{:?}", set_aside(&f));
        };
        assert!(area.join("0/SKILL.md").is_file());
        assert!(area.join("1/SKILL.md").is_file());
        assert!(
            area.join(HELD).is_dir(),
            "what Wenlan held is kept beside them"
        );
        let record = fs::metadata(f.setup.data.join(RECORD)).unwrap().len();
        assert!(
            record < 256 * 1024,
            "the record holds no skill bytes: {record}"
        );

        f.setup
            .undo_removed_skill(&removed.undo_id.unwrap())
            .unwrap();
        assert_eq!(f.entries(""), before);
        let back = f.setup.load().unwrap().unwrap();
        assert_eq!(held_skill(&back), held_skill(&held));
        assert_eq!(receipts(&back), receipts(&held));
        assert!(set_aside(&f).is_empty());
    }

    #[test]
    fn ux_skill_42_a_removal_that_stops_part_way_puts_everything_back() {
        let f = adopted();
        let before = f.entries("");
        let held = f.setup.load().unwrap().unwrap();
        let _hooked = Hooked::stop_at(1);

        let words = refused(remove_adopted(&f, "forget"));
        assert!(words.contains("left everything as it was"), "{words}");
        assert_eq!(f.entries(""), before);
        let back = f.setup.load().unwrap().unwrap();
        assert_eq!(held_skill(&back), held_skill(&held));
        assert_eq!(receipts(&back), receipts(&held));
        assert!(f.setup.removed_lines().unwrap().is_empty());
        assert!(set_aside(&f).is_empty());
    }

    #[test]
    fn ux_skill_42_a_changed_copy_is_kept_named_and_not_taken_in_again() {
        let f = adopted();
        let changed = "---\nname: forget\ndescription: Forget a memory\n---\nMy own words.\n";
        f.write(".claude/skills/forget/SKILL.md", changed);

        let removed = remove_adopted(&f, "forget").unwrap().expect("removed");
        assert_eq!(removed.kept, ["Claude Code"]);
        assert!(!f.setup.home.join(".agents/skills/forget").exists());
        assert_eq!(f.text(".claude/skills/forget/SKILL.md"), changed);
        assert_eq!(f.setup.removed_lines().unwrap()[0].tools, ["Codex"]);

        f.sync_with("");
        assert!(!f.setup.adopted_skill_names().unwrap().contains("forget"));
        let queue = local_queue(&f.setup).unwrap();
        assert!(
            !format!("{:?}", queue.items).contains("forget"),
            "{queue:?}"
        );
        assert_eq!(f.text(".claude/skills/forget/SKILL.md"), changed);
        assert!(!f.setup.home.join(".agents/skills/forget").exists());

        // Even a scan that cannot read what Wenlan holds, which asks about
        // every new folder, leaves the kept copy alone until it is edited.
        let tools = BTreeSet::from([
            wenlan_types::rulesync_skill::SavedSkillTool::ClaudeCode,
            wenlan_types::rulesync_skill::SavedSkillTool::Codex,
        ]);
        let ask = || {
            let _lock = f.setup.lock().unwrap();
            rulesync_registry::collect_tool_proposals_beside(
                &f.setup.home,
                &f.setup.data,
                &BTreeMap::new(),
                &BTreeSet::new(),
                &tools,
                &BTreeSet::new(),
                None,
                &rulesync_registry::TakenIn::default(),
            )
            .unwrap();
            rulesync_registry::pending_skill_reviews(
                &f.setup,
                &BTreeSet::from(["claudecode", "codexcli"]),
            )
            .unwrap()
        };
        assert!(ask().is_empty(), "{:?}", ask());
        f.write(".claude/skills/forget/SKILL.md", SKILL);
        assert_eq!(ask().len(), 1, "an edit asks again");
    }

    #[test]
    fn ux_skill_42_a_skill_wenlan_does_not_hold_is_not_an_adopted_removal() {
        let f = adopted();
        assert!(f
            .setup
            .remove_adopted_skill("other", false, None)
            .unwrap()
            .is_none());
        // The local path does not take a skill Wenlan holds from one tool.
        let words = refused(remove(&f, Some("claudecode")));
        assert!(
            words.contains("Wenlan keeps forget for every tool"),
            "{words}"
        );
    }
}
