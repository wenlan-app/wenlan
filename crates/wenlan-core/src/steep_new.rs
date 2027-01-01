// SPDX-License-Identifier: Apache-2.0
//! **Steep's new pages**: material no note uses yet becomes notes.
//!
//! Steep's first job, before bringing out-of-date notes up to date. Imported
//! notes, chats and files, and what an AI saved, sit in Wenlan as searchable
//! memories until something writes them into notes. In Automatic mode the
//! daemon's model does it in the background; On demand, the user's AI tool
//! does the model work through this module and the daemon does the rest.
//!
//! The protocol mirrors [`crate::steep`]:
//!
//! 1. [`list_new`]: the material, folded into items (one note of a vault, one
//!    chat, one file, one capture), newest first. No embeddings: the caller's
//!    small model groups the items by topic from their titles and snippets.
//! 2. [`claim_new`]: one group's items, numbered as sources, and a token that
//!    holds them so another run does not write the same note.
//! 3. [`commit_new`]: the note is checked against that snapshot (every
//!    source unchanged and still uncited, every `[n]` in range, enough cited
//!    sentences backed by their source) and born through the same page write
//!    the automatic run uses, as a `distilled` note.
//!
//! Holds live in memory, like steep's: a restart ends them, and a caller whose
//! token is gone claims again.

use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use wenlan_types::requests::CreateConceptRequest;
use wenlan_types::space_context::WriteSpaceTarget;
use wenlan_types::steep::SteepCodeAnswer;
use wenlan_types::steep::SteepSource;
use wenlan_types::steep_new::{
    SteepExistingPage, SteepNewItem, SteepNewLinksResponse, SteepOrganizeCommitResponse,
    SteepOrganizeWork, STEEP_NEW_ACTION_ATTACH, STEEP_NEW_ACTION_WRITE, STEEP_NEW_KIND_CAPTURE,
    STEEP_NEW_KIND_CHAT, STEEP_NEW_KIND_FILE, STEEP_NEW_KIND_NOTE,
};

use crate::db::MemoryDB;
use crate::error::WenlanError;
use crate::page_titles::{loose_title_key, strict_same_title_note, strict_title_key};
use crate::post_write::{page_write_new_only, page_write_with_citation_snapshot, PageWrite};
use crate::read_scope::ReadScope;
use crate::steep::SteepError;
use crate::steep_organize::{OrganizeOptions, OrganizeTask};

/// How long a claim holds its items: long enough for a main model to write one
/// note, after every other group of the run was claimed with it (a run claims
/// its groups together and writes them as their helpers finish). Reading a
/// claim's tasks or links, or landing its answers, renews it.
pub const NEW_PAGE_HOLD: Duration = Duration::from_secs(45 * 60);

/// Characters of an item's text the list shows: with the title, enough for
/// a small model to group items by topic, and small enough that one run's
/// list of the newest items stays a few thousand tokens.
pub const SNIPPET_CHARS: usize = 120;

/// Most items one claim takes. A topic bigger than this is written from its
/// first items; the rest stay on the list for the next note.
pub const MAX_CLAIM_ITEMS: usize = 12;

/// Most numbered sources one claim hands out. A claim stores each source
/// whole; what it hands out is each source's share of [`CLAIM_CHAR_CAP`],
/// never under [`SOURCE_CHAR_CAP`] characters ([`texts_handed_out`]), and a
/// claim counts each source as at most [`SOURCE_CHAR_CAP`] characters when
/// it reckons how full it is, so one very long source keeps no other out.
/// Together they keep one claim inside a main model's comfortable context.
pub const MAX_CLAIM_SOURCES: usize = 24;
pub const SOURCE_CHAR_CAP: usize = 3_000;
pub const CLAIM_CHAR_CAP: usize = 40_000;

/// The line a handed-out source ends with when it was cut to its share, so
/// the AI tool writing from it knows there is more to read. It is added only
/// to what is handed out, never to the text the claim stores, so it can
/// never make an unchanged source read as changed.
const SOURCE_GOES_ON: &str =
    " [This source goes on. Read the rest with read_memory before you write.]";

/// What a claim hands the AI tool for each of its `sources`, in order. Each
/// source's share is `max(SOURCE_CHAR_CAP, CLAIM_CHAR_CAP / sources)`;
/// what short sources leave unused of their share goes to the longer ones,
/// in order, so the first source still cut takes what it can use before the
/// next one is offered any. Only what [`CLAIM_CHAR_CAP`] still has room for
/// is passed on: with many sources the floor alone can reach the cap, and
/// then there is nothing to pass. Cuts count characters, so one never lands
/// inside a multi-byte character, and a cut source ends with
/// [`SOURCE_GOES_ON`]. The claim itself keeps the whole text.
fn texts_handed_out(sources: &[(String, String)]) -> Vec<String> {
    if sources.is_empty() {
        return Vec::new();
    }
    let share = SOURCE_CHAR_CAP.max(CLAIM_CHAR_CAP / sources.len());
    let lengths: Vec<usize> = sources
        .iter()
        .map(|(_, text)| text.chars().count())
        .collect();
    let mut handed: Vec<usize> = lengths.iter().map(|length| (*length).min(share)).collect();
    let shares_left: usize = lengths
        .iter()
        .map(|length| share.saturating_sub(*length))
        .sum();
    let mut unused = shares_left.min(CLAIM_CHAR_CAP.saturating_sub(handed.iter().sum()));
    for (length, handed) in lengths.iter().zip(&mut handed) {
        let extra = unused.min(length.saturating_sub(*handed));
        *handed += extra;
        unused -= extra;
        if unused == 0 {
            break;
        }
    }
    sources
        .iter()
        .zip(&lengths)
        .zip(&handed)
        .map(|(((_, text), length), handed)| {
            let mut out: String = text.chars().take(*handed).collect();
            if handed < length {
                out.push_str(SOURCE_GOES_ON);
            }
            out
        })
        .collect()
}

/// A note from fewer sources than this needs one source of at least
/// [`MIN_SINGLE_SOURCE_CHARS`] characters.
pub const MIN_SOURCES: usize = 2;
/// A group below this source count is worth warning about when enough other
/// material is waiting to make a fuller note.
pub const THIN_GROUP_SOURCES: usize = 4;
const PLENTY_WAITING_ITEMS: usize = 4;
pub const MIN_SINGLE_SOURCE_CHARS: usize = 800;

/// Longest title a note may get.
const MAX_TITLE_CHARS: usize = 120;

/// Most existing pages a claim offers as `[[links]]`.
const MAX_LINK_TARGETS: usize = 10;

/// Most existing page titles the list hands to grouping.
pub const MAX_PAGE_TITLES: usize = 50;

/// How many of the newest notes a topic is matched against by title.
const TITLE_MATCH_NOTES: usize = 2_000;

/// One claim, as handed out.
#[derive(Debug, Clone)]
struct NewClaim {
    item_ids: Vec<String>,
    /// `(memory source id, text)` in citation order: `[n]` is `sources[n - 1]`.
    sources: Vec<(String, String)>,
    /// Scoped claims pin sources for creation and both attachment paths.
    snapshots: Vec<crate::db::CitationSourceSnapshot>,
    space: Option<String>,
    scope: ReadScope,
    until: Instant,
    /// Organize tasks still without an answer ([`organize_new`]).
    organize: Vec<OrganizeTask>,
    /// The group's topic, as the caller named it.
    topic: Option<String>,
    /// The writer may not add to pages that exist ([`only_a_new_page`]).
    new_page_only: bool,
    /// Too little for a page of its own: it can only join this one.
    joins: Option<SteepExistingPage>,
}

#[derive(Default)]
struct Holds {
    by_token: HashMap<String, NewClaim>,
    /// item id -> token holding it.
    by_item: HashMap<String, String>,
    /// token -> its save, running or done ([`save_once`]).
    saves: HashMap<String, Save>,
}

/// What a claim's token saved, so that the same call sent again (the caller
/// got no answer and tried again) gets the first answer, not a second page.
struct Save {
    /// Held while a save runs; a second call waits here.
    done: Arc<tokio::sync::Mutex<Option<SavedCall>>>,
    until: Instant,
}

/// The call that saved, and its answer.
type SavedCall = (Vec<String>, NewPageCommit);

impl Holds {
    fn expire(&mut self, now: Instant) {
        let gone: Vec<String> = self
            .by_token
            .iter()
            .filter(|(_, claim)| claim.until <= now)
            .map(|(token, _)| token.clone())
            .collect();
        for token in gone {
            self.drop_token(&token);
        }
        // A save still running (someone else holds its `done`) stays.
        self.saves
            .retain(|_, save| save.until > now || Arc::strong_count(&save.done) > 1);
    }

    fn drop_token(&mut self, token: &str) -> Option<NewClaim> {
        let claim = self.by_token.remove(token)?;
        for item in &claim.item_ids {
            if self.by_item.get(item).map(String::as_str) == Some(token) {
                self.by_item.remove(item);
            }
        }
        Some(claim)
    }
}

static HOLDS: LazyLock<Mutex<Holds>> = LazyLock::new(|| Mutex::new(Holds::default()));

fn holds() -> std::sync::MutexGuard<'static, Holds> {
    HOLDS.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// The item a memory row belongs to. A chat's messages share their source id;
/// a vault note's or file's chunks are `<source>::<path>::<n>`.
pub(crate) fn item_key(source_id: &str) -> &str {
    if source_id.starts_with("import_") {
        return source_id;
    }
    match source_id.rsplit_once("::") {
        Some((head, tail)) if !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit()) => head,
        _ => source_id,
    }
}

fn item_kind(source_id: &str, source_agent: Option<&str>, has_file_hash: bool) -> &'static str {
    if source_id.starts_with("import_chatgpt_") || source_id.starts_with("import_claude_") {
        STEEP_NEW_KIND_CHAT
    } else if matches!(source_agent, Some("obsidian" | "logseq")) {
        STEEP_NEW_KIND_NOTE
    } else if has_file_hash || matches!(source_agent, Some("folder" | "reconcile")) {
        STEEP_NEW_KIND_FILE
    } else {
        STEEP_NEW_KIND_CAPTURE
    }
}

/// A chunk title from a vault note can carry its heading path
/// (`Note > Heading`); the item is the whole note.
fn item_title(title: Option<&str>, key: &str, head: &str) -> String {
    let from_title = title
        .map(|t| t.split(" > ").next().unwrap_or(t).trim())
        .filter(|t| !t.is_empty());
    if let Some(t) = from_title {
        return t.to_string();
    }
    if let Some((_, path)) = key.rsplit_once("::") {
        let name = path.rsplit('/').next().unwrap_or(path);
        let name = name.strip_suffix(".md").unwrap_or(name);
        if !name.is_empty() {
            return name.to_string();
        }
    }
    let line = head
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    line.trim_start_matches('#')
        .trim()
        .chars()
        .take(80)
        .collect()
}

fn snippet(text: &str) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= SNIPPET_CHARS {
        flat
    } else {
        let cut: String = flat.chars().take(SNIPPET_CHARS).collect();
        format!("{cut}…")
    }
}

/// One item and the memory source ids it is made of.
#[derive(Debug, Clone)]
pub struct NewMaterial {
    pub item: SteepNewItem,
    pub source_ids: Vec<String>,
}

/// Every item of new material in `scope`, newest change first.
pub async fn new_material(
    db: &MemoryDB,
    scope: &ReadScope,
) -> Result<Vec<NewMaterial>, WenlanError> {
    let rows = db.list_unpaged_memory_rows(SNIPPET_CHARS + 40).await?;
    let material = fold_material(db, scope, rows, false).await?;
    remember_short_ids(&material);
    Ok(material)
}

/// Item ids by the short id a compact list shows them under
/// ([`wenlan_types::steep_short_id`]), as the lists handed them out, so a
/// claim finds its items without reading every item again.
static SHORT_IDS: LazyLock<Mutex<HashMap<String, String>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Most short ids remembered; past it the map starts over.
const MAX_SHORT_IDS: usize = 200_000;

fn remember_short_ids(material: &[NewMaterial]) {
    let mut ids = SHORT_IDS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    if ids.len() + material.len() > MAX_SHORT_IDS {
        ids.clear();
    }
    for m in material {
        ids.insert(
            wenlan_types::steep_short_id(&m.item.item_id),
            m.item.item_id.clone(),
        );
    }
}

