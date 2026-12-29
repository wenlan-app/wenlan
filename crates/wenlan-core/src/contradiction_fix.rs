// SPDX-License-Identifier: Apache-2.0
//! Changes only the sentences of a page that something newly settled
//! contradicts, and leaves every other byte as it is.
//!
//! The callers: a night's points against the notes its conversations read
//! (`wenlan-server`'s `things_read_pages`), and the ones below, which the
//! automatic refresh runs, or with that off the person's next Claude Code or
//! Codex conversation (`wenlan-server`'s `sentence_check`), in the order of
//! [`check_next`]:
//!
//! - [`settle_page`]: a page whose sources were replaced, instead of
//!   rewriting it whole.
//! - [`settle_next_replaced_page`]: the next such page, ahead of the ones to
//!   rewrite.
//! - [`settle_next_unfinished_page`]: a page whose whole rewrite the citation
//!   check refused, or that an earlier check could not finish.
//! - `link_next_unnamed_decision`: a decision that may replace an earlier one
//!   without anybody having said so.
//! - [`fix_pages_for_next_decision`]: the pages closest to a decision that
//!   was just settled, whether or not they cite it.
//!
//! A page once checked here is finished here: what the model or the page
//! would not do yet is kept as [`Unfinished`] and tried again later, never
//! handed to the whole rewrite, which would change sentences nothing
//! contradicts.
//!
//! Who wrote the sentence decides how it changes: the AI's own sentence on an
//! unlocked page changes in place, through the same machine write the
//! automatic refresh uses; a sentence the person wrote (or of unknown origin,
//! or imported), and any sentence on a locked page, only gets a proposal the
//! person decides.
//!
//! No sentence is ever deleted here, nor proposed for deletion: a small model
//! that finds nothing to say in its place has usually misjudged it. And a
//! change has to quote the words it corrects and the ones of the point that say
//! otherwise; one that cannot is dropped ([`parse`]).
//!
//! Only a model that tells contradicted sentences apart does any of this
//! ([`LlmProvider::corrects_sentences`]). With another one chosen for pages,
//! what waits stays marked outdated until the person runs Steep in an AI tool.

use std::collections::{BTreeMap, HashSet};

use sha2::{Digest, Sha256};

use crate::db::derived_space::SpaceFacts;
use crate::db::settled_decisions::DecisionCursor;
use crate::db::MemoryDB;
use crate::error::WenlanError;
use crate::llm_provider::{LlmBackend, LlmProvider, LlmRequest};
use crate::pages::Page;
use crate::read_scope::ReadScope;
use wenlan_types::authorship::{PageSentence, SentenceAuthor, SentenceProposeRequest};
use wenlan_types::requests::UpdatePageRequest;
use wenlan_types::steep::CheckedPage;

/// Most sentences of one note shown to the model at a time. Also a cost
/// guard, not a measured number.
const SENTENCES_SHOWN: usize = 120;

/// Most characters of a note shown to a model on this computer at a time: its
/// window holds about 6,000 tokens beside the answer, and a Chinese character
/// can be one. A longer sentence is not shown to it at all.
const ON_DEVICE_CHARS: usize = 3_000;

/// Most characters of points beside them, for the same model.
const ON_DEVICE_POINT_CHARS: usize = 2_000;

/// The name the night's sentence proposals are filed under.
const NIGHT_AGENT: &str = "wenlan";

/// Pages closest to a settled decision that are checked against it, and
/// settled decisions closest to a stuck page that it is checked against. Cost
/// guards, not measured numbers.
const CLOSEST_PAGES: usize = 3;
const CLOSEST_DECISIONS: usize = 8;

/// Where the pass over settled decisions stopped, as a [`DecisionCursor`].
const DECISION_CURSOR_KEY: &str = "contradiction_fix_decision_cursor_v1";

/// Pages that are not finished, by id, as [`Unfinished`].
const UNFINISHED_KEY: &str = "contradiction_fix_unfinished_v1";

/// The sentences each point changed, by page, as [`Changed`].
const CHANGED_KEY: &str = "contradiction_fix_changed_v1";

/// By page, a point's memory and the hash of a sentence it changed there. When
/// that sentence is back, someone undid it, and the point leaves the page alone.
type Changed = BTreeMap<String, Vec<(String, String)>>;

/// Why a page an ordinary refresh must leave alone is still outdated.
pub(crate) const HELD: &str = "some sentences are not checked yet";

/// The same when only a model that may not change it is set up
/// ([`LlmProvider::corrects_sentences`]).
pub const WAITS_FOR_AI_TOOL: &str = "waits_for_ai_tool";

/// The mark of a page that still says what a deleted source said.
pub const SOURCE_REMOVED: &str = "source_removed";

/// What is still to be done on a page.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
struct Unfinished {
    /// The page's source revision when it was last tried.
    revision: i64,
    /// The memories it is still to be checked against, besides its sources
    /// that changed.
    points: Vec<String>,
    /// How often it was tried, and when it is again; without `after` only once
    /// a source changes.
    tries: u32,
    after: Option<i64>,
    /// How far a check got that ran out of model calls part way.
    so_far: Option<SoFar>,
}

/// How far a long page's check got. The background gives each turn one model
/// call, so a page shown in parts takes several turns.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct SoFar {
    /// The page as the check left it; another edit since starts over.
    version: i64,
    /// The points checked against the whole page.
    done: Vec<String>,
    /// The points being checked now, and how many sentences, counted from the
    /// end of the page, they were not checked against yet. Counted from the
    /// end because only sentences before those change meanwhile.
    points: Vec<String>,
    to_check: usize,
    /// Contradicted sentences the page refused to change so far.
    left: usize,
}

/// Tries before a page is left outdated: with the wait doubling from ten
/// minutes, about two days, so a night without a connection loses nothing.
const TRIES: u32 = 8;

type AllUnfinished = BTreeMap<String, Unfinished>;

/// Something settled, as the contradiction check sees it.
#[derive(Debug, Clone)]
pub struct SettledPoint {
    pub memory_id: String,
    pub text: String,
    /// What it said before, when this replaced something.
    pub replaced: Option<String>,
}

/// One sentence a point clearly contradicts, after validation.
struct Contradiction<'a> {
    sentence: &'a PageSentence,
    point: &'a SettledPoint,
    /// The words of the sentence that are now wrong.
    was: String,
    /// The words that take their place, when the replacement changes only those.
    now: Option<String>,
    /// The replacement sentence, never empty; `None` when the model gave nothing to put in its place.
    text: Option<String>,
}

/// What came of checking pages.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct FixReport {
    pub changed: usize,
    pub proposed: usize,
    /// Whole-page revision cards the write path staged instead of landing.
    pub staged: usize,
    /// Contradicted sentences the page refused to change, or that lost a race
    /// with another edit.
    pub left: usize,
    /// What no other try would settle either: a sentence or point too long
    /// for the model.
    pub too_long: usize,
    /// A decision that was found to replace another: its id, the other's, and
    /// their Space.
    pub replaced: Option<(String, String, String)>,
    /// Where to go on, when the model went away part way.
    so_far: Option<SoFar>,
}

impl FixReport {
    /// Whether the page was changed or something was filed for the person.
    pub fn did_something(&self) -> bool {
        self.changed + self.proposed + self.staged > 0
    }
}

/// What is waiting to be checked.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Waiting {
    /// Settled decisions not checked against the pages closest to them.
    pub decisions: usize,
    /// Pages whose own sources were replaced, or that are to be tried again.
    pub pages: usize,
}

/// How much [`check_next`] would check now.
pub async fn waiting(db: &MemoryDB) -> Result<Waiting, WenlanError> {
    let decisions = match decision_cursor(db).await? {
        Some(cursor) => db.count_unchecked_decisions(&cursor).await?,
        None => 0,
    };
    let mut pages: HashSet<String> = HashSet::new();
    for page in db.list_stale_pages("source_updated").await? {
        if only_replaced(db, &page).await? {
            pages.insert(page.id);
        }
    }
    pages.extend(unfinished_pages(db).await?);
    Ok(Waiting {
        decisions: decisions + db.unnamed_decisions().await?.len(),
        pages: pages.len(),
    })
}

tokio::task_local! {
    /// Who hears of each page as soon as it is written: one decision can
    /// change several, and its check may end before the last of them.
    static TELL: Box<dyn Fn(CheckedPage) + Send + Sync>;
}

/// [`check_next`], telling `tell` of every page that changed or got a
/// suggestion as soon as it did.
pub async fn check_next_telling(
    db: &MemoryDB,
    model: &dyn LlmProvider,
    knowledge_path: Option<&std::path::Path>,
    tell: impl Fn(CheckedPage) + Send + Sync + 'static,
) -> Result<Option<FixReport>, WenlanError> {
    TELL.scope(
        Box::new(tell),
        Box::pin(check_next(db, model, knowledge_path)),
    )
    .await
}

