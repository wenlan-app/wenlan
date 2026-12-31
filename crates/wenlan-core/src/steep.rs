// SPDX-License-Identifier: Apache-2.0
//! **Steep on demand**: the caller's own AI tool rewrites the notes that are
//! waiting for steep (`stale_reason` set), through the same write the
//! automatic background steep uses.
//!
//! Steep is one job with two modes. Automatic runs the daemon's own model in
//! the background (`refinery::run_redistill_page_slice`, the maintenance
//! stale-page stage). On demand, the user's AI tool does the model work and
//! the daemon does everything else: it lists the work, hands out a snapshot,
//! checks the result, and commits it. Both modes end in the same stale
//! rebuild with `re_distill` provenance (`post_write::steep_update_page` adds
//! the agent's name and its Space lock), so the ownership gate (a page the
//! user wrote becomes a revision card), the citation gate and the staleness
//! fence are the same code.
//!
//! The protocol:
//!
//! 1. [`list_work`]: the notes waiting, with what each one needs.
//! 2. [`claim`]: before any model work, the caller gets the note's surviving
//!    sources, numbered, and a token. The token stands for the exact page row
//!    (incarnation, version, source revision) and the exact source text it was
//!    handed, and it holds the note so no other run spends a model on it.
//! 3. [`commit`]: the rewrite is checked against that snapshot. A source
//!    added, edited or removed since the claim, a human edit, or the page
//!    deleted and recreated under the same id refuses the commit with nothing
//!    written. The body, its citations and the cleared staleness land in one
//!    transaction. Committing the same token twice returns the first result.
//!
//! Code a note relies on (its code basis, [`crate::code_basis`]) is steep's
//! work too. A changed code basis no model has judged yet is a `code_check`:
//! the claim hands the caller the same question the background recheck asks
//! its own model ([`crate::code_basis_recheck`]), for the caller's small model,
//! and a `judge` commit lands the answers. A code basis judged `stale` makes
//! the note `code_changed`: the claim hands over the code as it reads now, the
//! rewrite goes through the same write as above, and a rewrite that lands
//! settles those code bases.
//! In Automatic mode the daemon's own model takes `code_changed` notes through
//! this same claim and commit ([`rewrite_one_code_page`]).
//!
//! Holds live in memory ([`SteepLeases`]). Both runs live in this daemon
//! process, so a restart ends every hold together with the work behind it; a
//! caller whose token is gone claims again.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use wenlan_types::requests::UpdatePageRequest;
use wenlan_types::steep::{
    SteepCode, SteepCodeAnswer, SteepCodeCheck, SteepLeftOut, SteepSource, SteepWorkItem,
    STEEP_ACTION_JUDGE, STEEP_ACTION_RELEASE, STEEP_ACTION_REWRITE, STEEP_ACTION_STILL_ACCURATE,
    STEEP_LEFT_OUT_REASONS, STEEP_PLAN_JUDGE, STEEP_PLAN_NEEDS_YOU, STEEP_PLAN_REVIEW_CARD,
    STEEP_PLAN_REWRITE, STEEP_REASON_BASIS_CHANGED, STEEP_REASON_CODE_CHANGED,
    STEEP_REASON_CODE_CHECK, STEEP_REASON_SOURCE_CHECK,
};
use wenlan_types::CodeBasisLocator;
use wenlan_types::SteepBasis;

use crate::citations::{SourcesOutside, OTHERS_READ_THE_PAGE};
use crate::db::{MemoryDB, PageFence};
use crate::error::WenlanError;
use crate::post_write::{WriteOutcome, WriteResult};
use crate::read_scope::ReadScope;

/// `operation_receipts.caller_id` of every steep commit; the token is the
/// operation id.
pub const STEEP_RECEIPT_CALLER: &str = "wenlan-steep";

/// How long an on-demand claim holds a note. Long enough for a main model to
/// rewrite one note; a caller that needs longer claims again.
pub const ON_DEMAND_HOLD: Duration = Duration::from_secs(15 * 60);

/// How long the automatic run holds a note. It releases as soon as its one
/// refresh returns; the expiry only matters if that task dies.
pub const AUTOMATIC_HOLD: Duration = Duration::from_secs(10 * 60);

/// `refresh_blocked_reason` for a note whose sources are all gone. No model
/// can rebuild it from nothing, so it waits for the user to keep, rewrite or
/// archive it.
pub const NEEDS_YOU_NO_SOURCES: &str = "no_sources_left";

/// Most sources one on-demand rewrite takes, the same cap the automatic run
/// uses. A bigger note takes "Update from sources" in the app.
pub const STEEP_SOURCE_CAP: usize = crate::synthesis::distill::AUTOMATIC_PAGE_REFRESH_SOURCE_CAP;

fn source_limit_note() -> String {
    format!("This page has more than {STEEP_SOURCE_CAP} source links, more than an AI tool takes. Its owner can choose Update from sources in Wenlan, with Claude as the model for pages.")
}

/// Who holds a note.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SteepHolder {
    Automatic,
    OnDemand,
    /// An AI tool or model was asked which sentences no longer hold. It may
    /// never answer, so a claim to rewrite the page goes ahead of it, and the
    /// check then leaves the page alone ([`SteepLeases::claims_of`]).
    Check,
}

impl SteepHolder {
    pub fn as_str(self) -> &'static str {
        match self {
            SteepHolder::Automatic => "automatic",
            SteepHolder::OnDemand => "on_demand",
            SteepHolder::Check => "check",
        }
    }
}

/// Only the first `numbered` sources were offered to the writer for citations.
/// The rest preserve existing links. A staged card carries the same guard as
/// a direct write, never the excerpts or their verification status.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SteepSources {
    pub numbered: usize,
    pub attached: Vec<(String, String)>,
    /// How many the claim showed beside them, which the rewrite makes sources.
    #[serde(default)]
    pub beside: usize,
}

/// What an on-demand claim saw, so its commit can prove nothing moved.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Snapshot {
    fence: PageFence,
    version: i64,
    stale_reason: String,
    /// `(memory id, text)` in citation order: `[n]` is `sources[n - 1]`.
    sources: Vec<(String, String)>,
    /// Active typed links at a rewrite claim, including those without excerpts.
    attached_links: Vec<(String, String)>,
    /// The Space the claimer was locked to. The commit lands only while the
    /// page is still in it: moving a page to another Space bumps none of the
    /// fields above.
    scope: ReadScope,
    /// The note's own `stale_reason` at the claim; `None` for code work.
    page_stale_reason: Option<String>,
    /// What the sentence check left open and the claim showed.
    open: Vec<String>,
    /// Those of them that are no source of the page.
    beside: Vec<String>,
    /// For `code_changed` and `code_check`: the code bases the claim is
    /// about, in the order the claim numbered them.
    code: Vec<CodeSnap>,
    /// For `source_check`: the sentences the claim asked about.
    source_check: Option<crate::source_check::SourceQuestions>,
    /// The pages the note relies on, `(page id, version)` as the claim showed
    /// them. A commit lands only while each is still at that version.
    bases: Vec<(String, i64)>,
}

/// One code basis as a code claim saw it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct CodeSnap {
    locator: CodeBasisLocator,
    /// The row's stored anchor: the row has not been rewritten or settled.
    anchor_json: String,
    /// `code_check`: the key the question was asked under. `code_changed`:
    /// the key the `stale` verdict was recorded under.
    key: String,
    /// The digest of the changed lines as the caller was shown them.
    code_digest: String,
    /// The file was deleted: a commit removes the row instead of settling it.
    deleted: bool,
}

fn is_judging(reason: &str) -> bool {
    reason == STEEP_REASON_CODE_CHECK || reason == STEEP_REASON_SOURCE_CHECK
}

fn is_code_work(reason: &str) -> bool {
    reason == STEEP_REASON_CODE_CHANGED || reason == STEEP_REASON_CODE_CHECK
}

/// Whether steep's rewrite of `page` for changed code goes to the user as a
/// revision card: a page they edited, or one locked for review.
fn owned_for_code(page: &crate::pages::Page) -> bool {
    page.review_required || page.user_edited
}

/// Whether steep's rewrite of `page` from its sources goes to the user as a
/// revision card: a page that is theirs, or one locked for review.
async fn owned(db: &MemoryDB, page: &crate::pages::Page) -> Result<bool, WenlanError> {
    Ok(page.review_required || crate::sentences::text_is_the_persons(db, page).await?)
}

#[derive(Debug, Clone)]
struct Lease {
    page_id: String,
    token: String,
    holder: SteepHolder,
    expires_at: Instant,
    snapshot: Option<Snapshot>,
    /// Asked about a value the rewrite left in another place.
    asked: bool,
}

/// The holds steep runs have on notes. One hold per note; a hold past its
/// expiry can be taken over, and taking it over invalidates the old token.
#[derive(Debug, Default)]
pub struct SteepLeases {
    by_page: Mutex<HashMap<String, Lease>>,
    /// Automatic code rewrites that did not land, by what they were made
    /// from (see `automatic`). The same note and code would fail the same
    /// way, so the automatic run waits for either to change.
    failed: Mutex<HashSet<String>>,
    /// How often an AI tool claimed each note.
    claims: Mutex<HashMap<String, u64>>,
}

impl SteepLeases {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Lease>> {
        // A panic while holding this lock leaves only plain data behind.
        self.by_page.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Whether an AI tool holds the claim `token` and was not asked before;
    /// from now on it was. Nobody answers for the automatic run.
    fn ask_once(&self, token: &str) -> bool {
        let mut leases = self.lock();
        let lease = leases.values_mut().find(|lease| lease.token == token);
        lease.is_some_and(|lease| {
            lease.holder == SteepHolder::OnDemand && !std::mem::replace(&mut lease.asked, true)
        })
    }

    /// Take the note, or say who holds it.
    fn take(
        &self,
        page_id: &str,
        holder: SteepHolder,
        hold: Duration,
        snapshot: Option<Snapshot>,
    ) -> Result<String, SteepHolder> {
        let now = Instant::now();
        let mut leases = self.lock();
        if let Some(current) = leases.get(page_id) {
            let rewrites = snapshot
                .as_ref()
                .is_some_and(|snapshot| !is_judging(&snapshot.stale_reason));
            let ahead =
                rewrites && holder == SteepHolder::OnDemand && current.holder == SteepHolder::Check;
            if current.expires_at > now && !ahead {
                return Err(current.holder);
            }
        }
        let token = format!("stp_{}", uuid::Uuid::new_v4().simple());
        leases.insert(
            page_id.to_string(),
            Lease {
                page_id: page_id.to_string(),
                token: token.clone(),
                holder,
                expires_at: now + hold,
                snapshot,
                asked: false,
            },
        );
        if holder == SteepHolder::OnDemand {
            *self.claims().entry(page_id.to_string()).or_default() += 1;
        }
        Ok(token)
    }

    fn claims(&self) -> std::sync::MutexGuard<'_, HashMap<String, u64>> {
        self.claims.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// How often an AI tool claimed the note. More than when a check began:
    /// the note is being rewritten or was, and the check has no say over it.
    pub(crate) fn claims_of(&self, page_id: &str) -> u64 {
        self.claims().get(page_id).copied().unwrap_or_default()
    }

    /// [`Self::claims_of`] as it was when the check that holds the note began.
    /// One less when an AI tool holds it already: it came between.
    pub(crate) fn claims_at_check(&self, page_id: &str) -> u64 {
        let leases = self.lock();
        let claimed = leases
            .get(page_id)
            .is_some_and(|lease| lease.holder == SteepHolder::OnDemand);
        self.claims_of(page_id).wrapping_sub(u64::from(claimed))
    }

    /// Who holds the note now, if anyone.
    pub fn holder_of(&self, page_id: &str) -> Option<SteepHolder> {
        let now = Instant::now();
        self.lock()
            .get(page_id)
            .filter(|lease| lease.expires_at > now)
            .map(|lease| lease.holder)
    }

    /// The lease this token names, while it is still the note's lease. An
    /// expired lease nobody took over still answers: its snapshot fence
    /// decides whether the commit lands.
    fn find(&self, token: &str) -> Option<Lease> {
        self.lock()
            .values()
            .find(|lease| lease.token == token)
            .cloned()
    }

    fn failed(&self) -> std::sync::MutexGuard<'_, HashSet<String>> {
        self.failed.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Give the note back. Only the token's own lease is removed, never one
    /// that took over after it.
    pub(crate) fn release(&self, page_id: &str, token: &str) {
        let mut leases = self.lock();
        if leases
            .get(page_id)
            .is_some_and(|lease| lease.token == token)
        {
            leases.remove(page_id);
        }
    }
}

/// The automatic run's hold on one note, released when dropped.
pub struct AutomaticHold<'a> {
    leases: &'a SteepLeases,
    page_id: String,
    token: String,
}

impl Drop for AutomaticHold<'_> {
    fn drop(&mut self) {
        self.leases.release(&self.page_id, &self.token);
    }
}

/// Hold a note for the automatic run. `None` when an on-demand caller holds
/// it: the automatic run leaves it alone instead of paying for the same
/// rewrite twice.
pub fn hold_for_automatic<'a>(db: &'a MemoryDB, page_id: &str) -> Option<AutomaticHold<'a>> {
    hold_by_itself(db, page_id, SteepHolder::Automatic)
}

/// Hold a note while a model is asked which of its sentences no longer hold.
/// `None` when anyone holds it. See [`SteepHolder::Check`].
pub(crate) fn hold_for_check<'a>(db: &'a MemoryDB, page_id: &str) -> Option<AutomaticHold<'a>> {
    hold_by_itself(db, page_id, SteepHolder::Check)
}

fn hold_by_itself<'a>(
    db: &'a MemoryDB,
    page_id: &str,
    holder: SteepHolder,
) -> Option<AutomaticHold<'a>> {
    let leases = db.steep_leases();
    let token = leases.take(page_id, holder, AUTOMATIC_HOLD, None).ok()?;
    Some(AutomaticHold {
        leases,
        page_id: page_id.to_string(),
        token,
    })
}

