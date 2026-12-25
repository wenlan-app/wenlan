// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::events::NoopEmitter;
use crate::llm_provider::LlmBackend;
use std::sync::Arc;

/// A reader that finds a sentence in its source only word for word.
pub(crate) struct Reader<'a> {
    name: &'static str,
    backend: LlmBackend,
    /// Says yes to everything, quoting the source it was shown.
    agrees: bool,
    /// A source of the page changes while the reader is reading.
    meanwhile: Option<&'a MemoryDB>,
}

impl Reader<'_> {
    pub(crate) fn new(name: &'static str) -> Self {
        Self {
            name,
            backend: LlmBackend::Api,
            agrees: false,
            meanwhile: None,
        }
    }
}

#[async_trait::async_trait]
impl LlmProvider for Reader<'_> {
    async fn generate(&self, request: LlmRequest) -> Result<String, LlmError> {
        if let Some(db) = self.meanwhile {
            db.execute_batch_for_test(
                "UPDATE pages SET source_revision = COALESCE(source_revision, 0) + 1",
            )
            .await;
        }
        let (sentence, source) = request
            .user_prompt
            .strip_prefix("SENTENCE:\n")
            .and_then(|rest| rest.split_once("\n\nSOURCE:\n"))
            .expect("the asked-for prompt");
        let sentence = sentence.trim_end_matches('.');
        let quote = match source.contains(sentence) {
            _ if self.agrees => source,
            true => sentence,
            false => "NONE",
        };
        Ok(serde_json::json!({
            "facts": [{"fact": sentence, "quote": quote}],
            "backed": quote != "NONE"
        })
        .to_string())
    }
    fn is_available(&self) -> bool {
        true
    }
    fn name(&self) -> &str {
        "reader"
    }
    fn model_id(&self) -> String {
        self.name.into()
    }
    fn backend(&self) -> LlmBackend {
        self.backend
    }
    fn kind(&self) -> &'static str {
        "test"
    }
}

fn read(raw: &str, sources: &[&str]) -> Option<Verdict> {
    let shown: Vec<String> = sources.iter().map(|text| (*text).into()).collect();
    verdict(raw, &shown)
}

fn one(quote: &str, source: &str) -> bool {
    let raw = serde_json::json!({"facts": [{"fact": "f", "quote": quote}], "backed": true});
    read(&raw.to_string(), &[source]).unwrap().confirms(0)
}

#[test]
fn a_yes_counts_only_when_every_quote_is_in_the_source() {
    let source = "[saved 2026-03-04]\nThe **alarm** is armed at\n`22:00` every night.";
    assert!(one("the alarm is armed at 22:00", source));
    assert!(one("\"The alarm ... every night.\"", source));
    assert!(one("saved 2026-03-04", source));
    assert!(!one("The alarm is armed at 23:00", source));
    // A word is found as a whole, and the pieces of a quote in their order.
    assert!(!one("alarm is armed at 2", source) && !one("larm", source));
    assert!(!one("every night ... The alarm", source));
    assert!(one("下午三點", "會議改到下午三點開始"));
    assert!(!one("costs 3", "It costs 3.5 euros.") && one("costs 3", "It costs 3."));
    assert!(!one("None.", "None of them left."));
    assert!(!one("NONE", source) && !one("", source) && !one("...", source));
    let none = r#"{"facts":[],"backed":true}"#;
    assert!(!read(none, &[source]).unwrap().backed);
    assert_eq!(read("Yes, it is backed.", &[source]), None);
}

#[test]
fn a_source_that_states_no_fact_is_not_confirmed_by_the_one_beside_it() {
    let raw = r#"{"facts":[{"fact":"port","quote":"port 7878"}],"backed":true}"#;
    let verdict = read(raw, &["It uses port 7878.", "It is written in Rust."]).unwrap();
    assert_eq!((verdict.confirms(0), verdict.confirms(1)), (true, false));
    // Half a quote in each source is in neither.
    let raw = r#"{"facts":[{"fact":"port","quote":"It uses ... in Rust"}],"backed":true}"#;
    assert!(
        !read(raw, &["It uses port 7878.", "It is written in Rust."])
            .unwrap()
            .backed
    );
}

const BODY: &str = "The alarm is armed every night.[1] The alarm is not armed on Sundays.[1]";

