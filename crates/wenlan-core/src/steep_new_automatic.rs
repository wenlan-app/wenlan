// SPDX-License-Identifier: Apache-2.0
//! Automatic mode's share of new pages: Wenlan's own page writer turns
//! material no page cites yet into a note, the way an on-demand caller's AI
//! tool does through steep.
//!
//! One turn writes at most one note, through the on-demand path's own steps:
//! [`new_material`] lists the waiting items, the writer groups them by topic,
//! [`claim_unattended`] holds one group (the two-source / one-long-source floor,
//! folder documents included), and the writer's text lands through
//! [`commit_new`] (the citation check) or `attach_some` when a page on that
//! subject exists. Only the model differs. A turn makes one model call to
//! group, one to read the sources and leave out the ones about something else
//! ([`keep_on_subject`]), then one to write and one to fix a refused text; or,
//! when a page of that name exists, one for each item to read it against that
//! page ([`put_on`]). Sources too long for one prompt are read in parts first,
//! one call each ([`read_in_full`]).
//!
//! A group that does not become a note (too little to say, a citation
//! refusal, a model error) is set aside: remembered in app metadata with its
//! name, the reason, and its items as they were (item and last change), so
//! the next turn moves on; an item that changes is tried again, and one that
//! only had too little beside it is offered again with the next new item. The person
//! sees the set-aside groups ([`set_aside_groups`]) and can give one back
//! ([`release_set_aside`]) for Automatic to try again. A note that lands
//! needs no record: its items are cited and leave the list.
//!
//! Setting aside is Automatic's own memory only: the on-demand list and
//! claim ([`new_material`], [`claim_new_on`]) never read it, so a caller's AI
//! tool sees set-aside items like any other waiting item.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use super::{
    attach_some, claim_unattended, commit_new, new_material, only_a_new_page, release_new,
    NewMaterial, NewPageClaim, SteepExistingPage, MAX_CLAIM_ITEMS, MAX_PAGE_TITLES,
    MAX_TITLE_CHARS, MIN_SINGLE_SOURCE_CHARS, SOURCE_CHAR_CAP,
};
use crate::citations::NumberedSource;
use crate::db::MemoryDB;
use crate::error::WenlanError;
use crate::llm_provider::{LlmProvider, LlmRequest};
use crate::page_fit::{self, Fit};
use crate::prompts::PromptRegistry;
use crate::read_scope::ReadScope;
use crate::steep::SteepError;
use crate::synthesis::distill::{read_sources_to_fit, REFRESH_SOURCE_PART_CALL_CAP};
use wenlan_types::activity::ActivityPagesStalled;
use wenlan_types::{SteepSetAsideGroup, SteepSetAsideItem, SteepSetAsideReason};

/// The agent name the automatic writer's notes carry, as an on-demand
/// commit without a named agent does.
const AGENT: &str = "steep";

/// Most waiting items one grouping call reads: the newest ones.
const GROUP_ITEMS: usize = 40;

/// How long one model call may take before the turn gives up on it.
const MODEL_TIMEOUT: Duration = Duration::from_secs(180);

/// The first record of set-aside items: a bare list of
/// `item_id@last_modified`, with no group name or reason. Read only when
/// [`SET_ASIDE_KEY`] is missing, and migrated on the next write.
const LEGACY_FAILED_ITEMS_KEY: &str = "steep_new_automatic_failed_items_v1";
/// The set-aside groups ([`SetAsideRecord`]).
const SET_ASIDE_KEY: &str = "steep_new_automatic_set_aside_v2";
/// Oldest groups are dropped past this many items, so the record stays small.
const FAILED_ITEMS_CAP: usize = 2_000;

/// One read-modify-write of the set-aside record at a time: a turn that
/// sets a group aside after minutes of model calls must not undo a release
/// made meanwhile.
static SET_ASIDE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const GROUP_SYSTEM: &str = "\
You sort a person's saved material into topics for wiki pages.\n\
You get a numbered list of items, each with an id, its kind, its title and the start of its text, and the titles of pages that already exist.\n\
Pick ONE group of items that clearly share one real topic and are worth one page: two to twelve items, or a single long item that stands alone.\n\
Answer with exactly two lines and nothing else:\n\
TOPIC: <a short page title for the group, in the items' language; reuse an existing page title when the group belongs to that page>\n\
ITEMS: <the ids of the group's items, separated by commas>\n\
If no items belong together, answer with the one item that has the most to say.";

/// Grouping sees only titles and first lines, so the writer reads the sources
/// in full before it writes: unrelated notes under one title make a page about
/// nothing.
const SUBJECT_SYSTEM: &str = "\
You check a planned wiki page before it is written.\n\
You get its planned title and the numbered sources it would be written from.\n\
Which sources are about what the title names? A source belongs only if it says something about that subject itself; sharing a project, a tool or a date with the others is not enough. Judge every source, the last ones as carefully as the first.\n\
Answer with exactly one line and nothing else:\n\
SOURCES: <the numbers of the sources that belong, separated by commas, or none>";

/// Items read against the existing page they would go into: as many as
/// [`GROUP_SYSTEM`] lets a group have.
const MAX_FIT_CHECKS: usize = 12;

/// Model calls one [`write_one_new_page`] turn may make: group the items, read
/// long sources in parts, settle the subject, then write, and write once more
/// after a refusal. Reading each item against an existing page takes fewer. A
/// caller that allows fewer stops short of the page, and its notes are set
/// aside.
pub const NEW_PAGE_MODEL_CALLS: usize = 4 + REFRESH_SOURCE_PART_CALL_CAP;

/// New pages a paid page writer (the Anthropic or external API route) may
/// write per local calendar day, across every automatic round and import
/// window. 8 matches the existing first-import batch; it is our own choice,
/// not a benchmark. The on-device writer is free and not capped.
pub const PAID_NEW_PAGES_PER_DAY: usize = 8;

