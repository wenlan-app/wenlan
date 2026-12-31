// SPDX-License-Identifier: Apache-2.0
//! A plain edit of a skill made in one tool is sent to the other tools that
//! hold the skill, without a question (UX-SKILL-45). The review list names it
//! under what Wenlan did, with Undo: the other tools get the earlier skill
//! back and the edit stays in the tool it was made in.
//! An edit of a skill no other tool has is kept for its tool without a
//! question or a line (UX-SKILL-46).
//! A plain change an AI tool saved for a skill the person holds goes the same
//! way, with one line and an Undo that restores the text from before the first
//! such save (UX-SKILL-50).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use wenlan_core::rulesync_skill::same_skill_reading;
use wenlan_types::personal_rules::WebSuggestionStatus;
use wenlan_types::rulesync::{
    LeftOutReason, SkillUpdateTaken, ToolChangeSentLine, ToolLeftOut, MOST_WORDS_SHOWN,
};

use wenlan_types::rulesync_skill::{SaveSkillResult, SkillHold};
use wenlan_types::text_change::{changes_from_each, TextChange, TextChanges};
use wenlan_types::untold::{Told, UntoldSkill};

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
    /// The AI tool whose save `before` was; `None` when it was the person's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_by: Option<String>,
    /// The tools that had been asked about this skill when the edit was sent.
    pub reviewed: BTreeSet<SavedSkillTool>,
    /// The skill with the edit.
    pub after: BTreeMap<PathBuf, Content>,
    pub after_modes: SkillModes,
    /// Seconds since 1970.
    pub at: u64,
    /// Copies of a skill each tool kept as its own, where the newest copy
    /// replaced the older ones (UX-SKILL-53): `before` is the older copies'
    /// text, and Undo gives each of `tools` its own copy back.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub twin: bool,
    /// With `twin`: the exact copy each of `tools` had, for Undo. Empty in a
    /// record from before each tool's was kept; `before` is then every tool's.
    #[serde(default = "BTreeMap::new", skip_serializing_if = "BTreeMap::is_empty")]
    pub own: BTreeMap<SavedSkillTool, OwnText<Content>>,
    /// The connected tools it did not go to. `None` in a record from before
    /// they were noted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left_out: Option<Vec<ToolLeftOut>>,
    /// The person picked this text on a card, so it is no news to them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub picked: bool,
}

/// A change to a skill that a newer one stands in place of, by the code a
/// chat's card tells it by.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct ReplacedEdit {
    pub name: String,
    pub code: String,
    /// Seconds since 1970.
    pub at: u64,
}

/// One tool's copy of a skill as it was.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(bound(deserialize = "Content: Deserialize<'de>"))]
pub(super) struct OwnText<Content = Vec<u8>> {
    pub folder: PathBuf,
    pub files: BTreeMap<PathBuf, Content>,
    pub modes: SkillModes,
}

/// An AI tool's save of a skill Wenlan sent on by itself (UX-SKILL-50). One
/// record for each skill: later saves keep the oldest `before`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(bound(deserialize = "Content: Deserialize<'de>"))]
pub(super) struct FlowedSave<Content = Vec<u8>> {
    pub id: String,
    pub name: String,
    /// The AI tool that saved the newest text.
    pub agent: String,
    #[serde(default)]
    pub web_card: Option<String>,
    /// The tools whose copy was replaced.
    pub tools: Vec<SavedSkillTool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left_out: Option<Vec<ToolLeftOut>>,
    /// The skill every tool used before the first of these saves.
    pub before: BTreeMap<PathBuf, Content>,
    pub before_modes: SkillModes,
    /// The AI tool whose save `before` was; `None` when it was the person's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_by: Option<String>,
    pub reviewed: BTreeSet<SavedSkillTool>,
    /// The skill with the newest save.
    pub after: BTreeMap<PathBuf, Content>,
    pub after_modes: SkillModes,
    /// Fingerprints of every text sent; Undo declines them.
    pub texts: Vec<String>,
    /// Seconds since 1970.
    pub at: u64,
    /// The code and time of each save the newest one joined.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub joined: Vec<(String, u64)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<AnsweredCard<Content>>,
}

/// The card and prior state needed to undo a person's answer.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(bound(deserialize = "Content: Deserialize<'de>"))]
pub(super) struct AnsweredCard<Content = Vec<u8>> {
    pub card_id: String,
    pub dismissed: bool,
    /// Original card and same-name versions parked when it was answered.
    pub drafts: BTreeMap<String, Draft<Content>>,
    pub parked: BTreeMap<String, Draft<Content>>,
    /// Original save times and ordering, preserved on reopening.
    pub saved: BTreeMap<String, SavedNote>,
    pub previous: Option<Variants<Content>>,
    /// Original adopted folders when the skill had no saved variants.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub adopted: BTreeSet<PathBuf>,
    /// Only remove a decline if this answer inserted it.
    pub decline_added: bool,
    /// Revision checked before restoring the card.
    pub after_revision: String,
}

impl<Content> FlowedSave<Content> {
    /// How the card in the AI tool names this record as it stands now.
    fn undo(&self) -> SkillUndo {
        let last = self.texts.last().map_or("", String::as_str);
        let saves = self.texts.len();
        SkillUndo {
            code: wenlan_types::undo::undo_code(
                "skill",
                &format!("{}\n{}\n{last}", self.id, self.at),
                i64::try_from(saves).unwrap_or(i64::MAX),
            ),
            saves,
        }
    }
}

/// How the card names an edit Wenlan sent on from one tool to the others.
fn undo_sent(id: &str) -> SkillUndo {
    SkillUndo {
        code: wenlan_types::undo::undo_code("skill", id, 0),
        saves: 1,
    }
}

/// The skills Wenlan gave to the person's tools that no card showed yet. What
/// the person answered on a card is no news to them, and neither is a header
/// that is only wrapped another way.
pub(crate) fn untold_skills(data: &Path, told: &Told) -> Result<Vec<UntoldSkill>> {
    let Some((state, mut lines)) = listed(data)? else {
        return Ok(Vec::new());
    };
    let untold = |code: &str, at: u64| !told.covers(i64::try_from(at).unwrap_or(i64::MAX), code);
    lines.sort_by_key(|line| std::cmp::Reverse(line.at));
    let mut skills = Vec::new();
    for line in lines {
        if line.answer.is_some()
            || !line.added && line.changes.is_none() && line.other_files.is_empty()
        {
            continue;
        }
        let saves = || state.flowed.iter().filter(|by| by.answer.is_none());
        let (undo, by, joined) = match saves().find(|flowed| flowed.id == line.id) {
            Some(flowed) => {
                let by = (!line.from_library).then(|| flowed.agent.clone());
                (flowed.undo(), by, flowed.joined.as_slice())
            }
            None => (undo_sent(&line.id), None, [].as_slice()),
        };
        if state.sent.iter().any(|e| e.id == line.id && e.picked) {
            continue;
        }
        // What the words of this line leave out.
        let sent = state.sent.iter().filter(|e| !e.picked);
        let before: Vec<_> = sent
            .map(|e| (&e.name, undo_sent(&e.id).code, e.at))
            .chain(saves().map(|e| (&e.name, e.undo().code, e.at)))
            .chain(
                state
                    .replaced
                    .iter()
                    .map(|e| (&e.name, e.code.clone(), e.at)),
            )
            .filter(|(name, code, at)| {
                **name == line.name && *code != undo.code && untold(code, *at)
            })
            .map(|(_, code, _)| code)
            .collect();
        if before.is_empty()
            && !untold(&undo.code, line.at)
            && !joined.iter().any(|(code, at)| untold(code, *at))
        {
            continue;
        }
        let not_shown = before.len();
        let mut codes = before;
        codes.extend(joined.iter().map(|(code, _)| code.clone()));
        codes.push(undo.code.clone());
        skills.push(UntoldSkill {
            undo,
            by,
            codes,
            not_shown,
            line,
        });
    }
    Ok(skills)
}

/// The change [`SkillUndo::code`] names, while no later save joined it.
pub(super) fn saved_as(data: &Path, code: &str) -> Result<Option<String>> {
    let state = SkillStore::open(data)?.state;
    let saved = state
        .flowed
        .iter()
        .filter(|flowed| flowed.answer.as_ref().is_none_or(|by| !by.dismissed))
        .find(|flowed| flowed.undo().code == code)
        .map(|flowed| &flowed.id);
    let sent = || state.sent.iter().map(|sent| &sent.id);
    Ok(saved
        .or_else(|| sent().find(|id| undo_sent(id).code == code))
        .cloned())
}

const ID: &str = "sent:skill:";
/// How long a sent edit stays listed.
pub(super) const LISTED_FOR: u64 = wenlan_types::rulesync::UNDO_KEPT_SECS;
/// The edits of one skill that can be undone one after the other.
const MOST_UNDOS: usize = 5;
const NOT_UNDOABLE: &str = "This change can no longer be undone";
const MOST_REFUSED: usize = 256;
static LAST_ANSWER_AT: AtomicU64 = AtomicU64::new(0);

fn answer_refusal(state: &SkillState, flowed: &FlowedSave) -> Result<Option<&'static str>> {
    let Some(answer) = &flowed.answer else {
        return Ok(None);
    };
    let Some(draft) = answer.drafts.get(&answer.card_id) else {
        return Ok(Some(NOT_UNDOABLE));
    };
    if now().saturating_sub(flowed.at) >= LISTED_FOR {
        return Ok(Some(NOT_UNDOABLE));
    }
    let previous_revision = fingerprint(&answer.previous.as_ref().map(|skill| {
        (
            &skill.shared,
            &skill.tools,
            &skill.shared_modes,
            &skill.tool_modes,
        )
    }))?;
    if state.review_holds.contains_key(&flowed.name)
        || state.revision(&flowed.name)? != answer.after_revision
        || draft.base
            != if answer.dismissed {
                answer.after_revision.clone()
            } else {
                previous_revision
            }
    {
        return Ok(Some(
            "The skill changed since, so this change can no longer be undone",
        ));
    }
    if state
        .proposals
        .iter()
        .chain(&state.parked)
        .any(|(id, other)| {
            other.name == flowed.name
                && matches!(other.source, Candidate::Agent { .. })
                && !answer.parked.contains_key(id)
                && !(answer.dismissed && other.web.is_some())
        })
    {
        return Ok(Some(
            "Another suggestion for this skill is waiting. Answer it first, then undo.",
        ));
    }
    Ok(None)
}

pub(super) fn capture_answer(
    state: &SkillState,
    id: &str,
    dismissed: bool,
) -> Option<AnsweredCard> {
    let draft = state.proposals.get(id)?;
    if !matches!(draft.source, Candidate::Agent { .. }) {
        return None;
    }
    let drafts = BTreeMap::from([(id.to_owned(), draft.clone())]);
    let parked: BTreeMap<_, _> = state
        .parked
        .iter()
        .filter(|(_, d)| d.name == draft.name)
        .map(|(id, d)| (id.clone(), d.clone()))
        .collect();
    let saved = state
        .saved
        .iter()
        .filter(|(id, _)| drafts.contains_key(*id) || parked.contains_key(*id))
        .map(|(id, note)| (id.clone(), note.clone()))
        .collect();
    Some(AnsweredCard {
        card_id: id.to_owned(),
        dismissed,
        drafts,
        parked,
        saved,
        previous: state.kept.get(&draft.name).cloned(),
        adopted: BTreeSet::new(),
        decline_added: false,
        after_revision: String::new(),
    })
}