/// Check the next thing that waits: whether a decision replaces an earlier one
/// that it reads like, then a settled decision against the pages closest to
/// it, then a page whose sources were replaced, then one that is
/// not finished. `None` when nothing is left.
pub async fn check_next(
    db: &MemoryDB,
    model: &dyn LlmProvider,
    knowledge_path: Option<&std::path::Path>,
) -> Result<Option<FixReport>, WenlanError> {
    // First: one that replaces another is settled, and its pages follow.
    if let Some(report) = Box::pin(link_next_unnamed_decision(db, model)).await? {
        return Ok(Some(report));
    }
    // Finding the closest pages needs the search model. Without it the pages
    // that cite a replaced decision are still brought up to date.
    let closest = match Box::pin(fix_pages_for_next_decision(db, model, knowledge_path)).await {
        Ok(Some(report)) => return Ok(Some(report)),
        Ok(None) => Ok(None),
        Err(error @ WenlanError::Embedding(_)) => Err(error),
        Err(error) => return Err(error),
    };
    if let Some(report) = Box::pin(settle_next_replaced_page(db, model, knowledge_path)).await? {
        return Ok(Some(report));
    }
    match Box::pin(settle_next_unfinished_page(db, model, knowledge_path)).await? {
        Some(report) => Ok(Some(report)),
        None => closest,
    }
}

/// A decision an AI tool saved beside earlier ones that it reads like, without
/// saying that it replaces one: ask whether it does, and link it when the
/// answer quotes what changed. Asked once for each decision.
async fn link_next_unnamed_decision(
    db: &MemoryDB,
    model: &dyn LlmProvider,
) -> Result<Option<FixReport>, WenlanError> {
    // Without the search model nobody knows which earlier ones are close.
    if !model.corrects_sentences() || !db.embedder_ready() {
        return Ok(None);
    }
    let Some(id) = db.unnamed_decisions().await?.into_iter().next() else {
        return Ok(None);
    };
    // The pass over settled ones starts before this one, or would miss it.
    decision_cursor(db).await?;
    let facts = space_facts().await?;
    let mut earlier = Vec::new();
    let mut text = String::new();
    let mut its_space = String::new();
    let mut report = FixReport::default();
    if let Some(saved) = db.get_memory_detail(&id).await? {
        if let (None, Some(space)) = (&saved.supersedes, own_space(&facts, saved.space.clone())) {
            let scope = ReadScope::Space(space.clone());
            its_space = space;
            let near = db
                .earlier_decisions(&id, &saved.content, None, &scope, CLOSEST_DECISIONS)
                .await?;
            for e in MemoryDB::reads_like(&saved.content, near) {
                if db.may_replace_unasked(&id, &e.source_id).await? {
                    earlier.push(e);
                }
            }
            text = saved.content;
        }
    }
    if !earlier.is_empty() {
        // One at most: a second would be forgotten whole, with nobody asked.
        if let Some(replaced) = ask_replaced(&text, &earlier, model).await? {
            let old = &earlier[replaced].source_id;
            if db.replace_with_saved(&id, old).await? {
                report.replaced = Some((id.clone(), old.clone(), its_space));
                let ids = [id.clone(), old.clone()];
                let what = "updated with new reasoning";
                if let Err(error) = db
                    .log_agent_activity(NIGHT_AGENT, "refine", &ids, None, what)
                    .await
                {
                    log::warn!("[contradiction-fix] activity not logged: {error}");
                }
            }
        }
    }
    db.checked_unnamed_decision(&id).await?;
    Ok(Some(report))
}

/// Which of `earlier` the decision takes the place of, by index: the closest,
/// when there are several.
async fn ask_replaced(
    decision: &str,
    earlier: &[wenlan_types::responses::EarlierDecision],
    model: &dyn LlmProvider,
) -> Result<Option<usize>, WenlanError> {
    let mut question = String::from(
        "A new decision was saved. Which of the earlier decisions below does it take the \
         place of: it settles the same question with another answer, so nobody should \
         follow the earlier one any more? Do not list one it adds to, repeats or only \
         shares a subject with. When unsure, list nothing.\n\nFor each, give the number, \
         `was`: the words of the earlier decision that no longer hold, copied exactly, and \
         `now`: the words of the new decision that say otherwise, copied exactly.\n\n\
         Answer with JSON only: {\"replaced\": [{\"decision\": 0, \"was\": \"...\", \
         \"now\": \"...\"}]}. Answer {\"replaced\": []} when it replaces none.\n\n",
    );
    question.push_str(&format!("New decision: {decision}\n\nEarlier decisions:\n"));
    for (i, earlier) in earlier.iter().enumerate() {
        question.push_str(&format!("D{i}: {}\n", earlier.content));
    }
    for again in [false, true] {
        let answer = model
            .generate(LlmRequest {
                system_prompt: Some(
                    "You check whether a new decision replaces earlier ones. Answer with JSON only."
                        .into(),
                ),
                user_prompt: question.clone(),
                max_tokens: 1_000,
                temperature: 0.0,
                label: Some("things_read_page".into()),
                timeout_secs: Some(300),
            })
            .await;
        let answer = match answer {
            Ok(answer) => answer,
            // The background gives a turn one call.
            Err(_) if again => break,
            Err(error) => return Err(WenlanError::Llm(error.to_string())),
        };
        if let Some(found) = parse_replaced(&answer, decision, earlier) {
            return Ok(found.into_iter().min());
        }
    }
    // Asked again and again it would keep every other check from its turn.
    log::warn!("[contradiction-fix] the answer about replaced decisions could not be read");
    Ok(None)
}

/// `None` when the answer cannot be read. One that was not shown, or does not
/// quote what changed, is dropped.
fn parse_replaced(
    answer: &str,
    decision: &str,
    earlier: &[wenlan_types::responses::EarlierDecision],
) -> Option<Vec<usize>> {
    #[derive(serde::Deserialize)]
    struct Item {
        decision: serde_json::Value,
        #[serde(default)]
        was: String,
        #[serde(default)]
        now: String,
    }
    #[derive(serde::Deserialize)]
    struct Answer {
        replaced: Vec<Item>,
    }
    let parsed: Answer = serde_json::from_str(crate::engine::extract_json(answer)?).ok()?;
    let mut found = Vec::new();
    for item in parsed.replaced {
        let Some((at, old)) = numbered(&item.decision).and_then(|at| Some((at, earlier.get(at)?)))
        else {
            continue;
        };
        if quotes(&old.content, &item.was) && quotes(decision, &item.now) && !found.contains(&at) {
            found.push(at);
        }
    }
    Some(found)
}

/// Bring a page up to date sentence by sentence instead of rewriting it
/// whole, and check it against `also`, a decision the caller brings. `None`
/// when there is nothing to check it against, and [`crate::page_catch_up`]
/// decides: its sources changed in another way than by being replaced, or it
/// follows other pages. A page whose rewrite the citation check refused is
/// always one for it, since nothing else would ever update it.
///
/// Also `None` when that check got nowhere and an ordinary refresh is due.
///
/// Once all of it is checked the page counts as up to date, fenced on the
/// sources it was checked against: one that changes meanwhile keeps the page
/// waiting. The caller holds the page (`steep::hold_for_automatic`).
pub async fn settle_page(
    db: &MemoryDB,
    page_id: &str,
    also: &[SettledPoint],
    model: &dyn LlmProvider,
    knowledge_path: Option<&std::path::Path>,
) -> Result<Option<FixReport>, WenlanError> {
    if !model.corrects_sentences() {
        return leave_for_an_ai_tool(db, page_id, model).await;
    }
    settle(db, page_id, also, model, knowledge_path, false).await
}

/// [`settle_page`] for a page whose sources also changed in another way than
/// by being replaced, once what they say that is new was added to it
/// ([`crate::page_catch_up`]).
pub(crate) async fn settle_changed_page(
    db: &MemoryDB,
    page_id: &str,
    model: &dyn LlmProvider,
    knowledge_path: Option<&std::path::Path>,
) -> Result<Option<FixReport>, WenlanError> {
    settle(db, page_id, &[], model, knowledge_path, true).await
}

