// SPDX-License-Identifier: Apache-2.0
//! Who wrote each sentence, sentence proposals, and the sentence write gate.
//!
//! The derivation itself is pure (`crate::authorship`); this module reads its
//! inputs (page history, the sentence history entries, the stored citations
//! and their sources) and writes the decisions:
//!
//! - [`sentence_gate`] is the write gate for a machine write that would land:
//!   it keeps every sentence that is the person's (or of unknown origin on a
//!   human-owned or review-locked page, or imported original text) and plans
//!   one `sentence.propose` entry for each such sentence the write changed or
//!   dropped, but only when the facts behind that sentence changed (its
//!   source does not back it, changed since it was cited, or disproves it).
//!   A rewording alone is dropped and the sentence stays as the person wrote
//!   it, so the person reviews as little as possible. It applies to every
//!   page: there is no "AI may edit directly" mode. On a locked page
//!   (`review_required`) every sentence is protected; a locked write that
//!   would add sentences still stages a whole-page card before this gate.
//! - [`propose_sentence`], [`accept_sentence_proposal`],
//!   [`reject_sentence_proposal`] and [`flag_sentence`] are the per-sentence
//!   decisions, each one history entry. They sit beside the whole-page
//!   revision cards; neither replaces the other.
//! - [`page_sentences`] and [`recheck_sentence`] answer "who said it and how
//!   well is it backed", per sentence.
//! - [`ask_ai_to_fix`] is the AI's fix for a sentence the person flagged and
//!   asked the AI to fix (UX-WHO-3): one model call, filed as an ordinary
//!   pending proposal.

use std::collections::{HashMap, HashSet};

use wenlan_types::authorship::{
    ActorKind, AiEditMode, EvidenceState, HistoryActor, HistoryEntry, HistoryTarget, PageSentence,
    PageSentencesResponse, SentenceAcceptResponse, SentenceAuthor, SentenceAuthorship,
    SentenceCitation, SentenceFlagResponse, SentenceProposal, SentenceProposalStatus,
    SentenceRecheckResponse, TurnedDownChange, WeakReason, OP_SENTENCE_ACCEPT, OP_SENTENCE_FLAG,
    OP_SENTENCE_PROPOSE, OP_SENTENCE_REJECT, OP_SENTENCE_REVERT,
};
use wenlan_types::authorship::{LastAiUpdate, SentenceRevertResponse};
use wenlan_types::pages::PageCitation;
use wenlan_types::responses::PageChangelogEntry;

use crate::authorship::{self, GatePlan, SentenceUnit, VersionText};
use crate::db::sentence_history::NewHistoryEntry;
use crate::db::MemoryDB;
use crate::error::WenlanError;
use crate::pages::Page;

/// How many versions the derivation reads. A page with more starts its
/// derivation from unknown origin at the oldest version read.
const HISTORY_LIMIT: i64 = 2_000;

/// `edited_by` of the synthetic version standing for a body that differs from
/// the newest history row (a write that left no history row). Unknown origin.
const UNRECORDED_WRITE: &str = "unrecorded";

fn page_target(page_id: &str) -> HistoryTarget {
    HistoryTarget {
        kind: "page".to_string(),
        id: page_id.to_string(),
    }
}

fn person() -> HistoryActor {
    HistoryActor {
        kind: ActorKind::Person,
        name: "human".to_string(),
        agent: None,
        session: None,
    }
}

fn str_field<'a>(entry: &'a HistoryEntry, key: &str) -> Option<&'a str> {
    entry.data.get(key).and_then(serde_json::Value::as_str)
}

/// The page's AI-change mode. One rule for every page: the AI updates its
/// own untouched sentences and proposes on the person's. The page's lock
/// (`review_required`) makes every AI change wait for the person.
pub fn ai_edit_mode(page: &Page) -> AiEditMode {
    if page.review_required {
        AiEditMode::Locked
    } else {
        AiEditMode::Propose
    }
}

/// A page whose unknown-origin sentences are protected like the person's.
pub(crate) fn guarded(page: &Page) -> bool {
    crate::post_write::page_is_human_owned(page) || page.review_required
}

/// The creation kind that decides who wrote a page's first version when
/// that version is an older `create` row. Newer pages record
/// `person_create` or `agent_create` and need none of this.
///
/// `authored` alone does not mean the person wrote it: an AI tool's page
/// with no sources lands as `authored` too. An authored page no person has
/// touched was an AI tool's. Once the person has edited it, `user_edited`
/// says only that they edited it, not that they made it ("having seen it
/// does not make it yours"), so its first version's author is unknown: the
/// person's edits still count as theirs, the rest stays unattributed.
fn birth_kind<'a>(page: &'a Page, history: &[crate::db::PageHistoryEntry]) -> &'a str {
    if page.creation_kind != "authored" {
        return &page.creation_kind;
    }
    if !page.user_edited {
        return "agent_authored";
    }
    let person_edited_later = history.iter().any(|entry| {
        entry.version > 1
            && authorship::version_author(&entry.edited_by, "") == authorship::VersionAuthor::Person
    });
    if person_edited_later {
        "legacy_authored"
    } else {
        "authored"
    }
}

/// Who wrote `page`'s first version, given its history (any order).
/// `None` when the first version is no longer in `history`.
pub fn first_version_author(
    page: &Page,
    history: &[crate::db::PageHistoryEntry],
) -> Option<authorship::VersionAuthor> {
    let first = history.iter().find(|entry| entry.version == 1)?;
    Some(authorship::version_author(
        &first.edited_by,
        birth_kind(page, history),
    ))
}

/// Derive who wrote each sentence of `page`'s current body.
pub async fn page_authorship(
    db: &MemoryDB,
    page: &Page,
) -> Result<Vec<SentenceAuthorship>, WenlanError> {
    let history = db.list_page_history(&page.id, HISTORY_LIMIT).await?;
    let truncated = i64::try_from(history.len()).unwrap_or(i64::MAX) >= HISTORY_LIMIT;
    let mut versions: Vec<VersionText<'_>> = history
        .iter()
        .rev()
        .map(|entry| VersionText {
            version: entry.version,
            edited_by: &entry.edited_by,
            content: &entry.content,
        })
        .collect();
    if history
        .first()
        .is_none_or(|newest| newest.content != page.content)
    {
        versions.push(VersionText {
            version: page.version,
            edited_by: UNRECORDED_WRITE,
            content: &page.content,
        });
    }
    let mut accepted: HashMap<i64, HashSet<String>> = HashMap::new();
    let mut restored: HashMap<i64, HashSet<String>> = HashMap::new();
    let mut put_back: HashMap<i64, i64> = HashMap::new();
    for entry in db.list_sentence_history("page", &page.id).await? {
        let Some(version) = entry.version else {
            continue;
        };
        match entry.op.as_str() {
            OP_SENTENCE_ACCEPT => {
                if let Some(hash) = str_field(&entry, "accepted_hash") {
                    accepted
                        .entry(version)
                        .or_default()
                        .insert(hash.to_string());
                }
            }
            OP_SENTENCE_REVERT => {
                if let Some(from) = entry.data.get("restored_from").and_then(|v| v.as_i64()) {
                    put_back.insert(version, from);
                }
                let hashes = entry
                    .data
                    .get("restored_hashes")
                    .and_then(serde_json::Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(serde_json::Value::as_str)
                    .map(str::to_string);
                restored.entry(version).or_default().extend(hashes);
            }
            _ => {}
        }
    }
    Ok(authorship::derive_authorship(
        &page.id,
        birth_kind(page, &history),
        &versions,
        &accepted,
        &restored,
        &put_back,
        truncated,
    ))
}

/// Does `page` hold a sentence the person wrote, edited or accepted? A forced
/// rebuild of such a page waits as one whole-page revision card even when no
/// ownership flag is set. Original (imported) text and text of unknown origin
/// do not count: the sentence gate keeps those in place and regenerates the
/// AI's sentences around them, with no card (`sentence_gate`).
pub(crate) async fn holds_person_sentences(
    db: &MemoryDB,
    page: &Page,
) -> Result<bool, WenlanError> {
    Ok(page_authorship(db, page)
        .await?
        .iter()
        .any(|row| row.author == SentenceAuthor::Person))
}

/// The writers whose change nobody asked for or accepted.
const AI_OWN_WRITERS: [&str; 6] = [
    "agent_refresh",
    "distill",
    "re_distill",
    "page_growth",
    "link_rename",
    "citation_backfill",
];

/// Does a rewrite of the whole of `page` wait for the person because the page is
/// theirs? A page with few or no sources is `authored` whoever wrote it, so that
/// kind alone does not say. It is an AI tool's own only when its history says a
/// tool made it, every sentence is known to be the AI's and no other member's,
/// and every change in its log is this person's AI's own. The lock is the
/// caller's to ask about.
pub(crate) async fn is_the_persons(db: &MemoryDB, page: &Page) -> Result<bool, WenlanError> {
    is_the_persons_beside(db, page, &[]).await
}

/// The same about the text alone. Who gave a page a new name or Space is not
/// on record, and neither is a word on the page.
pub(crate) async fn text_is_the_persons(db: &MemoryDB, page: &Page) -> Result<bool, WenlanError> {
    is_the_persons_beside(db, page, &["title_rename", "space_move"]).await
}

async fn is_the_persons_beside(
    db: &MemoryDB,
    page: &Page,
    no_text: &[&str],
) -> Result<bool, WenlanError> {
    if page.user_edited || !crate::post_write::page_is_human_owned(page) {
        return Ok(page.user_edited);
    }
    let history = db.list_page_history(&page.id, HISTORY_LIMIT).await?;
    let only_ai_versions = history.iter().all(|entry| {
        entry.version == 1 && entry.edited_by == "agent_create"
            || AI_OWN_WRITERS.contains(&entry.edited_by.as_str())
            || no_text.contains(&entry.edited_by.as_str())
    });
    let made_by_a_tool = db
        .page_birth_agent(&page.id)
        .await?
        .is_some_and(|tool| is_an_ai_tool(&tool));
    if !made_by_a_tool || !only_ai_versions || !only_ai_changes_logged(page, no_text) {
        return Ok(true);
    }
    Ok(page_authorship(db, page)
        .await?
        .iter()
        .any(|row| row.author != SentenceAuthor::Ai || row.shared))
}

/// Is `name` one of this person's AI tools? Not when nobody is named; when a
/// person may be typing, in the terminal or in a note file older Wenlans filed
/// as a tool's; not Wenlan itself (once named Origin), which writes some pages
/// on the person's yes, such as a Space's accepted rules; and not a team
/// member's tool.
fn is_an_ai_tool(name: &str) -> bool {
    !matches!(name, "" | "unknown" | "human" | "fs_edit")
        && !name.starts_with("wenlan")
        && !name.starts_with("origin")
        && wenlan_types::team::split_team_agent(name).is_none()
}

/// Sentences do not show who took text out, so the change log must name only
/// AI writes nobody asked for: not a save, an accepted change, a request in
/// chat, a synced or restored version, or a member's tool. The log keeps its
/// newest entries, so a full or unreadable one may have lost such a line.
fn only_ai_changes_logged(page: &Page, no_text: &[&str]) -> bool {
    const LOG_CAP: usize = 20;
    let raw = page.changelog.as_deref().unwrap_or("[]");
    let Ok(log) = serde_json::from_str::<Vec<serde_json::Value>>(raw) else {
        return false;
    };
    log.len() < LOG_CAP
        && log.iter().all(|entry| {
            let field = |name: &str| entry[name].as_str().unwrap_or_default();
            let by = field("edited_by");
            (AI_OWN_WRITERS.contains(&by) || no_text.contains(&by))
                && (by != "agent_refresh" || is_an_ai_tool(field("agent")))
                && entry["restored_from"].is_null()
        })
}

/// The machine-write gate. The plan is `None` when the write lands as
/// written: nothing the person owns is touched. The flag says the page holds protected sentences at all, which a
/// forced rebuild uses to keep the page marked as the person's.
pub(crate) async fn sentence_gate(
    db: &MemoryDB,
    page: &Page,
    new_content: &str,
) -> Result<(Option<GatePlan>, bool), WenlanError> {
    let rows = page_authorship(db, page).await?;
    let guard = guarded(page);
    let owned: HashSet<usize> = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| authorship::row_is_protected(row, guard))
        .map(|(idx, _)| idx)
        .collect();
    // The lock protects every sentence, the AI's own included.
    let protected: HashSet<usize> = if page.review_required {
        (0..rows.len()).collect()
    } else {
        owned.clone()
    };
    let mut plan = authorship::plan_sentence_gate(&page.content, new_content, &protected);
    if let Some(plan) = plan.as_mut() {
        let units = authorship::sentence_units(&page.content);
        let reasons = unit_reasons(db, page, &units).await?;
        let by_hash: HashMap<&str, WeakReason> = units
            .iter()
            .zip(&reasons)
            .filter_map(|(unit, reason)| Some((unit.hash.as_str(), (*reason)?)))
            .collect();
        let (proposals, dropped) = std::mem::take(&mut plan.proposals)
            .into_iter()
            .map(|mut proposal| {
                proposal.reason = by_hash.get(proposal.sentence_hash.as_str()).copied();
                proposal
            })
            // A proposal names its sentence by hash, so accepting one for a line
            // the page has twice could change the other copy.
            .partition(|proposal| {
                proposal.reason.is_some()
                    && units
                        .iter()
                        .filter(|unit| unit.hash == proposal.sentence_hash)
                        .count()
                        == 1
            });
        plan.proposals = proposals;
        plan.dropped = dropped;
    }
    Ok((plan, !owned.is_empty()))
}

