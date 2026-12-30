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
    SavedSkillScope, SavedSkillTool, SkillProposal, SkillTwin, SkillWording, PENDING_SKILLS_COMMAND,
};
use wenlan_types::text_change::all_text_changes;

use super::{sent, Candidate, Draft, ManagedSkill, SkillHome, SkillState, MAX_AGENT_PROPOSALS};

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
    /// The tools whose copy changed since Wenlan last saw it, or that it never
    /// saw. Empty when it never took any of the copies in.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub edited: BTreeSet<SavedSkillTool>,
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
        let unseen: BTreeSet<SavedSkillTool> = never_seen.iter().map(|copy| copy.tool).collect();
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
                twin.edited = editors.union(&unseen).copied().collect();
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
            edited: BTreeSet::new(),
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
    let (wordings, all_said) = wordings(setup_home, draft, twin).unwrap_or_default();
    proposal.twin = Some(SkillTwin {
        newer: tool,
        // Every other tool that holds the skill, copies that read the same
        // as the newer one included: the card is about all of them.
        older: twin.copies.iter().map(|copy| copy.tool).collect(),
        wordings,
        all_said,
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

type SkillText = BTreeMap<PathBuf, Vec<u8>>;

/// Sentences of one text a question lists; the rest are counted.
const WORDS_IN_A_QUESTION: usize = 5;

/// What stands before a list item's words: "- ", "* ", "+ ", "1. " or "1) ",
/// with up to three spaces before it. `None` on any other line, and where so
/// many spaces follow that the words are code.
fn list_mark(line: &str) -> Option<&str> {
    let item = line.trim_start_matches(' ');
    let numbered = item.trim_start_matches(|c: char| c.is_ascii_digit());
    let after = match item.chars().next()? {
        '-' | '*' | '+' => &item[1..],
        c if c.is_ascii_digit() && numbered.starts_with(['.', ')']) => &numbered[1..],
        _ => return None,
    };
    let words = after.trim_start_matches(' ');
    let spaces = after.len() - words.len();
    let is_item = line.len() - item.len() < 4 && !words.is_empty() && (1..5).contains(&spaces);
    is_item.then(|| &line[..line.len() - words.len()])
}

/// [`says_it_all`] for two texts that differ only in the words of list items:
/// character for character the same but for items with the same mark on the
/// same line, whose sentences stand in the same places. Never for a text with
/// a code block, whose words are no sentences, or a change in the header.
fn items_say_it_all(texts: [(&str, &[String]); 2]) -> bool {
    let bodies = [header_and_body(texts[0].0), header_and_body(texts[1].0)];
    let [Some((above, first)), Some((other_above, second))] = bodies else {
        return false;
    };
    // Code marks anywhere, or Windows line ends that would move the header.
    let unsure = |text: &str| ["```", "~~~", "\r"].iter().any(|mark| text.contains(mark));
    if texts.iter().any(|(text, _)| unsure(text)) {
        return false;
    }
    let [one, two] = [first, second].map(|body| body.split('\n').collect::<Vec<_>>());
    if above != other_above || one.len() != two.len() {
        return false;
    }
    // The sentences of an item, or `None` when they leave something out.
    let sentences = |item: &str, mark: &str| -> Option<Vec<String>> {
        let words = &item[mark.len()..];
        let said: Vec<String> = all_text_changes("", words, usize::MAX)
            .into_iter()
            .filter_map(|change| change.new)
            .collect();
        (said.join(" ") == words).then_some(said)
    };
    let mut own = [Vec::new(), Vec::new()];
    for (one, two) in one.into_iter().zip(two).filter(|(one, two)| one != two) {
        let Some(mark) = list_mark(one).filter(|mark| list_mark(two) == Some(*mark)) else {
            return false;
        };
        let (Some(one), Some(two)) = (sentences(one, mark), sentences(two, mark)) else {
            return false;
        };
        if one.len() != two.len() {
            return false;
        }
        for (one, two) in one.into_iter().zip(two).filter(|(one, two)| one != two) {
            own[0].push(one);
            own[1].push(two);
        }
    }
    own[0] == texts[0].1 && own[1] == texts[1].1
}

/// Everything down to the line that ends a `SKILL.md`'s header, and the text
/// under it. `None` without a plain header.
fn header_and_body(skill_md: &str) -> Option<(&str, &str)> {
    let front = skill_md.strip_prefix("---\n")?;
    let ends = "\n---\n";
    let body = 4 + front.find(ends)? + ends.len();
    Some(skill_md.split_at(body))
}

/// Whether `says`, the words listed for each of two texts, are the whole
/// difference: every other line is the same and in the same place, and where
/// both have words of their own these stand in the same places, such as under
/// the same heading. Markdown marks, code and moved lines are not in the
/// words, so they make it false.
fn says_it_all(texts: [(&str, &[String]); 2]) -> bool {
    let lines = |at: usize| -> Vec<&str> { texts[at].0.lines().map(str::trim_end).collect() };
    let [first, second] = [lines(0), lines(1)];
    let only = |own: &[&str], other: &[&str]| -> Vec<String> {
        let own = own.iter().filter(|line| !other.contains(line));
        own.map(|line| line.to_string()).collect()
    };
    let same = |own: &[&str], other: &[&str]| -> Vec<String> {
        let own = own.iter().filter(|line| other.contains(line));
        own.map(|line| line.to_string()).collect()
    };
    // The other lines, with a gap for each own one. A single run of own ones
    // is one gap, whatever its length.
    let places = |own: &[&str], other: &[&str]| -> Vec<Option<String>> {
        let own = own.iter();
        let each: Vec<_> = own
            .map(|line| other.contains(line).then(|| line.to_string()))
            .collect();
        let mut runs = each.clone();
        runs.dedup_by(|next, last| next.is_none() && last.is_none());
        let single = runs.iter().filter(|line| line.is_none()).count() == 1;
        if single {
            runs
        } else {
            each
        }
    };
    let one_sided = texts.iter().any(|(_, says)| says.is_empty());
    (one_sided || places(&first, &second) == places(&second, &first))
        && only(&first, &second) == texts[0].1
        && only(&second, &first) == texts[1].1
        && same(&first, &second) == same(&second, &first)
}

/// Every different text of the skill in its own words, the newest first. When
/// two tools changed theirs, only those: a copy nobody touched is no choice.
/// Nothing when a text differs only in ways these words do not show. The flag
/// is [`SkillTwin::all_said`].
fn wordings(home: &Path, draft: &Draft, twin: &TwinInfo) -> Result<(Vec<SkillWording>, bool)> {
    let Candidate::Tool { snapshot, .. } = &draft.source else {
        return Ok((Vec::new(), false));
    };
    let mut texts: Vec<(Vec<SavedSkillTool>, SkillText)> =
        vec![(vec![snapshot.tool], snapshot.files())];
    for (_, copy) in unchanged_copies(home, twin)? {
        let files = copy.files();
        match texts
            .iter_mut()
            .find(|(_, known)| same_skill_reading(known, &files))
        {
            Some((tools, _)) => tools.push(copy.tool),
            None => texts.push((vec![copy.tool], files)),
        }
    }
    let edited = |(tools, _): &(Vec<SavedSkillTool>, SkillText)| {
        tools.iter().any(|tool| twin.edited.contains(tool))
    };
    if texts.iter().filter(|text| edited(text)).count() > 1 {
        texts.retain(edited);
    }
    if texts.len() < 2 {
        return Ok((Vec::new(), false));
    }
    let words = |files: &SkillText| {
        files
            .get(Path::new("SKILL.md"))
            .map(|bytes| sent::words_of(&String::from_utf8_lossy(bytes)))
            .unwrap_or_default()
    };
    let wordings: Vec<SkillWording> = texts
        .iter()
        .enumerate()
        .map(|(at, (tools, files))| {
            // The newest text against the next one, each other against the newest.
            let against = &texts[usize::from(at == 0)].1;
            let changes = all_text_changes(&words(against), &words(files), usize::MAX);
            let printable = |text: &String| skill_registry::printable(text);
            let mut says: Vec<String> = changes
                .iter()
                .filter_map(|change| change.new.as_ref().map(printable))
                .collect();
            let mut lacks: Vec<String> = Vec::new();
            if says.is_empty() {
                lacks = changes
                    .iter()
                    .filter_map(|change| change.old.as_ref().map(printable))
                    .collect();
            }
            let more = (says.len() + lacks.len()).saturating_sub(WORDS_IN_A_QUESTION);
            says.truncate(WORDS_IN_A_QUESTION);
            lacks.truncate(WORDS_IN_A_QUESTION);
            let paths: BTreeSet<&PathBuf> = files.keys().chain(against.keys()).collect();
            SkillWording {
                tools: tools.clone(),
                says,
                lacks,
                more,
                other_files: paths
                    .into_iter()
                    .filter(|path| path.as_path() != Path::new("SKILL.md"))
                    .filter(|path| files.get(*path) != against.get(*path))
                    .map(|path| {
                        skill_registry::printable(&path.to_string_lossy().replace('\\', "/"))
                    })
                    .collect(),
            }
        })
        .collect();
    let each_says = wordings
        .iter()
        .all(|one| !(one.says.is_empty() && one.lacks.is_empty() && one.other_files.is_empty()));
    if !each_says {
        return Ok((Vec::new(), false));
    }
    let whole = |files: &SkillText| -> String {
        let file = files.get(Path::new("SKILL.md"));
        file.map(|bytes| String::from_utf8_lossy(bytes).into_owned())
            .unwrap_or_default()
    };
    let complete = match (texts.as_slice(), wordings.as_slice()) {
        ([(_, one), (_, two)], [first, second]) => {
            let bare = |one: &SkillWording| one.more == 0 && one.other_files.is_empty();
            let raw = (whole(one), whole(two));
            let (one, two) = (words(one), words(two));
            bare(first)
                && bare(second)
                && (says_it_all([(&one, &first.says), (&two, &second.says)])
                    || items_say_it_all([(&raw.0, &first.says), (&raw.1, &second.says)]))
        }
        _ => false,
    };
    Ok((wordings, complete))
}

/// The same question with `tool`'s copy as the text every holder gets. `None`
/// when `tool` is not one of the other copies.
pub(super) fn picked(home: &Path, draft: &Draft, tool: SavedSkillTool) -> Result<Option<Draft>> {
    let (
        Some(twin),
        Candidate::Tool {
            folder, snapshot, ..
        },
    ) = (&draft.twin, &draft.source)
    else {
        return Ok(None);
    };
    let Some(at) = twin.copies.iter().position(|copy| copy.tool == tool) else {
        return Ok(None);
    };
    let (picked_folder, current) =
        unchanged_same(home, std::slice::from_ref(&twin.copies[at]))?.remove(0);
    let files = current.files();
    let mut twin = twin.clone();
    twin.copies[at] = TwinCopy {
        tool: snapshot.tool,
        folder: folder.clone(),
        hash: fingerprint(snapshot)?,
        differs: true,
    };
    let scanning = SkillHome::open(home)?;
    for copy in &mut twin.copies {
        copy.differs = scanning
            .package(&copy.folder, copy.tool)?
            .is_none_or(|held| !same_skill_reading(&files, &held.files()));
    }
    Ok(Some(Draft {
        scope: SavedSkillScope::Tool { tool },
        source: Candidate::Tool {
            folder: picked_folder,
            snapshot: current,
            changes: None,
        },
        twin: Some(twin),
        ..draft.clone()
    }))
}

/// The copies' own folders must still read as they did when the card was made.
pub(super) fn unchanged_copies(
    home: &Path,
    twin: &TwinInfo,
) -> Result<Vec<(PathBuf, ManagedSkill)>> {
    unchanged_same(home, &twin.copies)
}

/// The copies of an answer that was cut off: each as it was when the card was
/// made, or already holding `picked`. Any other text is a new edit.
pub(super) fn unfinished_copies(
    home: &Path,
    twin: &TwinInfo,
    picked: &ManagedSkill,
) -> Result<Vec<(PathBuf, ManagedSkill)>> {
    let scanning = SkillHome::open(home)?;
    let picked = picked.files();
    let mut read = Vec::new();
    for copy in &twin.copies {
        let current = scanning.package(&copy.folder, copy.tool)?;
        let Some(current) = current.filter(|current| {
            same_skill_reading(&picked, &current.files())
                || fingerprint(current).ok().as_deref() == Some(copy.hash.as_str())
        }) else {
            anyhow::bail!(
                "a tool's copy changed while the answer was being written. Run `wenlan rules restore` to undo the setup, then set it up again"
            );
        };
        read.push((copy.folder.clone(), current));
    }
    Ok(read)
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

#[cfg(test)]
mod tests {
    use super::says_it_all;

    #[test]
    fn ux_skill_53_words_say_it_all_only_when_every_other_line_is_the_same() {
        let said = |text: &str| vec![text.to_owned()];
        let (one, two) = (said("Four sentences."), said("Two drawings."));
        let all = |first: &str, second: &str| says_it_all([(first, &one), (second, &two)]);
        assert!(all(
            "Top.\nFour sentences.\nEnd.",
            "Top.\nTwo drawings.\nEnd."
        ));
        // A fence that runs its code is not in the words.
        assert!(!all(
            "Four sentences.\n```\nls\n```",
            "Two drawings.\n```!\nls\n```"
        ));
        // Nor is the heading each stands under.
        assert!(!all(
            "Allowed\nFour sentences.\nForbidden\nEnd.",
            "Allowed\nForbidden\nTwo drawings.\nEnd."
        ));
        let lines = |text: &str| text.split(' ').map(str::to_owned).collect::<Vec<_>>();
        let own = [
            lines("Read. Write. Delete."),
            lines("View. Modify. Remove."),
        ];
        assert!(!says_it_all([
            ("Allowed\nRead.\nWrite.\nForbidden\nDelete.", &own[0]),
            ("Allowed\nView.\nForbidden\nModify.\nRemove.", &own[1]),
        ]));
        let own = [lines("Read. Write."), lines("View.")];
        assert!(says_it_all([
            ("Allowed\nRead.\nWrite.", &own[0]),
            ("Allowed\nView.", &own[1]),
        ]));
        // Nor is a moved line.
        assert!(!all("A.\nB.\nFour sentences.", "B.\nA.\nTwo drawings."));
    }

    #[test]
    fn ux_skill_53_words_of_list_items_say_it_all_only_line_for_line() {
        let all = |first: &str, one: &str, second: &str, two: &str| {
            let lines = |text: &str| -> Vec<String> {
                let lines = text.split('|').filter(|line| !line.is_empty());
                lines.map(str::to_owned).collect()
            };
            let (one, two) = (lines(one), lines(two));
            let [first, second] = [first, second].map(|body| format!("---\nname: a\n---\n{body}"));
            super::items_say_it_all([(&first, &one), (&second, &two)])
        };
        let now = |first: &str, second: &str| all(first, "Send now.", second, "Send later.");
        assert!(now("1. Send now.\n2. End.", "1. Send later.\n2. End."));
        assert!(now("- Read. Send now.", "- Read. Send later."));
        assert!(all("- A.\n  - B.\n", "A.|B.", "- C.\n  - D.\n", "C.|D."));
        for (first, second) in [
            // Another kind of line, or another depth.
            ("- Send now.", "# Send later."),
            ("- Send now.", "  - Send later."),
            ("Send now.", "Send later."),
            // Marks inside the words.
            ("- **Send** now.", "- Send later."),
            // A sentence both have is somewhere else.
            ("- Read. Send now.", "- Send later. Read."),
            (
                "- Allow. Read.\n  - Send now.",
                "- Allow.\n  - Read. Send later.",
            ),
            (
                "- Allow.\n- Upload. Send now.",
                "- Allow. Upload. Send later.",
            ),
            (
                "- Read.\n- Read.\n- Send now.",
                "- Read.\n- Read. Send later.",
            ),
            // Code, also behind a blank line.
            ("```\n- Send now.\n```", "```\n- Send later.\n```"),
            (
                "````\n```\n- Send now.\n````",
                "````\n```\n- Send later.\n````",
            ),
            (
                "- ~~~diff\n  - Send now.\n  ~~~",
                "- ~~~diff\n  - Send later.\n  ~~~",
            ),
            ("-     Send now.", "-     Send later."),
            // The end of a line can break it.
            ("- Send now.\nRead.  \nEnd.", "- Send later.\nRead.\nEnd."),
            ("A.\n\n    - Send now.", "A.\n\n    - Send later."),
            ("- Send now.\n\n\tLog.", "- Send later.\n\tLog."),
        ] {
            assert!(!now(first, second), "{first} {second}");
        }
        // An item only one has can change what stands below it.
        assert!(!all(
            "- Allow.\n- Deny.\n  - Up.",
            "Deny.",
            "- Allow.\n  - Up.",
            ""
        ));
        // Words that are not all said.
        assert!(!all("- A.\n- B.", "A.", "- C.\n- D.", "C."));
    }

    #[test]
    fn ux_skill_53_a_list_in_the_header_is_never_said_as_words() {
        let said = |text: &str| vec![text.to_owned()];
        let (one, two) = (said("Read."), said("Bash."));
        let all =
            |first: &str, second: &str| super::items_say_it_all([(first, &one), (second, &two)]);
        assert!(all(
            "---\nname: a\n---\n- Read.",
            "---\nname: a\n---\n- Bash."
        ));
        for (first, second) in [
            (
                "---\ntools:\n- Read.\n---\nB.",
                "---\ntools:\n- Bash.\n---\nB.",
            ),
            (
                "--- # a\ntools:\n- Read.\n---\nB.",
                "--- # a\ntools:\n- Bash.\n---\nB.",
            ),
            ("---\na: b\n---\n- Read.", "\n---\na: b\n---\n- Bash."),
            ("- Read.", "- Bash."),
            // Another line end hides where the header stops.
            (
                "---\nname: a\n---\r\n~~~diff\n---\n- Read.",
                "---\nname: a\n---\r\n~~~diff\n---\n- Bash.",
            ),
            (
                "---\nname: a\n---\r\n---\n- Read.",
                "---\nname: a\n---\r\n---\n- Bash.",
            ),
        ] {
            assert!(!all(first, second), "{first} {second}");
        }
    }
}