/// `all_changes` settles the page whatever way its sources changed.
async fn settle(
    db: &MemoryDB,
    page_id: &str,
    also: &[SettledPoint],
    model: &dyn LlmProvider,
    knowledge_path: Option<&std::path::Path>,
    all_changes: bool,
) -> Result<Option<FixReport>, WenlanError> {
    let Some(mut fence) = db.try_get_page_fence(page_id).await? else {
        return Ok(None);
    };
    // Read after the fence, so what is checked is what it guards.
    let Some(page) = db.get_page(page_id).await? else {
        return Ok(None);
    };
    if page.status != "active"
        || crate::truth_adapter::page_write_permit(db, page_id)
            .await?
            .is_none()
    {
        return Ok(None);
    }
    let unfinished = all_unfinished(db)
        .await?
        .remove(page_id)
        .unwrap_or_default();
    let mut points = Vec::new();
    // Whether checking the points brings the page up to date, and whether
    // something else would still be out of date then.
    let mut settles = false;
    let mut stays = false;
    if page.stale_reason.as_deref() == Some("source_updated") {
        let changed = changed_sources(db, &page).await?;
        let news = crate::page_catch_up::news(db, page_id, &changed.to_add).await?;
        let mut blocked = page.refresh_blocked_reason.is_some();
        if blocked && news.next.is_some() && !page.review_required {
            // The background adds that first; checking sentences is not enough.
            db.clear_page_refresh_blocked_reason_at_fence(page_id, page.version, &fence)
                .await?;
            blocked = false;
        }
        let follows = db.page_has_basis(page_id).await?;
        settles = blocked || all_changes || (changed.only_replaced && !follows);
        if settles {
            stays = follows || news.refused || news.next.is_some() || changed.incomplete();
            points = changed.points;
        }
        if blocked {
            for memory in decisions_close_to(db, &page).await? {
                add_point(&mut points, point(db, memory).await?);
            }
        }
    }
    for id in &unfinished.points {
        if let Some(memory) = db.get_memory_detail(id).await? {
            if still_its_to_say(db, &page, &memory).await? {
                add_point(&mut points, point(db, memory).await?);
            }
        }
    }
    for extra in also {
        add_point(&mut points, extra.clone());
    }
    // What it waited for may have been forgotten since: then nothing is left
    // to check.
    let forgotten = settles && !unfinished.points.is_empty();
    if points.is_empty() && !forgotten {
        return Ok(None);
    }
    let ids: Vec<String> = points.iter().map(|p| p.memory_id.clone()).collect();
    let rewrites = !settles && page.stale_reason.as_deref() == Some("source_updated");
    // Kept with the page as read here, so a source that changes during the
    // check starts another.
    let mut revision = fence.source_revision;
    let so_far = unfinished.so_far.clone();
    let checked = check_page(db, &page, &points, so_far, model, knowledge_path).await;
    let report = match checked {
        Ok(report) => report,
        Err(error) if !model.is_available() => return Err(error),
        Err(error) => {
            log::warn!("[contradiction-fix] page {page_id} is tried again later: {error}");
            if settles {
                db.set_page_refresh_blocked_reason(page_id, HELD).await?;
            }
            let again = Unfinished {
                revision,
                points: ids,
                ..unfinished
            };
            try_again(db, page_id, again).await?;
            // The ordinary rewrite it also waits for does not wait for this.
            return Ok((!rewrites).then(FixReport::default));
        }
    };
    // Each write that landed moved the page on by one version and one source
    // revision; any other change since the fence keeps it waiting.
    let landed = i64::try_from(report.changed).unwrap_or(0);
    revision += landed;
    if report.so_far.is_some() {
        // Part of it is checked; the next turn goes on from there.
        if page.stale_reason.is_some() || report.left > 0 {
            still_outdated(db, &page, settles || page.stale_reason.is_none()).await?;
        }
        let rest = Unfinished {
            revision,
            points: ids,
            tries: unfinished.tries,
            after: Some(0),
            so_far: report.so_far.clone(),
        };
        set_unfinished(db, page_id, Some(rest)).await?;
    } else if report.left > 0 {
        // It still says what a decision contradicts, whatever landed. One that
        // waits for its ordinary rewrite still gets that.
        let held = settles || page.stale_reason.is_none();
        still_outdated(db, &page, held).await?;
        let again = Unfinished {
            revision,
            points: ids,
            tries: unfinished.tries,
            ..Unfinished::default()
        };
        try_again(db, page_id, again).await?;
        if rewrites && !report.did_something() {
            return Ok(None);
        }
    } else if settles && (stays || report.too_long > 0) {
        still_outdated(db, &page, true).await?;
        leave(db, page_id, revision, ids).await?;
    } else if settles {
        fence.source_revision = revision;
        let settled = db
            .acknowledge_page_compile_at_fence(page_id, page.version + landed, &fence, None)
            .await?;
        let now = db.get_page(page_id).await?;
        if !settled && now.is_some_and(|now| now.stale_reason.is_some()) {
            // A source changed meanwhile.
            still_outdated(db, &page, true).await?;
            let again = Unfinished {
                revision,
                points: ids,
                ..Unfinished::default()
            };
            try_again(db, page_id, again).await?;
        } else {
            finished(db, page_id).await?;
            // The change wrote the file while the page still counted as
            // outdated, and the file says so.
            if let Some(path) = knowledge_path {
                crate::post_write::project_latest_page(db, page_id, path).await;
            }
        }
    } else {
        if page.stale_reason.is_some() {
            // What it was waiting for is still to come.
            still_outdated(db, &page, false).await?;
        }
        finished(db, page_id).await?;
    }
    Ok(Some(report))
}

/// Have the sentence check take the page up again, although no source changed
/// since it last did.
pub(crate) async fn check_again(db: &MemoryDB, page_id: &str) -> Result<(), WenlanError> {
    if let Some(unfinished) = all_unfinished(db).await?.remove(page_id) {
        let again = Unfinished {
            revision: -1,
            ..unfinished
        };
        set_unfinished(db, page_id, Some(again)).await?;
    }
    Ok(())
}

/// What [`settle_page`] does with a model that may not correct sentences: a
/// page whose sources were only replaced stays as it is, marked outdated, until
/// the person's AI tool brings it up to date. Rewriting it whole would change
/// sentences nothing contradicts. Any other page is [`crate::page_catch_up`]'s.
async fn leave_for_an_ai_tool(
    db: &MemoryDB,
    page_id: &str,
    model: &dyn LlmProvider,
) -> Result<Option<FixReport>, WenlanError> {
    let Some(page) = db.get_page(page_id).await? else {
        return Ok(None);
    };
    if !waits_for_an_ai_tool(db, &page, model).await? {
        return Ok(None);
    }
    db.set_page_refresh_blocked_reason(page_id, WAITS_FOR_AI_TOOL)
        .await?;
    Ok(Some(FixReport::default()))
}

/// Whether this model has to leave the page as it is, because only sentences a
/// replaced memory contradicts are outdated and it may not correct those.
async fn waits_for_an_ai_tool(
    db: &MemoryDB,
    page: &Page,
    model: &dyn LlmProvider,
) -> Result<bool, WenlanError> {
    Ok(!model.corrects_sentences()
        && page.stale_reason.as_deref() == Some("source_updated")
        && (matches!(
            page.refresh_blocked_reason.as_deref(),
            Some(HELD | WAITS_FOR_AI_TOOL)
        ) || only_replaced(db, page).await?))
}

/// Whether the page waits for the sentence check because this memory took the
/// place of one it cites. The check corrects what it contradicts; growing the
/// page with it first would leave the old and the new answer side by side.
pub(crate) async fn waits_for_this_memory(
    db: &MemoryDB,
    page: &Page,
    memory_id: &str,
) -> Result<bool, WenlanError> {
    Ok(page.source_memory_ids.iter().any(|id| id == memory_id)
        && page.stale_reason.as_deref() == Some("source_updated")
        && only_replaced(db, page).await?)
}

/// The page's sources that changed since it was compiled.
pub(crate) struct ChangedSources {
    pub(crate) points: Vec<SettledPoint>,
    /// Each change was one memory taking another's place.
    only_replaced: bool,
    /// One is gone, or is not the page's to quote.
    pub(crate) unreadable: bool,
    /// One was forgotten, and nothing took its place.
    pub(crate) gone: bool,
    /// One the page was written from changed since, in its own words or by
    /// being replaced.
    pub(crate) edited: bool,
    /// A file or web page is among those that changed.
    pub(crate) documents: bool,
    /// The memories whose text the page may not have yet: edited since, or put
    /// on the page since. One that took the place of a source of the page is
    /// not here: the sentence check brings it in, and beside the old answer it
    /// would read as two. While the sources were only replaced, just those put
    /// on the page since.
    pub(crate) to_add: Vec<crate::page_catch_up::SourceToAdd>,
    /// Something changed, and nothing here says what. Not seen beside another
    /// change: a memory put on the page in the second it was written, or taken
    /// off and put back, is missed then.
    unexplained: bool,
}

impl ChangedSources {
    /// Whether the page is still out of date once every memory here was added
    /// and checked.
    pub(crate) fn incomplete(&self) -> bool {
        self.unreadable || self.gone || self.documents || self.unexplained
    }
}