/// The new material of the items `wanted` names (item ids, or the short ids
/// a list showed), read through the source id index; `None` when some id
/// names nothing this way (a short id no list in this run of the daemon
/// handed out), and the caller reads all of it.
async fn material_of(
    db: &MemoryDB,
    scope: &ReadScope,
    wanted: &[String],
) -> Result<Option<Vec<NewMaterial>>, WenlanError> {
    let keys: Vec<String> = {
        let ids = SHORT_IDS
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        wanted
            .iter()
            .map(|id| ids.get(id).cloned().unwrap_or_else(|| id.clone()))
            .collect()
    };
    let rows = db
        .unpaged_memory_rows_of(SNIPPET_CHARS + 40, &keys)
        .await?
        .into_iter()
        .filter(|row| keys.iter().any(|key| item_key(&row.source_id) == key))
        .collect();
    let material = fold_material(db, scope, rows, false).await?;
    let found = |key: &String| material.iter().any(|m| &m.item.item_id == key);
    if keys.iter().all(found) {
        Ok(Some(material))
    } else {
        Ok(None)
    }
}

/// `rows` (newest first) folded into items, leaving out items a note drew on
/// and rows outside `scope`.
async fn fold_material(
    db: &MemoryDB,
    scope: &ReadScope,
    rows: Vec<crate::db::steep_new::UnpagedRow>,
    one_space_per_item: bool,
) -> Result<Vec<NewMaterial>, WenlanError> {
    // An item a note already drew on is done, even if the note left out a
    // chunk (a heading-only chunk of a file, a greeting in a chat): offering
    // the rest again would ask for the same page twice.
    let taken: HashSet<String> = db
        .list_paged_memory_sources()
        .await?
        .iter()
        .map(|source_id| item_key(source_id).to_string())
        .collect();
    let mut order: Vec<String> = Vec::new();
    let mut by_key: HashMap<String, NewMaterial> = HashMap::new();
    let mut seen_sources: HashSet<String> = HashSet::new();
    // (key -> (chunk index, head)) so the snippet comes from the item's start.
    let mut first_chunk: HashMap<String, (i64, String, Option<String>)> = HashMap::new();
    for row in rows {
        if !scope.matches(row.space.as_deref()) {
            continue;
        }
        let key = item_key(&row.source_id).to_string();
        if taken.contains(&key) {
            continue;
        }
        let entry = by_key.entry(key.clone()).or_insert_with(|| {
            order.push(key.clone());
            NewMaterial {
                item: SteepNewItem {
                    item_id: key.clone(),
                    kind: item_kind(
                        &row.source_id,
                        row.source_agent.as_deref(),
                        row.has_file_hash,
                    )
                    .to_string(),
                    title: String::new(),
                    snippet: String::new(),
                    space: row.space.clone(),
                    chars: 0,
                    last_modified: row.last_modified,
                    held: false,
                },
                source_ids: Vec::new(),
            }
        });
        // Automatic groups take each item's newest Space. A section in
        // another Space must not supply its title, snippet, length or text.
        if one_space_per_item && entry.item.space != row.space {
            continue;
        }
        entry.item.chars = entry
            .item
            .chars
            .saturating_add(u32::try_from(row.chars.max(0)).unwrap_or(u32::MAX));
        entry.item.last_modified = entry.item.last_modified.max(row.last_modified);
        if seen_sources.insert(row.source_id.clone()) {
            entry.source_ids.push(row.source_id.clone());
        }
        let better = first_chunk
            .get(&key)
            .is_none_or(|(index, _, _)| row.chunk_index < *index);
        if better {
            first_chunk.insert(key, (row.chunk_index, row.head, row.title));
        }
    }
    let held: HashSet<String> = {
        let mut holds = holds();
        holds.expire(Instant::now());
        holds.by_item.keys().cloned().collect()
    };
    let mut out = Vec::with_capacity(order.len());
    for key in order {
        let Some(mut material) = by_key.remove(&key) else {
            continue;
        };
        let (_, head, title) = first_chunk.remove(&key).unwrap_or_default();
        material.item.title = item_title(title.as_deref(), &key, &head);
        material.item.snippet = snippet(&head);
        material.item.held = held.contains(&key);
        material.source_ids.sort();
        out.push(material);
    }
    out.sort_by(|a, b| {
        b.item
            .last_modified
            .cmp(&a.item.last_modified)
            .then_with(|| a.item.item_id.cmp(&b.item.item_id))
    });
    Ok(out)
}

/// How many items of new material wait in `scope`. Cheap enough for a hint on
/// every capture: one read, no texts.
pub async fn new_material_count(db: &MemoryDB, scope: &ReadScope) -> Result<usize, WenlanError> {
    Ok(new_material(db, scope).await?.len())
}

/// The items runs have read, as they were, while the pages stayed the same.
#[derive(Default, serde::Serialize, serde::Deserialize)]
struct ReadByRuns {
    pages: String,
    /// `(item id, last change)`.
    items: HashSet<(String, i64)>,
    /// Those a page that exists may not take now, however long they are.
    #[serde(default)]
    refused: HashSet<(String, i64)>,
    /// Lists a run read and did not say it was done with. It may have died.
    #[serde(default)]
    open: Vec<OpenRead>,
}

/// A list an AI tool read to write from it.
#[derive(serde::Serialize, serde::Deserialize)]
struct OpenRead {
    token: String,
    /// Unix seconds.
    at: i64,
    /// [`ReadByRuns::pages`] when it was read.
    pages: String,
    items: HashSet<(String, i64)>,
}

/// How many open reads are remembered.
const OPEN_READS: usize = 20;
/// A run is over by then, one way or another.
const RUN_OVER_SECS: i64 = 60 * 60;

const READ_BY_RUNS_KEY: &str = "steep_new_read_by_runs_v1";

/// Two runs that read at once must not drop each other's items.
static READ_BY_RUNS_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// What runs have read since the last time a page came, went, was renamed or
/// moved to another Space: any of these may give an item its place.
async fn read_by_runs(db: &MemoryDB) -> Result<ReadByRuns, WenlanError> {
    let mut pages = db.recent_notes(TITLE_MATCH_NOTES).await?;
    pages.sort();
    let pages = format!("{:x}", Sha256::digest(format!("{pages:?}").as_bytes()));
    let read: ReadByRuns = db
        .get_app_metadata(READ_BY_RUNS_KEY)
        .await?
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();
    Ok(if read.pages == pages {
        read
    } else {
        ReadByRuns {
            pages,
            items: HashSet::new(),
            refused: HashSet::new(),
            // Its run may still say it is done, and hears that they changed.
            open: read.open,
        }
    })
}

/// Remember that an AI tool reads these items to write from them, and give the
/// token it says it is done with ([`run_is_done`]). They count as looked at
/// only then: a run can die first. A tool that never says so counts once a
/// second run reads the same, so nobody pays each night for the same answer.
/// One another run holds is not shown to it.
pub async fn read_by_a_run(
    db: &MemoryDB,
    items: &[SteepNewItem],
) -> Result<Option<String>, WenlanError> {
    let now: HashSet<(String, i64)> = items
        .iter()
        .filter(|i| !i.held)
        .map(|i| (i.item_id.clone(), i.last_modified))
        .collect();
    if now.is_empty() {
        return Ok(None);
    }
    let at = chrono::Utc::now().timestamp();
    let token = uuid::Uuid::new_v4().to_string();
    let _guard = READ_BY_RUNS_LOCK.lock().await;
    let mut read = read_by_runs(db).await?;
    let before = read
        .open
        .iter()
        .filter(|open| open.pages == read.pages && at - open.at >= RUN_OVER_SECS);
    let twice: Vec<_> = before
        .flat_map(|open| open.items.intersection(&now).cloned())
        .collect();
    read.items.extend(twice);
    let extra = (read.open.len() + 1).saturating_sub(OPEN_READS);
    read.open.drain(..extra);
    read.open.push(OpenRead {
        token: token.clone(),
        at,
        pages: read.pages.clone(),
        items: now,
    });
    db.set_app_metadata(READ_BY_RUNS_KEY, &serde_json::to_string(&read)?)
        .await?;
    Ok(Some(token))
}

/// The run that read the list under `token` is done with it: what it left
/// starts no other run until something new comes. `Some(false)` when the pages
/// changed since, by its own page too: what it left may have its place there,
/// so it has to look once more. `None` when no list has the token.
pub async fn run_is_done(db: &MemoryDB, token: &str) -> Result<Option<bool>, WenlanError> {
    let _guard = READ_BY_RUNS_LOCK.lock().await;
    let mut read = read_by_runs(db).await?;
    let Some(at) = read.open.iter().position(|open| open.token == token) else {
        return Ok(None);
    };
    let done = read.open.remove(at);
    let same = done.pages == read.pages;
    if same {
        read.items.extend(done.items);
    }
    db.set_app_metadata(READ_BY_RUNS_KEY, &serde_json::to_string(&read)?)
        .await?;
    Ok(Some(same))
}

/// Remember which of these items the page that exists may not take now.
async fn refused_to_a_run(
    db: &MemoryDB,
    page_id: &str,
    item_ids: &[String],
) -> Result<(), WenlanError> {
    let mut refused = new_material(db, &ReadScope::Global).await?;
    refused.retain(|m| item_ids.contains(&m.item.item_id));
    let ids: Vec<String> = refused.iter().flat_map(|m| m.source_ids.clone()).collect();
    let may = crate::page_waits::that_may_grow(db, page_id, &ids).await?;
    refused.retain(|m| !m.source_ids.iter().all(|id| may.contains(id)));
    let refused: Vec<_> = refused
        .into_iter()
        .map(|m| (m.item.item_id, m.item.last_modified))
        .collect();
    let _guard = READ_BY_RUNS_LOCK.lock().await;
    let mut read = read_by_runs(db).await?;
    read.refused.extend(refused);
    db.set_app_metadata(READ_BY_RUNS_KEY, &serde_json::to_string(&read)?)
        .await
}

/// Whether runs have read all that waits and left it: only short items, or
/// ones a page that exists may not take now, none new or changed. Another run
/// would pay to find the same, so none starts for them until something new
/// comes. The list still shows them.
async fn all_left(db: &MemoryDB, waiting: &[NewMaterial]) -> Result<bool, WenlanError> {
    let read = read_by_runs(db).await?;
    Ok(!waiting.is_empty()
        && waiting.iter().all(|m| {
            let key = (m.item.item_id.clone(), m.item.last_modified);
            let short = (m.item.chars as usize) < MIN_SINGLE_SOURCE_CHARS;
            read.refused.contains(&key) || (short && read.items.contains(&key))
        }))
}

/// How many items are worth starting a run for ([`all_left`]).
pub async fn worth_a_run(db: &MemoryDB, scope: &ReadScope) -> Result<usize, WenlanError> {
    let waiting = new_material(db, scope).await?;
    Ok(if all_left(db, &waiting).await? {
        0
    } else {
        waiting.len()
    })
}

/// A library with this many notes is established and no longer gets the
/// getting-started next step. The app's checklist uses the same line.
pub const ESTABLISHED_LIBRARY_NOTES: i64 = 10;

/// Where a new library stands and what the user does next, for every AI tool
/// that reads the Brief. `None` once the library is established or the user
/// has asked an AI tool about their notes (the checklist's last step).
pub async fn getting_started(
    db: &MemoryDB,
    grant: &crate::truth_contract::TruthGrant,
) -> Result<Option<wenlan_types::GettingStarted>, WenlanError> {
    use wenlan_types::GettingStartedStep;
    let notes = db.count_notes(grant).await?;
    if notes >= ESTABLISHED_LIBRARY_NOTES {
        return Ok(None);
    }
    let asked = db
        .list_milestones()
        .await?
        .iter()
        .any(|milestone| milestone.id == crate::onboarding::MilestoneId::FirstRecall);
    if asked && notes > 0 {
        return Ok(None);
    }
    let material = new_material(db, &ReadScope::Global).await?;
    let waiting = worth_a_run(db, &ReadScope::Global).await?;
    let held = material.iter().filter(|m| m.item.held).count();
    let next = if notes > 0 {
        GettingStartedStep::Ask
    } else if waiting > 0 && held == waiting {
        GettingStartedStep::Writing
    } else if waiting > 0 {
        GettingStartedStep::WritePages
    } else {
        GettingStartedStep::AddMaterial
    };
    Ok(Some(wenlan_types::GettingStarted {
        pages: u32::try_from(notes).unwrap_or(u32::MAX),
        waiting: u32::try_from(waiting).unwrap_or(u32::MAX),
        held: u32::try_from(held).unwrap_or(u32::MAX),
        next,
    }))
}

/// A page of [`new_material`]: `(items, total, next cursor)`. The cursor is
/// the offset of the next page.
pub async fn list_new(
    db: &MemoryDB,
    scope: &ReadScope,
    limit: usize,
    cursor: Option<&str>,
) -> Result<NewList, WenlanError> {
    list_new_for(
        &crate::truth_contract::TruthGrant::Automatic,
        db,
        scope,
        limit,
        cursor,
    )
    .await
}