pub(super) fn record_answer(
    state: &mut SkillState,
    mut answer: AnsweredCard,
    tools: Vec<SavedSkillTool>,
) -> Result<SkillUndo> {
    let draft = &answer.drafts[&answer.card_id];
    let Candidate::Agent { agent, files } = &draft.source else {
        unreachable!()
    };
    let name = draft.name.clone();
    let key = text_key(&name, files)?;
    answer.after_revision = state.revision(&name)?;
    let previous = answer
        .previous
        .as_ref()
        .and_then(|v| v.shared.clone())
        .unwrap_or_default();
    let before_modes = answer
        .previous
        .as_ref()
        .map_or_else(SkillModes::default, |v| v.shared_modes.clone());
    let after_modes = state
        .kept
        .get(&name)
        .map_or_else(SkillModes::default, |v| v.shared_modes.clone());
    let reviewed = answer
        .previous
        .as_ref()
        .map_or_else(BTreeSet::new, |v| v.shared_reviewed.clone());
    let before_by = answer.previous.as_ref().and_then(|v| v.saved_by.clone());
    let clock = now();
    let last_at = LAST_ANSWER_AT
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |last| {
            Some(clock.max(last.saturating_add(1)))
        })
        .expect("answer clock always updates");
    let mut at = clock.max(last_at.saturating_add(1));
    while state
        .flowed
        .iter()
        .any(|old| old.id == format!("{ID}answer:{}:{at}", answer.card_id))
    {
        at += 1;
    }
    LAST_ANSWER_AT.fetch_max(at, Ordering::Relaxed);
    state.flowed.retain(|old| {
        old.answer
            .as_ref()
            .is_none_or(|previous| previous.card_id != answer.card_id)
            && now().saturating_sub(old.at) < LISTED_FOR
    });
    let record = FlowedSave {
        id: format!("{ID}answer:{}:{at}", answer.card_id),
        name,
        agent: agent.clone(),
        web_card: draft.web.map(|_| answer.card_id.clone()),
        tools,
        left_out: None,
        before: previous,
        before_modes,
        before_by,
        reviewed,
        after: files.clone(),
        after_modes,
        texts: vec![key],
        at,
        joined: Vec::new(),
        answer: Some(answer),
    };
    let undo = record.undo();
    state.flowed.push(record);
    Ok(undo)
}

/// Cards Wenlan tried to send and could not; they stay questions.
static REFUSED: Mutex<BTreeMap<String, SkillHold>> = Mutex::new(BTreeMap::new());
/// Cards that ask because of what they hold; they are tried once.
static HELD: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

pub(super) fn remember_hold(card: &str) {
    if let Ok(mut held) = HELD.lock() {
        if held.len() >= MOST_REFUSED {
            held.clear();
        }
        held.insert(card.to_owned());
    }
}

#[derive(Debug)]
pub(super) struct DeliveryFailure {
    pub reason: SkillHold,
    pub detail: String,
}
impl std::fmt::Display for DeliveryFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.detail)
    }
}
impl std::error::Error for DeliveryFailure {}

pub(super) fn delivery_error(error: impl std::fmt::Display) -> anyhow::Error {
    DeliveryFailure {
        reason: SkillHold::DeliveryFailed,
        detail: format!("{error:#}"),
    }
    .into()
}

pub(super) fn delivery_hold(card: &str) -> Option<SkillHold> {
    REFUSED.lock().ok()?.get(card).copied()
}

pub(super) fn remember_failure(card: &str, error: &anyhow::Error) {
    let Some(failure) = error.downcast_ref::<DeliveryFailure>() else {
        return;
    };
    let detail = &failure.detail;
    let reason = failure.reason;
    if let Ok(mut refused) = REFUSED.lock() {
        if refused.len() >= MOST_REFUSED {
            refused.clear();
        }
        if refused.insert(card.to_owned(), reason) != Some(reason) {
            tracing::warn!(error = %detail, "Skill delivery failed");
        }
    }
}

pub(super) fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// Undo for the text the person picked on `card`, told by [`picked_text`].
pub(super) fn undo_of(card: &str) -> SkillUndo {
    undo_sent(&format!("{ID}{card}"))
}

/// An undo of one of these lines, by the id the review list gave it.
pub(crate) fn is_sent_edit(id: &str) -> bool {
    id.starts_with(ID)
}

/// A card that might be answered without a question: one tool changed a
/// skill Wenlan delivers, or tools keep copies of one skill that differ.
pub(crate) fn may_send_edit(proposal: &SkillProposal) -> bool {
    (matches!(proposal.origin, SkillProposalOrigin::Tool { .. })
        && (proposal.changes.is_some() || proposal.twin.is_some())
        || matches!(proposal.origin, SkillProposalOrigin::Agent { .. }) && !proposal.from_web)
        && !was_refused(&proposal.id)
}

/// Wenlan tried to send this card on and could not: it is a question now.
pub(super) fn was_refused(card: &str) -> bool {
    REFUSED
        .lock()
        .is_ok_and(|refused| refused.contains_key(card))
        || HELD.lock().is_ok_and(|held| held.contains(card))
}

/// The skill edits Wenlan sent on lately and can still undo, newest first.
/// Reads the saved state, and a skill's saved SKILL.md only where it is no
/// longer the one that was sent.
pub(crate) fn sent_edit_lines(data: &Path) -> Result<Vec<ToolChangeSentLine>> {
    Ok(listed(data)?.map_or_else(Vec::new, |(_, lines)| lines))
}

type Listed = (SkillState<SkillBlobHash>, Vec<ToolChangeSentLine>);

fn listed(data: &Path) -> Result<Option<Listed>> {
    if !data.try_exists()? {
        return Ok(None);
    }
    let root = FileRoot::open(data)?.with_private_directories();
    let Snapshot::File { bytes, .. } = root.read(Path::new(SKILL_STATE), false)? else {
        return Ok(None);
    };
    let state = decode_skill_state(&bytes)?.state;
    let now = now();
    let full = if state
        .flowed
        .iter()
        .any(|f| now.saturating_sub(f.at) < LISTED_FOR && f.answer.is_some())
    {
        match SkillStore::open(data) {
            Ok(store) => Some(store.state),
            Err(error) => {
                tracing::warn!(%error, "Could not read skill answers");
                None
            }
        }
    } else {
        None
    };
    // Of one skill only the newest change that still holds: undoing it brings
    // the one before back.
    let mut told = BTreeSet::new();
    let lines = state
        .sent
        .iter()
        .rev()
        .filter(|sent| now.saturating_sub(sent.at) < LISTED_FOR)
        .filter(|sent| {
            if sent.twin {
                still_holds_newer(&state, sent, |kept, after| {
                    same_stored_reading(&root, kept, after)
                })
            } else {
                still_holds(&state, &sent.name, &sent.after, |kept, after| {
                    same_stored_files(&root, kept, after)
                })
            }
        })
        .filter(|sent| told.insert(&sent.name))
        .map(|sent| (sent, changed_words(&root, &replaced(sent), &sent.after)))
        .map(|(sent, (changes, all_changes))| ToolChangeSentLine {
            id: sent.id.clone(),
            undo_code: Some(undo_sent(&sent.id).code),
            name: sent.name.clone(),
            tool: sent.tool.display_name().to_owned(),
            tools: names(&sent.tools),
            from_ai_tool: false,
            from_library: false,
            added: false,
            answer: None,
            changes,
            all_changes,
            other_files: replaced(sent)
                .into_iter()
                .flat_map(|before| other_files(before, &sent.after))
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect(),
            left_out: sent.left_out.clone(),
            earlier: sent.twin
                && !tool_holds(&state, &sent.name, sent.tool, &sent.after, |kept, after| {
                    same_stored_reading(&root, kept, after)
                }),
            at: sent.at,
        })
        .chain(
            state
                .flowed
                .iter()
                .rev()
                .filter(|flowed| now.saturating_sub(flowed.at) < LISTED_FOR)
                .filter(|flowed| {
                    if flowed.answer.is_some() {
                        return full.as_ref().is_some_and(|full| {
                            full.flowed
                                .iter()
                                .find(|item| item.id == flowed.id)
                                .is_some_and(|item| {
                                    answer_refusal(full, item).is_ok_and(|reason| reason.is_none())
                                })
                        });
                    }
                    still_holds(&state, &flowed.name, &flowed.after, |kept, after| {
                        same_stored_files(&root, kept, after)
                    })
                })
                .map(|flowed| {
                    (
                        flowed,
                        changed_words(&root, &[&flowed.before], &flowed.after),
                    )
                })
                .map(|(flowed, (changes, all_changes))| ToolChangeSentLine {
                    id: flowed.id.clone(),
                    undo_code: Some(flowed.undo().code),
                    name: flowed.name.clone(),
                    tool: String::new(),
                    tools: names(&flowed.tools),
                    from_ai_tool: true,
                    from_library: flowed.agent == wenlan_types::rulesync_skill::FROM_LIBRARY,
                    added: flowed.answer.is_none() && flowed.before.is_empty(),
                    answer: flowed.answer.as_ref().map(|answer| {
                        if answer.dismissed {
                            "dismissed"
                        } else if answer.previous.is_none() && answer.adopted.is_empty() {
                            "added"
                        } else {
                            "accepted"
                        }
                        .to_owned()
                    }),
                    changes,
                    all_changes,
                    other_files: other_files(&flowed.before, &flowed.after),
                    left_out: flowed.left_out.clone(),
                    earlier: false,
                    at: flowed.at,
                }),
        )
        .collect();
    Ok(Some((state, lines)))
}

/// Every copy `sent` replaced.
fn replaced(sent: &SentEdit<SkillBlobHash>) -> Vec<&BTreeMap<PathBuf, SkillBlobHash>> {
    if sent.own.is_empty() {
        return vec![&sent.before];
    }
    sent.own.values().map(|own| &own.files).collect()
}

/// The old words of every copy in `before` and the new ones of a skill's own
/// text. Nothing for a new skill, or when a copy cannot be read: the line then
/// only says it changed.
fn changed_words(
    root: &FileRoot,
    before: &[&BTreeMap<PathBuf, SkillBlobHash>],
    after: &BTreeMap<PathBuf, SkillBlobHash>,
) -> (Option<TextChanges>, Vec<TextChange>) {
    let read = |files: &BTreeMap<PathBuf, SkillBlobHash>| {
        let path = files.get(Path::new("SKILL.md"))?.path().ok()?;
        match root.read_private(&path, None) {
            Ok(Snapshot::File { bytes, .. }) => {
                String::from_utf8(bytes).ok().map(|text| words_of(&text))
            }
            _ => None,
        }
    };
    let before: Option<BTreeSet<String>> = before.iter().map(|files| read(files)).collect();
    let (Some(before), Some(after)) = (before, read(after)) else {
        return (None, Vec::new());
    };
    let before: Vec<String> = before.into_iter().collect();
    changes_from_each(&before, &after, MOST_WORDS_SHOWN)
}