/// Why a steep call was refused.
#[derive(Debug, thiserror::Error)]
pub enum SteepError {
    #[error("page not found")]
    NotFound,
    /// The note is not waiting for steep (any more).
    #[error("{0}")]
    NotWaiting(String),
    /// Another run holds the note.
    #[error("{}", held_message(*.0))]
    Held(SteepHolder),
    /// The note or its sources moved since the claim. Nothing was written.
    #[error("{0}")]
    Changed(String),
    /// The token names no hold: Wenlan restarted, or another run took the
    /// note over after the hold expired.
    #[error(
        "this claim is gone (Wenlan restarted, or another run took the page); claim the page again"
    )]
    TokenGone,
    #[error("{0}")]
    Invalid(String),
    /// The rewrite did not cite its sources well enough. The hold is kept so
    /// the caller can fix the text and commit again.
    #[error("{0}")]
    CitationGate(String),
    /// The writer may only write new pages, and this one is on that subject.
    #[error("a page on this already exists: {0}")]
    PageExists(String),
    #[error(transparent)]
    Db(#[from] WenlanError),
}

impl SteepError {
    /// The machine code the daemon puts before the message, so an MCP client
    /// can pass the reason on to the agent (`None` for errors that are not
    /// steep's own refusals).
    pub fn code(&self) -> Option<&'static str> {
        Some(match self {
            SteepError::NotFound | SteepError::Db(_) => return None,
            SteepError::NotWaiting(_) => "steep_not_waiting",
            SteepError::Held(_) => "steep_held",
            SteepError::Changed(_) => "steep_changed",
            SteepError::TokenGone => "steep_token_gone",
            SteepError::Invalid(_) => "steep_invalid",
            SteepError::CitationGate(_) => "steep_citations",
            SteepError::PageExists(_) => "steep_page_exists",
        })
    }
}

fn held_message(holder: SteepHolder) -> String {
    match holder {
        SteepHolder::Automatic | SteepHolder::Check => {
            "Wenlan is steeping this page in the background right now; pick another page".into()
        }
        SteepHolder::OnDemand => {
            "another AI session is rewriting this page right now; pick another page".into()
        }
    }
}

/// A claimed note, ready for the caller's model.
#[derive(Debug, Clone)]
pub struct SteepClaim {
    pub page_id: String,
    pub title: String,
    pub plan: &'static str,
    pub token: Option<String>,
    /// Unix seconds.
    pub held_until: Option<i64>,
    pub version: i64,
    pub stale_reason: String,
    pub current_content: String,
    pub sources: Vec<SteepSource>,
    pub code: Vec<SteepCode>,
    pub judge_instructions: Option<String>,
    pub code_checks: Vec<SteepCodeCheck>,
    pub bases: Vec<SteepBasis>,
    pub note: String,
}

/// What a commit did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SteepCommit {
    pub page_id: String,
    /// `written`, `review_card`, `still_accurate`, `unchanged`, `released`
    /// or `judged`.
    pub outcome: &'static str,
    pub revision_card_id: Option<String>,
    pub citations: Option<String>,
    /// For `judged`: what the answers settled.
    pub judged: Option<String>,
    pub replayed: bool,
    /// Changes of a rewrite that did not land because the sentence is the
    /// person's: the page keeps it. Empty on a replay, whose receipt was
    /// stored before the sentences were settled.
    pub edits_not_applied: Vec<wenlan_types::responses::EditNotApplied>,
    /// The version a rewrite wrote.
    pub version: Option<i64>,
}

/// One page of the work list, the full count in scope, and the cursor to the
/// next page.
pub struct SteepWorklist {
    pub items: Vec<SteepWorkItem>,
    /// Out-of-date notes; `to_check` counts the `source_check` ones apart.
    pub total: u32,
    pub to_check: u32,
    pub next_cursor: Option<String>,
}

/// The current source ids of a note: the citation edges first, the legacy
/// JSON list for a note that has none.
pub(crate) async fn current_source_ids(
    db: &MemoryDB,
    page: &crate::pages::Page,
) -> Result<Vec<String>, WenlanError> {
    let joined = db.get_page_sources(&page.id).await?;
    if joined.is_empty() {
        return Ok(page.source_memory_ids.clone());
    }
    Ok(joined.into_iter().map(|s| s.memory_source_id).collect())
}

/// Active typed links, never the legacy JSON or retired edges.
pub(crate) fn typed_links(evidence: Vec<wenlan_types::PageEvidence>) -> Vec<(String, String)> {
    let mut seen = std::collections::HashSet::new();
    evidence
        .into_iter()
        .filter_map(|e| e.locator.map(|id| (id, e.source_kind)))
        .filter(|link| seen.insert(link.clone()))
        .collect()
}

/// Most characters of all sources one claim hands over, and of one of them.
/// Cost guards, far above an ordinary page's sources.
const SOURCES_CHARS: usize = 80_000;
const SOURCE_CHARS: usize = 12_000;

/// Ends a source that was cut, so nobody takes its silence for an answer.
const SOURCE_GOES_ON: &str =
    " [This source goes on. What the page says beyond this may rest on the rest: keep it.]";

/// `(memory id, text)` for each source that still exists, in `ids` order, each
/// whole unless it is very long.
async fn surviving_sources(
    db: &MemoryDB,
    ids: &[String],
) -> Result<Vec<(String, String)>, WenlanError> {
    let found: HashMap<String, String> = db
        .get_refresh_source_contents_by_ids(ids)
        .await?
        .into_iter()
        .collect();
    let cap = SOURCE_CHARS.min(SOURCES_CHARS / found.len().max(1));
    let mut seen = std::collections::HashSet::new();
    Ok(ids
        .iter()
        .filter(|id| seen.insert(id.as_str()))
        .filter_map(|id| {
            let text = found.get(id)?;
            let text = match text.char_indices().nth(cap) {
                Some((end, _)) => format!("{}{SOURCE_GOES_ON}", &text[..end]),
                None => text.clone(),
            };
            Some((id.clone(), text))
        })
        .collect())
}

/// The sentences of the page that cite only sources that are gone: every one
/// they name is neither in `sources` nor a linked file or web page.
fn rests_on_gone(
    sentence: &wenlan_types::authorship::PageSentence,
    sources: &[(String, String)],
    attached_links: &[(String, String)],
) -> bool {
    let mut cited = sentence
        .citations
        .iter()
        .filter(|cite| !cite.locator.is_empty())
        .peekable();
    cited.peek().is_some()
        && cited.all(|cite| {
            !sources.iter().any(|(id, _)| *id == cite.locator)
                && !attached_links
                    .iter()
                    .any(|(id, kind)| *id == cite.locator && kind != "memory")
        })
}

fn source_texts(whole: &[String]) -> Vec<crate::db::source_lines::SourceText> {
    let texts = whole.iter();
    texts
        .map(|text| crate::db::source_lines::SourceText::new(text))
        .collect()
}

/// A heading, the mark of a code block, or a line without a word: nothing a
/// source has to say.
fn no_claim(text: &str) -> bool {
    text.trim_start().starts_with('#') || only_a_mark(text)
}

/// Where a code block starts or ends, also with a source number after it, or a
/// line without a word.
fn only_a_mark(text: &str) -> bool {
    let text = text.trim_start();
    text.starts_with("```") || text.starts_with("~~~") || !text.contains(char::is_alphabetic)
}

/// What to do with a sentence [`cut_from_sources`] names.
const CUT_SENTENCE: &str = "If a source still says it in other words, say it in the source's \
    words. If its source took it back, leave it out with why source_gone. If you can't tell, \
    release the page: it stays marked.";

/// Whether both are mostly Chinese, Japanese or Korean, or neither is: words of
/// one script can't be found in the other.
fn same_script(a: &str, b: &str) -> bool {
    let cjk = |text: &str| {
        let letters = text.chars().filter(char::is_ascii_alphabetic).count();
        crate::retrieval::integrity::cjk_count(text) * 3 > letters
    };
    cjk(a) == cjk(b)
}

/// Whether the page as it is now still says something its sources said before
/// they changed and none says any more: then no check of single sentences
/// brought it up to date. One with a suggestion the person has not answered is
/// theirs to say.
pub(crate) async fn says_what_was_cut(db: &MemoryDB, page_id: &str) -> Result<bool, WenlanError> {
    let Some(page) = db.get_page(page_id).await? else {
        return Ok(false);
    };
    let sources = surviving_sources(db, &page.source_memory_ids).await?;
    let links = typed_links(db.get_page_evidence(page_id).await?);
    let cut = cut_from_sources(db, &page, &sources, &links, false).await?;
    if !cut.marked.is_empty() {
        return Ok(true);
    }
    if cut.gone.is_empty() {
        return Ok(false);
    }
    let asked = crate::sentences::sentences_waiting(db, page_id).await?;
    Ok(cut.gone.iter().any(|text| !asked.contains(text)))
}

/// All the page's sentences and lines that its sources said before they changed
/// and do not say any more, also those Wenlan can't be sure of.
pub(crate) async fn said_no_more(
    db: &MemoryDB,
    page: &crate::pages::Page,
) -> Result<Vec<String>, WenlanError> {
    let sources = surviving_sources(db, &current_source_ids(db, page).await?).await?;
    let links = typed_links(db.get_page_evidence(&page.id).await?);
    let mut cut = cut_from_sources(db, page, &sources, &links, false).await?;
    cut.gone.append(&mut cut.unsure);
    for (sentence, _) in cut.marked {
        if !cut.gone.contains(&sentence.text) {
            cut.gone.push(sentence.text);
        }
    }
    Ok(cut.gone)
}

/// What of a page its sources do not say any more.
struct Cut {
    /// The AI's sentences and lines that the sources said before they changed,
    /// or when they were written, and none of them says any more. When a source
    /// is gone, also the ones no source left says: Wenlan can't tell that they
    /// did not rest on it. The page is not up to date while one stays.
    gone: Vec<String>,
    /// With a source gone, those whose words say nothing either way: very short,
    /// in another script than the sources left, or citing a link that is still
    /// there. The AI tool is told of them, and they may stay.
    unsure: Vec<String>,
    marked: Vec<(wenlan_types::authorship::PageSentence, bool)>,
    supported: Vec<String>,
}

/// A check read what this line cites and backed none of it. It keeps the text
/// it read as the one the line rests on, so nothing looks changed after it.
/// A check that backed one of the line's citations settled the line.
fn not_backed(
    cites: &[wenlan_types::authorship::SentenceCitation],
    records: &[wenlan_types::pages::PageCitation],
) -> bool {
    let read = |occurrence: u32| {
        let mut own = records.iter().filter(|r| r.occurrence == occurrence);
        own.any(|record| record.checked_by.is_some())
    };
    cites.iter().all(|cite| cite.status != "verified")
        && cites
            .iter()
            .any(|cite| cite.status == "unverified" || read(cite.occurrence))
}

