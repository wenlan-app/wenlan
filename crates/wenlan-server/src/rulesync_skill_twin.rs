// SPDX-License-Identifier: Apache-2.0
//! One skill that several tools each keep as their own copy (UX-SKILL-53).
//!
//! Copies with the same reading are one skill already in sync and ask
//! nothing. Copies that differ are one card for the skill, with the newest
//! copy as its text; the person uses it everywhere those tools hold the
//! skill, or keeps each tool's own.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use anyhow::Result;
use serde::{Deserialize, Serialize};
use wenlan_core::rulesync_personal::{fingerprint, DeliveryWorktrees};
use wenlan_core::rulesync_skill::{self as skills, same_skill_reading};
use wenlan_core::skill_registry;
use wenlan_types::rulesync::RulesSetupCode as Code;
use wenlan_types::rulesync_skill::{
    SavedSkillScope, SavedSkillTool, SkillProposal, SkillTwin, PENDING_SKILLS_COMMAND,
};

use super::{Candidate, Draft, ManagedSkill, SkillHome, SkillState, MAX_AGENT_PROPOSALS};

/// A tool's own copy of the skill, as another tool's draft sees it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct TwinCopy {
    pub tool: SavedSkillTool,
    pub folder: PathBuf,
    /// Fingerprint of the copy as read; accepting checks it is unchanged.
    pub hash: String,
    /// Its text differs from the newest copy's, after what a person never
    /// sees is left out.
    pub differs: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct TwinInfo {
    /// What "Keep each tool's own" remembers: a change to any copy asks again.
    pub key: String,
    /// The other tools' copies, newest first.
    pub copies: Vec<TwinCopy>,
    /// The person says which text every tool gets: two tools changed the
    /// skill differently, or they chose to keep each tool's own before.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub asks: bool,
    /// One tool changed the skill since Wenlan last saw each copy, so its
    /// text replaces the older ones even where those differ.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub one_edit: bool,
}

impl TwinInfo {
    /// Every tool that holds the skill, the draft's own tool included.
    pub(super) fn holders(&self, own: SavedSkillTool) -> BTreeSet<SavedSkillTool> {
        self.copies
            .iter()
            .map(|copy| copy.tool)
            .chain([own])
            .collect()
    }
}

/// A new skill folder found in a tool, read in this pass.
pub(super) struct OwnCopy {
    pub folder: PathBuf,
    pub tool: SavedSkillTool,
    pub current: ManagedSkill,
}

/// When the copy was last changed: its newest file, in milliseconds.
fn modified(home: &Path, copy: &OwnCopy) -> u64 {
    copy.current
        .files
        .keys()
        .filter_map(|path| std::fs::metadata(home.join(&copy.folder).join(path)).ok())
        .filter_map(|metadata| metadata.modified().ok())
        .filter_map(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|time| u64::try_from(time.as_millis()).unwrap_or(0))
        .max()
        .unwrap_or(0)
}

/// What a group of copies of one new skill comes to.
pub(super) enum Settled {
    /// The copies read the same, were kept as they are, or became one card.
    Done,
    /// Not one card: each copy is taken the way a lone copy is, and the
    /// copies that were not settled come back.
    Alone(Vec<OwnCopy>),
}

/// What "Keep each tool's own" remembers of these copies.
fn kept_key(name: &str, copies: &[(u64, OwnCopy)]) -> Result<String> {
    let mut texts = Vec::new();
    for (_, copy) in copies {
        texts.push((&copy.folder, fingerprint(&copy.current.files())?));
    }
    texts.sort();
    fingerprint(&(name, texts))
}

/// What "Keep each tool's own" remembers of the skill itself: a later change
/// to a copy asks, and is never sent on by itself.
pub(super) fn keeps_own_key(name: &str) -> Result<String> {
    fingerprint(&("keeps each tool's own", name))
}