pub(crate) async fn changed_sources(
    db: &MemoryDB,
    page: &Page,
) -> Result<ChangedSources, WenlanError> {
    let compiled = compiled_at(page);
    let facts = space_facts().await?;
    let mut points = Vec::new();
    let mut only_replaced = true;
    let mut replacements = 0;
    let mut unreadable = false;
    let (mut gone, mut edited, mut documents) = (false, false, false);
    let mut to_add = Vec::new();
    let mut explained = page.sources_updated_count <= 0;
    let evidence = db.get_page_evidence(&page.id).await?;
    let kinds = db.resolve_source_kinds(&page.source_memory_ids).await?;
    for id in &page.source_memory_ids {
        let Some(memory) = db.get_memory_detail(id).await? else {
            unreadable = true;
            continue;
        };
        // Older than the page, or a new memory the page has gained since.
        let gained = evidence.iter().find(|edge| {
            edge.link_reason.as_deref() == Some("page_growth")
                && edge.locator.as_deref() == Some(id.as_str())
                && edge.linked_at >= memory.last_modified
        });
        explained |= gained.is_some_and(|edge| edge.linked_at >= compiled);
        let gained = gained.is_some();
        let is_memory = kinds.get(id).is_some_and(|kind| kind == "memory");
        if is_memory && !db.memory_stands(id).await? {
            gone = true;
        }
        // Put on the page after it was written, and not changed since.
        let joined = !gained
            && evidence.iter().any(|edge| {
                edge.locator.as_deref() == Some(id.as_str())
                    && edge.linked_at > compiled
                    && edge.linked_at >= memory.last_modified
            });
        if (memory.last_modified < compiled && !joined) || gained {
            continue;
        }
        // Its text goes into the page as it stands, so it has to be from
        // where the page's readers may already read.
        if !may_quote(db, &facts, page, memory.space.as_deref()).await {
            unreadable = true;
            continue;
        }
        let times = db.replacements_since(id, compiled).await?;
        // One saved in the second the page was written may be unchanged; the
        // count of changes below tells.
        only_replaced &= times > 0 || memory.last_modified == compiled;
        replacements += times;
        documents |= !is_memory;
        edited |= !joined;
        // Edited after it took another's place, that is news too. An accepted
        // one is dated a second after the one it replaced.
        let never_said = times == 0 || !db.replaced_a_source_of(id, &page.id).await?;
        if is_memory
            && (never_said || db.replacements_since(id, memory.last_modified - 2).await? == 0)
        {
            to_add.push(crate::page_catch_up::SourceToAdd {
                id: memory.source_id.clone(),
                text: memory.content.clone(),
                last_modified: memory.last_modified,
                put_on_since: joined && never_said,
            });
        }
        points.push(point(db, memory).await?);
    }
    // More changes than replacements: one also changed in its own words.
    let changes = usize::try_from(page.sources_updated_count).unwrap_or(0);
    only_replaced &= replacements > 0 && !unreadable && changes <= replacements;
    if only_replaced {
        // The others did not change, or the sentence check brings them in.
        to_add.retain(|source| source.put_on_since);
        only_replaced = to_add.is_empty();
    }
    let unexplained = !explained && points.is_empty() && !unreadable && !gone;
    Ok(ChangedSources {
        unexplained,
        points,
        only_replaced,
        unreadable,
        gone,
        edited,
        documents,
        to_add,
    })
}

/// Keep the page waiting as it was `before`, whatever landed since: a sentence
/// changed is not the page brought up to date, so its date does not move past
/// a source nobody checked. `held` keeps the whole rewrite away from it.
async fn still_outdated(db: &MemoryDB, before: &Page, held: bool) -> Result<(), WenlanError> {
    let reason = before.stale_reason.as_deref().unwrap_or("source_updated");
    db.keep_page_outdated(&before.id, &before.last_compiled, reason)
        .await?;
    if held && reason == "source_updated" {
        db.set_page_refresh_blocked_reason(&before.id, HELD).await?;
    }
    Ok(())
}

/// Whether a page that waited may still say what this memory says: either may
/// have been moved or shared since. The same rule as when it was chosen.
async fn still_its_to_say(
    db: &MemoryDB,
    page: &Page,
    memory: &wenlan_types::memory::MemoryItem,
) -> Result<bool, WenlanError> {
    let facts = space_facts().await?;
    if page.source_memory_ids.contains(&memory.source_id) {
        return Ok(may_quote(db, &facts, page, memory.space.as_deref()).await);
    }
    Ok(!facts.shared_alone(&page.id)
        && own_space(&facts, page.space.clone()).is_some()
        && crate::sentences::same_space(db, page.space.as_deref(), memory.space.as_deref()).await)
}

fn compiled_at(page: &Page) -> i64 {
    chrono::DateTime::parse_from_rfc3339(&page.last_compiled)
        .map(|at| at.timestamp())
        .unwrap_or(0)
}

fn add_point(points: &mut Vec<SettledPoint>, point: SettledPoint) {
    if !points.iter().any(|p| p.memory_id == point.memory_id) {
        points.push(point);
    }
}

async fn all_unfinished(db: &MemoryDB) -> Result<AllUnfinished, WenlanError> {
    Ok(db
        .get_app_metadata(UNFINISHED_KEY)
        .await?
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default())
}

async fn all_changed(db: &MemoryDB) -> Result<Changed, WenlanError> {
    Ok(db
        .get_app_metadata(CHANGED_KEY)
        .await?
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default())
}

/// Remember that this memory changed this sentence of the page.
async fn note_changed(
    db: &MemoryDB,
    page_id: &str,
    memory_id: &str,
    hash: &str,
) -> Result<(), WenlanError> {
    let _one = ONE_AT_A_TIME.lock().await;
    let mut all = all_changed(db).await?;
    all.entry(page_id.to_string())
        .or_default()
        .push((memory_id.to_string(), hash.to_string()));
    db.set_app_metadata(CHANGED_KEY, &serde_json::to_string(&all)?)
        .await
}

/// Both notes above are read, changed and written back whole.
static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn set_unfinished(
    db: &MemoryDB,
    page_id: &str,
    unfinished: Option<Unfinished>,
) -> Result<(), WenlanError> {
    let _one = ONE_AT_A_TIME.lock().await;
    let mut all = all_unfinished(db).await?;
    match unfinished {
        Some(unfinished) => all.insert(page_id.to_string(), unfinished),
        None => all.remove(page_id),
    };
    db.set_app_metadata(UNFINISHED_KEY, &serde_json::to_string(&all)?)
        .await
}

/// Check the page against `points` again after a while, unless it was tried
/// too often already.
async fn try_again(
    db: &MemoryDB,
    page_id: &str,
    unfinished: Unfinished,
) -> Result<(), WenlanError> {
    let tries = unfinished.tries;
    if tries >= TRIES {
        return leave(db, page_id, unfinished.revision, unfinished.points).await;
    }
    if db.try_get_page_fence(page_id).await?.is_none() {
        return finished(db, page_id).await;
    }
    let unfinished = Unfinished {
        tries: tries + 1,
        after: Some(chrono::Utc::now().timestamp() + (600 << tries)),
        ..unfinished
    };
    set_unfinished(db, page_id, Some(unfinished)).await
}

/// Leave the page as it is until a source changes; a deleted one is forgotten.
async fn leave(
    db: &MemoryDB,
    page_id: &str,
    revision: i64,
    points: Vec<String>,
) -> Result<(), WenlanError> {
    if db.try_get_page_fence(page_id).await?.is_none() {
        return finished(db, page_id).await;
    }
    let unfinished = Unfinished {
        revision,
        points,
        ..Unfinished::default()
    };
    set_unfinished(db, page_id, Some(unfinished)).await
}

async fn due_later(db: &MemoryDB, page_id: &str, now: i64) -> Result<bool, WenlanError> {
    let all = all_unfinished(db).await?;
    Ok(all
        .get(page_id)
        .and_then(|unfinished| unfinished.after)
        .is_some_and(|after| after > now))
}

async fn finished(db: &MemoryDB, page_id: &str) -> Result<(), WenlanError> {
    set_unfinished(db, page_id, None).await
}

/// Whether [`settle_next_replaced_page`] settles this outdated page: its
/// sources were only replaced.
async fn only_replaced(db: &MemoryDB, page: &Page) -> Result<bool, WenlanError> {
    Ok(page.refresh_blocked_reason.is_none()
        && changed_sources(db, page).await?.only_replaced
        && !db.page_has_basis(&page.id).await?)
}