/// Under the page lock, would this machine write only change sentences the
/// page already has? Then every change is a sentence proposal (or dropped as
/// a rewording) and nothing lands. A write that adds sentences is not, and
/// still waits as a whole-page revision card.
pub async fn locked_write_only_changes_sentences(
    db: &MemoryDB,
    page: &Page,
    new_content: &str,
) -> Result<bool, WenlanError> {
    let (plan, _) = sentence_gate(db, page, new_content).await?;
    let landing = plan
        .as_ref()
        .map_or(new_content, |plan| plan.content.as_str());
    let norms = |body: &str| -> Vec<String> {
        authorship::sentence_units(body)
            .into_iter()
            .map(|unit| unit.norm)
            .collect()
    };
    Ok(norms(landing) == norms(&page.content))
}

/// Would a machine write of `new_content` change or drop a sentence that is
/// the person's (or another member's, or, on a human-owned or locked page,
/// of unknown origin)? Those are the sentences only the person may have
/// changed (UX-WHO-2): putting back an earlier version that touches them
/// needs the person's explicit request. The lock's protection of the AI's
/// own sentences is not counted here; the lock still stages a card.
pub async fn write_touches_person_sentences(
    db: &MemoryDB,
    page: &Page,
    new_content: &str,
) -> Result<bool, WenlanError> {
    let rows = page_authorship(db, page).await?;
    let guard = guarded(page);
    let owned: HashSet<usize> = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| authorship::row_is_protected(row, guard))
        .map(|(idx, _)| idx)
        .collect();
    Ok(authorship::plan_sentence_gate(&page.content, new_content, &owned).is_some())
}

/// The facts-changed reason of a sentence: the strongest of its citation
/// problems. A missing citation is not one; nothing about the facts changed.
fn facts_changed(weak: &[WeakReason]) -> Option<WeakReason> {
    [
        WeakReason::Disproven,
        WeakReason::Unsupported,
        WeakReason::Stale,
    ]
    .into_iter()
    .find(|reason| weak.contains(reason))
}

/// Each unit's citations, in unit order.
async fn unit_citations(
    db: &MemoryDB,
    page: &Page,
    units: &[SentenceUnit],
) -> Result<Vec<Vec<SentenceCitation>>, WenlanError> {
    let states = source_states(db, &page.citations, page).await?.0;
    let by_occurrence: HashMap<u32, &PageCitation> =
        page.citations.iter().map(|c| (c.occurrence, c)).collect();
    let markers = occurrence_units(&page.content, units);
    Ok((0..units.len())
        .map(|idx| {
            markers
                .iter()
                .enumerate()
                .filter(|(_, at)| **at == Some(idx))
                .map(|(k, _)| {
                    let occurrence = u32::try_from(k + 1).unwrap_or(u32::MAX);
                    sentence_citation(
                        occurrence,
                        &page.content,
                        by_occurrence.get(&occurrence).copied(),
                        &states,
                    )
                })
                .collect()
        })
        .collect())
}

/// Each unit's facts-changed reason, in unit order.
async fn unit_reasons(
    db: &MemoryDB,
    page: &Page,
    units: &[SentenceUnit],
) -> Result<Vec<Option<WeakReason>>, WenlanError> {
    Ok(unit_citations(db, page, units)
        .await?
        .iter()
        .map(|citations| facts_changed(&weak_reasons(citations, false)))
        .collect())
}

/// The proposals of a page, oldest first, with their state. One an Undo took
/// away is left out: nobody said no to it, so it may be made again.
fn proposals_from(entries: &[HistoryEntry], page_id: &str) -> Vec<SentenceProposal> {
    let mut decided: HashMap<&str, SentenceProposalStatus> = HashMap::new();
    for entry in entries {
        let status = match entry.op.as_str() {
            OP_SENTENCE_ACCEPT => SentenceProposalStatus::Accepted,
            OP_SENTENCE_REJECT => SentenceProposalStatus::Rejected,
            _ => continue,
        };
        if let Some(id) = str_field(entry, "proposal_id") {
            decided.insert(id, status);
        }
    }
    let withdrawn: HashSet<&str> = entries
        .iter()
        .filter(|entry| entry.data["withdrawn"] == true)
        .filter_map(|entry| str_field(entry, "proposal_id"))
        .collect();
    entries
        .iter()
        .filter(|entry| entry.op == OP_SENTENCE_PROPOSE)
        .filter_map(|entry| {
            let id = str_field(entry, "proposal_id").filter(|id| !withdrawn.contains(id))?;
            Some(SentenceProposal {
                id: id.to_string(),
                page_id: page_id.to_string(),
                version: entry.version.unwrap_or(0),
                sentence_hash: str_field(entry, "sentence_hash")?.to_string(),
                before: str_field(entry, "before").unwrap_or_default().to_string(),
                after: entry.text.clone().unwrap_or_default(),
                why: entry.why.clone(),
                reason: entry
                    .data
                    .get("reason")
                    .and_then(|value| serde_json::from_value(value.clone()).ok()),
                actor: entry.actor.clone(),
                ts: entry.ts,
                status: decided
                    .get(id)
                    .copied()
                    .unwrap_or(SentenceProposalStatus::Pending),
            })
        })
        .collect()
}

/// The proposal already waiting for this sentence with exactly this text, if
/// any: filing it again would only repeat it.
fn pending_same<'a>(
    existing: &'a [SentenceProposal],
    sentence_hash: &str,
    after: &str,
) -> Option<&'a SentenceProposal> {
    existing.iter().find(|p| {
        p.status == SentenceProposalStatus::Pending
            && p.sentence_hash == sentence_hash
            && p.after == after
    })
}

