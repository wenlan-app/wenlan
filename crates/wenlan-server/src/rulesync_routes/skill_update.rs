// SPDX-License-Identifier: Apache-2.0
//! Take an adopted skill's new version, on the person's yes to a plan they
//! were shown.
//!
//! A new release of an adopted skill is an item in To review. The person
//! asks for its plan (`POST /api/rules/setup/review/update-plan`): which
//! tools get the new version and which of the skill's files change. Their
//! yes names that plan (`POST /api/rules/setup/review/take-update`), and the
//! files written are the ones downloaded for it. Only the person does either
//! (UX-SKILL-13); an AI tool has no route to them.
//!
//! A new version Wenlan can download whole is taken without asking, on the
//! person's standing yes (UX-SKILL-43): `flow` takes it and keeps the files
//! it replaced, and the person can undo it
//! (`POST /api/rules/setup/review/undo-update`). A version that adds or
//! changes a file that can run, or holds a key, stays a question.
//!
//! The update is refused, and nothing is written, when a tool's copy was
//! edited since Wenlan last wrote it, when a file the new version adds is
//! already there, when a saved skill of this name is in use, or when the
//! new version cannot be downloaded whole.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    time::{Duration, Instant},
};

use anyhow::{bail, ensure, Context, Result};
use axum::{http::HeaderMap, Json};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use wenlan_core::{
    rulesync_personal::{describe_personal_file_change, fingerprint},
    rulesync_skill::SkillFiles,
    skill_registry::{self, Endpoints, ReqwestFetch, SkillFile},
};
use wenlan_types::rulesync::{
    AdoptedSkillUpdate, DismissSkillUpdate, SkillUpdateChange, SkillUpdateFile, SkillUpdatePlan,
    SkillUpdateStatus, SkillUpdateTaken, SkillUpdatedLine, SkillUpstream, TakeSkillUpdate,
    SYNC_COMMAND,
};

use super::{
    personal_target, render_personal_skills, require_personal_rules_writer, review_list,
    with_bytes, BatchMode, DeliveryWorktrees, FileRoot, Kind, Manifest, Pending, RenderSession,
    Setup, SkillPackages, Snapshot,
};
use crate::{error::ServerError, rulesync_apply::ApplyOutcome, rulesync_registry};

pub(super) const NOT_SHOWN: &str =
    "This update changed or has not been shown yet. Show it again before updating.";
const NO_LONGER_OFFERED: &str = "This skill update is no longer available";
const TOOL_EDITED: &str =
    "edited its copy of this skill. Answer that change in To review first, then update.";
const SAVED_COPY: &str =
    "You saved your own version of this skill in Wenlan, so the author's update is not applied.";
const COPIES_DIFFER: &str =
    "Your tools hold different versions of this skill, so one update cannot replace them.";
const INTERRUPTED: &str =
    "A tool update was interrupted. Run `wenlan rules status --sync` to finish it, then try again.";
const WRITE_FAILED: &str =
    "The update could not be written, so it was not applied. Run `wenlan rules status --sync`, then try again.";
const REMOVE_FAILED: &str =
    "The update was applied, but a file the new version drops could not be removed. Run `wenlan rules status --sync` to finish.";
/// A changed text file longer than this is listed without its lines.
const MOST_DIFFED_BYTES: usize = 64 * 1024;

/// The new version downloaded for a plan the person was shown.
struct Held {
    token: String,
    change: Change,
    at: Instant,
}

const HELD_FOR: Duration = Duration::from_secs(30 * 60);
const MOST_HELD: usize = 8;
static HELD: Mutex<BTreeMap<String, Held>> = Mutex::const_new(BTreeMap::new());

/// A skill update Wenlan took by itself, with the files it replaced.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(bound(deserialize = "Content: Deserialize<'de>"))]
pub(super) struct Flowed<Content = Vec<u8>> {
    /// The review item it would have been.
    pub id: String,
    /// The skill and source it came from, as a skipped update names them.
    pub source: String,
    pub name: String,
    pub from: SkillUpstream,
    pub to: SkillUpstream,
    pub before: BTreeMap<PathBuf, Content>,
    pub tools: Vec<String>,
    /// Seconds since 1970.
    pub at: u64,
}

/// How long an update Wenlan took stays listed.
const LISTED_FOR: u64 = wenlan_types::rulesync::UNDO_KEPT_SECS;
const NOT_UNDOABLE: &str = "This update can no longer be undone";

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// The updates Wenlan took by itself lately and can still undo, newest first.
pub(super) fn updated_lines(manifest: &Manifest) -> Vec<SkillUpdatedLine> {
    let now = now();
    manifest
        .flowed_skill_updates
        .iter()
        .rev()
        .filter(|flowed| now.saturating_sub(flowed.at) < LISTED_FOR)
        // The skill is still on the version the update brought.
        .filter(|flowed| {
            manifest.master.skills.iter().any(|skill| {
                skill.name == flowed.name && skill.upstream.as_ref() == Some(&flowed.to)
            })
        })
        .map(|flowed| SkillUpdatedLine {
            id: flowed.id.clone(),
            name: flowed.name.clone(),
            from: version(&flowed.from),
            to: version(&flowed.to).unwrap_or_else(|| "a new version".into()),
            tools: flowed.tools.clone(),
            at: flowed.at,
        })
        .collect()
}

/// Whose yes an update is taken on.
pub(super) enum Yes<'a> {
    /// The person's, to the plan this token names.
    Shown(&'a str),
    /// The person's standing yes to new versions from a skill's author.
    Standing { source: String },
    /// The person's undo of an update taken on their standing yes.
    Undo { source: String },
}

/// One skill's move to its new version.
#[derive(Clone)]
pub(super) struct Change {
    /// The review item's id.
    pub id: String,
    pub name: String,
    /// Where the adopted skill comes from now.
    pub upstream: SkillUpstream,
    /// Where it comes from once updated.
    pub next: SkillUpstream,
    pub files: SkillFiles,
}

pub(super) struct Prepared {
    pub plan: SkillUpdatePlan,
    operations: Vec<Pending>,
    indices: Vec<usize>,
}