/// Only the words are compared. `links` are the page's files and web pages.
async fn cut_from_sources(
    db: &MemoryDB,
    page: &crate::pages::Page,
    sources: &[(String, String)],
    links: &[(String, String)],
    removed: bool,
) -> Result<Cut, WenlanError> {
    // A short line was judged with the lines around it when it was written, so
    // its own words alone don't show a loss while its sources stand unchanged.
    let (said, changed) = db.once_said(page).await?;
    // Not every change of a source is recorded (an imported chat that grows),
    // so its text is compared with the one the line was written from, too.
    let may_have_changed = |cite: &wenlan_types::authorship::SentenceCitation| {
        cite.stale || cite.cited_version.is_none() || changed.contains(&cite.locator)
    };
    let ids: Vec<String> = sources.iter().map(|(id, _)| id.clone()).collect();
    let kinds = db.resolve_source_kinds(&ids).await?;
    // A line that cites nothing, or code: whether a source said it before it
    // changed, and says it still. The whole texts, not the shortened ones.
    let noted = db.lines_sources_said(page).await?;
    let (mut read, mut whole): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
    for (id, text) in db.get_refresh_source_contents_by_ids(&ids).await? {
        read.push(id);
        whole.push(text);
    }
    for base in db.list_basis_context(&page.id).await? {
        whole.push(base.content);
    }
    let texts = source_texts(&whole);
    // What rests on code is that check's.
    let on_code = !db.list_page_code_basis(&page.id).await?.is_empty();
    let view = crate::sentences::page_sentences(db, &page.id).await?;
    let numbered: Vec<crate::citations::NumberedSource> = sources
        .iter()
        .zip(1..)
        .map(|((id, text), index)| crate::citations::NumberedSource {
            index,
            source_kind: kinds.get(id).map_or("memory", String::as_str).to_string(),
            locator: id.clone(),
            text: read
                .iter()
                .position(|known| known == id)
                .and_then(|at| whole.get(at))
                .unwrap_or(text)
                .clone(),
        })
        .collect();
    let readable = |id: &str, sentence: &str| {
        let source = numbered.iter().find(|source| source.locator == id);
        source.is_some_and(|source| {
            !source.text.contains(SOURCE_GOES_ON) && same_script(&source.text, sentence)
        })
    };
    // First as at the commit, by what the sentence cites alone: joined with the
    // others, a short source no longer counts as said in full.
    let supports = |text: &str, one: &dyn Fn(&str) -> bool| {
        let cited: Vec<_> = numbered.iter().filter(|s| one(&s.locator)).collect();
        crate::citations::supported(text, &cited)
    };
    let supported = |sentence: &wenlan_types::authorship::PageSentence| {
        let text = crate::citations::strip_markers(&sentence.text);
        numbered.iter().any(|source| {
            readable(&source.locator, &text)
                && !sentence
                    .citations
                    .iter()
                    .any(|cite| cite.locator == source.locator && cite.disproven)
                && supports(&text, &|id| id == source.locator)
        })
    };
    // Those of `read` that a sentence cites, by their place in it.
    let cited = |sentence: &wenlan_types::authorship::PageSentence| -> Vec<usize> {
        let cites = |id: &String| sentence.citations.iter().any(|cite| cite.locator == *id);
        (0..read.len()).filter(|at| cites(&read[*at])).collect()
    };
    let none_says = |sentence: &wenlan_types::authorship::PageSentence| {
        let together = cited(sentence);
        !texts.iter().any(|text| text.says(&sentence.text))
            && (together.len() < 2
                || crate::db::source_lines::say_together(
                    together.iter().map(|at| &texts[*at]),
                    &sentence.text,
                )
                .is_none())
    };
    // One said before counts as said while the sources say as much of it.
    let unsaid = |sentence: &wenlan_types::authorship::PageSentence| {
        !sentence.protected
            && !no_claim(&sentence.text)
            && match noted.get(&sentence.hash) {
                Some(before) => !before.still(&texts, &sentence.text),
                None => removed && !on_code && none_says(sentence),
            }
    };
    let unsure = |sentence: &wenlan_types::authorship::PageSentence| {
        let on_link = sentence.citations.iter().any(|cite| {
            let link = links.iter().find(|(id, _)| *id == cite.locator);
            link.is_some_and(|(id, kind)| kind != "memory" && !ids.contains(id))
        });
        on_link
            || (!noted.contains_key(&sentence.hash)
                && (!crate::db::source_lines::has_words(&sentence.text)
                    || cited(sentence)
                        .iter()
                        .any(|at| !same_script(&whole[*at], &sentence.text))
                    || (!whole.is_empty()
                        && !whole.iter().any(|text| same_script(text, &sentence.text)))))
    };
    let gone = view.sentences.iter().filter(|sentence| {
        if supported(sentence) {
            return false;
        }
        if unsaid(sentence) && !unsure(sentence) {
            return true;
        }
        let cites = &sentence.citations;
        let text = crate::citations::strip_markers(&sentence.text);
        !sentence.protected
            && !only_a_mark(&text)
            && cites.iter().all(|cite| readable(&cite.locator, &text))
            && cites.iter().any(|cite| said.contains(&cite.occurrence))
            && (cites.iter().any(may_have_changed) || not_backed(cites, &page.citations))
            && !supports(&text, &|id| cites.iter().any(|cite| cite.locator == id))
            && !supports(&text, &|_| true)
    });
    let text = |sentence: &wenlan_types::authorship::PageSentence| sentence.text.clone();
    let gone: Vec<String> = gone.map(text).collect();
    let unsure = view
        .sentences
        .iter()
        .filter(|sentence| unsaid(sentence) && unsure(sentence) && !gone.contains(&sentence.text));
    Ok(Cut {
        unsure: unsure.map(text).collect(),
        gone,
        marked: view
            .sentences
            .iter()
            .filter(|s| s.citations.iter().any(|c| c.disproven))
            .map(|s| (s.clone(), supported(s)))
            .collect(),
        supported: view
            .sentences
            .iter()
            .filter(|s| supported(s))
            .map(text)
            .collect(),
    })
}

/// Ids of every note waiting for steep, in any scope. A route filters them
/// down to what its caller may see before calling [`list_work`].
pub async fn waiting_page_ids(db: &MemoryDB) -> Result<Vec<String>, WenlanError> {
    let mut ids: Vec<String> = db
        .list_steep_pages()
        .await?
        .into_iter()
        .map(|page| page.id)
        .collect();
    ids.extend(
        db.list_steep_code_pages()
            .await?
            .into_iter()
            .map(|(page, _, _)| page.id),
    );
    ids.extend(basis_work(db).await?.into_iter().map(|page| page.id));
    let checks = db.list_source_check_pages().await?;
    ids.extend(checks.into_iter().map(|page| page.id));
    Ok(ids)
}

/// Notes that rely on a page that changed since they last agreed with it,
/// not already waiting for steep for their own sources and with no revision
/// card already waiting for the user.
async fn basis_work(db: &MemoryDB) -> Result<Vec<crate::pages::Page>, WenlanError> {
    let mut ids: Vec<String> = db
        .list_basis_pending(None)
        .await?
        .into_iter()
        .filter(|group| group.state == crate::db::BASIS_STATE_PENDING)
        .flat_map(|group| group.citers.into_iter().map(|citer| citer.page_id))
        .collect();
    ids.sort();
    ids.dedup();
    let mut pages = Vec::new();
    for id in ids {
        let Some(page) = db.get_page(&id).await? else {
            continue;
        };
        if page.status != "active" || page.kind == "entity" || page.stale_reason.is_some() {
            continue;
        }
        if db.get_pending_revision_for(&page.id).await?.is_some() {
            continue;
        }
        pages.push(page);
    }
    Ok(pages)
}

/// Every note steep can act on, with its reason: the notes waiting for steep
/// first by their own staleness, then notes whose code changed. A `code_changed` note
/// with a revision card already waiting for the user is left out, and
/// `code_check` notes only count when `judge_code` (no background model judges
/// changed code).
async fn steep_work(
    db: &MemoryDB,
    judge_code: bool,
) -> Result<Vec<(crate::pages::Page, String)>, WenlanError> {
    let mut work: Vec<(crate::pages::Page, String)> = db
        .list_steep_pages()
        .await?
        .into_iter()
        .map(|page| {
            let reason = page.stale_reason.clone().unwrap_or_default();
            (page, reason)
        })
        .collect();
    for (page, stale, unjudged) in db.list_steep_code_pages().await? {
        if stale > 0 {
            if db.get_pending_revision_for(&page.id).await?.is_none() {
                work.push((page, STEEP_REASON_CODE_CHANGED.to_string()));
            }
        } else if judge_code && unjudged > 0 {
            work.push((page, STEEP_REASON_CODE_CHECK.to_string()));
        }
    }
    let listed: HashSet<String> = work.iter().map(|(page, _)| page.id.clone()).collect();
    for page in basis_work(db).await? {
        // A note listed for its code is listed once; a claim takes the
        // changed base first.
        if !listed.contains(&page.id) {
            work.push((page, STEEP_REASON_BASIS_CHANGED.to_string()));
        }
    }
    let listed: HashSet<String> = work.iter().map(|(page, _)| page.id.clone()).collect();
    for page in db.list_source_check_pages().await? {
        if !listed.contains(&page.id) {
            work.push((page, STEEP_REASON_SOURCE_CHECK.to_string()));
        }
    }
    work.sort_by(|a, b| place(a).cmp(&place(b)));
    Ok(work)
}

/// Where a work item stands in the list: out-of-date notes first, then the
/// ones to check, each newest change first, ties by id.
fn place((page, reason): &(crate::pages::Page, String)) -> (bool, Reverse<&str>, &str) {
    let check = reason == STEEP_REASON_SOURCE_CHECK;
    (
        check,
        Reverse(page.last_modified.as_str()),
        page.id.as_str(),
    )
}

fn cursor_for(item: &(crate::pages::Page, String)) -> String {
    let (check, Reverse(modified), id) = place(item);
    format!("{modified}|{id}{}", if check { "|check" } else { "" })
}

/// The notes waiting for steep in `scope`, `limit` at a time after `cursor`.
/// `visible` says which notes the caller may see at all; the rest are left
/// out of both the items and the total.
///
/// `judge_code`: no background model judges changed code, so notes whose code
/// changed unjudged are listed for the caller's small model (`code_check`).
pub async fn list_work(
    db: &MemoryDB,
    scope: &ReadScope,
    visible: impl Fn(&str) -> bool,
    limit: usize,
    cursor: Option<&str>,
    judge_code: bool,
) -> Result<SteepWorklist, WenlanError> {
    let work: Vec<_> = steep_work(db, judge_code)
        .await?
        .into_iter()
        .filter(|(page, _)| scope.matches(page.space.as_deref()) && visible(&page.id))
        .collect();
    let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    let to_check = work.iter().filter(|item| place(item).0).count();
    // Keyset: the first item after the one the cursor names.
    let start = match cursor.and_then(|c| c.split_once('|')) {
        Some((last_modified, id)) => {
            let (id, check) = match id.strip_suffix("|check") {
                Some(id) => (id, true),
                None => (id, false),
            };
            let last = (check, Reverse(last_modified), id);
            work.partition_point(|item| place(item) <= last)
        }
        None => 0,
    };
    let limit = limit.clamp(1, 100);
    let window = &work[start..work.len().min(start + limit)];
    let next_cursor = (start + window.len() < work.len())
        .then(|| window.last().map(cursor_for))
        .flatten();
    let mut items = Vec::with_capacity(window.len());
    for (page, reason) in window {
        let has_basis = db.page_has_basis(&page.id).await?;
        let code_work = is_code_work(reason) || reason == STEEP_REASON_SOURCE_CHECK;
        let ids = current_source_ids(db, page).await?;
        let source_count: u32 = db
            .get_memory_contents_by_ids(&ids)
            .await?
            .len()
            .try_into()
            .unwrap_or(u32::MAX);
        // Rewrites check the linked IDs before discarding unavailable text.
        // Judging does not require a rewrite.
        let over_cap = !is_judging(reason) && ids.len() > STEEP_SOURCE_CAP;
        let shared_with_others =
            !is_judging(reason) && !SourcesOutside::read(db, page, &ids).await?.allowed;
        // Changed code is an edited file.
        let waits = if code_work {
            None
        } else {
            waits_for_person(db, page).await?
        };
        let needs_you = waits.is_some()
            || over_cap
            || shared_with_others
            || (!code_work && !has_basis && source_count == 0);
        let human_owned = if reason == STEEP_REASON_BASIS_CHANGED {
            page.review_required
        } else if code_work {
            owned_for_code(page)
        } else {
            owned(db, page).await?
        };
        items.push(SteepWorkItem {
            page_id: page.id.clone(),
            title: page.title.clone(),
            space: page.space.clone(),
            stale_reason: reason.clone(),
            human_owned,
            needs_you,
            blocked_reason: waits
                .map(|waits| waits.why().to_string())
                .or_else(|| page.refresh_blocked_reason.clone())
                // It waits for the caller, so nothing is in the way.
                .filter(|reason| reason != crate::contradiction_fix::WAITS_FOR_AI_TOOL)
                .or_else(|| over_cap.then(source_limit_note))
                .or_else(|| shared_with_others.then(|| OTHERS_READ_THE_PAGE.into())),
            leased_by: db
                .steep_leases()
                .holder_of(&page.id)
                .map(|holder| holder.as_str().to_string()),
            source_count,
        });
    }
    Ok(SteepWorklist {
        items,
        total: count(work.len() - to_check),
        to_check: count(to_check),
        next_cursor,
    })
}

fn needs_you(page: &crate::pages::Page, note: String) -> SteepClaim {
    SteepClaim {
        page_id: page.id.clone(),
        title: page.title.clone(),
        plan: STEEP_PLAN_NEEDS_YOU,
        token: None,
        held_until: None,
        version: page.version,
        stale_reason: page.stale_reason.clone().unwrap_or_default(),
        current_content: page.content.clone(),
        sources: Vec::new(),
        code: Vec::new(),
        judge_instructions: None,
        code_checks: Vec::new(),
        bases: Vec::new(),
        note,
    }
}

fn numbered(sources: Vec<(String, String)>) -> Vec<SteepSource> {
    sources
        .into_iter()
        .enumerate()
        .map(|(i, (memory_id, text))| SteepSource {
            n: u32::try_from(i + 1).unwrap_or(u32::MAX),
            memory_id,
            text,
        })
        .collect()
}

/// The sources a rewrite of `page` cites, or the answer that leaves the page
/// to the user. `allow_none`: the note may rest on no memory at all (a note
/// written from code only).
async fn rewrite_sources(
    db: &MemoryDB,
    page: &crate::pages::Page,
    fence: &PageFence,
    scope: &ReadScope,
    allow_none: bool,
) -> Result<Result<Vec<(String, String)>, SteepClaim>, SteepError> {
    // A note that relies on other pages is rewritten like any other: the
    // pages it relies on ride the claim as context, a locked note's rewrite
    // waits as a revision card, and every earlier version stays in its
    // history. Such a note may rest on those pages alone, with no memory.
    let allow_none = allow_none || db.page_has_basis(&page.id).await?;
    let ids = current_source_ids(db, page).await?;
    if ids.len() > STEEP_SOURCE_CAP {
        return Ok(Err(needs_you(page, source_limit_note())));
    }
    if *scope != ReadScope::Global {
        let visible = db.get_memories_by_source_ids_scoped(&ids, scope).await?;
        let visible: std::collections::HashSet<&str> =
            visible.iter().map(|m| m.source_id.as_str()).collect();
        if ids.iter().any(|id| !visible.contains(id.as_str())) {
            return Ok(Err(needs_you(
                page,
                "This page draws on memories outside this Space. Steep it from a session \
                 that is not locked to one Space."
                    .into(),
            )));
        }
    }
    if !SourcesOutside::read(db, page, &ids).await?.allowed {
        return Ok(Err(needs_you(page, OTHERS_READ_THE_PAGE.into())));
    }
    let sources = surviving_sources(db, &ids).await?;
    if sources.is_empty() && !(allow_none && ids.is_empty()) {
        // Nothing left to rebuild from. Marked so the automatic run and the
        // list both show it as the user's call, never as an endless update.
        db.set_page_refresh_blocked_reason_at_fence(&page.id, NEEDS_YOU_NO_SOURCES, fence)
            .await?;
        return Ok(Err(needs_you(
            page,
            "No sources are currently available to rebuild this page. The owner can keep, rewrite or archive it."
                .into(),
        )));
    }
    Ok(Ok(sources))
}

