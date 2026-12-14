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
    let mut texts = Vec::new();
    for (_, copy) in &ranked {
        texts.push((&copy.folder, fingerprint(&copy.current.files())?));
    }
    texts.sort();
    let key = fingerprint(&(name, texts))?;
    if state.kept_twins.contains(&key) {
        return Ok(Settled::Alone(spare));
    }
    // When any copy runs something, each is asked about the way a lone copy is.
    let runs = |snapshot: &ManagedSkill| {
        snapshot
            .files()
            .iter()
            .any(|(path, bytes)| skill_registry::is_runnable(&path.to_string_lossy(), bytes))
            || snapshot.modes().files.values().any(|mode| mode.can_run())
    };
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
