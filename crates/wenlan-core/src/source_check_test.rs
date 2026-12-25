// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::events::NoopEmitter;
use crate::llm_provider::LlmBackend;
use std::sync::Arc;

/// A reader that finds a sentence in its source only word for word.
pub(crate) struct Reader {
    pub(crate) name: &'static str,
}

#[async_trait::async_trait]
impl LlmProvider for Reader {
    async fn generate(&self, request: LlmRequest) -> Result<String, LlmError> {
        let (sentence, source) = request
            .user_prompt
            .strip_prefix("SENTENCE:\n")
            .and_then(|rest| rest.split_once("\n\nSOURCE:\n"))
            .expect("the asked-for prompt");
        let sentence = sentence.trim_end_matches('.');
        let quote = if source.contains(sentence) {
            sentence
        } else {
            "NONE"
        };
        let backed = quote != "NONE";
        Ok(
            serde_json::json!({"facts": [{"fact": sentence, "quote": quote}], "backed": backed})
                .to_string(),
        )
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
        LlmBackend::OnDevice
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

/// The words of a sentence and of its opposite are the same, so shared words
/// alone must never be shown as a check.
#[tokio::test]
async fn a_sentence_that_says_the_opposite_of_its_source_is_never_checked() {
    let (db, _dir) =
        page("The alarm is armed every night. The alarm is armed on Sundays, not only weekdays.")
            .await;
    assert_eq!(statuses(&db).await, ["unevaluated", "unevaluated"]);

    let judge = Reader { name: "honest" };
    let mut round = SourceCheckRound::default();
    while run_source_check_turn(&db, &judge, &mut round)
        .await
        .unwrap()
        != SourceCheckTurn::Idle
    {}
    assert_eq!(statuses(&db).await, ["verified", "unverified"]);
    let stored = db.get_page("p").await.unwrap().unwrap().citations;
    assert_eq!(
        stored[0].checked_by.as_deref(),
        Some("honest/source-quotes-v1")
    );
    assert!(!stored[1].disproven, "not confirmed is not wrong");
}

/// Says yes to everything, quoting the source it was shown.
struct Agrees;

#[async_trait::async_trait]
impl LlmProvider for Agrees {
    async fn generate(&self, request: LlmRequest) -> Result<String, LlmError> {
        let source = request.user_prompt.split("SOURCE:\n").last().unwrap();
        Ok(
            serde_json::json!({"facts": [{"fact": "f", "quote": source}], "backed": true})
                .to_string(),
        )
    }
    fn is_available(&self) -> bool {
        true
    }
    fn name(&self) -> &str {
        "agrees"
    }
    fn model_id(&self) -> String {
        "agrees".into()
    }
    fn backend(&self) -> LlmBackend {
        LlmBackend::OnDevice
    }
    fn kind(&self) -> &'static str {
        "test"
    }
}

#[tokio::test]
async fn a_model_that_backs_the_opposite_sentence_checks_nothing() {
    let (db, _dir) = page("The alarm is armed every night, not on Sundays.").await;
    let mut round = SourceCheckRound::default();
    while run_source_check_turn(&db, &Agrees, &mut round)
        .await
        .unwrap()
        != SourceCheckTurn::Idle
    {}
    assert_eq!(statuses(&db).await, ["unevaluated", "unevaluated"]);
}

/// Changes another citation while the model is reading.
struct Meanwhile<'a>(&'a MemoryDB);

#[async_trait::async_trait]
impl LlmProvider for Meanwhile<'_> {
    async fn generate(&self, request: LlmRequest) -> Result<String, LlmError> {
        self.0
            .execute_batch_for_test(
                "UPDATE pages SET source_revision = COALESCE(source_revision, 0) + 1",
            )
            .await;
        Reader { name: "meanwhile" }.generate(request).await
    }
    fn is_available(&self) -> bool {
        true
    }
    fn name(&self) -> &str {
        "meanwhile"
    }
    fn model_id(&self) -> String {
        "meanwhile".into()
    }
    fn backend(&self) -> LlmBackend {
        LlmBackend::OnDevice
    }
    fn kind(&self) -> &'static str {
        "test"
    }
}

#[tokio::test]
async fn a_late_answer_does_not_land_on_changed_sources() {
    let (db, _dir) = page("The alarm is armed every night, not on Sundays.").await;
    let mut round = SourceCheckRound::default();
    let late = check_page_sources(&db, "p", &Meanwhile(&db), None, &mut round).await;
    assert!(matches!(late, Err(WenlanError::Conflict(_))), "{late:?}");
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