/// Claim one note for an on-demand rewrite: snapshot it, hold it, and say
/// what the caller should do with it.
///
/// `scope` is the caller's Space lock. A note outside it answers as missing;
/// a note that draws on memories outside it needs the user, because a rewrite
/// that cannot see every source would drop the ones it cannot see.
///
/// `judge_instructions`: the system prompt for judging changed code, when no
/// background model judges it; `None` leaves `code_check` work to that model.
pub async fn claim(
    db: &MemoryDB,
    page_id: &str,
    scope: &ReadScope,
    judge_instructions: Option<&str>,
) -> Result<SteepClaim, SteepError> {
    claim_as(
        db,
        page_id,
        scope,
        judge_instructions,
        SteepHolder::OnDemand,
    )
    .await
}

/// Whether the page has changed code to follow while it waits for the page it
/// builds on: that wait does not hold up an edited file.
async fn code_goes_first(
    db: &MemoryDB,
    page: &crate::pages::Page,
    judge_instructions: Option<&str>,
) -> Result<bool, SteepError> {
    if crate::page_waits::more_pages(db).await? {
        return Ok(false);
    }
    let code = db.list_steep_code_pages().await?;
    let mut code = code.iter().filter(|(waiting, ..)| waiting.id == page.id);
    Ok(code.any(|(_, rewrite, _)| *rewrite > 0 || judge_instructions.is_some()))
}

// A supported sentence with one lost citation needs the tool, not a person,
// to remove that number. Other reasons for waiting still apply.
async fn waits_for_person(
    db: &MemoryDB,
    page: &crate::pages::Page,
) -> Result<Option<crate::page_waits::Waits>, WenlanError> {
    let waits = crate::page_waits::waits(db, page).await?;
    if matches!(
        waits,
        Some(crate::page_waits::Waits::LinesGone | crate::page_waits::Waits::NewDetail)
    ) {
        let sources = surviving_sources(db, &current_source_ids(db, page).await?).await?;
        let links = typed_links(db.get_page_evidence(&page.id).await?);
        let cut = cut_from_sources(db, page, &sources, &links, false).await?;
        if cut.gone.is_empty()
            && cut.unsure.is_empty()
            && !cut.marked.is_empty()
            && cut.marked.iter().all(|(_, supported)| *supported)
        {
            return Ok(None);
        }
    }
    Ok(waits)
}

/// [`claim`] for `holder`: the automatic run claims through the same path.
async fn claim_as(
    db: &MemoryDB,
    page_id: &str,
    scope: &ReadScope,
    judge_instructions: Option<&str>,
    holder: SteepHolder,
) -> Result<SteepClaim, SteepError> {
    // The fence is read before the fields it protects, the same order the
    // automatic refresh uses: a change landing after this read moves the
    // fence, and one landing before it is in the reads below.
    let fence = db
        .try_get_page_fence(page_id)
        .await?
        .ok_or(SteepError::NotFound)?;
    let page = db.get_page(page_id).await?.ok_or(SteepError::NotFound)?;
    if !scope.matches(page.space.as_deref()) {
        return Err(SteepError::NotFound);
    }
    if page.status != "active" || page.kind == "entity" {
        return Err(SteepError::NotWaiting(
            "this page is not waiting for steep".into(),
        ));
    }
    let stale_reason = match page.stale_reason.clone() {
        Some(reason) if reason == "source_updated" || reason == "source_removed" => reason,
        // Only a caller's own AI tool brings a note in line with a changed
        // base; the automatic run takes code work alone.
        _ if holder == SteepHolder::OnDemand
            && basis_changed(db, &page).await?
            && !code_goes_first(db, &page, judge_instructions).await? =>
        {
            STEEP_REASON_BASIS_CHANGED.to_string()
        }
        _ => {
            // Only a caller's own AI tool reads sources.
            let code = db.list_steep_code_pages().await?.into_iter();
            let mut code =
                code.filter(|(_, rewrite, _)| *rewrite > 0 || judge_instructions.is_some());
            if holder == SteepHolder::OnDemand
                && !code.any(|(waiting, _, _)| waiting.id == page.id)
                && db.get_pending_revision_for(&page.id).await?.is_none()
            {
                let asked = claim_source_check(db, page.clone(), fence.clone(), scope).await?;
                if let Some(claim) = asked {
                    return Ok(claim);
                }
            }
            return claim_code(db, page, fence, scope, judge_instructions, holder).await;
        }
    };
    if let Some(waits) = waits_for_person(db, &page).await? {
        return Ok(needs_you(&page, waits.why().into()));
    }
    let basis_work = stale_reason == STEEP_REASON_BASIS_CHANGED;
    // Forgetting a memory marks the page like any change of a source; the tool
    // has to hear that it is gone.
    let compiled =
        chrono::DateTime::parse_from_rfc3339(&page.last_compiled).map_or(0, |at| at.timestamp());
    let ids = current_source_ids(db, &page).await?;
    let forgotten = db.forgotten_since(&ids, compiled).await?;
    let stale_reason = if stale_reason == "source_updated" && !forgotten.is_empty() {
        "source_removed".to_string()
    } else {
        stale_reason
    };

    let mut sources = match rewrite_sources(db, &page, &fence, scope, false).await? {
        Ok(sources) => sources,
        Err(user) => return Ok(user),
    };
    // What the sentence check found and could not put right belongs to what
    // the page is read against. A rewrite makes it a source; until then it is
    // only shown.
    let mut open = Vec::new();
    if stale_reason != STEEP_REASON_BASIS_CHANGED {
        open = crate::contradiction_fix::open_points(db, &page).await?;
        let mut all = ids.clone();
        all.extend(open.iter().filter(|id| !ids.contains(id)).cloned());
        if all.len() > ids.len() {
            sources = surviving_sources(db, &all).await?;
        }
    }
    let (bases, basis_snap) = match claim_bases(db, &page, scope).await? {
        Ok(bases) => bases,
        Err(user) => return Ok(user),
    };

    // Work from a page the note relies on lands as the AI tool's own edit:
    // only a locked note waits for the person. Work from sources keeps the
    // rule for every note a person wrote or edited.
    let human_owned = if basis_work {
        page.review_required
    } else {
        owned(db, &page).await?
    };
    // Read before the hold, so a failed read leaves no hold behind.
    let keep_note = if human_owned {
        user_lines_note(db, &page).await?
    } else {
        String::new()
    };
    let snapshot = Snapshot {
        fence,
        version: page.version,
        stale_reason: stale_reason.clone(),
        sources: sources.clone(),
        attached_links: typed_links(db.get_page_evidence(page_id).await?),
        scope: scope.clone(),
        page_stale_reason: page.stale_reason.clone(),
        open: open.clone(),
        beside: open
            .iter()
            .filter(|id| !ids.contains(id) && sources.iter().any(|(shown, _)| shown == *id))
            .cloned()
            .collect(),
        code: Vec::new(),
        source_check: None,
        bases: basis_snap,
    };
    let (token, held_until) = hold(db, page_id, holder, snapshot)?;

    let removed = stale_reason == "source_removed";
    let mut note = if basis_work {
        String::from(
            "A page this page relies on changed (see bases: before is what this page agreed \
             with, content is what it says now). Change only what no longer agrees with it, \
             keep everything else as it is, and keep the title and the page's language. A \
             sentence taken from a numbered source keeps its [n]; a sentence taken from a \
             base page needs none. If the page still agrees, commit still_accurate.",
        )
    } else {
        String::from(
            "Rewrite the page from the numbered sources only. Cite each claim with its source \
             number, like [1]. When you change a table, code block or label, also cite the \
             source of the new value in the sentence that introduces it. \
             Keep the title and the page's language, and every sentence \
             the sources do not contradict word for word. The sources are what the user \
             saved: where a new one, or one that changed, says otherwise than the page, the \
             page says the new thing in its place. Do not keep the old statement beside it, \
             and never call what the user decided unverified, unconfirmed or disputed, even \
             where a writing rule of theirs asks to mark what has no proof.",
        )
    };
    note.push_str(
        " A sentence you take off the page, or replace with a new one, goes in left_out with \
         why and the words that show it; one that stays with a word changed does not.",
    );
    if !basis_work && !bases.is_empty() {
        note.push_str(
            " This page also relies on the pages in bases: keep what they say; a sentence \
             taken from them needs no [n].",
        );
    }
    if removed {
        note.push_str(
            " A source of this page was removed: drop everything that only it supported. Where \
             a sentence also says something the other sources still support, keep that part.",
        );
        let sentences = crate::sentences::page_sentences(db, page_id).await?;
        let links = typed_links(db.get_page_evidence(page_id).await?);
        let lost: Vec<String> = sentences
            .sentences
            .iter()
            .filter(|sentence| !sentence.protected && rests_on_gone(sentence, &sources, &links))
            .map(|sentence| {
                format!(
                    "\n- {}",
                    crate::citations::strip_markers(&sentence.text).trim()
                )
            })
            .collect();
        if !lost.is_empty() {
            note.push_str(&format!(
                " These sentences cite only what was removed:{}\n",
                lost.concat()
            ));
        }
    } else if !basis_work {
        note.push_str(
            " If the sources changed but the page still says the right thing, commit \
             still_accurate instead of rewriting.",
        );
    }
    if !basis_work {
        let links = typed_links(db.get_page_evidence(page_id).await?);
        let cut = cut_from_sources(db, &page, &sources, &links, removed).await?;
        if !cut.gone.is_empty() {
            note.push_str(&format!(
                " No source says all of this any more, so the page is not still \
                 accurate:{}\n{CUT_SENTENCE} A heading with nothing left under it goes too.\n",
                shown(&cut.gone)
            ));
        }
        if !cut.unsure.is_empty() {
            note.push_str(&format!(
                " Wenlan can't tell whether these rested on the removed source. Keep each one \
                 a source or link left still supports, and leave the others out with why \
                 source_gone:{}\n",
                shown(&cut.unsure)
            ));
        }
        for (sentence, supported) in &cut.marked {
            if *supported {
                let numbers = sentence
                    .citations
                    .iter()
                    .filter(|c| c.disproven)
                    .map(|c| format!("[{}]", c.marker))
                    .collect::<Vec<_>>()
                    .join(", ");
                note.push_str(&format!(
                    " Another source still supports {}. Drop {numbers}; its words can stay.\n",
                    sentence.text
                ));
            }
        }
    }
    let open: Vec<String> = sources
        .iter()
        .enumerate()
        .filter(|(_, (id, _))| open.contains(id))
        .map(|(i, _)| format!("[{}]", i + 1))
        .collect();
    if !basis_work && !open.is_empty() {
        note.push_str(&format!(
            " Wenlan checked this page before, and it still said otherwise than {}, or may: put every \
             sentence that does right.",
            open.join(" and ")
        ));
    }
    if human_owned && basis_work {
        note.push_str(
            " The user locked this page, so the rewrite goes to them as a revision card; the \
             page itself does not change until they accept it.",
        );
    } else if human_owned {
        note.push_str(
            " The user wrote, edited or locked this page, or Wenlan cannot tell that they did \
             not, so the rewrite goes to them as a revision card; the page itself does not \
             change until they accept it.",
        );
        note.push_str(&keep_note);
    }

    Ok(SteepClaim {
        page_id: page.id.clone(),
        title: page.title.clone(),
        plan: if human_owned {
            STEEP_PLAN_REVIEW_CARD
        } else {
            STEEP_PLAN_REWRITE
        },
        token: Some(token),
        held_until: Some(held_until),
        version: page.version,
        stale_reason,
        current_content: page.content,
        sources: numbered(sources),
        code: Vec::new(),
        judge_instructions: None,
        code_checks: Vec::new(),
        bases,
        note,
    })
}

/// Whether a page the note relies on changed since the note last agreed
/// with it.
pub(crate) async fn basis_changed(
    db: &MemoryDB,
    page: &crate::pages::Page,
) -> Result<bool, WenlanError> {
    Ok(db
        .list_page_basis(&page.id)
        .await?
        .iter()
        .any(|basis| basis.state == crate::db::BASIS_STATE_PENDING))
}

/// Whether text of the pages in `contexts` may go into `page`, whose readers
/// may be other people.
async fn may_read_bases(page: &crate::pages::Page, contexts: &[crate::db::BasisContext]) -> bool {
    if contexts.is_empty() {
        return true;
    }
    // Reads the sharing settings: not on the async thread.
    let facts = tokio::task::spawn_blocking(crate::db::derived_space::SpaceFacts::here)
        .await
        .unwrap_or_default();
    contexts.iter().all(|context| {
        facts.may_mix(
            Some(&page.id),
            page.space.as_deref(),
            context.space.as_deref(),
        )
    })
}

/// The pages `page` relies on, as the claim shows them, and the
/// `(page id, version)` a commit checks; or the answer that leaves the note
/// to the user when one of them is outside the caller's Space.
async fn claim_bases(
    db: &MemoryDB,
    page: &crate::pages::Page,
    scope: &ReadScope,
) -> Result<Result<(Vec<SteepBasis>, Vec<(String, i64)>), SteepClaim>, SteepError> {
    let rows = db.list_page_basis(&page.id).await?;
    let mut bases = Vec::new();
    let mut snap = Vec::new();
    let contexts = db.list_basis_context(&page.id).await?;
    if !may_read_bases(page, &contexts).await {
        return Ok(Err(needs_you(
            page,
            "This page relies on another page, and Wenlan cannot confirm that everyone who can \
             read this one may read that one. Update it yourself, so nothing from the other page is shared by mistake."
                .into(),
        )));
    }
    for context in contexts {
        let id = context.snapshot.basis_page_id.clone();
        let pending = rows
            .iter()
            .any(|row| row.basis_page_id == id && row.state == crate::db::BASIS_STATE_PENDING);
        let before = if pending {
            match db
                .basis_diff_in_scope(&page.id, &id, scope)
                .await
                .map_err(WenlanError::from)?
            {
                crate::db::BasisDiffOutcome::Available(diff) => Some(diff.from_content),
                crate::db::BasisDiffOutcome::OutOfScope(_) => {
                    return Ok(Err(needs_you(
                        page,
                        "This page relies on a page outside this Space. Steep it from a \
                         session that is not locked to one Space."
                            .into(),
                    )))
                }
                // The text it agreed with is no longer stored: the page is
                // brought in line with the base as it reads now.
                crate::db::BasisDiffOutcome::Unavailable(_) => None,
            }
        } else {
            let in_scope = match db.get_page(&id).await? {
                Some(basis) => scope.matches(basis.space.as_deref()),
                None => false,
            };
            if !in_scope {
                return Ok(Err(needs_you(
                    page,
                    "This page relies on a page outside this Space. Steep it from a session \
                     that is not locked to one Space."
                        .into(),
                )));
            }
            None
        };
        snap.push((id.clone(), context.snapshot.version));
        bases.push(SteepBasis {
            page_id: id,
            title: context.title,
            version: context.snapshot.version,
            content: context.content,
            before,
        });
    }
    Ok(Ok((bases, snap)))
}