/// The files beside SKILL.md that differ.
fn other_files(
    before: &BTreeMap<PathBuf, SkillBlobHash>,
    after: &BTreeMap<PathBuf, SkillBlobHash>,
) -> Vec<String> {
    let paths: BTreeSet<&PathBuf> = before.keys().chain(after.keys()).collect();
    paths
        .into_iter()
        .filter(|path| path.as_path() != Path::new("SKILL.md"))
        .filter(|path| !before.is_empty() && before.get(*path) != after.get(*path))
        .map(|path| path.to_string_lossy().replace('\\', "/"))
        .collect()
}

/// What a person reads in a SKILL.md: its description on one line, however
/// the header wraps it, the header's other lines, and the text under it.
pub(super) fn words_of(skill_md: &str) -> String {
    let Some(front) = skill_registry::front_matter_text(skill_md) else {
        return skill_md.to_owned();
    };
    let description =
        skill_registry::front_matter_field(skill_md, "description").unwrap_or_default();
    let mut words = description.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut in_description = false;
    for line in front.lines() {
        if !line.starts_with(char::is_whitespace) && !line.is_empty() {
            in_description = line.starts_with("description:");
        }
        if !in_description {
            words.push('\n');
            words.push_str(line);
        }
    }
    let body = skill_md
        .split_once(front)
        .map_or(skill_md, |(_, rest)| rest);
    words.push('\n');
    words.push_str(body);
    words
}

/// The connected tools that did not get `after`: those without the skill and
/// those that keep another version. One whose folder cannot be read counts as
/// keeping its own, so the line never says it has the newest text.
pub(super) fn left_out(
    setup: &Setup,
    name: &str,
    after: &BTreeMap<PathBuf, Vec<u8>>,
    got_it: &BTreeSet<SavedSkillTool>,
) -> Result<Vec<ToolLeftOut>> {
    let enrolled = setup.enrolled_target_ids()?;
    let home = SkillHome::open(&setup.home)?;
    let root = setup.home_files()?;
    let mut out = Vec::new();
    for target in rulesync_personal::PERSONAL_TARGETS {
        if !enrolled.contains(target.id) || got_it.contains(&target.tool) {
            continue;
        }
        if root.read(target.folder(), false).ok() == Some(Snapshot::Absent) {
            out.push(ToolLeftOut {
                tool: target.tool.display_name().to_owned(),
                why: LeftOutReason::FolderGone,
            });
            continue;
        }
        let mut why = Some(LeftOutReason::NotThere);
        for root in target.skill_roots() {
            match home.package(&Path::new(root).join(name), target.tool) {
                Ok(None) => {}
                Ok(Some(copy)) if same_skill_reading(&copy.files(), after) => {
                    why = None;
                }
                Ok(Some(_)) | Err(_) => {
                    why = Some(LeftOutReason::OwnVersion);
                    break;
                }
            }
        }
        out.extend(why.map(|why| ToolLeftOut {
            tool: target.tool.display_name().to_owned(),
            why,
        }));
    }
    Ok(out)
}

/// Two saved copies, by blob hash, are the same skill.
fn same_stored_files(
    root: &FileRoot,
    kept: &BTreeMap<PathBuf, SkillBlobHash>,
    after: &BTreeMap<PathBuf, SkillBlobHash>,
) -> bool {
    kept.len() == after.len()
        && kept.iter().all(|(path, hash)| {
            after.get(path).is_some_and(|other| {
                hash == other
                    || path == Path::new("SKILL.md")
                        && same_but_blank_lines(root, path, hash, other)
            })
        })
}

/// Two saved copies, by blob hash, read the same: a tool's header may be laid
/// out its own way. One that cannot be read is a different one.
fn same_stored_reading(
    root: &FileRoot,
    kept: &BTreeMap<PathBuf, SkillBlobHash>,
    after: &BTreeMap<PathBuf, SkillBlobHash>,
) -> bool {
    let read =
        |path: &PathBuf, hash: &SkillBlobHash| match root.read_private(&hash.path().ok()?, None) {
            Ok(Snapshot::File { bytes, .. }) => Some(BTreeMap::from([(path.clone(), bytes)])),
            _ => None,
        };
    kept.len() == after.len()
        && kept.iter().all(|(path, hash)| {
            after.get(path).is_some_and(|other| {
                hash == other
                    || matches!((read(path, hash), read(path, other)), (Some(first), Some(second))
                        if same_skill_reading(&first, &second))
            })
        })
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
    name: &str,
    after: &BTreeMap<PathBuf, Content>,
    same: impl Fn(&BTreeMap<PathBuf, Content>, &BTreeMap<PathBuf, Content>) -> bool,
) -> bool {
    !state.review_holds.contains_key(name)
        && state.kept.get(name).is_some_and(|skill| {
            skill.tools.is_empty()
                && skill
                    .shared
                    .as_ref()
                    .is_some_and(|shared| same(shared, after))
        })
}

/// Every tool the newest copy went to still keeps it as Wenlan wrote it
/// (UX-SKILL-53). The tool it came from may have moved on: Undo leaves its
/// copy alone.
fn still_holds_newer<Content>(
    state: &SkillState<Content>,
    sent: &SentEdit<Content>,
    same: impl Fn(&BTreeMap<PathBuf, Content>, &BTreeMap<PathBuf, Content>) -> bool,
) -> bool {
    !state.review_holds.contains_key(&sent.name)
        && state
            .kept
            .get(&sent.name)
            .is_some_and(|skill| skill.shared.is_none())
        && sent
            .tools
            .iter()
            .all(|&tool| tool_holds(state, &sent.name, tool, &sent.after, &same))
}

/// `tool` keeps `after` as its own copy of the skill.
fn tool_holds<Content>(
    state: &SkillState<Content>,
    name: &str,
    tool: SavedSkillTool,
    after: &BTreeMap<PathBuf, Content>,
    same: impl Fn(&BTreeMap<PathBuf, Content>, &BTreeMap<PathBuf, Content>) -> bool,
) -> bool {
    state
        .kept
        .get(name)
        .and_then(|skill| skill.tools.get(&tool))
        .is_some_and(|kept| same(kept, after))
}

/// Send every plain skill edit on, retaining the files the review wrote.
pub(crate) fn send_tool_edits(
    setup: &Setup,
    render: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
) -> Result<crate::rulesync_routes::PlainEditsSent> {
    send_tool_edits_left_for(setup, Duration::ZERO, render)
}

/// As [`send_tool_edits`], for files nobody wrote to in the last `quiet`:
/// the rest may still be being edited.
pub(crate) fn send_tool_edits_left_for(
    setup: &Setup,
    quiet: Duration,
    render: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
) -> Result<crate::rulesync_routes::PlainEditsSent> {
    // Each card, whether an AI tool saved it (UX-SKILL-50), whether that save
    // is for every tool, and whether copies of it differ.
    let cards: Vec<(String, bool, bool, bool)> = {
        let _lock = setup.lock_quick()?;
        let state = SkillStore::open(&setup.data)?.state;
        let home = setup.home_files()?;
        state
            .proposals
            .iter()
            .filter(|(_, draft)| match &draft.source {
                Candidate::Tool {
                    folder, snapshot, ..
                } => {
                    let files = snapshot.files().into_keys().map(|file| folder.join(file));
                    home.left_alone_for(&files.collect::<Vec<_>>(), quiet)
                }
                Candidate::Agent { .. } => true,
                Candidate::Delivery => false,
            })
            .map(|(id, draft)| {
                (
                    id.clone(),
                    matches!(draft.source, Candidate::Agent { .. }),
                    matches!(draft.source, Candidate::Agent { .. })
                        && draft.scope == SavedSkillScope::Shared,
                    draft.twin.is_some(),
                )
            })
            .filter(|(id, ..)| !HELD.lock().is_ok_and(|held| held.contains(id)))
            .collect()
    };
    let mut sent = crate::rulesync_routes::PlainEditsSent::default();
    for (card, by_ai_tool, for_all, twin) in cards {
        let taken = if by_ai_tool {
            flow_waiting_save(setup, &card, &render)
                .map(|result| result.map_or_else(Vec::new, |sent| sent.written))
        } else if twin {
            use_the_newest(setup, &card, &render).inspect_err(|error| {
                tracing::debug!(%error, "Copies of a skill that differ stay a question");
            })
        } else {
            send(setup, &card, &render).or_else(|error| {
                tracing::debug!(%error, "A tool's skill edit is not sent on");
                keep_in_its_tool(setup, &card, &render).map_err(|_| error)
            })
        };
        match taken {
            Ok(written) => {
                if let Ok(mut refused) = REFUSED.lock() {
                    refused.remove(&card);
                }
                sent.answered = true;
                sent.merge_written(written);
            }
            Err(error) => {
                let content_hold = if for_all {
                    SkillStore::open(&setup.data).ok().and_then(|store| {
                        let draft = store.state.proposals.get(&card)?;
                        let Candidate::Agent { files, .. } = &draft.source else {
                            return None;
                        };
                        waiting_hold(setup, &store.state, &card, draft, files)
                            .ok()
                            .flatten()
                    })
                } else {
                    None
                };
                if content_hold.is_none()
                    && (for_all || error.downcast_ref::<DeliveryFailure>().is_some())
                {
                    if for_all && error.downcast_ref::<DeliveryFailure>().is_none() {
                        remember_failure(&card, &delivery_error(error));
                    } else {
                        remember_failure(&card, &error);
                    }
                } else {
                    remember_hold(&card);
                }
            }
        }
    }
    sent.dedupe_written();
    Ok(sent)
}

pub(super) fn require_connected_tool_folders(setup: &Setup) -> Result<()> {
    ensure!(
        setup.skill_tools_gone()?.is_empty(),
        "The enrolled tool folder is unavailable."
    );
    Ok(())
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
    require_connected_tool_folders(setup)?;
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
    ensure!(
        !store
            .state
            .kept
            .get(&name)
            .is_some_and(|skill| skill.missed_tools.contains(&tool)),
        "the edit was made on an older copy"
    );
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
        Some(skill) => (
            skill.shared.clone().context("no shared version")?,
            skill.shared_modes.clone(),
        ),
        None => (
            setup
                .adopted_skill_source(&name)?
                .context("not one skill of your own that every tool shares")?,
            after_modes.clone(),
        ),
    };
    let before_by = store.state.saved_by(&name);
    let Planned {
        prepared,
        tools,
        connected,
        absent,
    } = plan_for_holders(
        setup,
        &mut store,
        card,
        &name,
        Some(tool),
        &BTreeSet::new(),
        &render,
    )?;
    // Each tool keeps its own blank lines after the front matter, so an edit
    // of only those in the tool's own copy is taken with nothing sent. So is
    // an edit every other tool that holds the skill already has: only
    // Wenlan's copy is behind. Any other edit that would reach no tool stays
    // a question: taking it would leave nothing to undo.
    ensure!(
        !tools.is_empty()
            || crate::rulesync_routes::skill_files_equal_ignoring_blank_lines(&earlier, &after)
            || others_already_have(setup, &connected, tool, &name, &after),
        "the edit would reach no other tool"
    );
    // The tools without the skill are not asked about it either.
    let mut reviewed = connected;
    if let Some(skill) = store.state.kept.get_mut(&name) {
        skill
            .shared_reviewed
            .extend(reviewed.difference(&absent).copied());
        // A gone tool never given this text is still asked, also after Undo.
        reviewed.retain(|tool| skill.shared_reviewed.contains(tool));
    }
    // With nothing sent there is nothing to list or undo.
    if !tools.is_empty() {
        let at = now();
        let got_it = tools.iter().copied().chain([tool]).collect();
        let left_out = left_out(setup, &name, &after, &got_it)?;
        store.state.drop_sent(|old| old.name == name);
        store.state.sent.push(SentEdit {
            id: format!("{ID}{card}"),
            name,
            tool,
            tools,
            before,
            before_modes,
            before_by,
            reviewed,
            after,
            after_modes,
            at,
            twin: false,
            own: BTreeMap::new(),
            left_out: Some(left_out),
            picked: false,
        });
    }
    let token = prepared.preview.token.clone();
    let result =
        accept_skill_review(setup, store, prepared, Some(&token)).map_err(delivery_error)?;
    Ok(match result {
        SaveSkillResult::Saved { delivery, .. } => {
            delivery.map_or_else(Vec::new, |report| report.written)
        }
        _ => Vec::new(),
    })
}