/// Whether something in this copy can run on the person's computer.
fn runs(copy: &ManagedSkill) -> bool {
    copy.files()
        .iter()
        .any(|(path, bytes)| skill_registry::is_runnable(&path.to_string_lossy(), bytes))
        || copy.modes().files.values().any(|mode| mode.can_run())
}

/// The skills taken in from the tools' folders.
#[derive(Default)]
pub(crate) struct TakenIn {
    /// Those with an author's page to follow.
    pub authored: BTreeSet<String>,
    /// The text each folder held when it was taken in.
    pub texts: BTreeMap<PathBuf, BTreeMap<PathBuf, Vec<u8>>>,
}

/// Edits of one skill in more than one copy that Wenlan cannot send on or ask
/// about one by one: each was a card of its own, and a yes to any one was
/// refused by the other copies. They are one draft, the newest copy's
/// (UX-SKILL-53): sent on by itself when one tool changed the skill, a
/// question when two changed it differently. A skill Wenlan holds from an
/// author (`theirs`) is not touched here.
pub(super) fn settle_taken_in(
    state: &mut SkillState,
    home: &Path,
    managed: &BTreeMap<PathBuf, ManagedSkill>,
    taken_in: &TakenIn,
    theirs: &BTreeSet<String>,
    blocked: &mut BTreeMap<PathBuf, (Code, String)>,
    covered: &mut BTreeSet<PathBuf>,
) -> Result<()> {
    let names: BTreeSet<String> = state
        .proposals
        .iter()
        .filter(|(id, draft)| {
            let is_edit =
                matches!(&draft.source, Candidate::Tool { changes, .. } if changes.is_some());
            is_edit
                && draft.twin.is_none()
                && !state.quiet.contains(*id)
                && !state.review_holds.contains_key(&draft.name)
                && !theirs.contains(&draft.name)
                && !taken_in.authored.contains(&draft.name)
        })
        .map(|(_, draft)| draft.name.clone())
        .collect();
    if names.is_empty() {
        return Ok(());
    }
    let scanning = SkillHome::open(home)?;
    'skills: for name in names {
        let kept = state.kept.get(&name);
        let shared = kept.is_some_and(|kept| kept.shared.is_some());
        // A tool given its own version, or the only one with the skill.
        if kept.is_some_and(|kept| {
            if shared {
                !kept.tools.is_empty()
            } else {
                kept.tools.len() < 2
            }
        }) {
            continue;
        }
        let kept_for_each = kept.is_some() && !shared;
        let mut folders: BTreeMap<PathBuf, SavedSkillTool> = managed
            .iter()
            .filter(|(folder, _)| folder.file_name().is_some_and(|leaf| *leaf == *name))
            .map(|(folder, skill)| (folder.clone(), skill.tool))
            .collect();
        // Each copy as Wenlan last saw it: what it wrote there, or else what
        // it took in. A copy it never took in has none.
        let seen: BTreeMap<PathBuf, BTreeMap<PathBuf, Vec<u8>>> = folders
            .keys()
            .filter_map(|folder| {
                let written = managed.get(folder).map(ManagedSkill::files);
                let text = written
                    .filter(|files| files.contains_key(Path::new("SKILL.md")))
                    .or_else(|| taken_in.texts.get(folder).cloned())?;
                Some((folder.clone(), text))
            })
            .collect();
        let mut drafts = Vec::new();
        for (id, draft) in &state.proposals {
            if let (
                true,
                Candidate::Tool {
                    folder, snapshot, ..
                },
            ) = (draft.name == name, &draft.source)
            {
                drafts.push(id.clone());
                folders.insert(folder.clone(), snapshot.tool);
            }
        }
        // One this cannot settle whole keeps a card for each copy, as before:
        // a copy that can't be read or can run, one with a file the others
        // lack, or a tool with two folders.
        let mut copies = Vec::new();
        let mut tools = BTreeSet::new();
        for (folder, tool) in folders {
            let current = match scanning.package(&folder, tool) {
                Ok(Some(current)) => current,
                // The person took it out of this tool.
                Ok(None) => continue,
                Err(_) => continue 'skills,
            };
            // The person left this tool's copy as it is.
            if state.ignored.get(&folder) == Some(&fingerprint(&current)?) {
                continue;
            }
            if runs(&current) || !tools.insert(tool) {
                continue 'skills;
            }
            copies.push((
                0,
                OwnCopy {
                    folder,
                    tool,
                    current,
                },
            ));
        }
        // A file only some copies have would stay behind and ask again.
        let names = |copy: &OwnCopy| copy.current.files().into_keys().collect::<Vec<_>>();
        if copies.len() < 2
            || copies
                .windows(2)
                .any(|pair| names(&pair[0].1) != names(&pair[1].1))
        {
            continue;
        }
        let keeps_own = state.kept_twins.contains(&kept_key(&name, &copies)?);
        let copies: Vec<OwnCopy> = copies.into_iter().map(|(_, copy)| copy).collect();
        let all_same = copies
            .windows(2)
            .all(|pair| same_skill_reading(&pair[0].current.files(), &pair[1].current.files()));
        // The copies changed since, and those Wenlan never took in.
        let mut edited: Vec<&OwnCopy> = Vec::new();
        let mut never_seen: Vec<&OwnCopy> = Vec::new();
        for copy in &copies {
            match seen.get(&copy.folder) {
                Some(seen) if same_skill_reading(seen, &copy.current.files()) => {}
                Some(_) => edited.push(copy),
                None => never_seen.push(copy),
            }
        }
        let one_text = |copies: &[&OwnCopy]| {
            copies
                .windows(2)
                .all(|pair| same_skill_reading(&pair[0].current.files(), &pair[1].current.files()))
        };
        let one_way = one_text(&edited);
        // A copy left out, or gone, says nothing about the others.
        let texts: Vec<_> = copies
            .iter()
            .filter_map(|copy| seen.get(&copy.folder))
            .collect();
        let was_one = texts
            .windows(2)
            .all(|pair| same_skill_reading(pair[0], pair[1]));
        if one_way && (shared || kept.is_none() && was_one && never_seen.is_empty()) {
            // One skill the tools share: an edit of it goes on as in UX-SKILL-45.
            continue;
        }
        let editors: BTreeSet<SavedSkillTool> = edited.iter().map(|copy| copy.tool).collect();
        let one_edit = one_way
            && !edited.is_empty()
            && one_text(&never_seen)
            && (was_one || !kept_for_each)
            && !state.kept_twins.contains(&keeps_own_key(&name)?);
        let before: Vec<(String, Draft)> = drafts
            .into_iter()
            .filter_map(|id| state.proposals.remove(&id).map(|draft| (id, draft)))
            .collect();
        if keeps_own || all_same || edited.is_empty() && never_seen.is_empty() {
            // The person chose to keep each tool's own, made them all the
            // same, or only laid one out another way: nothing to ask. Delivery
            // still leaves the folders alone.
            covered.extend(copies.into_iter().map(|copy| copy.folder));
            continue;
        }
        settle(state, home, &name, copies, blocked, covered)?;
        let mut one_card = false;
        let own: Vec<String> = state
            .proposals
            .iter()
            .filter(|(_, draft)| draft.name == name && draft.twin.is_some())
            .map(|(id, _)| id.clone())
            .collect();
        for id in own {
            let Some(mut draft) = state.proposals.remove(&id) else {
                continue;
            };
            let from_an_editor =
                matches!(draft.scope, SavedSkillScope::Tool { tool } if editors.contains(&tool));
            if let Some(twin) = &mut draft.twin {
                twin.one_edit = one_edit && from_an_editor;
                twin.asks = !twin.one_edit;
                one_card = true;
            }
            state.proposals.insert(fingerprint(&draft)?, draft);
        }
        if !one_card {
            state.proposals.extend(before);
        }
    }
    Ok(())
}