/// app metadata holding `{"day": "YYYY-MM-DD", "pages": n}` for the paid
/// cap, so a restart does not reset the day's count.
const PAID_NEW_PAGES_KEY: &str = "steep_new_automatic_paid_pages_v1";

#[derive(serde::Serialize, serde::Deserialize)]
struct PaidPagesDay {
    day: String,
    pages: usize,
}

/// Today as the local calendar day, the key of the paid cap.
pub fn local_day() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

/// New pages a paid writer wrote on `day`; 0 on any other day.
pub async fn paid_new_pages_on(db: &MemoryDB, day: &str) -> Result<usize, WenlanError> {
    Ok(db
        .get_app_metadata(PAID_NEW_PAGES_KEY)
        .await?
        .and_then(|raw| serde_json::from_str::<PaidPagesDay>(&raw).ok())
        .filter(|stored| stored.day == day)
        .map_or(0, |stored| stored.pages))
}

/// Count `pages` more paid pages on `day` and return the day's total. A new
/// day starts again from zero.
pub async fn note_paid_new_pages(
    db: &MemoryDB,
    day: &str,
    pages: usize,
) -> Result<usize, WenlanError> {
    let total = paid_new_pages_on(db, day).await?.saturating_add(pages);
    let raw = serde_json::to_string(&PaidPagesDay {
        day: day.to_string(),
        pages: total,
    })
    .map_err(WenlanError::from)?;
    db.set_app_metadata(PAID_NEW_PAGES_KEY, &raw).await?;
    Ok(total)
}

/// What one automatic new-page turn did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NewPageOutcome {
    /// A note was written (or merged into one with the same title).
    Written { page_id: String },
    /// The group went into an existing page on its subject.
    Attached { page_id: String },
    /// The group did not become a note; its items wait until they change.
    Failed,
}

/// One automatic new-page turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPageTurn {
    pub outcome: NewPageOutcome,
    /// Other waiting items this run may still take.
    pub more: bool,
}

/// One item as it was set aside: a change to it (a newer `last_modified`)
/// opens it again.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct SetAsideKey {
    item_id: String,
    last_modified: i64,
}

impl SetAsideKey {
    fn of(material: &NewMaterial) -> Self {
        Self {
            item_id: material.item.item_id.clone(),
            last_modified: material.item.last_modified,
        }
    }