pub async fn list_new_for(
    grant: &crate::truth_contract::TruthGrant,
    db: &MemoryDB,
    scope: &ReadScope,
    limit: usize,
    cursor: Option<&str>,
) -> Result<NewList, WenlanError> {
    let all = new_material(db, scope).await?;
    let total = all.len();
    let start = cursor
        .and_then(|c| c.parse::<usize>().ok())
        .unwrap_or(0)
        .min(total);
    let limit = limit.clamp(1, 200);
    let end = (start + limit).min(total);
    let mut kinds: BTreeMap<String, u32> = BTreeMap::new();
    for m in &all {
        *kinds.entry(m.item.kind.clone()).or_default() += 1;
    }
    // On the first page only: grouping reads them once.
    let mut page_titles: Vec<String> = Vec::new();
    if total > 0 && start == 0 {
        match db
            .recent_notes(MAX_PAGE_TITLES * 4 + db.stopped_page_count(grant).await?)
            .await
        {
            Ok(notes) => {
                let ids = notes
                    .iter()
                    .map(|(id, _, _)| id.clone())
                    .collect::<Vec<_>>();
                let stopped = db.stopped_pages(grant, &ids).await?;
                for (id, title, space) in notes {
                    if stopped.contains(&id) {
                        continue;
                    }
                    if page_titles.len() < MAX_PAGE_TITLES
                        && scope.matches(space.as_deref())
                        && !page_titles.contains(&title)
                    {
                        page_titles.push(title);
                    }
                }
            }
            Err(error) => log::warn!("[steep-new] page titles: {error}"),
        }
    }
    Ok(NewList {
        items: all[start..end].iter().map(|m| m.item.clone()).collect(),
        total,
        next_cursor: (end < total).then(|| end.to_string()),
        kinds,
        held: all.iter().filter(|m| m.item.held).count(),
        page_titles,
        all_left: all_left(db, &all).await?,
    })
}

/// One page of the new material, with counts over all of it.
#[derive(Debug, Clone)]
pub struct NewList {
    pub items: Vec<SteepNewItem>,
    pub total: usize,
    /// Runs have read all of it and left it ([`all_left`]).
    pub all_left: bool,
    pub next_cursor: Option<String>,
    /// How many items of each kind, over all of it.
    pub kinds: BTreeMap<String, u32>,
    /// How many items a claim holds now.
    pub held: usize,
    /// The newest existing page titles in scope, for grouping.
    pub page_titles: Vec<String>,
}

/// What a claim hands out.
#[derive(Debug, Clone)]
pub struct NewPageClaim {
    pub token: String,
    pub held_until: i64,
    pub sources: Vec<SteepSource>,
    pub skipped: Vec<String>,
    /// Organizing the sources still need, when `organize` options were given.
    pub organize: Option<SteepOrganizeWork>,
    /// Existing pages the page may link as `[[Title]]`.
    pub link_targets: Vec<String>,
    /// An existing page on this subject: the sources go into it
    /// ([`attach_new`]) instead of a second page.
    pub existing_page: Option<SteepExistingPage>,
    /// The group is small even though enough unclaimed material remains to
    /// reconsider it. Advisory only.
    pub thin_group: bool,
    /// Too little for a page of its own, handed out because `existing_page`
    /// is there: it can only go into that page.
    pub joins_only: bool,
    /// Not all of them may be added to `existing_page` now (UX-ASK-10).
    pub page_stays: bool,
}

// Both manual and automatic scoped claims must still refer to the same
// sources when the create or attachment transaction actually runs.
async fn scoped_source_snapshots(
    db: &MemoryDB,
    sources: &[(String, String)],
    scope: &ReadScope,
) -> Result<Vec<crate::db::CitationSourceSnapshot>, SteepError> {
    if *scope == ReadScope::Global {
        return Ok(Vec::new());
    }
    let mut snapshots = Vec::with_capacity(sources.len());
    for (id, text) in sources {
        let current = match db.citation_sources(std::slice::from_ref(id), scope).await {
            Ok(mut read) => read.pop().flatten(),
            Err(WenlanError::Validation(_)) => None,
            Err(error) => return Err(error.into()),
        };
        let Some(current) = current else {
            return Err(SteepError::CitationGate(
                "A source is no longer available in the page's Space.".into(),
            ));
        };
        // Claiming trims the ends of each chunk.
        let words = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
        if &current.snapshot.source_id != id || !words(&current.full_text).starts_with(&words(text))
        {
            return Err(SteepError::Changed(
                "A source changed during grouping.".into(),
            ));
        }
        snapshots.push(current.snapshot);
    }
    Ok(snapshots)
}

/// Hold `item_ids` (one topic) for one note and number their text.
///
/// With `organize` (the caller's AI tool does the model work, no background
/// model does), the claim also plans the classification and entity
/// detection its sources still need ([`crate::steep_organize`]); the answers
/// land through [`organize_new`] before the page is written.
pub async fn claim_new(
    db: &MemoryDB,
    scope: &ReadScope,
    item_ids: &[String],
    organize: Option<&OrganizeOptions>,
) -> Result<NewPageClaim, SteepError> {
    claim_new_on(db, scope, item_ids, organize, None).await
}

/// [`claim_new`] for a group the caller named `topic`: when an existing
/// page in the claim's Space has that title (years and version numbers
/// aside), the claim offers it as `existing_page`.
pub async fn claim_new_on(
    db: &MemoryDB,
    scope: &ReadScope,
    item_ids: &[String],
    organize: Option<&OrganizeOptions>,
    topic: Option<&str>,
) -> Result<NewPageClaim, SteepError> {
    claim_new_on_for(
        &crate::truth_contract::TruthGrant::Automatic,
        db,
        scope,
        item_ids,
        organize,
        topic,
    )
    .await
}

pub async fn claim_new_on_for(
    grant: &crate::truth_contract::TruthGrant,
    db: &MemoryDB,
    scope: &ReadScope,
    item_ids: &[String],
    organize: Option<&OrganizeOptions>,
    topic: Option<&str>,
) -> Result<NewPageClaim, SteepError> {
    claim_items(db, scope, item_ids, organize, topic, true, grant).await
}

/// [`claim_new_on`] for Automatic. Whether one short item belongs on the page
/// it matches is for an AI tool that reads both to say, so it is refused here,
/// and still offered to the person's AI tool.
pub(crate) async fn claim_unattended(
    db: &MemoryDB,
    scope: &ReadScope,
    item_ids: &[String],
    topic: Option<&str>,
) -> Result<NewPageClaim, SteepError> {
    claim_items(
        db,
        scope,
        item_ids,
        None,
        topic,
        false,
        &crate::truth_contract::TruthGrant::Automatic,
    )
    .await
}

async fn claim_items(
    db: &MemoryDB,
    scope: &ReadScope,
    item_ids: &[String],
    organize: Option<&OrganizeOptions>,
    topic: Option<&str>,
    attended: bool,
    grant: &crate::truth_contract::TruthGrant,
) -> Result<NewPageClaim, SteepError> {
    let topic = topic
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string);
    let mut wanted: Vec<String> = Vec::new();
    for id in item_ids {
        let id = id.trim();
        if !id.is_empty() && !wanted.iter().any(|w| w == id) {
            wanted.push(id.to_string());
        }
    }
    if wanted.is_empty() {
        return Err(SteepError::Invalid("item_ids is empty".into()));
    }
    let started = Instant::now();
    let material = match material_of(db, scope, &wanted).await? {
        Some(material) => material,
        None => new_material(db, scope).await?,
    };
    let read_items = started.elapsed();
    let by_id: HashMap<&str, &NewMaterial> = material
        .iter()
        .map(|m| (m.item.item_id.as_str(), m))
        .collect();
    // A compact list names each item by its short id.
    let by_short_id: HashMap<String, &NewMaterial> = material
        .iter()
        .map(|m| (wenlan_types::steep_short_id(&m.item.item_id), m))
        .collect();

    let now = Instant::now();
    let mut skipped = Vec::new();
    let mut taken: Vec<&NewMaterial> = Vec::new();
    {
        let mut holds = holds();
        holds.expire(now);
        for id in &wanted {
            let found = by_id
                .get(id.as_str())
                .copied()
                .or_else(|| by_short_id.get(id.as_str()).copied());
            match found {
                Some(m)
                    if !holds.by_item.contains_key(&m.item.item_id)
                        && taken.len() < MAX_CLAIM_ITEMS =>
                {
                    if !taken.iter().any(|t| t.item.item_id == m.item.item_id) {
                        taken.push(m)
                    }
                }
                _ => skipped.push(id.clone()),
            }
        }
    }
    if taken.is_empty() {
        return Err(SteepError::NotWaiting(
            "none of these items is free: each is already in a note, held by another run, \
             or gone. List again"
                .into(),
        ));
    }

    let source_ids: Vec<String> = taken
        .iter()
        .flat_map(|m| m.source_ids.iter().cloned())
        .collect();
    let texts = db.unpaged_texts(&source_ids, scope).await?;
    let mut joined: HashMap<String, String> = HashMap::new();
    for (source_id, _, text) in texts {
        let slot = joined.entry(source_id).or_default();
        if !slot.is_empty() {
            slot.push_str("\n\n");
        }
        slot.push_str(text.trim());
    }

    let mut sources: Vec<(String, String)> = Vec::new();
    let mut total_chars = 0usize;
    let mut claimed_items: Vec<String> = Vec::new();
    'items: for m in &taken {
        let mut used_any = false;
        for source_id in &m.source_ids {
            let Some(text) = joined.get(source_id) else {
                continue;
            };
            if text.trim().is_empty() {
                continue;
            }
            if sources.len() >= MAX_CLAIM_SOURCES || total_chars >= CLAIM_CHAR_CAP {
                if !used_any {
                    skipped.push(m.item.item_id.clone());
                }
                break 'items;
            }
            // The claim stores the source whole, and counts it as at most
            // `SOURCE_CHAR_CAP` characters towards a full claim.
            total_chars += text.chars().count().min(SOURCE_CHAR_CAP);
            sources.push((source_id.clone(), text.clone()));
            used_any = true;
        }
        if used_any {
            claimed_items.push(m.item.item_id.clone());
        } else if !skipped.contains(&m.item.item_id) {
            skipped.push(m.item.item_id.clone());
        }
    }
    // Items the loop never reached (the claim filled up) stay on the list.
    for m in &taken {
        let id = &m.item.item_id;
        if !claimed_items.contains(id) && !skipped.contains(id) {
            skipped.push(id.clone());
        }
    }
    if sources.is_empty() {
        return Err(SteepError::Changed(
            "these items have no text left. List again".into(),
        ));
    }
    // A note needs something to say: two sources, or one long enough to
    // stand alone (a long chat, a full vault note). Copies of one sentence are
    // one source.
    let texts: Vec<&str> = sources.iter().map(|(_, text)| text.as_str()).collect();
    let distinct = crate::page_check::distinct_sources(&texts);
    let distinct_chars: usize = distinct.iter().map(|text| text.chars().count()).sum();
    let too_little = distinct.len() < MIN_SOURCES && distinct_chars < MIN_SINGLE_SOURCE_CHARS;

    let snapshots = scoped_source_snapshots(db, &sources, scope).await?;
    // The note goes to the items' Space when they share one, else unfiled.
    let mut spaces = taken
        .iter()
        .filter(|m| claimed_items.contains(&m.item.item_id))
        .map(|m| m.item.space.clone());
    let first = spaces.next().flatten();
    let space = if spaces.all(|s| s == first) {
        first
    } else {
        None
    };
    // Too little for a page of its own can still belong on one that exists.
    let joins = match topic.as_deref() {
        Some(title) if too_little && attended => {
            page_to_join(db, scope, space.as_deref(), title).await?
        }
        _ => None,
    };
    if let Some(page) = &joins {
        let ids: Vec<String> = sources.iter().map(|(id, _)| id.clone()).collect();
        only_what_may_join(db, &page.page_id, &ids).await?;
    }
    if too_little && joins.is_none() {
        return Err(SteepError::Invalid(format!(
            "too little to make a note from ({distinct_chars} characters from one source; copies count once). Group it with related items, claim it with the exact title of the page in the same Space it belongs to as the topic, or leave it for later"
        )));
    }
    let waiting_after_claim = new_material_count(db, scope)
        .await?
        .saturating_sub(claimed_items.len());
    let thin_group = !too_little
        && sources.len() < THIN_GROUP_SOURCES
        && waiting_after_claim >= PLENTY_WAITING_ITEMS;

    let token = uuid::Uuid::new_v4().to_string();
    let until = now + NEW_PAGE_HOLD;
    {
        let mut holds = holds();
        holds.expire(Instant::now());
        if let Some(clash) = claimed_items
            .iter()
            .find(|i| holds.by_item.contains_key(*i))
        {
            return Err(SteepError::NotWaiting(format!(
                "another run took {clash} just now. List again"
            )));
        }
        for item in &claimed_items {
            holds.by_item.insert(item.clone(), token.clone());
        }
        holds.by_token.insert(
            token.clone(),
            NewClaim {
                item_ids: claimed_items,
                sources: sources.clone(),
                snapshots: snapshots.clone(),
                space: space.clone(),
                scope: scope.clone(),
                until,
                organize: Vec::new(),
                topic: topic.clone(),
                new_page_only: false,
                joins: joins.clone(),
            },
        );
    }
    let held_until = chrono::Utc::now().timestamp() + NEW_PAGE_HOLD.as_secs() as i64;
    let source_ids: Vec<String> = sources.iter().map(|(id, _)| id.clone()).collect();
    // Planning runs after the hold, so no other run can claim these sources
    // while their model-free entity steps commit. A failure leaves the claim
    // as it was before organizing existed: the page can still be written.
    let read_sources = started.elapsed();
    let mut organize_work = None;
    if let Some(options) = organize.filter(|_| !too_little) {
        match crate::steep_organize::plan(db, options, &source_ids, scope).await {
            Ok(tasks) => {
                organize_work = crate::steep_organize::work(&tasks);
                if let Some(claim) = holds().by_token.get_mut(&token) {
                    claim.organize = tasks;
                }
            }
            Err(error) => log::warn!("[steep-new] organize planning failed: {error}"),
        }
    }
    let planned = started.elapsed();
    let existing_page = match joins {
        Some(page) => Some(page),
        None => existing_page(db, scope, space.as_deref(), &source_ids, topic.as_deref()).await,
    };
    if let Some(page) = &existing_page {
        if !db
            .stopped_pages(grant, std::slice::from_ref(&page.page_id))
            .await?
            .is_empty()
        {
            holds().drop_token(&token);
            return Err(
                WenlanError::AgentDisabled(crate::truth_contract::PAGE_STOPPED.into()).into(),
            );
        }
    }
    let page_stays = match &existing_page {
        Some(page) => only_what_may_join(db, &page.page_id, &source_ids)
            .await
            .is_err(),
        None => false,
    };
    if let Some(page) = existing_page.as_ref().filter(|_| page_stays) {
        // Left there, they start no run of their own.
        let items = holds().by_token.get(&token).map(|c| c.item_ids.clone());
        refused_to_a_run(db, &page.page_id, &items.unwrap_or_default()).await?;
    }
    let link_targets = link_targets(
        grant,
        db,
        scope,
        space.as_deref(),
        &sources,
        existing_page.as_ref().map(|page| page.page_id.as_str()),
    )
    .await;
    if scope != &ReadScope::Global {
        let current = match scoped_source_snapshots(db, &sources, scope).await {
            Ok(current) => current,
            Err(error) => {
                holds().drop_token(&token);
                return Err(match error {
                    SteepError::Db(WenlanError::Validation(_))
                    | SteepError::Db(WenlanError::Conflict(_))
                    | SteepError::CitationGate(_) => {
                        SteepError::Changed("a source changed or left this Space. Nothing was handed out; list and claim again".into())
                    }
                    other => other,
                });
            }
        };
        if current != snapshots {
            holds().drop_token(&token);
            return Err(SteepError::Changed(
                "a source changed or left this Space. Nothing was handed out; list and claim again"
                    .into(),
            ));
        }
    }
    log::info!(
        "[steep-new] claim of {} sources: items {:?}, sources {:?}, organize {:?}, total {:?}",
        sources.len(),
        read_items,
        read_sources,
        planned,
        started.elapsed()
    );
    let handed = texts_handed_out(&sources);
    Ok(NewPageClaim {
        token,
        held_until,
        sources: sources
            .into_iter()
            .zip(handed)
            .enumerate()
            .map(|(i, ((memory_id, _), text))| SteepSource {
                n: u32::try_from(i + 1).unwrap_or(u32::MAX),
                memory_id,
                text,
            })
            .collect(),
        skipped,
        organize: organize_work,
        link_targets,
        existing_page,
        thin_group,
        joins_only: too_little,
        page_stays,
    })
}