/// Settle the copies of `name` that tools hold as their own.
pub(super) fn settle(
    state: &mut SkillState,
    home: &Path,
    name: &str,
    copies: Vec<OwnCopy>,
    blocked: &mut BTreeMap<PathBuf, (Code, String)>,
    covered: &mut BTreeSet<PathBuf>,
) -> Result<Settled> {
    // One copy for each tool: its newest folder. A tool's other folder is
    // taken as it was before.
    let mut by_tool: BTreeMap<SavedSkillTool, OwnCopy> = BTreeMap::new();
    let mut spare = Vec::new();
    for copy in copies {
        match by_tool.remove(&copy.tool) {
            Some(held) if modified(home, &held) >= modified(home, &copy) => {
                by_tool.insert(held.tool, held);
                spare.push(copy);
            }
            Some(held) => {
                by_tool.insert(copy.tool, copy);
                spare.push(held);
            }
            None => {
                by_tool.insert(copy.tool, copy);
            }
        }
    }
    if by_tool.len() < 2 {
        spare.extend(by_tool.into_values());
        return Ok(Settled::Alone(spare));
    }
    // Newest first; the same moment goes to the tool listed first.
    let mut ranked: Vec<(u64, OwnCopy)> = by_tool
        .into_values()
        .map(|copy| (modified(home, &copy), copy))
        .collect();
    ranked.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.tool.cmp(&b.1.tool)));
    // A copy Wenlan cannot write (a Git checkout, a linked folder) cannot be
    // brought along; each copy is then taken the way a lone copy is.
    let mut worktrees = DeliveryWorktrees::new(home)?;
    for (_, copy) in &ranked {
        let linked = copy.folder.ancestors().any(|path| {
            !path.as_os_str().is_empty()
                && std::fs::symlink_metadata(home.join(path))
                    .is_ok_and(|metadata| metadata.is_symlink())
        });
        if linked || worktrees.at(&copy.folder)?.is_some() {
            spare.extend(ranked.into_iter().map(|(_, copy)| copy));
            return Ok(Settled::Alone(spare));
        }
    }
    let newest_files = ranked[0].1.current.files();
    let differs: Vec<bool> = ranked
        .iter()
        .map(|(_, copy)| !same_skill_reading(&newest_files, &copy.current.files()))
        .collect();
    if !differs.iter().any(|&differs| differs) {
        // One skill, already in sync: nothing to ask, nothing to write.
        return Ok(Settled::Alone(spare));
    }
    let key = kept_key(name, &ranked)?;
    if state.kept_twins.contains(&key) {
        return Ok(Settled::Alone(spare));
    }
    // When any copy runs something, each is asked about the way a lone copy is.
    if ranked.iter().any(|(_, copy)| runs(&copy.current))
        || skills::preview(name, &newest_files).is_err()
    {
        spare.extend(ranked.into_iter().map(|(_, copy)| copy));
        return Ok(Settled::Alone(spare));
    }
    if state.waiting() >= MAX_AGENT_PROPOSALS * 2 {
        for (_, copy) in &ranked {
            blocked.insert(
                copy.folder.clone(),
                (
                    Code::SkillQueueFull,
                    format!("The skill review queue is full. Review some entries with `{PENDING_SKILLS_COMMAND}`, then sync again."),
                ),
            );
        }
        return Ok(Settled::Done);
    }
    let mut ranked = ranked.into_iter().zip(differs);
    let ((_, newest), _) = ranked.next().expect("two copies");
    let mut others = Vec::new();
    for ((_, copy), differs) in ranked {
        // Held back like the newest, but the report gives one reason a card.
        covered.insert(copy.folder.clone());
        blocked.insert(
            copy.folder.clone(),
            (
                Code::ReviewNeeded,
                format!(
                    "Skill changes need your approval. Run `{PENDING_SKILLS_COMMAND}` to review them."
                ),
            ),
        );
        others.push(TwinCopy {
            tool: copy.tool,
            hash: fingerprint(&copy.current)?,
            folder: copy.folder,
            differs,
        });
    }
    blocked.insert(
        newest.folder.clone(),
        (
            Code::ReviewNeeded,
            format!(
                "Skill changes need your approval. Run `{PENDING_SKILLS_COMMAND}` to review them."
            ),
        ),
    );
    let draft = Draft {
        name: name.into(),
        scope: SavedSkillScope::Tool { tool: newest.tool },
        base: state.revision(name)?,
        source: Candidate::Tool {
            folder: newest.folder,
            snapshot: newest.current,
            changes: None,
        },
        web: None,
        twin: Some(TwinInfo {
            key,
            copies: others,
            asks: state.kept_twins.contains(&keeps_own_key(name)?),
            one_edit: false,
        }),
        same: Vec::new(),
    };
    state.proposals.insert(fingerprint(&draft)?, draft);
    Ok(Settled::Done)
}

