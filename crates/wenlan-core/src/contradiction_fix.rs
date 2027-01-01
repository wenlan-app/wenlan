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
//! - [`settle_first_page`]: the pages of a decision, in the conversation that
//!   just changed it ([`put_first`]) and ahead of all that waits.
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
//! automatic refresh uses. A sentence the person wrote changes in place too when
//! they typed the new decision themselves ([`crate::typed_line`], UX-ASK-5) and a
//! conversation is there to show them the old and new words. In every other
//! case it only gets a proposal the person decides, and so does any sentence on
//! a locked page, an imported one, and one of theirs on a page others read.
//!
//! No sentence is ever deleted here, nor proposed for deletion: a small model
//! that finds nothing to say in its place has usually misjudged it. And a
//! change has to quote the words it corrects and the ones of the point that say
//! otherwise; one that cannot is dropped ([`parse`]).
//!
//! All that rests on one point changes together or not at all: a sentence
//! brought up to date beside one that still argues for the old choice is a page
//! that contradicts itself. Then the page stays as it is, marked, for an AI tool.
//!
//! Only a model that tells contradicted sentences apart does any of this
//! ([`LlmProvider::corrects_sentences`]). With another one chosen for pages,
//! what waits stays marked outdated until the person runs Steep in an AI tool.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use sha2::{Digest, Sha256};

use crate::db::derived_space::SpaceFacts;
use crate::db::settled_decisions::DecisionCursor;
use crate::db::MemoryDB;
use crate::error::WenlanError;
use crate::llm_provider::{LlmBackend, LlmProvider, LlmRequest};
use crate::pages::Page;
use crate::read_scope::ReadScope;
use crate::typed_line::TypedLine;
use wenlan_types::authorship::{
    PageSentence, SentenceAuthor, SentenceProposeRequest, UndoneChange,
};
use wenlan_types::requests::UpdatePageRequest;
use wenlan_types::steep::{CheckedPage, OwnSentenceChange};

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

/// The same for a decision just changed in a conversation (UX-HAND-17): how
/// many pages that conversation checks itself, and how many are put first.
pub const PAGES_IN_CHAT: usize = 3;
const PAGES_IN_ALL: usize = 8;

/// Where the pass over settled decisions stopped, as a [`DecisionCursor`].
const DECISION_CURSOR_KEY: &str = "contradiction_fix_decision_cursor_v1";

/// Before the id of each page that waits for its title, with that title.
const OLD_TITLE_KEY: &str = "contradiction_fix_old_title_v1:";

/// Where the pass over saved facts stopped, as a [`DecisionCursor`].
const FACT_CURSOR_KEY: &str = "contradiction_fix_fact_cursor_v1";

/// How long a chat that asks what waits may spend on them.
const FACTS_TIME: std::time::Duration = std::time::Duration::from_millis(150);

/// Pages that are not finished, by id, as [`Unfinished`].
const UNFINISHED_KEY: &str = "contradiction_fix_unfinished_v1";

/// By page, the memories it was found to contradict, or may, that did not all
/// land. Kept on its own: whatever else ends a check, they stay open until a
/// check or a rewrite settles them.
const OPEN_KEY: &str = "contradiction_fix_open_v1";

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Open {
    points: BTreeSet<String>,
    /// The source revision of the page they were last asked about at: once for
    /// each text of the page.
    revision: i64,
}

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
    /// A decision somebody just changed waits for it and nobody looked yet
    /// (UX-HAND-17): it goes ahead of everything else.
    #[serde(default)]
    first: bool,
    /// Points that came in since the last check of the page began. That check
    /// did not see them, so its end leaves them waiting.
    #[serde(default)]
    fresh: Vec<String>,
    /// Points this same page was asked about already and could not change
    /// for: asked again only once the page or a source of it changed.
    #[serde(default)]
    asked: Vec<String>,
}

/// `after` of a page that is looked at again once its ordinary update is over.
const AFTER_ITS_UPDATE: i64 = i64::MAX;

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
    /// Those of them no other try would change.
    #[serde(default)]
    left_held: usize,
    /// What is found for `points` so far: written once the whole page was
    /// checked against them, all of it or nothing.
    #[serde(default)]
    kept: Vec<Kept>,
    /// The ones of `points` that change nothing on this page.
    #[serde(default)]
    held: HashSet<String>,
    /// The points whose old value the model said nothing about in a sentence.
    #[serde(default)]
    silent: HashSet<String>,
}

/// One [`Contradiction`] kept for the next turn.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Kept {
    point: String,
    hash: String,
    /// Where the sentence stands, counted from the end of the page.
    from_end: usize,
    changes: Vec<Change>,
    typed: bool,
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
    /// What is wrong in it. One with nothing to put in its place changes
    /// nothing, and neither does what else rests on the same point.
    changes: Vec<Change>,
    /// The person's own words settle it, and the answer quotes them.
    typed: bool,
}

/// Words of a sentence that are wrong, and what stands there instead.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Change {
    was: String,
    #[serde(default)]
    becomes: Option<String>,
}

impl Contradiction<'_> {
    /// Adds `other`, about the same sentence and point. Every place it calls
    /// wrong needs an answer, from either.
    fn join(&mut self, other: Self) {
        self.typed &= other.typed;
        for change in other.changes {
            match self
                .changes
                .iter_mut()
                .find(|known| known.was == change.was)
            {
                Some(known) => known.becomes = known.becomes.take().or(change.becomes),
                None => self.changes.push(change),
            }
        }
    }

    /// The same finding again.
    fn same_as(&self, other: &Self) -> bool {
        self.sentence.idx == other.sentence.idx && self.point.memory_id == other.point.memory_id
    }
}

/// What the person typed, for changing their own sentences.
#[derive(Default)]
struct Typed {
    /// The line each point comes from, by memory.
    lines: HashMap<String, TypedLine>,
    /// When each version of the page was written.
    written: HashMap<i64, i64>,
}

impl Typed {
    /// The line that decides `item`, when it was typed after the sentence was
    /// written: what they wrote on the page since is newer.
    fn decides(&self, item: &Contradiction<'_>) -> Option<&TypedLine> {
        let line = self.lines.get(&item.point.memory_id)?;
        let written = *self.written.get(&item.sentence.since_version)?;
        (item.typed && may_be_theirs(item.sentence) && line.at > written).then_some(line)
    }
}

/// What came of checking pages.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct FixReport {
    /// Sentences changed, and the page writes that did it.
    pub changed: usize,
    writes: usize,
    /// The points those writes were for.
    wrote_for: HashSet<String>,
    /// The points that contradict something, or may, and did not all land.
    open: Vec<String>,
    /// Those checked against the whole page that contradict nothing on it.
    clear: HashSet<String>,
    pub proposed: usize,
    /// Whole-page revision cards the write path staged instead of landing.
    pub staged: usize,
    /// Contradicted sentences the page refused to change, or that lost a race
    /// with another edit.
    pub left: usize,
    /// Those of `left` that were not even tried, because not everything on the
    /// page that rests on the same point could change with them.
    pub held: usize,
    /// What no other try would settle either: a line of the page or a point
    /// the model was not shown, such as one too long for it, or one with the
    /// old value it said nothing about.
    pub too_long: usize,
    /// A decision found to replace another, the other's id and their Space.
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
    /// Settled decisions not checked against the pages closest to them, and
    /// saved facts nobody looked at yet.
    pub decisions: usize,
    /// Pages whose own sources were replaced, or that are to be tried again.
    pub pages: usize,
}

/// How much [`check_next`] would check now.
pub async fn waiting(db: &MemoryDB) -> Result<Waiting, WenlanError> {
    waiting_for_reader(db, &crate::truth_contract::TruthGrant::Automatic.for_tool()).await
}

pub async fn waiting_for_reader(
    db: &MemoryDB,
    grant: &crate::truth_contract::TruthGrant,
) -> Result<Waiting, WenlanError> {
    let decisions = match decision_cursor(db).await? {
        Some(cursor) => db.count_unchecked_decisions(&cursor).await?,
        None => 0,
    };
    let facts = look_at_facts(db, Some(FACTS_TIME)).await;
    let mut pages: HashSet<String> = HashSet::new();
    for page in db
        .list_stale_pages_for(grant, "source_updated", None, None)
        .await?
    {
        if only_replaced(db, &page).await? {
            pages.insert(page.id);
        }
    }
    pages.extend(unfinished_pages(db).await?);
    let ids = pages.iter().cloned().collect::<Vec<_>>();
    let stopped = db.stopped_pages(grant, &ids).await?;
    pages.retain(|id| !stopped.contains(id));
    Ok(Waiting {
        decisions: decisions + facts + db.unnamed_decisions().await?.len(),
        pages: pages.len(),
    })
}

tokio::task_local! {
    /// Who hears of each page as soon as it is written: one decision can
    /// change several, and its check may end before the last of them.
    static TELL: Box<dyn Fn(CheckedPage) + Send + Sync>;
}

/// `check`, telling `tell` of every page that changed or got a suggestion as
/// soon as it did.
pub async fn telling<T>(
    tell: impl Fn(CheckedPage) + Send + Sync + 'static,
    check: impl std::future::Future<Output = T>,
) -> T {
    TELL.scope(Box::new(tell), Box::pin(check)).await
}

/// [`check_next`] for a conversation, which also looks at plain facts that may
/// correct a page. Automatic Steep does not, until its own test passed.
pub async fn check_next_in_chat(
    db: &MemoryDB,
    model: &dyn LlmProvider,
    knowledge_path: Option<&std::path::Path>,
) -> Result<Option<FixReport>, WenlanError> {
    // First of all, so a check of the page for something else sees them too.
    if model.corrects_sentences() {
        look_at_facts(db, None).await;
    }
    check_next(db, model, knowledge_path).await
}

