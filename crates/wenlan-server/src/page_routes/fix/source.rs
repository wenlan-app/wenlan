// SPDX-License-Identifier: Apache-2.0
//! `POST /api/pages/{id}/fix/source`: the second half of Fix now. The
//! sentence is right on the page already; the memory or Wenlan page it came
//! from is corrected too, by the same tool, and other pages that use it are
//! checked after that. A failure here leaves the page's fix as it is.

use super::*;
use wenlan_core::source_correction::{self, SourceCorrection};
use wenlan_types::requests::FixSourceRequest;
use wenlan_types::responses::{FixSourceItem, FixSourceReport, SourcesPutBackReport};

static PAGE_LOCKS: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<String, std::sync::Weak<tokio::sync::Mutex<()>>>>,
> = std::sync::LazyLock::new(Default::default);

pub(in crate::page_routes) fn page_lock(id: &str) -> Arc<tokio::sync::Mutex<()>> {
    let mut locks = PAGE_LOCKS.lock().unwrap();
    locks.retain(|_, lock| lock.strong_count() > 0);
    if let Some(lock) = locks.get(id).and_then(std::sync::Weak::upgrade) {
        return lock;
    }
    let lock = Arc::new(tokio::sync::Mutex::new(()));
    locks.insert(id.to_string(), Arc::downgrade(&lock));
    lock
}

/// Where the undo of a fix's sources is kept, by the page version the fix made.
fn undo_key(id: &str, version: i64) -> String {
    format!("fix_source_undo:{id}:{version}")
}

pub(in crate::page_routes) struct RestoreSources {
    _guard: tokio::sync::OwnedMutexGuard<()>,
    undo_ids: Vec<String>,
    remaining: SourcesPutBackReport,
    person: bool,
}

pub(in crate::page_routes) async fn prepare_restore(
    db: &wenlan_core::db::MemoryDB,
    id: &str,
    from: Option<i64>,
    current: i64,
    person: bool,
) -> Result<Option<RestoreSources>, ServerError> {
    let Some(from) = from.filter(|version| *version < current) else {
        return Ok(None);
    };
    let guard = page_lock(id).lock_owned().await;
    let mut undo_ids = Vec::new();
    let mut remaining = SourcesPutBackReport::default();
    for version in (from + 1..=current).rev() {
        let Some(undo_id) = db.get_app_metadata(&undo_key(id, version)).await? else {
            continue;
        };
        let report = source_correction::source_correction_remaining(db, &undo_id).await?;
        let mut items = left(report.left);
        if !person && !report.left_may_be_incomplete {
            for item in &mut items {
                item.why = Some("needs_the_person".into());
            }
        }
        remaining.left.extend(items);
        remaining.left_may_be_incomplete |= report.left_may_be_incomplete;
        undo_ids.push(undo_id);
    }
    if remaining.left_may_be_incomplete {
        return Err(ServerError::Structured {
            status: axum::http::StatusCode::CONFLICT,
            body: serde_json::to_value(&remaining)
                .map_err(|e| ServerError::Internal(e.to_string()))?,
        });
    }
    Ok(Some(RestoreSources {
        _guard: guard,
        undo_ids,
        remaining,
        person,
    }))
}

impl RestoreSources {
    pub(in crate::page_routes) async fn finish(
        self,
        db: &wenlan_core::db::MemoryDB,
        root: Option<&std::path::Path>,
    ) -> Option<SourcesPutBackReport> {
        if self.undo_ids.is_empty() {
            return None;
        }
        if !self.person {
            return Some(self.remaining);
        }
        let mut report = SourcesPutBackReport::default();
        for undo_id in self.undo_ids {
            match source_correction::undo_source_correction(db, &undo_id, root).await {
                Ok(undone) => {
                    report.left.extend(left(undone.left));
                    report.left_may_be_incomplete |= undone.left_may_be_incomplete;
                }
                Err(error) => {
                    tracing::warn!(%error, "sources could not be put back");
                    report.left_may_be_incomplete = true;
                }
            }
        }
        Some(report)
    }
}

/// POST /api/pages/{id}/fix/source
#[allow(clippy::too_many_arguments)]
pub async fn handle_fix_page_source(
    State(state): State<Arc<RwLock<ServerState>>>,
    Path(id): Path<String>,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    crate::team_actor::TeamActor(actor): crate::team_actor::TeamActor,
    view: crate::truth_guard::TruthView,
    headers: HeaderMap,
    axum::extract::Query(shown): axum::extract::Query<ShownTool>,
    Json(req): Json<FixSourceRequest>,
) -> Result<Json<FixSourceReport>, ServerError> {
    only_the_person(&state, header_space.as_deref(), actor.is_some(), &headers).await?;
    let lock = page_lock(&id);
    // The sources may be half corrected when the window closes: it is
    // finished all the same.
    tokio::spawn(async move {
        let _guard = lock.lock().await;
        let tool = tool_to_ask(&shown)?;
        let settings = wenlan_core::shared_space::settings_path();
        let correction = what_to_correct(&state, &id, &view, &settings, &req, tool).await?;
        let Some(model) = find_tool(&shown, tool).await? else {
            return Err(fix_error(Code::FixToolMissing, None, tool));
        };
        correct(&state, correction, req.version, model).await
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))?
    .map(Json)
}

