// SPDX-License-Identifier: Apache-2.0
//! A plain edit of a skill made in one tool is sent to the other tools that
//! hold the skill, without a question (UX-SKILL-45). The review list names it
//! under what Wenlan did, with Undo: the other tools get the earlier skill
//! back and the edit stays in the tool it was made in.
//! An edit of a skill no other tool has is kept for its tool without a
//! question or a line (UX-SKILL-46).

use std::sync::Mutex;

use wenlan_types::rulesync::{SkillUpdateTaken, ToolChangeSentLine};
use wenlan_types::rulesync_skill::SaveSkillResult;

use super::*;

/// A tool's skill edit Wenlan sent on by itself.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(bound(deserialize = "Content: Deserialize<'de>"))]
pub(super) struct SentEdit<Content = Vec<u8>> {
    pub id: String,
    pub name: String,
    /// The tool the edit was made in.
    pub tool: SavedSkillTool,
    /// The tools whose copy was replaced.
    pub tools: Vec<SavedSkillTool>,
    /// The skill every tool used before the edit.
    pub before: BTreeMap<PathBuf, Content>,
    pub before_modes: SkillModes,
    /// The tools that had been asked about this skill when the edit was sent.
    pub reviewed: BTreeSet<SavedSkillTool>,
    /// The skill with the edit.
    pub after: BTreeMap<PathBuf, Content>,
    pub after_modes: SkillModes,
    /// Seconds since 1970.
    pub at: u64,
}

const ID: &str = "sent:skill:";
/// How long a sent edit stays listed.
const LISTED_FOR: u64 = 14 * 24 * 60 * 60;
const NOT_UNDOABLE: &str = "This change can no longer be undone";
const MOST_REFUSED: usize = 256;

/// Cards Wenlan tried to send and could not; they stay questions.
static REFUSED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// An undo of one of these lines, by the id the review list gave it.
pub(crate) fn is_sent_edit(id: &str) -> bool {
    id.starts_with(ID)
}

/// A card that might be answered without a question: one tool changed a
/// skill Wenlan delivers.
pub(crate) fn may_send_edit(proposal: &SkillProposal) -> bool {
    matches!(proposal.origin, SkillProposalOrigin::Tool { .. })
        && proposal.changes.is_some()
        && !REFUSED
            .lock()
            .is_ok_and(|refused| refused.contains(&proposal.id))
}

/// The skill edits Wenlan sent on lately and can still undo, newest first.
/// Reads the saved state, and a skill's saved SKILL.md only where it is no
/// longer the one that was sent.
pub(crate) fn sent_edit_lines(data: &Path) -> Result<Vec<ToolChangeSentLine>> {
    if !data.try_exists()? {
        return Ok(Vec::new());
    }
    let root = FileRoot::open(data)?.with_private_directories();
    let Snapshot::File { bytes, .. } = root.read(Path::new(SKILL_STATE), false)? else {
        return Ok(Vec::new());
    };
    let state = decode_skill_state(&bytes)?.state;
    let now = now();
    Ok(state
        .sent
        .iter()
        .rev()
        .filter(|sent| now.saturating_sub(sent.at) < LISTED_FOR)
        .filter(|sent| {
            still_holds(&state, sent, |kept, after| {
                kept.len() == after.len()
                    && kept.iter().all(|(path, hash)| {
                        after.get(path).is_some_and(|other| {
                            hash == other
                                || path == Path::new("SKILL.md")
                                    && same_but_blank_lines(&root, path, hash, other)
                        })
                    })
            })
        })
        .map(|sent| ToolChangeSentLine {
            id: sent.id.clone(),
            name: sent.name.clone(),
            tool: sent.tool.display_name().to_owned(),
            tools: names(&sent.tools),
            at: sent.at,
        })
        .collect())
}

fn names(tools: &[SavedSkillTool]) -> Vec<String> {
    tools
        .iter()
        .map(|tool| tool.display_name().to_owned())
        .collect()
}