/// Copies of one skill that tools keep as their own differ (UX-SKILL-53):
/// the newest is used in every tool that holds the skill, the Rules page
/// says so once, and Undo gives each tool its own copy back. It stays a
/// question when the copies could run something, two tools changed the skill
/// differently, or a tool would get a file it did not have.
fn use_the_newest(
    setup: &Setup,
    card: &str,
    render: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
) -> Result<Vec<String>> {
    let _lock = setup.lock()?;
    require_connected_tool_folders(setup)?;
    let mut store = SkillStore::open(&setup.data)?;
    let draft = store
        .state
        .proposals
        .get(card)
        .context("this skill proposal is no longer current")?;
    let (
        Some(twin),
        SavedSkillScope::Tool { .. },
        Candidate::Tool {
            snapshot,
            changes: None,
            ..
        },
    ) = (&draft.twin, draft.scope, &draft.source)
    else {
        bail!("not copies of one skill");
    };
    let name = draft.name.clone();
    ensure!(
        !store
            .state
            .kept
            .get(&name)
            .is_some_and(|skill| skill.missed_tools.contains(&snapshot.tool)),
        "the edit was made on an older copy"
    );
    ensure!(!twin.asks, "the person says which text every tool gets");
    ensure!(
        draft.web.is_none() && !store.state.review_holds.contains_key(&name),
        "this skill is under review"
    );
    // An AI tool's different version of it waits too: the person picks.
    ensure!(
        !store
            .state
            .proposals
            .values()
            .chain(store.state.parked.values())
            .any(|other| other.name == name && matches!(other.source, Candidate::Agent { .. })),
        "another suggestion for this skill is waiting"
    );
    let after = snapshot.files();
    let after_modes = snapshot.modes();
    let keys = [
        text_key(&name, &after)?,
        text_key(&name, &as_suggested(&after))?,
    ];
    ensure!(
        !store
            .state
            .declined
            .iter()
            .any(|old| old.name == name && keys.contains(&old.key)),
        "the person left this text out before"
    );
    let one_edit = twin.one_edit;
    let sent = one_text(setup, card, draft)?;
    let differing: BTreeSet<&Path> = twin
        .copies
        .iter()
        .filter(|copy| copy.differs)
        .map(|copy| copy.folder.as_path())
        .collect();
    let older: Vec<ManagedSkill> = twin::unchanged_copies(&setup.home, twin)?
        .into_iter()
        .filter(|(folder, _)| differing.contains(folder.as_path()))
        .map(|(_, copy)| copy)
        .collect();
    let first = older.first().context("no copy differs")?;
    let (before, before_modes) = (first.files(), first.modes());
    ensure!(
        one_edit
            || older
                .iter()
                .all(|copy| copy.files() == before && copy.modes() == before_modes),
        "the older copies differ from each other"
    );
    let runs = |files: &BTreeMap<PathBuf, Vec<u8>>, modes: &SkillModes| {
        files
            .iter()
            .any(|(path, bytes)| skill_registry::is_runnable(&path.to_string_lossy(), bytes))
            || modes.files.values().any(|mode| mode.can_run())
    };
    ensure!(
        !runs(&after, &after_modes)
            && older.iter().all(|copy| {
                let files = copy.files();
                !runs(&files, &copy.modes())
                    && !crate::rulesync_routes::skill_text_adds_a_command(&files, &after)
            }),
        "a copy can run something"
    );
    let prepared = prepare_skill_review(setup, &mut store, card, None, |_| Ok(()), &render, None)?;
    ensure!(
        prepared.preview.blocked.is_empty() && prepared.preview.cleared_overrides.is_empty(),
        "a tool cannot take the newest copy as it is"
    );
    ensure!(
        only_replaces_plain_files(&prepared.preview.files),
        "a tool would get a file it did not have, or one it can run"
    );
    store.state.tell_sent(sent);
    let token = prepared.preview.token.clone();
    let result =
        accept_skill_review(setup, store, prepared, Some(&token)).map_err(delivery_error)?;
    Ok(match result {
        SaveSkillResult::Saved { delivery, .. } => {
            delivery.map_or_else(Vec::new, |report| report.written)
        }
        _ => Vec::new(),
    })
}

/// What Undo and See what changed need once every copy of `draft`'s skill
/// takes its text: each copy that is not already that text byte for byte is
/// kept as it was.
fn one_text(setup: &Setup, card: &str, draft: &Draft) -> Result<SentEdit> {
    let (Some(twin), SavedSkillScope::Tool { tool }, Candidate::Tool { snapshot, .. }) =
        (&draft.twin, draft.scope, &draft.source)
    else {
        bail!("not copies of one skill");
    };
    let after = snapshot.files();
    let copies = twin::unchanged_copies(&setup.home, twin)?;
    let (_, first) = copies
        .iter()
        .zip(&twin.copies)
        .find(|(_, copy)| copy.differs)
        .context("no copy differs")?
        .0;
    let (before, before_modes) = (first.files(), first.modes());
    let own: BTreeMap<SavedSkillTool, OwnText> = copies
        .iter()
        .filter(|(_, copy)| copy.files() != after)
        .map(|(folder, copy)| {
            let own = OwnText {
                folder: folder.clone(),
                files: copy.files(),
                modes: copy.modes(),
            };
            (copy.tool, own)
        })
        .collect();
    let tools: Vec<SavedSkillTool> = own.keys().copied().collect();
    let got_it = tools.iter().copied().chain([tool]).collect();
    let left_out = left_out(setup, &draft.name, &after, &got_it)?;
    Ok(SentEdit {
        id: format!("{ID}{card}"),
        name: draft.name.clone(),
        tool,
        tools,
        before,
        before_modes,
        before_by: None,
        reviewed: BTreeSet::new(),
        after,
        after_modes: snapshot.modes(),
        at: now(),
        twin: true,
        own,
        left_out: Some(left_out),
        picked: false,
    })
}

/// The same for the text the person picked among copies that differ, so it is
/// told with Undo like one Wenlan sent. `None` for any other card, for an
/// answer that finishes an interrupted one (the old copies are partly gone),
/// for a skill every tool is given, and when a tool gets or loses a file: Undo
/// does not put those back, Restore does.
pub(super) fn picked_text(
    setup: &Setup,
    state: &SkillState,
    card: &str,
    scope: Option<SavedSkillScope>,
) -> Result<Option<SentEdit>> {
    let Some(draft) = state
        .proposals
        .get(card)
        .filter(|draft| draft.twin.is_some() && !state.review_holds.contains_key(&draft.name))
        .filter(|draft| {
            let kept = state.kept.get(&draft.name);
            kept.is_none_or(|kept| kept.shared.is_none())
        })
    else {
        return Ok(None);
    };
    let picked = match scope {
        Some(SavedSkillScope::Tool { tool }) => twin::picked(&setup.home, draft, tool)?,
        _ => None,
    };
    let mut sent = one_text(setup, card, picked.as_ref().unwrap_or(draft))?;
    sent.picked = true;
    let same_files = sent
        .own
        .values()
        .all(|own| own.files.keys().eq(sent.after.keys()));
    Ok(same_files.then_some(sent))
}

impl SentEdit {
    /// Every tool that has the text once it is sent.
    pub(super) fn tools_with_it(&self) -> impl Iterator<Item = SavedSkillTool> + '_ {
        self.tools.iter().copied().chain([self.tool])
    }
}

impl SkillState {
    /// List `sent` among what Wenlan told. The skill's last few earlier ones
    /// stay, for Undo after Undo.
    pub(super) fn tell_sent(&mut self, sent: SentEdit) {
        self.drop_sent(|old| {
            old.id == sent.id || old.name == sent.name && !(old.twin && sent.twin)
        });
        let of_it = self.sent.iter().filter(|old| old.name == sent.name).count();
        let mut too_many = (of_it + 1).saturating_sub(MOST_UNDOS);
        self.drop_sent(|old| {
            let drop = too_many > 0 && old.name == sent.name;
            too_many -= usize::from(drop);
            drop
        });
        self.sent.push(sent);
    }

    /// Take out the edits a newer one stands in place of, and the old ones.
    fn drop_sent(&mut self, mut replaced: impl FnMut(&SentEdit) -> bool) {
        for old in std::mem::take(&mut self.sent) {
            if !replaced(&old) {
                self.sent.push(old);
            } else if !old.picked {
                self.replace(&old.name, undo_sent(&old.id).code, old.at);
            }
        }
        self.sent
            .retain(|old| now().saturating_sub(old.at) < LISTED_FOR);
    }

    /// Remember that a change was made though a newer one took its place: the
    /// person may not have been told of it.
    fn replace(&mut self, name: &str, code: String, at: u64) {
        let name = name.to_owned();
        self.replaced.push(ReplacedEdit { name, code, at });
        self.replaced
            .retain(|old| now().saturating_sub(old.at) < LISTED_FOR);
    }
}

/// Refuse an Undo that cannot reach every tool it has to change.
fn require_undo_folders(setup: &Setup, tools: &[SavedSkillTool]) -> Result<()> {
    let home = setup.home_files()?;
    for target in rulesync_personal::PERSONAL_TARGETS
        .iter()
        .filter(|target| tools.contains(&target.tool))
    {
        ensure!(
            home.read(target.folder(), false)? != Snapshot::Absent,
            "{}'s folder is gone, so this change cannot be undone yet.",
            target.tool.display_name()
        );
    }
    Ok(())
}

