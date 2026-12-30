// SPDX-License-Identifier: Apache-2.0
//! Only a new decision, a corrected fact or an edited file updates a page.

use super::{more_pages, waits, Waits};
use crate::db::tests::test_db;
use crate::db::MemoryDB;
use crate::read_scope::ReadScope;

const FILE: &str = "folder::shop.md";
const FEE: &str = "Members pay by card every month.";
const REFUND: &str = "Refunds are paid out within 30 days.";

async fn save(db: &MemoryDB, id: &str, text: &str, kind: &str, replaces: Option<&str>) {
    db.upsert_documents(vec![crate::sources::RawDocument {
        source: "memory".into(),
        source_id: id.into(),
        title: id.into(),
        content: text.into(),
        last_modified: chrono::Utc::now().timestamp(),
        memory_type: Some(kind.into()),
        supersedes: replaces.map(Into::into),
        source_agent: (id == FILE).then(|| "folder".into()),
        ..Default::default()
    }])
    .await
    .unwrap();
}

/// A page written an hour ago from a file and a decision, both an hour old.
async fn shop(db: &MemoryDB) {
    save(db, FILE, &format!("{FEE}\n\n{REFUND}"), "fact", None).await;
    save(db, "color", "The shop color is green.", "decision", None).await;
    db.age_memories(7200).await;
    let then = (chrono::Utc::now() - chrono::Duration::hours(1)).to_rfc3339();
    let body = format!("{FEE}\n\n- {REFUND}\n\nThe shop color is green.\n");
    let sources = [FILE, "color"];
    db.insert_page("shop", "Shop", None, &body, None, None, &sources, &then)
        .await
        .unwrap();
}

async fn why(db: &MemoryDB) -> Option<Waits> {
    let page = db.get_page("shop").await.unwrap().unwrap();
    let now = waits(db, &page).await.unwrap();
    // Steep says the same, before any model reads a word.
    if page.stale_reason.is_some() {
        let global = ReadScope::Global;
        let claimed = crate::steep::claim(db, "shop", &global, None)
            .await
            .unwrap();
        assert_eq!(claimed.token.is_none(), now.is_some(), "{}", claimed.note);
        let list = crate::steep::list_work(db, &global, |_| true, 10, None, false)
            .await
            .unwrap();
        assert_eq!(list.items[0].needs_you, now.is_some());
        if let Some(waits) = now {
            assert_eq!(claimed.note, waits.why());
            assert_eq!(list.items[0].blocked_reason.as_deref(), Some(waits.why()));
        }
        if let Some(token) = claimed.token {
            db.steep_leases().release("shop", &token);
        }
    }
    now
}

#[tokio::test]
async fn ux_ask_10_a_page_whose_source_is_gone_stays_as_it_is() {
    for how in ["deleted", "forgotten", "held", "file deleted"] {
        let (db, _dir) = test_db().await;
        shop(&db).await;
        assert_eq!(why(&db).await, None);
        match how {
            "deleted" => db.delete_by_source_id("memory", "color").await.unwrap(),
            "file deleted" => db.delete_by_source_id("memory", FILE).await.unwrap(),
            "forgotten" => {
                db.forget_memory("color", "you", "").await.unwrap();
            }
            _ => {
                let now = chrono::Utc::now().timestamp();
                db.hold_memory("color", "contradicted", now).await.unwrap();
            }
        }
        assert_eq!(why(&db).await, Some(Waits::SourceGone), "{how}");
        // The gate opens only on purpose.
        assert!(!more_pages(&db).await.unwrap());
        super::open_all(&db).await;
        assert_eq!(why(&db).await, None, "{how}");
    }
}

#[tokio::test]
async fn ux_ask_10_a_page_that_says_what_a_file_cut_stays_as_it_is() {
    for (file, waits) in [
        // The line went, and nothing came in its place.
        (FEE.to_string(), Some(Waits::LinesGone)),
        // What came is about something else.
        (
            format!("{FEE}\n\nThe shop opens at nine."),
            Some(Waits::LinesGone),
        ),
        // The same thing, now told another way.
        (format!("{FEE}\n\nRefunds are paid out by hand."), None),
        // A new value, or other words.
        (
            format!("{FEE}\n\nRefunds are paid out within 14 days."),
            None,
        ),
        (
            format!("{FEE}\n\nWithin 30 days, refunds are paid out."),
            None,
        ),
        // Something was added, or moved.
        (
            format!("{REFUND}\n\n{FEE}\n\nGift cards never expire."),
            None,
        ),
    ] {
        let (db, _dir) = test_db().await;
        shop(&db).await;
        db.update_memory(FILE, &file).await.unwrap();
        assert_eq!(why(&db).await, waits, "{file}");
    }
}