/// Check the next thing that waits: a page a conversation put first, then a
/// decision that may replace an earlier one, then a settled decision against
/// the pages closest to it, then a page whose sources were replaced, then one that is
/// not finished. `None` when nothing is left.
pub async fn check_next(
    db: &MemoryDB,
    model: &dyn LlmProvider,
    knowledge_path: Option<&std::path::Path>,
) -> Result<Option<FixReport>, WenlanError> {
    if let Some(report) = Box::pin(settle_first_pages(db, model, knowledge_path)).await? {
        return Ok(Some(report));
    }
    // Only a conversation hears what else may still give the old answer.
    if TELL.try_with(|_| ()).is_ok() {
        if let Some(report) = Box::pin(link_next_unnamed_decision(db, model)).await? {
            return Ok(Some(report));
        }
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
        if let (None, Some(scope)) = (&saved.supersedes, own_place(&facts, saved.space.clone())) {
            its_space = saved.space.unwrap_or_default();
            let near = db
                .earlier_decisions(&id, &saved.content, None, &scope, CLOSEST_DECISIONS, None)
                .await?;
            for e in MemoryDB::reads_like(&saved.content, near) {
                if db.may_replace_unasked(&id, &e.source_id).await? {
                    earlier.push(e);
                }
            }
            text = saved.content;
        }
    }
    // A question nobody answered stays for the next conversation.
    let replaced = if earlier.is_empty() {
        None
    } else {
        ask_replaced(&text, &earlier, model).await?
    };
    db.checked_unnamed_decision(&id).await?;
    // One at most: a second would be forgotten whole, with nobody asked.
    if let Some(replaced) = replaced {
        let old = &earlier[replaced].source_id;
        if db
            .link_saved(&id, old, Some((&text, &earlier[replaced].content)))
            .await?
        {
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
    let answer = model
        .generate(LlmRequest {
            system_prompt: Some(
                "You check whether a new decision replaces earlier ones. Answer with JSON only."
                    .into(),
            ),
            user_prompt: question,
            max_tokens: 1_000,
            temperature: 0.0,
            label: Some("things_read_page".into()),
            timeout_secs: Some(300),
        })
        .await
        .map_err(|error| WenlanError::Llm(error.to_string()))?;
    Ok(parse_replaced(&answer, decision, earlier))
}

/// Take only the closest decision shown whose change the answer quotes.
fn parse_replaced(
    answer: &str,
    decision: &str,
    earlier: &[wenlan_types::responses::EarlierDecision],
) -> Option<usize> {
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
    parsed
        .replaced
        .into_iter()
        .filter_map(|item| {
            let at = numbered(&item.decision)?;
            let old = earlier.get(at)?;
            (has_words(&old.content, &item.was)
                && has_words(decision, &item.now)
                && !has_words(decision, &item.was)
                && !has_words(&old.content, &item.now))
            .then_some(at)
        })
        .min()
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
/// waiting. The caller holds the page (`steep::hold_for_check`).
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
    settle(db, page_id, also, model, knowledge_path, false, false).await
}

/// [`settle_page`] for a page whose sources also changed in another way than
/// by being replaced, once what they say that is new was added to it
/// ([`crate::page_catch_up`]).
pub(crate) async fn settle_changed_page(
    db: &MemoryDB,
    page_id: &str,
    model: &dyn LlmProvider,
    knowledge_path: Option<&std::path::Path>,
    asked: bool,
) -> Result<Option<FixReport>, WenlanError> {
    settle(db, page_id, &[], model, knowledge_path, true, asked).await
}

/// The page keeps its text; what it was to be checked against is kept, and not
/// asked about again until a source changes.
async fn stays_as_it_is(
    db: &MemoryDB,
    page: &Page,
    fence: &crate::db::PageFence,
    unfinished: Unfinished,
    also: &[SettledPoint],
) -> Result<Option<FixReport>, WenlanError> {
    let mut points = unfinished.points;
    for point in also {
        if !points.contains(&point.memory_id) {
            points.push(point.memory_id.clone());
        }
    }
    if points.is_empty() {
        // Nothing asks for it again until a source changes.
        if page.stale_reason.as_deref() == Some("source_updated") {
            db.set_page_refresh_blocked_reason_at_fence(&page.id, HELD, fence)
                .await?;
        }
        return Ok(None);
    }
    still_outdated(db, page, true).await?;
    let left = points.len();
    let waiting = Unfinished {
        revision: fence.source_revision,
        after: Some(AFTER_ITS_UPDATE),
        points,
        ..Unfinished::default()
    };
    set_unfinished(db, &page.id, Some(waiting)).await?;
    Ok(Some(FixReport {
        left,
        held: left,
        ..FixReport::default()
    }))
}

/// `all_changes` settles the page whatever way its sources changed; `asked`
/// is the person's own press ([`crate::page_waits`]).
#[inline(never)]
fn settle<'a>(
    db: &'a MemoryDB,
    page_id: &'a str,
    also: &'a [SettledPoint],
    model: &'a dyn LlmProvider,
    knowledge_path: Option<&'a std::path::Path>,
    all_changes: bool,
    asked: bool,
) -> futures::future::BoxFuture<'a, Result<Option<FixReport>, WenlanError>> {
    Box::pin(settle_now(
        db,
        page_id,
        also,
        model,
        knowledge_path,
        all_changes,
        asked,
    ))
}

async fn settle_now(
    db: &MemoryDB,
    page_id: &str,
    also: &[SettledPoint],
    model: &dyn LlmProvider,
    knowledge_path: Option<&std::path::Path>,
    all_changes: bool,
    asked: bool,
) -> Result<Option<FixReport>, WenlanError> {
    let claims = db.steep_leases().claims_at_check(page_id);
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
    let unfinished = begin(db, page_id).await?;
    if !asked && page.stale_reason.is_some() {
        let waits = crate::page_waits::waits(db, &page).await?;
        if waits.is_some_and(crate::page_waits::Waits::whole_page) {
            return stays_as_it_is(db, &page, &fence, unfinished, also).await;
        }
    }
    let mut points = Vec::new();
    // Whether checking the points brings the page up to date, and whether
    // something else would still be out of date then.
    let mut settles = false;
    let mut stays = false;
    let mut unsure = Vec::new();
    if page.stale_reason.as_deref() == Some("source_updated") {
        let changed = changed_sources(db, &page, asked).await?;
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
            unsure = changed.may_correct;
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
            if still_its_to_say(db, &page, &memory).await?
                && !outdated_fact(db, &page, &memory).await?
            {
                add_point(&mut points, point(db, memory).await?);
            }
        }
    }
    for extra in also {
        add_point(&mut points, extra.clone());
    }
    // What is open is asked about once for each text of the page by itself, and
    // with whatever else is checked: that may change the very same sentence.
    let asked_at = all_open(db).await?.remove(page_id).map(|o| o.revision);
    // A rewrite that waits for the person's answer may settle it: until then
    // nobody is asked, and nothing is marked for it.
    let answer_waits = db.page_update_waits(page_id).await?;
    let ask_open = asked || !points.is_empty() || asked_at != Some(fence.source_revision);
    if ask_open && !answer_waits {
        for id in open_points(db, &page).await? {
            if let Some(memory) = db.get_memory_detail(&id).await? {
                add_point(&mut points, point(db, memory).await?);
            }
        }
    }
    // What it waited for may have been forgotten since: then nothing is left
    // to check.
    let forgotten = settles && !unfinished.points.is_empty();
    if points.is_empty() && !forgotten {
        return Ok(None);
    }
    let ids: Vec<String> = points.iter().map(|p| p.memory_id.clone()).collect();
    // The same question about the same text gets the same answer.
    let before = points.len();
    if unfinished.revision == fence.source_revision {
        points.retain(|p| !unfinished.asked.contains(&p.memory_id));
    }
    let known = before - points.len();
    if known > 0 && points.is_empty() {
        let held = settles || page.stale_reason.is_none();
        still_outdated(db, &page, held).await?;
        let again = Unfinished {
            first: false,
            after: (!held).then_some(AFTER_ITS_UPDATE),
            ..unfinished
        };
        set_unfinished(db, page_id, Some(again)).await?;
        return Ok(held.then(|| FixReport {
            left: known,
            held: known,
            ..FixReport::default()
        }));
    }
    let rewrites = !settles && page.stale_reason.as_deref() == Some("source_updated");
    // Kept with the page as read here, so a source that changes during the
    // check starts another.
    let mut revision = fence.source_revision;
    let so_far = unfinished.so_far.clone();
    let checked = check_page(db, &page, &points, so_far, model, knowledge_path, claims).await;
    if db.steep_leases().claims_of(page_id) != claims {
        // An AI tool rewrites it, or did: nothing here says how the page is
        // now. It is checked against the points in a while, as if for the
        // first time: nothing failed.
        let again = Unfinished {
            revision,
            points: ids,
            ..Unfinished::default()
        };
        try_again(db, page_id, again).await?;
        return Ok(Some(checked.unwrap_or_default()));
    }
    let report = match checked {
        Ok(mut report) => {
            report.left += known;
            report.held += known;
            report
        }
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
    let title_left = title_left(db, &page).await?;
    // Each write that landed moved the page on by one version and one source
    // revision; any other change since the fence keeps it waiting.
    let landed = i64::try_from(report.writes).unwrap_or(0);
    revision += landed;
    let settled = report.clear.union(&report.wrote_for).cloned().collect();
    set_open(
        db,
        page_id,
        &report.open,
        &settled,
        (!answer_waits).then_some(revision),
    )
    .await?;
    let open = !answer_waits && !open_points(db, &page).await?.is_empty();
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
            ..Unfinished::default()
        };
        set_unfinished(db, page_id, Some(rest)).await?;
    } else if report.left > 0 {
        // It still says what a decision contradicts, whatever landed. One that
        // waits for its ordinary rewrite still gets that.
        let held = settles || page.stale_reason.is_none();
        still_outdated(db, &page, held).await?;
        // Where the page also waits for its ordinary update, that would forget
        // the points: they are tried again after it.
        if report.left == report.held {
            // Asking again gives the same: it waits for an AI tool that reads
            // the whole page.
            let left = Unfinished {
                revision,
                asked: ids.clone(),
                points: ids,
                after: (!held).then_some(AFTER_ITS_UPDATE),
                ..Unfinished::default()
            };
            set_unfinished(db, page_id, Some(left)).await?;
        } else {
            let again = Unfinished {
                revision,
                points: ids,
                tries: unfinished.tries,
                ..Unfinished::default()
            };
            try_again(db, page_id, again).await?;
        }
        if rewrites && !report.did_something() {
            return Ok(None);
        }
    } else if settles
        && (stays
            || report.too_long > 0
            || title_left
            || open
            || !still_open(db, page_id, &unsure, &report).await?.is_empty()
            || crate::steep::says_what_was_cut(db, page_id).await?)
    {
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
        if page.stale_reason.is_none() && (title_left || open || report.too_long > 0) {
            // The title, or a line that was not shown, may say the old thing.
            still_outdated(db, &page, true).await?;
            leave(db, page_id, revision, ids).await?;
        } else {
            finished(db, page_id).await?;
        }
    }
    if report.writes > 0 {
        if let Some(now) = db.get_page(page_id).await? {
            // Links to a heading that changed follow it.
            let space = crate::space_context::normalize_unfiled_space(now.space.clone());
            let scope = space.map_or(ReadScope::Uncategorized, ReadScope::Space);
            crate::post_write::update_links_to_renamed_headings(
                db,
                page_id,
                &page.content,
                &now.content,
                &scope,
                knowledge_path,
            )
            .await;
        }
    }
    Ok(Some(report))
}

/// The facts that may correct the page and changed nothing on it: what they
/// say is not there yet.
async fn still_open(
    db: &MemoryDB,
    page_id: &str,
    facts: &[String],
    report: &FixReport,
) -> Result<Vec<String>, WenlanError> {
    let mut open = facts.to_vec();
    open.retain(|id| !report.wrote_for.contains(id));
    if !open.is_empty() {
        if let Some(now) = db.get_page(page_id).await? {
            // Written in an earlier turn.
            open.retain(|id| !now.citations.iter().any(|cited| cited.locator == *id));
            // Another one said the same, and the page has it from there.
            if report.writes > 0 {
                let mut unsaid = Vec::new();
                for id in open {
                    let fact = db.get_memory_detail(&id).await?;
                    if fact.is_some_and(|fact| {
                        crate::db::source_lines::may_correct(&now.content, &fact.content)
                    }) {
                        unsaid.push(id);
                    }
                }
                open = unsaid;
            }
        }
    }
    Ok(open)
}

/// Whether the heading that repeated the page's title changed, and the title
/// still says the old thing. Kept until the title or that heading changes: a
/// later check finds nothing more to correct.
async fn title_left(db: &MemoryDB, before: &Page) -> Result<bool, WenlanError> {
    let repeats = |content: &str| {
        let first = content.lines().find(|line| !line.trim().is_empty());
        let heading = first.and_then(|line| line.strip_prefix('#'));
        heading.is_some_and(|line| {
            let line = crate::citations::strip_markers(line);
            line.trim_start_matches('#').trim() == before.title.trim()
        })
    };
    let key = format!("{OLD_TITLE_KEY}{}", before.id);
    let known = db.get_app_metadata(&key).await?;
    let left = known.is_some_and(|title| title == before.title) || repeats(&before.content);
    let now = db.get_page(&before.id).await?;
    let left = left && now.is_some_and(|now| !repeats(&now.content));
    let keep = if left { before.title.as_str() } else { "" };
    if db.get_app_metadata(&key).await?.unwrap_or_default() != keep {
        db.set_app_metadata(&key, keep).await?;
    }
    Ok(left)
}