/// Two saved copies of a SKILL.md differ only in the blank lines after the
/// front matter. One that cannot be read is a different one.
fn same_but_blank_lines(
    root: &FileRoot,
    path: &Path,
    first: &SkillBlobHash,
    second: &SkillBlobHash,
) -> bool {
    let read = |hash: &SkillBlobHash| match root.read_private(&hash.path().ok()?, None) {
        Ok(Snapshot::File { bytes, .. }) => Some(BTreeMap::from([(path.to_owned(), bytes)])),
        _ => None,
    };
    matches!((read(first), read(second)), (Some(first), Some(second))
        if crate::rulesync_routes::skill_files_equal_ignoring_blank_lines(&first, &second))
}

/// Every tool still uses the skill as it was sent. A tool's own blank lines
/// after the front matter are not a change (`same` says so): taking an edit
/// of only those saves that tool's copy as the shared one.
fn still_holds<Content>(
    state: &SkillState<Content>,
    sent: &SentEdit<Content>,
    same: impl Fn(&BTreeMap<PathBuf, Content>, &BTreeMap<PathBuf, Content>) -> bool,
) -> bool {
    !state.review_holds.contains_key(&sent.name)
        && state.kept.get(&sent.name).is_some_and(|skill| {
            skill.tools.is_empty()
                && skill
                    .shared
                    .as_ref()
                    .is_some_and(|shared| same(shared, &sent.after))
        })
}

/// Send every plain skill edit on, retaining the files the review wrote.
pub(crate) fn send_tool_edits(
    setup: &Setup,
    render: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
) -> Result<crate::rulesync_routes::PlainEditsSent> {
    let cards: Vec<String> = {
        let _lock = setup.lock_quick()?;
        let state = SkillStore::open(&setup.data)?.state;
        state
            .proposals
            .iter()
            .filter(|(_, draft)| matches!(draft.source, Candidate::Tool { .. }))
            .map(|(id, _)| id.clone())
            .filter(|id| !REFUSED.lock().is_ok_and(|refused| refused.contains(id)))
            .collect()
    };
    let mut sent = crate::rulesync_routes::PlainEditsSent::default();
    for card in cards {
        let taken = send(setup, &card, &render).or_else(|error| {
            tracing::debug!(%error, "A tool's skill edit is not sent on");
            keep_in_its_tool(setup, &card, &render)
        });
        match taken {
            Ok(written) => {
                sent.answered = true;
                sent.merge_written(written);
            }
            Err(error) => {
                tracing::debug!(%error, "A tool's skill edit stays a question");
                if let Ok(mut refused) = REFUSED.lock() {
                    if refused.len() >= MOST_REFUSED {
                        refused.clear();
                    }
                    refused.insert(card);
                }
            }
        }
    }
    sent.dedupe_written();
    Ok(sent)
}