/// Bring the next page up to date whose sources were only replaced. `None`
/// when there is none: each one checked is up to date after it, or held.
pub async fn settle_next_replaced_page(
    db: &MemoryDB,
    model: &dyn LlmProvider,
    knowledge_path: Option<&std::path::Path>,
) -> Result<Option<FixReport>, WenlanError> {
    if !model.corrects_sentences() {
        return Ok(None);
    }
    for page in db.list_stale_pages("source_updated").await? {
        if !only_replaced(db, &page).await? {
            continue;
        }
        let Some(_hold) = crate::steep::hold_for_automatic(db, &page.id) else {
            continue;
        };
        if let Some(report) =
            Box::pin(settle_page(db, &page.id, &[], model, knowledge_path)).await?
        {
            return Ok(Some(report));
        }
    }
    Ok(None)
}

/// Bring the next page up to date whose whole-page rewrite was refused, or
/// that is due to be tried again. `None` when none is waiting. A page whose
/// rewrite was refused is tried once for each state of its sources.
pub async fn settle_next_unfinished_page(
    db: &MemoryDB,
    model: &dyn LlmProvider,
    knowledge_path: Option<&std::path::Path>,
) -> Result<Option<FixReport>, WenlanError> {
    if !model.corrects_sentences() {
        return Ok(None);
    }
    let now = chrono::Utc::now().timestamp();
    let waiting = unfinished_pages(db).await?;
    let all = all_unfinished(db).await?;
    for id in &waiting {
        let Some(_hold) = crate::steep::hold_for_automatic(db, id) else {
            continue;
        };
        match Box::pin(settle_page(db, id, &[], model, knowledge_path)).await? {
            Some(report) => return Ok(Some(report)),
            // Tried and to be tried again: it also waits for a rewrite.
            None if due_later(db, id, now).await? => {}
            None => {
                let points = all.get(id).map(|u| u.points.clone());
                let revision = db.try_get_page_fence(id).await?;
                let revision = revision.map_or(0, |fence| fence.source_revision);
                leave(db, id, revision, points.unwrap_or_default()).await?;
            }
        }
    }
    Ok(None)
}

/// The ids of the pages [`settle_next_unfinished_page`] tries now. One that
/// waits for nothing any more is forgotten.
async fn unfinished_pages(db: &MemoryDB) -> Result<Vec<String>, WenlanError> {
    let now = chrono::Utc::now().timestamp();
    let all = all_unfinished(db).await?;
    let mut stuck = db.list_stale_pages("source_updated").await?;
    stuck.retain(|page| page.refresh_blocked_reason.is_some());
    let stuck: Vec<String> = stuck.into_iter().map(|page| page.id).collect();
    let mut waiting: Vec<String> = Vec::new();
    for (id, unfinished) in &all {
        if unfinished.after.is_some_and(|after| after <= now) {
            waiting.push(id.clone());
        } else if unfinished.after.is_none() && !stuck.contains(id) {
            finished(db, id).await?;
        }
    }
    for id in stuck {
        let revision = db.get_page_source_revision(&id).await?;
        if all.get(&id).is_none_or(|u| u.revision != revision) {
            waiting.push(id);
        }
    }
    Ok(waiting)
}

/// Where the pass over settled decisions is. `None` the first time, which
/// marks where it starts.
async fn decision_cursor(db: &MemoryDB) -> Result<Option<DecisionCursor>, WenlanError> {
    let cursor = db
        .get_app_metadata(DECISION_CURSOR_KEY)
        .await?
        .and_then(|raw| serde_json::from_str(&raw).ok());
    if cursor.is_none() {
        let start = DecisionCursor {
            at: chrono::Utc::now().timestamp(),
            id: String::new(),
        };
        db.set_app_metadata(DECISION_CURSOR_KEY, &serde_json::to_string(&start)?)
            .await?;
    }
    Ok(cursor)
}

/// Check the next settled decision against the pages closest to it in its own
/// Space. `None` when no decision is waiting. The first call only marks where
/// to start: decisions settled before this existed reach a page through
/// [`settle_page`], not all at once.
pub async fn fix_pages_for_next_decision(
    db: &MemoryDB,
    model: &dyn LlmProvider,
    knowledge_path: Option<&std::path::Path>,
) -> Result<Option<FixReport>, WenlanError> {
    if !model.corrects_sentences() {
        return Ok(None);
    }
    let Some(cursor) = decision_cursor(db).await? else {
        return Ok(None);
    };
    // One the person said yes to after the pass had gone by it comes first.
    if let Some(id) = db.next_confirmed_decision().await? {
        let report = fix_closest_pages(db, &id, model, knowledge_path).await?;
        db.checked_confirmed_decision(&id).await?;
        return Ok(Some(report));
    }
    let Some(next) = db.next_settled_decision(&cursor).await? else {
        return Ok(None);
    };
    let report = fix_closest_pages(db, &next.id, model, knowledge_path).await?;
    db.set_app_metadata(DECISION_CURSOR_KEY, &serde_json::to_string(&next)?)
        .await?;
    Ok(Some(report))
}

/// An error leaves the decision where it is: the model went away. A page that
/// could not be finished is kept as [`Unfinished`] instead.
async fn fix_closest_pages(
    db: &MemoryDB,
    decision: &str,
    model: &dyn LlmProvider,
    knowledge_path: Option<&std::path::Path>,
) -> Result<FixReport, WenlanError> {
    let mut report = FixReport::default();
    let facts = space_facts().await?;
    let Some(memory) = db.get_memory_detail(decision).await? else {
        return Ok(report);
    };
    let Some(space) = own_space(&facts, memory.space.clone()) else {
        return Ok(report);
    };
    let pages = db
        .search_pages_scoped(
            &memory.content,
            CLOSEST_PAGES,
            None,
            &ReadScope::Space(space),
        )
        .await?;
    let points = [point(db, memory).await?];
    for page in pages {
        // One that cites it already followed it, or waits to.
        if page.source_memory_ids.iter().any(|id| id == decision)
            || facts.shared_alone(&page.id)
            || page.status != "active"
            || crate::skill_grow::page_is_not_for_ai_tools(&page.content)
        {
            continue;
        }
        let Some(_hold) = crate::steep::hold_for_automatic(db, &page.id) else {
            // Someone is writing it just now.
            let mut waiting = all_unfinished(db)
                .await?
                .remove(&page.id)
                .unwrap_or_default();
            waiting.points.push(decision.to_string());
            waiting.tries = 0;
            try_again(db, &page.id, waiting).await?;
            continue;
        };
        if let Some(done) =
            Box::pin(settle_page(db, &page.id, &points, model, knowledge_path)).await?
        {
            report.changed += done.changed;
            report.proposed += done.proposed;
            report.staged += done.staged;
            report.left += done.left;
        }
    }
    Ok(report)
}

/// Whether the page may say what a memory of `space` says: its own Space, or
/// a page nobody else reads.
async fn may_quote(db: &MemoryDB, facts: &SpaceFacts, page: &Page, space: Option<&str>) -> bool {
    crate::sentences::same_space(db, page.space.as_deref(), space).await
        || facts.may_mix(Some(&page.id), page.space.as_deref(), space)
}

/// [`may_quote`] with this computer's sharing settings.
pub(crate) async fn may_quote_here(
    db: &MemoryDB,
    page: &Page,
    space: Option<&str>,
) -> Result<bool, WenlanError> {
    Ok(may_quote(db, &space_facts().await?, page, space).await)
}

async fn space_facts() -> Result<SpaceFacts, WenlanError> {
    tokio::task::spawn_blocking(SpaceFacts::here)
        .await
        .map_err(|e| WenlanError::Generic(format!("read the sharing settings: {e}")))
}

/// The Space, when it is one nobody else reads. A page of a shared Space is
/// changed only by what it cites.
fn own_space(facts: &SpaceFacts, space: Option<String>) -> Option<String> {
    let space = crate::space_context::normalize_unfiled_space(space)?;
    (facts.is_shared(&space) == Some(false)).then_some(space)
}

async fn point(
    db: &MemoryDB,
    memory: wenlan_types::memory::MemoryItem,
) -> Result<SettledPoint, WenlanError> {
    let replaced = match memory.supersedes.as_deref() {
        Some(old) => db.get_memory_detail(old).await?.map(|old| old.content),
        None => None,
    };
    Ok(SettledPoint {
        memory_id: memory.source_id,
        text: memory.content,
        replaced,
    })
}

/// The decisions settled since a stuck page was compiled that are closest to
/// it, in its own Space.
async fn decisions_close_to(
    db: &MemoryDB,
    page: &Page,
) -> Result<Vec<wenlan_types::memory::MemoryItem>, WenlanError> {
    let facts = space_facts().await?;
    if facts.shared_alone(&page.id) {
        return Ok(Vec::new());
    }
    let Some(space) = own_space(&facts, page.space.clone()) else {
        return Ok(Vec::new());
    };
    let settled = db
        .settled_decisions_since(&space, compiled_at(page))
        .await?;
    if settled.is_empty() {
        return Ok(Vec::new());
    }
    let about = format!(
        "{} {}",
        page.title,
        page.summary.as_deref().unwrap_or_default()
    );
    let hits = db
        .search_memory(
            about.trim(),
            CLOSEST_DECISIONS * 8,
            None,
            &ReadScope::Space(space),
            None,
            None,
            None,
            None,
        )
        .await?;
    let mut out = Vec::new();
    for hit in hits {
        if out.len() == CLOSEST_DECISIONS {
            break;
        }
        if settled.contains(&hit.source_id) {
            if let Some(memory) = db.get_memory_detail(&hit.source_id).await? {
                out.push(memory);
            }
        }
    }
    Ok(out)
}