/// The fixed sentence before and after, and the sources it came from.
pub(super) async fn what_to_correct(
    state: &SharedState,
    id: &str,
    view: &crate::truth_guard::TruthView,
    settings: &std::path::Path,
    req: &FixSourceRequest,
    tool: Tool,
) -> Result<SourceCorrection, ServerError> {
    let fix_error = |code, current| fix_error(code, current, tool);
    let (db, page) = named_page(state, id, view).await?;
    let current = Some(page.version);
    if is_shared(settings, id, page.space.as_deref())? {
        return Err(fix_error(Code::FixSharedPage, current));
    }
    let note = req.note.trim();
    if note.is_empty()
        || note.chars().count() > MAX_NOTE_CHARS
        || req.was.chars().count() > MAX_SELECTION_CHARS
    {
        return Err(fix_error(Code::FixNoteInvalid, current));
    }
    if page.status != "active" {
        return Err(fix_error(Code::FixPageArchived, current));
    }
    // Asked about a fix once: a second time would take the first one's Undo.
    let asked = db.get_app_metadata(&undo_key(id, req.version)).await?;
    if page.version != req.version || asked.is_some() {
        return Err(fix_error(Code::FixPageChanged, current));
    }
    let fixed = page.content.clone();
    let end = req.start + req.now.len();
    if fixed.get(req.start..end) != Some(req.now.as_str()) {
        return Err(fix_error(Code::FixPageChanged, current));
    }
    refuse_turned_off(state, tool, current).await?;
    let (from, to) = whole_sentences(&fixed, req.start, end);
    let mut source_ids = wenlan_core::citations::sources_behind(
        &fixed,
        &page.citations,
        &page.source_memory_ids,
        from,
        to,
    );
    // A page another page relies on carries no number in the text.
    source_ids.extend(wenlan_core::page_history::basis_page_ids(&db, id).await?);
    Ok(SourceCorrection {
        undo_id: uuid::Uuid::new_v4().to_string(),
        page_id: id.to_string(),
        was: format!("{}{}{}", &fixed[from..req.start], req.was, &fixed[end..to]),
        now: fixed[from..to].to_string(),
        source_ids,
        note: note.to_string(),
    })
}

/// `start..end` widened to the sentences it touches: "on Tuesday" alone says
/// nothing a source could be checked against.
fn whole_sentences(content: &str, start: usize, end: usize) -> (usize, usize) {
    wenlan_core::authorship::sentence_units(content)
        .iter()
        .filter(|unit| unit.start < end && unit.end > start)
        .fold((start, end), |(from, to), unit| {
            (from.min(unit.start), to.max(unit.end))
        })
}

/// Correct the sources, remember how to undo it, and have the pages that use
/// them checked once this has answered.
pub(super) async fn correct(
    state: &SharedState,
    correction: SourceCorrection,
    version: i64,
    model: Arc<dyn LlmProvider>,
) -> Result<FixSourceReport, ServerError> {
    let db = state
        .read()
        .await
        .db
        .clone()
        .ok_or(ServerError::DbNotInitialized)?;
    let page_root = page_root(state).await;
    let page_id = correction.page_id.clone();
    db.set_app_metadata(&undo_key(&page_id, version), &correction.undo_id)
        .await?;
    let done =
        source_correction::correct_at_source(&db, correction, model.as_ref(), page_root.as_deref())
            .await?;
    let pages_to_check: Vec<_> = done
        .pages_to_check
        .into_iter()
        .map(|page| item("page".into(), page.id, page.title, None))
        .collect();
    let undo_id = done.undo_id;
    tokio::spawn(async move {
        // A page that fails still waits for the ordinary check.
        if let Err(error) = source_correction::settle_after_correction(
            &db,
            &undo_id,
            model.as_ref(),
            page_root.as_deref(),
        )
        .await
        {
            tracing::warn!(%error, "the other pages could not be checked after a fix");
        }
    });
    Ok(FixSourceReport {
        corrected: done
            .corrected
            .into_iter()
            .map(|source| item(source.kind, source.id, source.title, None))
            .collect(),
        left: left(done.left),
        pages_to_check,
        page_version: done.page_version,
    })
}

/// The folder the pages' files are in, so a corrected page's file follows.
async fn page_root(state: &SharedState) -> Option<std::path::PathBuf> {
    let state = state.read().await;
    state
        .lint_config
        .page_root()
        .map(std::path::Path::to_path_buf)
}

fn left(sources: Vec<source_correction::LeftSource>) -> Vec<FixSourceItem> {
    sources
        .into_iter()
        .map(|source| {
            item(
                source.kind,
                source.id,
                source.title,
                Some(reason(source.why).into()),
            )
        })
        .collect()
}

fn reason(why: source_correction::LeftReason) -> &'static str {
    use source_correction::LeftReason as Why;
    match why {
        Why::Original => "original",
        Why::Locked => "locked",
        Why::Shared => "shared",
        Why::NeverSaidIt => "never_said_it",
        Why::Unsure => "unsure",
        Why::ChangedSince => "changed_since",
        Why::Stopped => "stopped",
    }
}

fn item(kind: String, id: String, title: String, why: Option<String>) -> FixSourceItem {
    FixSourceItem {
        kind,
        id,
        title,
        why,
    }
}