/// The `(page id, version)` of each page `page_id` relies on, read the way a
/// claim reads them.
async fn current_bases(db: &MemoryDB, page_id: &str) -> Result<Vec<(String, i64)>, WenlanError> {
    Ok(db
        .list_basis_context(page_id)
        .await?
        .into_iter()
        .map(|context| (context.snapshot.basis_page_id, context.snapshot.version))
        .collect())
}

/// The claim's line asking to keep what the user wrote on a page they
/// edited, word for word. A rewrite that drops one still gets it back on the
/// card (see the write gate), but placed by guess.
async fn user_lines_note(db: &MemoryDB, page: &crate::pages::Page) -> Result<String, SteepError> {
    let history = db.list_page_history(&page.id, 200).await?;
    let lines = crate::pages::user_written_lines(&history, &page.content);
    if lines.is_empty() {
        return Ok(String::new());
    }
    let mut note = String::from(
        " Keep these lines the user wrote, word for word and where they are; they need no \
         citation:",
    );
    for line in lines {
        note.push_str("\n- ");
        note.push_str(&line);
    }
    Ok(note)
}

fn not_waiting() -> SteepError {
    SteepError::NotWaiting("this page is not waiting for steep".into())
}

fn hold(
    db: &MemoryDB,
    page_id: &str,
    holder: SteepHolder,
    snapshot: Snapshot,
) -> Result<(String, i64), SteepError> {
    let duration = match holder {
        SteepHolder::OnDemand => ON_DEMAND_HOLD,
        SteepHolder::Automatic | SteepHolder::Check => AUTOMATIC_HOLD,
    };
    let token = db
        .steep_leases()
        .take(page_id, holder, duration, Some(snapshot))
        .map_err(SteepError::Held)?;
    let held_until =
        chrono::Utc::now().timestamp() + i64::try_from(duration.as_secs()).unwrap_or(i64::MAX);
    Ok((token, held_until))
}

/// Claim a note for work on the code it relies on: a rewrite when a model
/// judged a changed code basis `stale`, else (with `judge_instructions`) the
/// questions about changed code no model has judged yet.
async fn claim_code(
    db: &MemoryDB,
    page: crate::pages::Page,
    fence: PageFence,
    scope: &ReadScope,
    judge_instructions: Option<&str>,
    holder: SteepHolder,
) -> Result<SteepClaim, SteepError> {
    let mut stale = Vec::new();
    let mut deleted = Vec::new();
    let mut unjudged = Vec::new();
    let mut changed_again = false;
    for reference in db.list_page_code_basis(&page.id).await? {
        let gone = reference.state == crate::code_basis::CODE_BASIS_STATE_UNAVAILABLE
            && reference.reason.as_deref() == Some(crate::code_basis_follow::FILE_DELETED);
        if reference.state != crate::code_basis::CODE_BASIS_STATE_PENDING && !gone {
            continue;
        }
        let locator = CodeBasisLocator::from(&reference);
        let Some(row) = db.get_code_basis_row(&page.id, &locator).await? else {
            continue;
        };
        if gone {
            deleted.push(row);
            continue;
        }
        match reference.ai_verdict.as_deref() {
            Some(crate::code_basis_recheck::STORED_STALE) => {
                // Lines that changed again since the verdict are judged
                // afresh, the way the background recheck would.
                match crate::code_basis_recheck::current_code_excerpt(&row).await {
                    Some((code_digest, span, excerpt))
                        if row.recheck.digest.as_deref()
                            == Some(
                                crate::code_basis_recheck::recheck_key(&code_digest, page.version)
                                    .as_str(),
                            ) =>
                    {
                        stale.push((row, code_digest, span, excerpt));
                    }
                    Some(_) => {
                        changed_again = true;
                        unjudged.push(row);
                    }
                    None => {}
                }
            }
            None => unjudged.push(row),
            Some(_) => {}
        }
    }

    if !stale.is_empty() || !deleted.is_empty() {
        if db.get_pending_revision_for(&page.id).await?.is_some() {
            return Err(SteepError::NotWaiting(
                "a revision card for this page is already waiting for the user".into(),
            ));
        }
        let sources = match rewrite_sources(db, &page, &fence, scope, true).await? {
            Ok(sources) => sources,
            Err(user) => return Ok(user),
        };
        let mut code = Vec::new();
        let mut snaps = Vec::new();
        for (row, code_digest, span, excerpt) in stale {
            let Some(key) = row.recheck.digest.clone() else {
                continue;
            };
            code.push(SteepCode {
                path: row.reference.path.clone(),
                line_start: span.start,
                line_end: span.end,
                excerpt,
                what_changed: row.recheck.note.clone().unwrap_or_default(),
                deleted: false,
            });
            snaps.push(CodeSnap {
                locator: CodeBasisLocator::from(&row.reference),
                anchor_json: row.anchor_json.clone(),
                key,
                code_digest,
                deleted: false,
            });
        }
        for row in deleted {
            let excerpt = crate::code_basis_recheck::cited_excerpt(db, &row)
                .await
                .map(|excerpt| excerpt.text)
                .unwrap_or_default();
            code.push(SteepCode {
                path: row.reference.path.clone(),
                line_start: row.reference.line_start,
                line_end: row.reference.line_end,
                excerpt,
                what_changed: format!(
                    "{} was deleted from the repository, so the page can no longer rely on it.",
                    row.reference.path
                ),
                deleted: true,
            });
            snaps.push(CodeSnap {
                locator: CodeBasisLocator::from(&row.reference),
                anchor_json: row.anchor_json.clone(),
                key: crate::code_basis_follow::FILE_DELETED.to_string(),
                code_digest: String::new(),
                deleted: true,
            });
        }
        if snaps.is_empty() {
            return Err(not_waiting());
        }
        let human_owned = owned_for_code(&page);
        let keep_note = if human_owned {
            user_lines_note(db, &page).await?
        } else {
            String::new()
        };
        let (token, held_until) = hold(
            db,
            &page.id,
            holder,
            Snapshot {
                fence,
                version: page.version,
                stale_reason: STEEP_REASON_CODE_CHANGED.to_string(),
                sources: sources.clone(),
                attached_links: typed_links(db.get_page_evidence(&page.id).await?),
                scope: scope.clone(),
                page_stale_reason: page.stale_reason.clone(),
                open: Vec::new(),
                beside: Vec::new(),
                code: snaps,
                source_check: None,
                bases: Vec::new(),
            },
        )?;
        let mut note = String::from(
            "The code this page relies on changed, and the page now says something the code \
             contradicts. Correct the page so it agrees with the code below (lines marked > \
             are the ones it relies on); keep the rest of the page, its title, language and \
             citations. The code is not a numbered source: a sentence only the code supports \
             carries no [n]. A code entry marked deleted is a file that was removed from the \
             repository: its excerpt shows the lines as they were; drop or correct what only \
             they supported. If the page still agrees with the code, commit still_accurate.",
        );
        if human_owned {
            note.push_str(
                " The user edited or locked this page, so the rewrite goes to them as a revision \
                 card; the page itself does not change until they accept it.",
            );
            note.push_str(&keep_note);
        }
        return Ok(SteepClaim {
            page_id: page.id.clone(),
            title: page.title.clone(),
            plan: if human_owned {
                STEEP_PLAN_REVIEW_CARD
            } else {
                STEEP_PLAN_REWRITE
            },
            token: Some(token),
            held_until: Some(held_until),
            version: page.version,
            stale_reason: STEEP_REASON_CODE_CHANGED.to_string(),
            current_content: page.content,
            sources: numbered(sources),
            code,
            judge_instructions: None,
            code_checks: Vec::new(),
            bases: Vec::new(),
            note,
        });
    }

    let Some(instructions) = judge_instructions else {
        return Err(if changed_again {
            SteepError::NotWaiting(
                "the code this page relies on changed again since Wenlan's model looked at it; \
                 the model looks again first, then the page waits for steep"
                    .into(),
            )
        } else {
            not_waiting()
        });
    };
    let mut asks = Vec::new();
    let mut lost = Vec::new();
    for row in unjudged {
        match crate::code_basis_recheck::prepare_code_basis_ask(db, &row).await? {
            Some(ask) => asks.push(ask),
            None => lost.push(row.reference.path.clone()),
        }
    }
    if asks.is_empty() {
        // Lines that cannot be found any more are no model's to judge.
        let lost: Vec<String> = db
            .list_page_code_basis(&page.id)
            .await?
            .into_iter()
            .filter(|r| r.reason.as_deref() == Some(crate::code_basis::LINES_NOT_FOUND))
            .map(|r| r.path)
            .filter(|path| lost.contains(path))
            .collect();
        if let Some(path) = lost.first() {
            return Ok(needs_you(
                &page,
                format!(
                    "The lines this page relies on in {path} can no longer be found in the \
                     file, so no model can tell what they became. The user looks at it in \
                     Wenlan."
                ),
            ));
        }
        return Err(not_waiting());
    }
    let code_checks = asks
        .iter()
        .enumerate()
        .map(|(i, ask)| SteepCodeCheck {
            n: u32::try_from(i + 1).unwrap_or(u32::MAX),
            path: ask.row.reference.path.clone(),
            prompt: ask.prompt.clone(),
        })
        .collect();
    let snaps = asks
        .iter()
        .map(|ask| CodeSnap {
            locator: CodeBasisLocator::from(&ask.row.reference),
            anchor_json: ask.row.anchor_json.clone(),
            key: ask.key.clone(),
            code_digest: ask.code_digest.clone(),
            deleted: false,
        })
        .collect();
    let (token, held_until) = hold(
        db,
        &page.id,
        holder,
        Snapshot {
            fence,
            version: page.version,
            stale_reason: STEEP_REASON_CODE_CHECK.to_string(),
            sources: Vec::new(),
            attached_links: Vec::new(),
            scope: scope.clone(),
            page_stale_reason: page.stale_reason.clone(),
            open: Vec::new(),
            beside: Vec::new(),
            code: snaps,
            source_check: None,
            bases: Vec::new(),
        },
    )?;
    Ok(SteepClaim {
        page_id: page.id.clone(),
        title: page.title.clone(),
        plan: STEEP_PLAN_JUDGE,
        token: Some(token),
        held_until: Some(held_until),
        version: page.version,
        stale_reason: STEEP_REASON_CODE_CHECK.to_string(),
        current_content: page.content,
        sources: Vec::new(),
        code: Vec::new(),
        judge_instructions: Some(instructions.to_string()),
        code_checks,
        bases: Vec::new(),
        note: "Code this page relies on changed. Put each check to a small model: \
               judge_instructions as the system prompt, the check's prompt as the user \
               message. Pass each reply back unchanged with action judge, as answers \
               [{n, answer}]. Do not rewrite the page."
            .into(),
    })
}

/// Claim a note whose new sentences nobody has checked against their source:
/// the caller's small model answers one question per sentence.
async fn claim_source_check(
    db: &MemoryDB,
    page: crate::pages::Page,
    fence: PageFence,
    scope: &ReadScope,
) -> Result<Option<SteepClaim>, SteepError> {
    let Some((asked, questions)) = crate::source_check::claim(db, &page.id).await? else {
        return Ok(None);
    };
    if questions.is_empty() {
        // Every waiting source is gone or out of reach: nothing to ask.
        crate::source_check::land(db, &page.id, &asked, &[], "").await?;
        return Ok(None);
    }
    let (token, held_until) = hold(
        db,
        &page.id,
        SteepHolder::OnDemand,
        Snapshot {
            fence,
            version: page.version,
            stale_reason: STEEP_REASON_SOURCE_CHECK.to_string(),
            sources: Vec::new(),
            attached_links: Vec::new(),
            scope: scope.clone(),
            page_stale_reason: page.stale_reason.clone(),
            open: Vec::new(),
            beside: Vec::new(),
            code: Vec::new(),
            source_check: Some(asked),
            bases: Vec::new(),
        },
    )?;
    let code_checks = (1..)
        .zip(questions)
        .map(|(n, prompt)| SteepCodeCheck {
            n,
            path: String::new(),
            prompt,
        })
        .collect();
    Ok(Some(SteepClaim {
        page_id: page.id,
        title: page.title,
        plan: STEEP_PLAN_JUDGE,
        token: Some(token),
        held_until: Some(held_until),
        version: page.version,
        stale_reason: STEEP_REASON_SOURCE_CHECK.to_string(),
        // The questions carry all the text they need.
        current_content: String::new(),
        sources: Vec::new(),
        code: Vec::new(),
        judge_instructions: Some(crate::source_check::SYSTEM_PROMPT.to_string()),
        code_checks,
        bases: Vec::new(),
        note: format!(
            "Nobody has checked this page's new sentences against their sources yet. Put each \
             check to a small model, one at a time: judge_instructions as the system prompt, the \
             check's prompt as the user message. Where a reply after the first 3 (test questions) \
             says backed false, read that check's prompt yourself and answer the second question \
             below. Pass every reply back unchanged with action judge, as answers [{{n, answer}}], \
             your second answer as one more entry with the same n. Without it that sentence stays \
             \"not checked yet\". Do not rewrite the page. A long page is listed again with the \
             rest of its sentences.\n\nSecond question: {}",
            crate::source_check::SECOND_PROMPT
        ),
    }))
}