/// What staging a gate plan did: the proposals it added, and every change the
/// write wanted that did not land, for the caller to report.
pub(crate) struct StagedGate {
    pub ids: Vec<String>,
    pub not_applied: Vec<wenlan_types::responses::EditNotApplied>,
}

/// Every change of `plan` that did not land, before anything is staged: the
/// proposals carry no id yet. Used when staging them failed.
pub(crate) fn gate_not_applied(plan: &GatePlan) -> Vec<wenlan_types::responses::EditNotApplied> {
    plan.proposals
        .iter()
        .chain(&plan.dropped)
        .map(|proposal| not_applied(proposal, None))
        .collect()
}

fn not_applied(
    proposal: &authorship::PlannedProposal,
    proposal_id: Option<String>,
) -> wenlan_types::responses::EditNotApplied {
    wenlan_types::responses::EditNotApplied {
        sentence_hash: proposal.sentence_hash.clone(),
        before: proposal.before.clone(),
        after: proposal.after.clone(),
        proposal_id,
    }
}

/// Stage the proposals of a gate plan against the version they now apply to:
/// the kept sentences are unchanged in it. A pending proposal with the same
/// sentence and text is not staged twice; the report names the one already
/// waiting. Returns the new proposal ids and the report of every change that
/// did not land, the dropped rewordings included.
pub(crate) async fn stage_gate_proposals(
    db: &MemoryDB,
    page_id: &str,
    version: i64,
    plan: &GatePlan,
    edited_by: &str,
    agent: Option<&str>,
    member_scope: Option<&crate::read_scope::ReadScope>,
) -> Result<StagedGate, WenlanError> {
    let existing = proposals_from(&db.list_sentence_history("page", page_id).await?, page_id);
    let actor = HistoryActor {
        kind: ActorKind::Ai,
        name: edited_by.to_string(),
        agent: agent.map(str::to_string),
        session: None,
    };
    let tx = format!("tx_{}", uuid::Uuid::new_v4().simple());
    let mut ids = Vec::new();
    let mut report = Vec::new();
    for proposal in &plan.proposals {
        if let Some(waiting) = pending_same(&existing, &proposal.sentence_hash, &proposal.after) {
            report.push(not_applied(proposal, Some(waiting.id.clone())));
            continue;
        }
        let id = format!("sp_{}", uuid::Uuid::new_v4().simple());
        append_proposal(
            db,
            page_id,
            version,
            &tx,
            &actor,
            &id,
            &proposal.sentence_hash,
            &proposal.before,
            &proposal.after,
            Some("the facts behind a sentence that is yours changed, so it is a proposal"),
            proposal.reason,
            member_scope,
            None,
        )
        .await?;
        report.push(not_applied(proposal, Some(id.clone())));
        ids.push(id);
    }
    report.extend(
        plan.dropped
            .iter()
            .map(|proposal| not_applied(proposal, None)),
    );
    Ok(StagedGate {
        ids,
        not_applied: report,
    })
}

#[allow(clippy::too_many_arguments)]
async fn append_proposal(
    db: &MemoryDB,
    page_id: &str,
    version: i64,
    tx: &str,
    actor: &HistoryActor,
    id: &str,
    sentence_hash: &str,
    before: &str,
    after: &str,
    why: Option<&str>,
    reason: Option<WeakReason>,
    member_scope: Option<&crate::read_scope::ReadScope>,
    contradicted_by: Option<&str>,
) -> Result<i64, WenlanError> {
    let mut data = serde_json::json!({
        "proposal_id": id,
        "sentence_hash": sentence_hash,
        "before": before,
    });
    if let Some(memory_id) = contradicted_by {
        data["contradicted_by"] = serde_json::json!(memory_id);
    }
    if let Some(reason) = reason {
        data["reason"] = serde_json::to_value(reason)?;
    }
    let after_hash = (!after.is_empty())
        .then(|| authorship::sentence_hash(&authorship::normalize_sentence(after)));
    db.append_sentence_history_for(
        NewHistoryEntry {
            ts: chrono::Utc::now().timestamp(),
            tx,
            actor,
            op: OP_SENTENCE_PROPOSE,
            target: &page_target(page_id),
            version: Some(version),
            why,
            text: Some(after),
            digest_before: Some(sentence_hash),
            digest_after: after_hash.as_deref(),
            data: &data,
        },
        member_scope,
    )
    .await
}

pub(crate) async fn load_page(db: &MemoryDB, page_id: &str) -> Result<Page, WenlanError> {
    db.get_page(page_id)
        .await?
        .ok_or_else(|| WenlanError::NotFound(format!("page {page_id} not found")))
}

fn unit_by_hash<'a>(
    units: &'a [SentenceUnit],
    hash: &str,
) -> Result<&'a SentenceUnit, WenlanError> {
    units.iter().find(|u| u.hash == hash).ok_or_else(|| {
        WenlanError::Conflict(format!(
            "sentence_changed: the page no longer has sentence {hash}"
        ))
    })
}

/// Whether the person's 「不對」 on the sentence `hash` still stands: a flag
/// recorded at or after `since_version`, the version that last changed it.
fn flagged_since(entries: &[HistoryEntry], hash: &str, since_version: i64) -> bool {
    entries.iter().any(|entry| {
        entry.op == OP_SENTENCE_FLAG
            && str_field(entry, "sentence_hash") == Some(hash)
            && entry
                .version
                .is_some_and(|version| version >= since_version)
    })
}

/// What lets a proposal reach a protected sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ProposalGrant {
    /// The default: only when its facts changed (a current `reason`).
    FactsChanged,
    /// The person flagged the sentence and asked the AI to fix it. While that
    /// flag stands, the fix may reach the sentence without a reason. Only
    /// [`ask_ai_to_fix`] uses this; the HTTP propose route never does.
    PersonFlagged,
    /// A newer memory (its id) says the opposite of the sentence. Only
    /// [`propose_contradicted_sentence`] uses this, from [`crate::contradiction_fix`]; the HTTP propose route never does. The
    /// memory must exist and stand now, and the proposal's `why` names it.
    ContradictedBy(String),
}

/// What the night files when a memory it just kept clearly contradicts one
/// sentence of a note a conversation read but did not cite. For a sentence
/// that only the person may change, this is the one way past `reason_required`
/// for a sentence whose own sources did not change: the grant is the
/// contradicting memory, which must exist, stand now and be in the page's own
/// Space (or both in none), and the proposal says which one it came from so the person can judge
/// it. The page is not touched; the person decides.
///
/// `None` when nothing was filed because a proposal already waits on this
/// sentence, or the person already rejected a night's proposal for it.
///
/// Only [`crate::contradiction_fix`] may call this. No route reaches it, and
/// the HTTP propose route keeps using [`propose_sentence`].
pub async fn propose_contradicted_sentence(
    db: &MemoryDB,
    page_id: &str,
    req: &wenlan_types::authorship::SentenceProposeRequest,
    agent: &str,
    memory_id: &str,
) -> Result<Option<SentenceProposal>, WenlanError> {
    let actor = HistoryActor {
        kind: ActorKind::Ai,
        name: agent.to_string(),
        agent: Some(agent.to_string()),
        session: None,
    };
    let memory = match db.get_memory_detail(memory_id).await? {
        Some(memory) if db.memory_stands(memory_id).await? => memory,
        _ => {
            return Err(WenlanError::Validation(format!(
                "contradicting_memory_not_current: memory {memory_id} does not stand now"
            )))
        }
    };
    let page = load_page(db, page_id).await?;
    let cited = page.source_memory_ids.iter().any(|id| id == memory_id);
    let space = memory.space.as_deref();
    let allowed = crate::contradiction_fix::same_place(db, space, page.space.as_deref()).await
        || (cited && crate::contradiction_fix::may_quote_here(db, &page, space).await?);
    if !allowed {
        return Err(WenlanError::Validation(format!(
            "contradicting_memory_other_space: memory {memory_id} is not in the page's Space"
        )));
    }
    // One suggestion per sentence at a time, whatever memory or wording it
    // comes from; and once the person has said no to a night's suggestion on
    // a sentence, none comes back for it. A changed sentence has a new hash,
    // so it starts afresh; one that is back after a yes was undone, and the
    // same memory does not suggest it again.
    let entries = db.list_sentence_history("page", page_id).await?;
    let existing = proposals_from(&entries, page_id);
    if existing.iter().any(|p| {
        p.sentence_hash == req.sentence_hash && p.status == SentenceProposalStatus::Pending
    }) {
        return Ok(None);
    }
    if answered_in(&entries, &existing, &req.sentence_hash, memory_id) {
        return Ok(None);
    }
    // The person reads the new point beside the sentence it would replace.
    let mut req = req.clone();
    req.why = Some(match req.why.as_deref().map(str::trim) {
        Some(why) if !why.is_empty() => {
            format!("{why} (new point {memory_id}: {})", memory.content)
        }
        _ => format!(
            "A new point says otherwise ({memory_id}): {}",
            memory.content
        ),
    });
    propose_as(
        db,
        page_id,
        &req,
        &actor,
        ProposalGrant::ContradictedBy(memory_id.to_string()),
    )
    .await
    .map(Some)
}

/// Whether the person said no to a suggestion a newer point made for this
/// sentence, or undid the one `memory_id` made.
fn answered_in(
    entries: &[HistoryEntry],
    existing: &[SentenceProposal],
    sentence_hash: &str,
    memory_id: &str,
) -> bool {
    let answered = |id: &str, by: &str| {
        existing.iter().any(|p| {
            p.id == id
                && (p.status == SentenceProposalStatus::Rejected
                    || (p.status == SentenceProposalStatus::Accepted && by == memory_id))
        })
    };
    entries.iter().any(|entry| {
        entry.op == OP_SENTENCE_PROPOSE
            && str_field(entry, "sentence_hash") == Some(sentence_hash)
            && str_field(entry, "contradicted_by").is_some_and(|by| {
                str_field(entry, "proposal_id").is_some_and(|id| answered(id, by))
            })
    })
}