    fn matches(&self, material: &NewMaterial) -> bool {
        self.item_id == material.item.item_id && self.last_modified == material.item.last_modified
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct SetAsideEntry {
    /// The topic the writer named, or the item's title for one item. Empty
    /// for a group migrated from the first record: the list names it by its
    /// item.
    #[serde(default)]
    name: String,
    reason: SteepSetAsideReason,
    items: Vec<SetAsideKey>,
    #[serde(default)]
    set_aside_at: i64,
    /// True for a group migrated from the first record. Stores written before
    /// this marker existed carry none, but their migrated groups kept an empty
    /// name (the only way a group is stored unnamed), so
    /// [`SetAsideEntry::is_from_before`] reads that too.
    #[serde(default)]
    from_before: bool,
    /// The writer's call failed before it said anything about the item, so the
    /// next new item brings it back, like one that was too short alone.
    #[serde(default)]
    unread: bool,
    /// Set aside by a model that may add to pages that exist: it asks again
    /// only once more pages may be updated (UX-ASK-10).
    #[serde(default)]
    judged: bool,
}

impl SetAsideEntry {
    fn is_from_before(&self) -> bool {
        self.from_before
            || (self.name.trim().is_empty() && self.reason == SteepSetAsideReason::Other)
    }
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
struct SetAsideRecord {
    /// Oldest first.
    #[serde(default)]
    groups: Vec<SetAsideEntry>,
}

impl SetAsideRecord {
    fn holds(&self, material: &NewMaterial) -> bool {
        self.groups
            .iter()
            .any(|group| group.items.iter().any(|key| key.matches(material)))
    }

    fn offers_again(&self, material: &NewMaterial) -> bool {
        self.groups.iter().any(|group| {
            (group.unread || group.reason == SteepSetAsideReason::TooShort)
                && group.items.iter().any(|key| key.matches(material))
        })
    }

    fn push(&mut self, entry: SetAsideEntry) {
        self.groups.push(entry);
        let mut total: usize = self.groups.iter().map(|g| g.items.len()).sum();
        while total > FAILED_ITEMS_CAP && self.groups.len() > 1 {
            total -= self.groups.remove(0).items.len();
        }
    }
}

/// The first record's `item_id@last_modified` list, one group per item
/// (named by its item when listed). An entry that does not parse is dropped.
fn migrate_legacy(raw: &str, now: i64) -> SetAsideRecord {
    let keys = serde_json::from_str::<Vec<String>>(raw).unwrap_or_default();
    let groups = keys
        .iter()
        .filter_map(|key| {
            let (item_id, at) = key.rsplit_once('@')?;
            Some(SetAsideEntry {
                name: String::new(),
                reason: SteepSetAsideReason::Other,
                items: vec![SetAsideKey {
                    item_id: item_id.to_string(),
                    last_modified: at.parse().ok()?,
                }],
                set_aside_at: now,
                from_before: true,
                unread: false,
                judged: false,
            })
        })
        .filter(|entry| !entry.items[0].item_id.is_empty())
        .collect();
    SetAsideRecord { groups }
}

async fn load_set_aside(db: &MemoryDB) -> Result<SetAsideRecord, WenlanError> {
    if let Some(raw) = db.get_app_metadata(SET_ASIDE_KEY).await? {
        return Ok(serde_json::from_str(&raw).unwrap_or_else(|error| {
            log::warn!("[steep-new-auto] set-aside record unreadable, starting over: {error}");
            SetAsideRecord::default()
        }));
    }
    Ok(db
        .get_app_metadata(LEGACY_FAILED_ITEMS_KEY)
        .await?
        .map(|raw| migrate_legacy(&raw, chrono::Utc::now().timestamp()))
        .unwrap_or_default())
}

async fn store_set_aside(db: &MemoryDB, record: &SetAsideRecord) -> Result<(), WenlanError> {
    let raw = serde_json::to_string(record).map_err(WenlanError::from)?;
    db.set_app_metadata(SET_ASIDE_KEY, &raw).await
}

/// Set `items` aside. `unread`: the writer never answered which of them belong
/// together, so unless it wrote a text later in the turn they are not called
/// too short and come back with the next new item.
async fn remember_failed(
    db: &MemoryDB,
    name: &str,
    reason: SteepSetAsideReason,
    unread: bool,
    judged: bool,
    items: &[&NewMaterial],
) -> Result<(), WenlanError> {
    let unread = unread
        && !matches!(
            reason,
            SteepSetAsideReason::SourcesDidNotMatch | SteepSetAsideReason::PageExists
        );
    let reason = if unread {
        SteepSetAsideReason::Other
    } else {
        reason
    };
    let _guard = SET_ASIDE_LOCK.lock().await;
    let mut record = load_set_aside(db).await?;
    let keys: Vec<SetAsideKey> = items
        .iter()
        .filter(|item| !record.holds(item))
        .map(|item| SetAsideKey::of(item))
        .collect();
    if keys.is_empty() {
        return Ok(());
    }
    record.push(SetAsideEntry {
        name: name.trim().to_string(),
        reason,
        items: keys,
        set_aside_at: chrono::Utc::now().timestamp(),
        from_before: false,
        unread,
        judged,
    });
    store_set_aside(db, &record).await
}

/// Give back what waited for a model that may add to pages that exist, once.
async fn offer_for_pages_again(db: &MemoryDB) -> Result<(), WenlanError> {
    let more = crate::page_waits::more_pages(db).await?;
    let _guard = SET_ASIDE_LOCK.lock().await;
    let mut record = load_set_aside(db).await?;
    let before = record.groups.len();
    record
        .groups
        .retain(|group| group.reason != SteepSetAsideReason::PageExists || group.judged && !more);
    if record.groups.len() == before {
        return Ok(());
    }
    store_set_aside(db, &record).await
}

/// The groups Automatic set aside in `scope`, newest first. A group lists
/// only its items still waiting uncited and unchanged, and not one an AI tool
/// holds right now; a group with none left is not listed.
pub async fn set_aside_groups(
    db: &MemoryDB,
    scope: &ReadScope,
) -> Result<Vec<SteepSetAsideGroup>, WenlanError> {
    let record = load_set_aside(db).await?;
    if record.groups.is_empty() {
        return Ok(Vec::new());
    }
    let material = new_material(db, scope).await?;
    let mut groups: Vec<SteepSetAsideGroup> = record
        .groups
        .iter()
        .filter_map(|entry| {
            let items: Vec<SteepSetAsideItem> = entry
                .items
                .iter()
                .filter_map(|key| material.iter().find(|m| key.matches(m) && !m.item.held))
                .map(|m| SteepSetAsideItem {
                    item_id: m.item.item_id.clone(),
                    title: m.item.title.clone(),
                    kind: m.item.kind.clone(),
                    space: m.item.space.clone(),
                })
                .collect();
            let first = items.first()?;
            // A person-facing name carries no change numbers or branch names.
            let mut name = crate::brief_text::clean(&entry.name);
            if name.is_empty() {
                name = crate::brief_text::clean(&first.title);
            }
            if name.is_empty() {
                name = first.title.clone();
            }
            Some(SteepSetAsideGroup {
                name,
                reason: entry.reason,
                items,
                set_aside_at: entry.set_aside_at,
                from_before: entry.is_from_before(),
            })
        })
        .collect();
    // The record is oldest first; a stable reverse keeps same-second groups
    // newest first too.
    groups.reverse();
    groups.sort_by_key(|group| std::cmp::Reverse(group.set_aside_at));
    Ok(groups)
}

/// How long no page may change before the person is told, on the clock.
const STALLED_SECS: i64 = 24 * 60 * 60;
/// And how long Automatic must have been on, with the computer awake and
/// material waiting, in that time. A weekend with the computer closed, an
/// import or turning Automatic on starts this from nothing.
const STALLED_RUNNING_SECS: i64 = 8 * 60 * 60;
/// How often the scheduler looks ([`look_for_stall`]).
pub const STALL_LOOK_SECS: i64 = 10 * 60;
/// Groups the writer must have failed on, with no page changing and no sign
/// since that it works, before what it set aside counts as stuck. One failure is a slow model, not a fault.
const STALLED_FAILED_GROUPS: usize = 3;
const STALL_CLOCK_KEY: &str = "steep_new_automatic_stall_clock_v1";

/// What the looks saw, kept so a restart does not start the wait over.
#[derive(Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
struct StallClock {
    /// The newest page change the wait is counted from.
    since: i64,
    /// How long Automatic ran with material waiting and no page changing.
    running_secs: i64,
    looked_at: i64,
    waiting: u64,
    failed: u64,
}

async fn load_stall_clock(db: &MemoryDB) -> Result<StallClock, WenlanError> {
    Ok(db
        .get_app_metadata(STALL_CLOCK_KEY)
        .await?
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default())
}

/// One look, every [`STALL_LOOK_SECS`]: adds the time since the last one while
/// no page changed and material waits that Automatic has not tried or keeps
/// failing on, else starts over. A longer gap was the computer asleep or Wenlan stopped, and does not
/// count. A library without pages is new, not stalled.
pub async fn look_for_stall(
    db: &MemoryDB,
    automatic_on: bool,
    now: i64,
) -> Result<(), WenlanError> {
    let old = load_stall_clock(db).await?;
    let mut next = StallClock::default();
    // A paid writer that did its share for the day waits on purpose.
    let day_done = paid_new_pages_on(db, &local_day()).await? >= PAID_NEW_PAGES_PER_DAY;
    if automatic_on && !day_done {
        if let Some(since) = db.newest_page_change().await? {
            let (waiting, failed) = stuck_material(db, since).await?;
            if waiting + failed > 0 {
                let gap = now - old.looked_at;
                let counted = if old.since == since && (0..=2 * STALL_LOOK_SECS).contains(&gap) {
                    gap
                } else {
                    0
                };
                let before = if old.since == since {
                    old.running_secs
                } else {
                    0
                };
                next = StallClock {
                    since,
                    running_secs: before + counted,
                    looked_at: now,
                    waiting,
                    failed,
                };
            }
        }
    }
    if next == old {
        return Ok(());
    }
    let raw = serde_json::to_string(&next).map_err(WenlanError::from)?;
    db.set_app_metadata(STALL_CLOCK_KEY, &raw).await
}

/// Waiting items nobody holds: those Automatic has not tried, and those the
/// writer failed on since the last page change (`since`), once that is
/// [`STALLED_FAILED_GROUPS`] groups. Items set aside for what they say (too
/// short, sources that did not match) are neither.
async fn stuck_material(db: &MemoryDB, since: i64) -> Result<(u64, u64), WenlanError> {
    let record = load_set_aside(db).await?;
    let mut material = new_material(db, &ReadScope::Global).await?;
    material.retain(|m| !m.item.held);
    let set_aside: HashSet<(&str, i64)> = record
        .groups
        .iter()
        .flat_map(|group| &group.items)
        .map(|key| (key.item_id.as_str(), key.last_modified))
        .collect();
    let as_is = |m: &NewMaterial| (m.item.item_id.clone(), m.item.last_modified);
    let waiting: HashSet<(String, i64)> = material.iter().map(as_is).collect();
    let untried = waiting
        .iter()
        .filter(|(id, at)| !set_aside.contains(&(id.as_str(), *at)))
        .count();
    // Newest first, back to the last sign that the writer works: a text that was
    // refused for its sources was written, and a group found too short was read.
    let mut failed: Vec<usize> = Vec::new();
    let mut reads = false;
    for group in record.groups.iter().rev() {
        match group.reason {
            SteepSetAsideReason::SourcesDidNotMatch => break,
            SteepSetAsideReason::TooShort | SteepSetAsideReason::PageExists => reads = true,
            SteepSetAsideReason::Other => {
                if group.is_from_before() || group.set_aside_at < since {
                    break;
                }
                let still = |key: &&SetAsideKey| {
                    waiting.contains(&(key.item_id.clone(), key.last_modified))
                };
                let items = group.items.iter().filter(still).count();
                if items > 0 && !(reads && group.unread) {
                    failed.push(items);
                }
                reads |= !group.unread;
            }
        }
    }
    let failed = if failed.len() < STALLED_FAILED_GROUPS {
        0
    } else {
        failed.iter().sum()
    };
    Ok((untried as u64, failed as u64))
}

/// Set when no page changed for [`STALLED_SECS`] though Automatic ran long
/// enough with material waiting. Reads what the looks kept, so it is cheap.
pub async fn pages_stalled(
    db: &MemoryDB,
    now: i64,
) -> Result<Option<ActivityPagesStalled>, WenlanError> {
    let clock = load_stall_clock(db).await?;
    if clock.running_secs < STALLED_RUNNING_SECS || now - clock.since < STALLED_SECS {
        return Ok(None);
    }
    // A page may have changed since the last look.
    Ok(
        (db.newest_page_change().await? == Some(clock.since)).then_some(ActivityPagesStalled {
            since: clock.since,
            waiting: clock.waiting,
            failed: clock.failed,
        }),
    )
}

/// Give back the set-aside items `item_ids` names that wait in `scope`, so
/// Automatic may try them again. Returns how many were set aside and are
/// given back; an id that is not set aside (or not in `scope`) is ignored.
pub async fn release_set_aside(
    db: &MemoryDB,
    scope: &ReadScope,
    item_ids: &[String],
) -> Result<usize, WenlanError> {
    let wanted: Vec<&str> = item_ids
        .iter()
        .map(|id| id.trim())
        .filter(|id| !id.is_empty())
        .collect();
    if wanted.is_empty() {
        return Ok(0);
    }
    let material = new_material(db, scope).await?;
    let visible: Vec<&NewMaterial> = material
        .iter()
        .filter(|m| wanted.contains(&m.item.item_id.as_str()))
        .collect();
    if visible.is_empty() {
        return Ok(0);
    }
    let _guard = SET_ASIDE_LOCK.lock().await;
    let mut record = load_set_aside(db).await?;
    let mut released: Vec<&str> = Vec::new();
    for group in &mut record.groups {
        group.items.retain(|key| {
            let Some(m) = visible.iter().find(|m| m.item.item_id == key.item_id) else {
                return true;
            };
            // Older versions of the item are not set aside any more either.
            if key.matches(m) && !released.contains(&key.item_id.as_str()) {
                released.push(m.item.item_id.as_str());
            }
            false
        });
    }
    record.groups.retain(|group| !group.items.is_empty());
    store_set_aside(db, &record).await?;
    Ok(released.len())
}

/// Write at most one note from waiting material with `llm`. `None` when no
/// item is waiting that this run may take (none waiting, each held by an
/// on-demand caller, or each already failed as it is).
pub async fn write_one_new_page(
    db: &MemoryDB,
    llm: &Arc<dyn LlmProvider>,
    prompts: &PromptRegistry,
    knowledge_path: Option<&std::path::Path>,
) -> Result<Option<NewPageTurn>, WenlanError> {
    let judged = llm.corrects_sentences();
    if judged {
        offer_for_pages_again(db).await?;
    }
    let set_aside = load_set_aside(db).await?;
    // Choose the Space and build its prompt from one reading of the queue.
    // A second selection could go empty while another Space still has work.
    let rows = db
        .list_unpaged_memory_rows(super::SNIPPET_CHARS + 40)
        .await?;
    let material = super::fold_material(db, &ReadScope::Global, rows, true).await?;
    let open: Vec<&NewMaterial> = material
        .iter()
        .filter(|m| !m.item.held && !set_aside.holds(m))
        .collect();
    if open.is_empty() {
        return Ok(None);
    }
    let scope = open[0]
        .item
        .space
        .clone()
        .map(ReadScope::Space)
        .unwrap_or(ReadScope::Uncategorized);
    // An item set aside for having too little beside it is offered again next
    // to new ones: the note that arrives today may be what it waited for. So is
    // one the writer never got to read.
    let offered: Vec<_> = open
        .iter()
        .copied()
        .chain(
            material
                .iter()
                .filter(|m| !m.item.held && set_aside.offers_again(m)),
        )
        .filter(|m| scope.matches(m.item.space.as_deref()))
        .take(GROUP_ITEMS)
        .collect();
    let offered = offered.as_slice();
    let page_titles = recent_titles(db, &scope).await;
    let reply = ask(
        llm,
        Some(GROUP_SYSTEM),
        &group_prompt(offered, &page_titles),
        256,
        "steep_new_group",
    )
    .await;
    let mut unread = reply.is_none();
    let (topic, group) = match reply
        .and_then(|reply| parse_group(&reply, offered))
        // Each turn must move a new item on.
        .filter(|(_, group)| group.iter().any(|m| !set_aside.holds(m)))
    {
        Some(group) => group,
        // A reply that names no usable group still moves the run on: the
        // newest item alone when it is long enough to stand alone, else it is
        // set aside.
        None => {
            let newest = offered[0];
            if (newest.item.chars as usize) < MIN_SINGLE_SOURCE_CHARS {
                log::info!(
                    "[steep-new-auto] no group named; setting aside '{}'",
                    newest.item.title
                );
                remember_failed(
                    db,
                    &newest.item.title,
                    SteepSetAsideReason::TooShort,
                    unread,
                    judged,
                    &[newest],
                )
                .await?;
                return Ok(Some(NewPageTurn {
                    outcome: NewPageOutcome::Failed,
                    more: open.len() > 1,
                }));
            }
            (newest.item.title.clone(), vec![newest])
        }
    };
    let more_than = |taken: &[&NewMaterial]| {
        open.iter()
            .any(|m| !taken.iter().any(|t| std::ptr::eq(*t, *m)))
    };
    let ids: Vec<String> = group.iter().map(|m| m.item.item_id.clone()).collect();
    let claim = match claim_unattended(db, &scope, &ids, Some(&topic)).await {
        Ok(claim) => claim,
        Err(SteepError::Db(error)) => return Err(error),
        Err(error) => {
            log::info!("[steep-new-auto] '{topic}' not claimed: {error}");
            // The only `Invalid` a claim of listed items gives is the floor:
            // two sources, or one long enough to stand alone.
            let reason = match error {
                SteepError::Invalid(_) => SteepSetAsideReason::TooShort,
                SteepError::CitationGate(_) => SteepSetAsideReason::SourcesDidNotMatch,
                _ => SteepSetAsideReason::Other,
            };
            remember_failed(db, &topic, reason, unread, judged, &group).await?;
            return Ok(Some(NewPageTurn {
                outcome: NewPageOutcome::Failed,
                more: more_than(&group),
            }));
        }
    };
    let whole = group.clone();
    // An existing page takes the sources under its own title.
    let (claim, group) = if claim.existing_page.is_some() {
        (claim, group)
    } else {
        match keep_on_subject(db, llm, prompts, &scope, claim, &topic, &group).await {
            Ok(picked) => picked,
            Err((SteepError::Db(error), _)) => return Err(error),
            Err((error, belongs)) => {
                log::info!("[steep-new-auto] '{topic}' not written: {error}");
                let reason = match error {
                    SteepError::Invalid(_) => SteepSetAsideReason::TooShort,
                    _ => SteepSetAsideReason::Other,
                };
                let aside = to_set_aside(&set_aside, belongs, &whole);
                remember_failed(db, &topic, reason, unread, judged, &aside).await?;
                return Ok(Some(NewPageTurn {
                    outcome: NewPageOutcome::Failed,
                    more: more_than(&aside),
                }));
            }
        }
    };
    let to_page = claim.existing_page.is_some();
    let (outcome, group) = match claim.existing_page.clone() {
        Some(page) => put_on(db, llm, &claim, page, group).await,
        None => {
            let landed = land(db, llm, prompts, &claim, &topic, knowledge_path).await;
            (landed, group)
        }
    };
    // `commit_new` and `attach_some` end the claim; a turn that did neither
    // gives the items back.
    let _ = release_new(&claim.token);
    let (outcome, reason) = match outcome {
        Ok(outcome) => (outcome, SteepSetAsideReason::Other),
        Err(SteepError::Db(error)) => return Err(error),
        Err(error) => {
            log::info!("[steep-new-auto] '{topic}' not saved: {error}");
            let reason = match error {
                SteepError::CitationGate(_) => SteepSetAsideReason::SourcesDidNotMatch,
                SteepError::Invalid(_) if to_page => SteepSetAsideReason::TooShort,
                SteepError::PageExists(_) => SteepSetAsideReason::PageExists,
                _ => SteepSetAsideReason::Other,
            };
            // Nobody read them against the page: they are offered again.
            unread |= to_page && reason == SteepSetAsideReason::Other;
            (NewPageOutcome::Failed, reason)
        }
    };
    let group = if outcome == NewPageOutcome::Failed {
        let aside = to_set_aside(&set_aside, group, &whole);
        remember_failed(db, &topic, reason, unread, judged, &aside).await?;
        aside
    } else {
        group
    };
    let more = more_than(&group);
    log::info!("[steep-new-auto] '{topic}': {outcome:?}");
    Ok(Some(NewPageTurn { outcome, more }))
}

/// What a failed group sets aside: only the items on its subject, because the
/// ones that were in the wrong group are still to be placed. When no new item
/// is among them it is the `whole` group, so the next turn moves on.
fn to_set_aside<'a>(
    set_aside: &SetAsideRecord,
    on_subject: Vec<&'a NewMaterial>,
    whole: &[&'a NewMaterial],
) -> Vec<&'a NewMaterial> {
    if on_subject.iter().any(|m| !set_aside.holds(m)) {
        on_subject
    } else {
        whole.to_vec()
    }
}

/// Make the claim's sources fit the writer's prompt without leaving any text
/// unread: the longest are read in parts, and their facts stand in for them.
/// The held claim keeps the whole texts, which the citation check reads.
async fn read_in_full(
    llm: &Arc<dyn LlmProvider>,
    prompts: &PromptRegistry,
    topic: &str,
    claim: &mut NewPageClaim,
) -> Result<(), SteepError> {
    let mut sources: Vec<NumberedSource> = claim
        .sources
        .iter()
        .map(|source| NumberedSource {
            index: source.n,
            source_kind: "memory".to_string(),
            locator: source.memory_id.clone(),
            text: source.text.clone(),
        })
        .collect();
    let source_bytes: usize = sources.iter().map(|source| source.text.len()).sum();
    let prompt_bytes = prompts.distill_page.len() + write_prompt(claim, topic).len();
    let fixed_bytes = prompt_bytes - source_bytes;
    read_sources_to_fit(llm.as_ref(), topic, &mut sources, fixed_bytes)
        .await
        .map_err(SteepError::Changed)?;
    for (source, read) in claim.sources.iter_mut().zip(sources) {
        source.text = read.text;
    }
    Ok(())
}

/// The claim narrowed to the sources that are about its title: the writer
/// reads them in full and leaves out the ones about something else, which keep
/// waiting. A reply that cannot be read changes nothing.
async fn keep_on_subject<'a>(
    db: &MemoryDB,
    llm: &Arc<dyn LlmProvider>,
    prompts: &PromptRegistry,
    scope: &ReadScope,
    mut claim: NewPageClaim,
    topic: &str,
    group: &[&'a NewMaterial],
) -> Result<(NewPageClaim, Vec<&'a NewMaterial>), (SteepError, Vec<&'a NewMaterial>)> {
    if let Err(error) = read_in_full(llm, prompts, topic, &mut claim).await {
        let _ = release_new(&claim.token);
        return Err((error, group.to_vec()));
    }
    let reply = ask(
        llm,
        Some(SUBJECT_SYSTEM),
        &sources_prompt("Planned title", &claim, topic),
        256,
        "steep_new_subject",
    )
    .await;
    let Some(numbers) = reply.and_then(|reply| {
        parse_sources(
            &crate::llm_provider::strip_think_tags(&reply),
            claim.sources.len(),
        )
    }) else {
        return Ok((claim, group.to_vec()));
    };
    let belongs: Vec<&'a NewMaterial> = group
        .iter()
        .copied()
        .filter(|m| {
            claim
                .sources
                .iter()
                .any(|s| numbers.contains(&(s.n as usize)) && m.source_ids.contains(&s.memory_id))
        })
        .collect();
    if belongs.len() == group.len() {
        return Ok((claim, belongs));
    }
    let _ = release_new(&claim.token);
    if belongs.is_empty() {
        let error = SteepError::Invalid("no source is about the planned title".to_string());
        return Err((error, group.to_vec()));
    }
    let ids: Vec<String> = belongs.iter().map(|m| m.item.item_id.clone()).collect();
    let mut narrowed = match claim_unattended(db, scope, &ids, Some(topic)).await {
        Ok(narrowed) => narrowed,
        Err(error) => return Err((error, belongs)),
    };
    // What was read in parts is not read again.
    for source in &mut narrowed.sources {
        let read = claim
            .sources
            .iter()
            .find(|s| s.memory_id == source.memory_id);
        if let Some(read) = read {
            source.text = read.text.clone();
        }
    }
    if let Err(error) = read_in_full(llm, prompts, topic, &mut narrowed).await {
        let _ = release_new(&narrowed.token);
        return Err((error, belongs));
    }
    Ok((narrowed, belongs))
}

/// Put on `page` the items that belong there, and return them. The page was
/// found by its name alone, so each is read against it first.
async fn put_on<'a>(
    db: &MemoryDB,
    llm: &Arc<dyn LlmProvider>,
    claim: &NewPageClaim,
    page: SteepExistingPage,
    group: Vec<&'a NewMaterial>,
) -> (Result<NewPageOutcome, SteepError>, Vec<&'a NewMaterial>) {
    // A model that may not judge what belongs on a page leaves it to an AI tool.
    if !llm.corrects_sentences() {
        return (Err(SteepError::PageExists(page.title)), group);
    }
    // Ask nothing about what may not be added now.
    let ids: Vec<String> = group.iter().flat_map(|m| m.source_ids.clone()).collect();
    let may = match crate::page_waits::that_may_grow(db, &page.page_id, &ids).await {
        Ok(may) => may,
        Err(error) => return (Err(error.into()), group),
    };
    let joining = |m: &&NewMaterial| m.source_ids.iter().all(|id| may.contains(id));
    if !group.iter().any(joining) {
        return (Err(SteepError::PageExists(page.title)), group);
    }
    let group: Vec<&NewMaterial> = group.into_iter().filter(joining).collect();
    let (keep, belongs) = match that_belong(db, llm, claim, &page.page_id, &group).await {
        Ok(found) => found,
        Err(error) => return (Err(error), group),
    };
    let done = attach_some(db, &claim.token, page, &keep, AGENT).await;
    let outcome = done.map(|done| match done.page_id {
        Some(page_id) => NewPageOutcome::Attached { page_id },
        None => NewPageOutcome::Failed,
    });
    (outcome, belongs)
}

/// The sources, and the items they are of, that belong on the page.
async fn that_belong<'a>(
    db: &MemoryDB,
    llm: &Arc<dyn LlmProvider>,
    claim: &NewPageClaim,
    page_id: &str,
    group: &[&'a NewMaterial],
) -> Result<(Vec<String>, Vec<&'a NewMaterial>), SteepError> {
    let permit = crate::truth_adapter::page_write_permit(db, page_id).await?;
    let Some(page) = db.get_page(page_id).await?.filter(|_| permit.is_some()) else {
        return Err(SteepError::Changed(
            "the page cannot take sources now".into(),
        ));
    };
    let (mut keep, mut belongs, mut failed) = (Vec::new(), Vec::new(), None);
    for item in group.iter().take(MAX_FIT_CHECKS) {
        let (ids, texts): (Vec<String>, Vec<&str>) = claim
            .sources
            .iter()
            .filter(|s| item.source_ids.contains(&s.memory_id))
            .map(|s| {
                // The start of a long one is enough to tell where it belongs.
                let start = s.text.char_indices().nth(SOURCE_CHAR_CAP);
                let end = start.map_or(s.text.len(), |(end, _)| end);
                (s.memory_id.clone(), &s.text[..end])
            })
            .unzip();
        // The claim was full before this one.
        if ids.is_empty() {
            continue;
        }
        match page_fit::fit(db, llm.as_ref(), &page, &texts.join("\n\n")).await {
            Ok(Fit::Yes) => {
                keep.extend(ids);
                belongs.push(*item);
            }
            Ok(Fit::No) => {}
            Ok(Fit::Unread) => failed = Some("too long to read against the page".to_string()),
            Err(error) => failed = Some(error.to_string()),
        }
    }
    match failed {
        _ if !belongs.is_empty() => Ok((keep, belongs)),
        Some(why) => Err(SteepError::Changed(why)),
        None => Err(SteepError::Invalid(
            "nothing belongs on the page of that name".into(),
        )),
    }
}

async fn land(
    db: &MemoryDB,
    llm: &Arc<dyn LlmProvider>,
    prompts: &PromptRegistry,
    claim: &NewPageClaim,
    topic: &str,
    knowledge_path: Option<&std::path::Path>,
) -> Result<NewPageOutcome, SteepError> {
    if !llm.corrects_sentences() {
        only_a_new_page(&claim.token);
    }
    let title: String = topic.chars().take(MAX_TITLE_CHARS).collect();
    if crate::page_check::is_raw_title(&title) {
        return Err(SteepError::Changed(format!(
            "no title that says what the page is about ('{title}')"
        )));
    }
    let prompt = write_prompt(claim, topic);
    let Some(body) = write(llm, prompts, &prompt, topic).await else {
        return Ok(NewPageOutcome::Failed);
    };
    let done = match commit_new(db, &claim.token, &title, &body, AGENT, knowledge_path).await {
        // The refusal says what to change, and the hold is kept for it: the
        // writer gets one try, as an AI tool would.
        Err(SteepError::CitationGate(why)) => {
            log::info!("[steep-new-auto] '{topic}' refused once: {why}");
            // Shown its last text, a small writer copies it again.
            let again = format!("{prompt}\nAn earlier try was refused: {why}");
            let Some(body) = write(llm, prompts, &again, topic).await else {
                return Err(SteepError::CitationGate(why));
            };
            commit_new(db, &claim.token, &title, &body, AGENT, knowledge_path).await?
        }
        done => done?,
    };
    Ok(match (done.outcome, done.page_id) {
        ("attached", Some(page_id)) => NewPageOutcome::Attached { page_id },
        (_, Some(page_id)) => NewPageOutcome::Written { page_id },
        (_, None) => NewPageOutcome::Failed,
    })
}

/// One page text from the writer, ready to commit.
async fn write(
    llm: &Arc<dyn LlmProvider>,
    prompts: &PromptRegistry,
    prompt: &str,
    topic: &str,
) -> Option<String> {
    let reply = ask(
        llm,
        Some(&prompts.distill_page),
        prompt,
        llm.recommended_max_output(),
        "steep_new_write",
    )
    .await?;
    let body = without_title_heading(&crate::llm_provider::strip_think_tags(&reply));
    let (body, dropped) = crate::diagrams::drop_broken_diagrams(&crate::steep::unfence(&body));
    if dropped > 0 {
        log::info!(
            "[steep-new-auto] '{topic}': dropped {dropped} diagram(s) Mermaid could not draw"
        );
    }
    Some(body)
}

/// One model call; `None` for an error, a timeout or an empty reply.
async fn ask(
    llm: &Arc<dyn LlmProvider>,
    system: Option<&str>,
    prompt: &str,
    max_tokens: u32,
    label: &str,
) -> Option<String> {
    let request = LlmRequest {
        system_prompt: system.map(str::to_string),
        user_prompt: prompt.to_string(),
        max_tokens,
        temperature: 0.1,
        label: Some(label.to_string()),
        timeout_secs: Some(MODEL_TIMEOUT.as_secs()),
    };
    match tokio::time::timeout(MODEL_TIMEOUT, llm.generate(request)).await {
        Ok(Ok(reply)) => Some(reply.trim().to_string()).filter(|reply| !reply.is_empty()),
        Ok(Err(error)) => {
            log::warn!("[steep-new-auto] {label} model call failed: {error}");
            None
        }
        Err(_) => {
            log::warn!("[steep-new-auto] {label} model call timed out");
            None
        }
    }
}

async fn recent_titles(db: &MemoryDB, scope: &ReadScope) -> Vec<String> {
    let mut titles = Vec::new();
    match db.recent_notes(MAX_PAGE_TITLES * 4).await {
        Ok(notes) => {
            for (_, title, space) in notes {
                if titles.len() < MAX_PAGE_TITLES
                    && scope.matches(space.as_deref())
                    && !titles.contains(&title)
                {
                    titles.push(title);
                }
            }
        }
        Err(error) => log::warn!("[steep-new-auto] page titles: {error}"),
    }
    titles
}

fn group_prompt(items: &[&NewMaterial], page_titles: &[String]) -> String {
    let mut prompt = String::from("Items:\n");
    for m in items {
        prompt.push_str(&format!(
            "- id {} | {} | {} chars | {} | {}\n",
            wenlan_types::steep_short_id(&m.item.item_id),
            m.item.kind,
            m.item.chars,
            m.item.title,
            m.item.snippet
        ));
    }
    if !page_titles.is_empty() {
        prompt.push_str("\nExisting pages:\n");
        for title in page_titles {
            prompt.push_str(&format!("- {title}\n"));
        }
    }
    prompt
}

/// The rest of the reply's `NAME: …` line.
fn reply_field(reply: &str, name: &str) -> Option<String> {
    reply.lines().find_map(|line| {
        let line = line.trim().trim_start_matches(['-', '*', ' ']);
        let (head, rest) = line.split_once(':')?;
        head.trim()
            .trim_matches('*')
            .eq_ignore_ascii_case(name)
            .then(|| rest.trim().to_string())
    })
}

/// The group a reply names: its topic and the offered items its ids name
/// (short ids or item ids), in the order offered. `None` without a topic or
/// a known item.
fn parse_group<'a>(
    reply: &str,
    offered: &[&'a NewMaterial],
) -> Option<(String, Vec<&'a NewMaterial>)> {
    let topic = reply_field(reply, "TOPIC")?
        .trim_matches(['"', '\'', '*', '`', ' '])
        .to_string();
    if topic.is_empty() {
        return None;
    }
    let named: Vec<String> = reply_field(reply, "ITEMS")?
        .split([',', ' ', ';'])
        .map(|id| {
            id.trim()
                .trim_matches(['"', '\'', '`', '[', ']'])
                .to_string()
        })
        .filter(|id| !id.is_empty())
        .collect();
    let group: Vec<&NewMaterial> = offered
        .iter()
        .copied()
        .filter(|m| {
            named.iter().any(|id| {
                *id == m.item.item_id || *id == wenlan_types::steep_short_id(&m.item.item_id)
            })
        })
        .take(MAX_CLAIM_ITEMS)
        .collect();
    (!group.is_empty()).then_some((topic, group))
}

/// The source numbers a subject reply names, "1-3" as 1, 2 and 3; empty for
/// "none". `None` for a reply that is neither.
fn parse_sources(reply: &str, sources: usize) -> Option<Vec<usize>> {
    // Some replies are the bare numbers, without the label.
    let named = reply_field(reply, "SOURCES").or_else(|| {
        let mut lines = reply.lines().filter(|line| !line.trim().is_empty());
        lines
            .next()
            .filter(|_| lines.next().is_none())
            .map(str::to_string)
    })?;
    // "1, 2 (3 is about something else)"
    let named = named.split('(').next().unwrap_or_default();
    let named = named.trim_matches(['"', '\'', '*', '`', '.', ' ']);
    if named.eq_ignore_ascii_case("none") {
        return Some(Vec::new());
    }
    let mut numbers = Vec::new();
    for part in named.split([',', ';', ' ']).filter(|part| !part.is_empty()) {
        let part = part.trim_matches(['[', ']']);
        let (from, to) = part.split_once(['-', '–']).unwrap_or((part, part));
        let (from, to): (usize, usize) = (from.parse().ok()?, to.parse().ok()?);
        numbers.extend((from..=to.min(sources)).filter(|n| *n >= 1));
    }
    (!numbers.is_empty()).then_some(numbers)
}

fn sources_prompt(name: &str, claim: &NewPageClaim, topic: &str) -> String {
    let mut prompt = format!("{name}: {topic}\n\nNumbered sources (cite only these numbers):\n");
    for source in &claim.sources {
        prompt.push_str(&format!("[{}] {}\n\n", source.n, source.text));
    }
    prompt
}

fn write_prompt(claim: &NewPageClaim, topic: &str) -> String {
    let mut prompt = sources_prompt("Topic", claim, topic);
    if !claim.link_targets.is_empty() {
        prompt.push_str("Existing pages you may link as [[Title]] where relevant:\n");
        for title in &claim.link_targets {
            prompt.push_str(&format!("- {title}\n"));
        }
    }
    prompt
}

/// The body without a `# Title` first line: the title is stored apart.
fn without_title_heading(reply: &str) -> String {
    let trimmed = reply.trim();
    match trimmed.split_once('\n') {
        Some((first, rest)) if first.starts_with("# ") => rest.trim().to_string(),
        _ => trimmed.to_string(),
    }
}

#[cfg(test)]
#[path = "steep_new_automatic_test.rs"]
mod steep_new_automatic_test;