/// A file is often saved more than once before the page is updated.
#[tokio::test]
async fn ux_ask_10_a_second_edit_does_not_hide_what_the_first_did() {
    let new = "Refunds are paid out within 14 days.";
    for (first, second, waits) in [
        (
            format!("{FEE}\n\n{new}"),
            format!("{FEE}\n\n{new}\n\nThe shop opens at nine."),
            None,
        ),
        (
            format!("{FEE}\n\n{new}"),
            FEE.to_string(),
            Some(Waits::LinesGone),
        ),
        (
            FEE.to_string(),
            format!("{FEE}\n\nThe shop opens at nine."),
            Some(Waits::LinesGone),
        ),
    ] {
        let (db, _dir) = test_db().await;
        shop(&db).await;
        db.update_memory(FILE, &first).await.unwrap();
        db.update_memory(FILE, &second).await.unwrap();
        assert_eq!(why(&db).await, waits, "{second}");
    }
}

#[tokio::test]
async fn ux_ask_10_a_new_decision_or_a_corrected_fact_updates_the_page() {
    let (db, _dir) = test_db().await;
    shop(&db).await;
    let blue = "We go with a deep blue look.";
    save(&db, "blue", blue, "decision", Some("color")).await;
    assert_eq!(why(&db).await, None);

    let (db, _dir) = test_db().await;
    shop(&db).await;
    db.update_memory("color", "It will be a deep blue look.")
        .await
        .unwrap();
    assert_eq!(why(&db).await, None);
}

#[tokio::test]
async fn ux_ask_10_a_new_detail_alone_changes_no_page() {
    for (kind, waits) in [("fact", Some(Waits::NewDetail)), ("decision", None)] {
        let (db, _dir) = test_db().await;
        shop(&db).await;
        save(&db, "new", "Gift cards never expire.", kind, None).await;
        db.link_page_source("shop", "new", "steep_attach")
            .await
            .unwrap();
        assert_eq!(why(&db).await, waits, "{kind}");
    }
}

/// A chat often saves a correction as a fact that does not name what it
/// corrects.
#[tokio::test]
async fn ux_ask_10_a_new_fact_with_another_value_is_a_correction() {
    for (text, waits) in [
        ("Refunds are paid out within 14 days.", None),
        ("The shop color is blue now.", None),
        ("Members pay by invoice every month.", None),
        ("The shop opens at nine.", Some(Waits::NewDetail)),
        ("Members see offers first.", Some(Waits::NewDetail)),
        // Close to what the page says: the AI that reads both tells.
        ("Members get a birthday card.", None),
        // The page says it already.
        ("Members pay by card every month.", Some(Waits::NewDetail)),
    ] {
        let (db, _dir) = test_db().await;
        shop(&db).await;
        save(&db, "new", text, "fact", None).await;
        db.link_page_source("shop", "new", "steep_attach")
            .await
            .unwrap();
        assert_eq!(why(&db).await, waits, "{text}");
    }
}

/// Nobody settled it and it is older than the page: it goes in when it adds
/// something, and not when the page has newer word.
#[tokio::test]
async fn ux_ask_10_an_older_decision_nobody_settled_only_adds() {
    for (text, waits) in [
        ("Gift cards never expire.", None),
        ("The shop color is red.", Some(Waits::NewDetail)),
    ] {
        let (db, _dir) = test_db().await;
        save(&db, "early", text, "decision", None).await;
        db.age_memories(3600).await;
        shop(&db).await;
        db.link_page_source("shop", "early", "steep_attach")
            .await
            .unwrap();
        assert_eq!(why(&db).await, waits, "{text}");
    }
}