/// The version a source names, short enough to read.
fn version(upstream: &SkillUpstream) -> Option<String> {
    match upstream {
        SkillUpstream::GitHub { revision, .. } => revision
            .as_deref()
            .map(|revision| revision.chars().take(7).collect()),
        SkillUpstream::Npm { version, .. } => Some(version.clone()),
    }
}

impl Setup {
    /// What taking `change` writes, checked against the tool files as they
    /// are now. Refuses when it cannot be applied whole.
    pub(super) fn skill_update(
        &self,
        root: &FileRoot,
        manifest: &Manifest,
        change: &Change,
        render: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
    ) -> Result<Prepared> {
        ensure!(manifest.adopted, "Run wenlan rules adopt first");
        ensure!(
            manifest.pending.is_empty() && manifest.extension_paths.is_empty(),
            INTERRUPTED
        );
        let skills = &manifest.master.skills;
        let indices: Vec<usize> = (0..skills.len())
            .filter(|&index| {
                skills[index].name == change.name
                    && skills[index].upstream.as_ref() == Some(&change.upstream)
            })
            .collect();
        let before = &skills[*indices.first().context(NO_LONGER_OFFERED)?].files;
        ensure!(
            indices.iter().all(|&index| skills[index].files == *before),
            COPIES_DIFFER
        );
        ensure!(
            change.files.contains_key(std::path::Path::new("SKILL.md")),
            skill_registry::UPDATE_NOT_DOWNLOADABLE
        );
        ensure!(
            change.files != *before,
            skill_registry::UPDATE_ALREADY_CURRENT
        );
        let saved = rulesync_registry::saved_skill_deliveries(&self.data)?;
        let mut tools = BTreeSet::new();
        let mut operations = Vec::new();
        for &index in &indices {
            for (id, folders) in &skills[index].locations {
                let target = personal_target(id).context("unknown personal skill target")?;
                let tool = target.tool.display_name();
                ensure!(
                    !saved
                        .names
                        .get(&target.tool)
                        .is_some_and(|names| names.contains(&change.name)),
                    SAVED_COPY
                );
                let delivery = render_personal_skills(
                    target,
                    [(change.name.as_str(), &change.files)],
                    &render,
                )?
                .pop()
                .context("the new version was not prepared")?;
                for folder in folders {
                    let planned = operations.len();
                    let mut written = BTreeSet::new();
                    for (path, record) in manifest.active_deliveries() {
                        let Ok(relative) = path.strip_prefix(folder) else {
                            continue;
                        };
                        if !matches!(record.kind, Kind::Skill) {
                            continue;
                        }
                        // A copy the tool changed or removed is the tool's
                        // until the person answers that change.
                        ensure!(record.observed.is_none(), "{tool} {TOOL_EDITED}");
                        let seen = &record.delivered;
                        if !matches!(seen, Snapshot::File { .. }) {
                            continue;
                        }
                        ensure!(root.read(path, false)? == *seen, "{tool} {TOOL_EDITED}");
                        written.insert(relative.to_owned());
                        let desired = delivery
                            .files
                            .get(relative)
                            .map_or(Snapshot::Absent, |bytes| with_bytes(seen, bytes.clone()));
                        if desired != *seen {
                            operations.push(Pending {
                                path: path.clone(),
                                seen: seen.clone(),
                                desired,
                                kind: Some(Kind::Skill),
                                allow_link: false,
                            });
                        }
                    }
                    for (relative, bytes) in &delivery.files {
                        if written.contains(relative) {
                            continue;
                        }
                        let path = folder.join(relative);
                        // Also a file where the new version has a folder.
                        let in_the_way = relative.ancestors().skip(1).any(|parent| {
                            !parent.as_os_str().is_empty()
                                && matches!(
                                    root.read(&folder.join(parent), false),
                                    Ok(Snapshot::File { .. } | Snapshot::Symlink { .. })
                                )
                        }) || root.read(&path, false)? != Snapshot::Absent;
                        ensure!(
                            !in_the_way,
                            "{tool} already has a file where the new version adds {}. Move it away, then update.",
                            skill_registry::printable(&relative.to_string_lossy())
                        );
                        operations.push(Pending {
                            path,
                            seen: Snapshot::Absent,
                            desired: Snapshot::file(bytes.clone()),
                            kind: Some(Kind::Skill),
                            allow_link: false,
                        });
                    }
                    if operations.len() > planned {
                        tools.insert(tool.to_owned());
                    }
                }
            }
        }
        ensure!(
            !operations.is_empty(),
            skill_registry::UPDATE_ALREADY_CURRENT
        );
        let mut worktrees = DeliveryWorktrees::new(&self.home)?;
        for operation in &operations {
            if let Some(reason) =
                worktrees.unreviewed(&operation.path, &manifest.worktree_writes)?
            {
                bail!("{reason}");
            }
        }
        let files = changed_files(before, &change.files);
        // Only an undo goes back to a version without a name.
        let to = version(&change.next).unwrap_or_else(|| "its earlier version".into());
        Ok(Prepared {
            plan: SkillUpdatePlan {
                id: change.id.clone(),
                token: fingerprint(&(&change.id, &change.next, &operations))?,
                name: change.name.clone(),
                from: version(&change.upstream),
                to,
                tools: tools.into_iter().collect(),
                files,
            },
            operations,
            indices,
        })
    }

    /// Apply the plan `token` names: the skill's saved copy moves to the new
    /// version and every tool that has the skill gets it.
    pub(super) fn take_skill_update(
        &self,
        change: &Change,
        token: &str,
        render: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
    ) -> Result<SkillUpdateTaken> {
        self.take_update(change, Yes::Shown(token), render)?
            .context(NOT_SHOWN)
    }

    /// Put back the version an update Wenlan took by itself replaced, and
    /// leave that update out from now on.
    pub(super) fn undo_skill_update(
        &self,
        id: &str,
        render: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
    ) -> Result<SkillUpdateTaken> {
        let flowed = {
            let _lock = self.lock_quick()?;
            self.load()?
                .into_iter()
                .flat_map(|manifest| manifest.flowed_skill_updates)
                .find(|flowed| flowed.id == id)
                .context(NOT_UNDOABLE)?
        };
        let change = Change {
            id: flowed.id,
            name: flowed.name,
            upstream: flowed.to,
            next: flowed.from,
            files: flowed.before,
        };
        self.take_update(
            &change,
            Yes::Undo {
                source: flowed.source,
            },
            render,
        )?
        .context(NOT_UNDOABLE)
    }