async fn page(source: &str) -> (MemoryDB, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let db = MemoryDB::new(&dir.path().join("test.db"), Arc::new(NoopEmitter))
        .await
        .unwrap();
    db.upsert_documents(vec![crate::sources::RawDocument {
        source: "memory".into(),
        source_id: "alarm".into(),
        title: "alarm".into(),
        content: source.into(),
        last_modified: 1_772_600_000,
        memory_type: Some("fact".into()),
        source_agent: Some("test".into()),
        confidence: Some(0.9),
        ..Default::default()
    }])
    .await
    .unwrap();
    let sources = [crate::citations::NumberedSource {
        index: 1,
        locator: "alarm".into(),
        source_kind: "memory".into(),
        text: source.into(),
    }];
    let (body, citations, _) = crate::citations::process_citation_output(BODY, &sources);
    assert!(
        citations
            .iter()
            .all(|citation| citation.status == "verified"),
        "both sentences share the source's words"
    );
    db.insert_page_with_kind(
        "p",
        "Alarm",
        None,
        &body,
        None,
        None,
        &["alarm"],
        &chrono::Utc::now().to_rfc3339(),
        "distilled",
        "confirmed",
        None,
        Some(&serde_json::to_string(&citations).unwrap()),
    )
    .await
    .unwrap();
    (db, dir)
}

async fn statuses(db: &MemoryDB) -> Vec<String> {
    let page = db.get_page("p").await.unwrap().unwrap();
    page.citations.into_iter().map(|c| c.status).collect()
}

async fn check(db: &MemoryDB, judge: &Reader<'_>) -> Vec<Result<bool, WenlanError>> {
    let mut done = Vec::new();
    for unit in crate::authorship::sentence_units(BODY) {
        done.push(check_sentence_sources(db, "p", &unit.hash, judge).await);
    }
    done
}

/// The words of a sentence and of its opposite are the same, so shared words
/// alone must never be shown as a check.
#[tokio::test]
async fn a_sentence_that_says_the_opposite_of_its_source_is_never_checked() {
    let (db, _dir) =
        page("The alarm is armed every night. The alarm is armed on Sundays, not only weekdays.")
            .await;
    assert_eq!(statuses(&db).await, ["unevaluated", "unevaluated"]);

    check(&db, &Reader::new("honest")).await;
    assert_eq!(statuses(&db).await, ["verified", "unverified"]);
    let stored = db.get_page("p").await.unwrap().unwrap().citations;
    let by = stored[0].checked_by.as_deref();
    assert_eq!(by, Some("honest/source-quotes-v1"));
    assert!(!stored[1].disproven, "not confirmed is not wrong");
    assert_eq!(stored[0].scope, "sentence", "it was judged alone");
}

#[tokio::test]
async fn two_rechecks_at_once_keep_both_answers() {
    let (db, _dir) =
        page("The alarm is armed every night. The alarm is not armed on Sundays.").await;
    let units = crate::authorship::sentence_units(BODY);
    let judge = Reader::new("both");
    let one =
        |at: usize| crate::sentences::recheck_sentence(&db, "p", &units[at].hash, Some(&judge));
    let (first, second) = tokio::join!(one(0), one(1));
    first.unwrap();
    second.unwrap();
    assert_eq!(statuses(&db).await, ["verified", "verified"]);
}

#[tokio::test]
async fn a_model_that_may_not_decide_changes_nothing() {
    let (db, _dir) = page("The alarm is armed every night, not on Sundays.").await;
    let on_device = Reader {
        backend: LlmBackend::OnDevice,
        ..Reader::new("local")
    };
    let agrees = Reader {
        agrees: true,
        ..Reader::new("agrees")
    };
    for judge in [on_device, agrees] {
        check(&db, &judge).await;
        assert_eq!(statuses(&db).await, ["unevaluated", "unevaluated"]);
    }
}

#[tokio::test]
async fn a_late_answer_does_not_land_on_changed_sources() {
    let (db, _dir) = page("The alarm is armed every night, not on Sundays.").await;
    let judge = Reader {
        meanwhile: Some(&db),
        ..Reader::new("meanwhile")
    };
    let late = check(&db, &judge).await;
    assert!(
        late.iter()
            .all(|done| matches!(done, Err(WenlanError::Conflict(_)))),
        "{late:?}"
    );
    assert_eq!(statuses(&db).await, ["unevaluated", "unevaluated"]);
}

#[tokio::test]
async fn a_check_an_earlier_version_made_from_words_is_put_back() {
    let (db, _dir) = page("The alarm is armed every night, not on Sundays.").await;
    db.execute_batch_for_test(
        "UPDATE pages SET citations = replace(citations, '\"unevaluated\"', '\"verified\"')",
    )
    .await;
    assert_eq!(statuses(&db).await, ["verified", "verified"]);
    assert_eq!(db.uncheck_word_matches().await.unwrap(), 1);
    assert_eq!(statuses(&db).await, ["unevaluated", "unevaluated"]);
    assert_eq!(db.uncheck_word_matches().await.unwrap(), 0);
}
