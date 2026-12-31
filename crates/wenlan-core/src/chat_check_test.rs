// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::events::NoopEmitter;
use std::sync::Arc;

async fn test_db() -> (MemoryDB, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let db = MemoryDB::new(&dir.path().join("test.db"), Arc::new(NoopEmitter))
        .await
        .unwrap();
    (db, dir)
}

async fn insert_decision(
    db: &MemoryDB,
    source_id: &str,
    content: &str,
    fields: Option<&str>,
    space: Option<&str>,
) {
    let conn = db.test_primary_session().await;
    conn.execute(
        "INSERT INTO memories (
            id, content, source, source_id, title, chunk_index, last_modified,
            chunk_type, memory_type, space, source_agent, confidence,
            confirmed, word_count, enrichment_status, quality, is_recap,
            supersede_mode, stability, structured_fields
         )
         VALUES (
            ?1, ?2, 'memory', ?1, ?3, 0, ?4, 'document', 'decision',
            ?5, 'test', 0.9, 1, 8, 'enriched', 'high', 0,
            'archive', 'learned', ?6
         )",
        libsql::params![
            source_id,
            content,
            content.chars().take(40).collect::<String>(),
            1_760_000_000i64,
            space.unwrap_or(crate::db::UNFILED_SPACE_ID).to_string(),
            fields.map(str::to_string),
        ],
    )
    .await
    .unwrap();
}

fn noon() -> DateTime<Local> {
    Local
        .with_ymd_and_hms(2026, 10, 31, 12, 0, 0)
        .single()
        .unwrap()
}

#[test]
fn sentences_skip_code_and_list_markers() {
    let reply =
        "First point. Second point!\n- a bullet item here\n```\nuse neo4j;\n```\n短句。另一句";
    assert_eq!(
        split_sentences(reply),
        vec![
            "First point.",
            "Second point!",
            "a bullet item here",
            "短句。",
            "另一句"
        ]
    );
    assert!(split_sentences("").is_empty());
}

#[test]
fn history_entry_has_the_spec_shape_and_a_valid_crc() {
    let entry = reminder_history_entry(ReminderEntry {
        seq: 7,
        at: Utc
            .with_ymd_and_hms(2026, 10, 31, 4, 0, 0)
            .single()
            .unwrap(),
        session: Some("claude-code:abc"),
        target_id: "mem_1",
        version: 2,
        text: "Earlier decision",
        data: serde_json::json!({"k": 1}),
    });
    for key in [
        "seq", "ts", "tx", "actor", "op", "target", "version", "why", "text", "data", "crc",
    ] {
        assert!(entry.get(key).is_some(), "missing {key}");
    }
    assert_eq!(entry["op"], "chat.reminder");
    assert_eq!(entry["seq"], 7);
    assert_eq!(entry["ts"], "2026-10-31T04:00:00.000Z");
    assert_eq!(entry["actor"]["kind"], "system");
    assert_eq!(entry["actor"]["agent"], "claude-code");
    assert_eq!(entry["actor"]["session"], "claude-code:abc");
    assert_eq!(
        entry["target"],
        serde_json::json!({"type": "memory", "id": "mem_1"})
    );
    let mut without = entry.clone();
    let crc = without
        .as_object_mut()
        .unwrap()
        .remove("crc")
        .unwrap()
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        crc,
        format!("{:08x}", crc32(without.to_string().as_bytes()))
    );
}

#[test]
fn crc32_matches_the_ieee_check_value() {
    assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
}

#[test]
fn reminder_text_follows_the_decision_language() {
    assert_eq!(
        reminder_text("Use libSQL.", "2026-10-12", "wenlan://memory/m"),
        "Earlier decision (2026-10-12): Use libSQL. wenlan://memory/m"
    );
    assert_eq!(
        reminder_text("用 libSQL。", "2026-10-12", "wenlan://page/p"),
        "之前的決定（2026-10-12）：用 libSQL。 wenlan://page/p"
    );
}