/// [`answered_in`] for a sentence of `page_id`.
pub(crate) async fn answered_before(
    db: &MemoryDB,
    page_id: &str,
    sentence_hash: &str,
    memory_id: &str,
) -> Result<bool, WenlanError> {
    let entries = db.list_sentence_history("page", page_id).await?;
    let existing = proposals_from(&entries, page_id);
    Ok(answered_in(&entries, &existing, sentence_hash, memory_id))
}

/// Whether two Space references (a name or an id, either may be absent) name
/// the same Space. Absent on either side is never the same.
pub async fn same_space(db: &MemoryDB, a: Option<&str>, b: Option<&str>) -> bool {
    let (Some(a), Some(b)) = (a, b) else {
        return false;
    };
    if a == b {
        return true;
    }
    async fn id_of(db: &MemoryDB, space: &str) -> String {
        match db.get_space_without_private_counts(space).await {
            Ok(Some(found)) => found.id,
            _ => space.to_string(),
        }
    }
    id_of(db, a).await == id_of(db, b).await
}

/// An AI's proposal for one sentence, made by name instead of by rewriting
/// the page. `expected_version`, when sent, must be the page's version.
pub async fn propose_sentence(
    db: &MemoryDB,
    page_id: &str,
    req: &wenlan_types::authorship::SentenceProposeRequest,
    agent: &str,
) -> Result<SentenceProposal, WenlanError> {
    let actor = HistoryActor {
        kind: ActorKind::Ai,
        name: agent.to_string(),
        agent: Some(agent.to_string()),
        session: None,
    };
    propose_as(db, page_id, req, &actor, ProposalGrant::FactsChanged).await
}

async fn propose_as(
    db: &MemoryDB,
    page_id: &str,
    req: &wenlan_types::authorship::SentenceProposeRequest,
    actor: &HistoryActor,
    grant: ProposalGrant,
) -> Result<SentenceProposal, WenlanError> {
    let page = load_page(db, page_id).await?;
    if let Some(expected) = req.expected_version {
        if expected != page.version {
            return Err(WenlanError::Conflict(format!(
                "page moved to v{} (expected v{expected}); proposal refused",
                page.version
            )));
        }
    }
    let units = authorship::sentence_units(&page.content);
    let unit = unit_by_hash(&units, &req.sentence_hash)?;
    let after = req.text.trim();
    if authorship::normalize_sentence(after) == unit.norm {
        return Err(WenlanError::Validation(
            "the proposed text is the sentence as it already reads".into(),
        ));
    }
    // A protected sentence (the person's, imported, or any on a locked page)
    // gets a proposal only when its facts changed, and the reason must be
    // one it has now. The one exception: the person flagged it and asked the
    // AI to fix it, and it has not changed since the flag.
    let idx = units
        .iter()
        .position(|u| u.hash == unit.hash)
        .expect("unit came from units");
    let rows = page_authorship(db, &page).await?;
    let protected = page.review_required
        || rows
            .get(idx)
            .is_some_and(|row| authorship::row_is_protected(row, guarded(&page)));
    if protected {
        let citations = unit_citations(db, &page, &units).await?;
        let weak = weak_reasons(&citations[idx], false);
        let asked = grant == ProposalGrant::PersonFlagged && req.reason.is_none() && {
            let entries = db.list_sentence_history("page", page_id).await?;
            rows.get(idx)
                .is_some_and(|row| flagged_since(&entries, &unit.hash, row.since_version))
        };
        match req.reason {
            Some(given) => {
                if facts_changed(&[given]).is_none() || !weak.contains(&given) {
                    return Err(WenlanError::Validation(format!(
                        "reason_not_current: {} is not a facts-changed reason this sentence \
                         has now (it has {weak:?})",
                        serde_json::to_string(&given)?
                    )));
                }
            }
            None if asked => {}
            None if matches!(grant, ProposalGrant::ContradictedBy(_)) => {}
            None => {
                return Err(WenlanError::Validation(
                    "reason_required: this sentence is protected; propose a change only when \
                     its facts changed (reason unsupported, stale or disproven)"
                        .into(),
                ));
            }
        }
    }
    let id = format!("sp_{}", uuid::Uuid::new_v4().simple());
    let tx = format!("tx_{}", uuid::Uuid::new_v4().simple());
    append_proposal(
        db,
        page_id,
        page.version,
        &tx,
        actor,
        &id,
        &unit.hash,
        &unit.text,
        after,
        req.why.as_deref(),
        req.reason,
        None,
        match &grant {
            ProposalGrant::ContradictedBy(memory_id) => Some(memory_id.as_str()),
            _ => None,
        },
    )
    .await?;
    find_proposal(db, page_id, &id).await
}

/// The page body and citation records after one sentence (found by `hash`)
/// is replaced by `after`, or removed when `after` is empty. Every other byte
/// of the body is kept, and the citation records of the sentences that stay
/// are renumbered to their markers' new places, so a machine write can carry
/// the change as it is. `after` carries no citation marker of its own: what
/// it says is not backed by the sources the old sentence cited. When that one
/// cited something, the new one cites `backed_by`, one of the page's `sources`,
/// unless its number may already mean another source. A memory in `replaced`,
/// the ones `backed_by` replaced, is not another source: the page's list has
/// `backed_by` in its place, and the sentences that cite it keep their records.
pub fn body_with_replaced_sentence(
    page: &Page,
    hash: &str,
    after: &str,
    sources: &[String],
    backed_by: &str,
    replaced: &[String],
) -> Result<(String, Option<(String, String)>), WenlanError> {
    let units = authorship::sentence_units(&page.content);
    let idx = units
        .iter()
        .position(|u| u.hash == hash)
        .ok_or_else(|| WenlanError::Conflict(format!("sentence_changed: no sentence {hash}")))?;
    let after = after.trim();
    if !crate::citations::marker_spans(after).is_empty() {
        return Err(WenlanError::Validation(
            "a replacement sentence carries no citation marker".into(),
        ));
    }
    let unit = &units[idx];
    let by_occurrence: HashMap<u32, &PageCitation> =
        page.citations.iter().map(|c| (c.occurrence, c)).collect();
    // What the other sentences cite, each record at its marker's new place.
    let mut kept: Vec<PageCitation> = Vec::new();
    let mut others = Vec::new();
    let mut own = Vec::new();
    let mut before = 0;
    for (k, (start, end)) in crate::citations::marker_spans(&page.content)
        .into_iter()
        .enumerate()
    {
        let written = &page.content[start..end];
        if (unit.start..unit.end).contains(&start) {
            own.push(written);
            continue;
        }
        let record = by_occurrence.get(&u32::try_from(k + 1).unwrap_or(u32::MAX));
        others.push((written, record.map(|r| r.locator.as_str())));
        let place = u32::try_from(others.len()).unwrap_or(u32::MAX);
        if start < unit.start {
            before = place;
        }
        if let Some(record) = record {
            let mut record = (*record).clone();
            record.occurrence = place;
            kept.push(record);
        }
    }
    // `[n]` is the n-th source. Where the text uses that number for another
    // one, or nothing says which one it means, the sentence cites nothing.
    let marker = crate::citations::source_ids_in_marker_order(sources, &kept)
        .iter()
        .position(|id| id == backed_by)
        .and_then(|at| u32::try_from(at + 1).ok())
        .filter(|n| {
            let number = format!("[{n}]");
            let same = own.iter().any(|written| written.trim() == number);
            !own.is_empty()
                && !after.ends_with('|')
                && others
                    .iter()
                    .filter(|(written, _)| written.trim() == number)
                    .all(|(_, source)| {
                        source.map_or(same, |source| {
                            source == backed_by
                                || (replaced.iter().any(|id| id == source)
                                    && !sources.iter().any(|id| id == source))
                        })
                    })
        });
    let content = match marker {
        Some(n) => {
            let words = after.trim_end_matches(['.', '!', '?', '。', '！', '？']);
            let after = format!("{words} [{n}]{}", &after[words.len()..]);
            body_with(&page.content, unit, &after)
        }
        None => body_with(&page.content, unit, after),
    };
    if page.citations.is_empty() {
        return Ok((content, None));
    }
    if let Some(marker) = marker {
        for record in kept.iter_mut().filter(|r| r.occurrence > before) {
            record.occurrence += 1;
        }
        kept.push(PageCitation {
            occurrence: before + 1,
            marker,
            source_kind: "memory".into(),
            locator: backed_by.into(),
            score: 0.0,
            // Not read yet, so it is not shown as checked.
            status: "unevaluated".into(),
            scope: "sentence".into(),
            cited_version: None,
            cited_digest: None,
            checked_by: None,
            words: None,
            disproven: false,
            pdf_target: None,
            historical: false,
        });
        kept.sort_by_key(|record| record.occurrence);
    }
    let json = serde_json::to_string(&kept)?;
    Ok((
        content,
        Some((
            json,
            "citations kept on the sentences left as they were".to_string(),
        )),
    ))
}