/// A recorded commit, handed back for the same token.
fn replayed(stored: &str) -> Result<SteepCommit, WenlanError> {
    let result: WriteResult = serde_json::from_str(stored)?;
    let outcome = if result.gated {
        "review_card"
    } else if result.wrote {
        "written"
    } else if result.acknowledged {
        "unchanged"
    } else {
        "still_accurate"
    };
    Ok(SteepCommit {
        page_id: result.id,
        outcome,
        revision_card_id: result.revision_card_id,
        citations: None,
        judged: None,
        replayed: true,
        edits_not_applied: result.edits_not_applied,
        version: result.version,
    })
}

const CHANGED: &str = "the page, its sources or its sharing changed since you claimed it, so \
                       nothing was written; claim it again and work from the new snapshot";

/// The code bases a `code_changed` claim is about, while each still is what
/// the claim saw: the same stored anchor, still `pending`, still judged
/// `stale` under the same key, and the file still reading as shown.
async fn code_unmoved(
    db: &MemoryDB,
    page_id: &str,
    snapshot: &Snapshot,
) -> Result<Option<Vec<crate::db::CodeBasisRow>>, WenlanError> {
    let mut rows = Vec::with_capacity(snapshot.code.len());
    for snap in &snapshot.code {
        let Some(row) = db.get_code_basis_row(page_id, &snap.locator).await? else {
            return Ok(None);
        };
        if snap.deleted {
            let still_gone = row.reference.state == crate::code_basis::CODE_BASIS_STATE_UNAVAILABLE
                && row.reference.reason.as_deref() == Some(crate::code_basis_follow::FILE_DELETED);
            if row.anchor_json != snap.anchor_json || !still_gone {
                return Ok(None);
            }
            rows.push(row);
            continue;
        }
        let still_stale = row.reference.state == crate::code_basis::CODE_BASIS_STATE_PENDING
            && row.recheck.digest.as_deref() == Some(snap.key.as_str())
            && row.recheck.verdict.as_deref() == Some(crate::code_basis_recheck::STORED_STALE);
        if row.anchor_json != snap.anchor_json || !still_stale {
            return Ok(None);
        }
        // The file itself, read again: the verdict stays on the row until a
        // later judgement replaces it, so only the lines can say they moved.
        let now = crate::code_basis_recheck::current_code_excerpt(&row).await;
        if now.is_none_or(|(digest, _, _)| digest != snap.code_digest) {
            return Ok(None);
        }
        rows.push(row);
    }
    Ok(Some(rows))
}

/// `confirmed_by` of a code basis settled by a steep rewrite (or a steep run
/// that found the note still agrees with the code).
pub const STEEP_CONFIRMED_BY: &str = "steep";

/// Settle the code bases a `code_changed` claim was about, at the lines the
/// caller was shown, and stop relying on files that were deleted. A row whose
/// lines moved on since is left to be judged again.
async fn confirm_code(
    db: &MemoryDB,
    rows: &[crate::db::CodeBasisRow],
    snapshot: &Snapshot,
) -> Result<usize, WenlanError> {
    let mut confirmed = 0;
    for (row, snap) in rows.iter().zip(&snapshot.code) {
        if snap.deleted {
            if db
                .remove_code_basis(&row.page_id, &CodeBasisLocator::from(&row.reference))
                .await?
            {
                confirmed += 1;
            }
            continue;
        }
        if crate::code_basis_recheck::confirm_code_basis_as_seen(
            db,
            row,
            &snap.code_digest,
            STEEP_CONFIRMED_BY,
        )
        .await?
        {
            confirmed += 1;
        }
    }
    Ok(confirmed)
}

/// Stop relying on the deleted files a `code_changed` claim was about.
async fn forget_deleted(
    db: &MemoryDB,
    rows: &[crate::db::CodeBasisRow],
    snapshot: &Snapshot,
) -> Result<(), WenlanError> {
    for (row, snap) in rows.iter().zip(&snapshot.code) {
        if snap.deleted {
            db.remove_code_basis(&row.page_id, &CodeBasisLocator::from(&row.reference))
                .await?;
        }
    }
    Ok(())
}

/// Land the caller's answers to a `judge` claim, each the way the background
/// recheck lands its own model's: only while the row, the lines and the note
/// are what the question showed.
async fn judge(
    db: &MemoryDB,
    page_id: &str,
    snapshot: &Snapshot,
    answers: &[SteepCodeAnswer],
) -> Result<String, WenlanError> {
    use crate::code_basis_recheck::{
        apply_code_basis_judgement, parse_judgement, prepare_code_basis_ask,
        record_code_basis_no_verdict, Applied,
    };
    let (mut no_impact, mut stale, mut person, mut unusable, mut moved, mut unanswered) =
        (0, 0, 0, 0, 0, 0);
    for (i, snap) in snapshot.code.iter().enumerate() {
        let n = u32::try_from(i + 1).unwrap_or(u32::MAX);
        let Some(answer) = answers.iter().find(|answer| answer.n == n) else {
            unanswered += 1;
            continue;
        };
        let row = db
            .get_code_basis_row(page_id, &snap.locator)
            .await?
            .filter(|row| row.anchor_json == snap.anchor_json);
        let ask = match row {
            Some(row) => prepare_code_basis_ask(db, &row).await?,
            None => None,
        };
        let Some(ask) =
            ask.filter(|ask| ask.key == snap.key && ask.code_digest == snap.code_digest)
        else {
            moved += 1;
            continue;
        };
        let Some(judgement) = parse_judgement(&answer.answer) else {
            record_code_basis_no_verdict(db, &ask).await?;
            unusable += 1;
            continue;
        };
        match apply_code_basis_judgement(db, &ask, &judgement).await? {
            Applied::NoImpact => no_impact += 1,
            Applied::Stale => stale += 1,
            Applied::NeedsHuman => person += 1,
            Applied::Superseded => moved += 1,
        }
    }
    let parts: Vec<String> = [
        (no_impact, "no impact"),
        (stale, "stale"),
        (person, "needs a person"),
        (unusable, "no usable answer"),
        (moved, "changed meanwhile"),
        (unanswered, "unanswered"),
    ]
    .into_iter()
    .filter(|(count, _)| *count > 0)
    .map(|(count, what)| format!("{count} {what}"))
    .collect();
    Ok(if parts.is_empty() {
        "nothing judged".to_string()
    } else {
        parts.join(", ")
    })
}

/// Of the sentences of `body` the page did not have `before`: how many share
/// enough words with the sources they cite, and the ones that do not. One in
/// another script than its sources can share none, and is not counted; one
/// that cites nothing counts only where every sentence `must_cite`.
fn new_sentences_backed(
    before: &str,
    body: &str,
    cites: &[wenlan_types::pages::PageCitation],
    sources: &[crate::citations::NumberedSource],
    must_cite: bool,
) -> (usize, Vec<String>) {
    let bare = |text: &str| quotable(&crate::authorship::bare(text));
    let had: HashSet<String> = crate::authorship::sentence_units(before)
        .iter()
        .map(|unit| bare(&unit.text))
        .collect();
    let units = crate::authorship::sentence_units(body);
    let at = crate::sentences::occurrence_units(body, &units);
    // A line of code can't cite: a source has to have it.
    let prose: HashSet<String> =
        crate::authorship::sentence_units(&crate::authorship::prose_of(body))
            .into_iter()
            .map(|unit| unit.hash)
            .collect();
    let texts: Vec<_> = sources
        .iter()
        .map(|source| crate::db::source_lines::SourceText::new(&source.text))
        .collect();
    let (mut backed, mut not_backed) = (0, Vec::new());
    for (idx, unit) in units.iter().enumerate() {
        if no_claim(&unit.text)
            || (!prose.contains(&unit.hash) && texts.iter().any(|text| text.says(&unit.text)))
        {
            continue;
        }
        let cited: Vec<_> = cites
            .iter()
            .filter(|cite| at.get(cite.occurrence as usize - 1) == Some(&Some(idx)))
            .collect();
        let text = bare(&unit.text);
        let counts = if cited.is_empty() {
            must_cite
        } else {
            cited.iter().any(|cite| {
                let source = sources.iter().find(|source| source.index == cite.marker);
                source.is_some_and(|source| same_script(&source.text, &text))
            })
        };
        if had.contains(&text) || !counts {
            continue;
        }
        if cited.iter().any(|cite| cite.status == "verified") {
            backed += 1;
        } else {
            not_backed.push(unit.text.clone());
        }
    }
    (backed, not_backed)
}

/// The sentences of `body` that keep an amount, a date or a version the
/// rewrite took out of another sentence about the same thing, each with it.
/// `said` names what went for another reason than being wrong.
fn values_left(before: &str, body: &str, said: &[SteepLeftOut]) -> Vec<(String, String)> {
    let bare = |text: &str| quotable(&crate::authorship::bare(text));
    let values = |text: &str| -> HashSet<String> {
        text.split_whitespace()
            .map(|word| word.trim_matches(|c: char| ".,;:!?()\"'".contains(c)))
            .filter(|word| word.chars().count() > 1 && word.contains(|c: char| c.is_ascii_digit()))
            .map(str::to_string)
            .collect()
    };
    let sentences = |text: &str| -> Vec<String> {
        let units = crate::authorship::sentence_units(text);
        units.iter().map(|unit| bare(&unit.text)).collect()
    };
    let (old, new) = (sentences(before), sentences(body));
    let went_otherwise = |sentence: &String| {
        let mut said = said.iter().filter(|one| one.why != "no_longer_true");
        said.any(|one| bare(&one.sentence) == *sentence)
    };
    let mut left = Vec::new();
    for changed in old
        .iter()
        .filter(|s| !new.contains(s) && !went_otherwise(s))
    {
        let about = crate::chat_check::tokens(changed);
        for value in values(changed) {
            let count = |all: &[String]| all.iter().filter(|s| values(s).contains(&value)).count();
            if count(&new) >= count(&old) {
                continue;
            }
            let mut same = crate::chat_check::tokens(&value);
            same.insert(value.clone());
            left.extend(
                new.iter()
                    .filter(|s| old.contains(s) && values(s).contains(&value))
                    .filter(|s| {
                        let shared = crate::chat_check::tokens(s);
                        shared.intersection(&about).any(|word| !same.contains(word))
                    })
                    .map(|s| (value.clone(), s.clone())),
            );
        }
    }
    left.sort();
    left.dedup();
    left
}

/// Sentences as a list in a note or a refusal.
fn shown(sentences: &[String]) -> String {
    let line = |sentence: &String| {
        // The numbers may be another claim's: a removed source shifts them.
        format!("\n- {}", automatic::drop_markers(sentence))
    };
    sentences.iter().map(line).collect()
}

/// Text as a quote is compared: no markers, marks or line breaks, one case.
fn quotable(text: &str) -> String {
    let plain = crate::citations::strip_markers(text)
        .replace(['*', '`', '_'], "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    plain.replace(" .", ".").replace(" ,", ",")
}

/// The words `said` quotes, when they are enough to show anything: "$12",
/// "週五" and "by card" are, "the" is not.
fn quote_of(said: &SteepLeftOut) -> Option<String> {
    let quote = quotable(said.quote.as_deref().unwrap_or_default());
    let short_but_clear = crate::retrieval::integrity::cjk_count(&quote) >= 2
        || quote.contains(|c: char| c.is_ascii_digit());
    (short_but_clear || quote.split(' ').count() >= 2).then_some(quote)
}

/// What is wrong with a sentence called no longer true: a source has to say
/// otherwise, in words that are really there, and none that is as new may
/// still say the sentence. `changed` tells when each source last did.
fn not_shown_untrue(
    sentence: &str,
    said: &SteepLeftOut,
    snapshot: &Snapshot,
    bases: &[String],
    changed: &std::collections::HashMap<String, i64>,
) -> Option<&'static str> {
    const NOT_QUOTED: &str =
        "quote the source's own words, two or more, that say otherwise, or keep it";
    let Some(quote) = quote_of(said) else {
        return Some(NOT_QUOTED);
    };
    let bare = |text: &str| quotable(&crate::authorship::bare(text));
    let sentence = bare(sentence);
    let still_says = |text: &str| {
        crate::authorship::sentence_units(text)
            .iter()
            .any(|unit| bare(&unit.text) == sentence)
    };
    // The words of the sentence itself show nothing against it.
    let says_otherwise = |text: &str| {
        quotable(text).contains(&quote)
            && (!sentence.contains(&quote)
                || crate::authorship::sentence_units(text).iter().any(|unit| {
                    let unit = bare(&unit.text);
                    unit != sentence && unit.contains(&quote)
                }))
    };
    // Beside a source that still says the sentence, only words about the same
    // thing show anything: "by card" says nothing against a fee.
    let words = crate::chat_check::tokens(&sentence);
    let answers_it = |text: &str| {
        crate::authorship::sentence_units(text).iter().any(|unit| {
            let unit = bare(&unit.text);
            unit != sentence
                && unit.contains(&quote)
                && !crate::chat_check::tokens(&unit).is_disjoint(&words)
        })
    };
    let newest = |says: &dyn Fn(&str) -> bool| {
        let told = snapshot.sources.iter().filter(|(_, text)| {
            // Wenlan's own note under a long one is not what the source says.
            says(text.split(SOURCE_GOES_ON).next().unwrap_or(text))
        });
        told.map(|(id, _)| changed.get(id).copied().unwrap_or(i64::MAX))
            .max()
    };
    let still_said = newest(&still_says).is_some();
    let against = |text: &str| says_otherwise(text) && (!still_said || answers_it(text));
    if bases.iter().any(|text| against(text)) {
        return None;
    }
    let Some(otherwise) = newest(&against) else {
        return Some(NOT_QUOTED);
    };
    // One source may tell both what was so and what is so now.
    let still = newest(&|text| still_says(text) && !against(text));
    still
        .is_some_and(|still| still >= otherwise)
        .then_some("a source as new as that one still says it")
}