/// A held claim, its hold renewed for another [`NEW_PAGE_HOLD`].
fn renew(token: &str) -> Result<NewClaim, SteepError> {
    let mut holds = holds();
    holds.expire(Instant::now());
    let claim = holds.by_token.get_mut(token).ok_or(SteepError::TokenGone)?;
    claim.until = Instant::now() + NEW_PAGE_HOLD;
    Ok(claim.clone())
}

/// A held claim's organize tasks still without an answer, as a helper on a
/// small model fetches them with nothing but the token: the main model never
/// passes source text on. `scope` is the caller's: a Space-locked caller
/// reads only a claim made in its Space. Needs no model.
pub async fn organize_tasks_new(
    db: &MemoryDB,
    token: &str,
    scope: &ReadScope,
) -> Result<Option<SteepOrganizeWork>, SteepError> {
    let claim = renew(token)?;
    if *scope != ReadScope::Global && claim.scope != *scope {
        return Err(SteepError::TokenGone);
    }
    validate_claim_scope(db, token, &claim).await?;
    Ok(crate::steep_organize::work(&claim.organize))
}

async fn validate_claim_scope(
    db: &MemoryDB,
    token: &str,
    claim: &NewClaim,
) -> Result<(), SteepError> {
    if claim.scope == ReadScope::Global {
        return Ok(());
    }
    let current = match scoped_source_snapshots(db, &claim.sources, &claim.scope).await {
        Ok(current) => current,
        Err(error) => {
            holds().drop_token(token);
            return Err(match error {
                SteepError::Db(WenlanError::Validation(_))
                | SteepError::Db(WenlanError::Conflict(_))
                | SteepError::CitationGate(_) => SteepError::Changed(
                    "a source changed or left this Space since the claim. Nothing was organized; list and claim again".into(),
                ),
                other => other,
            });
        }
    };
    if current != claim.snapshots {
        holds().drop_token(token);
        return Err(SteepError::Changed(
            "a source changed or left this Space since the claim. Nothing was organized; list and claim again".into(),
        ));
    }
    Ok(())
}

/// Words too common to tell two titles apart.
const TITLE_STOPWORDS: &[&str] = &[
    "a", "an", "and", "the", "of", "in", "on", "for", "to", "with", "my", "our", "notes", "note",
    "about", "&", "和", "與", "的", "筆記",
];

/// How close two titles are, 0 to 1, from their normalized words: 1 when
/// they share every word, else the share of words in common, counted only
/// when they have at least two in common or one title's words are all in
/// the other ("Portugal trip" and "Portugal trip and food"). A one-word
/// title in a script without spaces matches a title that contains it.
fn title_closeness_with(a: &str, b: &str, key: fn(&str) -> String) -> f64 {
    let (ka, kb) = (key(a), key(b));
    if ka.is_empty() || kb.is_empty() {
        return 0.0;
    }
    if ka == kb {
        return 1.0;
    }
    let words = |key: &str| -> std::collections::BTreeSet<String> {
        key.split(' ')
            .filter(|w| !TITLE_STOPWORDS.contains(w))
            .map(str::to_string)
            .collect()
    };
    let (wa, wb) = (words(&ka), words(&kb));
    if wa.is_empty() || wb.is_empty() {
        return 0.0;
    }
    if wa == wb {
        return 1.0;
    }
    let shared = wa.intersection(&wb).count();
    let (small, large) = if wa.len() <= wb.len() {
        (&wa, &wb)
    } else {
        (&wb, &wa)
    };
    if small.len() == 1 && shared == 0 {
        let only = small.iter().next().map(String::as_str).unwrap_or("");
        if !only.is_ascii() && only.chars().count() >= 2 && large.iter().any(|w| w.contains(only)) {
            return 0.8;
        }
        return 0.0;
    }
    let union = wa.union(&wb).count();
    let jaccard = shared as f64 / union as f64;
    if (small.len() >= 2 && shared == small.len()) || shared >= 2 {
        jaccard.max(if shared == small.len() { 0.75 } else { 0.0 })
    } else {
        0.0
    }
}

/// Subject closeness for the claim-time existing-page suggestion. Dates,
/// years and versions do not prevent the caller from seeing a possible match.
fn loose_title_closeness(a: &str, b: &str) -> f64 {
    title_closeness_with(a, b, loose_title_key)
}

/// Whether `title` names the entity called `name`: close to it, or holding
/// every word of it ("Mira's kiln" names Mira; "Billing migration" does not
/// name "Onboarding v2 setup checklist").
fn names_subject_with(name: &str, title: &str, key: fn(&str) -> String) -> bool {
    if title_closeness_with(name, title, key) >= TITLE_CLOSE_ENOUGH {
        return true;
    }
    let words = |text: &str| -> Vec<String> {
        key(text)
            .split(' ')
            .filter(|w| !w.is_empty() && !TITLE_STOPWORDS.contains(w))
            .map(str::to_string)
            .collect()
    };
    let (name_words, title_words) = (words(name), words(title));
    !name_words.is_empty()
        && name_words.iter().all(|w| {
            title_words.iter().any(|t| {
                t == w || (!w.is_ascii() && w.chars().count() >= 2 && t.contains(w.as_str()))
            })
        })
}

/// Whether `title` names the entity called `name` as its only subject:
/// [`names_subject_with`], and the title does not join the name to another thing
/// of the same rank ("Lisbon and Porto 2026", "Billing & Onboarding"): such
/// a note is about both, and so about neither one entity. What a title
/// joins counts as another thing when it starts with a capital letter or is
/// in a script without capitals; "Portugal trip and food" is still about
/// Portugal.
fn names_sole_subject_with(name: &str, title: &str, key: fn(&str) -> String) -> bool {
    if !names_subject_with(name, title, key) {
        return false;
    }
    // "Rock and Roll" for the entity Rock and Roll.
    if title_closeness_with(name, title, key) >= TITLE_CLOSE_ENOUGH {
        return true;
    }
    const JOINS: &[&str] = &[
        "and", "&", "+", "vs", "vs.", "versus", "or", "/", "和", "與", "与", "及", "跟",
    ];
    let name_key = key(name);
    let mut sides: Vec<Vec<&str>> = vec![Vec::new()];
    for word in title.split_whitespace() {
        if JOINS.contains(&word.to_lowercase().as_str()) {
            sides.push(Vec::new());
        } else if let Some(side) = sides.last_mut() {
            side.push(word);
        }
    }
    let sides: Vec<String> = sides
        .into_iter()
        .map(|side| side.join(" "))
        .filter(|side| !key(side).is_empty())
        .collect();
    if sides.len() < 2 {
        return true;
    }
    let is_name = |side: &str| names_subject_with(name, side, key) || key(side) == name_key;
    sides.iter().filter(|side| !is_name(side)).all(|side| {
        let first = side.chars().find(|c| c.is_alphabetic());
        // Another thing of the same rank: a proper name, or a word in a
        // script that has no capitals to tell.
        !first.is_some_and(|c| c.is_uppercase() || !c.is_ascii())
    })
}

/// Least title closeness for a topic to name an existing page.
const TITLE_CLOSE_ENOUGH: f64 = 0.6;

/// The page in the item's own Space with exactly this title, for an item too
/// short for a page of its own. Never one shared on its own: the people it is
/// shared with were given that page only.
async fn page_to_join(
    db: &MemoryDB,
    scope: &ReadScope,
    space: Option<&str>,
    title: &str,
) -> Result<Option<SteepExistingPage>, WenlanError> {
    let key = strict_title_key(title);
    if key.is_empty() || !scope.matches(space) {
        return Ok(None);
    }
    let facts = tokio::task::spawn_blocking(crate::db::derived_space::SpaceFacts::here)
        .await
        .map_err(|error| WenlanError::Validation(format!("sharing settings: {error}")))?;
    Ok(db
        .notes_titled(title)
        .await?
        .into_iter()
        .chain(db.recent_notes(TITLE_MATCH_NOTES).await?)
        .find(|(id, title, page_space)| {
            page_space.as_deref() == space
                && strict_title_key(title) == key
                && !facts.shared_alone(id)
        })
        .map(|(page_id, title, _)| SteepExistingPage { page_id, title }))
}