/// The card as the person sees it: who is newer, and what the newer copy
/// changes against the next one.
pub(super) fn show(setup_home: &Path, draft: &Draft, proposal: &mut SkillProposal) {
    let (Some(twin), SavedSkillScope::Tool { tool }) = (&draft.twin, draft.scope) else {
        return;
    };
    let Candidate::Tool { .. } = &draft.source else {
        return;
    };
    proposal.twin = Some(SkillTwin {
        newer: tool,
        // Every other tool that holds the skill, copies that read the same
        // as the newer one included: the card is about all of them.
        older: twin.copies.iter().map(|copy| copy.tool).collect(),
    });
    // What the newer copy changes against the next different one, when that
    // copy is still as it was read.
    let Some(older) = twin.copies.iter().find(|copy| copy.differs) else {
        return;
    };
    let Ok(home) = SkillHome::open(setup_home) else {
        return;
    };
    let Ok(Some(read)) = home.package(&older.folder, older.tool) else {
        return;
    };
    if fingerprint(&read).ok().as_deref() != Some(older.hash.as_str()) {
        return;
    }
    let before = read.files();
    proposal.files.retain(|file| {
        before.get(Path::new(&file.path)).map(Vec::as_slice)
            != file.text.as_deref().map(str::as_bytes)
    });
    for file in &mut proposal.files {
        let old = before
            .get(Path::new(&file.path))
            .and_then(|bytes| std::str::from_utf8(bytes).ok());
        if let (Some(old), Some(new)) = (old, file.text.as_deref()) {
            let diff =
                wenlan_core::rulesync_personal::describe_personal_file_change(&file.path, old, new);
            file.diff = Some(skill_registry::printable(&diff).replace('\t', "<U+0009>"));
        }
    }
}

/// The copies' own folders must still read as they did when the card was made.
pub(super) fn unchanged_copies(
    home: &Path,
    twin: &TwinInfo,
) -> Result<Vec<(PathBuf, ManagedSkill)>> {
    unchanged_same(home, &twin.copies)
}

/// These copies' folders must still read as they did when the card was made.
pub(super) fn unchanged_same(
    home: &Path,
    copies: &[TwinCopy],
) -> Result<Vec<(PathBuf, ManagedSkill)>> {
    if copies.is_empty() {
        return Ok(Vec::new());
    }
    let scanning = SkillHome::open(home)?;
    let mut read = Vec::new();
    for copy in copies {
        let current = scanning.package(&copy.folder, copy.tool)?;
        let Some(current) = current
            .filter(|current| fingerprint(current).ok().as_deref() == Some(copy.hash.as_str()))
        else {
            anyhow::bail!(
                "a tool edited this skill again. Run `wenlan rules status --sync` to review the current files"
            );
        };
        read.push((copy.folder.clone(), current));
    }
    Ok(read)
}