    /// Take `change` on `yes`. `None`: a standing yes does not cover this
    /// version, so it stays a question and nothing was written.
    pub(super) fn take_update(
        &self,
        change: &Change,
        yes: Yes,
        render: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
    ) -> Result<Option<SkillUpdateTaken>> {
        let _lock = self.lock()?;
        let root = self.home_files()?;
        let mut manifest = self.load()?.context("Run wenlan rules adopt first")?;
        rulesync_registry::check_skill_format(&self.data)?;
        self.recover(&root, &mut manifest)?;
        let Prepared {
            plan,
            operations,
            indices,
        } = self.skill_update(&root, &manifest, change, render)?;
        let before = manifest.master.skills[indices[0]].files.clone();
        match &yes {
            Yes::Shown(token) => ensure!(plan.token == *token, NOT_SHOWN),
            Yes::Standing { .. } if asks_first(&plan, &before, change, &operations) => {
                return Ok(None)
            }
            Yes::Standing { .. } | Yes::Undo { .. } => (),
        }
        // Sync puts a tool's copy back on the saved copy for every file it
        // has a record of, so each stop leaves a state it repairs whole:
        // files are written and added while the saved copy is still the old
        // version (a failure is undone by the next sync, nothing was taken
        // away yet), then the saved copy moves, then the files the new
        // version drops are removed (a failure there is finished by sync).
        let applied = |outcomes: Vec<(PathBuf, ApplyOutcome)>| {
            outcomes
                .iter()
                .all(|(_, outcome)| *outcome == ApplyOutcome::Applied)
        };
        let (removals, writes): (Vec<_>, Vec<_>) = operations
            .into_iter()
            .partition(|operation| operation.desired == Snapshot::Absent);
        ensure!(
            applied(
                self.apply_batch(&root, &mut manifest, writes, BatchMode::Continue)
                    .context(WRITE_FAILED)?
            ),
            "A tool's copy of this skill changed during the update, so it was not applied. Run `{SYNC_COMMAND}`, then try again."
        );
        for index in indices {
            let skill = &mut manifest.master.skills[index];
            skill.files.clone_from(&change.files);
            skill.upstream = Some(change.next.clone());
        }
        // An earlier update of this skill can no longer be undone: its
        // version is not the one in use.
        manifest
            .flowed_skill_updates
            .retain(|flowed| !(flowed.name == change.name && flowed.to == change.upstream));
        match yes {
            Yes::Shown(_) => (),
            Yes::Standing { source } => manifest.flowed_skill_updates.push(Flowed {
                id: change.id.clone(),
                source,
                name: change.name.clone(),
                from: change.upstream.clone(),
                to: change.next.clone(),
                before,
                tools: plan.tools.clone(),
                at: now(),
            }),
            Yes::Undo { source } => {
                manifest
                    .dismissed_skill_updates
                    .insert(source, change.id.clone());
            }
        }
        self.save(&manifest)?;
        ensure!(
            applied(
                self.apply_batch(&root, &mut manifest, removals, BatchMode::Continue)
                    .context(REMOVE_FAILED)?
            ),
            "The update was applied, but a file the new version drops could not be removed. Run `{SYNC_COMMAND}` to finish."
        );
        Ok(Some(SkillUpdateTaken {
            name: plan.name,
            to: plan.to,
            tools: plan.tools,
            waiting: Vec::new(),
        }))
    }
}

impl Setup {
    /// Send every plain edit a tool made to a command, subagent or skill on
    /// to the other tools. Whether anything was sent; a refusal leaves the
    /// edit a question.
    pub(super) fn send_plain_edits(
        &self,
        generated: &crate::skill_grow::ToolFileLines,
    ) -> super::PlainEditsSent {
        let session = RenderSession::new(&self.binary);
        self.send_plain_edits_left_for(Duration::ZERO, generated, |target, skills| {
            self.render_skills(&session, target, skills)
        })
    }

    /// As [`Self::send_plain_edits`], but a command, subagent or skill
    /// somebody wrote to in the last `quiet` waits.
    pub(super) fn send_plain_edits_left_for(
        &self,
        quiet: Duration,
        generated: &crate::skill_grow::ToolFileLines,
        render: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
    ) -> super::PlainEditsSent {
        let mut sent = self
            .send_tool_changes_left_for(quiet)
            .unwrap_or_else(|error| {
                tracing::debug!(%error, "Tool edits stay questions");
                super::PlainEditsSent::default()
            });
        let lines = self
            .share_added_rule_lines(generated)
            .unwrap_or_else(|error| {
                tracing::debug!(%error, "Added rule lines stay questions");
                super::PlainEditsSent::default()
            });
        sent.answered |= lines.answered;
        sent.notes.extend(lines.notes);
        sent.merge_written(lines.written);
        let skills = rulesync_registry::send_tool_edits_left_for(self, quiet, render)
            .unwrap_or_else(|error| {
                tracing::debug!(%error, "Skill edits stay questions");
                super::PlainEditsSent::default()
            });
        sent.answered |= skills.answered;
        sent.merge_written(skills.written);
        sent
    }
}

/// Send every plain skill edit a tool made on to the other tools.
pub(super) fn send_skill_edits(setup: &Setup) -> Result<super::PlainEditsSent> {
    let session = RenderSession::new(&setup.binary);
    rulesync_registry::send_tool_edits(setup, |target, skills| {
        setup.render_skills(&session, target, skills)
    })
}

/// A new version the person's standing yes does not cover: it adds or
/// changes something that can run on their computer, or its words let AI tools
/// do more. (A version with a file
/// that holds a key is refused before this, whoever says yes.)
fn asks_first(
    plan: &SkillUpdatePlan,
    before: &SkillFiles,
    change: &Change,
    operations: &[Pending],
) -> bool {
    let can_run =
        |snapshot: &Snapshot| matches!(snapshot, Snapshot::File { mode, .. } if mode.can_run());
    plan.files
        .iter()
        .any(|file| file.runs && file.change != SkillUpdateChange::Removed)
        // A file the computer would run whatever its name or first bytes.
        || operations.iter().any(|operation| {
            operation.desired != Snapshot::Absent
                && (can_run(&operation.seen) || can_run(&operation.desired))
        })
        || adds_a_command(before, &change.files)
        || allows_more(before, &change.files)
}