/// An existing note on a claim's subject in the caller's scope: the note in
/// the claim's Space (`space`) about the first entity a strict majority of
/// the sources mention that has one, else a note whose title matches `topic`
/// ([`loose_title_closeness`], the closest, newest first), in the claim's Space
/// before any other. Best effort: a failed read offers none.
async fn existing_page(
    db: &MemoryDB,
    scope: &ReadScope,
    space: Option<&str>,
    source_ids: &[String],
    topic: Option<&str>,
) -> Option<SteepExistingPage> {
    let fits = |page_space: &Option<String>| {
        page_space.as_deref() == space && scope.matches(page_space.as_deref())
    };
    let entities = majority_entities(db, source_ids)
        .await
        .unwrap_or_else(|error| {
            log::warn!("[steep-new] existing page: {error}");
            Vec::new()
        });
    // A note about an entity the sources mention is this group's page only
    // when that entity is the subject of both: named by the note's title and
    // by the group's topic. A note can carry an entity that is not its
    // subject (most of its sources mentioned it in passing).
    let names = db
        .entity_page_titles(&entities)
        .await
        .unwrap_or_else(|error| {
            log::warn!("[steep-new] existing page: {error}");
            Vec::new()
        });
    for entity_id in entities {
        let Some((_, name)) = names.iter().find(|(id, _)| *id == entity_id) else {
            continue;
        };
        if topic.is_some_and(|topic| !names_sole_subject_with(name, topic, loose_title_key)) {
            continue;
        }
        match db.notes_about_entity(&entity_id).await {
            Ok(notes) => {
                if let Some((page_id, title, _)) =
                    notes.into_iter().find(|(_, title, page_space)| {
                        fits(page_space) && names_sole_subject_with(name, title, loose_title_key)
                    })
                {
                    return Some(SteepExistingPage { page_id, title });
                }
            }
            Err(error) => log::warn!("[steep-new] existing page: {error}"),
        }
    }
    let topic = topic?;
    if loose_title_key(topic).is_empty() {
        return None;
    }
    let mut notes = db.notes_titled(topic).await.unwrap_or_else(|error| {
        log::warn!("[steep-new] existing page: {error}");
        Vec::new()
    });
    match db.recent_notes(TITLE_MATCH_NOTES).await {
        Ok(recent) => notes.extend(recent),
        Err(error) => log::warn!("[steep-new] existing page: {error}"),
    }
    // The closest note in the claim's Space; else, when the claim's Space
    // has none, the closest in another Space the caller reads: the sources
    // go into it rather than a second page on the subject.
    let mut best: Option<(f64, String, String)> = None;
    let mut best_elsewhere: Option<(f64, String, String)> = None;
    for (page_id, title, page_space) in notes {
        if !scope.matches(page_space.as_deref()) {
            continue;
        }
        let close = loose_title_closeness(topic, &title);
        if close < TITLE_CLOSE_ENOUGH {
            continue;
        }
        let slot = if page_space.as_deref() == space {
            &mut best
        } else {
            &mut best_elsewhere
        };
        // Newest first: an equally close older note does not win.
        if slot.as_ref().is_none_or(|(b, _, _)| close > *b) {
            *slot = Some((close, page_id, title));
        }
    }
    best.or(best_elsewhere)
        .map(|(_, page_id, title)| SteepExistingPage { page_id, title })
}

/// A held claim's `link_targets` and `existing_page` as they are now: pages
/// written since the claim (by this run's earlier groups) count. Needs no
/// model, and leaves the claim as it is.
pub async fn links_new(db: &MemoryDB, token: &str) -> Result<SteepNewLinksResponse, SteepError> {
    links_new_for(&crate::truth_contract::TruthGrant::Automatic, db, token).await
}

pub async fn links_new_for(
    grant: &crate::truth_contract::TruthGrant,
    db: &MemoryDB,
    token: &str,
) -> Result<SteepNewLinksResponse, SteepError> {
    let claim = renew(token)?;
    let source_ids: Vec<String> = claim.sources.iter().map(|(id, _)| id.clone()).collect();
    let space = claim.space.as_deref();
    let existing_page =
        existing_page(db, &claim.scope, space, &source_ids, claim.topic.as_deref()).await;
    let link_targets = link_targets(
        grant,
        db,
        &claim.scope,
        space,
        &claim.sources,
        existing_page.as_ref().map(|page| page.page_id.as_str()),
    )
    .await;
    let existing_page = match existing_page {
        Some(page)
            if db
                .stopped_pages(grant, std::slice::from_ref(&page.page_id))
                .await?
                .is_empty() =>
        {
            Some(page)
        }
        _ => None,
    };
    Ok(SteepNewLinksResponse {
        link_targets,
        existing_page,
        next_step: String::new(),
    })
}

/// Existing pages a note from `sources` (`(memory id, text)`) may link,
/// best first: notes written from vault notes that the sources' vault notes
/// link to as `[[Note]]` or are linked from, then notes whose title the
/// sources' text names, then notes that share the most entities with the
/// sources (the note is about one, or cites memories that mention one).
/// `existing` (the claim's existing page, which the sources go into) is
/// never one. Each comes as the label a `[[link]]` in a note born in `space`
/// resolves with: the bare title when that reaches this exact note, otherwise
/// `Space/Title` for a note in a named Space. Entity pages are not offered: a
/// wikilink never resolves to one. A note in a Space shared with other people
/// is offered only that Space's titles. Best effort: a failed read offers none.
async fn link_targets(
    grant: &crate::truth_contract::TruthGrant,
    db: &MemoryDB,
    scope: &ReadScope,
    space: Option<&str>,
    sources: &[(String, String)],
    existing: Option<&str>,
) -> Vec<String> {
    let source_ids: Vec<String> = sources.iter().map(|(id, _)| id.clone()).collect();
    let raw: String = sources
        .iter()
        .map(|(_, text)| text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let text = raw.to_lowercase();
    let mut candidates: Vec<(String, String, Option<String>)> = vault_linked_notes(db, sources)
        .await
        .unwrap_or_else(|error| {
            log::warn!("[steep-new] link targets: {error}");
            Vec::new()
        });
    let Ok(extra) = db.stopped_page_count(grant).await else {
        return Vec::new();
    };
    let mut named = 0;
    match db.recent_notes(TITLE_MATCH_NOTES + extra).await {
        Ok(notes) => {
            let ids = notes
                .iter()
                .map(|(id, _, _)| id.clone())
                .collect::<Vec<_>>();
            let Ok(stopped) = db.stopped_pages(grant, &ids).await else {
                return Vec::new();
            };
            for (page_id, title, page_space) in notes {
                if stopped.contains(&page_id) {
                    continue;
                }
                if named < MAX_LINK_TARGETS * 2
                    && names_in_text(&text, &title)
                    && !named_only_in_passing(&raw, &title)
                {
                    named += 1;
                    candidates.push((page_id, title, page_space));
                }
            }
        }
        Err(error) => log::warn!("[steep-new] link targets: {error}"),
    }
    let mut entity_ids: Vec<String> = match db.source_entity_links(&source_ids).await {
        Ok(links) => links.into_iter().map(|(_, entity, _)| entity).collect(),
        Err(error) => {
            log::warn!("[steep-new] link targets: {error}");
            Vec::new()
        }
    };
    entity_ids.sort();
    entity_ids.dedup();
    match db
        .notes_sharing_entities(&entity_ids, MAX_LINK_TARGETS * 3 + extra)
        .await
    {
        Ok(pages) => candidates.extend(
            pages
                .into_iter()
                .map(|(page_id, title, page_space, _)| (page_id, title, page_space)),
        ),
        Err(error) => log::warn!("[steep-new] link targets: {error}"),
    }
    // Reads the sharing settings: not on the async thread. A failure leaves
    // every Space counted as shared.
    let facts = tokio::task::spawn_blocking(crate::db::derived_space::SpaceFacts::here)
        .await
        .unwrap_or_default();
    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<String> = Vec::new();
    let ids = candidates
        .iter()
        .map(|(id, _, _)| id.clone())
        .collect::<Vec<_>>();
    let Ok(stopped) = db.stopped_pages(grant, &ids).await else {
        return Vec::new();
    };
    for (page_id, title, page_space) in candidates {
        if stopped.contains(&page_id) {
            continue;
        }
        if out.len() >= MAX_LINK_TARGETS {
            break;
        }
        if existing == Some(page_id.as_str())
            || !seen.insert(page_id.clone())
            || !scope.matches(page_space.as_deref())
            || !facts.may_mix(existing, space, page_space.as_deref())
        {
            continue;
        }
        let bare_resolves = if page_space.as_deref() == space {
            true
        } else {
            crate::synthesis::wikilinks::resolve_against_pages(
                db,
                std::slice::from_ref(&title),
                space,
            )
            .await
            .ok()
            .and_then(|links| links.into_iter().next())
            .and_then(|link| link.target_page_id)
            .is_some_and(|resolved| resolved == page_id)
        };
        let label = if bare_resolves {
            title
        } else if let Some(other) = page_space.as_deref() {
            format!("{other}/{title}")
        } else {
            continue;
        };
        let resolves = crate::synthesis::wikilinks::resolve_against_pages(
            db,
            std::slice::from_ref(&label),
            space,
        )
        .await
        .ok()
        .and_then(|links| links.into_iter().next())
        .and_then(|link| link.target_page_id)
        .is_some_and(|resolved| resolved == page_id);
        if resolves && !out.contains(&label) {
            out.push(label);
        }
    }
    out
}

/// Related pages `content` could still link. Candidate generation uses only
/// existing vault links, title mentions and shared entities; this removes the
/// saved page itself and any target its current wikilinks already resolve to.
pub async fn unused_link_targets(
    db: &MemoryDB,
    scope: &ReadScope,
    space: Option<&str>,
    sources: &[(String, String)],
    page_id: &str,
    content: &str,
) -> Vec<String> {
    unused_link_targets_for(
        &crate::truth_contract::TruthGrant::Automatic,
        db,
        scope,
        space,
        sources,
        page_id,
        content,
    )
    .await
}

pub async fn unused_link_targets_for(
    grant: &crate::truth_contract::TruthGrant,
    db: &MemoryDB,
    scope: &ReadScope,
    space: Option<&str>,
    sources: &[(String, String)],
    page_id: &str,
    content: &str,
) -> Vec<String> {
    let candidates = link_targets(grant, db, scope, space, sources, Some(page_id)).await;
    if candidates.is_empty() {
        return candidates;
    }
    let written = crate::synthesis::wikilinks::extract_wikilinks(content);
    let used_ids: HashSet<String> =
        crate::synthesis::wikilinks::resolve_against_pages(db, &written, space)
            .await
            .unwrap_or_default()
            .into_iter()
            .filter_map(|link| link.target_page_id)
            .collect();
    let written_lower: HashSet<String> = written
        .into_iter()
        .map(|label| label.trim().to_lowercase())
        .collect();
    let resolved =
        match crate::synthesis::wikilinks::resolve_against_pages(db, &candidates, space).await {
            Ok(resolved) => resolved,
            Err(_) => {
                return candidates
                    .into_iter()
                    .filter(|label| !written_lower.contains(&label.trim().to_lowercase()))
                    .collect()
            }
        };
    candidates
        .into_iter()
        .zip(resolved)
        .filter_map(|(label, link)| {
            let already_used = written_lower.contains(&label.trim().to_lowercase())
                || link
                    .target_page_id
                    .as_ref()
                    .is_some_and(|target| used_ids.contains(target));
            (!already_used).then_some(label)
        })
        .collect()
}

/// The name a vault note goes by in `[[links]]`: the file name of the note
/// a memory's source id comes from (`<source>::<path>::<n>`), without
/// `.md`. `None` for a memory that is no vault note.
fn vault_note_name(source_id: &str) -> Option<&str> {
    let (_, path) = item_key(source_id).rsplit_once("::")?;
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let stem = file.get(..file.len().checked_sub(3)?)?;
    let name = stem.trim();
    (file[stem.len()..].eq_ignore_ascii_case(".md") && !name.is_empty()).then_some(name)
}

/// The vault note names `text` links to as `[[Note]]`, `[[folder/Note]]`,
/// `[[Note#Heading]]` or `[[Note|shown]]`.
fn linked_note_names(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for label in crate::synthesis::wikilinks::extract_wikilinks(text) {
        let file = label.rsplit(['/', '\\']).next().unwrap_or(&label).trim();
        let name = match file.len().checked_sub(3) {
            Some(cut) if file.is_char_boundary(cut) && file[cut..].eq_ignore_ascii_case(".md") => {
                file[..cut].trim()
            }
            _ => file,
        };
        if !name.is_empty() && !out.iter().any(|n| same_note_name(n, name)) {
            out.push(name.to_string());
        }
    }
    out
}

/// Whether two vault note names name one note: Obsidian matches them case
/// aside.
fn same_note_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// Most vault note names one claim looks up links for, each way.
const MAX_LINKED_NAMES: usize = 200;

/// Notes written from vault notes that are linked with the claim's vault
/// notes: a note one of `sources` links to as `[[Note]]`, or a note whose
/// own text links to one of the sources' notes. The note with the most such
/// links comes first, then the newest. The strongest sign two pages belong
/// together: the user linked their notes by hand.
async fn vault_linked_notes(
    db: &MemoryDB,
    sources: &[(String, String)],
) -> Result<Vec<(String, String, Option<String>)>, WenlanError> {
    let mut own: Vec<String> = Vec::new();
    for (source_id, _) in sources {
        if let Some(name) = vault_note_name(source_id) {
            if !own.iter().any(|n| same_note_name(n, name)) {
                own.push(name.to_string());
            }
        }
    }
    let mut linked: Vec<String> = Vec::new();
    for (_, text) in sources {
        for name in linked_note_names(text) {
            let known = |n: &String| same_note_name(n, &name);
            if !own.iter().any(known) && !linked.iter().any(known) {
                linked.push(name);
            }
        }
    }
    own.truncate(MAX_LINKED_NAMES);
    linked.truncate(MAX_LINKED_NAMES);
    // (page id, title, space, links), newest first as found.
    let mut found: Vec<(String, String, Option<String>, usize)> = Vec::new();
    let mut add = |page_id: &str, title: &str, page_space: &Option<String>| match found
        .iter_mut()
        .find(|(id, ..)| id == page_id)
    {
        Some(entry) => entry.3 += 1,
        None => found.push((
            page_id.to_string(),
            title.to_string(),
            page_space.clone(),
            1,
        )),
    };
    // The notes the sources link to: pages citing a memory of that note.
    if !linked.is_empty() {
        let probes: Vec<String> = linked
            .iter()
            .map(|name| format!("{}.md::", name.to_ascii_lowercase()))
            .collect();
        let mut seen: HashSet<(String, String)> = HashSet::new();
        for (page_id, title, page_space, source_id) in db.notes_citing_sources_with(&probes).await?
        {
            let Some(name) = vault_note_name(&source_id) else {
                continue;
            };
            if linked.iter().any(|n| same_note_name(n, name))
                && seen.insert((page_id.clone(), name.to_lowercase()))
            {
                add(&page_id, &title, &page_space);
            }
        }
    }
    // The notes that link to the sources' notes: pages citing a memory
    // whose text links to one.
    if !own.is_empty() {
        // The name alone: a link can name the note's folder first.
        let probes: Vec<String> = own.iter().map(|name| name.to_ascii_lowercase()).collect();
        let mut seen: HashSet<(String, String)> = HashSet::new();
        for (page_id, title, page_space, text) in db.notes_citing_text_with(&probes).await? {
            for name in linked_note_names(&text) {
                if own.iter().any(|n| same_note_name(n, &name))
                    && seen.insert((page_id.clone(), name.to_lowercase()))
                {
                    add(&page_id, &title, &page_space);
                }
            }
        }
    }
    // Stable: equally linked notes keep the newest-first order they came in.
    found.sort_by_key(|entry| std::cmp::Reverse(entry.3));
    Ok(found
        .into_iter()
        .map(|(page_id, title, page_space, _)| (page_id, title, page_space))
        .collect())
}

/// Whether lowercased `text` names the page `title` as a whole phrase. A
/// title of under four characters (an initialism, a one-word stub) counts
/// for nothing: too many texts contain it by chance.
fn names_in_text(text: &str, title: &str) -> bool {
    let wanted = title.trim().to_lowercase();
    if wanted.chars().count() < 4 {
        return false;
    }
    !whole_phrase_starts(text, &wanted).is_empty()
}

/// Where `wanted` stands in `text` as a whole phrase, by byte offset.
fn whole_phrase_starts(text: &str, wanted: &str) -> Vec<usize> {
    let mut out = Vec::new();
    if wanted.is_empty() {
        return out;
    }
    let mut from = 0;
    while let Some(at) = text[from..].find(wanted) {
        let start = from + at;
        let end = start + wanted.len();
        let before = text[..start].chars().next_back();
        let after = text[end..].chars().next();
        let edge = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric() || !c.is_ascii());
        if edge(before) && edge(after) {
            out.push(start);
        }
        from = start + wanted.chars().next().map_or(1, char::len_utf8);
    }
    out
}

