// SPDX-License-Identifier: Apache-2.0
//! Correct the memories behind a person's page edit.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::db::MemoryDB;
use crate::llm_provider::{LlmProvider, LlmRequest};
use crate::sources::RawDocument;
use crate::WenlanError;

// A correction and its undo must not interleave between the receipt and the write.
static CORRECTION_LOCK: Mutex<()> = Mutex::const_new(());

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceCorrection {
    pub page_id: String,
    pub was: String,
    pub now: String,
    pub source_ids: Vec<String>,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CorrectedSource {
    pub kind: String,
    pub id: String,
    pub title: String,
    pub was: String,
    pub now: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeftReason {
    Original,
    Locked,
    Shared,
    NeverSaidIt,
    Unsure,
    ChangedSince,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LeftSource {
    pub kind: String,
    pub id: String,
    pub title: String,
    pub why: LeftReason,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageToCheck {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct SourceCorrectionReport {
    pub corrected: Vec<CorrectedSource>,
    pub left: Vec<LeftSource>,
    pub pages_to_check: Vec<PageToCheck>,
    pub undo_id: String,
    pub page_version: Option<i64>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct SourceCorrectionUndo {
    pub put_back: Vec<CorrectedSource>,
    pub left: Vec<LeftSource>,
}

/// Digests, never the text or title: a memory deleted for good leaves no copy here.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Entry {
    pub old_id: String,
    pub new_id: String,
    pub old_digest: String,
    pub new_digest: String,
    pub confirmed: bool,
    pub stability: Option<String>,
    pub last_modified: i64,
    pub state: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct Receipt {
    pub undo_id: String,
    pub page_id: String,
    pub entries: Vec<Entry>,
}

pub(crate) fn digest(text: &str) -> String {
    crate::sources::directory::sha256_hex(text.as_bytes())
}

fn left(kind: &str, id: &str, title: &str, why: LeftReason) -> LeftSource {
    LeftSource {
        kind: kind.into(),
        id: id.into(),
        title: title.into(),
        why,
    }
}

#[derive(Deserialize)]
struct Answer {
    #[serde(default)]
    none: bool,
    was: Option<String>,
    becomes: Option<String>,
}

fn replacement(answer: &str, content: &str) -> Result<(String, String, String), LeftReason> {
    let answer: Answer =
        serde_json::from_str(crate::engine::extract_json(answer).ok_or(LeftReason::Unsure)?)
            .map_err(|_| LeftReason::Unsure)?;
    if answer.none {
        return Err(LeftReason::NeverSaidIt);
    }
    let (was, becomes) = (
        answer.was.ok_or(LeftReason::Unsure)?,
        answer.becomes.ok_or(LeftReason::Unsure)?,
    );
    if becomes.is_empty() || was == becomes {
        return Err(LeftReason::Unsure);
    }
    let span =
        crate::contradiction_fix::unique_word_span(content, &was).ok_or(LeftReason::Unsure)?;
    let mut corrected = content.to_owned();
    corrected.replace_range(span, &becomes);
    Ok((was, becomes, corrected))
}

pub async fn correct_at_source(
    db: &MemoryDB,
    request: SourceCorrection,
    model: &dyn LlmProvider,
) -> Result<SourceCorrectionReport, WenlanError> {
    let mut report = SourceCorrectionReport {
        undo_id: uuid::Uuid::new_v4().to_string(),
        ..Default::default()
    };
    let mut receipt = Receipt {
        undo_id: report.undo_id.clone(),
        page_id: request.page_id.clone(),
        entries: Vec::new(),
    };
    let mut seen = HashSet::new();
    for id in &request.source_ids {
        if id == &request.page_id || !seen.insert(id.clone()) {
            continue;
        }
        let Ok(page) = db.get_page(id).await else {
            report
                .left
                .push(left("unknown", id, "", LeftReason::Unsure));
            continue;
        };
        if let Some(page) = page {
            report
                .left
                .push(left("page", id, &page.title, LeftReason::Unsure));
            continue;
        }
        let Ok(source) = db.correction_source_kind(id).await else {
            report
                .left
                .push(left("unknown", id, "", LeftReason::Unsure));
            continue;
        };
        let Some(source) = source else {
            report
                .left
                .push(left("unknown", id, "", LeftReason::Unsure));
            continue;
        };
        if source == "episode" {
            report
                .left
                .push(left(&source, id, "", LeftReason::Original));
            continue;
        }
        let Ok(detail) = db.correction_source_detail(id).await else {
            report.left.push(left(&source, id, "", LeftReason::Unsure));
            continue;
        };
        let Some(detail) = detail else {
            report.left.push(left(&source, id, "", LeftReason::Unsure));
            continue;
        };
        let why = if source != "memory" {
            Some(
                if matches!(
                    source.as_str(),
                    "local_files" | "file" | "webpage" | "url" | "import"
                ) {
                    LeftReason::Original
                } else {
                    LeftReason::Unsure
                },
            )
        } else if id.starts_with("import_")
            || matches!(
                detail.source_agent.as_deref(),
                Some("folder" | "obsidian" | "logseq")
            )
        {
            Some(LeftReason::Original)
        } else if detail.chunk_count != 1 {
            Some(LeftReason::Unsure)
        } else if detail.on_hold.is_some() || !db.memory_stands(id).await.unwrap_or(false) {
            Some(LeftReason::Unsure)
        } else if detail.conversation_text {
            Some(LeftReason::Original)
        } else {
            None
        };
        if let Some(why) = why {
            report.left.push(left(&source, id, &detail.title, why));
            continue;
        }
        let question = format!("Find the exact words in the source that say the old thing and what they become. If the source never said it, answer {{\"none\":true}}. If unsure, answer {{}}. Otherwise answer JSON only, {{\"was\":\"exact words\",\"becomes\":\"replacement\"}}.\nOld: {}\nNew: {}\nNote: {}\nSource: {}", request.was, request.now, request.note, detail.content);
        let answer = model
            .generate(LlmRequest {
                system_prompt: Some("Return only the requested JSON.".into()),
                user_prompt: question,
                max_tokens: 1000,
                temperature: 0.0,
                label: Some("source_correction".into()),
                timeout_secs: Some(300),
            })
            .await;
        let (was, becomes, corrected) = match answer {
            Ok(answer) => match replacement(&answer, &detail.content) {
                Ok(change) => change,
                Err(why) => {
                    report.left.push(left("memory", id, &detail.title, why));
                    continue;
                }
            },
            Err(_) => {
                report
                    .left
                    .push(left("memory", id, &detail.title, LeftReason::Unsure));
                continue;
            }
        };
        let now = chrono::Utc::now();
        let written_at = now.timestamp();
        let observation = chrono::DateTime::from_timestamp(written_at, 0).unwrap_or(now);
        if crate::privacy::redact_pii(&corrected) != corrected
            || (crate::db::temporal_grounding_enabled()
                && crate::temporal_query::ground_relative_dates(&corrected, observation)
                    != corrected)
        {
            report
                .left
                .push(left("memory", id, &detail.title, LeftReason::Unsure));
            continue;
        }
        // Not held while the model answers: that can take minutes. A source that
        // changed meanwhile is refused when it is linked.
        let guard = CORRECTION_LOCK.lock().await;
        let new_id = format!("manual_{}", uuid::Uuid::new_v4());
        receipt.entries.push(Entry {
            old_id: id.clone(),
            new_id: new_id.clone(),
            old_digest: digest(&detail.content),
            new_digest: digest(&corrected),
            confirmed: detail.confirmed,
            stability: detail.stability.clone(),
            last_modified: detail.last_modified,
            state: "started".into(),
        });
        if db.save_correction_receipt(&receipt).await.is_err() {
            report
                .left
                .push(left("memory", id, &detail.title, LeftReason::Unsure));
            break;
        }
        let document = RawDocument {
            source: "memory".into(),
            source_id: new_id.clone(),
            title: detail.title.clone(),
            content: corrected,
            last_modified: written_at,
            memory_type: detail.memory_type.clone(),
            space: detail.space.clone(),
            source_agent: Some("human".into()),
            confirmed: Some(true),
            stability: Some("confirmed".into()),
            metadata: [("capture_source".into(), "manual".into())].into(),
            ..Default::default()
        };
        let written = db.create_documents(vec![document]).await;
        let linked = if matches!(written, Ok(n) if n > 0) {
            db.link_correction(&mut receipt).await
        } else {
            Ok(false)
        };
        if linked.is_err() {
            report
                .left
                .push(left("memory", id, &detail.title, LeftReason::Unsure));
            break;
        }
        if matches!(linked, Ok(false)) {
            if db.cancel_correction_entry(&mut receipt).await.is_err() {
                report
                    .left
                    .push(left("memory", id, &detail.title, LeftReason::Unsure));
                break;
            }
            report
                .left
                .push(left("memory", id, &detail.title, LeftReason::Unsure));
            continue;
        }
        drop(guard);
        report.corrected.push(CorrectedSource {
            kind: "memory".into(),
            id: new_id.clone(),
            title: detail.title,
            was,
            now: becomes,
        });
        let pages =
            match crate::contradiction_fix::put_first_except(db, &new_id, Some(&request.page_id))
                .await
            {
                Ok(pages) => pages,
                Err(_) => {
                    report
                        .left
                        .push(left("memory", &new_id, "", LeftReason::Unsure));
                    continue;
                }
            };
        for page_id in pages {
            if page_id == request.page_id {
                continue;
            }
            if report.pages_to_check.iter().any(|p| p.id == page_id) {
                continue;
            }
            if let Ok(Some(page)) = db.get_page(&page_id).await {
                report.pages_to_check.push(PageToCheck {
                    id: page_id,
                    title: page.title,
                });
            }
        }
    }
    Ok(report)
}

pub async fn undo_source_correction(
    db: &MemoryDB,
    undo_id: &str,
) -> Result<SourceCorrectionUndo, WenlanError> {
    let _guard = CORRECTION_LOCK.lock().await;
    db.undo_correction(undo_id).await
}

#[cfg(test)]
#[path = "source_correction_test.rs"]
mod tests;