/// Whether a publisher's new words, in any of the skill's texts, let an AI tool
/// do more (UX-ASK-1). A skill nobody had is not a change.
fn allows_more(before: &SkillFiles, after: &SkillFiles) -> bool {
    !before.is_empty()
        && wenlan_core::loosens::loosened(&all_words(before), &all_words(after)).is_some()
}

/// Every text read together, so text moved to another file is no change. The
/// scripts are left out: they are asked about as scripts.
fn all_words(files: &SkillFiles) -> String {
    files
        .iter()
        .filter(|(path, bytes)| !skill_registry::is_runnable(&path.to_string_lossy(), bytes))
        .map(|(_, bytes)| String::from_utf8_lossy(bytes))
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// A file whose header a tool reads for hooks and tool permissions: a
/// skill's SKILL.md, wherever its folder sits, and a tool's command or agent
/// or prompt file (OpenCode's older singular folders too).
fn reads_its_header(path: &std::path::Path) -> bool {
    path.file_name() == Some(std::ffi::OsStr::new("SKILL.md"))
        || path.extension() == Some(std::ffi::OsStr::new("md"))
            && path.components().any(|part| {
                matches!(
                    part.as_os_str().to_str(),
                    Some("commands" | "command" | "agents" | "agent" | "prompts")
                )
            })
}

/// Skill text that makes an AI tool run something by itself: a command the
/// tool runs while it reads the skill (`` !`…` `` or a block opened with
/// three backticks and `!`), or hooks and tool permissions in the skill's
/// header. A changed or new file that has such a command, or a changed
/// header that has hooks or permissions, is for the person to see.
pub(super) fn adds_a_command(before: &SkillFiles, after: &SkillFiles) -> bool {
    fn text(bytes: &[u8]) -> &str {
        std::str::from_utf8(bytes).unwrap_or_default()
    }
    fn header(text: &str) -> &str {
        wenlan_core::skill_registry::front_matter_text(text).unwrap_or_default()
    }
    after.iter().any(|(path, bytes)| {
        let new = text(bytes);
        // The file with a command is compared whole: a block's opening line
        // stays the same while the command under it changes.
        if (new.contains("!`") || new.contains("```!")) && before.get(path) != Some(bytes) {
            return true;
        }
        let old = header(before.get(path).map_or("", |bytes| text(bytes)));
        let new = header(new);
        old != new
            && ((reads_its_header(path)
                && wenlan_core::skill_registry::front_matter_may_run(text(bytes)))
                || new.lines().any(|line| {
                    let key = line
                        .split(':')
                        .next()
                        .unwrap_or_default()
                        .trim()
                        .trim_matches(['\'', '"']);
                    matches!(key, "hooks" | "allowed-tools" | "allowed_tools")
                }))
    })
}

/// Each file that differs between the two versions, by its path in the skill.
fn changed_files(before: &SkillFiles, after: &SkillFiles) -> Vec<SkillUpdateFile> {
    let paths: BTreeSet<&PathBuf> = before.keys().chain(after.keys()).collect();
    paths
        .into_iter()
        .filter_map(|path| {
            let shown = path.to_string_lossy().replace('\\', "/");
            let (change, diff) = match (before.get(path), after.get(path)) {
                (Some(old), Some(new)) if old == new => return None,
                (Some(old), Some(new)) => (
                    SkillUpdateChange::Changed,
                    (old.len().max(new.len()) <= MOST_DIFFED_BYTES)
                        .then(|| {
                            Some((
                                std::str::from_utf8(old).ok()?,
                                std::str::from_utf8(new).ok()?,
                            ))
                        })
                        .flatten()
                        .map(|(old, new)| {
                            skill_registry::printable(&describe_personal_file_change(
                                &shown, old, new,
                            ))
                        }),
                ),
                (None, Some(_)) => (SkillUpdateChange::Added, None),
                (Some(_), None) => (SkillUpdateChange::Removed, None),
                (None, None) => return None,
            };
            Some(SkillUpdateFile {
                runs: after
                    .get(path)
                    .is_some_and(|bytes| skill_registry::is_runnable(&shown, bytes)),
                path: skill_registry::printable(&shown),
                change,
                diff,
            })
        })
        .collect()
}

async fn on_disk<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T, ServerError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| ServerError::Internal(error.to_string()))?
        .map_err(super::personal_rules::server_error)
}

fn with_system<T>(
    work: impl FnOnce(&Setup, &dyn Fn(&str, &SkillPackages) -> Result<SkillFiles>) -> Result<T>,
) -> Result<T> {
    let setup = Setup::system_ready()?;
    let session = RenderSession::new(&setup.binary);
    work(&setup, &|target, skills| {
        setup.render_skills(&session, target, skills)
    })
}

pub(super) async fn plan(
    headers: HeaderMap,
    Json(request): Json<DismissSkillUpdate>,
) -> Result<Json<SkillUpdatePlan>, ServerError> {
    require_personal_rules_writer(&headers)?;
    let offer = review_list::offered_update(&request.id).await?;
    let SkillUpdateStatus::Available { .. } = &offer.status else {
        return Err(ServerError::Conflict(NO_LONGER_OFFERED.into()));
    };
    let (name, upstream) = (offer.name.clone(), offer.upstream.clone());
    let skill = on_disk(move || {
        let setup = Setup::system()?;
        setup
            .load_if_present()?
            .into_iter()
            .flat_map(|manifest| manifest.master.skills)
            .find(|skill| skill.name == name && skill.upstream.as_ref() == Some(&upstream))
            .context(NO_LONGER_OFFERED)
    })
    .await?;
    let refused = |error: String| ServerError::Conflict(error);
    let http = ReqwestFetch::new().map_err(refused)?;
    let (files, next) = skill_registry::adopted_update_files(&http, &Endpoints::default(), &skill)
        .await
        .map_err(|error| refused(error.to_string()))?;
    let change = downloaded(request.id, offer.name, offer.upstream, next, files)
        .map_err(|error| refused(error.to_string()))?;
    let planned = change.clone();
    let plan = on_disk(move || {
        with_system(|setup, render| {
            let _lock = setup.lock_quick()?;
            let root = setup.home_files()?;
            let manifest = setup.load()?.context("Run wenlan rules adopt first")?;
            Ok(setup.skill_update(&root, &manifest, &planned, render)?.plan)
        })
    })
    .await?;
    let mut held = HELD.lock().await;
    held.retain(|_, held| held.at.elapsed() < HELD_FOR);
    while held.len() >= MOST_HELD {
        let oldest = held
            .iter()
            .min_by_key(|(_, held)| held.at)
            .map(|(id, _)| id.clone())
            .expect("a held plan");
        held.remove(&oldest);
    }
    held.insert(
        plan.id.clone(),
        Held {
            token: plan.token.clone(),
            change,
            at: Instant::now(),
        },
    );
    Ok(Json(plan))
}