/// Whether the sources' `raw` text names the one-word English page `title`
/// only in passing: once, and in lower case, as a common word ("bought a
/// garden hose" in a note on finances) rather than a name ("Oslo"). Such a
/// page is still offered when it shares an entity with the sources.
fn named_only_in_passing(raw: &str, title: &str) -> bool {
    let title = title.trim();
    if !title.is_ascii() || title.contains(|c: char| !c.is_ascii_alphanumeric()) {
        return false;
    }
    // ASCII lowercasing keeps every byte offset, so a mention found in the
    // lowered text sits at the same place in `raw`.
    let lowered = raw.to_ascii_lowercase();
    let starts = whole_phrase_starts(&lowered, &title.to_ascii_lowercase());
    starts.len() == 1
        && !raw[starts[0]..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_uppercase())
}

/// An entity `source_ids` mention whose entity page has the same strict title,
/// as `(entity id, its title)`.
async fn strict_entity_titled(
    db: &MemoryDB,
    source_ids: &[String],
    title: &str,
) -> Result<Option<(String, String)>, WenlanError> {
    let key = strict_title_key(title);
    if key.is_empty() {
        return Ok(None);
    }
    let mut entity_ids: Vec<String> = db
        .source_entity_links(source_ids)
        .await?
        .into_iter()
        .map(|(_, entity, _)| entity)
        .collect();
    entity_ids.sort();
    entity_ids.dedup();
    Ok(db
        .entity_page_titles(&entity_ids)
        .await?
        .into_iter()
        .find(|(_, entity_title)| strict_title_key(entity_title) == key))
}