/// Give each tool the newest copy replaced its own copy back (UX-SKILL-53).
fn undo_newest(
    setup: &Setup,
    mut store: SkillStore,
    sent: SentEdit,
    render: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
) -> Result<SkillUpdateTaken> {
    require_undo_folders(setup, &sent.tools)?;
    ensure!(
        still_holds_newer(&store.state, &sent, same_skill_reading),
        "The skill changed since, so {NOT_UNDOABLE}"
    );
    for &tool in &sent.tools {
        let (files, modes) = sent
            .own
            .get(&tool)
            .map_or((&sent.before, &sent.before_modes), |own| {
                (&own.files, &own.modes)
            });
        store.state.keep(
            &sent.name,
            SavedSkillScope::Tool { tool },
            files.clone(),
            modes.clone(),
        );
    }
    let sources = rulesync_personal::PERSONAL_TARGETS
        .iter()
        .filter(|target| sent.tools.contains(&target.tool))
        .map(|target| {
            (
                target.tool,
                store.state.sources_matching(target.tool, Some(&sent.name)),
            )
        })
        .collect();
    let mut delivery = setup.plan_skill_review(
        &sources,
        &store.state.approved_local,
        &BTreeSet::new(),
        render,
    )?;
    delivery.write_exactly(
        &sent
            .own
            .values()
            .flat_map(|own| {
                let file =
                    |(path, bytes): (&PathBuf, &Vec<u8>)| (own.folder.join(path), bytes.clone());
                own.files.iter().map(file)
            })
            .collect(),
    );
    ensure!(
        delivery.report.blocked.is_empty(),
        "A tool changed its copy since, so {NOT_UNDOABLE} ({})",
        delivery.report.blocked.join("; ")
    );
    ensure!(
        only_replaces_plain_files(&delivery.changes()),
        "A tool no longer has the skill, so {NOT_UNDOABLE}"
    );
    for &tool in &sent.tools {
        store
            .state
            .mark_reviewed(&sent.name, SavedSkillScope::Tool { tool }, BTreeSet::new());
    }
    setup.apply_skill_review(delivery)?;
    // Each copy is the person's again, down to how its header is laid out.
    let home = SkillHome::open(&setup.home)?;
    for (&tool, own) in &sent.own {
        if let Some(copy) = home.package(&own.folder, tool)? {
            store.state.approved_local.insert(own.folder.clone(), copy);
        }
    }
    store.save()?;
    Ok(SkillUpdateTaken {
        name: sent.name,
        to: String::new(),
        tools: names(&sent.tools),
        waiting: Vec::new(),
    })
}

/// Every connected tool other than `own` that holds `name` already has
/// `after` in its folder (each keeping its own blank lines), and there is at
/// least one such tool. File modes are not compared here: a holder whose
/// copy differs in what can run is refused earlier, by the plan's checks.
fn others_already_have(
    setup: &Setup,
    connected: &BTreeSet<SavedSkillTool>,
    own: SavedSkillTool,
    name: &str,
    after: &BTreeMap<PathBuf, Vec<u8>>,
) -> bool {
    let mut holders = 0;
    for target in rulesync_personal::PERSONAL_TARGETS
        .iter()
        .filter(|target| target.tool != own && connected.contains(&target.tool))
    {
        for root in target.skill_roots() {
            let folder = setup.home.join(root).join(name);
            if !folder.join("SKILL.md").is_file() {
                continue;
            }
            let found: BTreeMap<PathBuf, Vec<u8>> = after
                .keys()
                .filter_map(|path| Some((path.clone(), std::fs::read(folder.join(path)).ok()?)))
                .collect();
            if !crate::rulesync_routes::skill_files_equal_ignoring_blank_lines(after, &found) {
                return false;
            }
            holders += 1;
        }
    }
    holders > 0
}

struct Planned {
    prepared: PreparedSkillReview,
    /// The tools whose copy changes, not the one the edit came from.
    tools: Vec<SavedSkillTool>,
    absent: BTreeSet<SavedSkillTool>,
    connected: BTreeSet<SavedSkillTool>,
}

/// Plan the shared skill for every connected tool that holds it. Tools that
/// do not have the skill are left without it. `own` is the tool the edit was
/// made in, when there is one.
fn plan_for_holders(
    setup: &Setup,
    store: &mut SkillStore,
    card: &str,
    name: &str,
    own: Option<SavedSkillTool>,
    added: &BTreeSet<PathBuf>,
    render: &impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
) -> Result<Planned> {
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
        render,
        None,
    )?;
    let home = setup.home_files()?;
    let absent: BTreeSet<_> = rulesync_personal::PERSONAL_TARGETS
        .iter()
        .filter(|target| home.read(target.folder(), false).ok() == Some(Snapshot::Absent))
        .map(|target| target.tool)
        .collect();
    let without: BTreeSet<SavedSkillTool> = connected
        .iter()
        .copied()
        .filter(|&other| {
            absent.contains(&other) || lacks_the_skill(&trial.preview.files, other, name)
        })
        .collect();
    if let Some(tool) = own {
        ensure!(!without.contains(&tool), "the tool no longer has the skill");
    }
    let has_shared_source = store
        .state
        .kept
        .get(name)
        .is_some_and(|skill| skill.shared.is_some())
        || setup.adopted_skill_names()?.contains(name);
    let holders: BTreeSet<SavedSkillTool> = if own.is_none() && !has_shared_source {
        connected.difference(&absent).copied().collect()
    } else {
        connected.difference(&without).copied().collect()
    };
    let prepared = prepare_skill_review(
        setup,
        store,
        card,
        Some(SavedSkillScope::Shared),
        |_| Ok(()),
        render,
        Some(&holders),
    )?;
    let preview = &prepared.preview;
    if !preview.blocked.is_empty() {
        let reason = if prepared
            .delivery
            .report
            .blocked_codes
            .iter()
            .any(|code| code.code == Code::SkillEntryMissing)
        {
            SkillHold::ToolCopyMissing
        } else {
            SkillHold::DeliveryFailed
        };
        return Err(DeliveryFailure {
            reason,
            detail: preview.blocked.join("; "),
        }
        .into());
    }
    ensure!(
        preview.cleared_overrides.is_empty()
            && prepared
                .proposal
                .changes
                .as_ref()
                .is_none_or(|changes| changes.oversized.is_empty()),
        "a tool cannot take the edit as it is"
    );
    if own.is_none() && !has_shared_source {
        ensure!(
            holders
                .iter()
                .all(|&tool| lacks_the_skill(&preview.files, tool, name)),
            "a connected tool already has a version of this skill"
        );
    }
    let plain_changes = if own.is_none() && !has_shared_source {
        only_creates_plain_files(&preview.files)
    } else {
        let (new, rest) = split_added(&preview.files, name, added);
        only_creates_plain_files(&new) && only_replaces_plain_files(&rest)
    };
    ensure!(
        plain_changes,
        "a tool would get a different file, or one it can run"
    );
    let tools: Vec<SavedSkillTool> = holders
        .iter()
        .copied()
        .filter(|&other| Some(other) != own)
        .filter(|&other| changes_for(&preview.files, other, name).next().is_some())
        .collect();
    if own.is_some() || has_shared_source {
        ensure!(
            holders.iter().any(|&other| Some(other) != own),
            "no other tool holds this skill"
        );
    }
    let absent = connected.intersection(&absent).copied().collect();
    Ok(Planned {
        prepared,
        tools,
        connected,
        absent,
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
    let result =
        accept_skill_review(setup, store, prepared, Some(&token)).map_err(delivery_error)?;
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

/// `files` apart from the ones that write or take away the skill's `added`
/// files and the folders made for them.
fn split_added(
    files: &[SkillDeliveryChange],
    name: &str,
    added: &BTreeSet<PathBuf>,
) -> (Vec<SkillDeliveryChange>, Vec<SkillDeliveryChange>) {
    files.iter().cloned().partition(|file| {
        let folder = file.before.is_none() && file.after.as_ref().is_some_and(|f| f.directory)
            || file.after.is_none() && file.before.as_ref().is_some_and(|f| f.directory);
        added.iter().any(|path| {
            path.ancestors()
                .filter(|part| !part.as_os_str().is_empty() && (*part == path || folder))
                .any(|part| {
                    let part = part.to_string_lossy().replace('\\', "/");
                    file.path.ends_with(&format!("/{name}/{part}"))
                })
        })
    })
}

/// The files a save added, taken away again with the folders made for them.
fn only_removes_plain_files(files: &[SkillDeliveryChange]) -> bool {
    let undone: Vec<_> = files
        .iter()
        .cloned()
        .map(|mut file| {
            std::mem::swap(&mut file.before, &mut file.after);
            file
        })
        .collect();
    only_creates_plain_files(&undone)
}

/// A brand-new shared skill may be written to tools that do not have it yet:
/// only new plain files, never one that overwrites, renames or can run.
fn only_creates_plain_files(files: &[SkillDeliveryChange]) -> bool {
    let directory =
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
            && matches!((&file.before, &file.after), (None, after) if directory(after) || plain(after))
    })
}

/// The files with the description in quotes, the way `uploaded_files` writes a
/// suggestion, so a tool's own copy of it is known as the same text.
fn as_suggested(files: &BTreeMap<PathBuf, Vec<u8>>) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = files.clone();
    if let Some(bytes) = files.get_mut(Path::new("SKILL.md")) {
        if let Ok(text) = std::str::from_utf8(bytes) {
            let mut quoted = false;
            let lines: Vec<String> = text
                .lines()
                .map(|line| match line.strip_prefix("description: ") {
                    Some(says) if !quoted && !says.starts_with(['"', '\'', '|', '>']) => {
                        quoted = true;
                        format!("description: {}", serde_json::json!(says.trim_end()))
                    }
                    _ => line.to_owned(),
                })
                .collect();
            *bytes = lines.join("\n").into_bytes();
        }
    }
    files
}