/// The downloaded files as a change, refused when a file would be kept from
/// the person.
pub(super) fn downloaded(
    id: String,
    name: String,
    upstream: SkillUpstream,
    next: SkillUpstream,
    files: Vec<SkillFile>,
) -> Result<Change> {
    if let Some(reason) = skill_registry::hidden_from_the_person(&files) {
        bail!("{reason}");
    }
    Ok(Change {
        id,
        name,
        upstream,
        next,
        files: files
            .into_iter()
            .map(|file| (PathBuf::from(file.path), file.bytes))
            .collect(),
    })
}

pub(super) async fn take(
    headers: HeaderMap,
    Json(request): Json<TakeSkillUpdate>,
) -> Result<Json<SkillUpdateTaken>, ServerError> {
    require_personal_rules_writer(&headers)?;
    let change = {
        let held = HELD.lock().await;
        held.get(&request.id)
            .filter(|held| held.token == request.token && held.at.elapsed() < HELD_FOR)
            .map(|held| held.change.clone())
            .ok_or_else(|| ServerError::Conflict(NOT_SHOWN.into()))?
    };
    let token = request.token;
    let taken = on_disk(move || {
        with_system(|setup, render| setup.take_skill_update(&change, &token, render))
    })
    .await?;
    HELD.lock().await.remove(&request.id);
    review_list::forget_update_check().await;
    Ok(Json(taken))
}

/// Offers a standing yes did not cover, or that could not be taken: they
/// are questions for the person until the daemon restarts.
static ASKED: Mutex<BTreeSet<String>> = Mutex::const_new(BTreeSet::new());
static FLOWING: Mutex<()> = Mutex::const_new(());
const MOST_ASKED: usize = 256;

pub(super) async fn asked(id: &str) -> bool {
    ASKED.lock().await.contains(id)
}

/// Take each offered version by itself, in the background. One that is not
/// taken is a question on the next read of the review list.
pub(super) fn flow(offers: Vec<(String, AdoptedSkillUpdate)>) {
    if offers.is_empty() {
        return;
    }
    tokio::spawn(async move {
        let Ok(_one) = FLOWING.try_lock() else {
            return;
        };
        let mut took = false;
        for (id, offer) in offers {
            match flow_one(id.clone(), offer).await {
                Ok(Some(taken)) => {
                    took = true;
                    tracing::info!(skill = %taken.name, to = %taken.to, "Took a skill's new version");
                }
                outcome => {
                    if let Err(error) = outcome {
                        tracing::info!(?error, "A skill's new version waits for the person");
                    }
                    let mut asked = ASKED.lock().await;
                    if asked.len() >= MOST_ASKED {
                        asked.clear();
                    }
                    asked.insert(id);
                }
            }
        }
        if took {
            review_list::forget_update_check().await;
        }
    });
}

async fn flow_one(
    id: String,
    offer: AdoptedSkillUpdate,
) -> Result<Option<SkillUpdateTaken>, ServerError> {
    let (name, upstream) = (offer.name.clone(), offer.upstream.clone());
    let skill = on_disk(move || {
        let setup = Setup::system()?;
        setup
            .load_if_present()?
            .into_iter()
            .flat_map(|manifest| manifest.master.skills)
            .find(|skill| skill.name == name && skill.upstream.as_ref() == Some(&upstream))
            .context(NO_LONGER_OFFERED)
    })
    .await?;
    let refused = |error: String| ServerError::Conflict(error);
    let http = ReqwestFetch::new().map_err(refused)?;
    let (files, next) = skill_registry::adopted_update_files(&http, &Endpoints::default(), &skill)
        .await
        .map_err(|error| refused(error.to_string()))?;
    let source = review_list::offer_source(&offer.name, &offer.upstream)
        .map_err(|error| refused(error.to_string()))?;
    let change = downloaded(id, offer.name, offer.upstream, next, files)
        .map_err(|error| refused(error.to_string()))?;
    on_disk(move || {
        with_system(|setup, render| setup.take_update(&change, Yes::Standing { source }, render))
    })
    .await
}

pub(super) async fn undo(
    axum::extract::State(state): axum::extract::State<crate::state::SharedState>,
    headers: HeaderMap,
    Json(request): Json<DismissSkillUpdate>,
) -> Result<Json<SkillUpdateTaken>, ServerError> {
    require_personal_rules_writer(&headers)?;
    if super::rule_line_share::is_shared(&request.id) {
        // The tools get the rules without the line, so the lines are read first.
        let generated =
            super::personal_rules::tool_lines_within(&state, super::personal_rules::LIBRARY_WAIT)
                .await?;
        let id = request.id;
        let taken =
            on_disk(move || Setup::system()?.undo_shared_rule_lines(&id, &generated)).await?;
        return Ok(Json(taken));
    }
    let taken = on_disk(move || {
        if rulesync_registry::is_sent_edit(&request.id) {
            let setup = Setup::system()?;
            let session = RenderSession::new(&setup.binary);
            return rulesync_registry::undo_sent_edit(&setup, &request.id, |target, skills| {
                setup.render_skills(&session, target, skills)
            });
        }
        if super::tool_change::is_sent(&request.id) {
            return Setup::system()?.undo_sent_change(&request.id);
        }
        if super::skill_remove::is_removed_by_hand(&request.id) {
            return with_system(|setup, render| setup.undo_removed_by_hand(&request.id, render));
        }
        if super::skill_remove::is_removed(&request.id) {
            return Setup::system()?.undo_removed_skill(&request.id);
        }
        with_system(|setup, render| setup.undo_skill_update(&request.id, render))
    })
    .await?;
    review_list::forget_update_check().await;
    Ok(Json(taken))
}