/// Answer `card` for all tools when it is a plain change: the skill is one
/// Wenlan already gives every tool the same way, only files it has are
/// changed, nothing new can run, every tool that holds the skill gets the
/// new text and no tool gets a skill it did not have.
fn send(
    setup: &Setup,
    card: &str,
    render: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
) -> Result<Vec<String>> {
    let _lock = setup.lock()?;
    let mut store = SkillStore::open(&setup.data)?;
    let draft = store
        .state
        .proposals
        .get(card)
        .context("this skill proposal is no longer current")?;
    let Candidate::Tool {
        snapshot,
        changes: Some(changes),
        ..
    } = &draft.source
    else {
        bail!("not an edit of a delivered skill");
    };
    let name = draft.name.clone();
    ensure!(
        draft.web.is_none() && !store.state.review_holds.contains_key(&name),
        "this skill is under review"
    );
    ensure!(
        changes.removed_paths.is_empty()
            && changes.previous_modes.is_empty()
            && changes
                .changed_paths
                .iter()
                .all(|path| changes.previous.contains_key(path)),
        "the edit adds, deletes or re-permissions a file"
    );
    let tool = snapshot.tool;
    let after = snapshot.files();
    let after_modes = snapshot.modes();
    let mut earlier = after.clone();
    earlier.extend(changes.previous.clone());
    let runs = changes.changed_paths.iter().any(|path| {
        matches!(snapshot.files.get(path), Some(Snapshot::File { mode, .. }) if mode.can_run())
            || after
                .get(path)
                .is_some_and(|bytes| skill_registry::is_runnable(&path.to_string_lossy(), bytes))
    });
    ensure!(
        !runs && !crate::rulesync_routes::skill_text_adds_a_command(&earlier, &after),
        "the edit changes something that can run"
    );
    // The skill as every tool was given it: Wenlan's saved copy, or else the
    // one copy brought in from the tools.
    let (before, before_modes) = match store.state.kept.get(&name) {
        Some(skill) => {
            ensure!(skill.tools.is_empty(), "a tool has its own version");
            let enrolled = setup.enrolled_target_ids()?;
            ensure!(
                rulesync_personal::PERSONAL_TARGETS
                    .iter()
                    .filter(|target| enrolled.contains(target.id))
                    .all(|target| skill.shared_reviewed.contains(&target.tool)),
                "a connected tool has not been given this skill"
            );
            (
                skill.shared.clone().context("no shared version")?,
                skill.shared_modes.clone(),
            )
        }
        None => (
            setup
                .adopted_skill_source(&name)?
                .context("not one skill of your own that every tool shares")?,
            after_modes.clone(),
        ),
    };
    // Tools that do not have the skill are left without it.
    let enrolled = setup.enrolled_target_ids()?;
    let connected: BTreeSet<SavedSkillTool> = rulesync_personal::PERSONAL_TARGETS
        .iter()
        .filter(|target| enrolled.contains(target.id))
        .map(|target| target.tool)
        .collect();
    let trial = prepare_skill_review(
        setup,
        &mut SkillStore::open(&setup.data)?,
        card,
        Some(SavedSkillScope::Shared),
        |_| Ok(()),
        &render,
        None,
    )?;
    let without: BTreeSet<SavedSkillTool> = connected
        .iter()
        .copied()
        .filter(|&other| lacks_the_skill(&trial.preview.files, other, &name))
        .collect();
    ensure!(!without.contains(&tool), "the tool no longer has the skill");
    let holders: BTreeSet<SavedSkillTool> = connected.difference(&without).copied().collect();
    let prepared = prepare_skill_review(
        setup,
        &mut store,
        card,
        Some(SavedSkillScope::Shared),
        |_| Ok(()),
        &render,
        Some(&holders),
    )?;
    let preview = &prepared.preview;
    ensure!(
        preview.blocked.is_empty()
            && preview.cleared_overrides.is_empty()
            && prepared
                .proposal
                .changes
                .as_ref()
                .is_some_and(|changes| changes.oversized.is_empty()),
        "a tool cannot take the edit as it is"
    );
    ensure!(
        only_replaces_plain_files(&preview.files),
        "a tool would get a file it did not have, or one it can run"
    );
    let tools: Vec<SavedSkillTool> = holders
        .iter()
        .copied()
        .filter(|&other| other != tool)
        .filter(|&other| changes_for(&preview.files, other, &name).next().is_some())
        .collect();
    ensure!(
        holders.iter().any(|&other| other != tool),
        "no other tool holds this skill"
    );
    // Each tool keeps its own blank lines after the front matter, so an edit
    // of only those in the tool's own copy is taken with nothing sent. Any
    // other edit that would reach no tool stays a question: taking it would
    // leave nothing to undo.
    ensure!(
        !tools.is_empty()
            || crate::rulesync_routes::skill_files_equal_ignoring_blank_lines(&earlier, &after),
        "the edit would reach no other tool"
    );
    // The tools without the skill are not asked about it either.
    if let Some(skill) = store.state.kept.get_mut(&name) {
        skill.shared_reviewed = connected.clone();
    }
    // With nothing sent there is nothing to list or undo.
    if !tools.is_empty() {
        let at = now();
        store
            .state
            .sent
            .retain(|old| old.name != name && at.saturating_sub(old.at) < LISTED_FOR);
        store.state.sent.push(SentEdit {
            id: format!("{ID}{card}"),
            name,
            tool,
            tools,
            before,
            before_modes,
            reviewed: connected,
            after,
            after_modes,
            at,
        });
    }
    let token = prepared.preview.token.clone();
    let result = accept_skill_review(setup, store, prepared, Some(&token))
        .map_err(|error| anyhow::anyhow!("{error:?}"))?;
    Ok(match result {
        SaveSkillResult::Saved { delivery, .. } => {
            delivery.map_or_else(Vec::new, |report| report.written)
        }
        _ => Vec::new(),
    })
}

