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

pub(super) fn sources_key(id: &str, version: i64) -> String {
    format!("fix_source_list:{id}:{version}")
}

pub(in crate::page_routes) async fn restore<T>(
    db: &wenlan_core::db::MemoryDB,
    id: &str,
    from: Option<i64>,
    headers: &HeaderMap,
    private: bool,
    root: Option<&std::path::Path>,
    write: impl std::future::Future<
        Output = Result<(wenlan_core::post_write::WriteOutcome, T), ServerError>,
    >,
) -> Result<(T, Option<SourcesPutBackReport>), ServerError> {
    let Some(from) = from else {
        return write.await.map(|(_, result)| (result, None));
    };
    let _guard = page_lock(id).lock_owned().await;
    let current = db
        .get_page(id)
        .await?
        .ok_or_else(|| ServerError::NotFound("page not found".into()))?
        .version;
    let person = private && is_local_person(headers);
    let mut undo_ids = Vec::new();
    let mut remaining = SourcesPutBackReport::default();
    for version in (from..current).rev().map(|version| version + 1) {
        let checked = async {
            if let Some(undo_id) = db.get_app_metadata(&undo_key(id, version)).await? {
                undo_ids.push(undo_id.clone());
                if !person {
                    let report =
                        source_correction::source_correction_remaining(db, &undo_id).await?;
                    let mut items = left(report.left);
                    if !report.left_may_be_incomplete {
                        for item in &mut items {
                            item.why = Some("needs_the_person".into());
                        }
                    }
                    remaining.left.extend(items);
                    remaining.left_may_be_incomplete |= report.left_may_be_incomplete;
                }
            }
            anyhow::Ok(())
        }
        .await;
        if let Err(error) = checked {
            tracing::warn!(%error, "sources could not be checked");
            remaining.left_may_be_incomplete = true;
        }
    }
    let (outcome, result) = write.await?;
    if outcome != wenlan_core::post_write::WriteOutcome::Wrote {
        return Ok((result, None));
    }
    if undo_ids.is_empty() {
        return Ok((
            result,
            remaining.left_may_be_incomplete.then_some(remaining),
        ));
    }
    if !person {
        return Ok((result, Some(remaining)));
    }
    let mut report = SourcesPutBackReport {
        left_may_be_incomplete: remaining.left_may_be_incomplete,
        ..Default::default()
    };
    for undo_id in undo_ids {
        match Box::pin(source_correction::undo_source_correction(
            db, &undo_id, root,
        ))
        .await
        {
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
    Ok((result, Some(report)))
}

pub(in crate::page_routes) fn restore_warning(report: &SourcesPutBackReport) -> Option<String> {
    if report.left.is_empty() {
        return report.left_may_be_incomplete.then(|| "The page is back as it was. Wenlan was stopped during the fix, so something else may have changed too. Check pages that say the same.".into());
    }
    let names = report
        .left
        .iter()
        .map(|item| {
            let name = if item.title.is_empty() {
                &item.id
            } else {
                &item.title
            };
            let why = if item.why.as_deref() == Some("needs_the_person") {
                "only the person can put it back"
            } else {
                "it changed or could not be put back"
            };
            format!("\"{}\" ({why})", name.trim_end_matches(['.', '。']))
        })
        .collect::<Vec<_>>()
        .join(", ");
    let suffix = if report.left_may_be_incomplete {
        ". Wenlan was stopped during the fix, so this may not be all. Check pages that use it too."
    } else {
        ""
    };
    Some(format!(
        "The page is back as it was, but this couldn't be put back: {names}{suffix}"
    ))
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
    let source_ids: Vec<String> = db
        .get_app_metadata(&sources_key(id, req.version))
        .await?
        .and_then(|value| serde_json::from_str(&value).ok())
        .ok_or_else(|| fix_error(Code::FixPageChanged, current))?;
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
pub(super) fn whole_sentences(content: &str, start: usize, end: usize) -> (usize, usize) {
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