/// The sentences a newer decision contradicts, or their own source no longer
/// backs, while the person has not answered the suggestion for them. Until
/// then the page still says them.
pub async fn sentences_waiting(db: &MemoryDB, page_id: &str) -> Result<Vec<String>, WenlanError> {
    let entries = db.list_sentence_history("page", page_id).await?;
    // Also once that decision was replaced: the one after it adds no second
    // suggestion for a sentence that has one.
    let contradicted: HashSet<&str> = entries
        .iter()
        .filter(|entry| str_field(entry, "contradicted_by").is_some())
        .filter_map(|entry| str_field(entry, "proposal_id"))
        .collect();
    let waiting: HashSet<String> = proposals_from(&entries, page_id)
        .into_iter()
        .filter(|p| p.status == SentenceProposalStatus::Pending)
        .filter(|p| p.reason.is_some() || contradicted.contains(p.id.as_str()))
        .map(|p| p.sentence_hash)
        .collect();
    if waiting.is_empty() {
        return Ok(Vec::new());
    }
    let page = load_page(db, page_id).await?;
    Ok(authorship::sentence_units(&page.content)
        .into_iter()
        .filter(|unit| waiting.contains(&unit.hash))
        .map(|unit| unit.text)
        .collect())
}

/// [`sentences_waiting`] for a reader that only shows them: a page whose
/// suggestions can't be read is shown without.
pub async fn sentences_waiting_if_read(db: &MemoryDB, page_id: &str) -> Vec<String> {
    sentences_waiting(db, page_id)
        .await
        .unwrap_or_else(|error| {
            log::warn!("[sentences] the suggestions of page {page_id} can't be read: {error}");
            Vec::new()
        })
}

/// The suggestions the person said no to, newest first, each once. Only for
/// sentences the page still says: once a sentence changed, the no is about
/// words that are gone.
pub async fn turned_down(
    db: &MemoryDB,
    page_id: &str,
) -> Result<Vec<TurnedDownChange>, WenlanError> {
    let entries = db.list_sentence_history("page", page_id).await?;
    let proposals = proposals_from(&entries, page_id);
    if !proposals
        .iter()
        .any(|p| p.status == SentenceProposalStatus::Rejected)
    {
        return Ok(Vec::new());
    }
    let page = load_page(db, page_id).await?;
    let on_page: HashMap<String, String> = authorship::sentence_units(&page.content)
        .into_iter()
        .map(|unit| (unit.hash, unit.text))
        .collect();
    let mut seen = HashSet::new();
    Ok(entries
        .iter()
        .rev()
        .filter(|entry| entry.op == OP_SENTENCE_REJECT)
        .filter_map(|entry| {
            let id = str_field(entry, "proposal_id")?;
            let no = proposals.iter().find(|p| p.id == id)?;
            let sentence = on_page.get(&no.sentence_hash)?;
            seen.insert((&no.sentence_hash, &no.after))
                .then(|| TurnedDownChange {
                    sentence: sentence.clone(),
                    suggested: no.after.clone(),
                    ts: entry.ts,
                })
        })
        .collect())
}

/// [`turned_down`] for a reader that only shows them: a page whose history
/// can't be read is shown without.
pub async fn turned_down_if_read(db: &MemoryDB, page_id: &str) -> Vec<TurnedDownChange> {
    turned_down(db, page_id).await.unwrap_or_else(|error| {
        log::warn!(
            "[sentences] the turned-down suggestions of page {page_id} can't be read: {error}"
        );
        Vec::new()
    })
}

/// Whether a suggested update of the whole page from its changed sources waits
/// for the person's answer. One that can't be read counts as none.
pub async fn update_waiting_if_read(db: &MemoryDB, page_id: &str) -> bool {
    db.page_update_waits(page_id).await.unwrap_or_else(|error| {
        log::warn!("[sentences] the suggested update of page {page_id} can't be read: {error}");
        false
    })
}

/// Whether the page still says something old because a suggestion waits for
/// the person's answer: for one sentence, or for the whole page.
pub(crate) async fn waits_for_an_answer(db: &MemoryDB, page_id: &str) -> bool {
    update_waiting_if_read(db, page_id).await
        || !sentences_waiting_if_read(db, page_id).await.is_empty()
}

/// Mark each such page hit as waiting (UX-FIND-10).
pub async fn mark_hits_waiting(db: &MemoryDB, hits: &mut [crate::db::SearchResult]) {
    for hit in hits.iter_mut().filter(|hit| hit.source == "page") {
        hit.waiting_for_update |= waits_for_an_answer(db, &hit.source_id).await;
    }
}

async fn find_proposal(
    db: &MemoryDB,
    page_id: &str,
    proposal_id: &str,
) -> Result<SentenceProposal, WenlanError> {
    proposals_from(&db.list_sentence_history("page", page_id).await?, page_id)
        .into_iter()
        .find(|p| p.id == proposal_id)
        .ok_or_else(|| WenlanError::NotFound(format!("sentence proposal {proposal_id} not found")))
}

async fn pending_proposal(
    db: &MemoryDB,
    page_id: &str,
    proposal_id: &str,
) -> Result<SentenceProposal, WenlanError> {
    let proposal = find_proposal(db, page_id, proposal_id).await?;
    if proposal.status != SentenceProposalStatus::Pending {
        return Err(WenlanError::Conflict(format!(
            "sentence proposal {proposal_id} was already decided"
        )));
    }
    Ok(proposal)
}

/// A suggestion made because of a memory that was taken back since (an Undo,
/// or forgetting it) would bring the undone words in.
/// An Undo withdraws them; this stops one filed or accepted at that moment.
async fn refuse_if_taken_back(
    db: &MemoryDB,
    page_id: &str,
    proposal_id: &str,
) -> Result<(), WenlanError> {
    for entry in db.list_sentence_history("page", page_id).await? {
        if str_field(&entry, "proposal_id") != Some(proposal_id) {
            continue;
        }
        let Some(memory_id) = str_field(&entry, "contradicted_by") else {
            continue;
        };
        if db.memory_taken_back(memory_id).await? {
            return Err(WenlanError::Conflict(format!(
                "sentence proposal {proposal_id} follows a memory that was taken back"
            )));
        }
    }
    Ok(())
}

/// The body with the unit replaced by `after`, or removed with the space
/// after it when `after` is empty.
fn body_with(content: &str, unit: &SentenceUnit, after: &str) -> String {
    let mut body = content.to_string();
    if after.is_empty() {
        let rest = &content[unit.end..];
        let trailing = rest.len() - rest.trim_start_matches([' ', '\t']).len();
        let end = if unit.whole_line {
            content[unit.end..]
                .find('\n')
                .map_or(content.len(), |i| unit.end + i + 1)
        } else {
            unit.end + trailing
        };
        let start = if unit.whole_line {
            content[..unit.start].rfind('\n').map_or(0, |i| i + 1)
        } else {
            unit.start
        };
        body.replace_range(start..end, "");
    } else {
        body.replace_range(unit.start..unit.end, after);
    }
    body
}

/// The person accepts one proposal: the proposed text lands as their own
/// edit (one new version, written like a save in the app), and a
/// `sentence.accept` entry records which sentence they took from the AI.
pub async fn accept_sentence_proposal(
    db: &MemoryDB,
    page_id: &str,
    proposal_id: &str,
    why: Option<&str>,
    knowledge_path: Option<&std::path::Path>,
) -> Result<SentenceAcceptResponse, WenlanError> {
    let proposal = pending_proposal(db, page_id, proposal_id).await?;
    refuse_if_taken_back(db, page_id, proposal_id).await?;
    let page = load_page(db, page_id).await?;
    let units = authorship::sentence_units(&page.content);
    let unit = unit_by_hash(&units, &proposal.sentence_hash)?;
    let content = body_with(&page.content, unit, &proposal.after);
    if content.trim().is_empty() {
        return Err(WenlanError::Validation(
            "accepting this proposal would leave the page empty".into(),
        ));
    }
    let result = crate::post_write::page_write(
        db,
        crate::post_write::PageWrite::UpdatePreservingSources {
            page_id,
            req: wenlan_types::requests::UpdatePageRequest {
                content,
                source_memory_ids: vec![],
                expected_version: Some(page.version),
                caller_id: None,
                operation_id: None,
            },
            edited_by: "manual_edit",
            knowledge_path,
            // Accepting one sentence protects that sentence (it is the
            // person's from now on); it does not lock the whole page.
            basis: crate::db::BasisWrite {
                actor: "human".to_string(),
                ..crate::db::BasisWrite::default()
            },
        },
    )
    .await?;
    if result.outcome != crate::post_write::WriteOutcome::Wrote {
        return Err(WenlanError::Conflict(format!(
            "sentence proposal {proposal_id} was not applied: {}",
            result.warnings.join("; ")
        )));
    }
    let version = load_page(db, page_id).await?.version;
    let accepted_hash = (!proposal.after.is_empty())
        .then(|| authorship::sentence_hash(&authorship::normalize_sentence(&proposal.after)));
    let data = serde_json::json!({
        "proposal_id": proposal.id,
        "sentence_hash": proposal.sentence_hash,
        "accepted_hash": accepted_hash,
    });
    db.append_sentence_history(NewHistoryEntry {
        ts: chrono::Utc::now().timestamp(),
        tx: &format!("tx_{}", uuid::Uuid::new_v4().simple()),
        actor: &person(),
        op: OP_SENTENCE_ACCEPT,
        target: &page_target(page_id),
        version: Some(version),
        why,
        text: Some(&proposal.after),
        digest_before: Some(&proposal.sentence_hash),
        digest_after: accepted_hash.as_deref(),
        data: &data,
    })
    .await?;
    Ok(SentenceAcceptResponse {
        proposal: find_proposal(db, page_id, proposal_id).await?,
        version,
        skipped_tools: Vec::new(),
    })
}