#[tokio::test]
async fn a_conflicting_reply_gets_one_logged_reminder_with_its_source() {
    let (db, _dir) = test_db().await;
    insert_decision(
        &db,
        "mem_storage",
        "Use libSQL instead of a dedicated graph database.",
        Some(r#"{"decision":"Use libSQL instead of a dedicated graph database","context":"entity storage","date":"2026-10-12"}"#),
        None,
    )
    .await;
    let reply = "Sure. Let's switch to a dedicated graph database for the entity store.";
    let response = check_against_decisions(
        &db,
        reply,
        Some("claude-code:s1"),
        &ReadScope::Global,
        noon(),
    )
    .await
    .unwrap();
    assert_eq!(response.skipped, None);
    assert_eq!(response.reminders.len(), 1, "{response:?}");
    let reminder = &response.reminders[0];
    assert_eq!(reminder.decided_on, "2026-10-12");
    assert_eq!(reminder.source.memory_id, "mem_storage");
    assert_eq!(reminder.source.link, "wenlan://memory/mem_storage");
    assert!(reminder.text.contains("2026-10-12"));
    assert!(reminder.text.contains("wenlan://memory/mem_storage"));
    assert!(reminder.reply_excerpt.contains("graph database"));
    assert_eq!(response.remaining_today, CHAT_REMINDER_DAILY_CAP - 1);

    let entries = db.list_chat_reminder_entries().await.unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["op"], "chat.reminder");
    assert_eq!(entries[0]["seq"], reminder.seq);
    assert_eq!(entries[0]["target"]["id"], "mem_storage");
    assert_eq!(entries[0]["data"]["source"]["memory_id"], "mem_storage");

    // The same decision is not repeated in the same session that day.
    let again = check_against_decisions(
        &db,
        reply,
        Some("claude-code:s1"),
        &ReadScope::Global,
        noon(),
    )
    .await
    .unwrap();
    assert!(again.reminders.is_empty());
    // Another session still hears about it.
    let other = check_against_decisions(
        &db,
        reply,
        Some("claude-code:s2"),
        &ReadScope::Global,
        noon(),
    )
    .await
    .unwrap();
    assert_eq!(other.reminders.len(), 1);
}

/// UX-CHAT-2: a reply with nothing to do with earlier decisions says nothing.
#[tokio::test]
async fn ux_chat_2_an_unrelated_or_agreeing_reply_is_silent_and_logs_nothing() {
    let (db, _dir) = test_db().await;
    insert_decision(
        &db,
        "mem_storage",
        "Use libSQL instead of a dedicated graph database.",
        None,
        None,
    )
    .await;
    for reply in [
        "I fixed the typo in the README.",
        "We keep using libSQL for the entity store.",
    ] {
        let response = check_against_decisions(&db, reply, None, &ReadScope::Global, noon())
            .await
            .unwrap();
        assert!(response.reminders.is_empty(), "{reply}: {response:?}");
        assert_eq!(response.skipped, None);
    }
    assert!(db.list_chat_reminder_entries().await.unwrap().is_empty());
    let empty = check_against_decisions(&db, "  ", None, &ReadScope::Global, noon())
        .await
        .unwrap();
    assert_eq!(empty.skipped, Some(ChatCheckSkipped::Empty));
}