/// Whether the page has newer word than this memory on what it says, so it has
/// nothing to correct there: a source that stands says something about the same
/// thing and is newer, or none does and the page is. The day a page was last
/// written tells nothing: a typo corrected is no newer word. A settled
/// decision always has something to correct: those are checked in order of day.
async fn outdated_fact(
    db: &MemoryDB,
    page: &Page,
    memory: &wenlan_types::memory::MemoryItem,
) -> Result<bool, WenlanError> {
    if memory.supersedes.is_some() || db.is_settled(&memory.source_id).await? {
        return Ok(false);
    }
    let written = db.first_written(&memory.source_id).await?;
    let mut others = page.source_memory_ids.clone();
    others.retain(|id| *id != memory.source_id);
    let texts = db.get_refresh_source_contents_by_ids(&others).await?;
    // One already on the page came there after it was made.
    let mut told = others.len() < page.source_memory_ids.len()
        && page.citations.iter().any(|c| c.locator == memory.source_id);
    for (id, text) in texts {
        if !crate::db::source_lines::same_thing(&text, &memory.content) {
            continue;
        }
        let source = db.get_memory_detail(&id).await?;
        if source.is_none_or(|source| source.last_modified > written) {
            return Ok(true);
        }
        told = true;
    }
    let made = chrono::DateTime::parse_from_rfc3339(&page.created_at);
    Ok(!told && made.is_ok_and(|made| made.timestamp() > written))
}

/// `found` are open on the page from now on, and those of `settled` that are
/// not among them no longer are. `asked_at`: the source revision they were
/// asked about at, when they were.
pub(crate) async fn set_open(
    db: &MemoryDB,
    page_id: &str,
    found: &[String],
    settled: &HashSet<String>,
    asked_at: Option<i64>,
) -> Result<(), WenlanError> {
    let _one = ONE_AT_A_TIME.lock().await;
    let mut all = all_open(db).await?;
    let before = all.get(page_id).cloned();
    let mut now = before.clone().unwrap_or_default();
    now.points.retain(|id| !settled.contains(id));
    now.points.extend(found.iter().cloned());
    now.revision = asked_at.unwrap_or(now.revision);
    let now = (!now.points.is_empty()).then_some(now);
    if now == before {
        return Ok(());
    }
    match now {
        Some(now) => all.insert(page_id.to_string(), now),
        None => all.remove(page_id),
    };
    db.set_app_metadata(OPEN_KEY, &serde_json::to_string(&all)?)
        .await
}

async fn all_open(db: &MemoryDB) -> Result<BTreeMap<String, Open>, WenlanError> {
    Ok(db
        .get_app_metadata(OPEN_KEY)
        .await?
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default())
}

/// The memories the page was found to contradict that did not all land. Who
/// reads the page against its sources next is shown them too, and can't call
/// it still accurate without them.
pub(crate) async fn open_points(db: &MemoryDB, page: &Page) -> Result<Vec<String>, WenlanError> {
    let mut shown = Vec::new();
    let open = all_open(db).await?.remove(&page.id).unwrap_or_default();
    for id in open.points {
        let Some(memory) = db.get_memory_detail(&id).await? else {
            continue;
        };
        if !db.memory_stands(&id).await?
            || !still_its_to_say(db, page, &memory).await?
            || outdated_fact(db, page, &memory).await?
        {
            continue;
        }
        shown.push(id);
    }
    Ok(shown)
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
    /// A memory was put on the page since and is not added.
    new_detail: bool,
    /// Those of them about something the page says, which they may correct:
    /// only a check of the sentences tells.
    may_correct: Vec<String>,
    /// Nothing but that happened.
    pub(crate) only_new_detail: bool,
}

impl ChangedSources {
    /// Whether the page is still out of date once every memory here was added
    /// and checked.
    pub(crate) fn incomplete(&self) -> bool {
        self.unreadable || self.gone || self.documents || self.unexplained || self.new_detail
    }
}

/// Links made because a memory looked like the page's subject, not because
/// someone chose the page for it.
const MATCHED: [&str; 4] = [
    "steep_attach",
    "detect_attach",
    "distill_attach",
    "distill_partial_overlap",
];