/// The person rejects one proposal. The page is not touched.
pub async fn reject_sentence_proposal(
    db: &MemoryDB,
    page_id: &str,
    proposal_id: &str,
    why: Option<&str>,
) -> Result<SentenceProposal, WenlanError> {
    let proposal = pending_proposal(db, page_id, proposal_id).await?;
    let page = load_page(db, page_id).await?;
    let data = serde_json::json!({
        "proposal_id": proposal.id,
        "sentence_hash": proposal.sentence_hash,
    });
    db.append_sentence_history(NewHistoryEntry {
        ts: chrono::Utc::now().timestamp(),
        tx: &format!("tx_{}", uuid::Uuid::new_v4().simple()),
        actor: &person(),
        op: OP_SENTENCE_REJECT,
        target: &page_target(page_id),
        version: Some(page.version),
        why,
        text: None,
        digest_before: Some(&proposal.sentence_hash),
        digest_after: None,
        data: &data,
    })
    .await?;
    find_proposal(db, page_id, proposal_id).await
}

/// The person's 「不對」 on one sentence. It stays flagged until the sentence
/// changes; a fix the AI makes for it is a proposal like any other.
pub async fn flag_sentence(
    db: &MemoryDB,
    page_id: &str,
    sentence_hash: &str,
    why: Option<&str>,
) -> Result<SentenceFlagResponse, WenlanError> {
    let page = load_page(db, page_id).await?;
    let units = authorship::sentence_units(&page.content);
    let unit = unit_by_hash(&units, sentence_hash)?;
    let data = serde_json::json!({
        "sentence_hash": unit.hash,
        "sentence": unit.text,
    });
    let seq = db
        .append_sentence_history(NewHistoryEntry {
            ts: chrono::Utc::now().timestamp(),
            tx: &format!("tx_{}", uuid::Uuid::new_v4().simple()),
            actor: &person(),
            op: OP_SENTENCE_FLAG,
            target: &page_target(page_id),
            version: Some(page.version),
            why,
            text: None,
            digest_before: Some(&unit.hash),
            digest_after: None,
            data: &data,
        })
        .await?;
    Ok(SentenceFlagResponse {
        page_id: page_id.to_string(),
        version: page.version,
        sentence_hash: unit.hash.clone(),
        seq,
        ai_fix_queued: false,
    })
}

/// Citation occurrence (1-based) → the index of the unit its marker sits in.
pub(crate) fn occurrence_units(content: &str, units: &[SentenceUnit]) -> Vec<Option<usize>> {
    crate::citations::marker_spans(content)
        .into_iter()
        .map(|(start, _)| units.iter().position(|u| u.start <= start && start < u.end))
        .collect()
}

/// What a page may cite: its own Space, or the unsorted memories.
pub(crate) fn page_scope(page: &Page) -> crate::read_scope::ReadScope {
    page.space
        .clone()
        .filter(|space| space != crate::db::UNFILED_SPACE_ID)
        .map(crate::read_scope::ReadScope::Space)
        .unwrap_or(crate::read_scope::ReadScope::Uncategorized)
}

/// A cited source's current version and text digest, per locator.
async fn source_states(
    db: &MemoryDB,
    citations: &[PageCitation],
    page: &Page,
) -> Result<
    (
        HashMap<String, Option<(i64, String, String)>>,
        Vec<crate::db::CitationSourceSnapshot>,
        crate::citations::MemoryChunks,
    ),
    WenlanError,
> {
    let scope = page_scope(page);
    let locators = citations
        .iter()
        .map(|citation| citation.locator.clone())
        .collect::<Vec<_>>();
    let mut sources = db.citation_sources(&locators, &scope).await?;
    let chunks = crate::citations::take_memory_chunks(&mut sources);
    let mut states = HashMap::new();
    let mut snapshots = Vec::new();
    for (locator, source) in locators.into_iter().zip(sources) {
        let source = match source {
            Some(source) => Some(source),
            None => db.citation_page_source(&locator, &scope).await?,
        };
        let state = source.map(|source| {
            let state = (
                source.snapshot.version,
                source.snapshot.text_digest.clone(),
                source.full_text,
            );
            snapshots.push(source.snapshot);
            state
        });
        states.insert(locator, state);
    }
    Ok((states, snapshots, chunks))
}

fn is_stale(citation: &PageCitation, current: Option<&(i64, String, String)>) -> bool {
    match (
        citation.cited_version,
        citation.cited_digest.as_deref(),
        current,
    ) {
        // Only a changed text makes a citation stale: a newer version that
        // says the same still supports it (same rule as the basis check).
        (Some(_), Some(digest), Some((_, now, _))) => digest != now,
        _ => false,
    }
}

fn needs_citation(row: &SentenceAuthorship, unit: &SentenceUnit, guard: bool) -> bool {
    if unit.text.starts_with('#') {
        return false;
    }
    match row.origin {
        SentenceAuthor::Ai => true,
        SentenceAuthor::Unknown => !guard,
        SentenceAuthor::Person | SentenceAuthor::Original => false,
    }
}

/// The "who said it" view of a page.
pub async fn page_sentences(
    db: &MemoryDB,
    page_id: &str,
) -> Result<PageSentencesResponse, WenlanError> {
    let page = load_page(db, page_id).await?;
    let mode = ai_edit_mode(&page);
    let rows = page_authorship(db, &page).await?;
    let units = authorship::sentence_units(&page.content);
    let entries = db.list_sentence_history("page", page_id).await?;
    let present: HashSet<&str> = units.iter().map(|u| u.hash.as_str()).collect();
    let pending: Vec<SentenceProposal> = proposals_from(&entries, page_id)
        .into_iter()
        .filter(|p| p.status == SentenceProposalStatus::Pending)
        .filter(|p| present.contains(p.sentence_hash.as_str()))
        .collect();
    let states = source_states(db, &page.citations, &page).await?.0;
    let by_occurrence: HashMap<u32, &PageCitation> =
        page.citations.iter().map(|c| (c.occurrence, c)).collect();
    let markers = occurrence_units(&page.content, &units);
    let guard = guarded(&page);
    // Who wrote each version, to name another member of a shared Space.
    let writers: HashMap<i64, String> = if rows.iter().any(|row| row.shared) {
        db.list_page_history(&page.id, HISTORY_LIMIT)
            .await?
            .into_iter()
            .map(|entry| (entry.version, entry.edited_by))
            .collect()
    } else {
        HashMap::new()
    };
    let tools = ai_writer_tools(db, &page.id, &rows).await?;
    let sentences = units
        .iter()
        .zip(&rows)
        .enumerate()
        .map(|(idx, (unit, row))| {
            let citations: Vec<SentenceCitation> = markers
                .iter()
                .enumerate()
                .filter(|(_, at)| **at == Some(idx))
                .map(|(k, _)| {
                    let occurrence = u32::try_from(k + 1).unwrap_or(u32::MAX);
                    sentence_citation(
                        occurrence,
                        &page.content,
                        by_occurrence.get(&occurrence).copied(),
                        &states,
                    )
                })
                .collect();
            let flagged = flagged_since(&entries, &unit.hash, row.since_version);
            PageSentence {
                idx: row.idx,
                text: unit.text.clone(),
                hash: unit.hash.clone(),
                author: row.author,
                origin: row.origin,
                since_version: row.since_version,
                confidence: row.confidence,
                accepted: row.accepted,
                protected: authorship::row_is_protected(row, guard),
                evidence: evidence_of(&citations),
                weak: weak_reasons(&citations, needs_citation(row, unit, guard)),
                citations,
                flagged,
                proposals: pending
                    .iter()
                    .filter(|p| p.sentence_hash == unit.hash)
                    .map(|p| p.id.clone())
                    .collect(),
                shared_by: row
                    .shared
                    .then(|| writers.get(&row.since_version).cloned())
                    .flatten(),
                writer_tool: (row.author == SentenceAuthor::Ai && !row.shared)
                    .then(|| tools.get(&row.since_version).cloned())
                    .flatten(),
            }
        })
        .collect();
    let last_ai_update = last_ai_update(db, &page).await?;
    Ok(PageSentencesResponse {
        page_id: page.id,
        version: page.version,
        ai_edits: mode,
        sentences,
        proposals: pending,
        last_ai_update,
    })
}

/// Which AI tool wrote each version that last changed an AI sentence here,
/// where the tool's name was kept: the name an AI write gave
/// (`x-agent-name`, in the page's changelog), or for the page's first
/// version the tool that made it. A version whose writer named no tool is
/// left out, so the sentence says only that an AI wrote it.
async fn ai_writer_tools(
    db: &MemoryDB,
    page_id: &str,
    rows: &[SentenceAuthorship],
) -> Result<HashMap<i64, String>, WenlanError> {
    let wanted: HashSet<i64> = rows
        .iter()
        .filter(|row| row.author == SentenceAuthor::Ai && !row.shared)
        .map(|row| row.since_version)
        .collect();
    let mut tools = HashMap::new();
    if wanted.is_empty() {
        return Ok(tools);
    }
    let changelog = db.get_page_changelog(page_id).await?;
    // An unreadable changelog names no tool; it never fails the page.
    for entry in PageChangelogEntry::parse_changelog(&changelog).unwrap_or_default() {
        if !wanted.contains(&entry.version) {
            continue;
        }
        if let Some(agent) = entry
            .agent
            .map(|agent| agent.trim().to_string())
            .filter(|agent| !agent.is_empty())
        {
            tools.insert(entry.version, agent);
        }
    }
    if wanted.contains(&1) && !tools.contains_key(&1) {
        if let Some(agent) = db.page_birth_agent(page_id).await? {
            tools.insert(1, agent);
        }
    }
    Ok(tools)
}