/// Which saved copy of a skill an AI tool's text is, for "undone before": a
/// text differing only in trailing spaces or blank lines is the same text.
pub(super) fn text_key(name: &str, files: &BTreeMap<PathBuf, Vec<u8>>) -> Result<String> {
    let plain: BTreeMap<&PathBuf, Vec<u8>> = files
        .iter()
        .map(|(path, bytes)| {
            let text = match std::str::from_utf8(bytes) {
                Ok(text) => text
                    .lines()
                    .map(str::trim_end)
                    .filter(|line| !line.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n")
                    .into_bytes(),
                Err(_) => bytes.clone(),
            };
            (path, text)
        })
        .collect();
    fingerprint(&(name, plain))
}

/// Answer an AI tool's save `card` for all tools, with no question, when it
/// is a plain shared save (UX-SKILL-50): a held skill reaches the tools that
/// already have it the same way, and a new skill adds only plain files. The
/// skill is not from an author, nothing can run, nothing looks like a key or
/// hides, the text was not undone before, and no other version waits beside
/// it, unless every version of a held skill has a save time and this one is
/// the newest (it wins, with Undo). A save with no recorded time (stored by
/// 0.23.0) always asks.
/// `None` when the save is the skill as it already is: the card goes away.
pub(crate) fn flow_agent_save(
    setup: &Setup,
    card: &str,
    render: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
) -> Result<Option<FlowResult>> {
    flow_agent_save_where(setup, card, listens_only_here(), render)
}

/// What an AI tool's save that went on by itself wrote, and the line its
/// reply says (UX-SKILL-50).
#[derive(Debug)]
pub(crate) struct FlowResult {
    pub written: Vec<String>,
    pub id: String,
    pub added: bool,
    pub tools: usize,
    pub undo: SkillUndo,
    pub left_out: Vec<ToolLeftOut>,
}

impl FlowResult {
    pub fn told(&self, name: &str) -> String {
        let verb = if self.added {
            wenlan_types::rulesync_skill::SKILL_ADDED
        } else {
            "Updated"
        };
        let to = if self.added { "to" } else { "in" };
        let tools = if self.tools == 1 { "tool" } else { "tools" };
        // Only the person has Undo. An AI tool asked for it saves again.
        let here = if self.added {
            ""
        } else {
            " If they ask you to undo it, save the earlier text with save_skill."
        };
        let mut message = format!(
            "{verb} {name} {to} {} {tools}. The person can undo it on the Skills page or with `{} {} undo`.{here}",
            self.tools,
            wenlan_types::rulesync::TO_REVIEW_COMMAND,
            self.id
        );
        for left in &self.left_out {
            if left.why == LeftOutReason::FolderGone {
                message.push_str(&format!(" {} was left out, its folder is gone.", left.tool));
            }
        }
        message
    }
}

/// [`flow_agent_save`] for a save that already waits.
fn flow_waiting_save(
    setup: &Setup,
    card: &str,
    render: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
) -> Result<Option<FlowResult>> {
    {
        let _lock = setup.lock()?;
        let state = SkillStore::open(&setup.data)?.state;
        let draft = state
            .proposals
            .get(card)
            .context("this skill proposal is no longer current")?;
        if let Candidate::Agent { files, .. } = &draft.source {
            if already_saved(setup, &state, draft, files)? {
                // Nothing to hold back: the card goes away below.
            } else if let Some(hold) = waiting_hold(setup, &state, card, draft, files)? {
                bail!("{}", hold.sentence());
            }
        }
    }
    flow_agent_save(setup, card, render)
}

/// `flow_agent_save` with whether the daemon listens only on this computer
/// given, so that the refusal can be tested.
pub(crate) fn flow_agent_save_where(
    setup: &Setup,
    card: &str,
    only_here: bool,
    render: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
) -> Result<Option<FlowResult>> {
    let _lock = setup.lock()?;
    let mut store = SkillStore::open(&setup.data)?;
    let draft = store
        .state
        .proposals
        .get(card)
        .context("this skill proposal is no longer current")?;
    let Candidate::Agent { agent, files } = &draft.source else {
        bail!("not an AI tool's save");
    };
    let (name, agent, files, from_web) = (
        draft.name.clone(),
        agent.clone(),
        files.clone(),
        draft.web.is_some(),
    );
    if already_saved(setup, &store.state, draft, &files)? {
        // A different version another AI tool saved before waits as it did,
        // with the mark that the person left one out only if they did.
        let mut older = older_saves_beside(&store.state, card);
        older.retain(|id| {
            let note = store.state.saved.get(id);
            !note.is_some_and(|note| note.from_parked)
        });
        store.state.proposals.remove(card);
        store.state.saved.remove(card);
        store.state.collapse_agent_drafts();
        for other in older {
            if let Some(note) = store.state.saved.get_mut(&other) {
                note.from_parked = false;
            }
        }
        store.save()?;
        return Ok(None);
    }
    ensure!(
        draft.scope == SavedSkillScope::Shared,
        "not a save for every tool from this computer"
    );
    if !only_here {
        return Err(DeliveryFailure {
            reason: SkillHold::ListensBeyondComputer,
            detail: "this daemon listens beyond this computer".into(),
        }
        .into());
    }
    // The one decision of why a save is held: the person's list shows the
    // same answer (UX-SKILL-50).
    if let Some(hold) = save_hold(setup, &store.state, card, draft, &files)? {
        bail!("{}", hold.sentence());
    }
    let text = text_key(&name, &files)?;
    // The skill as every tool was given it: Wenlan's saved copy, or else the
    // one copy brought in from the tools.
    let (before, before_modes) = match store.state.kept.get(&name) {
        Some(skill) => (
            skill.shared.clone().context("no shared version")?,
            skill.shared_modes.clone(),
        ),
        None => match setup.adopted_skill_source(&name)? {
            Some(before) => {
                // Every tool must still hold exactly the text it was given, or a
                // copy a tool changed would be written over without a word.
                ensure!(
                    holders_hold(setup, &store.state, &name, &before, &render)?,
                    "a tool's copy is not the one brought in"
                );
                (before, SkillModes::default())
            }
            None => (SkillFiles::new(), SkillModes::default()),
        },
    };
    if crate::rulesync_routes::skill_files_equal_ignoring_blank_lines(&before, &files) {
        store.state.proposals.remove(card);
        store.save()?;
        return Ok(None);
    }
    let before_by = store.state.saved_by(&name);
    let Planned {
        prepared,
        tools,
        connected,
        absent,
    } = plan_for_holders(
        setup,
        &mut store,
        card,
        &name,
        None,
        &added_files(&before, &files),
        &render,
    )?;
    ensure!(!tools.is_empty(), "the save would reach no tool");
    let mut reviewed = connected;
    if let Some(skill) = store.state.kept.get_mut(&name) {
        skill
            .shared_reviewed
            .extend(reviewed.difference(&absent).copied());
        // A gone tool never given this text is still asked, also after Undo.
        reviewed.retain(|tool| skill.shared_reviewed.contains(tool));
    }
    let at = now();
    let after_modes = store
        .state
        .kept
        .get(&name)
        .map_or_else(SkillModes::default, |skill| skill.shared_modes.clone());
    store
        .state
        .flowed
        .retain(|old| at.saturating_sub(old.at) < LISTED_FOR);
    let earlier = store
        .state
        .flowed
        .iter()
        .position(|old| old.name == name && old.answer.is_none())
        .map(|index| store.state.flowed.remove(index));
    // Several saves in a row undo as one, to the text before the first.
    // What came from another computer undoes by itself.
    let joins = |old: &FlowedSave| {
        let from_library = wenlan_types::rulesync_skill::FROM_LIBRARY;
        old.agent != from_library
            && agent != from_library
            && crate::rulesync_routes::skill_files_equal_ignoring_blank_lines(&before, &old.after)
    };
    let (earlier, dropped) = match earlier {
        Some(old) if joins(&old) => (Some(old), None),
        other => (None, other),
    };
    if let Some(old) = dropped {
        let codes = old.joined.iter().cloned();
        for (code, at) in codes.chain([(old.undo().code, old.at)]) {
            store.state.replace(&old.name, code, at);
        }
    }
    let added = before.is_empty();
    let got_it = tools.iter().copied().collect();
    let omitted = left_out(setup, &name, &files, &got_it)?;
    let id = format!("{ID}save:{name}");
    let count = tools.len();
    let mut record = FlowedSave {
        id: id.clone(),
        name,
        agent,
        web_card: from_web.then(|| card.to_owned()),
        tools: tools.clone(),
        left_out: Some(omitted.clone()),
        before,
        before_modes,
        before_by,
        reviewed,
        after: files,
        after_modes,
        texts: vec![text],
        at,
        joined: Vec::new(),
        answer: None,
    };
    if let Some(old) = earlier {
        let mut joined = old.joined.clone();
        joined.push((old.undo().code, old.at));
        if record.web_card.is_none() {
            record.web_card = old.web_card;
        }
        record.before = old.before;
        record.before_modes = old.before_modes;
        record.before_by = old.before_by;
        record.reviewed = old.reviewed;
        record.tools.extend(old.tools);
        record.tools.sort();
        record.tools.dedup();
        record.joined = joined;
        record.texts.splice(0..0, old.texts);
    }
    let undo = record.undo();
    store.state.flowed.push(record);
    let token = prepared.preview.token.clone();
    let result =
        accept_skill_review(setup, store, prepared, Some(&token)).map_err(delivery_error)?;
    drop(_lock);
    if from_web {
        crate::rulesync_routes::web_suggestions::settle(setup, card, WebSuggestionStatus::Accepted);
    }
    let written = match result {
        SaveSkillResult::Saved { delivery, .. } => {
            delivery.map_or_else(Vec::new, |report| report.written)
        }
        _ => Vec::new(),
    };
    Ok(Some(FlowResult {
        written,
        id,
        added,
        tools: count,
        undo,
        left_out: omitted,
    }))
}

/// The versions other AI tools saved that wait beside `card`.
fn older_saves_beside(state: &SkillState, card: &str) -> Vec<String> {
    state
        .saved
        .get(card)
        .into_iter()
        .flat_map(|note| &note.others)
        .filter(|id| {
            state
                .parked
                .get(*id)
                .is_some_and(|draft| matches!(draft.source, Candidate::Agent { .. }))
        })
        .cloned()
        .collect()
}

/// Whether an AI tool's save reads the same as the skill Wenlan already has
/// for the same tools, such as one saved again with its description wrapped
/// differently: there is nothing to ask and nothing to write (UX-SKILL-50).
fn already_saved(
    setup: &Setup,
    state: &SkillState,
    draft: &Draft,
    files: &SkillFiles,
) -> anyhow::Result<bool> {
    if draft.web.is_some() || state.review_holds.contains_key(&draft.name) {
        return Ok(false);
    }
    let kept = state.kept.get(&draft.name);
    let before = match (draft.scope, kept) {
        (SavedSkillScope::Shared, Some(skill)) => skill.shared.clone(),
        (SavedSkillScope::Shared, None) => setup.adopted_skill_source(&draft.name)?,
        (SavedSkillScope::Tool { tool }, kept) => {
            kept.and_then(|skill| skill.tools.get(&tool).cloned())
        }
    };
    Ok(
        before
            .is_some_and(|before| wenlan_core::rulesync_skill::same_skill_reading(&before, files)),
    )
}

/// Why an AI tool's save of a shared skill does not go on by
/// itself: the first failing check, content first, then the rest. The gate
/// that sends a plain save and the list that shows why one waits both call
/// this, so the reason shown is the check that blocked it (UX-SKILL-50).
/// `None` for a save the checks do not stop, and for one they cannot judge
/// from here: a skill brought in whose tools' copies are not read.
pub(super) fn save_hold(
    setup: &Setup,
    state: &SkillState,
    id: &str,
    draft: &Draft,
    files: &SkillFiles,
) -> anyhow::Result<Option<SkillHold>> {
    if draft.scope != SavedSkillScope::Shared {
        return Ok(None);
    }
    let name = &draft.name;
    let kept = state.kept.get(name);
    let before = match kept {
        Some(skill) => skill.shared.clone(),
        None => setup.adopted_skill_source(name)?,
    };
    if let Some(before) = &before {
        // A save that changes nothing adds nothing that could be a reason.
        if !crate::rulesync_routes::skill_files_equal_ignoring_blank_lines(before, files) {
            if crate::rulesync_routes::skill_text_adds_a_command(before, files) {
                return Ok(Some(SkillHold::RunsCommand));
            }
            if let Err(refusal) =
                crate::rulesync_routes::web_suggestions::plain_skill_files(name, before, files)
            {
                if let Some(hold) = refusal.hold() {
                    return Ok(Some(hold));
                }
            }
            if before.keys().any(|path| !files.contains_key(path))
                || !added_files(before, files)
                    .iter()
                    .all(|path| is_document(path))
            {
                return Ok(Some(SkillHold::FileAddedOrRemoved));
            }
        }
    } else {
        if setup.adopted_skill_names()?.contains(name) {
            return Ok(Some(SkillHold::ToolHasOwnVersion));
        }
        let already_in_a_tool = rulesync_personal::PERSONAL_TARGETS
            .iter()
            .flat_map(|target| target.skill_roots())
            .any(|root| {
                !std::fs::symlink_metadata(setup.home.join(root).join(name))
                    .is_err_and(|e| e.kind() == ErrorKind::NotFound)
            });
        if already_in_a_tool {
            return Ok(Some(SkillHold::ToolHasOwnVersion));
        }
        if files.len() != 1 || !files.contains_key(Path::new("SKILL.md")) {
            return Ok(Some(SkillHold::FileAddedOrRemoved));
        }
        if let Err(refusal) = crate::rulesync_routes::web_suggestions::plain_skill_files(
            name,
            &SkillFiles::new(),
            files,
        ) {
            if let Some(hold) = refusal.hold() {
                return Ok(Some(hold));
            }
            return Err(refusal.into());
        }
    }
    if before.is_none()
        && crate::rulesync_routes::skill_text_adds_a_command(&SkillFiles::new(), files)
    {
        return Ok(Some(SkillHold::RunsCommand));
    }
    if state.revision(name)? != draft.base {
        return Ok(Some(SkillHold::SkillChanged));
    }
    if draft
        .web
        .as_ref()
        .is_some_and(|web| web.base_changed || web.base_conflict)
    {
        return Ok(Some(SkillHold::SkillChanged));
    }
    if state.proposals.iter().any(|(other_id, other)| {
        if other_id == id
            || other.name != *name
            || other.scope != draft.scope
            || other.web.is_some() == draft.web.is_some()
        {
            return false;
        }
        let Candidate::Agent { files: other, .. } = &other.source else {
            return false;
        };
        !crate::rulesync_routes::skill_files_equal_ignoring_blank_lines(files, other)
    }) {
        return Ok(Some(SkillHold::OtherVersion));
    }
    let key = text_key(name, files)?;
    if state
        .declined
        .iter()
        .any(|old| old.name == *name && old.key == key)
    {
        return Ok(Some(SkillHold::UndoneBefore));
    }
    if state.review_holds.contains_key(name) {
        return Ok(Some(SkillHold::UnderReview));
    }
    if setup.skill_from_an_author(name)? {
        return Ok(Some(SkillHold::FromAuthor));
    }
    if let Some(skill) = kept {
        if !skill.tools.is_empty() {
            return Ok(Some(SkillHold::ToolHasOwnVersion));
        }
        let enrolled = setup.enrolled_target_ids()?;
        let home = setup.home_files()?;
        let given = rulesync_personal::PERSONAL_TARGETS
            .iter()
            .filter(|target| enrolled.contains(target.id))
            .all(|target| {
                home.read(target.folder(), false).ok() == Some(Snapshot::Absent)
                    || skill.shared_reviewed.contains(&target.tool)
            });
        if !given {
            return Ok(Some(SkillHold::ToolNeverHadIt));
        }
    }
    let note = state.saved.get(id);
    // Several AI tools saved different versions of a skill the person holds:
    // the newest goes on and the older ones are dropped, as accepting the
    // card does. A new skill, or versions without save times, still ask.
    let newest = before.is_some() && state.saved_newest_with_times(id);
    if note.is_some_and(|note| !note.others.is_empty()) && !newest {
        return Ok(Some(SkillHold::OtherVersion));
    }
    if note.is_some_and(|note| note.from_parked) {
        return Ok(Some(SkillHold::LeftOutOther));
    }
    if !state.saved_alone_with_a_time(id) && !newest {
        return Ok(Some(SkillHold::NoSaveTime));
    }
    if note.is_some_and(|note| note.reopened) {
        return Ok(Some(SkillHold::UnderReview));
    }
    Ok(None)
}

/// Why a save that already waits still waits: a check of [`save_hold`], or a
/// file it adds. Such a save goes on only when it is made; one that has been
/// shown to the person stays theirs to answer (UX-SKILL-50).
pub(super) fn waiting_hold(
    setup: &Setup,
    state: &SkillState,
    id: &str,
    draft: &Draft,
    files: &SkillFiles,
) -> anyhow::Result<Option<SkillHold>> {
    if let Some(hold) = save_hold(setup, state, id, draft, files)? {
        return Ok(Some(hold));
    }
    if draft.scope != SavedSkillScope::Shared {
        return Ok(None);
    }
    let before = match state.kept.get(&draft.name) {
        Some(skill) => skill.shared.clone(),
        None => setup.adopted_skill_source(&draft.name)?,
    };
    Ok(before
        .is_some_and(|before| !added_files(&before, files).is_empty())
        .then_some(SkillHold::FileAddedOrRemoved))
}

/// The files `after` has and `before` does not.
fn added_files(before: &SkillFiles, after: &SkillFiles) -> BTreeSet<PathBuf> {
    after
        .keys()
        .filter(|path| !before.contains_key(*path))
        .cloned()
        .collect()
}

/// A file people and AI tools only read, by its name.
fn is_document(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| matches!(extension, "md" | "txt"))
}