/// Every word of the line is a short one.
#[tokio::test]
async fn ux_ask_10_a_new_value_in_a_short_line_updates_the_page() {
    for (file, waits) in [("- Fee: $14", None), ("- Tax: $2", Some(Waits::LinesGone))] {
        let (db, _dir) = test_db().await;
        save(&db, FILE, "- Fee: $12", "fact", None).await;
        db.age_memories(7200).await;
        let then = (chrono::Utc::now() - chrono::Duration::hours(1)).to_rfc3339();
        db.insert_page(
            "shop",
            "Shop",
            None,
            "- Fee: $12\n",
            None,
            None,
            &[FILE],
            &then,
        )
        .await
        .unwrap();
        db.update_memory(FILE, file).await.unwrap();
        assert_eq!(why(&db).await, waits, "{file}");
    }
}

/// A memory of two sentences that keeps one: what came in is about something
/// else than what went.
#[tokio::test]
async fn ux_ask_10_a_memory_that_drops_a_line_is_no_correction() {
    let (db, _dir) = test_db().await;
    save(&db, "both", &format!("{FEE} {REFUND}"), "fact", None).await;
    db.age_memories(7200).await;
    let then = (chrono::Utc::now() - chrono::Duration::hours(1)).to_rfc3339();
    let body = format!("- {FEE}\n- {REFUND}\n");
    db.insert_page("shop", "Shop", None, &body, None, None, &["both"], &then)
        .await
        .unwrap();
    db.update_memory("both", &format!("{FEE} The shop opens at nine."))
        .await
        .unwrap();
    assert_eq!(why(&db).await, Some(Waits::LinesGone));
}

/// What was settled when the page was last written does not hold up what is
/// new.
#[tokio::test]
async fn ux_ask_10_what_is_settled_does_not_make_the_page_wait_again() {
    let (db, _dir) = test_db().await;
    shop(&db).await;
    db.update_memory(FILE, FEE).await.unwrap();
    save(&db, "aside", "Gift cards never expire.", "fact", None).await;
    db.link_page_source("shop", "aside", "steep_attach")
        .await
        .unwrap();
    let long_ago = chrono::Utc::now().timestamp() - 7000;
    db.hold_memory("aside", "contradicted", long_ago)
        .await
        .unwrap();
    assert!(why(&db).await.is_some());
    db.age_memories(7200).await;
    let fence = db.try_get_page_fence("shop").await.unwrap().unwrap();
    let version = db.get_page("shop").await.unwrap().unwrap().version;
    assert!(db
        .acknowledge_page_compile_at_fence("shop", version, &fence, None)
        .await
        .unwrap());
    let blue = "We go with a deep blue look.";
    save(&db, "blue", blue, "decision", None).await;
    db.link_page_source("shop", "blue", "steep_attach")
        .await
        .unwrap();
    assert_eq!(why(&db).await, None);
    save(&db, "red", "Or a red one.", "decision", Some("color")).await;
    assert_eq!(why(&db).await, None);
}

#[tokio::test]
async fn ux_ask_10_a_renamed_file_keeps_its_new_wording() {
    let (db, _dir) = test_db().await;
    shop(&db).await;
    db.update_memory(
        FILE,
        &format!("{FEE}\n\nRefunds are paid out within 14 days."),
    )
    .await
    .unwrap();
    db.rebind_source_id("memory", FILE, "folder::store.md")
        .await
        .unwrap();
    assert_eq!(why(&db).await, None);
}

/// A version from another computer read none of the sources here, so what a
/// file cut is still known after it.
#[tokio::test]
async fn ux_ask_10_a_version_that_came_by_sync_does_not_end_the_wait() {
    for writer in [
        "own_device",
        "own_device_ai",
        "shared_ai:ben",
        "manual_edit",
    ] {
        let (db, _dir) = test_db().await;
        shop(&db).await;
        db.update_memory(FILE, FEE).await.unwrap();
        let body = format!("{FEE}\n\n- {REFUND}\n\nThe shop's color is green.\n");
        db.update_page_content("shop", &body, &[FILE, "color"], writer)
            .await
            .unwrap();
        assert_eq!(why(&db).await, Some(Waits::LinesGone), "{writer}");
    }
}