/// Is this history version an AI write (not the person's, not a mechanical
/// rewrite, not unknown)?
fn is_ai_write(
    entry: &crate::db::PageHistoryEntry,
    page: &Page,
    history: &[crate::db::PageHistoryEntry],
) -> bool {
    authorship::version_author(&entry.edited_by, birth_kind(page, history))
        == authorship::VersionAuthor::Ai
}

/// The page's newest AI write in its recorded history.
async fn last_ai_update(db: &MemoryDB, page: &Page) -> Result<Option<LastAiUpdate>, WenlanError> {
    let history = db.list_page_history(&page.id, HISTORY_LIMIT).await?;
    let Some(at) = history
        .iter()
        .position(|entry| is_ai_write(entry, page, &history))
    else {
        return Ok(None);
    };
    let earlier = history.get(at + 1);
    let before = earlier.map_or("", |entry| entry.content.as_str());
    let changes = authorship::sentence_changes(before, &history[at].content);
    Ok(Some(LastAiUpdate {
        version: history[at].version,
        changed_sentences: u32::try_from(changes.len()).unwrap_or(u32::MAX),
        at: history[at].created_at,
        changes,
        // Only the page's first version made it: an older row can be missing
        // because history keeps a window, not because there was none.
        created_page: earlier.is_none() && history[at].version == 1,
    }))
}

/// One text edit of a revert, on byte ranges of the current body.
struct RevertEdit {
    start: usize,
    end: usize,
    text: String,
}

/// The byte range `body_with` removes for a deleted unit.
fn removal_range(content: &str, unit: &SentenceUnit) -> (usize, usize) {
    if unit.whole_line {
        let start = content[..unit.start].rfind('\n').map_or(0, |i| i + 1);
        let end = content[unit.end..]
            .find('\n')
            .map_or(content.len(), |i| unit.end + i + 1);
        (start, end)
    } else {
        let rest = &content[unit.end..];
        let trailing = rest.len() - rest.trim_start_matches([' ', '\t']).len();
        (unit.start, unit.end + trailing)
    }
}

/// The person undoes the sentence changes one AI write made. Only the
/// sentences that write added or changed, and that nobody touched since, go
/// back to how they read before it; a sentence it removed comes back after
/// the sentence it followed. The undo lands as the person's write, but the
/// sentences it puts back keep the author they had before (the AI's), so
/// undoing never makes text "yours".
pub async fn revert_ai_write(
    db: &MemoryDB,
    page_id: &str,
    version: i64,
    knowledge_path: Option<&std::path::Path>,
) -> Result<SentenceRevertResponse, WenlanError> {
    let page = load_page(db, page_id).await?;
    let history = db.list_page_history(page_id, HISTORY_LIMIT).await?;
    let Some(at) = history.iter().position(|entry| entry.version == version) else {
        let truncated = i64::try_from(history.len()).unwrap_or(i64::MAX) >= HISTORY_LIMIT;
        let oldest = history.last().map_or(0, |entry| entry.version);
        if truncated && version < oldest {
            return Err(WenlanError::Validation(format!(
                "version_out_of_window: v{version} is older than the page history kept for undo"
            )));
        }
        return Err(WenlanError::NotFound(format!(
            "page {page_id} has no version {version}"
        )));
    };
    if !is_ai_write(&history[at], &page, &history) {
        return Err(WenlanError::Conflict(format!(
            "not_an_ai_write: v{version} was written by {}, not the AI",
            history[at].edited_by
        )));
    }
    let before_text = history
        .get(at + 1)
        .map_or("", |entry| entry.content.as_str());
    let before = authorship::sentence_units(before_text);
    let written = authorship::sentence_units(&history[at].content);
    let ops = authorship::align(
        &before.iter().map(|u| u.norm.as_str()).collect::<Vec<_>>(),
        &written.iter().map(|u| u.norm.as_str()).collect::<Vec<_>>(),
    );

    let current = authorship::sentence_units(&page.content);
    let rows = page_authorship(db, &page).await?;
    // A sentence that write made, still exactly as it made it.
    let untouched = |hash: &str| {
        current.iter().zip(&rows).position(|(unit, row)| {
            unit.hash == hash && row.since_version == version && row.author == SentenceAuthor::Ai
        })
    };

    let mut edits: Vec<RevertEdit> = Vec::new();
    let mut restored: Vec<String> = Vec::new();
    let (mut reverted, mut skipped) = (0u32, 0u32);
    // The current unit the last sentence of the write's body maps to.
    let mut anchor: Option<usize> = None;
    let mut anchor_seen = false;
    for op in &ops {
        match *op {
            authorship::AlignOp::Equal(_, n) => {
                anchor = current.iter().position(|u| u.hash == written[n].hash);
                anchor_seen = true;
            }
            authorship::AlignOp::Replace(o, n) => match untouched(&written[n].hash) {
                Some(idx) => {
                    let text = crate::citations::strip_markers(&before[o].text);
                    edits.push(RevertEdit {
                        start: current[idx].start,
                        end: current[idx].end,
                        text: text.trim().to_string(),
                    });
                    restored.push(before[o].hash.clone());
                    reverted += 1;
                    anchor = Some(idx);
                    anchor_seen = true;
                }
                None => {
                    skipped += 1;
                    anchor = current.iter().position(|u| u.hash == written[n].hash);
                    anchor_seen = true;
                }
            },
            authorship::AlignOp::Insert(n) => match untouched(&written[n].hash) {
                Some(idx) => {
                    let (start, end) = removal_range(&page.content, &current[idx]);
                    edits.push(RevertEdit {
                        start,
                        end,
                        text: String::new(),
                    });
                    reverted += 1;
                }
                None => {
                    skipped += 1;
                    anchor = current.iter().position(|u| u.hash == written[n].hash);
                    anchor_seen = true;
                }
            },
            authorship::AlignOp::Delete(o) => {
                let unit = &before[o];
                if current.iter().any(|u| u.norm == unit.norm) {
                    continue;
                }
                let text = crate::citations::strip_markers(&unit.text);
                let text = text.trim();
                let separator = if unit.blank_before { "\n\n" } else { "\n" };
                let insertion = match (anchor, anchor_seen, unit.whole_line) {
                    (Some(idx), _, true) => {
                        let end = current[idx].end;
                        let line_end = page.content[end..]
                            .find('\n')
                            .map_or(page.content.len(), |i| end + i);
                        (line_end, format!("{separator}{text}"))
                    }
                    (Some(idx), _, false) => (current[idx].end, format!(" {text}")),
                    (None, false, true) => (0, format!("{text}{separator}")),
                    (None, false, false) => (0, format!("{text} ")),
                    // The sentence it followed is gone: nowhere to put it.
                    (None, true, _) => {
                        skipped += 1;
                        continue;
                    }
                };
                edits.push(RevertEdit {
                    start: insertion.0,
                    end: insertion.0,
                    text: insertion.1,
                });
                restored.push(unit.hash.clone());
                reverted += 1;
            }
        }
    }
    if edits.is_empty() {
        return Ok(SentenceRevertResponse {
            page_id: page.id,
            version: page.version,
            reverted: 0,
            skipped,
        });
    }
    // Apply back to front so earlier ranges stay valid; an insertion at the
    // same place as a replacement goes after it.
    edits.sort_by(|a, b| b.start.cmp(&a.start).then(b.end.cmp(&a.end)));
    let mut content = page.content.clone();
    for edit in &edits {
        content.replace_range(edit.start..edit.end, &edit.text);
    }
    if content.trim().is_empty() {
        return Err(WenlanError::Validation(
            "undoing this AI write would leave the page empty".into(),
        ));
    }
    let result = crate::post_write::page_write(
        db,
        crate::post_write::PageWrite::UpdatePreservingSources {
            page_id,
            req: wenlan_types::requests::UpdatePageRequest {
                content,
                source_memory_ids: vec![],
                expected_version: Some(page.version),
                caller_id: None,
                operation_id: None,
            },
            edited_by: "manual_edit",
            knowledge_path,
            basis: crate::db::BasisWrite {
                actor: "human".to_string(),
                ..crate::db::BasisWrite::default()
            },
        },
    )
    .await?;
    if result.outcome != crate::post_write::WriteOutcome::Wrote {
        return Err(WenlanError::Conflict(format!(
            "the undo of v{version} was not applied: {}",
            result.warnings.join("; ")
        )));
    }
    let new_version = load_page(db, page_id).await?.version;
    let data = serde_json::json!({
        "reverted_version": version,
        "restored_hashes": restored,
        "reverted": reverted,
        "skipped": skipped,
    });
    db.append_sentence_history(NewHistoryEntry {
        ts: chrono::Utc::now().timestamp(),
        tx: &format!("tx_{}", uuid::Uuid::new_v4().simple()),
        actor: &person(),
        op: OP_SENTENCE_REVERT,
        target: &page_target(page_id),
        version: Some(new_version),
        why: None,
        text: None,
        digest_before: None,
        digest_after: None,
        data: &data,
    })
    .await?;
    Ok(SentenceRevertResponse {
        page_id: page_id.to_string(),
        version: new_version,
        reverted,
        skipped,
    })
}

/// Records that version `landed` put version `from` back, so its sentences
/// keep the writer they had: asking for an undo does not make the AI's
/// sentences the person's. The write has landed, so a failure is only logged.
/// Boxed, because the page writes that call it have little stack to spare.
#[inline(never)]
pub(crate) fn record_put_back<'a>(
    db: &'a MemoryDB,
    page_id: &'a str,
    from: i64,
    landed: i64,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>> {
    Box::pin(async move {
        let recorded = db
            .append_sentence_history(NewHistoryEntry {
                ts: chrono::Utc::now().timestamp(),
                tx: &format!("tx_{}", uuid::Uuid::new_v4().simple()),
                actor: &person(),
                op: OP_SENTENCE_REVERT,
                target: &page_target(page_id),
                version: Some(landed),
                why: None,
                text: None,
                digest_before: None,
                digest_after: None,
                data: &serde_json::json!({ "restored_from": from }),
            })
            .await;
        if let Err(error) = recorded {
            log::warn!("[sentences] {page_id} v{landed}: who wrote what was not kept: {error}");
        }
    })
}