/// UX-CHAT-2: at most five reminders a day.
#[tokio::test]
async fn ux_chat_2_at_most_five_reminders_a_day_counted_from_the_log() {
    assert_eq!(CHAT_REMINDER_DAILY_CAP, 5);
    let (db, _dir) = test_db().await;
    for i in 0..7 {
        insert_decision(
            &db,
            &format!("mem_{i}"),
            &format!("Use libSQL instead of graphstore{i}."),
            None,
            None,
        )
        .await;
    }
    let reply = (0..7)
        .map(|i| format!("Let's switch to graphstore{i}."))
        .collect::<Vec<_>>()
        .join(" ");
    let first = check_against_decisions(
        &db,
        &reply,
        Some("claude-code:a"),
        &ReadScope::Global,
        noon(),
    )
    .await
    .unwrap();
    assert_eq!(first.reminders.len(), CHAT_REMINDER_DAILY_CAP as usize);
    assert_eq!(first.remaining_today, 0);
    let capped = check_against_decisions(
        &db,
        &reply,
        Some("claude-code:b"),
        &ReadScope::Global,
        noon(),
    )
    .await
    .unwrap();
    assert!(capped.reminders.is_empty());
    assert_eq!(capped.skipped, Some(ChatCheckSkipped::DailyCap));
    // The next local day starts a fresh count.
    let tomorrow = noon() + chrono::Duration::days(1);
    let next_day = check_against_decisions(
        &db,
        &reply,
        Some("claude-code:b"),
        &ReadScope::Global,
        tomorrow,
    )
    .await
    .unwrap();
    assert_eq!(next_day.reminders.len(), CHAT_REMINDER_DAILY_CAP as usize);
    let seqs: Vec<i64> = db
        .list_chat_reminder_entries()
        .await
        .unwrap()
        .iter()
        .map(|e| e["seq"].as_i64().unwrap())
        .collect();
    assert_eq!(seqs, (1..=10).collect::<Vec<_>>());
}

#[tokio::test]
async fn decisions_outside_the_scope_are_not_used() {
    let (db, _dir) = test_db().await;
    insert_decision(
        &db,
        "mem_work",
        "Use libSQL instead of a dedicated graph database.",
        None,
        Some("work"),
    )
    .await;
    let reply = "Let's switch to a dedicated graph database.";
    let other = check_against_decisions(
        &db,
        reply,
        None,
        &ReadScope::Space("someone-else".into()),
        noon(),
    )
    .await
    .unwrap();
    assert!(other.reminders.is_empty());
    let inside =
        check_against_decisions(&db, reply, None, &ReadScope::Space("work".into()), noon())
            .await
            .unwrap();
    assert_eq!(inside.reminders.len(), 1);
}