async fn page_of(db: &MemoryDB, file: &str, body: &str) {
    save(db, FILE, file, "fact", None).await;
    db.age_memories(7200).await;
    let then = (chrono::Utc::now() - chrono::Duration::hours(1)).to_rfc3339();
    db.insert_page("shop", "Shop", None, body, None, None, &[FILE], &then)
        .await
        .unwrap();
}

/// The page says the value twice, and the file once.
#[tokio::test]
async fn ux_ask_10_the_same_old_value_in_a_second_line_updates_the_page() {
    let second = "We tell members about the 30 days for refunds.";
    let other = "Trial accounts close after 30 days.";
    let new = "Refunds are paid out within 14 days.";
    for (second, file, waits) in [
        (
            second,
            format!("{new}\n\nWe tell members about refunds."),
            None,
        ),
        (
            second,
            format!("{new}\n\nMembers hear about it from us."),
            None,
        ),
        // Something else had the same number, and is gone.
        (
            "Support answers within 30 minutes.",
            format!("{new}\n\nSupport is by mail."),
            Some(Waits::LinesGone),
        ),
        (other, new.to_string(), Some(Waits::LinesGone)),
    ] {
        let (db, _dir) = test_db().await;
        let body = format!("- {REFUND}\n\n{second}\n");
        page_of(&db, &format!("{REFUND}\n\n{second}"), &body).await;
        db.update_memory(FILE, &file).await.unwrap();
        assert_eq!(why(&db).await, waits, "{file}");
    }
}

#[tokio::test]
async fn ux_ask_10_a_short_sentence_turned_around_updates_the_page() {
    let (db, _dir) = test_db().await;
    let old = "所有上线都需要两位同事审核通过。";
    page_of(&db, old, &format!("{old}\n")).await;
    db.update_memory(FILE, "上线不再需要审核。").await.unwrap();
    assert_eq!(why(&db).await, None);
}

/// A page ends its code blocks with a source number after the mark.
#[tokio::test]
async fn ux_ask_10_the_end_of_a_code_block_is_no_line_that_can_go() {
    let (db, _dir) = test_db().await;
    let code = "Start it like this:\n\n```sh\nshop serve --port 80\n```";
    page_of(&db, &format!("{REFUND}\n\n{code}"), "x").await;
    let body =
        format!("{REFUND} [1]\n\nStart it like this:\n\n```sh\nshop serve --port 80\n```[1]\n");
    db.update_page_content("shop", &body, &[FILE], "re_distill")
        .await
        .unwrap();
    db.age_memories(7200).await;
    let now = format!("Refunds are paid out within 14 days.\n\n{code}");
    db.update_memory(FILE, &now).await.unwrap();
    assert_eq!(why(&db).await, None);
}

/// The work grows with the sources, not with their square.
#[tokio::test]
async fn ux_ask_10_a_page_with_many_sources_is_judged_at_once() {
    let (db, _dir) = test_db().await;
    let line = |source: usize, at: usize| {
        format!("Service number{source} keeps backups of region{at} for {at} days.")
    };
    let text = |source| {
        let lines: Vec<String> = (1..40).map(|at| line(source, at)).collect();
        lines.join("\n\n")
    };
    let ids: Vec<String> = (0..35)
        .map(|source| format!("folder::{source}.md"))
        .collect();
    for (source, id) in ids.iter().enumerate() {
        save(&db, id, &text(source), "fact", None).await;
    }
    db.age_memories(7200).await;
    let then = (chrono::Utc::now() - chrono::Duration::hours(1)).to_rfc3339();
    let body: Vec<String> = (0..17)
        .map(|source| format!("{} [{}]", line(source, 7), source + 1))
        .collect();
    let sources: Vec<&str> = ids.iter().map(String::as_str).collect();
    db.insert_page(
        "shop",
        "Shop",
        None,
        &body.join("\n\n"),
        None,
        None,
        &sources,
        &then,
    )
    .await
    .unwrap();
    let edited = text(3).replace("for 7 days", "for 9 days");
    db.update_memory(&ids[3], &edited).await.unwrap();
    let page = db.get_page("shop").await.unwrap().unwrap();
    let start = std::time::Instant::now();
    assert_eq!(waits(&db, &page).await.unwrap(), None);
    assert!(start.elapsed().as_secs() < 20);
}