fn sentence_citation(
    occurrence: u32,
    content: &str,
    record: Option<&PageCitation>,
    states: &HashMap<String, Option<(i64, String, String)>>,
) -> SentenceCitation {
    match record {
        Some(record) => {
            let entry = states.get(&record.locator);
            let current = entry.and_then(Option::as_ref);
            // A cited source that can no longer be read here (superseded and
            // hidden, deleted, or moved out of this Space) no longer backs the
            // sentence, even though its old text never changed.
            let gone = matches!(entry, Some(None));
            SentenceCitation {
                occurrence,
                marker: record.marker,
                source_kind: record.source_kind.clone(),
                locator: record.locator.clone(),
                status: record.status.clone(),
                cited_version: record.cited_version,
                current_version: current.map(|(version, _, _)| *version),
                stale: gone || is_stale(record, current),
                disproven: record.disproven,
            }
        }
        // A marker the page has no stored check for: never shown as verified.
        None => {
            let marker = crate::citations::marker_spans(content)
                .get(occurrence as usize - 1)
                .and_then(|(start, end)| content[start + 1..end - 1].parse().ok())
                .unwrap_or(0);
            SentenceCitation {
                occurrence,
                marker,
                source_kind: String::new(),
                locator: String::new(),
                status: "unevaluated".to_string(),
                cited_version: None,
                current_version: None,
                stale: false,
                disproven: false,
            }
        }
    }
}

fn evidence_of(citations: &[SentenceCitation]) -> EvidenceState {
    if citations.is_empty() {
        return EvidenceState::None;
    }
    if citations.iter().any(|c| c.disproven) {
        return EvidenceState::Unverified;
    }
    // Each citation carries its own verdict, so one source that adds nothing
    // to a sentence other sources support does not fail the sentence; it
    // shows as unsupported on its own chip (`weak_reasons`).
    if !citations.iter().any(|c| c.status == "verified") {
        // A source nobody has read yet may still back it.
        return if citations.iter().all(|c| c.status == "unverified") {
            EvidenceState::Unverified
        } else {
            EvidenceState::Unevaluated
        };
    }
    // Verified only when every verdict can still be trusted: no source has
    // changed or gone, none is waiting for a check, and every verified one
    // recorded the version it was checked against. Without that version a
    // later edit to the source could never show as out of date.
    if citations.iter().all(|c| {
        !c.stale
            && c.status != "unevaluated"
            && (c.status != "verified" || c.cited_version.is_some())
    }) {
        return EvidenceState::Verified;
    }
    EvidenceState::Unevaluated
}

fn weak_reasons(citations: &[SentenceCitation], needs_citation: bool) -> Vec<WeakReason> {
    let mut weak = Vec::new();
    if citations.is_empty() {
        if needs_citation {
            weak.push(WeakReason::NoCitation);
        }
        return weak;
    }
    if citations
        .iter()
        .any(|c| c.status == "unverified" && !c.disproven)
    {
        weak.push(WeakReason::Unsupported);
    }
    if citations.iter().any(|c| c.stale) {
        weak.push(WeakReason::Stale);
    }
    if citations.iter().any(|c| c.disproven) {
        weak.push(WeakReason::Disproven);
    }
    weak
}

/// The paragraph (blank-line block) of `content` around byte `at`.
fn paragraph_at(content: &str, at: usize) -> &str {
    let start = content[..at].rfind("\n\n").map_or(0, |i| i + 2);
    let end = content[at..].find("\n\n").map_or(content.len(), |i| at + i);
    &content[start..end]
}

/// Recheck one sentence's citations against their sources' current text,
/// and store the result on those citations only. `judge` reads the sources
/// now (`crate::source_check`); without one only the words are compared. A citation a model had verified that no
/// longer even shares its source's words is marked disproven. Every rechecked citation is
/// restamped with the version it was checked against.
pub async fn recheck_sentence(
    db: &MemoryDB,
    page_id: &str,
    sentence_hash: &str,
    judge: Option<&dyn crate::llm_provider::LlmProvider>,
) -> Result<SentenceRecheckResponse, WenlanError> {
    // Both store the page's whole citation list, so two at once would drop
    // one another's answer.
    static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _one = ONE_AT_A_TIME.lock().await;
    let page = load_page(db, page_id).await?;
    let units = authorship::sentence_units(&page.content);
    let unit_index = units
        .iter()
        .position(|u| u.hash == sentence_hash)
        .ok_or_else(|| {
            WenlanError::Conflict(format!(
                "sentence_changed: the page no longer has sentence {sentence_hash}"
            ))
        })?;
    let unit = &units[unit_index];
    let markers = occurrence_units(&page.content, &units);
    let occurrences: HashSet<u32> = markers
        .iter()
        .enumerate()
        .filter(|(_, at)| **at == Some(unit_index))
        .map(|(k, _)| u32::try_from(k + 1).unwrap_or(u32::MAX))
        .collect();
    let mut citations = page.citations.clone();
    let targets: Vec<usize> = citations
        .iter()
        .enumerate()
        .filter(|(_, c)| occurrences.contains(&c.occurrence))
        .map(|(i, _)| i)
        .collect();
    if !targets.is_empty() {
        let (states, snapshots, chunks) = source_states(db, &citations, &page).await?;
        if targets.iter().any(|&index| {
            states
                .get(&citations[index].locator)
                .and_then(Option::as_ref)
                .is_none()
        }) {
            return Err(WenlanError::Validation("source_requires_review: cited source missing or outside this Space; no claim was reverified".into()));
        }
        let checked_snapshots = snapshots
            .iter()
            .filter(|snapshot| {
                targets
                    .iter()
                    .any(|&i| citations[i].locator == snapshot.locator)
            })
            .cloned()
            .collect::<Vec<_>>();
        db.ensure_citation_sources_active(&checked_snapshots)
            .await?;
        let texts = targets
            .iter()
            .enumerate()
            .map(|(k, &i)| crate::citations::NumberedSource {
                index: k as u32 + 1,
                locator: citations[i].locator.clone(),
                source_kind: match snapshots
                    .iter()
                    .find(|snapshot| snapshot.locator == citations[i].locator)
                    .map(|snapshot| snapshot.source.as_str())
                {
                    Some("file") => "external_file".into(),
                    Some("webpage") => "external_url".into(),
                    _ => "memory".into(),
                },
                text: states
                    .get(&citations[i].locator)
                    .and_then(Option::as_ref)
                    .map_or_else(String::new, |(_, _, text)| text.clone()),
            })
            .collect::<Vec<_>>();
        let sentence = crate::citations::strip_markers(&unit.text);
        let paragraph = crate::citations::strip_markers(paragraph_at(&page.content, unit.start));
        let (_, scope, scores, supported) =
            crate::citations::claim_support(&sentence, &paragraph, &texts, &chunks);
        for (k, &i) in targets.iter().enumerate() {
            let state = states.get(&citations[i].locator).and_then(Option::as_ref);
            let citation = &mut citations[i];
            let verified = supported.get(k).copied().unwrap_or(false);
            let digest = state.map(|(_, digest, _)| digest.clone());
            let was_verified = citation.status == "verified"
                && citation.checked_by.is_some()
                && !citation.disproven;
            // What a model said about this same text stands until one reads it
            // again; anything else is stored as "not checked yet".
            if citation.checked_by.is_none() || citation.cited_digest != digest {
                citation.status = if verified { "verified" } else { "unverified" }.to_string();
                citation.checked_by = None;
                citation.words = None;
                citation.disproven = !verified && was_verified;
                citation.scope = scope.to_string();
            }
            citation.historical = false;
            citation.score = scores.get(k).copied().unwrap_or(0.0);
            if matches!(
                texts[k].source_kind.as_str(),
                "external_file" | "external_url"
            ) {
                citation.source_kind = texts[k].source_kind.clone();
            }
            citation.cited_version = state.map(|(version, _, _)| *version);
            citation.cited_digest = digest;
        }
        let json = serde_json::to_string(&citations)?;
        if !db
            .set_page_citations_at_page_version(page_id, &json, page.version, &snapshots, None)
            .await?
        {
            return Err(WenlanError::Conflict(format!(
                "page {page_id} changed during the recheck; read it again"
            )));
        }
        if let Some(judge) = judge {
            if let Err(error) =
                crate::source_check::check_sentence_sources(db, page_id, sentence_hash, judge).await
            {
                // What was known before stays.
                if matches!(error, WenlanError::Conflict(_)) {
                    return Err(error);
                }
                log::warn!("[sentences] source check: {error}");
            }
        }
    }
    let view = page_sentences(db, page_id).await?;
    let sentence = view
        .sentences
        .into_iter()
        .find(|s| s.hash == sentence_hash)
        .ok_or_else(|| {
            WenlanError::Conflict(format!(
                "sentence_changed: the page no longer has sentence {sentence_hash}"
            ))
        })?;
    Ok(SentenceRecheckResponse {
        page_id: page_id.to_string(),
        version: view.version,
        sentence,
    })
}

#[path = "sentence_fix.rs"]
mod fix;
pub use fix::{ask_ai_to_fix, fix_provider, FlagFixOutcome};

#[cfg(test)]
#[path = "sentences_test.rs"]
mod tests;

#[cfg(test)]
#[path = "sentences_person_asked_test.rs"]
mod person_asked_tests;