/// Check one page's sentences against `points` and change only the ones a
/// point clearly contradicts: the AI's own in place, the person's as a
/// suggestion. One model call for a page of ordinary length. An answer that cannot
/// be read is asked for once more, then the page is an error, not clean. What
/// was checked before an error in a later part still counts.
pub async fn fix_page(
    db: &MemoryDB,
    page: &Page,
    points: &[SettledPoint],
    model: &dyn LlmProvider,
    knowledge_path: Option<&std::path::Path>,
) -> Result<FixReport, WenlanError> {
    if !model.corrects_sentences() {
        return Ok(FixReport::default());
    }
    check_page(db, page, points, None, model, knowledge_path).await
}

/// [`fix_page`], going on from where an earlier check of this page stopped.
async fn check_page(
    db: &MemoryDB,
    page: &Page,
    points: &[SettledPoint],
    so_far: Option<SoFar>,
    model: &dyn LlmProvider,
    knowledge_path: Option<&std::path::Path>,
) -> Result<FixReport, WenlanError> {
    let sentences = crate::sentences::page_sentences(db, &page.id).await?;
    let shown: Vec<&PageSentence> = sentences
        .sentences
        .iter()
        .filter(|s| !s.text.starts_with('#'))
        .collect();
    let mut so_far = so_far
        .filter(|so_far| so_far.version == sentences.version)
        .unwrap_or_default();
    // A sentence this point changed is back: someone undid that.
    let changed = all_changed(db).await?.remove(&page.id).unwrap_or_default();
    let undone = |point: &SettledPoint| {
        changed.iter().any(|(memory, hash)| {
            *memory == point.memory_id && shown.iter().any(|s| s.hash == *hash)
        })
    };
    let points: Vec<&SettledPoint> = points.iter().filter(|p| !undone(p)).collect();
    // What the model is shown, and the only thing its answer is checked
    // against. What is too long for it is left out whole rather than cut, so a
    // replacement never drops text the model did not see.
    let (rooms, point_room) = match model.backend() {
        LlmBackend::OnDevice => (ON_DEVICE_CHARS, ON_DEVICE_POINT_CHARS),
        LlmBackend::Api => (usize::MAX, usize::MAX),
    };
    let sentence_size = |s: &PageSentence| s.text.chars().count();
    let point_size = |p: &SettledPoint| {
        p.text.chars().count() + p.replaced.as_ref().map_or(0, |old| old.chars().count())
    };
    let (_, long_sentences) = in_parts(&shown, rooms, sentence_size);
    let (_, long_points) = in_parts(&points, point_room, point_size);
    // The points it stopped at go first and by themselves, so another decision
    // that arrived since does not start them over.
    let (at, rest): (Vec<&SettledPoint>, Vec<&SettledPoint>) = points
        .into_iter()
        .filter(|p| !so_far.done.contains(&point_key(p)))
        .partition(|p| so_far.points.contains(&point_key(p)));
    let (mut point_parts, _) = in_parts(&rest, point_room, point_size);
    if at.is_empty() {
        so_far.to_check = shown.len();
    } else {
        point_parts.insert(0, at);
    }
    let mut report = FixReport {
        too_long: long_sentences + long_points,
        ..FixReport::default()
    };
    let mut found: Vec<Contradiction> = Vec::new();
    let mut asked = false;
    let mut stopped = false;
    'points: for points in &point_parts {
        so_far.points = points.iter().map(|p| point_key(p)).collect();
        let from = shown.len().saturating_sub(so_far.to_check);
        for part in in_parts(&shown[from..], rooms, sentence_size).0 {
            let answer = match ask(&part, points, model).await {
                Ok(answer) => answer,
                Err(error) if !asked => return Err(error),
                Err(error) => {
                    log::info!(
                        "[contradiction-fix] page {} is checked part way: {error}",
                        page.id
                    );
                    stopped = true;
                    break 'points;
                }
            };
            asked = true;
            for item in answer {
                match found
                    .iter_mut()
                    .find(|f| f.sentence.idx == item.sentence.idx)
                {
                    None => found.push(item),
                    Some(named) if named.text.is_none() => *named = item,
                    Some(_) => {}
                }
            }
            let last = part.last().map_or(0, |s| s.idx);
            so_far.to_check = shown.iter().filter(|s| s.idx > last).count();
        }
        so_far.done.append(&mut so_far.points);
        so_far.to_check = shown.len();
    }
    // Before either path: a point that no longer stands (replaced or hidden
    // since it was kept) contradicts nothing.
    let mut standing: std::collections::HashMap<&str, bool> = std::collections::HashMap::new();
    // Proposals first: they leave the page's version alone, so the version the
    // note was read at still holds for each of them.
    let mut in_place = Vec::new();
    for item in found {
        let (sentence, point) = (item.sentence, item.point);
        let swap = (item.was, item.now);
        let new_text = item.text;
        let stands = match standing.get(point.memory_id.as_str()) {
            Some(stands) => *stands,
            None => {
                let stands = db.memory_stands(&point.memory_id).await.unwrap_or(false);
                standing.insert(point.memory_id.as_str(), stands);
                stands
            }
        };
        if !stands {
            log::warn!(
                "[contradiction-fix] point {} no longer stands; note {} is left as it is",
                point.memory_id,
                page.id
            );
            continue;
        }
        // Wrong, with nothing to put in its place: it stays, and so does the
        // page's outdated mark.
        let Some(text) = new_text else {
            report.left += 1;
            continue;
        };
        let ai_unlocked =
            sentence.author == SentenceAuthor::Ai && !sentence.protected && !page.review_required;
        if ai_unlocked {
            in_place.push((sentence, point, swap, text));
            continue;
        }
        let request = SentenceProposeRequest {
            sentence_hash: sentence.hash.clone(),
            text,
            why: None,
            reason: None,
            expected_version: Some(sentences.version),
        };
        match crate::sentences::propose_contradicted_sentence(
            db,
            &page.id,
            &request,
            NIGHT_AGENT,
            &point.memory_id,
        )
        .await
        {
            Ok(Some(_)) => report.proposed += 1,
            Ok(None) => log::info!(
                "[contradiction-fix] a proposal for {} is already waiting or was refused; not filed again",
                page.id
            ),
            Err(error) => {
                log::warn!(
                    "[contradiction-fix] a proposal for {} not filed: {error}",
                    page.id
                );
                report.left += 1;
            }
        }
    }
    // The AI's own sentences, one write each, each fenced on the version the
    // note had just before it. A note that moved under us is left alone.
    let mut version = sentences.version;
    let unchecked = shown.len().saturating_sub(so_far.to_check);
    let unchecked = shown.get(unchecked).map_or(u32::MAX, |s| s.idx);
    let mut written: Vec<&String> = Vec::new();
    let mut swaps: Vec<(String, Option<String>)> = Vec::new();
    let mut waiting = in_place.len();
    for (sentence, point, swap, text) in in_place {
        match change_in_place(
            db,
            page,
            version,
            &sentence.hash,
            &text,
            &point.memory_id,
            knowledge_path,
        )
        .await
        {
            Ok(InPlace::Wrote(next)) => {
                version = next;
                report.changed += 1;
                swaps.push(swap);
                waiting -= 1;
                // The count from the end no longer holds.
                if sentence.idx >= unchecked {
                    so_far.to_check = usize::MAX;
                }
                // Only once no other sentence says the same: that one would
                // look like this change undone.
                written.push(&sentence.hash);
                let same = |hash: &&String| **hash == sentence.hash;
                if written.iter().copied().filter(same).count()
                    == shown.iter().map(|s| &s.hash).filter(same).count()
                {
                    note_changed(db, &page.id, &point.memory_id, &sentence.hash).await?;
                }
            }
            Ok(InPlace::Moved) => {
                log::warn!(
                    "[contradiction-fix] note {} moved on; its sentence is left as it is",
                    page.id
                );
                break;
            }
            Ok(InPlace::Staged {
                cards,
                proposals,
                what,
            }) => {
                log::info!("[contradiction-fix] note {}: the write {what}", page.id);
                report.staged += cards;
                report.proposed += proposals;
                if cards + proposals == 0 {
                    break;
                }
                waiting -= 1;
                // A proposal leaves the page as it was, so the next sentence
                // still can change; a card holds the whole page.
                if cards > 0 {
                    break;
                }
            }
            Err(error) => {
                log::warn!("[contradiction-fix] note {} not changed: {error}", page.id);
                break;
            }
        }
    }
    report.left += waiting;
    if stopped {
        so_far.version = version;
        so_far.left += report.left;
        report.so_far = Some(so_far);
    } else {
        report.left += so_far.left;
    }
    if report.did_something() {
        // Nobody listens to the automatic refresh.
        let _ = TELL.try_with(|tell| {
            tell(CheckedPage {
                page_id: page.id.clone(),
                title: page.title.clone(),
                changed: report.changed,
                suggested: report.proposed + report.staged,
                before: sentences.version,
                version,
            })
        });
    }
    if report.changed > 0 {
        if let Err(error) = summary_follows(db, page, &swaps, knowledge_path).await {
            log::warn!(
                "[contradiction-fix] the summary of page {} was not looked at: {error}",
                page.id
            );
        }
        // A sentence changed is not the page brought up to date: one that
        // waited for a source, or waits now, still does.
        let now = db
            .get_page(&page.id)
            .await?
            .and_then(|now| now.stale_reason);
        if let Some(reason) = page.stale_reason.as_deref().or(now.as_deref()) {
            db.keep_page_outdated(&page.id, &page.last_compiled, reason)
                .await?;
        }
    }
    Ok(report)
}

