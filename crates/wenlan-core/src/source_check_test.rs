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
    /// What it says is wrong with a sentence it did not find in its source.
    problem: &'static str,
    /// A source of the page changes while the reader is reading.
    meanwhile: Option<&'a MemoryDB>,
}

impl Reader<'_> {
    pub(crate) fn new(name: &'static str) -> Self {
        Self {
            name,
            backend: LlmBackend::Api,
            agrees: false,
            problem: "different",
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
        if request.system_prompt.as_deref() == Some(SECOND_PROMPT) {
            return Ok(serde_json::json!({"problem": self.problem}).to_string());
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

#[tokio::test]
async fn a_lost_citation_waits_again_after_an_inconclusive_read() {
    let (db, _dir) =
        page("The alarm is armed every night. The alarm is not armed on Sundays.").await;
    let mut citations = db.get_page("p").await.unwrap().unwrap().citations;
    citations[0].disproven = true;
    citations[0].checked_by = Some("earlier/model".into());
    citations[0].status = "unverified".into();
    citations[1].checked_by = Some("earlier/model".into());
    db.set_page_citations("p", Some(&serde_json::to_string(&citations).unwrap()))
        .await
        .unwrap();
    let (asked, questions) = claim(&db, "p").await.unwrap().unwrap();
    assert_eq!(questions.len(), PROBES.len() + 1);
    let quote = |text: &str, backed: bool| {
        serde_json::json!({
            "facts": [{"fact": "f", "quote": if backed { text } else { "NONE" }}],
            "backed": backed
        })
        .to_string()
    };
    let mut answers: Vec<Vec<String>> = PROBES
        .iter()
        .map(|(_, source, backed)| vec![quote(source, *backed)])
        .collect();
    answers.push(vec![quote("", false), r#"{"problem":"none"}"#.into()]);
    let replies: Vec<Vec<&str>> = answers
        .iter()
        .map(|a| a.iter().map(String::as_str).collect())
        .collect();
    land(&db, "p", &asked, &replies, "codex").await.unwrap();
    let mut stored = db.get_page("p").await.unwrap().unwrap().citations;
    assert!(stored[0].disproven);
    assert_eq!(
        stored[0].checked_by.as_deref(),
        Some(format!("{UNSETTLED}/{}", chrono::Utc::now().date_naive()).as_str())
    );
    assert!(!waits(&stored[0]));
    assert!(claim(&db, "p").await.unwrap().is_none());
    stored[0].checked_by = Some(format!(
        "{UNSETTLED}/{}",
        chrono::Utc::now().date_naive().pred_opt().unwrap()
    ));
    assert!(waits(&stored[0]));
    db.set_page_citations("p", Some(&serde_json::to_string(&stored).unwrap()))
        .await
        .unwrap();
    let (asked, questions) = claim(&db, "p").await.unwrap().unwrap();
    assert_eq!(questions.len(), PROBES.len() + 1);
    answers[PROBES.len()][1] = r#"{"problem":"different"}"#.into();
    let replies: Vec<Vec<&str>> = answers
        .iter()
        .map(|a| a.iter().map(String::as_str).collect())
        .collect();
    land(&db, "p", &asked, &replies, "codex").await.unwrap();
    let read = db.get_page("p").await.unwrap().unwrap();
    assert!(read.citations[0].disproven);
    assert!(!waits(&read.citations[0]));
    assert!(waiting_citations(&db, &read).await.unwrap().is_empty());
    db.update_memory("alarm", "The alarm is armed every night and on Sundays.")
        .await
        .unwrap();
    let read = db.get_page("p").await.unwrap().unwrap();
    assert!(waiting_citations(&db, &read).await.unwrap().contains(&0));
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

    // A "no" nobody can give a reason for marks nothing.
    let unsure = Reader {
        problem: "none",
        ..Reader::new("unsure")
    };
    check(&db, &unsure).await;
    assert_eq!(statuses(&db).await, ["verified", "unevaluated"]);

    check(&db, &Reader::new("honest")).await;
    assert_eq!(statuses(&db).await, ["verified", "unverified"]);
    let stored = db.get_page("p").await.unwrap().unwrap().citations;
    let by = stored[0].checked_by.as_deref();
    assert_eq!(by, Some("honest/source-quotes-v2"));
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

/// Answer a Steep claim's questions with `judge` and hand them back.
async fn steep(db: &MemoryDB, judge: &Reader<'_>) -> String {
    use crate::read_scope::ReadScope;
    let claim = crate::steep::claim(db, "p", &ReadScope::Global, None)
        .await
        .unwrap();
    let mut answers = Vec::new();
    let first = claim.judge_instructions.clone().unwrap();
    for check in &claim.code_checks {
        for system in [first.as_str(), SECOND_PROMPT] {
            let answer = judge
                .generate(LlmRequest {
                    system_prompt: Some(system.into()),
                    user_prompt: check.prompt.clone(),
                    max_tokens: MAX_ANSWER_TOKENS,
                    temperature: 0.0,
                    label: None,
                    timeout_secs: None,
                })
                .await
                .unwrap();
            let found = answer.contains("\"backed\":true");
            answers.push(wenlan_types::steep::SteepCodeAnswer { n: check.n, answer });
            if found {
                break;
            }
        }
    }
    let token = claim.token.unwrap();
    crate::steep::commit(db, &token, "judge", None, &answers, None, Some("codex"))
        .await
        .unwrap()
        .judged
        .unwrap()
}

/// Pages waiting for steep, and those of them only waiting for a check.
async fn waiting(db: &MemoryDB) -> (u32, u32) {
    let scope = crate::read_scope::ReadScope::Global;
    let list = crate::steep::list_work(db, &scope, |_| true, 20, None, true)
        .await
        .unwrap();
    assert_eq!(list.items.len() as u32, list.total + list.to_check);
    (list.total, list.to_check)
}

#[tokio::test]
async fn steep_has_the_ai_tool_read_the_sources_of_new_pages() {
    let (db, _dir) =
        page("The alarm is armed every night. The alarm is armed on Sundays, not only weekdays.")
            .await;
    // Saved before this version first ran: the old library waits for a person.
    db.uncheck_word_matches().await.unwrap();
    assert_eq!(waiting(&db).await, (0, 0));

    db.execute_batch_for_test("UPDATE pages SET last_compiled = '9999-01-01T00:00:00+00:00'")
        .await;
    assert_eq!(waiting(&db).await, (0, 1), "new, but not out of date");

    let agrees = Reader {
        agrees: true,
        ..Reader::new("agrees")
    };
    assert!(steep(&db, &agrees).await.starts_with("nothing"));
    assert_eq!(statuses(&db).await, ["unevaluated", "unevaluated"]);

    let said = steep(&db, &Reader::new("honest")).await;
    assert!(said.starts_with("1 confirmed by their source, 1 not confirmed"));
    assert_eq!(statuses(&db).await, ["verified", "unverified"]);
    let stored = db.get_page("p").await.unwrap().unwrap().citations;
    assert_eq!(
        stored[0].checked_by.as_deref(),
        Some("codex/source-quotes-v2")
    );
    assert_eq!(waiting(&db).await, (0, 0));

    // Not sharing its source's words is no reading either.
    let words = "UPDATE pages SET citations = replace(citations, '\"checked_by\"', '\"was\"')";
    db.execute_batch_for_test(words).await;
    assert_eq!(waiting(&db).await, (0, 1));
}

#[tokio::test]
async fn an_answer_that_cannot_be_read_is_not_asked_again_on_every_steep() {
    let (db, _dir) =
        page("The alarm is armed every night. The alarm is not armed on Sundays.").await;
    let (asked, questions) = claim(&db, "p").await.unwrap().unwrap();
    assert_eq!(questions.len(), PROBES.len() + 2);
    let quote = |sentence: &str, yes: bool| {
        let quote = if yes { sentence } else { "NONE" };
        serde_json::json!({"facts": [{"fact": "f", "quote": quote}], "backed": yes}).to_string()
    };
    let mut answers: Vec<String> = PROBES
        .iter()
        .map(|(_, source, backed)| quote(source, *backed))
        .collect();
    // A "no" without a second reading, and nothing for the last sentence.
    answers.push(quote("The alarm is armed every night.", false));
    let answers: Vec<Vec<&str>> = answers.iter().map(|text| vec![text.as_str()]).collect();
    land(&db, "p", &asked, &answers, "codex").await.unwrap();
    assert_eq!(statuses(&db).await, ["unevaluated", "unevaluated"]);
    // The unanswered one is asked again, the unreadable one is not.
    let (_, questions) = claim(&db, "p").await.unwrap().unwrap();
    assert_eq!(questions.len(), PROBES.len() + 1);
}
