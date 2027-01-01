// SPDX-License-Identifier: Apache-2.0
//! What Wenlan changed that the person has not been told, for the one line
//! under the changes of a chat (UX-ASK-6, UX-ASK-9).
//!
//! Only `wenlan-mcp` on this computer asks, and it says when a card was
//! drawn: a card no one saw tells nothing.

use axum::{extract::State, http::HeaderMap, response::Json};
use tokio::sync::Mutex;
use wenlan_core::db::MemoryDB;
use wenlan_types::untold::{Told, ToldRequest, UntoldChanges, UntoldRule, UntoldSkill};

use crate::error::ServerError;
use crate::route_registry::{get, post, TrackedRouter};
use crate::rulesync_routes::personal_rules::ai_tool::{peer_address, require_ai_tool, Peer};
use crate::skill_grow::saved_rules::PAGE_MAKER;
use crate::state::SharedState;

const TOLD_KEY: &str = "changes_told";
/// Pages on one list, newest first.
const PAGES: usize = 100;
/// The chat waits for its card, so what is not read by then is "and more".
const READ_FOR: std::time::Duration = std::time::Duration::from_secs(1);
/// A change is stamped a little before others can read it.
const SETTLE_SECS: i64 = 10;

/// Two chats may draw a card at the same moment.
static MARK: Mutex<()> = Mutex::const_new(());

pub(crate) fn register(router: TrackedRouter<SharedState>) -> TrackedRouter<SharedState> {
    router
        .route("/api/changes/untold", get(handle_untold))
        .route("/api/changes/told", post(handle_told))
}

async fn told(db: &MemoryDB) -> Result<Option<Told>, ServerError> {
    let saved = db.get_app_metadata(TOLD_KEY).await?;
    // One that cannot be read starts over, as on the first day.
    Ok(saved.and_then(|saved| serde_json::from_str(&saved).ok()))
}

async fn save(db: &MemoryDB, told: &Told) -> Result<(), ServerError> {
    let told = serde_json::to_string(told).map_err(|e| ServerError::Internal(e.to_string()))?;
    Ok(db.set_app_metadata(TOLD_KEY, &told).await?)
}

/// Skills, rules, and whether both could be read: if not, nothing counts as told.
async fn skills_and_rules(told: Told) -> (Vec<UntoldSkill>, Vec<UntoldRule>, bool) {
    let data = wenlan_core::config::data_root().join("rulesync");
    let read = move || {
        let skills = crate::rulesync_registry::untold_skills(&data, &told);
        let rules = crate::rulesync_routes::personal_rules::untold::untold_rules(&told);
        if let Err(error) = skills.as_ref().map(|_| ()).and(rules.as_ref().map(|_| ())) {
            tracing::warn!(?error, "Could not read which skills or rules changed");
        }
        let read = skills.is_ok() && rules.is_ok();
        (skills.unwrap_or_default(), rules.unwrap_or_default(), read)
    };
    let read = tokio::time::timeout(READ_FOR, tokio::task::spawn_blocking(read)).await;
    match read {
        Ok(Ok(changed)) => changed,
        other => {
            tracing::warn!(?other, "Could not read which skills and rules changed");
            Default::default()
        }
    }
}

/// GET /api/changes/untold
pub async fn handle_untold(
    State(state): State<SharedState>,
    peer: Peer,
    headers: HeaderMap,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    view: crate::truth_guard::TruthView,
) -> Result<Json<UntoldChanges>, ServerError> {
    require_ai_tool(
        &headers,
        peer_address(peer),
        crate::security::bind_scope_from_env(),
    )?;
    let db = state.read().await.db.clone();
    let db = db.ok_or(ServerError::DbNotInitialized)?;
    let now = chrono::Utc::now().timestamp();
    let told = {
        let _one = MARK.lock().await;
        match told(&db).await? {
            Some(told) => told,
            // Nobody waits for a list of all that ever changed.
            None => {
                let told = Told {
                    until: now,
                    ..Told::default()
                };
                save(&db, &told).await?;
                told
            }
        }
    };
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    let changed = db
        .pages_changed_since(
            told.until,
            PAGES + 1 + db.stopped_page_count(&view.grant).await?,
            &scope,
        )
        .await?;
    let mut changed =
        wenlan_core::truth_adapter::filter_page_refs(&db, &view.grant, changed, |(id, _)| id)
            .await?;
    let mut more = changed.len() > PAGES;
    changed.truncate(PAGES);
    // Beside the pages, since the card waits for both.
    let changed_files = tokio::spawn(skills_and_rules(told.clone()));
    let started = std::time::Instant::now();
    let mut pages = Vec::new();
    for (id, archived) in changed {
        if started.elapsed() > READ_FOR {
            more = true;
            break;
        }
        let Some(now) = db.get_page_scoped(&id, &scope).await? else {
            continue;
        };
        let changelog = db.get_page_changelog_scoped(&id, &scope).await?;
        let mut entries = wenlan_types::responses::PageChangelogEntry::parse_changelog(&changelog)
            .map_err(|e| ServerError::Internal(format!("parse changelog: {e}")))?;
        // Looking in vain for a new page's sources is no write, and would stand
        // in for the one that made the page.
        entries.retain(|entry| entry.version != 1 || entry.edited_by != "citation_backfill");
        let mut history = wenlan_core::page_history::build_page_history(
            &db,
            &now,
            &mut entries,
            &Default::default(),
            true,
            None,
        )
        .await?;
        // The page Wenlan makes to keep a rule in is no news of its own.
        for item in &mut history {
            if item.agent.as_deref() == Some(PAGE_MAKER) {
                item.edited_by = Some(wenlan_core::skill_grow::RULE_SAVE.into());
            }
        }
        let read = if archived {
            Told::archived_page
        } else {
            Told::page
        };
        let mut page = read(&told, &now.id, &now.title, now.version, &history);
        // The undo of an added page takes no page that was kept as it is.
        if let Some(page) = page.as_mut().filter(|page| page.added) {
            page.back_to = page.back_to.filter(|_| now.creation_kind != "original");
        }
        pages.extend(page);
    }
    pages.sort_by_key(|page| std::cmp::Reverse(page.at));
    // Nothing is told by a card with no line on it.
    let (skills, rules, read) = changed_files.await.unwrap_or_default();
    let until = (read
        && matches!(scope, wenlan_core::read_scope::ReadScope::Global)
        && !(pages.is_empty() && more))
        .then_some(now - SETTLE_SECS);
    Ok(Json(UntoldChanges {
        pages,
        skills,
        rules,
        until,
        more,
    }))
}

/// POST /api/changes/told
pub async fn handle_told(
    State(state): State<SharedState>,
    peer: Peer,
    headers: HeaderMap,
    Json(shown): Json<ToldRequest>,
) -> Result<Json<Told>, ServerError> {
    require_ai_tool(
        &headers,
        peer_address(peer),
        crate::security::bind_scope_from_env(),
    )?;
    let db = state.read().await.db.clone();
    let db = db.ok_or(ServerError::DbNotInitialized)?;
    let now = chrono::Utc::now().timestamp();
    let _one = MARK.lock().await;
    let mut told = told(&db).await?.unwrap_or_else(|| Told {
        until: now,
        ..Told::default()
    });
    told.tell(shown, now);
    save(&db, &told).await?;
    Ok(Json(told))
}