/// The page's summary after its sentences were corrected: lists, search and
/// the page's file show it without the page. One taken from the page is taken
/// again. In any other the wrong words are swapped as they were in the
/// sentence; where that would not read, the page's own first sentence takes
/// its place. A summary without the wrong words stays.
async fn summary_follows(
    db: &MemoryDB,
    before: &Page,
    swaps: &[(String, Option<String>)],
    knowledge_path: Option<&std::path::Path>,
) -> Result<(), WenlanError> {
    let from_page = crate::synthesis::distill::extract_page_summary;
    let Some(summary) = before.summary.as_deref() else {
        return Ok(());
    };
    let taken_from_page = from_page(&before.content).as_deref() == Some(summary);
    let mut again = taken_from_page;
    let mut swapped = summary.to_string();
    for (was, now) in swaps {
        // "5" or "no" may stand for something else there; "May" and "$15" do not.
        let letters = was.chars().filter(|c| c.is_alphanumeric()).count();
        let telling = letters >= 4
            || was.contains(is_cjk)
            || (letters >= 3 && was.starts_with(char::is_uppercase))
            || (was.contains(|c: char| c.is_ascii_digit())
                && was.contains(|c: char| !c.is_ascii_digit()));
        if !telling || whole_words(&swapped, was).is_none() {
            continue;
        }
        match now {
            // "Moved from March to April" has the new answer already.
            Some(now) if whole_words(&swapped, now).is_some() => {}
            Some(now) => {
                while let Some(at) = whole_words(&swapped, was) {
                    swapped.replace_range(at..at + was.len(), now);
                    if now.contains(was.as_str()) {
                        break;
                    }
                }
            }
            None => again = true,
        }
    }
    if !again && swapped == summary {
        return Ok(());
    }
    let Some(now) = db.get_page(&before.id).await? else {
        return Ok(());
    };
    let new = if again {
        from_page(&now.content).filter(|text| {
            taken_from_page
                || (text.starts_with(char::is_alphanumeric)
                    && text.ends_with(['.', '!', '?', '。', '！', '？']))
        })
    } else {
        Some(swapped)
    };
    if now.summary.as_deref() != Some(summary) || new.is_none() || new == now.summary {
        return Ok(());
    }
    db.update_page_summary(&before.id, new.as_deref()).await?;
    let was = (before.version, before.summary.clone());
    let after = (now.version, new);
    note_summaries(db, &before.id, Some(was), after).await?;
    if let Some(path) = knowledge_path {
        crate::post_write::project_latest_page(db, &before.id, path).await;
    }
    Ok(())
}

/// Before the page id: the summaries this check changed, each with the page's
/// version that had it. The page's history holds only its text.
const SUMMARIES_KEY: &str = "contradiction_fix_summaries_v1:";

type SummaryAt = (i64, Option<String>);

async fn summaries(db: &MemoryDB, page_id: &str) -> Result<Vec<SummaryAt>, WenlanError> {
    let known = db
        .get_app_metadata(&format!("{SUMMARIES_KEY}{page_id}"))
        .await?;
    Ok(known
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default())
}

/// `now` took the place of `was`. When someone wrote `was` themselves, nobody
/// knows since which version, so the summaries before it are let go.
async fn note_summaries(
    db: &MemoryDB,
    page_id: &str,
    was: Option<SummaryAt>,
    now: SummaryAt,
) -> Result<(), WenlanError> {
    let mut known = summaries(db, page_id).await?;
    if let (Some((_, was)), Some((_, last))) = (&was, known.last()) {
        if was != last {
            known.clear();
        }
    }
    for at in was.into_iter().chain([now]) {
        known.retain(|(version, _)| *version < at.0);
        known.push(at);
    }
    let json = serde_json::to_string(&known)?;
    db.set_app_metadata(&format!("{SUMMARIES_KEY}{page_id}"), &json)
        .await
}

/// The summary that goes back with version `version` of `page`: the one it had
/// before this check changed it. `None` when the check did not, or someone
/// wrote another since, which stays.
pub async fn summary_to_restore(
    db: &MemoryDB,
    page: &Page,
    version: i64,
) -> Result<Option<Option<String>>, WenlanError> {
    let known = summaries(db, &page.id).await?;
    if known.last().is_none_or(|(_, last)| *last != page.summary) {
        return Ok(None);
    }
    let then = known.iter().rfind(|(at, _)| *at <= version);
    Ok(then
        .or(known.first())
        .map(|(_, summary)| summary.clone())
        .filter(|summary| *summary != page.summary))
}

/// `page_id` got `summary` back, so undoing that finds the other one.
pub async fn summary_restored(
    db: &MemoryDB,
    page_id: &str,
    summary: Option<String>,
) -> Result<(), WenlanError> {
    match db.get_page(page_id).await? {
        Some(page) if page.summary == summary => {
            note_summaries(db, page_id, None, (page.version, summary)).await
        }
        _ => Ok(()),
    }
}

fn is_cjk(c: char) -> bool {
    crate::faithfulness::is_cjk_piece(c.encode_utf8(&mut [0; 4]))
}

/// Where `words` stand in `text`, not inside a longer word.
fn whole_words(text: &str, words: &str) -> Option<usize> {
    let open = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric() || is_cjk(c));
    text.match_indices(words).map(|(at, _)| at).find(|at| {
        open(text[..*at].chars().next_back()) && open(text[at + words.len()..].chars().next())
    })
}