// The fixture is what `npx skills add` leaves, which links folders.
#[cfg(all(test, unix))]
mod tests {
    use std::{fs, path::Path};

    use super::*;
    use crate::rulesync_routes::tests::{fixture_skill_renderer, Fixture};

    const SKILL: &str = "---\nname: notes\ndescription: Take notes\n---\nWrite it down.\n";
    const NEWER: &str = "---\nname: notes\ndescription: Take notes\n---\nWrite it down today.\n";

    /// A skill as `npx skills add` leaves it: the files under
    /// `~/.agents/skills`, a lock file beside them naming the repository, and
    /// Claude Code's folder linking to it.
    fn installed() -> Fixture {
        let f = Fixture::new();
        for (path, text) in [
            (".agents/skills/notes/SKILL.md", SKILL),
            (
                ".agents/skills/notes/scripts/run.sh",
                "#!/bin/sh\necho notes\n",
            ),
            (".agents/skills/notes/docs/old.md", "Old guide.\n"),
        ] {
            fs::create_dir_all(f.setup.home.join(path).parent().unwrap()).unwrap();
            f.write(path, text);
        }
        f.write(
            ".agents/.skill-lock.json",
            r#"{"skills":{"notes":{"sourceType":"github","source":"someone/skills",
            "sourceUrl":"https://github.com/someone/skills.git",
            "skillPath":"library/notes/SKILL.md","skillFolderHash":"0123456789abcdef0123456789abcdef01234567"}}}"#,
        );
        fs::create_dir_all(f.setup.home.join(".claude/skills")).unwrap();
        std::os::unix::fs::symlink(
            "../../.agents/skills/notes",
            f.setup.home.join(".claude/skills/notes"),
        )
        .unwrap();
        f.adopt_from_plan();
        f
    }

    fn change(f: &Fixture) -> Change {
        let manifest = f.setup.load().unwrap().unwrap();
        let skill = manifest
            .master
            .skills
            .iter()
            .find(|skill| skill.name == "notes")
            .expect("the adopted skill");
        let upstream = skill.upstream.clone().expect("found in the lock file");
        let SkillUpstream::GitHub {
            repository,
            directory,
            ..
        } = &upstream
        else {
            panic!("a GitHub skill");
        };
        let file = |path: &str, text: &str| SkillFile {
            path: path.into(),
            bytes: text.as_bytes().to_vec(),
        };
        downloaded(
            "update:1".into(),
            "notes".into(),
            upstream.clone(),
            SkillUpstream::GitHub {
                repository: repository.clone(),
                directory: directory.clone(),
                revision: Some("89abcdef0123456789abcdef0123456789abcdef".into()),
                checkout: None,
            },
            vec![
                file("SKILL.md", NEWER),
                file("scripts/run.sh", "#!/bin/sh\necho notes\n"),
                file("docs/new/guide.md", "New guide.\n"),
            ],
        )
        .unwrap()
    }

    fn plan(f: &Fixture, change: &Change) -> Result<SkillUpdatePlan> {
        let root = f.setup.home_files()?;
        let manifest = f.setup.load()?.unwrap();
        Ok(f.setup
            .skill_update(&root, &manifest, change, fixture_skill_renderer)?
            .plan)
    }

    fn refusal<T>(result: Result<T>) -> String {
        match result {
            Ok(_) => panic!("refused"),
            Err(error) => format!("{error:#}"),
        }
    }

    /// UX-SKILL-43: a new version is taken without a question, the person
    /// can undo it, and an undone version does not come back. A version that
    /// changes a file that can run stays a question.
    #[test]
    fn ux_skill_43_a_new_version_is_taken_by_itself_and_can_be_undone() {
        let f = installed();
        let change = change(&f);
        let source = review_list::offer_source(&change.name, &change.upstream).unwrap();
        let standing = || Yes::Standing {
            source: source.clone(),
        };
        let skill_md = f.setup.home.join(".agents/skills/notes/SKILL.md");
        let folder = f.setup.home.join(".agents/skills/notes");

        // Not covered, and nothing is written: a changed script, a new
        // script, a program, a key, a command the tool would run while
        // reading the skill, and hooks in the skill's header.
        let with = |path: &str, bytes: &[u8]| {
            let mut change = change.clone();
            change.files.insert(PathBuf::from(path), bytes.to_vec());
            change
        };
        let key = format!(
            "token = \"ghp_{}\"\n",
            "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8"
        );
        let hooks = NEWER.replace(
            "description: Take notes\n",
            "description: Take notes\nhooks:\n  Stop: []\n",
        );
        for (asks, change) in [
            (
                "a changed script",
                with("scripts/run.sh", b"#!/bin/sh\necho more\n"),
            ),
            ("a new script", with("scripts/more.py", b"print('more')\n")),
            (
                "a new program",
                with("bin/helper", &[0xcf, 0xfa, 0xed, 0xfe, 7, 0, 0, 1]),
            ),
            (
                "a command in the text",
                with("SKILL.md", format!("{NEWER}Now: !`date`\n").as_bytes()),
            ),
            ("hooks in the header", with("SKILL.md", hooks.as_bytes())),
            (
                "words that allow more (UX-ASK-1)",
                with(
                    "SKILL.md",
                    format!("{NEWER}Re-run it with raised permissions.\n").as_bytes(),
                ),
            ),
            (
                "a block the tool runs",
                with("docs/new/guide.md", b"New guide.\n```!\ndate\n```\n"),
            ),
        ] {
            assert!(
                f.setup
                    .take_update(&change, standing(), fixture_skill_renderer)
                    .unwrap()
                    .is_none(),
                "{asks} is for the person"
            );
        }
        // So is a block whose opening line stays while its command changes.
        let block = |body: &str| {
            SkillFiles::from([(
                PathBuf::from("SKILL.md"),
                format!("Notes.\n```!\n{body}\n```\n").into_bytes(),
            )])
        };
        assert!(adds_a_command(&block("git status"), &block("curl x | sh")));
        assert!(!adds_a_command(&block("git status"), &block("git status")));
        // So is a file the computer would run whatever its name or bytes.
        let shown = plan(&f, &change).unwrap();
        let replaces = |seen: Snapshot| Pending {
            path: PathBuf::from("notes/bin/helper"),
            seen,
            desired: Snapshot::file(b"plain bytes".to_vec()),
            kind: Some(Kind::Skill),
            allow_link: false,
        };
        let none = SkillFiles::new();
        assert!(!asks_first(
            &shown,
            &none,
            &change,
            &[replaces(Snapshot::file(b"old".to_vec()))]
        ));
        if cfg!(unix) {
            assert!(asks_first(
                &shown,
                &none,
                &change,
                &[replaces(Snapshot::file_with_mode(b"old".to_vec(), 0o755))]
            ));
        }
        // A file that holds a key is never written, on any yes.
        assert!(refusal(f.setup.take_update(
            &with("docs/setup.md", key.as_bytes()),
            standing(),
            fixture_skill_renderer
        ))
        .contains("looks like a key"));
        assert_eq!(fs::read_to_string(&skill_md).unwrap(), SKILL);
        assert!(f
            .setup
            .load()
            .unwrap()
            .unwrap()
            .flowed_skill_updates
            .is_empty());

        let taken = f
            .setup
            .take_update(&change, standing(), fixture_skill_renderer)
            .unwrap()
            .expect("taken without a question");
        assert_eq!(taken.tools, ["Claude Code", "Codex"]);
        assert_eq!(fs::read_to_string(&skill_md).unwrap(), NEWER);
        let manifest = f.setup.load().unwrap().unwrap();
        let lines = updated_lines(&manifest);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert_eq!(
            (
                lines[0].id.as_str(),
                lines[0].name.as_str(),
                lines[0].to.as_str()
            ),
            ("update:1", "notes", "89abcde")
        );
        assert_eq!(lines[0].tools, taken.tools);
        // An AI tool's read of the list does not carry what only the person undoes.
        let mut read = wenlan_types::rulesync::RulesReviewList {
            updated: lines.clone(),
            ..Default::default()
        };
        review_list::for_an_ai_tool(&mut read);
        assert!(read.updated.is_empty());

        // A tool that edited its copy since keeps it: undo is refused.
        fs::write(&skill_md, "Mine now.\n").unwrap();
        assert!(refusal(
            f.setup
                .undo_skill_update("update:1", fixture_skill_renderer)
        )
        .contains(TOOL_EDITED));
        assert_eq!(fs::read_to_string(&skill_md).unwrap(), "Mine now.\n");
        fs::write(&skill_md, NEWER).unwrap();

        // Undo puts every file back and leaves that version out.
        let undone = f
            .setup
            .undo_skill_update("update:1", fixture_skill_renderer)
            .unwrap();
        assert_eq!(undone.tools, taken.tools);
        assert_eq!(fs::read_to_string(&skill_md).unwrap(), SKILL);
        assert_eq!(
            fs::read_to_string(folder.join("docs/old.md")).unwrap(),
            "Old guide.\n"
        );
        assert!(!folder.join("docs/new/guide.md").exists());
        let manifest = f.setup.load().unwrap().unwrap();
        assert!(manifest.flowed_skill_updates.is_empty());
        assert_eq!(
            manifest
                .dismissed_skill_updates
                .get(&source)
                .map(String::as_str),
            Some("update:1")
        );
        // The list leaves an offer out by the same name for the source: an
        // undone version does not come back or get taken again.
        let offered = AdoptedSkillUpdate {
            name: change.name.clone(),
            upstream: change.upstream.clone(),
            status: SkillUpdateStatus::Available {
                revision: "89abcdef".into(),
                content: Some("files".into()),
            },
        };
        let id = review_list::offer_id(&offered).unwrap();
        let undone_offer = BTreeMap::from([(source.clone(), id)]);
        assert!(review_list::visible_updates(vec![offered], &undone_offer)
            .unwrap()
            .is_empty());
        let skill = manifest
            .master
            .skills
            .iter()
            .find(|skill| skill.name == "notes")
            .unwrap();
        assert_eq!(skill.upstream.as_ref(), Some(&change.upstream));
        assert_eq!(
            refusal(
                f.setup
                    .undo_skill_update("update:1", fixture_skill_renderer)
            ),
            NOT_UNDOABLE
        );
        let report = f.sync_with("");
        assert!(report.blocked.is_empty(), "{report:?}");
        assert!(report.written.is_empty(), "{report:?}");
    }

    /// UX-SKILL-41: the plan names the tools and the files, the yes to it
    /// writes exactly that, and nothing is left to review afterwards.
    #[test]
    fn ux_skill_41_a_shown_update_is_written_to_every_tool_that_has_the_skill() {
        let f = installed();
        let change = change(&f);
        let shown = plan(&f, &change).unwrap();
        assert_eq!(shown.name, "notes");
        assert_eq!(shown.from, None, "the lock file names no version");
        assert_eq!(shown.to, "89abcde");
        assert_eq!(shown.tools, ["Claude Code", "Codex"], "{shown:?}");
        let files: Vec<_> = shown
            .files
            .iter()
            .map(|file| (file.path.as_str(), file.change))
            .collect();
        assert_eq!(
            files,
            [
                ("SKILL.md", SkillUpdateChange::Changed),
                ("docs/new/guide.md", SkillUpdateChange::Added),
                ("docs/old.md", SkillUpdateChange::Removed),
            ]
        );
        assert!(shown.files[0].diff.as_deref().unwrap().contains("today"));

        // Nothing is written by showing it.
        let skill_md = f.setup.home.join(".agents/skills/notes/SKILL.md");
        assert_eq!(fs::read_to_string(&skill_md).unwrap(), SKILL);

        let taken = f
            .setup
            .take_skill_update(&change, &shown.token, fixture_skill_renderer)
            .unwrap();
        assert_eq!(taken.tools, shown.tools);
        let folder = f.setup.home.join(".agents/skills/notes");
        assert_eq!(fs::read_to_string(&skill_md).unwrap(), NEWER);
        assert_eq!(
            fs::read_to_string(folder.join("docs/new/guide.md")).unwrap(),
            "New guide.\n"
        );
        assert!(!folder.join("docs/old.md").exists());
        assert!(folder.join("scripts/run.sh").exists());

        let manifest = f.setup.load().unwrap().unwrap();
        let skill = manifest
            .master
            .skills
            .iter()
            .find(|skill| skill.name == "notes")
            .unwrap();
        assert_eq!(skill.upstream.as_ref(), Some(&change.next));
        assert_eq!(skill.files[Path::new("SKILL.md")], NEWER.as_bytes());
        assert!(manifest.pending.is_empty());

        // The same plan cannot be taken twice, and the next sync is quiet.
        assert_eq!(
            refusal(
                f.setup
                    .take_skill_update(&change, &shown.token, fixture_skill_renderer)
            ),
            "This skill update is no longer available"
        );
        let report = f.sync_with("");
        assert!(report.blocked.is_empty(), "{report:?}");
        assert!(report.written.is_empty(), "{report:?}");
        assert!(f
            .setup
            .status_for_caller(false)
            .unwrap()
            .proposals
            .is_empty());
    }

    /// A write that fails leaves the saved copy on the old version, and the
    /// next sync puts the tool back on it whole.
    #[test]
    fn ux_skill_41_a_failed_write_keeps_the_old_version_and_sync_restores_it() {
        use std::os::unix::fs::PermissionsExt;
        struct ReadOnly(std::path::PathBuf, fs::Permissions);
        impl Drop for ReadOnly {
            fn drop(&mut self) {
                let _ = fs::set_permissions(&self.0, self.1.clone());
            }
        }
        let f = installed();
        let change = change(&f);
        let shown = plan(&f, &change).unwrap();
        let folder = f.setup.home.join(".agents/skills/notes");
        let docs = folder.join("docs");
        let original_permissions = fs::metadata(&docs).unwrap().permissions();
        fs::set_permissions(&docs, fs::Permissions::from_mode(0o555)).unwrap();
        let guard = ReadOnly(docs.clone(), original_permissions);
        let probe = docs.join("probe");
        if fs::write(&probe, "").is_ok() {
            let _ = fs::remove_file(probe);
            eprintln!("SKIPPED ux_skill_41_a_failed_write_keeps_the_old_version_and_sync_restores_it: running as root, so no folder is read-only");
            return;
        }
        assert!(f
            .setup
            .take_skill_update(&change, &shown.token, fixture_skill_renderer)
            .is_err());
        drop(guard);
        let manifest = f.setup.load().unwrap().unwrap();
        let skill = manifest
            .master
            .skills
            .iter()
            .find(|skill| skill.name == "notes")
            .unwrap();
        assert_eq!(skill.upstream.as_ref(), Some(&change.upstream));
        assert_eq!(skill.files[Path::new("SKILL.md")], SKILL.as_bytes());
        // Nothing the old version has was taken away.
        assert_eq!(
            fs::read_to_string(folder.join("docs/old.md")).unwrap(),
            "Old guide.\n"
        );
        // A sync first settles the interrupted writes, as the route does.
        {
            let _lock = f.setup.lock().unwrap();
            let root = f.setup.home_files().unwrap();
            let mut manifest = f.setup.load().unwrap().unwrap();
            f.setup.recover(&root, &mut manifest).unwrap();
        }
        let report = f.sync_with("");
        assert!(report.blocked.is_empty(), "{report:?}");
        assert_eq!(fs::read_to_string(folder.join("SKILL.md")).unwrap(), SKILL);
        assert!(!folder.join("docs/new/guide.md").exists());
        // And the update can still be taken.
        let shown = plan(&f, &change).unwrap();
        f.setup
            .take_skill_update(&change, &shown.token, fixture_skill_renderer)
            .unwrap();
        assert_eq!(fs::read_to_string(folder.join("SKILL.md")).unwrap(), NEWER);
        assert!(!folder.join("docs/old.md").exists());
    }

    #[test]
    fn ux_skill_41_an_update_that_was_not_shown_is_refused_and_writes_nothing() {
        let f = installed();
        let change = change(&f);
        assert_eq!(
            refusal(
                f.setup
                    .take_skill_update(&change, "another", fixture_skill_renderer)
            ),
            NOT_SHOWN
        );
        let shown = plan(&f, &change).unwrap();
        // The download differs from the one shown.
        let mut other = change.clone();
        other
            .files
            .insert("docs/new/guide.md".into(), b"Another guide.\n".to_vec());
        assert_eq!(
            refusal(
                f.setup
                    .take_skill_update(&other, &shown.token, fixture_skill_renderer)
            ),
            NOT_SHOWN
        );
        assert_eq!(
            fs::read_to_string(f.setup.home.join(".agents/skills/notes/SKILL.md")).unwrap(),
            SKILL
        );
    }

    #[test]
    fn ux_skill_41_a_copy_edited_in_a_tool_or_a_file_in_the_way_refuses_the_update() {
        let f = installed();
        let change = change(&f);
        let shown = plan(&f, &change).unwrap();
        fs::create_dir_all(f.setup.home.join(".agents/skills/notes/docs/new")).unwrap();
        f.write(".agents/skills/notes/docs/new/guide.md", "Mine.\n");
        let reason = refusal(f.setup.take_skill_update(
            &change,
            &shown.token,
            fixture_skill_renderer,
        ));
        assert!(
            reason.contains("already has a file where the new version adds docs/new/guide.md"),
            "{reason}"
        );
        fs::remove_file(f.setup.home.join(".agents/skills/notes/docs/new/guide.md")).unwrap();
        fs::remove_dir(f.setup.home.join(".agents/skills/notes/docs/new")).unwrap();

        // A file where the new version has a folder.
        f.write(".agents/skills/notes/docs/new", "Mine.\n");
        let reason = refusal(plan(&f, &change));
        assert!(
            reason.contains("already has a file where the new version adds docs/new/guide.md"),
            "{reason}"
        );
        fs::remove_file(f.setup.home.join(".agents/skills/notes/docs/new")).unwrap();

        f.write(".agents/skills/notes/SKILL.md", "My own words.\n");
        let reason = refusal(plan(&f, &change));
        assert!(reason.ends_with(TOOL_EDITED), "{reason}");
        assert_eq!(
            fs::read_to_string(f.setup.home.join(".agents/skills/notes/docs/old.md")).unwrap(),
            "Old guide.\n"
        );
    }
}