#[tokio::test]
async fn context_returns_the_decisions_a_prompt_touches() {
    let (db, _dir) = test_db().await;
    insert_decision(
        &db,
        "mem_storage",
        "Use libSQL instead of a dedicated graph database for entity storage.",
        None,
        None,
    )
    .await;
    insert_decision(
        &db,
        "mem_css",
        "Use Tailwind for styling the desktop app.",
        None,
        None,
    )
    .await;
    let decisions = decision_context(
        &db,
        "Should the entity storage move to a graph database?",
        &ReadScope::Global,
    )
    .await
    .unwrap();
    assert_eq!(decisions.len(), 1, "{decisions:?}");
    assert_eq!(decisions[0].source.memory_id, "mem_storage");
    let block = context_block(&decisions, &[], None);
    assert!(block.starts_with("Past decisions in Wenlan"));
    assert!(block.contains("wenlan://memory/mem_storage"));
    assert!(decision_context(&db, "hello there", &ReadScope::Global)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(context_block(&[], &[], None), "");
}

fn hit(source_id: &str, content: &str, score: f32) -> SearchResult {
    SearchResult {
        id: source_id.to_string(),
        content: content.to_string(),
        source: "memory".to_string(),
        source_id: source_id.to_string(),
        title: String::new(),
        score,
        ..Default::default()
    }
}

#[test]
fn ux_mem_8_fact_floor_by_shared_words_keeps_order_and_the_most() {
    let prompt = "Why does the sidecar build fail on Windows runners?";
    let hits = vec![
        hit(
            "a",
            "The sidecar build needs the Windows SDK on runners.",
            0.9,
        ),
        hit("b", "Tailwind styles the desktop app.", 0.8),
        hit(
            "a",
            "The sidecar build needs the Windows SDK on runners.",
            0.7,
        ),
        hit("c", "Windows runners cache the sidecar between jobs.", 0.6),
        hit("d", "Sidecar builds are signed on Windows runners.", 0.5),
    ];
    let words = |shared_words| FactFloor {
        score: 0.0,
        shared_words,
    };
    let picked: Vec<&str> = pick_facts(prompt, &hits, words(2), 2)
        .into_iter()
        .map(|h| h.source_id.as_str())
        .collect();
    // Best first, one per memory, no unrelated hit, at most the max.
    assert_eq!(picked, vec!["a", "c"]);
    assert!(pick_facts("hello", &hits, words(1), 5).is_empty());
}

#[test]
fn ux_mem_8_a_fact_must_pass_both_bars() {
    let prompt = "Why does the sidecar build fail on Windows runners?";
    let hits = vec![
        // Shares words but scores low: a small Space's noise or a weak match.
        hit("low", "The sidecar build on Windows runners is slow.", 0.1),
        // Scores high but shares no words with the prompt.
        hit("off", "Tailwind styles the desktop app.", 0.9),
        hit(
            "both",
            "The sidecar build on Windows runners needs the SDK.",
            0.3,
        ),
    ];
    let picked: Vec<&str> = pick_facts(prompt, &hits, FACT_FLOOR, FACTS_PER_PROMPT)
        .into_iter()
        .map(|h| h.source_id.as_str())
        .collect();
    assert_eq!(picked, vec!["both"]);
}

#[test]
fn ux_mem_8_fact_floor_by_score_and_only_current_memories() {
    let mut page = hit("page_1", "sidecar windows", 0.95);
    page.source = "page".to_string();
    let mut replaced = hit("old", "sidecar windows", 0.9);
    replaced.is_archived = true;
    let hits = vec![
        page,
        replaced,
        hit("a", "anything", 0.6),
        hit("b", "anything", 0.4),
        hit("c", "anything", f32::NAN),
    ];
    let floor = FactFloor {
        score: 0.5,
        shared_words: 0,
    };
    let picked: Vec<&str> = pick_facts("sidecar windows", &hits, floor, 10)
        .into_iter()
        .map(|h| h.source_id.as_str())
        .collect();
    assert_eq!(picked, vec!["a"]);
}

async fn store_fact(db: &MemoryDB, source_id: &str, content: &str, space: Option<&str>) {
    store_fact_at(db, source_id, content, space, 1_760_000_000).await;
}

async fn store_fact_at(
    db: &MemoryDB,
    source_id: &str,
    content: &str,
    space: Option<&str>,
    last_modified: i64,
) {
    db.upsert_documents(vec![wenlan_types::sources::RawDocument {
        source: "memory".to_string(),
        source_id: source_id.to_string(),
        title: content.chars().take(40).collect(),
        content: content.to_string(),
        last_modified,
        memory_type: Some("fact".to_string()),
        space: space.map(str::to_string),
        confirmed: Some(true),
        enrichment_status: "enriched".to_string(),
        supersede_mode: "archive".to_string(),
        ..Default::default()
    }])
    .await
    .unwrap();
}

/// The bar is an absolute score, so the reminder reads recall's ranking with
/// the place constant the bar was measured on, not search's own.
#[tokio::test]
async fn ux_mem_8_the_bar_keeps_the_scoring_it_was_measured_on() {
    let (db, _dir) = test_db().await;
    let work = ReadScope::Space("work".into());
    for (id, text) in [
        (
            "first",
            "The sidecar build on Windows runners needs the SDK.",
        ),
        ("second", "Windows runners keep the sidecar build cache."),
    ] {
        // Saved now, so that only the place constant sets the scores apart.
        let now = chrono::Utc::now().timestamp();
        store_fact_at(&db, id, text, Some("work"), now).await;
    }
    let prompt = "Why does the sidecar build on Windows runners need the SDK?";
    let scoring = reminder_scoring();
    assert_eq!((scoring.rrf_k, scoring.settled_aging), (60.0, 0.01));
    // The same but for the place constant.
    let own_place = SearchScoringConfig {
        rrf_k: SearchScoringConfig::default().rrf_k,
        ..scoring.clone()
    };
    let mut lowest = Vec::new();
    for scoring in [Some(&scoring), Some(&own_place)] {
        let hits = db
            .search_memory(prompt, 10, None, &work, None, None, None, scoring)
            .await
            .unwrap();
        assert_eq!(hits.len(), 2);
        lowest.push(hits[1].score);
    }
    assert!(lowest[0] > lowest[1], "{lowest:?}");
    let floor = FactFloor {
        score: (lowest[0] + lowest[1]) / 2.0,
        ..FACT_FLOOR
    };
    let facts = fact_context(&db, prompt, &work, &HashSet::new(), floor, FACTS_PER_PROMPT)
        .await
        .unwrap();
    assert_eq!(facts.len(), 2, "{facts:?}");
}

/// The measured bar with no score floor: recall's score in a library of a
/// few memories is far below one on a real library (one match scores about
/// 0.004), so these tests check the plumbing, and the word bar, not the score.
const PLUMBING: FactFloor = FactFloor {
    score: 0.0,
    ..FACT_FLOOR
};

#[tokio::test]
async fn ux_mem_8_facts_come_from_the_projects_space_only_and_never_held_or_forgotten() {
    let (db, _dir) = test_db().await;
    let work = ReadScope::Space("work".into());
    store_fact(
        &db,
        "mem_sidecar",
        "The sidecar build on Windows runners needs the Windows SDK installed.",
        Some("work"),
    )
    .await;
    store_fact(
        &db,
        "mem_held",
        "The sidecar build on Windows runners uses the old SDK path.",
        Some("work"),
    )
    .await;
    store_fact(
        &db,
        "mem_gone",
        "The sidecar build on Windows runners is skipped on Fridays.",
        Some("work"),
    )
    .await;
    store_fact(
        &db,
        "mem_other",
        "The sidecar build on Windows runners in the other project uses MSVC.",
        Some("other"),
    )
    .await;
    store_fact(
        &db,
        "mem_unsorted",
        "The sidecar build on Windows runners was slow last week.",
        None,
    )
    .await;
    db.hold_memory("mem_held", "a tool's note says otherwise", 1_760_000_100)
        .await
        .unwrap();
    db.forget_memory("mem_gone", "test", "forgotten in a test")
        .await
        .unwrap();

    let prompt = "Why does the sidecar build fail on the Windows runners?";
    let facts = fact_context(
        &db,
        prompt,
        &work,
        &HashSet::new(),
        PLUMBING,
        FACTS_PER_PROMPT,
    )
    .await
    .unwrap();
    let ids: Vec<&str> = facts.iter().map(|f| f.source.memory_id.as_str()).collect();
    assert_eq!(ids, vec!["mem_sidecar"], "{facts:?}");
    assert!(facts[0].fact.contains("Windows SDK"));
    assert_eq!(facts[0].source.link, "wenlan://memory/mem_sidecar");

    // A memory already handed out in the same answer is not given twice.
    let shown: HashSet<String> = ["mem_sidecar".to_string()].into();
    assert!(
        fact_context(&db, prompt, &work, &shown, PLUMBING, FACTS_PER_PROMPT)
            .await
            .unwrap()
            .is_empty()
    );
    // With no Space, or only the unsorted memories, the project is unknown
    // and no fact is handed out (UX-MEM-6).
    for scope in [ReadScope::Global, ReadScope::Uncategorized] {
        assert!(fact_context(
            &db,
            prompt,
            &scope,
            &HashSet::new(),
            PLUMBING,
            FACTS_PER_PROMPT
        )
        .await
        .unwrap()
        .is_empty());
    }
    // Nothing that passes the bar gives nothing.
    assert!(fact_context(
        &db,
        "Rename the helper.",
        &work,
        &HashSet::new(),
        PLUMBING,
        FACTS_PER_PROMPT,
    )
    .await
    .unwrap()
    .is_empty());

    let block = context_block(&[], &facts, None);
    assert_eq!(
        block,
        "Wenlan remembers (from your earlier work):\n\
         - The sidecar build on Windows runners needs the Windows SDK installed. \
         (wenlan://memory/mem_sidecar)\n"
    );

    // One that only says what the person asked is not remembered as so.
    {
        let conn = db.test_primary_session().await;
        let mark = "UPDATE memories SET is_open_question = 1 WHERE source_id = 'mem_sidecar'";
        conn.execute(mark, ()).await.unwrap();
    }
    let none = HashSet::new();
    let facts = fact_context(&db, prompt, &work, &none, PLUMBING, FACTS_PER_PROMPT).await;
    assert!(facts.unwrap().is_empty());
    // An edit makes it what the person says.
    let said = "The sidecar build fails on Windows runners without the Windows SDK.";
    db.update_memory("mem_sidecar", said).await.unwrap();
    let facts = fact_context(&db, prompt, &work, &none, PLUMBING, FACTS_PER_PROMPT).await;
    assert_eq!(facts.unwrap().len(), 1);
}

#[test]
fn ux_mem_8_a_word_matches_without_its_ending() {
    for (word, expected) in [
        ("rules", "rul"),
        ("rule", "rul"),
        ("ruled", "rul"),
        ("shipping", "ship"),
        ("installed", "install"),
        ("class", "class"),
        ("used", "used"),
        ("python3", "python3"),
        ("規則", "規則"),
    ] {
        assert_eq!(stem(word), expected, "{word}");
    }
}

async fn heron_space(db: &MemoryDB, notes: usize) {
    for n in 0..notes {
        let text = format!("Lunch note number {n}: the team ordered soup.");
        store_fact(db, &format!("n{n}"), &text, Some("work")).await;
    }
    for (id, text, space) in [
        ("port", "Heron staging listens on port 4100.", "work"),
        (
            "three",
            "Three committees agree on 發布前先跑測試。",
            "work",
        ),
        ("name", "ПРОЕКТ Heron rules.", "work"),
        ("glued", "在Zebra上部署。", "work"),
        ("home", "Heron rules elsewhere.", "home"),
    ] {
        store_fact(db, id, text, Some(space)).await;
    }
}

#[tokio::test]
async fn ux_mem_8_words_are_counted_in_the_projects_space() {
    let (db, _dir) = test_db().await;
    let work = ReadScope::Space("work".into());
    heron_space(&db, 0).await;
    assert_eq!(db.memories_holding(&work, None).await.unwrap(), 4);
    for (word, held) in [
        ("heron", 2),
        ("rule", 1),
        ("three", 1),
        ("agree", 1),
        ("проект", 1),
        ("發布", 1),
        ("zebra", 0),
        ("nothing", 0),
    ] {
        let found = db.memories_holding(&work, Some(&stem(word))).await.unwrap();
        assert_eq!(found, held, "{word}");
    }
    // Held by all, by few, and not found by the index.
    assert_eq!(word_rarity(1000, 1000), 0.0);
    assert!(word_rarity(1000, 3) > 5.0);
    assert_eq!(word_rarity(1000, 0), 0.0);
}

/// In a Space large enough to tell, two rare words and a close meaning are
/// enough; one shared name or an unrelated memory is not. A smaller Space keeps
/// the older bar.
#[tokio::test]
async fn ux_mem_8_in_a_larger_space_rare_words_and_a_close_meaning_count() {
    let work = ReadScope::Space("work".into());
    let prompt = "Heron staging listens on which port?";
    for (notes, expected) in [(40, Some(vec!["port"])), (5, None)] {
        let (db, _dir) = test_db().await;
        heron_space(&db, notes).await;
        let hits = vec![
            hit("n1", "Lunch note number 1: the team ordered soup.", 0.4),
            hit("name", "ПРОЕКТ Heron rules.", 0.3),
            hit("port", "Heron staging listens on port 4100.", 0.1),
            hit("port", "Heron staging listens on port 4100.", 0.09),
        ];
        let picked = pick_near_facts(&db, prompt, &work, &hits, FACTS_PER_PROMPT)
            .await
            .unwrap();
        let ids = picked.map(|p| p.iter().map(|h| h.source_id.as_str()).collect::<Vec<_>>());
        assert_eq!(ids, expected);
    }
}

/// A long memory comes with its point, though it opens with other things.
#[tokio::test]
async fn ux_mem_8_a_long_memory_shows_the_part_that_matters() {
    let (db, _dir) = test_db().await;
    let work = ReadScope::Space("work".into());
    let opening = "The team met on Monday and went through the list of open items. ".repeat(5);
    let long =
        format!("{opening}Project Heron v0.14.2 keeps staging on http://127.0.0.1:4100/ today.");
    store_fact(&db, "long", &long, Some("work")).await;
    let memories = db
        .get_memories_by_source_ids_scoped(&["long".to_string()], &work)
        .await
        .unwrap();
    let text = fact_text(&memories[0], "Where does Heron staging run?");
    assert_eq!(
        text,
        "… Project Heron v0.14.2 keeps staging on http://127.0.0.1:4100/ today."
    );
    let text = fact_text(&memories[0], "Something else entirely?");
    assert!(text.starts_with("The team met on Monday"), "{text}");
}

#[test]
fn ux_mem_8_the_word_index_is_asked_for_every_form() {
    let forms = word_forms("rul");
    for form in ["rule", "rules", "ruled", "ruling"] {
        assert!(forms.contains(&form.to_string()), "{form}: {forms:?}");
    }
    assert!(word_forms("ship").contains(&"shipping".to_string()));
    for word in [
        "used", "three", "agree", "coffee", "class", "code", "proces",
    ] {
        assert!(
            word_forms(&stem(word)).contains(&word.to_string()),
            "{word}"
        );
    }
}

/// Every AI tool Wenlan has a name for can be credited; the two note apps are none.
#[test]
fn ux_chat_36_every_ai_tool_wenlan_names_can_be_credited() {
    for (id, _) in crate::db::KNOWN_CLIENTS {
        let named = wenlan_types::saved_from::ai_tool_name(id).is_some();
        assert_eq!(named, !matches!(*id, "logseq" | "obsidian"), "{id}");
    }
}

/// The facts and decisions that come with a request carry the credit too.
#[test]
fn ux_chat_36_facts_with_a_request_name_the_other_ai_tool() {
    let source = DecisionSource {
        memory_id: "mem_price".into(),
        memory_version: 1,
        page: None,
        link: "wenlan://memory/mem_price".into(),
        saved_by: Some("codex-mcp-client".into()),
    };
    let facts = [RememberedFact {
        fact: "The hosted plan is $18 a month.".into(),
        source: source.clone(),
    }];
    let decisions = [PastDecision {
        decided: "The hosted plan is $18 a month.".into(),
        decided_on: "2026-12-28".into(),
        source,
    }];
    for (decisions, facts) in [(&decisions[..], &[][..]), (&[][..], &facts[..])] {
        let block = context_block(decisions, facts, Some("claude-code"));
        assert!(
            block.contains("(wenlan://memory/mem_price) [saved from Codex]\n")
                && block.contains(SAVED_FROM_NOTE),
            "{block}"
        );
        // Codex's own, or a request that names no AI tool.
        for caller in [Some("codex"), None] {
            let block = context_block(decisions, facts, caller);
            assert!(!block.contains("saved from"), "{block}");
        }
    }
}