///
/// Unless the person `asked`, a memory put on the page since that is no
/// decision is not added: the page waits (UX-ASK-10), unless it may correct
/// something the page says.
pub(crate) async fn changed_sources(
    db: &MemoryDB,
    page: &Page,
    asked: bool,
) -> Result<ChangedSources, WenlanError> {
    let more = asked || crate::page_waits::more_pages(db).await?;
    let compiled = compiled_at(page);
    let facts = space_facts().await?;
    let mut points = Vec::new();
    let mut only_replaced = true;
    let mut replacements = 0;
    let mut unreadable = false;
    let (mut gone, mut edited, mut documents) = (false, false, false);
    let mut to_add: Vec<crate::page_catch_up::SourceToAdd> = Vec::new();
    let (mut new_detail, mut only_new_detail) = (false, true);
    let mut may_correct = Vec::new();
    let mut explained = page.sources_updated_count <= 0;
    let put_there = all_changed(db).await?.remove(&page.id).unwrap_or_default();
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
        // On hold, replaced or archived: it adds nothing, and the page waits.
        if is_memory && !db.memory_stands(id).await? {
            gone = true;
            continue;
        }
        // Put on the page after it was written, and not changed since.
        let joined = !gained
            && evidence.iter().any(|edge| {
                edge.locator.as_deref() == Some(id.as_str())
                    && edge.linked_at > compiled
                    && edge.linked_at >= memory.last_modified
            });
        let matched = !page.citations.iter().any(|cited| cited.locator == *id)
            && evidence.iter().any(|edge| {
                edge.locator.as_deref() == Some(id.as_str())
                    && edge
                        .link_reason
                        .as_deref()
                        .is_some_and(|reason| MATCHED.contains(&reason))
            });
        if (memory.last_modified < compiled && !joined) || gained {
            continue;
        }
        if db.source_correction_seen(&page.id, id).await? {
            continue;
        }
        let decision = memory.memory_type.as_deref() == Some("decision");
        if joined
            && !decision
            && (page.citations.iter().any(|cited| cited.locator == *id)
                || put_there.iter().any(|(memory, _)| memory == id))
        {
            // A check of the sentences put it there, with what it says. A
            // heading cites nothing.
            explained = true;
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
                matched,
            });
        }
        // A decision goes in, unless nobody settled it and the page has newer word.
        let about = crate::db::source_lines::may_correct(&page.content, &memory.content);
        let stays_out = if about {
            outdated_fact(db, page, &memory).await?
        } else {
            !decision
        };
        if joined && never_said && !more && stays_out {
            to_add.retain(|source| source.id != memory.source_id);
            new_detail = true;
            continue;
        }
        if joined && never_said && !decision && !more {
            to_add.retain(|source| source.id != memory.source_id);
            may_correct.push(memory.source_id.clone());
        }
        only_new_detail = false;
        points.push(point(db, memory).await?);
    }
    only_new_detail &= new_detail && !gone && !unreadable;
    // More changes than replacements: one also changed in its own words.
    let changes = usize::try_from(page.sources_updated_count).unwrap_or(0);
    only_replaced &= replacements > 0 && !unreadable && changes <= replacements;
    if only_replaced {
        // The others did not change, or the sentence check brings them in.
        to_add.retain(|source| source.put_on_since);
        only_replaced = to_add.is_empty();
    }
    let mut unexplained = !explained && points.is_empty() && !unreadable && !gone;
    if unexplained {
        // Put on hold and released since: every change is accounted for, and
        // none of them changed what a source says.
        let mut holds = 0;
        for id in &page.source_memory_ids {
            holds += db.holds_changed_since(id, compiled).await?;
        }
        unexplained = holds != page.sources_updated_count;
    }
    Ok(ChangedSources {
        unexplained,
        new_detail,
        may_correct,
        only_new_detail,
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
        && own_place(&facts, page.space.clone()).is_some()
        && same_place(db, page.space.as_deref(), memory.space.as_deref()).await)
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

/// Old sentences back on this page whose newer decision still stands in its Space.
pub async fn undone_changes(db: &MemoryDB, page: &Page) -> Result<Vec<UndoneChange>, WenlanError> {
    let Some(changed) = all_changed(db).await?.remove(&page.id) else {
        return Ok(Vec::new());
    };
    let on_page: HashMap<_, _> = crate::authorship::sentence_units(&page.content)
        .into_iter()
        .map(|unit| (unit.hash, unit.text))
        .collect();
    let scope = crate::sentences::page_scope(page);
    let mut undone = Vec::new();
    for (memory_id, hash) in changed {
        let Some(sentence) = on_page.get(&hash) else {
            continue;
        };
        if !db.memory_stands(&memory_id).await? {
            continue;
        }
        if let Some(memory) = db.get_memory_detail_scoped(&memory_id, &scope).await? {
            undone.push(UndoneChange {
                sentence: sentence.clone(),
                memory_id,
                decision: memory.content,
            });
        }
    }
    Ok(undone)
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
    // What came in while the page was checked still waits, whatever the check
    // of the others came to.
    let known = all.remove(page_id).unwrap_or_default();
    let unfinished = if known.fresh.is_empty() {
        unfinished
    } else {
        let mut waits = unfinished.unwrap_or(Unfinished {
            revision: known.revision,
            ..Unfinished::default()
        });
        for point in &known.fresh {
            if !waits.points.contains(point) {
                waits.points.push(point.clone());
            }
        }
        Some(Unfinished {
            tries: known.tries,
            after: known.after,
            first: known.first,
            fresh: known.fresh,
            ..waits
        })
    };
    if let Some(mut unfinished) = unfinished {
        // Undone while the page was checked: nothing waits for it any more.
        let mut undone = Vec::new();
        for id in &unfinished.points {
            if db.forgotten_version(id).await?.is_some() {
                undone.push(id.clone());
            }
        }
        if !stops_waiting(&mut unfinished, &undone) {
            all.insert(page_id.to_string(), unfinished);
        }
    }
    db.set_app_metadata(UNFINISHED_KEY, &serde_json::to_string(&all)?)
        .await
}

/// Take these memories off what a page waits for. `true` when it waited for
/// nothing else.
fn stops_waiting(waits: &mut Unfinished, undone: &[String]) -> bool {
    let gone = |id: &String| undone.contains(id);
    if !waits.points.iter().any(gone) {
        return false;
    }
    for points in [&mut waits.points, &mut waits.fresh, &mut waits.asked] {
        points.retain(|id| !gone(id));
    }
    // What a check found so far may be about them.
    waits.so_far = None;
    waits.points.is_empty()
}

/// No page waits to be checked against these memories any more.
pub(crate) async fn stop_waiting_for(db: &MemoryDB, undone: &[String]) -> Result<(), WenlanError> {
    let _one = ONE_AT_A_TIME.lock().await;
    let mut all = all_unfinished(db).await?;
    all.retain(|_, waits| !stops_waiting(waits, undone));
    db.set_app_metadata(UNFINISHED_KEY, &serde_json::to_string(&all)?)
        .await
}

/// What the page waits for, now that a check of it begins.
async fn begin(db: &MemoryDB, page_id: &str) -> Result<Unfinished, WenlanError> {
    let _one = ONE_AT_A_TIME.lock().await;
    let mut all = all_unfinished(db).await?;
    let Some(waits) = all.get_mut(page_id) else {
        return Ok(Unfinished::default());
    };
    let begun = !waits.fresh.is_empty();
    waits.fresh.clear();
    let waits = waits.clone();
    if begun {
        db.set_app_metadata(UNFINISHED_KEY, &serde_json::to_string(&all)?)
            .await?;
    }
    Ok(waits)
}

/// Have the page wait for this decision too: `first`, ahead of everything
/// else, or in a while.
async fn wait_for(
    db: &MemoryDB,
    page_id: &str,
    decision: &str,
    first: bool,
) -> Result<(), WenlanError> {
    let _one = ONE_AT_A_TIME.lock().await;
    let mut all = all_unfinished(db).await?;
    let waits = all.entry(page_id.to_string()).or_default();
    for points in [&mut waits.points, &mut waits.fresh] {
        if !points.iter().any(|id| id == decision) {
            points.push(decision.to_string());
        }
    }
    waits.tries = u32::from(!first);
    waits.after = Some(if first {
        0
    } else {
        chrono::Utc::now().timestamp() + 600
    });
    waits.first = first;
    db.set_app_metadata(UNFINISHED_KEY, &serde_json::to_string(&all)?)
        .await
}

/// Have the page checked against a plain fact, after what goes first.
async fn wait_for_fact(db: &MemoryDB, page_id: &str, fact: &str) -> Result<(), WenlanError> {
    let _one = ONE_AT_A_TIME.lock().await;
    let mut all = all_unfinished(db).await?;
    let waits = all.entry(page_id.to_string()).or_default();
    for points in [&mut waits.points, &mut waits.fresh] {
        if !points.iter().any(|id| id == fact) {
            points.push(fact.to_string());
        }
    }
    if waits.after != Some(AFTER_ITS_UPDATE) {
        waits.after = Some(0);
        waits.tries = 0;
    }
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
        first: false,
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
    set_open(db, page_id, &[], &HashSet::new(), Some(revision)).await?;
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

/// A page that was looked at after its update, and had nothing to check: what
/// it waited for is gone, or it waits for another update.
async fn nothing_to_check(db: &MemoryDB, page_id: &str) -> Result<(), WenlanError> {
    let known = all_unfinished(db).await?.remove(page_id);
    let Some(known) = known.filter(|known| known.after == Some(AFTER_ITS_UPDATE)) else {
        return Ok(());
    };
    let page = db.get_page(page_id).await?;
    let Some(page) = page.filter(|page| page.status == "active") else {
        return finished(db, page_id).await;
    };
    if crate::truth_adapter::page_write_permit(db, page_id)
        .await?
        .is_none()
    {
        return Ok(());
    }
    if page.stale_reason.is_none() {
        return finished(db, page_id).await;
    }
    let revision = db.get_page_source_revision(page_id).await?;
    let again = Unfinished { revision, ..known };
    set_unfinished(db, page_id, Some(again)).await
}

async fn finished(db: &MemoryDB, page_id: &str) -> Result<(), WenlanError> {
    set_unfinished(db, page_id, None).await
}

/// Whether [`settle_next_replaced_page`] settles this outdated page: its
/// sources were only replaced.
async fn only_replaced(db: &MemoryDB, page: &Page) -> Result<bool, WenlanError> {
    Ok(page.refresh_blocked_reason.is_none()
        && changed_sources(db, page, false).await?.only_replaced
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
        let Some(_hold) = crate::steep::hold_for_check(db, &page.id) else {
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
        let Some(_hold) = crate::steep::hold_for_check(db, id) else {
            continue;
        };
        match Box::pin(settle_page(db, id, &[], model, knowledge_path)).await? {
            Some(report) => return Ok(Some(report)),
            // Tried and to be tried again: it also waits for a rewrite.
            None if due_later(db, id, now).await? => nothing_to_check(db, id).await?,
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
    let mut renamed = Vec::new();
    for page in &stuck {
        let key = format!("{OLD_TITLE_KEY}{}", page.id);
        let title = db.get_app_metadata(&key).await?.unwrap_or_default();
        if !title.is_empty() && title != page.title {
            // What it waited for came: checked once more, with all it waits for.
            db.set_app_metadata(&key, "").await?;
            check_again(db, &page.id).await?;
            renamed.push(page.id.clone());
        }
    }
    let stuck: Vec<String> = stuck.into_iter().map(|page| page.id).collect();
    let mut waiting: Vec<String> = Vec::new();
    for (id, unfinished) in &all {
        if unfinished.after == Some(AFTER_ITS_UPDATE) {
            let Some(page) = db.get_page(id).await? else {
                finished(db, id).await?;
                continue;
            };
            let waits = page.stale_reason.is_some();
            let revision = db.get_page_source_revision(id).await?;
            if !waits || revision != unfinished.revision {
                waiting.push(id.clone());
            }
        } else if unfinished.after.is_some_and(|after| after <= now) {
            waiting.push(id.clone());
        } else if unfinished.after.is_none() && !stuck.contains(id) {
            finished(db, id).await?;
        }
    }
    for id in stuck {
        let revision = db.get_page_source_revision(&id).await?;
        if renamed.contains(&id) || all.get(&id).is_none_or(|u| u.revision != revision) {
            waiting.push(id);
        }
    }
    // A page that something is open on is not up to date, whatever made it so.
    for (id, open) in all_open(db).await? {
        let Some(page) = db.get_page(&id).await? else {
            set_open(db, &id, &[], &open.points.into_iter().collect(), None).await?;
            continue;
        };
        if page.status != "active"
            || page.stale_reason.is_some()
            || all.get(&id).is_some_and(|u| u.after.is_some())
            || open_points(db, &page).await?.is_empty()
            || db.page_update_waits(&id).await?
        {
            continue;
        }
        if db.get_page_source_revision(&id).await? == open.revision {
            still_outdated(db, &page, true).await?;
            leave(db, &id, open.revision, open.points.into_iter().collect()).await?;
        } else if !waiting.contains(&id) {
            waiting.push(id);
        }
    }
    Ok(waiting)
}

/// Mark where the pass over what is saved starts, unless it is under way: what
/// is saved from now on is checked, whoever asks first.
pub async fn start_here(db: &MemoryDB) -> Result<(), WenlanError> {
    decision_cursor(db).await.map(|_| ())
}

/// Where the pass over settled decisions is. `None` the first time, which
/// marks where it starts.
async fn decision_cursor(db: &MemoryDB) -> Result<Option<DecisionCursor>, WenlanError> {
    let cursor: Option<DecisionCursor> = db
        .get_app_metadata(DECISION_CURSOR_KEY)
        .await?
        .and_then(|raw| serde_json::from_str(&raw).ok());
    let start = cursor.clone().unwrap_or_else(|| DecisionCursor {
        at: chrono::Utc::now().timestamp(),
        id: String::new(),
    });
    let kept = serde_json::to_string(&start)?;
    if cursor.is_none() {
        db.set_app_metadata(DECISION_CURSOR_KEY, &kept).await?;
    }
    // Automatic Steep moves on without looking at plain facts: they are still
    // looked at from here.
    if db.get_app_metadata(FACT_CURSOR_KEY).await?.is_none() {
        db.set_app_metadata(FACT_CURSOR_KEY, &kept).await?;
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
    let Some(mut cursor) = decision_cursor(db).await? else {
        return Ok(None);
    };
    // One the person said yes to after the pass had gone by it comes first.
    if let Some(id) = db.next_confirmed_decision().await? {
        let report = fix_closest_pages(db, &id, model, knowledge_path).await?;
        db.checked_confirmed_decision(&id).await?;
        return Ok(Some(report));
    }
    let next = loop {
        let Some(next) = db.next_settled_decision(&cursor).await? else {
            return Ok(None);
        };
        if !db.take_checked_ahead(&next).await? {
            break next;
        }
        db.set_app_metadata(DECISION_CURSOR_KEY, &serde_json::to_string(&next)?)
            .await?;
        cursor = next;
    };
    let report = fix_closest_pages(db, &next.id, model, knowledge_path).await?;
    db.set_app_metadata(DECISION_CURSOR_KEY, &serde_json::to_string(&next)?)
        .await?;
    Ok(Some(report))
}

/// [`note_facts`], which nothing else waits for: it needs the embedding model.
async fn look_at_facts(db: &MemoryDB, time: Option<std::time::Duration>) -> usize {
    note_facts(db, time).await.unwrap_or_else(|error| {
        log::info!("[contradiction-fix] saved facts are looked at later: {error}");
        0
    })
}

/// Have each plain fact saved since the last time wait on the pages it may
/// correct (UX-ASK-10): those close to it in its Space that say something about
/// the same thing and have no newer word on it. No model is asked here, and a
/// decision never waits for these. Stops once `time` is up and says how many
/// are left; the next call goes on from there.
async fn note_facts(
    db: &MemoryDB,
    time: Option<std::time::Duration>,
) -> Result<usize, WenlanError> {
    // The first time from where the pass over decisions is, once that began.
    let kept = match db.get_app_metadata(FACT_CURSOR_KEY).await? {
        Some(kept) => Some(kept),
        None => db.get_app_metadata(DECISION_CURSOR_KEY).await?,
    };
    let kept = kept.and_then(|raw| serde_json::from_str::<DecisionCursor>(&raw).ok());
    let Some(mut cursor) = kept else {
        return Ok(0);
    };
    let began = std::time::Instant::now();
    let facts = space_facts().await?;
    while time.is_none_or(|time| began.elapsed() < time) {
        let Some(next) = db.next_saved_fact(&cursor).await? else {
            return Ok(0);
        };
        if let Some(memory) = db.get_memory_detail(&next.id).await? {
            for page in closest_pages(db, &facts, &memory).await? {
                if crate::db::source_lines::may_correct(&page.content, &memory.content)
                    && !outdated_fact(db, &page, &memory).await?
                {
                    wait_for_fact(db, &page.id, &next.id).await?;
                }
            }
        }
        db.set_app_metadata(FACT_CURSOR_KEY, &serde_json::to_string(&next)?)
            .await?;
        cursor = next;
    }
    db.count_saved_facts(&cursor).await
}

/// The closest pages in the memory's own Space, and any of the next ones that
/// say something about the same thing. Not one that cites it: it already
/// followed it, or waits to.
async fn closest_pages(
    db: &MemoryDB,
    facts: &SpaceFacts,
    memory: &wenlan_types::memory::MemoryItem,
) -> Result<Vec<Page>, WenlanError> {
    let Some(place) = own_place(facts, memory.space.clone()) else {
        return Ok(Vec::new());
    };
    let mut pages = db
        .search_pages_for(
            &memory.content,
            PAGES_IN_ALL,
            None,
            &place,
            crate::db::PageReader::Internal,
            &crate::truth_contract::TruthGrant::Automatic.for_tool(),
        )
        .await?;
    let mut at = 0;
    pages.retain(|page| {
        at += 1;
        let close = at <= CLOSEST_PAGES
            || crate::db::source_lines::may_correct(&page.content, &memory.content);
        close && !page.source_memory_ids.contains(&memory.source_id) && !not_for_it(facts, page)
    });
    Ok(pages)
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
    let Some(memory) = db.get_memory_detail(decision).await? else {
        return Ok(report);
    };
    // Keyword-only results cannot finish the closest-page pass. Leave its
    // cursor here while the caller checks pages that cite the old decision.
    if !db.embedder_ready() {
        return Err(WenlanError::Embedding("embedding_model_unavailable".into()));
    }
    let pages = closest_pages(db, &space_facts().await?, &memory).await?;
    let points = [point(db, memory).await?];
    for page in pages {
        let Some(_hold) = crate::steep::hold_for_check(db, &page.id) else {
            // Someone is writing it just now.
            wait_for(db, &page.id, decision, false).await?;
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

/// A page a decision it does not cite never reaches.
fn not_for_it(facts: &SpaceFacts, page: &Page) -> bool {
    facts.shared_alone(&page.id)
        || page.status != "active"
        || !crate::truth_contract::TruthGrant::Automatic
            .for_tool()
            .allows_page(&page.content)
}

/// Put the pages of a decision that just took another one's place ahead of all
/// that waits: the ones that rest on the earlier decision first, then the
/// closest in its Space. Their ids, in that order; empty when it replaced
/// nothing or no longer stands. From here on the pages carry the decision, so
/// a conversation that goes away loses none of them.
pub async fn put_first(db: &MemoryDB, decision: &str) -> Result<Vec<String>, WenlanError> {
    put_first_except(db, decision, &[]).await
}

pub(crate) async fn put_first_except(
    db: &MemoryDB,
    decision: &str,
    excluded_pages: &[String],
) -> Result<Vec<String>, WenlanError> {
    let Some(settled) = db.decision_that_replaced(decision).await? else {
        return Ok(Vec::new());
    };
    look_at_facts(db, Some(FACTS_TIME)).await;
    let facts = space_facts().await?;
    let Some(memory) = db.get_memory_detail(decision).await? else {
        return Ok(Vec::new());
    };
    let mut pages: Vec<Page> = Vec::new();
    for id in db.pages_from_replaced(decision).await? {
        pages.extend(
            db.get_page(&id)
                .await?
                .filter(|page| !not_for_it(&facts, page)),
        );
    }
    let full_search = db.embedder_ready();
    if let Some(place) = own_place(&facts, memory.space.clone()) {
        let close = db
            .search_pages_for(
                &memory.content,
                PAGES_IN_ALL,
                None,
                &place,
                crate::db::PageReader::Internal,
                &crate::truth_contract::TruthGrant::Automatic.for_tool(),
            )
            .await?;
        for page in close {
            if pages.len() < PAGES_IN_ALL && !pages.iter().any(|known| known.id == page.id) {
                pages.push(page);
            }
        }
    }
    let mut first = Vec::new();
    for page in pages {
        if excluded_pages.contains(&page.id) {
            continue;
        }
        // One that cites it and is up to date followed it already.
        let followed =
            page.stale_reason.is_none() && page.source_memory_ids.iter().any(|id| id == decision);
        if followed || not_for_it(&facts, &page) || !still_its_to_say(db, &page, &memory).await? {
            continue;
        }
        wait_for(db, &page.id, decision, true).await?;
        first.push(page.id);
    }
    // A keyword-only search leaves the closest pages for the ordinary pass.
    if full_search {
        db.checked_ahead(&settled).await?;
    }
    Ok(first)
}

/// Check one page [`put_first`] put ahead. `false` when it no longer waits for
/// that, or someone is writing it.
pub async fn settle_first_page(
    db: &MemoryDB,
    page_id: &str,
    model: &dyn LlmProvider,
    knowledge_path: Option<&std::path::Path>,
) -> Result<Option<FixReport>, WenlanError> {
    let waits = |all: &AllUnfinished| all.get(page_id).is_some_and(|waiting| waiting.first);
    if !model.corrects_sentences() || !waits(&all_unfinished(db).await?) {
        return Ok(None);
    }
    let Some(_hold) = crate::steep::hold_for_check(db, page_id) else {
        return Ok(None);
    };
    begin(db, page_id).await?;
    let report = Box::pin(settle_page(db, page_id, &[], model, knowledge_path)).await?;
    // Nothing could be checked now: it waits like any other.
    if let Some(waiting) = all_unfinished(db).await?.remove(page_id) {
        if waiting.first && waiting.fresh.is_empty() {
            try_again(db, page_id, waiting).await?;
        }
    }
    Ok(report)
}

/// The next page [`put_first`] put ahead and no conversation got to.
async fn settle_first_pages(
    db: &MemoryDB,
    model: &dyn LlmProvider,
    knowledge_path: Option<&std::path::Path>,
) -> Result<Option<FixReport>, WenlanError> {
    let all = all_unfinished(db).await?;
    for (page_id, _) in all.iter().filter(|(_, waiting)| waiting.first) {
        if let Some(report) = settle_first_page(db, page_id, model, knowledge_path).await? {
            return Ok(Some(report));
        }
    }
    Ok(None)
}

/// The pages still to be checked against this decision.
pub async fn waiting_for(
    db: &MemoryDB,
    decision: &str,
) -> Result<Vec<wenlan_types::steep::WaitingPage>, WenlanError> {
    let mut waits = Vec::new();
    for (page_id, unfinished) in all_unfinished(db).await? {
        if !unfinished.points.iter().any(|id| id == decision) {
            continue;
        }
        if let Some(page) = db.get_page(&page_id).await? {
            if !crate::truth_contract::TruthGrant::Automatic
                .for_tool()
                .allows_page(&page.content)
            {
                continue;
            }
            waits.push(wenlan_types::steep::WaitingPage {
                page_id,
                title: page.title,
                tried: !unfinished.first,
            });
        }
    }
    Ok(waits)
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
    #[cfg(test)]
    if SHARED
        .try_with(|shared| shared.load(std::sync::atomic::Ordering::SeqCst))
        .unwrap_or(false)
    {
        return Ok(SpaceFacts::spaces_unreadable());
    }
    tokio::task::spawn_blocking(SpaceFacts::here)
        .await
        .map_err(|e| WenlanError::Generic(format!("read the sharing settings: {e}")))
}

/// Where the other pages are that a decision or page of `space` goes with: its
/// Space, or the ones in no Space, which nobody else reads. `None` in a shared
/// Space, where a page is changed only by what it cites.
fn own_place(facts: &SpaceFacts, space: Option<String>) -> Option<ReadScope> {
    match crate::space_context::normalize_unfiled_space(space) {
        None => Some(ReadScope::Uncategorized),
        Some(space) => (facts.is_shared(&space) == Some(false)).then_some(ReadScope::Space(space)),
    }
}

/// Whether both are in one Space, or both in none.
pub(crate) async fn same_place(db: &MemoryDB, a: Option<&str>, b: Option<&str>) -> bool {
    let filed = |space: Option<&str>| {
        crate::space_context::normalize_unfiled_space(space.map(str::to_string))
    };
    match (filed(a), filed(b)) {
        (None, None) => true,
        (a, b) => crate::sentences::same_space(db, a.as_deref(), b.as_deref()).await,
    }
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
    let Some(place) = own_place(&facts, page.space.clone()) else {
        return Ok(Vec::new());
    };
    let settled = db
        .settled_decisions_since(&place, compiled_at(page))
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
            &place,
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
    let claims = db.steep_leases().claims_of(&page.id);
    check_page(db, page, points, None, model, knowledge_path, claims).await
}

/// [`fix_page`], going on from where an earlier check of this page stopped. It
/// writes nothing once an AI tool claimed the page more than `claims` times.
///
/// Boxed here and not by its callers: a debug build keeps room for the whole
/// future on the stack of whoever makes it, all through the check.
#[inline(never)]
fn check_page<'a>(
    db: &'a MemoryDB,
    page: &'a Page,
    points: &'a [SettledPoint],
    so_far: Option<SoFar>,
    model: &'a dyn LlmProvider,
    knowledge_path: Option<&'a std::path::Path>,
    claims: u64,
) -> futures::future::BoxFuture<'a, Result<FixReport, WenlanError>> {
    Box::pin(check_page_now(
        db,
        page,
        points,
        so_far,
        model,
        knowledge_path,
        claims,
    ))
}

async fn check_page_now(
    db: &MemoryDB,
    page: &Page,
    points: &[SettledPoint],
    so_far: Option<SoFar>,
    model: &dyn LlmProvider,
    knowledge_path: Option<&std::path::Path>,
    claims: u64,
) -> Result<FixReport, WenlanError> {
    let taken = || db.steep_leases().claims_of(&page.id) != claims;
    let sentences = crate::sentences::page_sentences(db, &page.id).await?;
    // Every line, headings too: what is left out may still say the old thing,
    // and the page would count as up to date.
    let shown: Vec<&PageSentence> = sentences.sentences.iter().collect();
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
    let (points, dropped): (Vec<&SettledPoint>, Vec<&SettledPoint>) =
        points.iter().partition(|p| !undone(p));
    let shown_points = points.clone();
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
    let typed = typed_for(db, page, &shown, &point_parts).await?;
    let mut report = FixReport {
        too_long: long_sentences + long_points,
        ..FixReport::default()
    };
    let fixed = lines_of(&page.content);
    let mut held = std::mem::take(&mut so_far.held);
    let mut found: Vec<Contradiction> = Vec::new();
    // Points something was found for that is not there any more.
    let mut lost: HashSet<String> = HashSet::new();
    for kept in std::mem::take(&mut so_far.kept) {
        let sentence = shown.iter().rev().nth(kept.from_end).copied();
        let point = point_parts
            .iter()
            .flatten()
            .copied()
            .find(|p| point_key(p) == kept.point);
        match (sentence, point) {
            (Some(sentence), Some(point))
                if sentence.hash == kept.hash
                    || with_changes(
                        &sentence.text,
                        &kept.changes,
                        fixed.code.contains(&sentence.idx),
                    )
                    .is_some() =>
            {
                found.push(Contradiction {
                    sentence,
                    point,
                    changes: kept.changes,
                    typed: kept.typed,
                })
            }
            _ => {
                lost.insert(kept.point);
            }
        }
    }
    let mut asked = false;
    let mut stopped = false;
    let mut checked: HashSet<String> = HashSet::new();
    'points: for points in &point_parts {
        so_far.points = points.iter().map(|p| point_key(p)).collect();
        let from = shown.len().saturating_sub(so_far.to_check);
        for part in in_parts(&shown[from..], rooms, sentence_size).0 {
            let answer = match ask(page, &part, points, &typed, &fixed, model).await {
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
            if taken() {
                return Ok(FixReport::default());
            }
            asked = true;
            held.extend(answer.held);
            so_far.silent.extend(answer.silent);
            checked.extend(points.iter().map(|p| point_key(p)));
            for item in answer.found {
                match found.iter_mut().find(|known| known.same_as(&item)) {
                    None => found.push(item),
                    Some(known) => known.join(item),
                }
            }
            let last = part.last().map_or(0, |s| s.idx);
            so_far.to_check = shown.iter().filter(|s| s.idx > last).count();
        }
        so_far.done.append(&mut so_far.points);
        so_far.to_check = shown.len();
    }
    // Not checked against the whole page yet: kept for the next turn.
    held.extend(lost.iter().cloned());
    if stopped {
        let open = |key: &String| so_far.points.contains(key);
        let (later, ready): (Vec<_>, Vec<_>) = found
            .into_iter()
            .partition(|item| open(&point_key(item.point)));
        found = ready;
        let (later_held, ready_held) = held.into_iter().partition(open);
        held = ready_held;
        so_far.held = later_held;
        so_far.kept = later
            .into_iter()
            .map(|item| Kept {
                point: point_key(item.point),
                hash: item.sentence.hash.clone(),
                from_end: shown.iter().filter(|s| s.idx > item.sentence.idx).count(),
                changes: item.changes,
                typed: item.typed,
            })
            .collect();
    }
    // One sentence brought up to date beside another that still says or argues
    // for what was so before is worse than neither: all that rests on a point
    // changes, or none of it does. A quotation or a drawing that still has the
    // old words is such a sentence too.
    for item in &found {
        let still_there = shown.iter().any(|s| {
            fixed.quoted.contains(&s.idx)
                && item.changes.iter().any(|change| {
                    tells(&item.sentence.text, &change.was) && has_words(&s.text, &change.was)
                })
        });
        // Its changes may not go together: one inside another.
        let goes = with_changes(
            &item.sentence.text,
            &item.changes,
            fixed.code.contains(&item.sentence.idx),
        )
        .is_some();
        if !goes || still_there {
            held.insert(point_key(item.point));
        }
    }
    for key in &held {
        let of_it = found
            .iter()
            .filter(|item| point_key(item.point) == *key)
            .count();
        // One the model called wrong without showing what is counts too: the
        // page is not up to date for that.
        report.held += of_it.max(1);
    }
    let raised: HashSet<&str> = shown_points
        .iter()
        .filter(|p| {
            held.contains(&point_key(p))
                || found.iter().any(|item| item.point.memory_id == p.memory_id)
        })
        .map(|p| p.memory_id.as_str())
        .collect();
    found.retain(|item| !held.contains(&point_key(item.point)));
    report.left += report.held;
    if report.held > 0 {
        log::info!(
            "[contradiction-fix] page {} stays as it is and marked: {} sentence(s) could not all change together",
            page.id,
            report.held
        );
    }
    let mut groups: Vec<Vec<Contradiction>> = Vec::new();
    for item in found {
        match groups
            .iter_mut()
            .find(|group| group[0].point.memory_id == item.point.memory_id)
        {
            Some(group) => group.push(item),
            None => groups.push(vec![item]),
        }
    }
    // Proposals first: they leave the page's version alone, so the version the
    // note was read at still holds for each of them.
    let mut in_place = Vec::new();
    let mut not_filed = 0;
    'groups: for group in groups {
        let memory_id = group[0].point.memory_id.as_str();
        // A point that no longer stands (replaced or hidden since it was kept)
        // contradicts nothing.
        if !db.memory_stands(memory_id).await.unwrap_or(false) {
            log::warn!(
                "[contradiction-fix] point {memory_id} no longer stands; note {} is left as it is",
                page.id
            );
            continue;
        }
        let count = group.len();
        // One they said no to stays with them, and so does the rest: changed
        // around it, the page would argue with their sentence. The page stays
        // marked for what they were not asked about.
        let mut refused = 0;
        for item in &group {
            let hash = &item.sentence.hash;
            if !changes_unasked(item.sentence, page)
                && crate::sentences::answered_before(db, &page.id, hash, memory_id).await?
            {
                refused += 1;
            }
        }
        if refused > 0 {
            log::info!(
                "[contradiction-fix] the person already said no on {}; the page stays",
                page.id
            );
            report.held += count - refused;
            report.left += count - refused;
            continue;
        }
        let mut said = None;
        let mut ask_first = Vec::new();
        let mut direct = Vec::new();
        for item in group {
            if changes_unasked(item.sentence, page) {
                direct.push(item);
                continue;
            }
            // Their own words, and they typed what is so now.
            match typed.decides(&item) {
                Some(line) => {
                    said = Some(line.text.as_str());
                    direct.push(item);
                }
                None => ask_first.push(item),
            }
        }
        let mut filed = 0;
        for item in ask_first {
            let Some(text) = with_changes(
                &item.sentence.text,
                &item.changes,
                fixed.code.contains(&item.sentence.idx),
            ) else {
                report.left += count;
                continue 'groups;
            };
            let request = SentenceProposeRequest {
                sentence_hash: item.sentence.hash.clone(),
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
                memory_id,
            )
            .await
            {
                Ok(Some(_)) => {
                    report.proposed += 1;
                    filed += 1;
                }
                Ok(None) => {
                    filed += 1;
                    log::info!(
                        "[contradiction-fix] a proposal for {} is already waiting; not filed again",
                        page.id
                    );
                }
                Err(error) => {
                    log::warn!(
                        "[contradiction-fix] a proposal for {} not filed: {error}",
                        page.id
                    );
                    not_filed += count - filed;
                    report.left += count - filed;
                    continue 'groups;
                }
            }
        }
        if !direct.is_empty() {
            in_place.push((direct, said));
        }
    }
    // One write for all of a point's sentences, fenced on the version the note
    // had just before it. A note that moved under us is left alone.
    let mut version = sentences.version;
    let unchecked = shown.len().saturating_sub(so_far.to_check);
    let unchecked = shown.get(unchecked).map_or(u32::MAX, |s| s.idx);
    let mut written: Vec<&String> = Vec::new();
    // Sentences an earlier point changed, as they read now.
    let mut reads: HashMap<u32, (String, String)> = HashMap::new();
    let mut waiting: usize = in_place.iter().map(|(group, _)| group.len()).sum();
    let mut own = Vec::new();
    let mut failed = None;
    'writes: for (group, said) in in_place {
        if taken() {
            break;
        }
        // Shared while the model answered: it waits, and is a suggestion then.
        if said.is_some() && !only_theirs(page).await.unwrap_or(false) {
            continue;
        }
        let point = group[0].point;
        let mut texts = Vec::new();
        for item in &group {
            let (hash, now) = match reads.get(&item.sentence.idx) {
                Some((hash, now)) => (hash.clone(), now),
                None => (item.sentence.hash.clone(), &item.sentence.text),
            };
            let Some(text) =
                with_changes(now, &item.changes, fixed.code.contains(&item.sentence.idx))
            else {
                // An earlier point changed these very words: looked at again.
                continue 'writes;
            };
            texts.push((hash, text));
        }
        match change_in_place(
            db,
            page,
            version,
            &texts,
            &point.memory_id,
            said,
            knowledge_path,
        )
        .await
        {
            Ok(InPlace::Wrote(next)) => {
                version = next;
                report.writes += 1;
                report.wrote_for.insert(point.memory_id.clone());
                report.changed += group.len();
                waiting -= group.len();
                // As the page has them now, with their citation.
                let page_now = db.get_page(&page.id).await?;
                let units = page_now.map_or_else(Vec::new, |page| {
                    crate::authorship::sentence_units(&page.content)
                });
                for (item, (hash, text)) in group.iter().zip(texts) {
                    let sentence = item.sentence;
                    if let Some(line) = said.filter(|_| may_be_theirs(sentence)) {
                        own.push(OwnSentenceChange {
                            before: crate::citations::strip_markers(&sentence.text)
                                .trim()
                                .to_string(),
                            after: text.clone(),
                            said: line.to_string(),
                        });
                    }
                    let hash = units
                        .iter()
                        .find(|unit| {
                            let code = fixed.code.contains(&sentence.idx);
                            without_marks(&unit.text, code).trim() == text
                        })
                        .map_or(hash, |unit| unit.hash.clone());
                    reads.insert(sentence.idx, (hash, text));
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
                        // The change landed, so it is told before this stops.
                        if let Err(error) =
                            note_changed(db, &page.id, &point.memory_id, &sentence.hash).await
                        {
                            failed = Some(error);
                            break 'writes;
                        }
                    }
                }
            }
            Ok(InPlace::Moved) => {
                log::warn!(
                    "[contradiction-fix] note {} moved on; its sentences are left as they are",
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
                waiting -= group.len();
                // A proposal leaves the page as it was, so the next sentence
                // still can change; a card holds the whole page.
                if cards > 0 {
                    break;
                }
            }
            Err(error) => {
                log::warn!("[contradiction-fix] note {} not changed: {error}", page.id);
                if !db.memory_stands(&point.memory_id).await? {
                    // Undone meanwhile: it contradicts nothing any more.
                    waiting -= group.len();
                    continue;
                }
                break;
            }
        }
    }
    report.left += waiting;
    let mut silent = HashSet::new();
    let so_far_points = if stopped {
        so_far.points.clone()
    } else {
        Vec::new()
    };
    if stopped {
        so_far.version = version;
        so_far.left += report.left;
        so_far.left_held += report.held;
        report.so_far = Some(so_far);
    } else {
        report.left += so_far.left;
        report.held += so_far.left_held;
        report.too_long += so_far.silent.len();
        silent = std::mem::take(&mut so_far.silent);
    }
    let clear = shown_points.iter().filter(|p| {
        let key = point_key(p);
        checked.contains(&key)
            && !so_far_points.contains(&key)
            && !silent.contains(&key)
            && !raised.contains(p.memory_id.as_str())
    });
    // One the person undid leaves the page alone.
    let clear = clear.chain(&dropped);
    report.clear = clear.map(|p| p.memory_id.clone()).collect();
    if report.left > 0 {
        let open = raised.iter().filter(|id| !report.wrote_for.contains(**id));
        report.open = open.map(ToString::to_string).collect();
    }
    let unsure = shown_points
        .iter()
        .filter(|p| silent.contains(&point_key(p)));
    report.open.extend(unsure.map(|p| p.memory_id.clone()));
    if report.did_something() || report.held + not_filed > 0 {
        // Nobody listens to the automatic refresh.
        let _ = TELL.try_with(|tell| {
            tell(CheckedPage {
                page_id: page.id.clone(),
                title: page.title.clone(),
                changed: report.changed,
                suggested: report.proposed + report.staged,
                left: report.held + not_filed,
                before: sentences.version,
                version,
                own,
            })
        });
    }
    if let Some(error) = failed {
        return Err(error);
    }
    if report.changed > 0 && !taken() {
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

/// Whether a sentence of `page` is corrected without a question first.
fn changes_unasked(sentence: &PageSentence, page: &Page) -> bool {
    sentence.author == SentenceAuthor::Ai && !sentence.protected && !page.review_required
}

/// A sentence that may be the person's own: one they wrote, or one of unknown
/// origin on a page of theirs. An imported one says what someone else wrote.
fn may_be_theirs(sentence: &PageSentence) -> bool {
    sentence.protected
        && sentence.shared_by.is_none()
        && matches!(
            sentence.author,
            SentenceAuthor::Person | SentenceAuthor::Unknown
        )
}

/// Whether nobody else reads the page, alone or with its Space (UX-ASK-1).
pub(crate) async fn only_theirs(page: &Page) -> Result<bool, WenlanError> {
    let facts = space_facts().await?;
    let filed = crate::space_context::normalize_unfiled_space(page.space.clone());
    Ok(!facts.shared_alone(&page.id)
        && filed.is_none_or(|space| facts.is_shared(&space) == Some(false)))
}

#[cfg(test)]
tokio::task_local! {
    static ROOTS: wenlan_types::session_context::TranscriptRoots;
    /// Whether others read every Space now.
    pub(crate) static SHARED: std::sync::Arc<std::sync::atomic::AtomicBool>;
}

fn transcript_roots() -> wenlan_types::session_context::TranscriptRoots {
    #[cfg(test)]
    if let Ok(roots) = ROOTS.try_with(Clone::clone) {
        return roots;
    }
    wenlan_types::session_context::TranscriptRoots::from_env(dirs::home_dir())
}

/// What the person typed that these points come from. Empty when none of it may
/// change a sentence of theirs here: nobody is there to show it to, the page is
/// locked, or others read it (UX-ASK-1).
async fn typed_for(
    db: &MemoryDB,
    page: &Page,
    shown: &[&PageSentence],
    points: &[Vec<&SettledPoint>],
) -> Result<Typed, WenlanError> {
    let mut typed = Typed::default();
    if TELL.try_with(|_| ()).is_err()
        || page.review_required
        || !shown.iter().any(|s| may_be_theirs(s))
        || !only_theirs(page).await?
    {
        return Ok(typed);
    }
    let roots = transcript_roots();
    for point in points.iter().flatten() {
        if let Some(line) = crate::typed_line::typed_line(db, &point.memory_id, &roots).await? {
            typed.lines.insert(point.memory_id.clone(), line);
        }
    }
    if !typed.lines.is_empty() {
        typed.written = db
            .list_page_history(&page.id, 2_000)
            .await?
            .into_iter()
            .map(|entry| (entry.version, entry.created_at))
            .collect();
    }
    Ok(typed)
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

/// What a model's answer comes to.
#[derive(Default)]
struct Answer<'a> {
    found: Vec<Contradiction<'a>>,
    /// Points that change nothing: something they contradict could not be used.
    held: HashSet<String>,
    again: Vec<Again>,
    /// Sentence and point, of each it listed: with a change that can be used,
    /// or as right after all.
    named: HashSet<(u32, String)>,
    /// The points with a sentence it said nothing about, asked twice.
    silent: HashSet<String>,
}

/// Something in an answer to look at again.
#[derive(Clone)]
struct Again {
    point: String,
    sentences: Vec<u32>,
    /// The model called these wrong itself: they stay open until it changes
    /// them or says they are right after all.
    called_wrong: bool,
    /// In words for the model.
    what: String,
}

impl<'a> Answer<'a> {
    /// Without an answer to what was asked again, nothing of it is used.
    fn unanswered(mut self) -> Self {
        self.held
            .extend(self.again.drain(..).map(|again| again.point));
        self
    }

    /// The answer to what `first` left to ask. What it raises for the first
    /// time holds its point: nobody is asked a third time. What `first` found
    /// and this one says nothing about still counts. Where it leaves out or
    /// words differently a change of a sentence it was not asked about, nobody knows which of the two is right:
    /// the point stays open.
    fn after(mut self, first: Answer<'a>) -> Self {
        let asked = &first.again;
        let known = |now: &Again| {
            now.sentences.iter().all(|idx| {
                let left_out =
                    !now.called_wrong && first.named.contains(&(*idx, now.point.clone()));
                left_out
                    || asked
                        .iter()
                        .any(|then| then.point == now.point && then.sentences.contains(idx))
            })
        };
        let new = self.again.drain(..).filter(|now| !known(now));
        self.held.extend(new.map(|again| again.point));
        for then in asked {
            let open = |idx: &&u32| !self.named.contains(&(**idx, then.point.clone()));
            let open = then.sentences.iter().filter(open).count();
            if then.called_wrong && open > 0 {
                self.held.insert(then.point.clone());
            } else if open > 0 {
                self.silent.insert(then.point.clone());
            }
        }
        for item in first.found {
            let point = point_key(item.point);
            let idx = item.sentence.idx;
            if !self.named.contains(&(idx, point.clone())) {
                self.found.push(item);
                continue;
            }
            let then = |again: &Again| again.point == point && again.sentences.contains(&idx);
            let now = self.found.iter().find(|now| now.same_as(&item));
            let differs = now.is_some_and(|now| {
                item.changes.iter().any(|then| {
                    let same = |now: &Change| now.was == then.was && now.becomes == then.becomes;
                    !now.changes.iter().any(same)
                })
            });
            if differs && !asked.iter().any(then) {
                self.held.insert(point);
            }
        }
        self
    }
}

/// Ask the model which of these sentences the points contradict. An answer
/// that cannot be used as it is, or that seems to miss a sentence, is asked for
/// once more, saying why.
async fn ask<'a>(
    page: &Page,
    shown: &[&'a PageSentence],
    points: &[&'a SettledPoint],
    typed: &Typed,
    fixed: &Lines,
    model: &dyn LlmProvider,
) -> Result<Answer<'a>, WenlanError> {
    let mut user_prompt = prompt(page, shown, points, typed);
    let mut first: Option<Answer> = None;
    for _ in 0..2 {
        let answer = model
            .generate(LlmRequest {
                system_prompt: Some(
                    "You check whether new points contradict sentences of a note. Answer with JSON only."
                        .into(),
                ),
                user_prompt: user_prompt.clone(),
                max_tokens: 4_000,
                temperature: 0.0,
                label: Some("things_read_page".into()),
                timeout_secs: Some(300),
            })
            .await;
        let answer = match (answer, first.take()) {
            (Ok(answer), before) => {
                first = before;
                answer
            }
            // The conversation left: the next one is asked from the start.
            (Err(_), Some(first)) if model.is_available() => return Ok(first.unanswered()),
            (Err(error), Some(_)) => return Err(WenlanError::Llm(error.to_string())),
            (Err(error), None) => return Err(WenlanError::Llm(error.to_string())),
        };
        let Some(read) = parse(&answer, shown, points, typed, fixed) else {
            continue;
        };
        if let Some(first) = first.take() {
            return Ok(read.after(first));
        }
        if read.again.is_empty() {
            return Ok(read);
        }
        user_prompt.push_str(&format!(
            "\nYou answered:\n{}\n\nBefore it is used, look at this again:\n- {}\n\
             Then give the whole answer again, as JSON only.\n",
            answer.trim(),
            read.again
                .iter()
                .map(|again| again.what.as_str())
                .collect::<Vec<_>>()
                .join("\n- ")
        ));
        first = Some(read);
    }
    first.map(Answer::unanswered).ok_or_else(|| {
        WenlanError::Validation(
            "the model's answer about contradicted sentences could not be read".into(),
        )
    })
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

/// Replace sentences, each named by its hash, in the one machine write the
/// automatic refresh uses (`re_distill`), so authorship, history and the sentence gate treat it as
/// any other refresh. With `said`, what the person typed, it is recorded as
/// asked by them, which is what may change a sentence of theirs (UX-WHO-2). The
/// new point's memory joins the note's sources.
#[inline(never)]
fn change_in_place<'a>(
    db: &'a MemoryDB,
    page: &'a Page,
    expected_version: i64,
    texts: &'a [(String, String)],
    memory_id: &'a str,
    said: Option<&'a str>,
    knowledge_path: Option<&'a std::path::Path>,
) -> futures::future::BoxFuture<'a, Result<InPlace, String>> {
    Box::pin(change_in_place_now(
        db,
        page,
        expected_version,
        texts,
        memory_id,
        said,
        knowledge_path,
    ))
}

async fn change_in_place_now(
    db: &MemoryDB,
    page: &Page,
    expected_version: i64,
    texts: &[(String, String)],
    memory_id: &str,
    said: Option<&str>,
    knowledge_path: Option<&std::path::Path>,
) -> Result<InPlace, String> {
    let page_id = page.id.as_str();
    // Read first: a source that changes after this refuses the write.
    let revision = db
        .get_page_source_revision(page_id)
        .await
        .map_err(|e| e.to_string())?;
    let Some(mut current) = db.get_page(page_id).await.map_err(|e| e.to_string())? else {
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
    let mut citations = None;
    for (hash, text) in texts {
        let (content, cites) = crate::sentences::body_with_replaced_sentence(
            &current, hash, text, &sources, memory_id, &replaced,
        )
        .map_err(|e| e.to_string())?;
        current.content = content;
        if let Some((json, _)) = &cites {
            current.citations = serde_json::from_str(json).map_err(|e| e.to_string())?;
            citations = cites;
        }
    }
    let content = current.content;
    // Boxed: a page write is deep, and the refresh that gets here is too. On a
    // worker thread's 2 MB stack a debug build ran out.
    let req = UpdatePageRequest {
        content,
        source_memory_ids: sources,
        expected_version: Some(expected_version),
        caller_id: None,
        operation_id: None,
    };
    let result = match said {
        Some(said) => {
            Box::pin(crate::post_write::page_write(
                db,
                crate::post_write::PageWrite::AgentUpdate {
                    page_id,
                    req,
                    agent: Some(NIGHT_AGENT),
                    expected_source_revision: revision,
                    knowledge_path,
                    basis: crate::db::BasisWrite {
                        actor: NIGHT_AGENT.to_string(),
                        person_asked: Some(said.to_string()),
                        decision: Some(memory_id.to_string()),
                        ..crate::db::BasisWrite::default()
                    },
                    citations,
                },
            ))
            .await
        }
        None => {
            Box::pin(crate::post_write::update_page_for_decision(
                db,
                page_id,
                req,
                memory_id,
                knowledge_path,
                citations,
            ))
            .await
        }
    }
    .map_err(|e| e.to_string())?;
    if result.wrote {
        crate::source_correction::confirm_bases_after_check(db, memory_id).await;
        // Its own version, not one somebody wrote right after it.
        return Ok(InPlace::Wrote(expected_version + 1));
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

fn prompt(
    page: &Page,
    sentences: &[&PageSentence],
    points: &[&SettledPoint],
    typed: &Typed,
) -> String {
    let mut out = String::from(
        "The new points below were just settled. Here is a note written before them. \
         List every sentence of the note that a new point clearly makes wrong:\n\
         - it says the opposite of the point, or a different value for the same thing;\n\
         - or it is true only of what the point replaces: a reason for the earlier choice, \
         a benefit or a cost of it, a step or a drawing that uses it. Read what stands around \
         each sentence you list for these;\n\
         - or it gives the old value in other words, also as what is current \"at the time of \
         writing\".\n\
         The sentences listed for a point change together or not at all, so leave none out. \
         Do not list a sentence a point merely adds to, rewords, or does not mention. A \
         point that only considers, asks or suggests something contradicts nothing, and a \
         sentence that tells what was so at an earlier date stays true. When unsure whether \
         a point makes anything wrong, list nothing for it.\n\nFor each, give the sentence \
         number, the point number, `now`: the words of the point that say otherwise, copied \
         exactly from the point, and `changes`: the words of the sentence that are wrong now, \
         `was`, as few as possible and copied exactly from the sentence, where they stand once, \
         with `becomes`, what \
         stands in their place, in the language of the sentence. Wenlan puts `becomes` where \
         `was` stands and changes nothing else, so the sentence has to read well with it; \
         take the words around it into both where it would not. A claim the point does not \
         touch is not in `was`: where a sentence says one thing of several and the point \
         settles one of them, say the new thing of that one and leave the others as they \
         were (\"A and B are opt-in\" becomes \"A is on by default; B stays opt-in\"). A reason for the earlier choice can be told as what was so \
         before. Leave `becomes` out where the point does not say what is true instead, and \
         for a quotation or a line of a drawing: those are never changed. A line of code \
         that uses the old value is changed like a sentence, and stays code. So is a \
         heading, which keeps its #.\n\n\
         Answer with JSON only: \
         {\"contradicted\": [{\"sentence\": 0, \"point\": 0, \"now\": \"...\", \
         \"changes\": [{\"was\": \"...\", \"becomes\": \"...\"}]}]}. \
         Answer {\"contradicted\": []} when nothing is contradicted.\n\n",
    );
    if points
        .iter()
        .any(|p| typed.lines.contains_key(&p.memory_id))
    {
        out.push_str(
            "Under some points stands the line the user typed. Where that line itself decides \
             what the sentence should now say, add `typed`: the words of the line that do, \
             copied exactly. Leave `typed` out when the line only asks, considers or passes on \
             what someone else said, or is about something else. Say nothing in `becomes` \
             the line does not: a sentence of theirs takes only words they typed.\n\n",
        );
    }
    out.push_str("New points:\n");
    let own = |point: &SettledPoint| page.source_memory_ids.contains(&point.memory_id);
    for (i, point) in points.iter().enumerate() {
        out.push_str(&format!("P{i}: {}\n", point.text));
        if own(point) {
            out.push_str(
                "    (the note is written from it, so it is about what the note is about)\n",
            );
        }
        if let Some(replaced) = &point.replaced {
            out.push_str(&format!("    (it replaces: {replaced})\n"));
        }
        if let Some(line) = typed.lines.get(&point.memory_id) {
            out.push_str(&format!("    (the user typed: {})\n", line.text));
        }
    }
    out.push_str(&format!("\nSentences of the note \"{}\":\n", page.title));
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

/// Which sentences of a page are not plain ones, by number.
struct Lines {
    /// Never changed one by one.
    quoted: HashSet<u32>,
    code: HashSet<u32>,
}

/// The sentences, by number, that are never changed one by one: quotations, and
/// the lines of drawings. A line of code changes like a sentence.
fn lines_of(body: &str) -> Lines {
    let mut fenced = Vec::new();
    let mut code = Vec::new();
    let mut open: Option<(char, usize)> = None;
    let (mut block, mut at) = (0, 0);
    for line in body.split_inclusive('\n') {
        let start = line.trim_start();
        let mark = start.chars().next().filter(|c| matches!(c, '`' | '~'));
        let run = mark.map_or(0, |c| start.chars().take_while(|x| *x == c).count());
        match (open, mark) {
            (None, Some(c)) if run >= 3 => {
                open = Some((c, run));
                block = at;
            }
            (Some((c, long)), found) => {
                let so_far = block..at + line.len();
                code.push(at..at + line.len());
                if is_drawing(&body[so_far.clone()]) {
                    fenced.push(so_far);
                }
                if found == Some(c) && run >= long && start[run..].trim().is_empty() {
                    open = None;
                }
            }
            _ if start.starts_with('>') => fenced.push(at..at + line.len()),
            _ => {}
        }
        at += line.len();
    }
    let units = crate::authorship::sentence_units(body);
    let within = |lines: &[std::ops::Range<usize>]| -> HashSet<u32> {
        let units = units.iter().zip(0u32..);
        units
            .filter(|(unit, _)| lines.iter().any(|range| range.contains(&unit.start)))
            .map(|(_, idx)| idx)
            .collect()
    };
    Lines {
        quoted: within(&fenced),
        code: within(&code),
    }
}

/// Whether a block shows its words in a picture, which one changed word breaks.
fn is_drawing(block: &str) -> bool {
    let first = block.lines().next().unwrap_or_default().to_lowercase();
    ["mermaid", "ascii", "dot", "plantuml"]
        .iter()
        .any(|kind| first.trim_start_matches(['`', '~', ' ']).starts_with(kind))
        || ["-->", "<--", "+--", "--+"]
            .iter()
            .any(|mark| block.contains(mark))
        || block.contains(|c: char| matches!(u32::from(c), 0x2190..=0x21FF | 0x2500..=0x25FF))
}

/// The words of a text in lower case. Scripts written without spaces give one
/// word a letter.
fn words(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut joins = false;
    for c in text.chars() {
        let alone = c.is_alphabetic() && u32::from(c) >= 0x2E80;
        if !c.is_alphanumeric() {
            joins = false;
            continue;
        }
        if !joins || alone {
            out.push(String::new());
        }
        out.last_mut()
            .expect("one was just added")
            .extend(c.to_lowercase());
        joins = !alone;
    }
    out
}

fn has_words(text: &str, wanted: &str) -> bool {
    let (text, wanted) = (words(text), words(wanted));
    !wanted.is_empty() && text.windows(wanted.len()).any(|part| part == wanted)
}

/// Whether these words of `sentence` are enough to find what else on a page is
/// about the same thing: a name, an amount, or a longer phrase. "It" and "the"
/// stand everywhere.
fn tells(sentence: &str, wrong: &str) -> bool {
    let letters = wrong.chars().filter(|c| c.is_alphanumeric()).count();
    let count = words(wrong).len();
    let cjk = wrong
        .chars()
        .any(|c| c.is_alphabetic() && u32::from(c) >= 0x2E80);
    if cjk {
        return letters >= 2;
    }
    let name = wrong
        .split(|c: char| !c.is_alphanumeric())
        .enumerate()
        .any(|(at, word)| {
            let starts = at == 0
                && sentence
                    .trim_start_matches(['-', '*', ' '])
                    .starts_with(wrong);
            let long = word.chars().count();
            word.chars().skip(1).any(char::is_uppercase)
                || (word.chars().next().is_some_and(char::is_uppercase)
                    && long >= if starts { 5 } else { 3 })
        });
    let amount = wrong.chars().any(char::is_numeric) && wrong.trim().chars().count() >= 2;
    name || amount || (count > 1 && letters >= 8)
}

/// The words a change calls wrong, and each value in them that goes: another
/// sentence may say that in other words.
fn values_changed(change: &Change) -> Vec<&str> {
    let values = |text| -> Vec<&str> {
        let parts = str::split_whitespace(text);
        parts
            .map(|part| part.trim_matches(|c: char| !c.is_alphanumeric()))
            .collect()
    };
    let stays = values(change.becomes.as_deref().unwrap_or_default());
    let mut out = vec![change.was.as_str()];
    let gone = values(change.was.as_str()).into_iter();
    out.extend(gone.filter(|value| {
        value.contains(|c: char| c.is_ascii_digit())
            && *value != change.was
            && !stays.contains(value)
    }));
    out
}

/// `text` without citation marks. In code `[80]` and `[80, 443]` are numbers.
fn without_marks(text: &str, code: bool) -> String {
    if code {
        text.to_string()
    } else {
        crate::steep::drop_markers(text)
    }
}

pub(crate) fn unique_word_span(text: &str, words: &str) -> Option<std::ops::Range<usize>> {
    let joins = |c: char| c.is_alphanumeric() && u32::from(c) < 0x2E80;
    let mut places = text.char_indices().map(|(at, _)| at).filter(|at| {
        if words.is_empty() || !text[*at..].starts_with(words) {
            return false;
        }
        let joined_before = words.starts_with(joins) && text[..*at].ends_with(joins);
        let joined_after = words.ends_with(joins) && text[*at + words.len()..].starts_with(joins);
        !joined_before && !joined_after
    });
    let at = places.next()?;
    if places.next().is_some() {
        return None;
    }
    Some(at..at + words.len())
}

/// `sentence` with each `was` put right, and without citation marks, unless it is
/// a line of `code`. `None`
/// when one of them does not stand there as words of its own exactly once, so
/// that nothing shows which place is meant, stands in a link, has nothing to
/// put in its place, or when two overlap, or when a heading would be none or
/// one of another level. A line of `code` may change in an address too.
fn with_changes(sentence: &str, changes: &[Change], code: bool) -> Option<String> {
    static LINK: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"\]\([^)]*\)|\[\[[^\]]*\]\]|https?://\S+").unwrap()
    });
    let whole = without_marks(sentence, code);
    // Cut inside a stretch of code: no telling a citation from its numbers.
    if whole != sentence && sentence.matches('`').count() % 2 == 1 {
        return None;
    }
    let sentence = whole;
    // An address in code is code, and its version changes like any.
    let links = LINK.find_iter(&sentence);
    let links = links.filter(|link| !code || !link.as_str().starts_with("http"));
    let links: Vec<_> = links.map(|link| link.range()).collect();
    let mut spans: Vec<(usize, usize, &str)> = Vec::new();
    for change in changes {
        let was = without_marks(&change.was, code);
        let span = unique_word_span(&sentence, &was)?;
        let (at, end) = (span.start, span.end);
        if links.iter().any(|l| at < l.end && l.start < end) {
            return None;
        }
        spans.push((at, end, change.becomes.as_deref()?));
    }
    spans.sort();
    if spans.is_empty() || spans.windows(2).any(|pair| pair[0].1 > pair[1].0) {
        return None;
    }
    let mut out = String::with_capacity(sentence.len());
    let mut at = 0;
    for (start, end, becomes) in spans {
        out.push_str(&sentence[at..start]);
        out.push_str(becomes);
        at = end;
    }
    out.push_str(&sentence[at..]);
    let out = out.trim().to_string();
    let level = |line: &str| line.chars().take_while(|c| *c == '#').count();
    let same = level(&sentence) == level(&out)
        && (level(&out) == 0
            || sentence[level(&sentence)..].starts_with(' ')
                == out[level(&out)..].starts_with(' '));
    same.then_some(out)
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

/// The contradictions the answer names that hold up. One with nothing to put
/// in place of the wrong words is kept as such, unless another gives that. Kept
/// out: one that does not quote what it corrects from the sentence
/// and from the point (its point then changes nothing), a change that leaves
/// the sentence as it was, and a second one of the same sentence for the same
/// point. `None` when the answer cannot be read, or names a sentence or point
/// the model was not shown.
fn parse<'a>(
    answer: &str,
    shown: &[&'a PageSentence],
    points: &[&'a SettledPoint],
    typed: &Typed,
    fixed: &Lines,
) -> Option<Answer<'a>> {
    #[derive(serde::Deserialize)]
    struct Item {
        sentence: serde_json::Value,
        point: serde_json::Value,
        now: Option<String>,
        #[serde(default)]
        changes: Vec<Change>,
        typed: Option<String>,
        /// Asked again about one it called wrong: it is not.
        #[serde(default)]
        right: bool,
    }
    #[derive(serde::Deserialize)]
    struct Items {
        contradicted: Vec<Item>,
    }
    let json = crate::engine::extract_json(answer)?;
    let parsed = serde_json::from_str::<Items>(json).ok()?;
    let mut out = Answer::default();
    for item in parsed.contradicted {
        let point = *points.get(numbered(&item.point)?)?;
        // The number is the sentence's own `idx`, as the prompt printed it.
        let wanted = numbered(&item.sentence)?;
        let sentence = *shown.iter().find(|s| s.idx as usize == wanted)?;
        if item.right {
            out.named.insert((sentence.idx, point_key(point)));
            continue;
        }
        let code = fixed.code.contains(&sentence.idx);
        let mut changes = item.changes;
        for change in &mut changes {
            // An empty place is no answer: a sentence loses nothing here.
            change.becomes = change
                .becomes
                .take()
                .map(|text| without_marks(&text, code))
                .filter(|text| text.contains(char::is_alphanumeric) && !text.contains('\n'))
                .filter(|_| !fixed.quoted.contains(&sentence.idx));
        }
        // Whether each `was` stands there, whatever is to take its place.
        let there: Vec<Change> = changes
            .iter()
            .map(|change| Change {
                was: change.was.clone(),
                becomes: Some("x".into()),
            })
            .collect();
        let words_there = changes
            .iter()
            .all(|change| change.was.contains(char::is_alphanumeric));
        if !words_there
            || with_changes(&sentence.text, &there, code).is_none()
            || !quotes(&point.text, &item.now.unwrap_or_default())
        {
            log::info!(
                "[contradiction-fix] sentence {wanted} stays: the model did not quote what it corrects"
            );
            out.held.insert(point_key(point));
            out.again.push(Again {
                point: point_key(point),
                sentences: vec![sentence.idx],
                what: format!(
                    "S{wanted}: each `was` has to be whole words of S{wanted}, copied exactly, \
                     that stand there once and not in a link (an address in a line of \
                     code is none), and `now` words of the point. \
                     Where they stand more often, take words around them in, one change for \
                     each place that is wrong. If the point does not make S{wanted} wrong \
                     after all, list it with `\"right\": true` in place of `changes`."
                ),
                called_wrong: true,
            });
            continue;
        }
        let after = with_changes(&sentence.text, &changes, code);
        if after.as_deref().is_some_and(|after| {
            let before = without_marks(&sentence.text, code);
            let same = |text| crate::authorship::normalize_sentence(text);
            // That leaves numbers in brackets out, and in code they count.
            after == before || (!code && same(after) == same(&before))
        }) {
            continue;
        }
        out.named.insert((sentence.idx, point_key(point)));
        let long = words(&crate::citations::strip_markers(&sentence.text)).len();
        let wrong: usize = changes.iter().map(|change| words(&change.was).len()).sum();
        if after.is_some() && long > 12 && wrong >= long {
            out.again.push(Again {
                point: point_key(point),
                sentences: vec![sentence.idx],
                what: format!(
                    "S{wanted}: is every word of it wrong? Put only the wrong words in `was`, \
                     so that what the point does not touch stays."
                ),
                called_wrong: true,
            });
        }
        let typed = item
            .typed
            .zip(typed.lines.get(&point.memory_id))
            .zip(after.as_deref())
            .is_some_and(|((words, line), after)| {
                let before = without_marks(&sentence.text, code);
                crate::typed_line::decides(&line.text, &words, &before, after)
            });
        let item = Contradiction {
            sentence,
            point,
            changes,
            typed,
        };
        match out.found.iter_mut().find(|known| known.same_as(&item)) {
            None => out.found.push(item),
            Some(known) => known.join(item),
        }
    }
    // Sentences it did not name that have the very words it calls wrong.
    let mut asked = HashSet::new();
    for item in &out.found {
        let point = point_key(item.point);
        for wrong in item.changes.iter().flat_map(values_changed) {
            if !tells(&item.sentence.text, wrong) || !asked.insert((point.clone(), words(wrong))) {
                continue;
            }
            let same: Vec<u32> = shown
                .iter()
                .filter(|s| {
                    !out.named.contains(&(s.idx, point.clone())) && has_words(&s.text, wrong)
                })
                .map(|s| s.idx)
                .collect();
            if !same.is_empty() {
                let list: Vec<String> = same.iter().map(|idx| format!("S{idx}")).collect();
                out.again.push(Again {
                    point: point.clone(),
                    what: format!(
                        "{} also say \"{wrong}\": list each one. One the point makes wrong with \
                         its `changes`, without `becomes` if it is a quotation or part of a \
                         drawing. One that is about something else, or stays true, with \
                         `\"right\": true` in place of `changes`.",
                        list.join(", ")
                    ),
                    sentences: same,
                    called_wrong: false,
                });
            }
        }
    }
    Some(out)
}

#[cfg(test)]
#[path = "contradiction_fix_test.rs"]
mod contradiction_fix_test;