/// Answer `card` for its own tool when no other tool has the skill
/// (UX-SKILL-46): the edit is already in the only tool that uses it, so
/// there is nothing to ask and nothing to tell.
fn keep_in_its_tool(
    setup: &Setup,
    card: &str,
    render: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
) -> Result<Vec<String>> {
    let _lock = setup.lock()?;
    let mut store = SkillStore::open(&setup.data)?;
    let draft = store
        .state
        .proposals
        .get(card)
        .context("this skill proposal is no longer current")?;
    let Candidate::Tool {
        snapshot,
        changes: Some(_),
        ..
    } = &draft.source
    else {
        bail!("not an edit of a delivered skill");
    };
    let (name, tool) = (draft.name.clone(), snapshot.tool);
    ensure!(
        draft.web.is_none() && !store.state.review_holds.contains_key(&name),
        "this skill is under review"
    );
    ensure!(
        store.state.kept.get(&name).is_none_or(|skill| {
            skill.shared.is_none() && skill.tools.keys().all(|other| *other == tool)
        }),
        "Wenlan gives this skill to other tools"
    );
    // Keeping an author's skill as the tool's own stops its updates.
    ensure!(
        !setup.skill_from_an_author(&name)?,
        "the skill came from an author"
    );
    // Every other connected tool would get the whole skill as new files.
    let enrolled = setup.enrolled_target_ids()?;
    let trial = prepare_skill_review(
        setup,
        &mut SkillStore::open(&setup.data)?,
        card,
        Some(SavedSkillScope::Shared),
        |_| Ok(()),
        &render,
        None,
    )?;
    let mut worktrees = wenlan_core::rulesync_personal::DeliveryWorktrees::new(&setup.home)?;
    let mut alone = true;
    for target in rulesync_personal::PERSONAL_TARGETS
        .iter()
        .filter(|target| enrolled.contains(target.id) && target.tool != tool)
    {
        if lacks_the_skill(&trial.preview.files, target.tool, &name) {
            continue;
        }
        // A tool whose skills folder sits in a Git checkout gets nothing
        // from Wenlan. It lacks the skill when its folders can be read and
        // hold nothing under that name.
        let destination = Path::new(target.skills.destination).join(&name);
        let in_checkout = worktrees.at(&destination)?.is_some();
        let nothing_there = target.skill_roots().all(|root| {
            let root = setup.home.join(root);
            let entry = std::fs::symlink_metadata(root.join(&name));
            match std::fs::symlink_metadata(&root) {
                Ok(folder) if folder.is_dir() => {
                    entry.is_err_and(|error| error.kind() == ErrorKind::NotFound)
                }
                // A legacy folder that was never there holds nothing.
                Err(error) if error.kind() == ErrorKind::NotFound => {
                    root != setup.home.join(target.skills.destination)
                }
                _ => false,
            }
        });
        if !(in_checkout && nothing_there) {
            alone = false;
            break;
        }
    }
    ensure!(alone, "another tool has this skill");
    let prepared = prepare_skill_review(
        setup,
        &mut store,
        card,
        Some(SavedSkillScope::Tool { tool }),
        |_| Ok(()),
        &render,
        None,
    )?;
    ensure!(
        prepared.preview.blocked.is_empty() && prepared.preview.cleared_overrides.is_empty(),
        "the tool cannot keep the edit as it is"
    );
    // The person's files stay exactly as they wrote them, also where Wenlan
    // would lay the skill's text out differently: the edit becomes the
    // tool's own version and the delivery records the files as found, so a
    // later restore still knows them.
    let mut prepared = prepared;
    ensure!(
        prepared.delivery.leave_files_as_found(),
        "the tool cannot keep the edit as it is"
    );
    let token = prepared.preview.token.clone();
    let result = accept_skill_review(setup, store, prepared, Some(&token))
        .map_err(|error| anyhow::anyhow!("{error:?}"))?;
    Ok(match result {
        SaveSkillResult::Saved { delivery, .. } => {
            delivery.map_or_else(Vec::new, |report| report.written)
        }
        _ => Vec::new(),
    })
}

/// `tool` does not have the skill: a plan for all tools would give it the
/// skill's `SKILL.md`, and every file with it, as new files.
fn lacks_the_skill(files: &[SkillDeliveryChange], tool: SavedSkillTool, name: &str) -> bool {
    let mut planned = changes_for(files, tool, name).peekable();
    planned.peek().is_some()
        && changes_for(files, tool, name)
            .any(|file| file.path.ends_with(&format!("/{name}/SKILL.md")))
        && planned.all(|file| file.before.is_none())
}

