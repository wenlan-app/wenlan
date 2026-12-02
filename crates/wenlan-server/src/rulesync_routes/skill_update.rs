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
use tokio::sync::Mutex;
use wenlan_core::{
    rulesync_personal::{describe_personal_file_change, fingerprint},
    rulesync_skill::SkillFiles,
    skill_registry::{self, Endpoints, ReqwestFetch, SkillFile},
};
use wenlan_types::rulesync::{
    DismissSkillUpdate, SkillUpdateChange, SkillUpdateFile, SkillUpdatePlan, SkillUpdateStatus,
    SkillUpdateTaken, SkillUpstream, TakeSkillUpdate, SYNC_COMMAND,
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
        let to = version(&change.next).context("the new version has no name")?;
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
        ensure!(plan.token == token, NOT_SHOWN);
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
        self.save(&manifest)?;
        ensure!(
            applied(
                self.apply_batch(&root, &mut manifest, removals, BatchMode::Continue)
                    .context(REMOVE_FAILED)?
            ),
            "The update was applied, but a file the new version drops could not be removed. Run `{SYNC_COMMAND}` to finish."
        );
        Ok(SkillUpdateTaken {
            name: plan.name,
            to: plan.to,
            tools: plan.tools,
        })
    }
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
        struct ReadOnly(std::path::PathBuf);
        impl Drop for ReadOnly {
            fn drop(&mut self) {
                let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
            }
        }
        let f = installed();
        let change = change(&f);
        let shown = plan(&f, &change).unwrap();
        let folder = f.setup.home.join(".agents/skills/notes");
        let docs = folder.join("docs");
        fs::set_permissions(&docs, fs::Permissions::from_mode(0o555)).unwrap();
        let guard = ReadOnly(docs.clone());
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