/// What a point says, so one whose memory was edited is checked again.
fn point_key(point: &SettledPoint) -> String {
    let mut hash = Sha256::new();
    for text in [
        &point.memory_id,
        &point.text,
        point.replaced.as_ref().unwrap_or(&String::new()),
    ] {
        hash.update(text.as_bytes());
        hash.update([0]);
    }
    hash.finalize()[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Split into parts of at most `room` characters and [`SENTENCES_SHOWN`]
/// items; how many are longer than that by themselves, and in none, is second.
fn in_parts<'a, T>(
    items: &[&'a T],
    room: usize,
    chars: impl Fn(&T) -> usize,
) -> (Vec<Vec<&'a T>>, usize) {
    let mut parts: Vec<Vec<&'a T>> = Vec::new();
    let mut used = 0;
    let mut too_long = 0;
    for item in items.iter().copied() {
        let size = chars(item);
        if size > room {
            too_long += 1;
            continue;
        }
        match parts.last_mut() {
            Some(part) if part.len() < SENTENCES_SHOWN && used + size <= room => {
                part.push(item);
                used += size;
            }
            _ => {
                parts.push(vec![item]);
                used = size;
            }
        }
    }
    (parts, too_long)
}

/// Ask the model which of these sentences the points contradict.
async fn ask<'a>(
    shown: &[&'a PageSentence],
    points: &[&'a SettledPoint],
    model: &dyn LlmProvider,
) -> Result<Vec<Contradiction<'a>>, WenlanError> {
    for _ in 0..2 {
        let answer = model
            .generate(LlmRequest {
                system_prompt: Some(
                    "You check whether new points contradict sentences of a note. Answer with JSON only."
                        .into(),
                ),
                user_prompt: prompt(shown, points),
                max_tokens: 2_000,
                temperature: 0.0,
                label: Some("things_read_page".into()),
                timeout_secs: Some(300),
            })
            .await
            .map_err(|e| WenlanError::Llm(e.to_string()))?;
        if let Some(found) = parse(&answer, shown, points) {
            return Ok(found);
        }
    }
    Err(WenlanError::Validation(
        "the model's answer about contradicted sentences could not be read".into(),
    ))
}

/// How a machine write of one sentence came out.
enum InPlace {
    /// It landed; the note is now at this version.
    Wrote(i64),
    /// The note was no longer at the version it was read at.
    Moved,
    /// The write path did not land it and staged something for the person
    /// instead (or nothing); `what` says which, from the write's own result.
    Staged {
        cards: usize,
        proposals: usize,
        what: String,
    },
}

/// Replace one sentence through the machine write the automatic refresh uses
/// (`re_distill`), so authorship, history and the sentence gate treat it as
/// any other refresh. The new point's memory joins the note's sources.
async fn change_in_place(
    db: &MemoryDB,
    page: &Page,
    expected_version: i64,
    hash: &str,
    text: &str,
    memory_id: &str,
    knowledge_path: Option<&std::path::Path>,
) -> Result<InPlace, String> {
    let page_id = page.id.as_str();
    let Some(current) = db.get_page(page_id).await.map_err(|e| e.to_string())? else {
        return Ok(InPlace::Moved);
    };
    // Moved to another Space counts too: the point was chosen for this one.
    if current.version != expected_version || current.space != page.space {
        return Ok(InPlace::Moved);
    }
    let mut sources = current.source_memory_ids.clone();
    if !sources.iter().any(|id| id == memory_id) {
        sources.push(memory_id.to_string());
    }
    let replaced: Vec<String> = db
        .walk_supersede_chain(memory_id)
        .await
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|entry| entry.source_id)
        .filter(|id| id != memory_id)
        .collect();
    let (content, citations) = crate::sentences::body_with_replaced_sentence(
        &current, hash, text, &sources, memory_id, &replaced,
    )
    .map_err(|e| e.to_string())?;
    // Boxed: a page write is deep, and the refresh that gets here is too. On a
    // worker thread's 2 MB stack a debug build ran out.
    let result = Box::pin(crate::post_write::update_page(
        db,
        page_id,
        UpdatePageRequest {
            content,
            source_memory_ids: sources,
            expected_version: Some(expected_version),
            caller_id: None,
            operation_id: None,
        },
        "re_distill",
        false,
        knowledge_path,
        citations,
    ))
    .await
    .map_err(|e| e.to_string())?;
    if result.wrote {
        let now = db
            .get_page(page_id)
            .await
            .map_err(|e| e.to_string())?
            .map_or(expected_version + 1, |page| page.version);
        return Ok(InPlace::Wrote(now));
    }
    if let Some(card) = result.revision_card_id {
        return Ok(InPlace::Staged {
            cards: 1,
            proposals: 0,
            what: format!("was staged as revision card {card} for the person"),
        });
    }
    if !result.sentence_proposals.is_empty() {
        return Ok(InPlace::Staged {
            cards: 0,
            proposals: result.sentence_proposals.len(),
            what: format!(
                "filed {} sentence proposal(s) instead of landing",
                result.sentence_proposals.len()
            ),
        });
    }
    Ok(InPlace::Staged {
        cards: 0,
        proposals: 0,
        what: format!(
            "did not land ({:?}){}",
            result.outcome,
            if result.warnings.is_empty() {
                String::new()
            } else {
                format!(": {}", result.warnings.join("; "))
            }
        ),
    })
}

fn prompt(sentences: &[&PageSentence], points: &[&SettledPoint]) -> String {
    let mut out = String::from(
        "The new points below were just settled. Here is a note written before them. \
         List only the sentences of the note that a new point clearly contradicts: the \
         point says the opposite, or a different value for the same thing. Do not list a \
         sentence a point merely adds to, rewords, or does not mention. A point that only \
         considers, asks or suggests something contradicts nothing, and a sentence that \
         tells what was so at an earlier date stays true. When unsure, list nothing.\n\nFor each, give the sentence number, the point number, `was`: the words of the \
         sentence that are now wrong, copied exactly from the sentence, `now`: the words of \
         the point that say otherwise, copied exactly from the point, and `text`: the whole \
         sentence as it should now read, one sentence, in the language of the original, with \
         no [1]-style markers. Leave out a sentence for which the point does not say what is \
         true instead.\n\nAnswer with JSON only: \
         {\"contradicted\": [{\"sentence\": 0, \"point\": 0, \"was\": \"...\", \
         \"now\": \"...\", \"text\": \"...\"}]}. \
         Answer {\"contradicted\": []} when nothing is contradicted.\n\nNew points:\n",
    );
    for (i, point) in points.iter().enumerate() {
        out.push_str(&format!("P{i}: {}\n", point.text));
        if let Some(replaced) = &point.replaced {
            out.push_str(&format!("    (it replaces: {replaced})\n"));
        }
    }
    out.push_str("\nSentences of the note:\n");
    for sentence in sentences {
        out.push_str(&format!("S{}: {}\n", sentence.idx, sentence.text));
    }
    out
}

/// Whether `words` stand in `text`, whatever the spacing, case or punctuation.
fn quotes(text: &str, words: &str) -> bool {
    let plain = |text: &str| -> String {
        text.chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect()
    };
    let words = plain(words);
    !words.is_empty() && plain(text).contains(&words)
}

/// Accept 3, "3", "S3", "P1" and "D2" alike; the prompts name them so.
fn numbered(value: &serde_json::Value) -> Option<usize> {
    match value {
        serde_json::Value::Number(n) => n.as_u64().map(|n| n as usize),
        serde_json::Value::String(s) => {
            let number = s.trim().trim_start_matches(['S', 'P', 'D']);
            number.parse().ok()
        }
        _ => None,
    }
}

/// The contradictions the answer names that hold up. One with no replacement
/// is kept without a text, unless another gives that sentence one. Dropped: a
/// heading, one that does not quote what it
/// corrects from the sentence and from the point, a replacement that reads as
/// the sentence already does, and a second change to the same sentence. A
/// citation marker in a replacement is taken out: nothing the note cites backs
/// it. `None` when the answer cannot be read, or names a sentence or point the
/// model was not shown.
fn parse<'a>(
    answer: &str,
    shown: &[&'a PageSentence],
    points: &[&'a SettledPoint],
) -> Option<Vec<Contradiction<'a>>> {
    #[derive(serde::Deserialize)]
    struct Item {
        sentence: serde_json::Value,
        point: serde_json::Value,
        was: Option<String>,
        now: Option<String>,
        text: Option<String>,
    }
    #[derive(serde::Deserialize)]
    struct Answer {
        contradicted: Vec<Item>,
    }
    let json = crate::engine::extract_json(answer)?;
    let parsed = serde_json::from_str::<Answer>(json).ok()?;
    let mut taken = HashSet::new();
    let mut out = Vec::new();
    let mut unanswered = Vec::new();
    for item in parsed.contradicted {
        let point = *points.get(numbered(&item.point)?)?;
        // The number is the sentence's own `idx`, as the prompt printed it.
        let wanted = numbered(&item.sentence)?;
        let sentence = *shown.iter().find(|s| s.idx as usize == wanted)?;
        let given = item.text.unwrap_or_default();
        let mut text = crate::citations::strip_markers(&given);
        if text != given.trim() {
            // A marker taken out before the full stop leaves its space.
            let words = text.trim_end_matches(['.', '!', '?', '。', '！', '？']);
            text = format!("{}{}", words.trim_end(), &text[words.len()..]);
        }
        let was = item.was.unwrap_or_default();
        let now = item.now.unwrap_or_default();
        if !quotes(&sentence.text, &was) || !quotes(&point.text, &now) {
            log::info!(
                "[contradiction-fix] sentence {wanted} stays: the model did not quote what it corrects"
            );
            continue;
        }
        if sentence.text.starts_with('#') {
            continue;
        }
        if !text.contains(char::is_alphanumeric) {
            unanswered.push((sentence, point, was));
            continue;
        }
        if crate::authorship::normalize_sentence(&text)
            == crate::authorship::normalize_sentence(&sentence.text)
            || !taken.insert(sentence.idx)
        {
            continue;
        }
        let plain = |text: &str| {
            crate::authorship::normalize_sentence(&crate::citations::strip_markers(text))
        };
        let only_those = plain(&sentence.text.replacen(&was, &now, 1)) == plain(&text);
        out.push(Contradiction {
            sentence,
            point,
            was,
            now: only_those.then_some(now),
            text: Some(text),
        });
    }
    for (sentence, point, was) in unanswered {
        if taken.insert(sentence.idx) {
            out.push(Contradiction {
                sentence,
                point,
                was,
                now: None,
                text: None,
            });
        }
    }
    Some(out)
}

#[cfg(test)]
#[path = "contradiction_fix_test.rs"]
mod contradiction_fix_test;