/// Every connected tool that has the skill holds exactly `files`.
fn holders_hold(
    setup: &Setup,
    state: &SkillState,
    name: &str,
    files: &SkillFiles,
    render: &impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
) -> Result<bool> {
    let enrolled = setup.enrolled_target_ids()?;
    let sources = rulesync_personal::PERSONAL_TARGETS
        .iter()
        .filter(|target| enrolled.contains(target.id))
        .map(|target| {
            let mut approved = ApprovedSkills::default();
            approved.files.insert(name.to_owned(), files.clone());
            (target.tool, approved)
        })
        .collect();
    let plan =
        setup.plan_skill_review(&sources, &state.approved_local, &BTreeSet::new(), render)?;
    // A tool without the skill would only be given it; a copy that differs
    // would be changed or blocked.
    Ok(plan.report.blocked.is_empty()
        && plan.changes().iter().all(|change| {
            change.before.is_none() || change.before.as_ref().is_some_and(|file| file.directory)
        }))
}

fn check_new_skill_copies(
    setup: &Setup,
    name: &str,
    tools: &[SavedSkillTool],
    missing_ok: &BTreeSet<SavedSkillTool>,
    left_out: &BTreeSet<PathBuf>,
) -> Result<()> {
    for tool in tools {
        let mut found = false;
        for target in rulesync_personal::PERSONAL_TARGETS
            .iter()
            .filter(|t| t.tool == *tool)
        {
            for root in target.skill_roots() {
                let folder = Path::new(root).join(name);
                let path = setup.home.join(&folder);
                if std::fs::symlink_metadata(&path).is_err_and(|e| e.kind() == ErrorKind::NotFound)
                {
                    found |= left_out.contains(&folder);
                    continue;
                }
                let same = std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_dir())
                    && crate::rulesync_routes::skill_copy_matches_delivery(setup, &folder)
                        .unwrap_or(false);
                ensure!(
                    same,
                    "A tool changed its copy since, so {NOT_UNDOABLE} ({})",
                    folder.display()
                );
                found = true;
            }
        }
        ensure!(
            found || missing_ok.contains(tool),
            "A tool changed its copy since, so {NOT_UNDOABLE} ({tool:?})"
        );
    }
    Ok(())
}

fn check_new_skill_leftovers(
    setup: &Setup,
    name: &str,
    tools: &[SavedSkillTool],
    original: &BTreeSet<PathBuf>,
) -> Result<()> {
    // Only this skill's own folders count: another skill blocked in the
    // same sync says nothing about this Undo. A copy left here means a
    // tool changed it in the meantime, and the sync kept it.
    let left: BTreeSet<String> = rulesync_personal::PERSONAL_TARGETS
        .iter()
        .filter(|target| tools.contains(&target.tool))
        .filter(|target| {
            target.skill_roots().any(|root| {
                let folder = Path::new(root).join(name);
                !original.contains(&folder)
                    && std::fs::symlink_metadata(setup.home.join(folder)).is_ok()
            })
        })
        .map(|target| target.tool.display_name().to_owned())
        .collect();
    ensure!(
            left.is_empty(),
            "Wenlan no longer keeps {name}, but {tools} changed {its} copy since, so {stays}. Delete the {name} folder in {whose} {folders} if you don't want it.",
            name = name,
            its = if left.len() == 1 { "its" } else { "their" },
            stays = if left.len() == 1 { "that copy stays" } else { "those copies stay" },
            folders = if left.len() == 1 { "skills folder" } else { "skills folders" },
            whose = left.iter().map(|tool| format!("{tool}'s")).collect::<Vec<_>>().join(" and "),
            tools = left.iter().cloned().collect::<Vec<_>>().join(" and ")
        );
    Ok(())
}

/// After an Undo, let the next sync give the earlier text to a tool whose
/// folder is gone, or was when the change went out. Returns those gone now.
fn mark_undo_missed(
    setup: &Setup,
    state: &mut SkillState,
    name: &str,
    left_out: &Option<Vec<ToolLeftOut>>,
) -> Result<BTreeSet<SavedSkillTool>> {
    let enrolled = setup.enrolled_target_ids()?;
    let root = setup.home_files()?;
    let mut absent = BTreeSet::new();
    if let Some(skill) = state.kept.get_mut(name) {
        for target in rulesync_personal::PERSONAL_TARGETS {
            if !enrolled.contains(target.id) || !skill.shared_reviewed.contains(&target.tool) {
                continue;
            }
            let gone = root.read(target.folder(), false)? == Snapshot::Absent;
            if gone {
                absent.insert(target.tool);
            }
            let left = left_out.iter().flatten().any(|left| {
                left.why == LeftOutReason::FolderGone && left.tool == target.tool.display_name()
            });
            if gone || left {
                skill.missed_tools.insert(target.tool);
            }
        }
    }
    Ok(absent)
}