/// The planned changes under `tool`'s folder of the skill.
fn changes_for<'a>(
    files: &'a [SkillDeliveryChange],
    tool: SavedSkillTool,
    name: &'a str,
) -> impl Iterator<Item = &'a SkillDeliveryChange> {
    files.iter().filter(move |file| {
        rulesync_personal::PERSONAL_TARGETS
            .iter()
            .filter(|target| target.tool == tool)
            .flat_map(|target| target.skill_roots())
            .any(|root| file.path.starts_with(&format!("{root}/{name}/")))
    })
}

/// Every planned change puts new text in a file the tool already has and
/// cannot run. A folder the tool already has may get its usual permissions
/// back (a copy Wenlan made by sharing starts private): that adds nothing.
fn only_replaces_plain_files(files: &[SkillDeliveryChange]) -> bool {
    let folder =
        |entry: &Option<SkillDeliveryFile>| entry.as_ref().is_some_and(|entry| entry.directory);
    let plain = |entry: &Option<SkillDeliveryFile>| {
        entry.as_ref().is_some_and(|entry| {
            let runs = cfg!(unix)
                && u32::from_str_radix(&entry.permissions, 8)
                    .map_or(true, |mode| mode & 0o111 != 0);
            !entry.directory && !runs
        })
    };
    files.iter().all(|file| {
        file.renamed_from.is_none()
            && (plain(&file.before) && plain(&file.after)
                || folder(&file.before) && folder(&file.after))
    })
}

/// Give the other tools the earlier skill back. The edit stays in the tool
/// it was made in, as that tool's own version.
pub(crate) fn undo_sent_edit(
    setup: &Setup,
    id: &str,
    render: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
) -> Result<SkillUpdateTaken> {
    let _lock = setup.lock()?;
    let mut store = SkillStore::open(&setup.data)?;
    let at = store
        .state
        .sent
        .iter()
        .position(|sent| sent.id == id)
        .context(NOT_UNDOABLE)?;
    let sent = store.state.sent.remove(at);
    ensure!(
        still_holds(
            &store.state,
            &sent,
            crate::rulesync_routes::skill_files_equal_ignoring_blank_lines
        ),
        "The skill changed since, so {NOT_UNDOABLE}"
    );
    let own = SavedSkillScope::Tool { tool: sent.tool };
    store.state.keep(
        &sent.name,
        SavedSkillScope::Shared,
        sent.before,
        sent.before_modes,
    );
    store
        .state
        .keep(&sent.name, own, sent.after, sent.after_modes);
    // Only the tools the edit went to: a tool connected since is not given
    // the skill by an undo.
    let sources = rulesync_personal::PERSONAL_TARGETS
        .iter()
        .filter(|target| target.tool == sent.tool || sent.tools.contains(&target.tool))
        .map(|target| {
            (
                target.tool,
                store.state.sources_matching(target.tool, Some(&sent.name)),
            )
        })
        .collect();
    let delivery = setup.plan_skill_review(
        &sources,
        &store.state.approved_local,
        &BTreeSet::new(),
        render,
    )?;
    ensure!(
        delivery.report.blocked.is_empty(),
        "A tool changed its copy since, so {NOT_UNDOABLE} ({})",
        delivery.report.blocked.join("; ")
    );
    ensure!(
        only_replaces_plain_files(&delivery.changes()),
        "A tool no longer has the skill, so {NOT_UNDOABLE}"
    );
    // A failure from here leaves the line listed; Undo again finishes it.
    store
        .state
        .mark_reviewed(&sent.name, SavedSkillScope::Shared, delivery.tools.clone());
    // The tools that were not asked about the skill before are not now.
    if let Some(skill) = store.state.kept.get_mut(&sent.name) {
        skill.shared_reviewed = sent.reviewed;
    }
    store
        .state
        .mark_reviewed(&sent.name, own, delivery.tools.clone());
    setup.apply_skill_review(delivery)?;
    store.save()?;
    Ok(SkillUpdateTaken {
        name: sent.name,
        to: sent.tool.display_name().to_owned(),
        tools: names(&sent.tools),
    })
}