/// The same for one said elsewhere: the page, or one it relies on, has to say
/// it, and not only where the page said it already. What stood twice before an
/// update still does.
fn not_shown_elsewhere(
    said: &SteepLeftOut,
    before: &str,
    body: &str,
    bases: &[String],
) -> Option<&'static str> {
    let Some(quote) = quote_of(said) else {
        return Some("quote the sentence that says it, or keep it");
    };
    let has = |text: &str| quotable(text).contains(&quote);
    if bases.iter().any(|text| has(text)) {
        return None;
    }
    let had: HashSet<String> = crate::authorship::sentence_units(before)
        .iter()
        .map(|unit| quotable(&crate::authorship::bare(&unit.text)))
        .collect();
    let new = crate::authorship::sentence_units(body).iter().any(|unit| {
        has(&unit.text) && !had.contains(&quotable(&crate::authorship::bare(&unit.text)))
    });
    if new {
        None
    } else if has(body) {
        Some("the page said both before this update, so both stay")
    } else {
        Some("quote the sentence that says it, or keep it")
    }
}

/// The sentences a rewrite takes off the page without saying why (UX-ASK-8):
/// an update changes what the news is about, and what it does not mention
/// stays. A sentence is still there when the new text has it anywhere, as it
/// was or touched up. For each other one the AI tool gives a reason, which is
/// returned too and kept with the version.
///
/// Not counted: a heading, a diagram or code, a sentence of the person's,
/// which stays anyway, and, when a source is gone, one that cites only what is
/// gone. A page written again for its code may lose what the code no longer
/// has, a page made from files alone follows them whole, and what becomes of a
/// locked one is a card the person reads.
async fn sentences_left_out(
    db: &MemoryDB,
    page: &crate::pages::Page,
    body: &str,
    snapshot: &Snapshot,
    said: &[SteepLeftOut],
) -> Result<(Vec<String>, Vec<SteepLeftOut>), WenlanError> {
    let (mut silent, mut explained) = (Vec::new(), Vec::new());
    if page.review_required
        || is_code_work(&snapshot.stale_reason)
        || crate::page_catch_up::only_files(db, page).await?
    {
        return Ok((silent, explained));
    }
    // A reason that is none counts as not given.
    let said: Vec<(&str, &SteepLeftOut)> = said
        .iter()
        .filter(|one| STEEP_LEFT_OUT_REASONS.contains(&one.why.as_str()))
        .map(|one| (one.sentence.as_str(), one))
        .collect();
    let quoted: Vec<&str> = said.iter().map(|(sentence, _)| *sentence).collect();
    let left_out = crate::authorship::left_out(&page.content, body, &quoted);
    if left_out.is_empty() {
        return Ok((silent, explained));
    }
    let sentences = crate::sentences::page_sentences(db, &page.id).await?;
    let source_gone = snapshot.stale_reason == "source_removed";
    let cut = cut_from_sources(
        db,
        page,
        &snapshot.sources,
        &snapshot.attached_links,
        source_gone,
    )
    .await?;
    let norm = crate::authorship::normalize_sentence;
    let reasons = crate::authorship::reasons_for(&left_out, &said, &page.content);
    let bases: Vec<String> = db
        .list_basis_context(&page.id)
        .await?
        .into_iter()
        .map(|base| base.content)
        .collect();
    let mut changed = std::collections::HashMap::new();
    for (id, _) in &snapshot.sources {
        if let Some(memory) = db.get_memory_detail(id).await? {
            changed.insert(id.clone(), memory.last_modified);
        }
    }
    for (text, why) in left_out.into_iter().zip(reasons) {
        let known = sentences
            .sentences
            .iter()
            .find(|sentence| norm(&sentence.text) == norm(&text));
        if known.is_some_and(|sentence| sentence.protected) {
            continue;
        }
        // Wenlan's own sweep of deleted sources clears the page's citations
        // with them; then nothing says what rested on the source, and the
        // tool does.
        let cited = known.is_some_and(|sentence| {
            let mut cites = sentence.citations.iter();
            cites.any(|cite| !cite.locator.is_empty())
        });
        let cited_only_what_is_gone = known.is_some_and(|sentence| {
            rests_on_gone(sentence, &snapshot.sources, &snapshot.attached_links)
        });
        if let Some(said) = why {
            let missing = match said.why.as_str() {
                "source_gone" => (!(cited_only_what_is_gone
                    || (source_gone && !cited)
                    || cut
                        .gone
                        .iter()
                        .chain(&cut.unsure)
                        .any(|gone| norm(gone) == norm(&text))))
                .then_some("its source is still there"),
                "no_longer_true" => not_shown_untrue(&text, said, snapshot, &bases, &changed),
                _ => not_shown_elsewhere(said, &page.content, body, &bases),
            };
            let missing = missing.or_else(|| {
                (said.why == "source_gone"
                    && cut
                        .supported
                        .iter()
                        .any(|supported| norm(supported) == norm(&text)))
                .then_some("another source still supports it")
            });
            match missing {
                Some(missing) => silent.push(format!("{text}\n  Not accepted: {missing}.")),
                None => explained.push(SteepLeftOut {
                    sentence: text,
                    ..said.clone()
                }),
            }
            continue;
        }
        if source_gone
            && cited_only_what_is_gone
            && !cut
                .supported
                .iter()
                .any(|supported| norm(supported) == norm(&text))
        {
            explained.push(SteepLeftOut {
                sentence: text,
                why: "source_gone".to_string(),
                quote: None,
            });
        } else {
            silent.push(text);
        }
    }
    Ok((silent, explained))
}

/// [`commit_saying`] for a commit that takes no sentence off the page.
#[allow(clippy::too_many_arguments)]
pub async fn commit(
    db: &MemoryDB,
    token: &str,
    action: &str,
    content: Option<&str>,
    answers: &[SteepCodeAnswer],
    knowledge_path: Option<&std::path::Path>,
    agent: Option<&str>,
) -> Result<SteepCommit, SteepError> {
    commit_saying(
        db,
        token,
        action,
        content,
        answers,
        &[],
        knowledge_path,
        agent,
    )
    .await
}