/// Give every tool the text from before an AI tool's saves went on by
/// themselves, and remember those texts as declined.
fn undo_flowed(
    setup: &Setup,
    id: &str,
    render: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
) -> Result<Option<SkillUpdateTaken>> {
    let _lock = setup.lock()?;
    let mut store = SkillStore::open(&setup.data)?;
    let Some(at) = store.state.flowed.iter().position(|saved| saved.id == id) else {
        return Ok(None);
    };
    if store.state.flowed[at].answer.is_some() {
        drop(_lock);
        return undo_answer(setup, id, render).map(Some);
    }
    let flowed = store.state.flowed.remove(at);
    ensure!(
        still_holds(
            &store.state,
            &flowed.name,
            &flowed.after,
            crate::rulesync_routes::skill_files_equal_ignoring_blank_lines
        ),
        "The skill changed since, so {NOT_UNDOABLE}"
    );
    if flowed.before.is_empty() {
        require_undo_folders(setup, &flowed.tools)?;
        let left_out = super::removed_by_hand_folders(&setup.data)?;
        check_new_skill_copies(
            setup,
            &flowed.name,
            &flowed.tools,
            &BTreeSet::new(),
            &left_out,
        )?;
        store.state.remove_kept(&flowed.name)?;
        let at = now();
        store
            .state
            .declined
            .extend(flowed.texts.into_iter().map(|key| DeclinedText {
                name: flowed.name.clone(),
                key,
                at,
            }));
        store.save()?;
        drop(_lock);
        crate::rulesync_routes::sync_registry_in(setup, &render, || Ok(()))?;
        if let Some(card) = &flowed.web_card {
            crate::rulesync_routes::web_suggestions::settle_undone(setup, card);
        }
        check_new_skill_leftovers(setup, &flowed.name, &flowed.tools, &BTreeSet::new())?;
        return Ok(Some(SkillUpdateTaken {
            name: flowed.name,
            to: String::new(),
            tools: names(&flowed.tools),
            waiting: Vec::new(),
        }));
    }
    let added = added_files(&flowed.before, &flowed.after);
    store.state.keep(
        &flowed.name,
        SavedSkillScope::Shared,
        flowed.before,
        flowed.before_modes,
    );
    store.state.credit(&flowed.name, flowed.before_by);
    let sources = rulesync_personal::PERSONAL_TARGETS
        .iter()
        .filter(|target| flowed.tools.contains(&target.tool))
        .map(|target| {
            (
                target.tool,
                store
                    .state
                    .sources_matching(target.tool, Some(&flowed.name)),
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
    let (taken, rest) = split_added(&delivery.changes(), &flowed.name, &added);
    ensure!(
        only_removes_plain_files(&taken) && only_replaces_plain_files(&rest),
        "A tool no longer has the skill, so {NOT_UNDOABLE}"
    );
    let at = now();
    store
        .state
        .declined
        .extend(flowed.texts.into_iter().map(|key| DeclinedText {
            name: flowed.name.clone(),
            key,
            at,
        }));
    store.state.mark_reviewed(
        &flowed.name,
        SavedSkillScope::Shared,
        delivery.tools.clone(),
    );
    if let Some(skill) = store.state.kept.get_mut(&flowed.name) {
        skill.shared_reviewed = flowed.reviewed;
    }
    let absent = mark_undo_missed(setup, &mut store.state, &flowed.name, &flowed.left_out)?;
    setup.apply_skill_review(delivery)?;
    store.save()?;
    drop(_lock);
    if let Some(card) = &flowed.web_card {
        crate::rulesync_routes::web_suggestions::settle_undone(setup, card);
    }
    Ok(Some(SkillUpdateTaken {
        name: flowed.name,
        to: String::new(),
        tools: names(
            &flowed
                .tools
                .iter()
                .copied()
                .filter(|tool| !absent.contains(tool))
                .collect::<Vec<_>>(),
        ),
        waiting: Vec::new(),
    }))
}

fn undo_answer(
    setup: &Setup,
    id: &str,
    render: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
) -> Result<SkillUpdateTaken> {
    let lock = setup.lock()?;
    let mut store = SkillStore::open(&setup.data)?;
    let at = store
        .state
        .flowed
        .iter()
        .position(|saved| saved.id == id)
        .context(NOT_UNDOABLE)?;
    let flowed = store.state.flowed.remove(at);
    let answer = flowed.answer.as_ref().context(NOT_UNDOABLE)?;
    let draft = &answer.drafts[&answer.card_id];
    if let Some(reason) = answer_refusal(&store.state, &flowed)? {
        bail!("{reason}");
    }
    if !answer.dismissed {
        if answer.previous.is_none() && answer.adopted.is_empty() {
            require_undo_folders(setup, &flowed.tools)?;
        }
        let mut missing_ok: BTreeSet<_> = flowed
            .tools
            .iter()
            .copied()
            .filter(|tool| {
                answer
                    .previous
                    .as_ref()
                    .is_some_and(|previous| !previous.applies_to(*tool))
            })
            .collect();
        let home = setup.home_files()?;
        for target in rulesync_personal::PERSONAL_TARGETS
            .iter()
            .filter(|target| flowed.tools.contains(&target.tool))
        {
            if home.read(target.folder(), false)? == Snapshot::Absent {
                missing_ok.insert(target.tool);
            }
        }
        // A tool the person deleted its copy from has none to look at, and
        // stays without it, when the version put back is for every tool too.
        // A copy that was the person's own before Wenlan is not that.
        let every = match &answer.previous {
            None => answer.adopted.is_empty(),
            Some(previous) => {
                flowed.tools.len() > 1 && flowed.tools.iter().all(|tool| previous.applies_to(*tool))
            }
        };
        let left_out = if every {
            super::removed_by_hand_folders(&setup.data)?
        } else {
            BTreeSet::new()
        };
        check_new_skill_copies(setup, &flowed.name, &flowed.tools, &missing_ok, &left_out)?;
        if let Some(previous) = &answer.previous {
            store
                .state
                .kept
                .insert(flowed.name.clone(), previous.clone());
            ensure!(
                store.state.revision(&flowed.name)? == draft.base,
                "The skill changed since, so {NOT_UNDOABLE}"
            );
            let sources = rulesync_personal::PERSONAL_TARGETS
                .iter()
                .filter(|target| flowed.tools.contains(&target.tool))
                .map(|target| {
                    (
                        target.tool,
                        store
                            .state
                            .sources_matching(target.tool, Some(&flowed.name)),
                    )
                })
                .collect();
            let mut delivery = setup.plan_skill_review(
                &sources,
                &store.state.approved_local,
                &BTreeSet::new(),
                &render,
            )?;
            let missing: BTreeSet<_> = rulesync_personal::PERSONAL_TARGETS
                .iter()
                .filter(|target| {
                    flowed.tools.contains(&target.tool) && !previous.applies_to(target.tool)
                })
                .flat_map(|target| {
                    target
                        .skill_roots()
                        .map(|root| Path::new(root).join(&flowed.name))
                })
                .collect();
            setup.plan_skill_undo_removals(&mut delivery, &flowed.name, &missing)?;
            ensure!(
                delivery.report.blocked.is_empty(),
                "A tool changed its copy since, so {NOT_UNDOABLE} ({})",
                delivery.report.blocked.join("; ")
            );
            setup.apply_skill_review(delivery)?;
        } else {
            let declines: Vec<_> = store
                .state
                .declined
                .iter()
                .filter(|old| old.name == flowed.name)
                .cloned()
                .collect();
            store.state.remove_kept(&flowed.name)?;
            store.state.declined.extend(declines);
        }
    }
    if !answer.dismissed {
        for key in &flowed.texts {
            if !store
                .state
                .declined
                .iter()
                .any(|old| old.name == flowed.name && old.key == *key)
            {
                store.state.declined.push(DeclinedText {
                    name: flowed.name.clone(),
                    key: key.clone(),
                    at: now(),
                });
            }
        }
    }
    if answer.dismissed && answer.decline_added {
        if let Some(other) = store.state.flowed.iter_mut().find(|other| {
            other.name == flowed.name
                && other.answer.as_ref().is_some_and(|answer| answer.dismissed)
                && other.texts.iter().any(|key| flowed.texts.contains(key))
        }) {
            if let Some(other_answer) = &mut other.answer {
                other_answer.decline_added = true;
            }
        } else {
            store
                .state
                .declined
                .retain(|old| old.name != flowed.name || !flowed.texts.contains(&old.key));
        }
    }
    if answer.dismissed {
        for id in answer.parked.keys() {
            if let Some(promoted) = store.state.proposals.remove(id) {
                store.state.parked.insert(id.clone(), promoted);
            }
        }
        if let Some(note) = answer.saved.get(&answer.card_id) {
            store
                .state
                .saved
                .insert(answer.card_id.clone(), note.clone());
        }
    } else {
        store
            .state
            .proposals
            .retain(|id, _| !answer.parked.contains_key(id));
        store.state.parked.extend(answer.parked.clone());
        store.state.saved.extend(answer.saved.clone());
    }
    store.state.proposals.extend(answer.drafts.clone());
    for id in answer.drafts.keys().chain(answer.parked.keys()) {
        if store.state.proposals.contains_key(id) || store.state.parked.contains_key(id) {
            store.state.outdated.retain(|item| &item.id != id);
            store.state.outdated_drafts.remove(id);
        }
    }
    store
        .state
        .saved
        .entry(answer.card_id.clone())
        .or_default()
        .reopened = true;
    let absent = if answer.dismissed {
        BTreeSet::new()
    } else {
        mark_undo_missed(setup, &mut store.state, &flowed.name, &flowed.left_out)?
    };
    store.save()?;
    drop(lock);
    if let Some(card) = &flowed.web_card {
        crate::rulesync_routes::web_suggestions::reopen(setup, card, answer.dismissed);
    }
    if !answer.dismissed && answer.previous.is_none() {
        crate::rulesync_routes::sync_registry_in(setup, &render, || Ok(()))?;
        check_new_skill_leftovers(setup, &flowed.name, &flowed.tools, &answer.adopted)?;
    }
    Ok(SkillUpdateTaken {
        name: flowed.name,
        to: String::new(),
        tools: names(
            &flowed
                .tools
                .iter()
                .copied()
                .filter(|tool| !absent.contains(tool))
                .collect::<Vec<_>>(),
        ),
        waiting: Vec::new(),
    })
}

/// Give the other tools the earlier skill back. The edit stays in the tool
/// it was made in, as that tool's own version.
pub(crate) fn undo_sent_edit(
    setup: &Setup,
    id: &str,
    render: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
) -> Result<SkillUpdateTaken> {
    if let Some(taken) = undo_flowed(setup, id, &render)? {
        return Ok(taken);
    }
    let _lock = setup.lock()?;
    let mut store = SkillStore::open(&setup.data)?;
    let at = store
        .state
        .sent
        .iter()
        .position(|sent| sent.id == id)
        .context(NOT_UNDOABLE)?;
    let sent = store.state.sent.remove(at);
    if sent.twin {
        return undo_newest(setup, store, sent, render);
    }
    if sent.before.is_empty() {
        require_undo_folders(setup, &sent.tools)?;
    }
    ensure!(
        still_holds(
            &store.state,
            &sent.name,
            &sent.after,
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
    store.state.credit(&sent.name, sent.before_by);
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
    let absent = mark_undo_missed(setup, &mut store.state, &sent.name, &sent.left_out)?;
    store
        .state
        .mark_reviewed(&sent.name, own, delivery.tools.clone());
    setup.apply_skill_review(delivery)?;
    store.save()?;
    Ok(SkillUpdateTaken {
        name: sent.name,
        to: sent.tool.display_name().to_owned(),
        tools: names(
            &sent
                .tools
                .iter()
                .copied()
                .filter(|tool| !absent.contains(tool))
                .collect::<Vec<_>>(),
        ),
        waiting: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// See what changed leaves no part out: a header line other than the
    /// description counts, and a wrapped description does not.
    #[test]
    fn ux_skill_53_what_changed_covers_the_whole_header() {
        let before = "---\nname: eli5\ndescription: Explain it simply\nmodel: small\n---\nBody.\n";
        let wrapped = before.replace("Explain it simply", ">-\n  Explain it\n  simply");
        assert_eq!(words_of(before), words_of(&wrapped));
        let other = before.replace("model: small", "model: large");
        assert_ne!(words_of(before), words_of(&other));
    }
}