/// `name` with each word written as `title` writes it, ASCII case aside:
/// ("kitchen renovation", "Kitchen Renovation 2023") gives "Kitchen
/// Renovation". Only ASCII case changes, so the result still equals `name`
/// to SQL `LOWER`.
fn cased_like(name: &str, title: &str) -> String {
    name.split(' ')
        .map(|word| {
            title
                .split(|c: char| c.is_whitespace())
                .find(|t| t.eq_ignore_ascii_case(word))
                .unwrap_or(word)
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The entities most of `source_ids` mention: each linked to more than half
/// of them, the most-linked first.
async fn majority_entities(
    db: &MemoryDB,
    source_ids: &[String],
) -> Result<Vec<String>, WenlanError> {
    if source_ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for (_, entity_id, _) in db.source_entity_links(source_ids).await? {
        *counts.entry(entity_id).or_default() += 1;
    }
    let mut majority: Vec<(String, usize)> = counts
        .into_iter()
        .filter(|(_, count)| count * 2 > source_ids.len())
        .collect();
    majority.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    Ok(majority
        .into_iter()
        .map(|(entity_id, _)| entity_id)
        .collect())
}

/// Land a small model's answers to a claim's organize tasks, each through
/// the lane's own parser and version-checked commit. Answered tasks leave
/// the claim; a repeated or unknown `n` is reported, never applied twice.
/// When the claim is not Space-locked and classification filed every source
/// into one Space, the page is born there, as when the sources already were.
pub async fn organize_new(
    db: &MemoryDB,
    token: &str,
    answers: &[SteepCodeAnswer],
) -> Result<SteepOrganizeCommitResponse, SteepError> {
    organize_new_for(
        &crate::truth_contract::TruthGrant::Automatic,
        db,
        token,
        answers,
    )
    .await
}

pub async fn organize_new_for(
    grant: &crate::truth_contract::TruthGrant,
    db: &MemoryDB,
    token: &str,
    answers: &[SteepCodeAnswer],
) -> Result<SteepOrganizeCommitResponse, SteepError> {
    let claim = holds()
        .by_token
        .get(token)
        .cloned()
        .ok_or(SteepError::TokenGone)?;
    validate_claim_scope(db, token, &claim).await?;
    let (taken, unknown, sources, scope, topic) = {
        let mut holds = holds();
        holds.expire(Instant::now());
        let claim = holds.by_token.get_mut(token).ok_or(SteepError::TokenGone)?;
        claim.until = Instant::now() + NEW_PAGE_HOLD;
        let mut taken: Vec<(OrganizeTask, String)> = Vec::new();
        let mut unknown: Vec<u32> = Vec::new();
        for answer in answers {
            match claim.organize.iter().position(|task| task.n == answer.n) {
                Some(index) => taken.push((claim.organize.remove(index), answer.answer.clone())),
                None => unknown.push(answer.n),
            }
        }
        (
            taken,
            unknown,
            claim.sources.clone(),
            claim.scope.clone(),
            claim.topic.clone(),
        )
    };
    let source_ids: Vec<String> = sources.iter().map(|(id, _)| id.clone()).collect();

    // The answers may create the very entities they confirm, so compare
    // against every entity confirmed before them.
    let confirmed_before: HashSet<String> = db.confirmed_entity_ids().await?;
    let mut out = SteepOrganizeCommitResponse {
        unknown,
        ..Default::default()
    };
    for (task, answer) in &taken {
        match crate::steep_organize::apply(db, task, answer, &scope).await? {
            crate::steep_organize::Applied::Saved => match task.input {
                crate::steep_organize::OrganizeInput::Classify(_) => out.classified += 1,
                crate::steep_organize::OrganizeInput::Entities(_) => out.detected += 1,
            },
            crate::steep_organize::Applied::Unreadable => out.failed += 1,
            crate::steep_organize::Applied::Stale => out.stale += 1,
        }
    }
    let links = db.source_entity_links(&source_ids).await?;
    let linked: HashSet<&str> = links.iter().map(|(memory, _, _)| memory.as_str()).collect();
    out.linked = u32::try_from(linked.len()).unwrap_or(u32::MAX);
    let confirmed_after: HashSet<&str> = links
        .iter()
        .filter(|(_, _, confirmed)| *confirmed)
        .map(|(_, entity, _)| entity.as_str())
        .collect();
    out.confirmed = u32::try_from(
        confirmed_after
            .iter()
            .filter(|entity| !confirmed_before.contains(**entity))
            .count(),
    )
    .unwrap_or(u32::MAX);

    // Classification may file unfiled sources into a Space. A claim that is
    // not Space-locked follows its sources, as it would have if they had
    // been filed before the claim.
    let mut space = None;
    if scope == ReadScope::Global {
        let mut spaces = Vec::with_capacity(source_ids.len());
        for id in &source_ids {
            spaces.push(db.get_memory_space(id).await?);
        }
        let first = spaces.first().cloned().flatten();
        space = Some(if spaces.iter().all(|s| *s == first) {
            first
        } else {
            None
        });
    }
    let space_now = {
        let mut holds = holds();
        let claim = holds.by_token.get_mut(token).ok_or(SteepError::TokenGone)?;
        if let Some(space) = space {
            claim.space = space;
        }
        out.remaining = u32::try_from(claim.organize.len()).unwrap_or(u32::MAX);
        claim.space.clone()
    };
    out.existing_page = existing_page(
        db,
        &scope,
        space_now.as_deref(),
        &source_ids,
        topic.as_deref(),
    )
    .await;
    if let Some(page) = &out.existing_page {
        if !db
            .stopped_pages(grant, std::slice::from_ref(&page.page_id))
            .await?
            .is_empty()
        {
            out.existing_page = None;
        }
    }
    out.link_targets = link_targets(
        grant,
        db,
        &scope,
        space_now.as_deref(),
        &sources,
        out.existing_page.as_ref().map(|page| page.page_id.as_str()),
    )
    .await;
    log::info!(
        "[steep-new] organized {} classified, {} detected, {} unreadable, {} stale, {} linked of {} sources",
        out.classified,
        out.detected,
        out.failed,
        out.stale,
        out.linked,
        source_ids.len()
    );
    Ok(out)
}

/// What a new-page commit did.
#[derive(Debug, Clone)]
pub struct NewPageCommit {
    /// `created`, `merged`, `attached`, `released` or [`PAGES_CHANGED`].
    pub outcome: &'static str,
    pub page_id: Option<String>,
    pub title: Option<String>,
    pub citations: Option<String>,
    pub link_targets: Vec<String>,
}

/// Give a claim's items back without writing a note.
pub fn release_new(token: &str) -> Result<NewPageCommit, SteepError> {
    match holds().drop_token(token) {
        Some(_) => Ok(released()),
        None => Err(SteepError::TokenGone),
    }
}

/// The list was given back, but pages came or changed since it was read.
pub const PAGES_CHANGED: &str = "pages_changed";

fn released() -> NewPageCommit {
    NewPageCommit {
        outcome: "released",
        page_id: None,
        title: None,
        citations: None,
        link_targets: Vec::new(),
    }
}

/// [`release_new`], or the end of the run that read the list under `token`.
pub async fn release_new_or_list(db: &MemoryDB, token: &str) -> Result<NewPageCommit, SteepError> {
    match release_new(token) {
        Err(SteepError::TokenGone) => match run_is_done(db, token).await? {
            Some(true) => Ok(released()),
            Some(false) => Ok(NewPageCommit {
                outcome: PAGES_CHANGED,
                ..released()
            }),
            None => Err(SteepError::TokenGone),
        },
        other => other,
    }
}

/// The claim's source ids, once every source reads as it did at the claim
/// and is still in no note. Otherwise the claim is dropped.
async fn sources_as_claimed(
    db: &MemoryDB,
    token: &str,
    claim: &NewClaim,
) -> Result<Vec<String>, SteepError> {
    let ids: Vec<String> = claim.sources.iter().map(|(id, _)| id.clone()).collect();
    let mut now_texts: HashMap<String, String> = HashMap::new();
    for (source_id, _, text) in db.unpaged_texts(&ids, &claim.scope).await? {
        let slot = now_texts.entry(source_id).or_default();
        if !slot.is_empty() {
            slot.push_str("\n\n");
        }
        slot.push_str(text.trim());
    }
    for (id, text) in &claim.sources {
        if now_texts.get(id).map(String::as_str) != Some(text.as_str()) {
            holds().drop_token(token);
            return Err(SteepError::Changed(
                "a source changed, was removed, or went into another note since the claim. \
                 Nothing was written; list again and claim again"
                    .into(),
            ));
        }
    }
    Ok(ids)
}

/// Run one save of a claim once. The same `call` sent again with the same
/// token waits for a save still running and gets its answer. A refused save
/// may run again; another call after a save that worked finds the token gone.
async fn save_once(
    grant: &crate::truth_contract::TruthGrant,
    db: &MemoryDB,
    token: &str,
    call: Vec<String>,
    save: impl std::future::Future<Output = Result<NewPageCommit, SteepError>>,
) -> Result<NewPageCommit, SteepError> {
    let done = {
        let mut holds = holds();
        let now = Instant::now();
        holds.expire(now);
        if !holds.by_token.contains_key(token) && !holds.saves.contains_key(token) {
            return Err(SteepError::TokenGone);
        }
        let save = holds
            .saves
            .entry(token.to_string())
            .or_insert_with(|| Save {
                done: Arc::default(),
                until: now,
            });
        save.until = now + NEW_PAGE_HOLD;
        save.done.clone()
    };
    let mut done = done.lock().await;
    match done.as_ref() {
        Some((earlier, saved)) if *earlier == call => {
            if let Some(page_id) = &saved.page_id {
                if !db
                    .stopped_pages(grant, std::slice::from_ref(page_id))
                    .await?
                    .is_empty()
                {
                    return Err(WenlanError::AgentDisabled(
                        crate::truth_contract::PAGE_STOPPED.into(),
                    )
                    .into());
                }
            }
            let stopped_titles = db.stopped_activity_titles(grant).await?;
            if saved.link_targets.iter().any(|label| {
                stopped_titles.iter().any(|title| {
                    label == title
                        || label
                            .strip_suffix(title)
                            .is_some_and(|prefix| prefix.ends_with('/'))
                })
            }) {
                return Err(SteepError::Invalid(
                    "a page suggested by the earlier save is no longer available. Nothing was written; list again".into(),
                ));
            }
            return Ok(saved.clone());
        }
        Some(_) => return Err(SteepError::TokenGone),
        None => {}
    }
    let saved = save.await?;
    *done = Some((call, saved.clone()));
    Ok(saved)
}

/// Add a claim's sources to its `existing_page` instead of writing a second
/// page on the same subject. The page then waits, out of date with its
/// sources, for a rewrite that uses all of them (steep's own worklist, or
/// Automatic mode). The claim ends either way but on a refusal for no
/// existing page, which keeps it so the caller writes the page instead.
pub async fn attach_new(
    db: &MemoryDB,
    token: &str,
    agent: &str,
) -> Result<NewPageCommit, SteepError> {
    attach_new_for(
        &crate::truth_contract::TruthGrant::Automatic,
        db,
        token,
        agent,
    )
    .await
}

pub async fn attach_new_for(
    grant: &crate::truth_contract::TruthGrant,
    db: &MemoryDB,
    token: &str,
    agent: &str,
) -> Result<NewPageCommit, SteepError> {
    let call = vec![STEEP_NEW_ACTION_ATTACH.to_string()];
    save_once(
        grant,
        db,
        token,
        call,
        attach_claimed(grant, db, token, agent),
    )
    .await
}

async fn attach_claimed(
    grant: &crate::truth_contract::TruthGrant,
    db: &MemoryDB,
    token: &str,
    agent: &str,
) -> Result<NewPageCommit, SteepError> {
    let claim = {
        let mut holds = holds();
        holds.expire(Instant::now());
        holds.by_token.get(token).cloned()
    }
    .ok_or(SteepError::TokenGone)?;
    let source_ids: Vec<String> = claim.sources.iter().map(|(id, _)| id.clone()).collect();
    let (space, topic) = (claim.space.as_deref(), claim.topic.as_deref());
    let page = match &claim.joins {
        Some(read) => page_to_join(db, &claim.scope, space, &read.title)
            .await?
            .filter(|page| page.page_id == read.page_id),
        None => existing_page(db, &claim.scope, space, &source_ids, topic).await,
    };
    let Some(page) = page else {
        if claim.joins.is_some() {
            return Err(SteepError::Invalid(
                "the page is gone or renamed. Release this claim".into(),
            ));
        }
        return Err(SteepError::Invalid(
            "no page on this subject exists in this Space: write the page with action \
             \"write\" and the same token"
                .into(),
        ));
    };
    let ids = sources_as_claimed(db, token, &claim).await?;
    attach_sources(grant, db, token, &ids, page, agent).await
}

/// Add those of a claim's sources that are in `keep` to `page`, and end the
/// claim. The others wait as before.
async fn attach_some(
    db: &MemoryDB,
    token: &str,
    page: SteepExistingPage,
    keep: &[String],
    agent: &str,
) -> Result<NewPageCommit, SteepError> {
    let claim = renew(token)?;
    let mut ids = sources_as_claimed(db, token, &claim).await?;
    ids.retain(|id| keep.contains(id));
    attach_sources(
        &crate::truth_contract::TruthGrant::Automatic,
        db,
        token,
        &ids,
        page,
        agent,
    )
    .await
}

/// Refuse to add what would only mark the page as out of date: nothing would
/// write it in (UX-ASK-10).
async fn only_what_may_join(
    db: &MemoryDB,
    page_id: &str,
    ids: &[String],
) -> Result<(), SteepError> {
    let may = crate::page_waits::that_may_grow(db, page_id, ids).await?;
    if may.len() == ids.len() {
        return Ok(());
    }
    Err(SteepError::Invalid(
        "a page on this exists, and for now Wenlan adds only a saved decision to a page that \
         exists, and not to one that waits because a source is gone. Nothing was added. Leave the other items on the list: release the claim if you \
         hold one, and make no second page about it"
            .into(),
    ))
}

/// Add `ids` to `page`, end the claim, and say so.
async fn attach_sources(
    grant: &crate::truth_contract::TruthGrant,
    db: &MemoryDB,
    token: &str,
    ids: &[String],
    page: SteepExistingPage,
    agent: &str,
) -> Result<NewPageCommit, SteepError> {
    if !db
        .stopped_pages(grant, std::slice::from_ref(&page.page_id))
        .await?
        .is_empty()
    {
        return Err(WenlanError::AgentDisabled(crate::truth_contract::PAGE_STOPPED.into()).into());
    }
    only_what_may_join(db, &page.page_id, ids).await?;
    let claim = renew(token)?;
    let result = page_write_with_citation_snapshot(
        db,
        PageWrite::Attach {
            page_id: &page.page_id,
            source_memory_ids: ids,
            link_reason: "steep_attach",
            agent,
        },
        &claim.snapshots,
    )
    .await;
    holds().drop_token(token);
    result?;
    let saved = db.get_page(&page.page_id).await?;
    let content = saved
        .as_ref()
        .map(|saved| saved.content.as_str())
        .unwrap_or_default();
    let page_space = saved
        .as_ref()
        .and_then(|saved| saved.workspace.as_deref().or(saved.space.as_deref()));
    let link_sources = match saved.as_ref() {
        Some(saved) => match db
            .get_memory_contents_by_ids(&saved.source_memory_ids)
            .await
        {
            Ok(sources) => sources,
            Err(error) => {
                log::warn!("[steep-new] attached-page link sources: {error}");
                claim.sources.clone()
            }
        },
        None => claim.sources.clone(),
    };
    let link_targets = unused_link_targets_for(
        grant,
        db,
        &claim.scope,
        page_space,
        &link_sources,
        &page.page_id,
        content,
    )
    .await;
    if let Err(error) = db
        .stamp_last_distilled_at(ids, chrono::Utc::now().timestamp())
        .await
    {
        log::warn!("[steep-new] stamp last_distilled_at failed: {error}");
    }
    log::info!(
        "[steep-new] attached {} sources to note {} '{}'",
        ids.len(),
        page.page_id,
        page.title
    );
    Ok(NewPageCommit {
        outcome: "attached",
        page_id: Some(page.page_id),
        title: Some(page.title),
        citations: None,
        link_targets,
    })
}

/// Hold a claim to a new page: a commit that would put its sources on a page
/// that exists is refused as [`SteepError::PageExists`] and changes nothing.
pub(crate) fn only_a_new_page(token: &str) {
    if let Some(claim) = holds().by_token.get_mut(token) {
        claim.new_page_only = true;
    }
}

/// Write one note from a claim. The hold is kept when the citation check
/// refuses the text, so the caller fixes it and commits again.
pub async fn commit_new(
    db: &MemoryDB,
    token: &str,
    title: &str,
    content: &str,
    agent: &str,
    knowledge_path: Option<&Path>,
) -> Result<NewPageCommit, SteepError> {
    commit_new_for(
        &crate::truth_contract::TruthGrant::Automatic,
        db,
        token,
        title,
        content,
        agent,
        knowledge_path,
    )
    .await
}

pub async fn commit_new_for(
    grant: &crate::truth_contract::TruthGrant,
    db: &MemoryDB,
    token: &str,
    title: &str,
    content: &str,
    agent: &str,
    knowledge_path: Option<&Path>,
) -> Result<NewPageCommit, SteepError> {
    let call = [STEEP_NEW_ACTION_WRITE, title, content]
        .map(str::to_string)
        .to_vec();
    let write = write_claimed(grant, db, token, title, content, agent, knowledge_path);
    save_once(grant, db, token, call, write).await
}

async fn write_claimed(
    grant: &crate::truth_contract::TruthGrant,
    db: &MemoryDB,
    token: &str,
    title: &str,
    content: &str,
    agent: &str,
    knowledge_path: Option<&Path>,
) -> Result<NewPageCommit, SteepError> {
    let claim = {
        let mut holds = holds();
        holds.expire(Instant::now());
        holds.by_token.get(token).cloned()
    }
    .ok_or(SteepError::TokenGone)?;

    let title = title.trim();
    if title.is_empty() {
        return Err(SteepError::Invalid("title is empty".into()));
    }
    if title.chars().count() > MAX_TITLE_CHARS {
        return Err(SteepError::Invalid(format!(
            "title is longer than {MAX_TITLE_CHARS} characters"
        )));
    }
    let content = content.trim();
    if content.is_empty() {
        return Err(SteepError::Invalid("content is empty".into()));
    }
    crate::export::provenance::validate_canonical_page_content(content)?;
    let ids = sources_as_claimed(db, token, &claim).await?;

    if claim.joins.is_some() {
        return Err(SteepError::Invalid(
            "too little for a page of its own. Commit with action \"attach\" and the same token to add it to existing_page, or release it"
                .into(),
        ));
    }
    // A note with this title already is this subject's page: the sources go
    // into it, as `attach` does, instead of a second page under the same
    // title. The claim's Space first; else another Space the caller reads
    // (a claim whose sources classification filed apart has no Space).
    if let Some(page) =
        strict_same_title_note(db, &claim.scope, claim.space.as_deref(), title, false).await?
    {
        if claim.new_page_only {
            return Err(SteepError::PageExists(page.title));
        }
        return attach_sources(
            grant,
            db,
            token,
            &ids,
            SteepExistingPage {
                page_id: page.page_id,
                title: page.title,
            },
            agent,
        )
        .await;
    }

    let kinds = db.resolve_source_kinds(&ids).await.unwrap_or_default();
    let numbered: Vec<crate::citations::NumberedSource> = claim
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
    let (body, cites, stats) = crate::citations::process_claim_citation_output(content, &numbered);
    if stats.stripped > 0 {
        return Err(SteepError::CitationGate(format!(
            "the note was not saved: {} citation(s) name a source number that is not in this \
             claim ({}). Use only the numbers [1] to [{}], or drop the sentence; then commit \
             again with the same token",
            stats.stripped,
            stats.summary(),
            numbered.len()
        )));
    }
    if stats.insufficient_support() {
        return Err(SteepError::CitationGate(format!(
            "the note was not saved: too few cited sentences match their source ({}). Cite \
             each claim with the number of the source that says it, like [1], and keep the \
             wording close to the source; then commit again with the same token",
            stats.summary()
        )));
    }
    let texts: Vec<&str> = claim
        .sources
        .iter()
        .map(|(_, text)| text.as_str())
        .collect();
    let problems = crate::page_check::page_problems(title, &body, &texts);
    if !problems.is_empty() {
        let fixes: Vec<&str> = problems.iter().map(|problem| problem.fix()).collect();
        return Err(SteepError::CitationGate(format!(
            "the note was not saved: {}. Then commit again with the same token",
            fixes.join(". Also, ")
        )));
    }
    let citations_json = serde_json::to_string(&cites).map_err(WenlanError::from)?;
    let summary = crate::synthesis::distill::extract_page_summary(&body);
    let tuning = crate::tuning::DistillationConfig::default();

    let space_target = match claim.space.as_deref() {
        Some(space) => WriteSpaceTarget::Named(space.to_string()),
        None => WriteSpaceTarget::Uncategorized,
    };
    // A note most of whose sources mention one entity is about it, as an
    // automatic note from an entity's memories is. Only the first note about
    // an entity says so: the page match folds a new note into an existing
    // note about the same entity, which would drop the text just written. A
    // later note links that one through `link_targets` instead, and is about
    // the next majority entity that has no note yet, if any.
    //
    // An entity the sources mention whose own entity page carries this
    // strict title is this subject already: the note
    // becomes its page, about it and under its title, so the Wiki lists one
    // page (see `entity_row_browse_predicate`, which ignores ASCII case), not
    // two. The entity's words keep the caller's capitals: entity names are
    // often stored lowercase.
    let mut title = title.to_string();
    let mut entity_id = None;
    if let Some((entity, entity_title)) = strict_entity_titled(db, &ids, &title).await? {
        if !db.entity_has_note(&entity).await? {
            entity_id = Some(entity);
            title = cased_like(&entity_title, &title);
        }
    }
    if entity_id.is_none() {
        // Most sources mentioning an entity does not make it the subject:
        // the title must name it, and nothing else of its rank, or the note
        // stays about no entity.
        let majority = majority_entities(db, &ids).await?;
        let names = db.entity_page_titles(&majority).await?;
        for candidate in majority {
            let named = names.iter().any(|(id, name)| {
                *id == candidate && names_sole_subject_with(name, &title, strict_title_key)
            });
            if named && !db.entity_has_note(&candidate).await? {
                entity_id = Some(candidate);
                break;
            }
        }
    }
    let req = CreateConceptRequest {
        title: title.clone(),
        content: body,
        summary,
        entity_id: entity_id.clone(),
        space: space_target,
        source_memory_ids: ids.clone(),
        creation_kind: Some("distilled".to_string()),
        workspace: claim.space.clone(),
    };
    let write = PageWrite::Create {
        page_id: None,
        req,
        agent,
        knowledge_path,
        // The claim already held the note to MIN_SOURCES or one long
        // source; the caller's model judged that the items belong together.
        page_min_cluster_size: 1,
        page_match_threshold: tuning.page_match_threshold,
        citations_json: Some(citations_json),
        basis_marks: Vec::new(),
        basis_space_guard: (claim.scope != ReadScope::Global).then(|| claim.scope.clone()),
        skip_protected_title_match: false,
        member_write: false,
        research_write: None,
    };
    let result = if claim.new_page_only {
        page_write_new_only(db, write, &claim.snapshots).await
    } else {
        crate::post_write::page_write_for(db, write, &claim.snapshots, grant).await
    };
    holds().drop_token(token);
    let result = result?;
    if !result.wrote {
        refused_to_a_run(db, &result.id, &claim.item_ids).await?;
        let page = db.get_page(&result.id).await?;
        return Err(SteepError::PageExists(
            page.map_or(result.id, |page| page.title),
        ));
    }
    // A note written about an entity cites it, and a cited entity has earned
    // its Wiki page, as for an automatic note (`synthesis::distill`). Runs for
    // a merge too: the page that took the sources cites the entity as much.
    if let Some(entity_id) = entity_id.as_deref() {
        match db.establish_entity_by_citation(entity_id).await {
            Ok(true) => log::info!("[steep-new] established entity {entity_id} by citation"),
            Ok(false) => {}
            Err(error) => {
                log::warn!("[steep-new] establish by citation failed for {entity_id}: {error}")
            }
        }
    }
    if let Err(error) = db
        .stamp_last_distilled_at(&ids, chrono::Utc::now().timestamp())
        .await
    {
        log::warn!("[steep-new] stamp last_distilled_at failed: {error}");
    }
    let (outcome, page_id) = match result.attached_to {
        Some(existing) => ("merged", existing),
        None => ("created", result.id),
    };
    let saved = db.get_page(&page_id).await.ok().flatten();
    let page_title = saved
        .as_ref()
        .map(|page| page.title.clone())
        .unwrap_or_else(|| title.to_string());
    let saved_content = saved
        .as_ref()
        .map(|page| page.content.as_str())
        .unwrap_or_default();
    let page_space = saved
        .as_ref()
        .and_then(|page| page.workspace.as_deref().or(page.space.as_deref()));
    let link_sources = match saved.as_ref() {
        Some(saved) => match db
            .get_memory_contents_by_ids(&saved.source_memory_ids)
            .await
        {
            Ok(sources) => sources,
            Err(error) => {
                log::warn!("[steep-new] committed-page link sources: {error}");
                claim.sources.clone()
            }
        },
        None => claim.sources.clone(),
    };
    let link_targets = unused_link_targets_for(
        grant,
        db,
        &claim.scope,
        page_space,
        &link_sources,
        &page_id,
        saved_content,
    )
    .await;
    log::info!(
        "[steep-new] {outcome} note {page_id} '{page_title}' from {} sources ({})",
        ids.len(),
        stats.summary()
    );
    Ok(NewPageCommit {
        outcome,
        page_id: Some(page_id),
        title: Some(page_title),
        citations: Some(stats.summary()),
        link_targets,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_joining_two_names_has_no_sole_subject() {
        let names = |name, title| names_sole_subject_with(name, title, strict_title_key);
        assert!(!names("Lisbon", "Lisbon and Porto 2026"));
        assert!(!names("Billing", "Billing & Onboarding"));
        assert!(!names("里斯本", "里斯本 和 波爾圖"));
        assert!(names("Lisbon", "Lisbon 2026"));
        assert!(names("Portugal", "Portugal trip and food"));
        assert!(names("Mira", "Mira's kiln"));
        assert!(names("Rock and Roll", "Rock and Roll"));
        assert!(!names("Lisbon", "Porto"));
    }

    #[test]
    fn a_title_names_a_note_in_text_only_as_a_whole_phrase() {
        let text = "we fired the kiln in oslo; glaze recipes are in the red notebook";
        assert!(names_in_text(text, "Glaze recipes"));
        assert!(names_in_text(text, "Oslo"));
        assert!(!names_in_text(text, "Glaze recipe book"));
        assert!(!names_in_text(text, "Kil"), "under four characters");
        assert!(!names_in_text("oslofjord trips", "Oslo"));
    }

    #[test]
    fn a_one_word_title_named_once_in_lower_case_is_only_in_passing() {
        let finances = "Paid the water bill. Bought a garden hose on the card.";
        assert!(named_only_in_passing(finances, "garden"));
        assert!(named_only_in_passing(finances, "Garden"));
        assert!(!named_only_in_passing(
            "The garden needs mulch. Garden beds go in by May; the garden faces south.",
            "Garden"
        ));
        assert!(!named_only_in_passing(
            "Mira fires the kiln in Oslo.",
            "Oslo"
        ));
        assert!(!named_only_in_passing(finances, "Water bill"), "two words");
        assert!(
            !named_only_in_passing("走過花園 garden", "花園"),
            "not English"
        );
    }

    #[test]
    fn chunks_of_a_note_fold_into_one_item() {
        assert_eq!(
            item_key("vault1::notes/bread.md::0"),
            "vault1::notes/bread.md"
        );
        assert_eq!(
            item_key("vault1::notes/bread.md::12"),
            "vault1::notes/bread.md"
        );
        assert_eq!(item_key("import_chatgpt_abc::1"), "import_chatgpt_abc::1");
        assert_eq!(item_key("mem_123"), "mem_123");
        assert_eq!(item_key("folder::a::b.md"), "folder::a::b.md");
    }

    #[test]
    fn kinds_follow_where_the_material_came_from() {
        assert_eq!(
            item_kind("import_chatgpt_x", None, false),
            STEEP_NEW_KIND_CHAT
        );
        assert_eq!(
            item_kind("v::a.md::0", Some("obsidian"), false),
            STEEP_NEW_KIND_NOTE
        );
        assert_eq!(
            item_kind("f::a.md::0", Some("folder"), true),
            STEEP_NEW_KIND_FILE
        );
        assert_eq!(
            item_kind("mem_1", Some("claude-code"), false),
            STEEP_NEW_KIND_CAPTURE
        );
    }

    #[test]
    fn titles_drop_heading_paths_and_fall_back_to_the_file_name() {
        assert_eq!(item_title(Some("Bread > Starter"), "k", ""), "Bread");
        assert_eq!(
            item_title(None, "v::notes/Home network.md", ""),
            "Home network"
        );
        assert_eq!(
            item_title(None, "mem_1", "\n# Kyoto trip\nday one"),
            "Kyoto trip"
        );
    }

    #[test]
    fn an_entity_title_keeps_the_callers_capitals() {
        assert_eq!(
            cased_like("kitchen renovation", "Kitchen Renovation 2023"),
            "Kitchen Renovation"
        );
        assert_eq!(cased_like("garden", "Garden"), "Garden");
        assert_eq!(cased_like("garden", "garden"), "garden");
        assert_eq!(cased_like("Mira Chen", "mira chen"), "mira chen");
        // A word the title does not write as such keeps the entity's spelling.
        assert_eq!(cased_like("rock-n-roll", "Rock N Roll"), "rock-n-roll");
        assert_eq!(cased_like("廚房裝修", "廚房裝修2023"), "廚房裝修");
    }

    #[test]
    fn close_titles_name_one_subject() {
        assert_eq!(
            loose_title_key("Kitchen Renovation 2023"),
            "kitchen renovation"
        );
        assert_eq!(loose_title_key("Wenlan v2 notes"), "wenlan notes");
        assert_eq!(loose_title_key("廚房裝修2023"), "廚房裝修");
        let close = |a, b| loose_title_closeness(a, b) >= TITLE_CLOSE_ENOUGH;
        assert!(close("Kitchen Renovation 2023", "Kitchen renovation"));
        assert!(close("Portugal Trip", "Portugal trip and food"));
        assert!(close("Lisbon and Porto trip", "Porto and Lisbon"));
        assert!(close("廚房裝修", "廚房裝修筆記 2024"));
        assert!(!close("Kiln glazes", "Kiln renovation"));
        assert!(!close("Portugal Trip and Food", "Lisbon and Porto"));
        assert!(!close("Notes", "My notes"));
    }

    #[test]
    fn snippets_flatten_and_cut() {
        let long = "word ".repeat(200);
        let s = snippet(&long);
        assert!(s.ends_with('…'));
        assert!(s.chars().count() <= SNIPPET_CHARS + 1);
        assert_eq!(snippet("a\n\n b"), "a b");
    }
}

#[path = "steep_new_automatic.rs"]
mod automatic;
pub use automatic::{
    local_day, look_for_stall, note_paid_new_pages, pages_stalled, paid_new_pages_on,
    release_set_aside, set_aside_groups, write_one_new_page, NewPageOutcome, NewPageTurn,
    NEW_PAGE_MODEL_CALLS, PAID_NEW_PAGES_PER_DAY, STALL_LOOK_SECS,
};

#[cfg(test)]
#[path = "steep_new_test.rs"]
mod steep_new_test;