/// Settle a claimed note: write the rewrite, stage it as a revision card,
/// record that the note still holds, land judgements about its changed code,
/// or give it back. `agent` is the tool committing, named on the page's
/// history and on a revision card; `left_out` says why sentences go.
#[allow(clippy::too_many_arguments)]
pub async fn commit_saying(
    db: &MemoryDB,
    token: &str,
    action: &str,
    content: Option<&str>,
    answers: &[SteepCodeAnswer],
    left_out: &[SteepLeftOut],
    knowledge_path: Option<&std::path::Path>,
    agent: Option<&str>,
) -> Result<SteepCommit, SteepError> {
    if let Some(stored) = db
        .get_operation_receipt(STEEP_RECEIPT_CALLER, token)
        .await?
    {
        return Ok(replayed(&stored.response)?);
    }
    let lease = db.steep_leases().find(token).ok_or(SteepError::TokenGone)?;
    let page_id = lease.page_id.clone();
    let Some(snapshot) = lease.snapshot.clone() else {
        // Automatic holds have no token anyone outside this process sees.
        return Err(SteepError::TokenGone);
    };
    let release = || db.steep_leases().release(&page_id, token);

    match action {
        STEEP_ACTION_RELEASE => {
            release();
            return Ok(SteepCommit {
                page_id,
                outcome: "released",
                revision_card_id: None,
                citations: None,
                judged: None,
                replayed: false,
                edits_not_applied: Vec::new(),
                version: None,
            });
        }
        STEEP_ACTION_REWRITE | STEEP_ACTION_STILL_ACCURATE | STEEP_ACTION_JUDGE => {}
        other => {
            return Err(SteepError::Invalid(format!(
                "unknown action '{other}'; use rewrite, still_accurate, judge or release"
            )))
        }
    }
    let judging = is_judging(&snapshot.stale_reason);
    if judging != (action == STEEP_ACTION_JUDGE) {
        return Err(SteepError::Invalid(if judging {
            "this claim asks for judgements: pass the answers with action judge".into()
        } else {
            "judge is only for a claim whose plan is judge".into()
        }));
    }

    // Nothing may have moved since the claim: the same row, version, source
    // revision and source text, and the note still waiting.
    let fence = db.try_get_page_fence(&page_id).await?;
    let page = db.get_page(&page_id).await?;
    let unmoved = match (&fence, &page) {
        (Some(fence), Some(page)) => {
            *fence == snapshot.fence
                && page.version == snapshot.version
                && page.stale_reason == snapshot.page_stale_reason
        }
        _ => false,
    };
    if !unmoved {
        release();
        return Err(SteepError::Changed(CHANGED.into()));
    }
    // Moved out of the claimer's Space: the same not found as a page that
    // was never there. A rewrite re-checks this inside its own write.
    if !page
        .as_ref()
        .is_some_and(|page| snapshot.scope.matches(page.space.as_deref()))
    {
        release();
        return Err(SteepError::NotFound);
    }
    let ids: Vec<String> = snapshot.sources.iter().map(|(id, _)| id.clone()).collect();
    let current_ids;
    let check_ids = if action == STEEP_ACTION_REWRITE {
        let active = typed_links(db.get_page_evidence(&page_id).await?);
        if active != snapshot.attached_links {
            release();
            return Err(SteepError::Changed(CHANGED.into()));
        }
        if active.is_empty() {
            &page
                .as_ref()
                .expect("page was checked above")
                .source_memory_ids
        } else {
            current_ids = active.into_iter().map(|(id, _)| id).collect::<Vec<_>>();
            &current_ids
        }
    } else {
        &ids
    };
    let mut check_ids = check_ids.clone();
    for id in &snapshot.beside {
        if !check_ids.contains(id) {
            check_ids.push(id.clone());
        }
    }
    if surviving_sources(db, &check_ids).await? != snapshot.sources {
        release();
        return Err(SteepError::Changed(CHANGED.into()));
    }
    // The pages the note relies on are still the ones, at the versions, the
    // claim showed. Code claims do not read them.
    if !is_code_work(&snapshot.stale_reason)
        && !judging
        && current_bases(db, &page_id).await? != snapshot.bases
    {
        release();
        return Err(SteepError::Changed(CHANGED.into()));
    }
    // Nor was the page shared since, with people who may not read them.
    let outside =
        SourcesOutside::read(db, page.as_ref().expect("page was checked above"), &ids).await?;
    if action == STEEP_ACTION_REWRITE {
        let page = page.as_ref().expect("page was checked above");
        let may_read = outside.allowed
            && (snapshot.bases.is_empty()
                || may_read_bases(page, &db.list_basis_context(&page_id).await?).await);
        if !may_read {
            release();
            return Err(SteepError::Changed(CHANGED.into()));
        }
    }
    let basis_work = snapshot.stale_reason == STEEP_REASON_BASIS_CHANGED;

    if judging {
        let judged = match &snapshot.source_check {
            Some(asked) => {
                let said: Vec<Vec<&str>> = (1..=asked.questions())
                    .map(|n| {
                        let given = answers.iter().filter(|answer| answer.n as usize == n);
                        given.map(|answer| answer.answer.as_str()).collect()
                    })
                    .collect();
                let by = agent.unwrap_or(STEEP_CONFIRMED_BY);
                crate::source_check::land(db, &page_id, asked, &said, by).await
            }
            None => judge(db, &page_id, &snapshot, answers).await,
        };
        release();
        if let Err(WenlanError::Conflict(_)) = judged {
            return Err(SteepError::Changed(CHANGED.into()));
        }
        return Ok(SteepCommit {
            page_id,
            outcome: "judged",
            revision_card_id: None,
            citations: None,
            judged: Some(judged?),
            replayed: false,
            edits_not_applied: Vec::new(),
            version: None,
        });
    }
    let code_rows = if is_code_work(&snapshot.stale_reason) {
        match code_unmoved(db, &page_id, &snapshot).await? {
            Some(rows) => rows,
            None => {
                release();
                return Err(SteepError::Changed(CHANGED.into()));
            }
        }
    } else {
        Vec::new()
    };

    if action == STEEP_ACTION_STILL_ACCURATE {
        let page = page.as_ref().expect("page was checked above");
        if page.citations.iter().any(|citation| citation.disproven) {
            let cut =
                cut_from_sources(db, page, &snapshot.sources, &snapshot.attached_links, false)
                    .await?;
            for (sentence, supported) in &cut.marked {
                if *supported {
                    let numbers = sentence
                        .citations
                        .iter()
                        .filter(|c| c.disproven)
                        .map(|c| format!("[{}]", c.marker))
                        .collect::<Vec<_>>()
                        .join(", ");
                    return Err(SteepError::Invalid(format!(
                        "not still accurate: another source still supports {}. Drop {numbers}; the sentence's words can stay.", sentence.text
                    )));
                }
            }
            return Err(SteepError::Invalid("not still accurate: a citation lost its source; rewrite the page or check it again".into()));
        }
    }
    if action == STEEP_ACTION_STILL_ACCURATE && !code_rows.is_empty() {
        // The main model read the changed code and finds the note still
        // agrees with it: the code bases are settled at the lines it read.
        let confirmed = confirm_code(db, &code_rows, &snapshot).await;
        release();
        if confirmed? == 0 {
            return Err(SteepError::Changed(CHANGED.into()));
        }
        return Ok(SteepCommit {
            page_id,
            outcome: "still_accurate",
            revision_card_id: None,
            citations: None,
            judged: None,
            replayed: false,
            edits_not_applied: Vec::new(),
            version: None,
        });
    }
    if action == STEEP_ACTION_STILL_ACCURATE && basis_work {
        // The note still agrees with the pages it relies on as they read now:
        // it is confirmed against them, and nothing about it is rewritten.
        let space_guard = (snapshot.scope != ReadScope::Global).then(|| snapshot.scope.clone());
        let confirmed = db
            .mark_page_bases(
                &page_id,
                snapshot.version,
                &snapshot.bases,
                &[],
                agent.unwrap_or(STEEP_CONFIRMED_BY),
                space_guard.as_ref(),
            )
            .await;
        release();
        match confirmed {
            Ok(()) => {}
            Err(crate::db::BasisError::Db(error)) => return Err(error.into()),
            Err(_) => return Err(SteepError::Changed(CHANGED.into())),
        }
        return Ok(SteepCommit {
            page_id,
            outcome: "still_accurate",
            revision_card_id: None,
            citations: None,
            judged: None,
            replayed: false,
            edits_not_applied: Vec::new(),
            version: None,
        });
    }
    if action == STEEP_ACTION_STILL_ACCURATE {
        if snapshot.stale_reason != "source_updated" {
            return Err(SteepError::Invalid(
                "a source of this page was removed, so it must be rewritten without it; \
                 still_accurate is only for a page whose sources changed"
                    .into(),
            ));
        }
        let page = page.as_ref().expect("page was checked above");
        let links = &snapshot.attached_links;
        let cut = cut_from_sources(db, page, &snapshot.sources, links, false).await?;
        let cut = cut.gone;
        if !cut.is_empty() {
            return Err(SteepError::Invalid(format!(
                "not still accurate: no source of the page says all of this any \
                 more:{}\nRewrite the page. {CUT_SENTENCE}",
                shown(&cut)
            )));
        }
        let response = serde_json::to_string(&WriteResult {
            id: page_id.clone(),
            attached_to: None,
            warnings: Vec::new(),
            wrote: false,
            revision_card_id: None,
            gated: false,
            acknowledged: false,
            outcome: WriteOutcome::Unchanged,
            basis_confirm: None,
            sentence_proposals: Vec::new(),
            edits_not_applied: Vec::new(),
            version: None,
        })
        .map_err(WenlanError::from)?;
        let acknowledged = db
            .acknowledge_page_compile_at_fence(
                &page_id,
                snapshot.version,
                &snapshot.fence,
                Some(crate::db::OperationReceipt {
                    caller_id: STEEP_RECEIPT_CALLER,
                    operation_id: token,
                    request_digest: STEEP_ACTION_STILL_ACCURATE,
                    response: &response,
                }),
            )
            .await?;
        release();
        if !acknowledged {
            return Err(SteepError::Changed(CHANGED.into()));
        }
        nothing_open(db, &page_id, &snapshot).await;
        return Ok(SteepCommit {
            page_id,
            outcome: "still_accurate",
            revision_card_id: None,
            citations: None,
            judged: None,
            replayed: false,
            edits_not_applied: Vec::new(),
            version: None,
        });
    }

    let content = content.map(str::trim).unwrap_or_default();
    if content.is_empty() {
        return Err(SteepError::Invalid(
            "a rewrite needs content: the new body of the page".into(),
        ));
    }
    crate::export::provenance::validate_canonical_page_content(content)?;

    // The daemon, not the caller, turns `[n]` into evidence: it numbers the
    // sources, strips markers that point nowhere, and checks each cited
    // sentence against the source text. Same gate as the automatic run.
    let mut retained_ids = ids;
    for (id, _) in &snapshot.attached_links {
        if !retained_ids.contains(id) {
            retained_ids.push(id.clone());
        }
    }
    let kinds = db.resolve_source_kinds(&retained_ids).await?;
    if snapshot
        .attached_links
        .iter()
        .any(|(id, kind)| kinds.get(id) != Some(kind))
    {
        release();
        return Err(SteepError::Invalid(
            "A linked source changed type. Check the page's sources before refreshing.".into(),
        ));
    }
    let numbered: Vec<crate::citations::NumberedSource> = snapshot
        .sources
        .iter()
        .enumerate()
        .map(|(i, (id, text))| crate::citations::NumberedSource {
            index: u32::try_from(i + 1).unwrap_or(u32::MAX),
            source_kind: kinds
                .get(id)
                .cloned()
                .unwrap_or_else(|| "memory".to_string()),
            locator: id.clone(),
            text: text.clone(),
        })
        .collect();
    let (body, cites, stats) = crate::citations::process_citation_output(content, &numbered);
    // A marker that names no source would leave its sentence on the page with
    // nothing behind it, so the caller fixes it instead.
    if stats.stripped > 0 {
        return Err(SteepError::CitationGate(format!(
            "the rewrite was not saved: {} citation(s) name a source number that is not \
             in this claim ({}). Use only the numbers [1] to [{}] from the claim, or drop \
             the sentence; then commit again with the same token",
            stats.stripped,
            stats.summary(),
            numbered.len()
        )));
    }
    // A sentence corrected for the code carries no [n], so a rewrite for code
    // need not cite at all: only the markers it does carry must match their
    // source. A rewrite from sources must cite.
    // A sentence taken from a page the note relies on carries no [n] either.
    // Sentences the page already had, and must keep word for word, never count
    // against the rewrite.
    let (must_cite, too_few) = if code_rows.is_empty() && snapshot.bases.is_empty() {
        (true, stats.insufficient_support())
    } else {
        (false, stats.unverified > stats.verified)
    };
    let before = page.as_ref().map_or("", |page| page.content.as_str());
    let (backed, not_backed) = new_sentences_backed(before, &body, &cites, &numbered, must_cite);
    if too_few && must_cite && !stats.cited_any() {
        return Err(SteepError::CitationGate(
            "the rewrite was not saved: it cites nothing. Cite each claim with the number of \
             the source that says it, like [1]; then commit again with the same token"
                .into(),
        ));
    }
    if too_few && not_backed.len() > backed {
        return Err(SteepError::CitationGate(format!(
            "the rewrite was not saved: too few of the sentences you wrote match their source \
             ({} of {}). Cite each with the number of the source that says it, like [1], in \
             words close to it, and leave the sentences the page already had as they are; then \
             commit again with the same token. These do not match:{}",
            backed,
            backed + not_backed.len(),
            shown(&not_backed)
        )));
    }
    let (silent, left_out) = match &page {
        Some(page) => sentences_left_out(db, page, &body, &snapshot, left_out).await?,
        None => Default::default(),
    };
    if !silent.is_empty() {
        return Err(SteepError::Invalid(format!(
            "the rewrite was not saved: {} sentence(s) of the page are gone and you did not say \
             why, or what you said is not so. Put each back word for word, citing this claim's \
             numbers, or list it in left_out with why: {}, and for the first three a quote: the \
             source's words that say otherwise, or the page's sentence that says it. Then commit \
             once more with the same token, and release the page if that is refused too:{}",
            silent.len(),
            STEEP_LEFT_OUT_REASONS.join(", "),
            shown(&silent)
        )));
    }
    if let Some(page) = &page {
        let left = values_left(&page.content, &body, &left_out);
        if !left.is_empty() && db.steep_leases().ask_once(token) {
            let lines: String = left
                .iter()
                .map(|(value, sentence)| format!("\n- {value}: {sentence}"))
                .collect();
            return Err(SteepError::Invalid(format!(
                "the rewrite is not saved yet: it changed a value in one sentence and the page \
                 still has it in another:{lines}\nIf that is the same thing, change it there \
                 too. If it is right as it is, commit the same again with the same token"
            )));
        }
    }
    if let Some(page) = page
        .as_ref()
        .filter(|_| code_rows.is_empty() && !basis_work)
    {
        let bare = |text: &str| quotable(&crate::authorship::bare(text));
        let after: std::collections::HashSet<String> = crate::authorship::sentence_units(&body)
            .iter()
            .map(|unit| bare(&unit.text))
            .collect();
        let removed = snapshot.stale_reason == "source_removed";
        let links = &snapshot.attached_links;
        let cut = cut_from_sources(db, page, &snapshot.sources, links, removed).await?;
        let units = crate::authorship::sentence_units(&body);
        let owners = crate::sentences::occurrence_units(&body, &units);
        for (sentence, supported) in &cut.marked {
            let still_cited = cites.iter().any(|cite| {
                sentence
                    .citations
                    .iter()
                    .any(|old| old.disproven && old.locator == cite.locator)
                    && cite
                        .occurrence
                        .checked_sub(1)
                        .and_then(|i| owners.get(i as usize))
                        .copied()
                        .flatten()
                        .and_then(|i| units.get(i))
                        .is_some_and(|unit| bare(&unit.text) == bare(&sentence.text))
            });
            if still_cited {
                let hint = if *supported {
                    "Another source still supports it; drop the lost number and keep the words."
                } else {
                    "Check the source again or change the sentence."
                };
                return Err(SteepError::Invalid(format!("the rewrite was not saved: {} still cites a source that no longer supports it. {hint}", sentence.text)));
            }
        }
        let mut kept = cut.gone;
        kept.retain(|text| after.contains(&bare(text)));
        if !kept.is_empty() {
            return Err(SteepError::Invalid(format!(
                "the rewrite was not saved: no source of the page says all of this any \
                 more:{}\n{CUT_SENTENCE}",
                shown(&kept)
            )));
        }
    }
    let citations_json = serde_json::to_string(&cites).map_err(WenlanError::from)?;
    let (citations_json, citation_summary) = outside
        .mark(db, &body, citations_json, stats.summary())
        .await?;
    let summary = crate::synthesis::distill::extract_page_summary(&body);

    let locked = (snapshot.scope != ReadScope::Global).then(|| snapshot.scope.clone());
    let space_guard = locked.clone().or(outside.space_guard);
    let result = crate::post_write::steep_update_page_with_bases(
        db,
        &page_id,
        UpdatePageRequest {
            content: body,
            source_memory_ids: retained_ids,
            expected_version: Some(snapshot.version),
            caller_id: Some(STEEP_RECEIPT_CALLER.to_string()),
            operation_id: Some(token.to_string()),
        },
        agent,
        space_guard,
        snapshot.fence.source_revision,
        if basis_work {
            // Brought in line with a changed base: the AI tool's own edit,
            // which waits as a card only on a locked note. The bases it read
            // are confirmed with it.
            Some(false)
        } else {
            // A note rewritten for its code is not stale by its sources, and
            // is a card only when a person edited it.
            (!code_rows.is_empty()).then(|| page.as_ref().is_some_and(owned_for_code))
        },
        knowledge_path,
        // A note that cites no memory (one rewritten only for its code) has
        // no citation counts to show on its revision.
        Some((
            citations_json,
            if stats.cited_any() {
                citation_summary.clone()
            } else {
                String::new()
            },
        )),
        if basis_work {
            snapshot.bases.clone()
        } else {
            Vec::new()
        },
        Some(SteepSources {
            numbered: numbered.len(),
            attached: snapshot.attached_links.clone(),
            beside: snapshot.beside.len(),
        }),
        left_out,
    )
    .await;
    // The page stays claimed, so the tool can put it right.
    if let Err(WenlanError::Validation(why)) = &result {
        let why = why.split(" (").next().unwrap_or(why);
        return Err(SteepError::Invalid(format!(
            "the rewrite was not saved: {why}. Put that right, then commit again with the same \
             token"
        )));
    }
    release();
    let result = match result {
        Ok(result) => result,
        // The page left the claimer's Space between the check above and the
        // write, which refused it in its own transaction.
        Err(WenlanError::NotFound(_)) if locked.is_some() => return Err(SteepError::NotFound),
        Err(WenlanError::NotFound(_)) => return Err(SteepError::Changed(CHANGED.into())),
        Err(error) => return Err(error.into()),
    };
    let outcome = if result.gated {
        // The card already reads without the deleted files, and whatever the
        // user decides about it, those files are not coming back: the note
        // stops relying on them now, so it is not offered again after the card.
        if let Err(error) = forget_deleted(db, &code_rows, &snapshot).await {
            log::warn!("[steep] {page_id} staged; deleted code basis not removed: {error}");
        }
        "review_card"
    } else if result.wrote {
        if let Err(error) = db.update_page_summary(&page_id, summary.as_deref()).await {
            log::warn!("[steep] {page_id} rewritten; summary not updated: {error}");
        }
        // The note now says what the code says: its code bases are settled at
        // the lines the rewrite was made from. A card settles nothing; the
        // note stays off the list until the user decides it.
        if !code_rows.is_empty() {
            if let Err(error) = confirm_code(db, &code_rows, &snapshot).await {
                log::warn!("[steep] {page_id} rewritten; code basis not settled: {error}");
            }
        }
        "written"
    } else if result.outcome == WriteOutcome::Unchanged && result.acknowledged {
        // The same text again: it already reads without the deleted files.
        if let Err(error) = forget_deleted(db, &code_rows, &snapshot).await {
            log::warn!("[steep] {page_id} unchanged; deleted code basis not removed: {error}");
        }
        "unchanged"
    } else {
        return Err(SteepError::Changed(CHANGED.into()));
    };
    if !result.gated {
        nothing_open(db, &page_id, &snapshot).await;
    }
    Ok(SteepCommit {
        page_id,
        outcome,
        revision_card_id: result.revision_card_id,
        citations: stats.cited_any().then_some(citation_summary),
        judged: None,
        replayed: false,
        edits_not_applied: result.edits_not_applied,
        version: result.version,
    })
}

/// The whole page was read against what the sentence check had left open.
async fn nothing_open(db: &MemoryDB, page_id: &str, snapshot: &Snapshot) {
    let read = snapshot.open.iter().cloned().collect();
    if let Err(error) = crate::contradiction_fix::set_open(db, page_id, &[], &read, None).await {
        log::warn!("[steep] {page_id} is done; it is still checked again: {error}");
    }
}

#[path = "steep_automatic.rs"]
mod automatic;
pub(crate) use automatic::{drop_markers, unfence};
pub use automatic::{rewrite_one_code_page, CodeRewriteOutcome};

#[cfg(test)]
#[path = "steep_test.rs"]
mod steep_test;

#[cfg(test)]
#[path = "steep_basis_test.rs"]
mod steep_basis_test;
