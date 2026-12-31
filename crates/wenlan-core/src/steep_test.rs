// SPDX-License-Identifier: Apache-2.0
//! Steep on demand: claim, commit, and the holds shared with the automatic run.

use super::*;
use crate::db::code_basis_test::test_db;

const SRC_A: &str = "Tally stores every invoice in one SQLite file next to the app.";
const SRC_B: &str = "Nightly backups copy the SQLite file to iCloud Drive.";
const BODY_A: &str = "Tally stores every invoice in one SQLite file next to the app [1].";
const BODY_AB: &str = "Tally stores every invoice in one SQLite file next to the app [1]. \
                       Nightly backups copy the SQLite file to iCloud Drive [2].";

async fn memory(db: &MemoryDB, id: &str, content: &str) {
    let now = chrono::Utc::now().timestamp();
    let conn = db.test_primary_session().await;
    conn.execute(
        "INSERT INTO memories (id, source_id, title, content, chunk_index, chunk_type, memory_type, space, source_agent, created_at, last_modified, confirmed, stability, source) \
         VALUES (?1, ?1, ?1, ?2, 0, 'text', 'fact', 'test', 'claude-code', ?3, ?3, 1, 'confirmed', 'memory')",
        libsql::params![id, content, now],
    )
    .await
    .unwrap();
}

/// A machine-written note on `sources`, marked stale the way a source edit
/// marks it.
async fn stale_page(db: &MemoryDB, id: &str, sources: &[&str]) {
    let now = chrono::Utc::now().to_rfc3339();
    db.insert_page(
        id,
        "Tally storage",
        None,
        "# old body",
        None,
        Some("test"),
        sources,
        &now,
    )
    .await
    .unwrap();
    db.set_page_stale(id, "source_updated").await.unwrap();
}

async fn page(db: &MemoryDB, id: &str) -> crate::pages::Page {
    db.get_page(id).await.unwrap().unwrap()
}

async fn two_source_page(db: &MemoryDB) {
    memory(db, "mem_a", SRC_A).await;
    memory(db, "mem_b", SRC_B).await;
    stale_page(db, "page_t", &["mem_a", "mem_b"]).await;
}

#[tokio::test]
async fn claim_then_rewrite_lands_body_citations_and_clears_staleness() {
    let (db, _dir) = test_db().await;
    two_source_page(&db).await;

    let claim = claim(&db, "page_t", &ReadScope::Global, None)
        .await
        .unwrap();
    assert_eq!(claim.plan, STEEP_PLAN_REWRITE);
    assert_eq!(claim.sources.len(), 2);
    assert_eq!(claim.sources[0].n, 1);
    assert_eq!(claim.sources[0].memory_id, "mem_a");
    let token = claim.token.unwrap();

    let done = commit(
        &db,
        &token,
        STEEP_ACTION_REWRITE,
        Some(BODY_AB),
        &[],
        None,
        None,
    )
    .await
    .unwrap();
    assert_eq!(done.outcome, "written");
    assert!(done.citations.unwrap().starts_with("2 verified"));

    let after = page(&db, "page_t").await;
    assert!(after.content.contains("iCloud Drive"));
    assert_eq!(after.stale_reason, None);
    assert_eq!(after.citations.len(), 2);
    assert!(after
        .citations
        .iter()
        .all(|c| c.shares_words() && !c.historical));
    assert_eq!(db.steep_leases().holder_of("page_t"), None);

    // The same token again replays the first result instead of writing twice.
    let again = commit(
        &db,
        &token,
        STEEP_ACTION_REWRITE,
        Some(BODY_AB),
        &[],
        None,
        None,
    )
    .await
    .unwrap();
    assert!(again.replayed);
    assert_eq!(again.outcome, "written");
    assert_eq!(page(&db, "page_t").await.version, after.version);
}

async fn rewrite(db: &MemoryDB, token: &str, body: &str) -> Result<SteepCommit, SteepError> {
    commit(db, token, STEEP_ACTION_REWRITE, Some(body), &[], None, None).await
}

/// The page keeps the person's sentence, and the commit says so: nobody has to
/// open the page again to find out.
#[tokio::test]
async fn a_rewrite_that_leaves_out_the_persons_sentence_says_it_was_kept() {
    let (db, _dir) = test_db().await;
    two_source_page(&db).await;
    // Theirs because they said yes to it, on a page they never edited by hand.
    let mine = "I never want invoices in the cloud.";
    db.update_page_content(
        "page_t",
        &format!("# old body\n\n{mine}"),
        &["mem_a", "mem_b"],
        "revision_accept",
    )
    .await
    .unwrap();
    db.set_page_stale("page_t", "source_updated").await.unwrap();
    let claim = claim(&db, "page_t", &ReadScope::Global, None)
        .await
        .unwrap();
    let token = claim.token.unwrap();

    let done = rewrite(&db, &token, BODY_AB).await.unwrap();
    assert_eq!(done.outcome, "written");
    assert!(page(&db, "page_t").await.content.contains(mine));
    assert_eq!(done.edits_not_applied.len(), 1);
    assert_eq!(done.edits_not_applied[0].before, mine);
}

/// On 2026-12-26 an AI tool took 29 sentences off 8 pages while it brought them
/// up to date, and nothing noticed.
#[tokio::test]
async fn ux_ask_8_an_update_may_not_leave_out_a_sentence() {
    let (db, _dir) = test_db().await;
    two_source_page(&db).await;
    let aside = "Refunds are made by hand.";
    let body = format!("# Storage\n\n{BODY_AB}\n\n{aside}\n");
    db.update_page_content("page_t", &body, &["mem_a", "mem_b"], "re_distill")
        .await
        .unwrap();
    db.set_page_stale("page_t", "source_updated").await.unwrap();
    let token = claim(&db, "page_t", &ReadScope::Global, None)
        .await
        .unwrap()
        .token
        .unwrap();

    // Another one added at its place does not make up for it.
    let error = rewrite(
        &db,
        &token,
        &format!("{BODY_AB} The app writes no other files [1]."),
    )
    .await
    .unwrap_err();
    let said = error.to_string();
    assert!(matches!(error, SteepError::Invalid(_)), "{said}");
    assert!(
        said.contains("1 sentence(s) of the page are gone"),
        "{said}"
    );
    assert!(said.ends_with(&format!("\n- {aside}")), "{said}");
    assert!(page(&db, "page_t").await.content.contains(aside));

    // With a reason that is none, no; with one, it lands with the same token,
    // and the page's history keeps what went and why.
    let now = format!("{BODY_AB} The app writes no other files [1].");
    let with = |why: &str, quote: Option<&str>| {
        [SteepLeftOut {
            sentence: format!("- {aside}"),
            why: why.to_string(),
            quote: quote.map(Into::into),
        }]
    };
    for (why, quote, wrong) in [
        ("shorter", None, "1 sentence(s) of the page are gone"),
        ("no_longer_true", None, "quote the source's own words"),
        // Words no source has, and a claim that it is said elsewhere on the page.
        (
            "no_longer_true",
            Some("Tally deletes old invoices"),
            "quote the source's own words",
        ),
        (
            "said_elsewhere",
            Some(aside),
            "quote the sentence that says it",
        ),
        ("source_gone", None, "its source is still there"),
    ] {
        let said = commit_saying(
            &db,
            &token,
            STEEP_ACTION_REWRITE,
            Some(&now),
            &[],
            &with(why, quote),
            None,
            None,
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(said.contains(wrong), "{why}: {said}");
    }
    let done = commit_saying(
        &db,
        &token,
        STEEP_ACTION_REWRITE,
        Some(&now),
        &[],
        &with(
            "no_longer_true",
            Some("**every invoice** in one SQLite file"),
        ),
        None,
        None,
    )
    .await
    .unwrap();
    let history = wenlan_types::responses::PageChangelogEntry::parse_changelog(
        &db.get_page_changelog("page_t").await.unwrap(),
    )
    .unwrap();
    assert_eq!(
        history.last().unwrap().left_out,
        [SteepLeftOut {
            sentence: aside.to_string(),
            why: "no_longer_true".to_string(),
            quote: Some("**every invoice** in one SQLite file".to_string()),
        }]
    );
    assert_eq!(done.outcome, "written");
}

#[tokio::test]
async fn ux_ask_8_only_what_a_gone_source_said_may_go_with_it() {
    let (db, _dir) = test_db().await;
    crate::page_waits::open_all(&db).await;
    two_source_page(&db).await;
    let token = claim(&db, "page_t", &ReadScope::Global, None)
        .await
        .unwrap()
        .token
        .unwrap();
    let kept = "One SQLite file holds every invoice of the .env app [1].";
    rewrite(&db, &token, &format!("{BODY_AB} {kept}"))
        .await
        .unwrap();
    db.delete_by_source_id("memory", "mem_b").await.unwrap();
    let claim = claim(&db, "page_t", &ReadScope::Global, None)
        .await
        .unwrap();
    assert_eq!(claim.stale_reason, "source_removed");
    let token = claim.token.unwrap();
    let other = "Support answers mails within one working day.";
    let error = rewrite(&db, &token, &format!("{BODY_A} {other}"))
        .await
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("1 sentence(s) of the page are gone"),
        "{error}"
    );
    // Without its number: this claim may count its sources anew.
    assert!(
        error.ends_with("\n- One SQLite file holds every invoice of the .env app."),
        "{error}"
    );
    let kept = format!("{BODY_A} {kept}");
    let done = rewrite(&db, &token, &kept).await.unwrap();
    assert_eq!(done.outcome, "written");
}

async fn page_with_unreadable_middle_source(db: &MemoryDB) {
    memory(db, "mem_a", SRC_A).await;
    memory(db, "mem_b", SRC_B).await;
    memory(db, "hidden_chunk", "Unavailable source text").await;
    db.test_primary_session()
        .await
        .execute(
            "UPDATE memories SET source_id = 'mem_ab', chunk_index = 1 WHERE id = 'hidden_chunk'",
            (),
        )
        .await
        .unwrap();
    stale_page(db, "page_t", &["mem_a", "mem_ab", "mem_b"]).await;
}

#[tokio::test]
async fn updated_page_keeps_unreadable_active_memory_link_without_numbering_it() {
    let (db, _dir) = test_db().await;
    crate::page_waits::open_all(&db).await;
    page_with_unreadable_middle_source(&db).await;

    let claim = claim(&db, "page_t", &ReadScope::Global, None)
        .await
        .unwrap();
    assert_eq!(
        claim
            .sources
            .iter()
            .map(|s| (s.n, s.memory_id.as_str()))
            .collect::<Vec<_>>(),
        vec![(1, "mem_a"), (2, "mem_b")]
    );
    let token = claim.token.unwrap();
    let error = rewrite(&db, &token, "Unavailable source text [3].")
        .await
        .unwrap_err();
    assert!(matches!(error, SteepError::CitationGate(_)), "{error:?}");
    let done = rewrite(&db, &token, BODY_AB).await.unwrap();
    assert_eq!(done.outcome, "written");
    let after = page(&db, "page_t").await;
    assert_eq!(after.source_memory_ids, vec!["mem_a", "mem_b", "mem_ab"]);
    let links = db.get_page_evidence("page_t").await.unwrap();
    let mut ids = links
        .iter()
        .filter(|e| e.source_kind == "memory")
        .filter_map(|e| e.locator.as_deref())
        .collect::<Vec<_>>();
    ids.sort();
    assert_eq!(ids, vec!["mem_a", "mem_ab", "mem_b"]);
    assert_eq!(after.citations.len(), 2);
}

async fn pending_refresh(db: &MemoryDB) -> String {
    page_with_unreadable_middle_source(db).await;
    db.set_page_workspace("page_t", Some("test")).await.unwrap();
    db.update_page_content(
        "page_t",
        "my own words",
        &["mem_a", "mem_ab", "mem_b"],
        "fs_edit",
    )
    .await
    .unwrap();
    db.set_page_stale("page_t", "source_updated").await.unwrap();
    let claim = claim(db, "page_t", &ReadScope::Global, None).await.unwrap();
    assert_eq!(claim.plan, STEEP_PLAN_REVIEW_CARD);
    let result = rewrite(db, claim.token.as_deref().unwrap(), BODY_AB)
        .await
        .unwrap();
    assert_eq!(result.outcome, "review_card");
    assert!(result.citations.unwrap().starts_with("2 verified"));
    assert_eq!(page(db, "page_t").await.content, "my own words");
    result.revision_card_id.unwrap()
}

#[tokio::test]
async fn accepted_refresh_rechecks_numbered_sources_and_keeps_link_only_sources() {
    let (db, _dir) = crate::db::tests::test_db().await;
    crate::page_waits::open_all(&db).await;
    let card = pending_refresh(&db).await;
    crate::post_write::accept_pending_revision(&db, &card, "user")
        .await
        .unwrap();
    let after = page(&db, "page_t").await;
    assert_eq!(after.source_memory_ids, vec!["mem_a", "mem_b", "mem_ab"]);
    assert_eq!(db.get_page_evidence("page_t").await.unwrap().len(), 3);
    assert_eq!(after.citations.len(), 2);
    for (citation, locator) in after.citations.iter().zip(["mem_a", "mem_b"]) {
        assert_eq!(citation.locator, locator);
        assert!(citation.shares_words());
        assert!(citation.cited_version.is_some());
    }
}

#[tokio::test]
async fn adjusted_refresh_rechecks_only_the_edited_sentence() {
    let (db, _dir) = crate::db::tests::test_db().await;
    crate::page_waits::open_all(&db).await;
    let card = pending_refresh(&db).await;
    let staged = db
        .pending_memory_revision_payload(&card)
        .await
        .unwrap()
        .unwrap();
    let edit = wenlan_types::requests::RevisionAcceptEditRequest {
        expected_content: staged.full_body.unwrap_or(staged.content),
        content: "Nightly backups copy the SQLite file to iCloud Drive [2].".into(),
    };
    crate::post_write::accept_pending_revision_edited_with_knowledge_path(
        &db, &card, "user", None, &edit,
    )
    .await
    .unwrap();
    let after = page(&db, "page_t").await;
    assert_eq!(after.content, edit.content);
    assert_eq!(after.citations.len(), 1);
    assert_eq!(after.citations[0].locator, "mem_b");
    assert!(after.citations[0].shares_words());
}

#[tokio::test]
async fn accepted_refresh_refuses_retyping_after_staging() {
    let (db, _dir) = crate::db::tests::test_db().await;
    crate::page_waits::open_all(&db).await;
    let card = pending_refresh(&db).await;
    // A link-only source changes kind without advancing the page's revision.
    db.test_primary_session()
        .await
        .execute(
            "UPDATE memories SET source_agent='authored' WHERE id='hidden_chunk'",
            (),
        )
        .await
        .unwrap();
    let result = crate::post_write::accept_pending_revision(&db, &card, "user").await;
    assert!(matches!(result, Err(WenlanError::Conflict(_))));
    assert_eq!(page(&db, "page_t").await.content, "my own words");
    assert!(db
        .pending_memory_revision_payload(&card)
        .await
        .unwrap()
        .is_some());
}

#[tokio::test]
async fn accepted_refresh_cannot_verify_outside_the_current_space() {
    for shared in [false, true] {
        in_a_library(async |root: &std::path::Path| {
            let (db, _dir) = crate::db::tests::test_db().await;
            crate::page_waits::open_all(&db).await;
            let card = pending_refresh(&db).await;
            db.test_primary_session()
                .await
                .execute("UPDATE memories SET space = 'other' WHERE id = 'mem_a'", ())
                .await
                .unwrap();
            if shared {
                share_page_t(root);
                let staged = db
                    .pending_memory_revision_payload(&card)
                    .await
                    .unwrap()
                    .unwrap();
                let edit = wenlan_types::requests::RevisionAcceptEditRequest {
                    expected_content: staged.full_body.unwrap_or(staged.content),
                    content: "Invoices sit in one file.".into(),
                };
                let edited = crate::post_write::accept_pending_revision_edited_with_knowledge_path(
                    &db, &card, "user", None, &edit,
                )
                .await;
                assert!(edited.is_err());
            }
            let result = crate::post_write::accept_pending_revision(&db, &card, "user").await;
            let after = page(&db, "page_t").await;
            if shared {
                assert!(result.is_err());
                assert_eq!(after.content, "my own words");
                return;
            }
            result.unwrap();
            assert_eq!(cited(&after), [("mem_a", true), ("mem_b", false)]);
        })
        .await;
    }
}

/// `(source, whether it reads as not checked)` of each citation.
fn cited(page: &crate::pages::Page) -> Vec<(&str, bool)> {
    let cites = page.citations.iter();
    cites.map(|c| (c.locator.as_str(), c.historical)).collect()
}

/// Runs `test` with sharing settings of its own, in the folder it is given.
async fn in_a_library(test: impl AsyncFnOnce(&std::path::Path)) {
    let root = tempfile::tempdir().unwrap();
    temp_env::async_with_vars([("WENLAN_DATA_DIR", Some(root.path()))], test(root.path())).await;
}

fn share_page_t(root: &std::path::Path) {
    crate::shared_space::join_at(
        &root.join("shared-spaces.json"),
        &crate::shared_space::Scope::Page("page_t".into()),
        &root.join("team"),
        "me",
    )
    .unwrap();
}

#[tokio::test]
async fn removing_unreadable_link_after_claim_invalidates_rewrite() {
    let (db, _dir) = test_db().await;
    crate::page_waits::open_all(&db).await;
    page_with_unreadable_middle_source(&db).await;
    let token = claim(&db, "page_t", &ReadScope::Global, None)
        .await
        .unwrap()
        .token
        .unwrap();
    db.delete_by_source_id("memory", "mem_ab").await.unwrap();
    let error = rewrite(&db, &token, BODY_AB).await.unwrap_err();
    assert!(matches!(error, SteepError::Changed(_)), "{error:?}");
    assert_eq!(page(&db, "page_t").await.content, "# old body");
}

#[tokio::test]
async fn updated_page_keeps_unreadable_external_url_link() {
    let (db, _dir) = test_db().await;
    two_source_page(&db).await;
    let url = "https://example.invalid/old-source";
    db.replace_page_sources("page_t", &["mem_a", "mem_b", url], "test")
        .await
        .unwrap();
    let old = format!(
        r#"[{{"occurrence":1,"marker":3,"source_kind":"external_url","locator":"{url}","score":1.0,"status":"verified"}}]"#
    );
    db.set_page_citations("page_t", Some(&old)).await.unwrap();
    db.set_page_stale("page_t", "source_updated").await.unwrap();
    let claim = claim(&db, "page_t", &ReadScope::Global, None)
        .await
        .unwrap();
    assert_eq!(
        claim
            .sources
            .iter()
            .map(|s| s.memory_id.as_str())
            .collect::<Vec<_>>(),
        vec!["mem_a", "mem_b"]
    );
    let result = rewrite(&db, claim.token.as_deref().unwrap(), BODY_AB)
        .await
        .unwrap();
    assert_eq!(result.outcome, "written");
    let after = page(&db, "page_t").await;
    assert_eq!(after.source_memory_ids, vec!["mem_a", "mem_b", url]);
    assert!(db
        .get_page_evidence("page_t")
        .await
        .unwrap()
        .iter()
        .any(|e| e.locator.as_deref() == Some(url) && e.source_kind == "external_url"));
}

#[tokio::test]
async fn orphaned_external_link_cannot_be_retyped_by_rewrite() {
    let (db, _dir) = test_db().await;
    crate::page_waits::open_all(&db).await;
    memory(&db, "folder_chunk", "External text").await;
    db.test_primary_session().await.execute(
        "UPDATE memories SET source_id='folder::orphan', source_agent='folder' WHERE id='folder_chunk'",
        (),
    ).await.unwrap();
    memory(&db, "mem_a", SRC_A).await;
    stale_page(&db, "page_t", &["mem_a", "folder::orphan"]).await;
    db.test_primary_session()
        .await
        .execute("DELETE FROM memories WHERE id='folder_chunk'", ())
        .await
        .unwrap();
    assert!(db
        .get_page_evidence("page_t")
        .await
        .unwrap()
        .iter()
        .any(
            |e| e.locator.as_deref() == Some("folder::orphan") && e.source_kind == "external_file"
        ));
    let token = claim(&db, "page_t", &ReadScope::Global, None)
        .await
        .unwrap()
        .token
        .unwrap();
    let error = rewrite(&db, &token, BODY_A).await.unwrap_err();
    assert!(
        matches!(error, SteepError::Changed(_) | SteepError::Invalid(_)),
        "{error:?}"
    );
    assert_eq!(page(&db, "page_t").await.content, "# old body");
    assert_eq!(db.steep_leases().holder_of("page_t"), None);
    let token = claim(&db, "page_t", &ReadScope::Global, None)
        .await
        .unwrap()
        .token
        .unwrap();
    let result = commit(
        &db,
        &token,
        STEEP_ACTION_STILL_ACCURATE,
        None,
        &[],
        None,
        None,
    )
    .await
    .unwrap();
    assert_eq!(result.outcome, "still_accurate");
}

async fn page_with_a_folder_file(db: &MemoryDB) {
    memory(db, "folder_chunk", "External text").await;
    db.test_primary_session().await.execute(
        "UPDATE memories SET source_id='folder::notes.md', source_agent='folder' WHERE id='folder_chunk'",
        (),
    ).await.unwrap();
    memory(db, "mem_a", SRC_A).await;
    stale_page(db, "page_t", &["mem_a", "folder::notes.md"]).await;
}

async fn file_links(db: &MemoryDB) -> Vec<String> {
    let links = db.get_page_evidence("page_t").await.unwrap().into_iter();
    links
        .filter(|link| link.source_kind == "external_file")
        .filter_map(|link| link.locator)
        .collect()
}

/// A page that lost a whole file, or whose file was renamed, can be brought up
/// to date: its link ends with the file, or follows it. One left behind by an
/// earlier version ends in the daily cleanup.
#[tokio::test]
async fn a_page_that_lost_a_whole_file_can_be_rewritten() {
    for how in ["deleted", "left behind", "renamed"] {
        let (db, _dir) = test_db().await;
        crate::page_waits::open_all(&db).await;
        page_with_a_folder_file(&db).await;
        assert_eq!(file_links(&db).await, ["folder::notes.md"]);
        let (left, reason): (&[&str], _) = match how {
            "deleted" => {
                db.delete_by_source_id("memory", "folder::notes.md")
                    .await
                    .unwrap();
                (&[], "source_removed")
            }
            "left behind" => {
                let conn = db.test_primary_session().await;
                conn.execute_batch(
                    "UPDATE edges SET payload=json_remove(payload, '$.link_reason')
                       WHERE dst_id='folder::notes.md';
                     DELETE FROM memories WHERE id='folder_chunk';
                     UPDATE pages SET source_memory_ids='[\"mem_a\"]' WHERE id='page_t';",
                )
                .await
                .unwrap();
                drop(conn);
                assert_eq!(db.cleanup_orphaned_page_sources().await.unwrap(), 1);
                (&[], "source_removed")
            }
            _ => {
                db.rebind_source_id("memory", "folder::notes.md", "folder::new.md")
                    .await
                    .unwrap();
                (&["folder::new.md"], "source_updated")
            }
        };
        assert_eq!(file_links(&db).await, left, "{how}");
        let claim = claim(&db, "page_t", &ReadScope::Global, None)
            .await
            .unwrap();
        assert_eq!(claim.stale_reason, reason, "{how}");
        let number = claim.sources.iter().position(|s| s.memory_id == "mem_a");
        let body = BODY_A.replace("[1]", &format!("[{}]", number.unwrap() + 1));
        let result = rewrite(&db, claim.token.as_deref().unwrap(), &body)
            .await
            .unwrap();
        assert_eq!(result.outcome, "written", "{how}");
        assert_eq!(file_links(&db).await, left, "{how}");
    }
}

#[tokio::test]
async fn a_page_with_a_source_in_another_space_is_rewritten_unless_others_read_it() {
    // Before the claim, between the claim and the commit, never.
    for shared in [Some("before"), Some("after"), None] {
        in_a_library(async |root: &std::path::Path| {
            let (db, _dir) = test_db().await;
            memory(&db, "mem_a", SRC_A).await;
            memory(&db, "mem_b", SRC_B).await;
            db.update_memory_space("mem_b", "other").await.unwrap();
            stale_page(&db, "page_t", &["mem_a", "mem_b"]).await;
            let before = page(&db, "page_t").await;
            if shared == Some("before") {
                share_page_t(root);
                // Not even one that can't be read whole is let through.
                db.test_primary_session()
                    .await
                    .execute("UPDATE memories SET chunk_index=1 WHERE id='mem_b'", ())
                    .await
                    .unwrap();
                let work = list_work(&db, &ReadScope::Global, |_| true, 10, None, false).await;
                assert!(work.unwrap().items[0].needs_you);
            }
            let held = claim(&db, "page_t", &ReadScope::Global, None)
                .await
                .unwrap();
            if shared == Some("before") {
                assert_eq!(held.plan, STEEP_PLAN_NEEDS_YOU);
                assert!(held.sources.is_empty());
                return;
            }
            assert_eq!(held.sources.len(), 2);
            if shared == Some("after") {
                share_page_t(root);
            }
            // On a page others read, it need not cite the source to be refused.
            let body = if shared.is_some() { BODY_A } else { BODY_AB };
            let result = rewrite(&db, held.token.as_deref().unwrap(), body).await;
            let after = page(&db, "page_t").await;
            assert_eq!(after.source_memory_ids, before.source_memory_ids);
            if shared.is_some() {
                assert!(matches!(result, Err(SteepError::Changed(_))));
                assert_eq!(after.version, before.version);
                assert_eq!(after.content, before.content);
                return;
            }
            // The page can't read it, so that sentence reads as not checked.
            let done = result.unwrap();
            assert_eq!(done.outcome, "written");
            assert!(done
                .citations
                .unwrap()
                .starts_with("1 share words with their source"));
            assert_eq!(after.stale_reason, None);
            assert_eq!(cited(&after), [("mem_a", false), ("mem_b", true)]);
        })
        .await;
    }
}

#[tokio::test]
async fn a_source_removed_after_the_claim_refuses_the_commit() {
    let (db, _dir) = test_db().await;
    two_source_page(&db).await;
    let token = claim(&db, "page_t", &ReadScope::Global, None)
        .await
        .unwrap()
        .token
        .unwrap();

    db.delete_by_source_id("memory", "mem_b").await.unwrap();

    let error = commit(
        &db,
        &token,
        STEEP_ACTION_REWRITE,
        Some(BODY_AB),
        &[],
        None,
        None,
    )
    .await
    .unwrap_err();
    assert!(matches!(error, SteepError::Changed(_)), "{error:?}");
    let after = page(&db, "page_t").await;
    assert_eq!(after.content, "# old body");
    assert_eq!(after.stale_reason.as_deref(), Some("source_removed"));
}

#[tokio::test]
async fn a_source_edited_after_the_claim_refuses_the_commit() {
    let (db, _dir) = test_db().await;
    two_source_page(&db).await;
    let token = claim(&db, "page_t", &ReadScope::Global, None)
        .await
        .unwrap()
        .token
        .unwrap();

    // An in-place text change, without any staleness bookkeeping: only the
    // snapshot's own copy of the source text can catch it.
    {
        let conn = db.test_primary_session().await;
        conn.execute(
            "UPDATE memories SET content = 'Backups moved to a NAS.' WHERE id = 'mem_b'",
            (),
        )
        .await
        .unwrap();
    }

    let error = commit(
        &db,
        &token,
        STEEP_ACTION_REWRITE,
        Some(BODY_AB),
        &[],
        None,
        None,
    )
    .await
    .unwrap_err();
    assert!(matches!(error, SteepError::Changed(_)), "{error:?}");
    assert_eq!(page(&db, "page_t").await.content, "# old body");
}

#[tokio::test]
async fn a_new_stale_mark_after_the_claim_is_not_erased() {
    let (db, _dir) = test_db().await;
    two_source_page(&db).await;
    let token = claim(&db, "page_t", &ReadScope::Global, None)
        .await
        .unwrap()
        .token
        .unwrap();

    db.set_page_stale("page_t", "source_updated").await.unwrap();

    let error = commit(
        &db,
        &token,
        STEEP_ACTION_STILL_ACCURATE,
        None,
        &[],
        None,
        None,
    )
    .await
    .unwrap_err();
    assert!(matches!(error, SteepError::Changed(_)), "{error:?}");
    assert_eq!(
        page(&db, "page_t").await.stale_reason.as_deref(),
        Some("source_updated")
    );
}

#[tokio::test]
async fn a_human_edit_after_the_claim_refuses_the_commit() {
    let (db, _dir) = test_db().await;
    two_source_page(&db).await;
    let token = claim(&db, "page_t", &ReadScope::Global, None)
        .await
        .unwrap()
        .token
        .unwrap();

    db.update_page_content("page_t", "my own words", &["mem_a", "mem_b"], "fs_edit")
        .await
        .unwrap();

    let error = commit(
        &db,
        &token,
        STEEP_ACTION_REWRITE,
        Some(BODY_AB),
        &[],
        None,
        None,
    )
    .await
    .unwrap_err();
    assert!(matches!(error, SteepError::Changed(_)), "{error:?}");
    assert_eq!(page(&db, "page_t").await.content, "my own words");
}

#[tokio::test]
async fn ux_find_10_a_page_waits_until_its_suggested_update_is_answered() {
    // Staging a revision card embeds it, so this one needs the embedder.
    let (db, _dir) = crate::db::tests::test_db().await;
    memory(&db, "mem_a", SRC_A).await;
    let now = chrono::Utc::now().to_rfc3339();
    db.insert_page(
        "page_h",
        "Tally",
        None,
        "first",
        None,
        None,
        &["mem_a"],
        &now,
    )
    .await
    .unwrap();
    db.update_page_content("page_h", "my own words", &["mem_a"], "fs_edit")
        .await
        .unwrap();
    db.set_page_stale("page_h", "source_updated").await.unwrap();
    // A suggestion about something else leaves the page's own mark on, and
    // does not count as the update.
    crate::post_write::stage_page_revision_card(
        &db,
        &page(&db, "page_h").await,
        "my own words, shorter",
        &["mem_a".to_string()],
        0,
        "agent",
        None,
    )
    .await
    .unwrap();
    assert!(!crate::sentences::waits_for_an_answer(&db, "page_h").await);

    let claim = claim(&db, "page_h", &ReadScope::Global, None)
        .await
        .unwrap();
    assert_eq!(claim.plan, STEEP_PLAN_REVIEW_CARD);
    let done = commit(
        &db,
        claim.token.as_deref().unwrap(),
        STEEP_ACTION_REWRITE,
        Some(BODY_A),
        &[],
        None,
        Some("claude-code"),
    )
    .await
    .unwrap();
    assert_eq!(done.outcome, "review_card");
    // The page still says the old text, so a lookup says it waits (UX-FIND-10).
    assert_eq!(page(&db, "page_h").await.stale_reason, None);
    assert!(crate::sentences::waits_for_an_answer(&db, "page_h").await);
    assert!(done.revision_card_id.is_some());

    let after = page(&db, "page_h").await;
    assert_eq!(after.content, "my own words", "prose waits for the user");
    assert_eq!(
        after.stale_reason, None,
        "the card is the work that was due"
    );
    assert_eq!(db.list_pending_revisions(10).await.unwrap().len(), 1);
}

/// A page with two sources is `authored` whoever wrote it: an AI tool's own is
/// updated in place, and one the person wrote waits for them.
#[tokio::test]
async fn ux_who_2_a_two_source_page_waits_only_when_the_person_wrote_it() {
    let (db, _dir) = crate::db::tests::test_db().await;
    memory(&db, "mem_a", SRC_A).await;
    memory(&db, "mem_b", SRC_B).await;
    for (id, actor, theirs) in [("ai", "codex", false), ("mine", "unknown", true)] {
        db.insert_page_with_basis(
            id,
            id,
            None,
            "Tally stores invoices.",
            None,
            Some("test"),
            &["mem_a", "mem_b"],
            &chrono::Utc::now().to_rfc3339(),
            "authored",
            "unconfirmed",
            None,
            None,
            &[],
            actor,
            None,
            &[],
            None,
        )
        .await
        .unwrap();
        db.set_page_stale(id, "source_updated").await.unwrap();
        let listed = list_work(&db, &ReadScope::Global, |_| true, 10, None, false)
            .await
            .unwrap();
        let item = listed.items.iter().find(|item| item.page_id == id).unwrap();
        assert_eq!(item.human_owned, theirs, "{id}");

        let claim = claim(&db, id, &ReadScope::Global, None).await.unwrap();
        let done = commit_saying(
            &db,
            claim.token.as_deref().unwrap(),
            STEEP_ACTION_REWRITE,
            Some(BODY_AB),
            &[],
            &[SteepLeftOut {
                sentence: "Tally stores invoices.".into(),
                why: "said_elsewhere".into(),
                quote: Some("Tally stores every invoice in one SQLite file".into()),
            }],
            None,
            None,
        )
        .await
        .unwrap();
        let after = page(&db, id).await;
        if theirs {
            assert_eq!(claim.plan, STEEP_PLAN_REVIEW_CARD);
            assert_eq!(done.outcome, "review_card");
            assert_eq!(after.content, "Tally stores invoices.");
        } else {
            assert_eq!(claim.plan, STEEP_PLAN_REWRITE);
            assert_eq!(done.outcome, "written");
            assert!(after.content.contains("iCloud Drive"));
        }
    }
}

#[tokio::test]
async fn a_note_with_no_sources_left_needs_the_user() {
    let (db, _dir) = test_db().await;
    crate::page_waits::open_all(&db).await;
    memory(&db, "mem_a", SRC_A).await;
    stale_page(&db, "page_t", &["mem_a"]).await;
    db.delete_by_source_id("memory", "mem_a").await.unwrap();

    let claim = claim(&db, "page_t", &ReadScope::Global, None)
        .await
        .unwrap();
    assert_eq!(claim.plan, STEEP_PLAN_NEEDS_YOU);
    assert_eq!(claim.token, None);
    assert_eq!(db.steep_leases().holder_of("page_t"), None);
    let after = page(&db, "page_t").await;
    assert_eq!(after.stale_reason.as_deref(), Some("source_removed"));
    assert_eq!(
        after.refresh_blocked_reason.as_deref(),
        Some(NEEDS_YOU_NO_SOURCES)
    );
}

#[tokio::test]
async fn a_removed_source_is_rewritten_out_and_never_waved_through() {
    let (db, _dir) = test_db().await;
    crate::page_waits::open_all(&db).await;
    page_with_unreadable_middle_source(&db).await;
    db.delete_by_source_id("memory", "mem_b").await.unwrap();

    let claim = claim(&db, "page_t", &ReadScope::Global, None)
        .await
        .unwrap();
    assert_eq!(claim.stale_reason, "source_removed");
    assert_eq!(claim.sources.len(), 1, "only the survivor is numbered");
    let token = claim.token.unwrap();

    let error = commit(
        &db,
        &token,
        STEEP_ACTION_STILL_ACCURATE,
        None,
        &[],
        None,
        None,
    )
    .await
    .unwrap_err();
    assert!(matches!(error, SteepError::Invalid(_)), "{error:?}");

    let done = commit(
        &db,
        &token,
        STEEP_ACTION_REWRITE,
        Some(BODY_A),
        &[],
        None,
        None,
    )
    .await
    .unwrap();
    assert_eq!(done.outcome, "written");
    let after = page(&db, "page_t").await;
    assert_eq!(after.stale_reason, None);
    assert_eq!(after.source_memory_ids, vec!["mem_a", "mem_ab"]);
    assert_eq!(db.get_page_evidence("page_t").await.unwrap().len(), 2);
}

#[tokio::test]
async fn still_accurate_settles_without_touching_the_prose() {
    let (db, _dir) = test_db().await;
    two_source_page(&db).await;
    let before = page(&db, "page_t").await;
    let token = claim(&db, "page_t", &ReadScope::Global, None)
        .await
        .unwrap()
        .token
        .unwrap();

    let done = commit(
        &db,
        &token,
        STEEP_ACTION_STILL_ACCURATE,
        None,
        &[],
        None,
        None,
    )
    .await
    .unwrap();
    assert_eq!(done.outcome, "still_accurate");
    let after = page(&db, "page_t").await;
    assert_eq!(after.content, before.content);
    assert_eq!(after.version, before.version);
    assert_eq!(after.stale_reason, None);
}

#[tokio::test]
async fn an_uncited_rewrite_is_refused_and_the_hold_kept() {
    let (db, _dir) = test_db().await;
    two_source_page(&db).await;
    let token = claim(&db, "page_t", &ReadScope::Global, None)
        .await
        .unwrap()
        .token
        .unwrap();

    // A claim no source makes, cited anyway; and a sentence that names a
    // source number the claim never handed out, beside well cited ones.
    let invented = "Tally syncs receipts to Dropbox every hour over a private VPN [1].";
    let out_of_range = format!("{BODY_AB}\n\nTally also tours Norway each summer [9].");
    for bad in [
        "A rewrite that cites nothing.",
        invented,
        out_of_range.as_str(),
    ] {
        let error = commit(
            &db,
            &token,
            STEEP_ACTION_REWRITE,
            Some(bad),
            &[],
            None,
            None,
        )
        .await
        .unwrap_err();
        assert!(matches!(error, SteepError::CitationGate(_)), "{error:?}");
    }
    assert_eq!(
        db.steep_leases().holder_of("page_t"),
        Some(SteepHolder::OnDemand)
    );
    assert_eq!(page(&db, "page_t").await.content, "# old body");

    let done = commit(
        &db,
        &token,
        STEEP_ACTION_REWRITE,
        Some(BODY_AB),
        &[],
        None,
        None,
    )
    .await
    .unwrap();
    assert_eq!(done.outcome, "written");
}

#[tokio::test]
async fn automatic_and_on_demand_never_hold_the_same_note() {
    let (db, _dir) = test_db().await;
    two_source_page(&db).await;

    {
        let hold = hold_for_automatic(&db, "page_t").expect("free note");
        let error = claim(&db, "page_t", &ReadScope::Global, None)
            .await
            .unwrap_err();
        assert!(
            matches!(error, SteepError::Held(SteepHolder::Automatic)),
            "{error:?}"
        );
        drop(hold);
    }

    let token = claim(&db, "page_t", &ReadScope::Global, None)
        .await
        .unwrap()
        .token
        .unwrap();
    assert!(hold_for_automatic(&db, "page_t").is_none());
    let error = claim(&db, "page_t", &ReadScope::Global, None)
        .await
        .unwrap_err();
    assert!(
        matches!(error, SteepError::Held(SteepHolder::OnDemand)),
        "{error:?}"
    );

    commit(&db, &token, STEEP_ACTION_RELEASE, None, &[], None, None)
        .await
        .unwrap();
    assert!(hold_for_automatic(&db, "page_t").is_some());
}

#[tokio::test]
async fn a_token_taken_over_after_expiry_is_refused() {
    let (db, _dir) = test_db().await;
    two_source_page(&db).await;
    let old = claim(&db, "page_t", &ReadScope::Global, None)
        .await
        .unwrap()
        .token
        .unwrap();
    // Expire the hold, then let another caller take the note.
    db.steep_leases()
        .lock()
        .get_mut("page_t")
        .unwrap()
        .expires_at = Instant::now();
    let new = claim(&db, "page_t", &ReadScope::Global, None)
        .await
        .unwrap()
        .token
        .unwrap();
    assert_ne!(old, new);

    let error = commit(
        &db,
        &old,
        STEEP_ACTION_REWRITE,
        Some(BODY_AB),
        &[],
        None,
        None,
    )
    .await
    .unwrap_err();
    assert!(matches!(error, SteepError::TokenGone), "{error:?}");
    let done = commit(
        &db,
        &new,
        STEEP_ACTION_REWRITE,
        Some(BODY_AB),
        &[],
        None,
        None,
    )
    .await
    .unwrap();
    assert_eq!(done.outcome, "written");
}

#[tokio::test]
async fn work_list_uses_link_count_for_rewrite_limit() {
    let (db, _dir) = test_db().await;
    crate::page_waits::open_all(&db).await;
    memory(&db, "mem_a", SRC_A).await;
    // Only one linked memory is available for both pages. The rewrite limit
    // counts links before filtering the ones that can supply text.
    let unavailable: Vec<_> = (0..STEEP_SOURCE_CAP)
        .map(|i| format!("missing_{i}"))
        .collect();
    let mut ids = vec!["mem_a"];
    ids.extend(unavailable.iter().map(String::as_str));
    stale_page(&db, "at_cap", &ids[..STEEP_SOURCE_CAP]).await;
    stale_page(&db, "over_cap", &ids).await;

    let work = list_work(&db, &ReadScope::Global, |_| true, 10, None, false)
        .await
        .unwrap();
    assert_eq!(work.items.len(), 2);
    assert!(work.items.iter().all(|item| item.source_count == 1));
    let at = work
        .items
        .iter()
        .find(|item| item.page_id == "at_cap")
        .unwrap();
    assert!(!at.needs_you && at.blocked_reason.is_none());
    let over = work
        .items
        .iter()
        .find(|item| item.page_id == "over_cap")
        .unwrap();
    let claim = claim(&db, "over_cap", &ReadScope::Global, None)
        .await
        .unwrap();
    assert_eq!(claim.plan, STEEP_PLAN_NEEDS_YOU);
    assert!(claim.note.contains(&STEEP_SOURCE_CAP.to_string()));
    assert!(over.needs_you);
    assert_eq!(over.blocked_reason.as_deref(), Some(claim.note.as_str()));
    assert!(page(&db, "over_cap").await.refresh_blocked_reason.is_none());
}

#[tokio::test]
async fn the_work_list_counts_both_reasons_and_pages_with_a_cursor() {
    let (db, _dir) = test_db().await;
    memory(&db, "mem_a", SRC_A).await;
    memory(&db, "mem_b", SRC_B).await;
    memory(&db, "mem_c", SRC_B).await;
    stale_page(&db, "page_1", &["mem_a"]).await;
    stale_page(&db, "page_2", &["mem_b"]).await;
    stale_page(&db, "page_3", &["mem_c"]).await;
    db.delete_by_source_id("memory", "mem_c").await.unwrap();
    let now = chrono::Utc::now().to_rfc3339();
    db.insert_page(
        "page_fresh",
        "Fresh",
        None,
        "b",
        None,
        None,
        &["mem_a"],
        &now,
    )
    .await
    .unwrap();

    let first = list_work(&db, &ReadScope::Global, |_| true, 2, None, false)
        .await
        .unwrap();
    assert_eq!(first.total, 3);
    assert_eq!(first.items.len(), 2);
    let cursor = first.next_cursor.expect("a second page");
    let second = list_work(&db, &ReadScope::Global, |_| true, 2, Some(&cursor), false)
        .await
        .unwrap();
    assert_eq!(second.items.len(), 1);
    assert_eq!(second.next_cursor, None);

    let all: Vec<_> = first.items.iter().chain(second.items.iter()).collect();
    let removed = all.iter().find(|i| i.page_id == "page_3").unwrap();
    assert_eq!(removed.stale_reason, "source_removed");
    assert!(removed.needs_you);
    assert!(all.iter().all(|i| i.page_id != "page_fresh"));

    let hidden = list_work(
        &db,
        &ReadScope::Global,
        |id| id != "page_2",
        10,
        None,
        false,
    )
    .await
    .unwrap();
    assert_eq!(hidden.total, 2);
}

async fn set_page_space(db: &MemoryDB, id: &str, space: &str) {
    db.test_primary_session()
        .await
        .execute(
            "UPDATE pages SET space = ?2 WHERE id = ?1",
            libsql::params![id, space],
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn a_page_moved_out_of_the_claimers_space_is_not_written() {
    let (db, _dir) = test_db().await;
    two_source_page(&db).await;
    set_page_space(&db, "page_t", "test").await;
    let scope = ReadScope::Space("test".into());
    let token = claim(&db, "page_t", &scope, None)
        .await
        .unwrap()
        .token
        .unwrap();
    // The user moves the page to another Space while the AI tool rewrites it.
    set_page_space(&db, "page_t", "other").await;

    let error = commit(
        &db,
        &token,
        STEEP_ACTION_REWRITE,
        Some(BODY_AB),
        &[],
        None,
        None,
    )
    .await
    .unwrap_err();
    assert!(matches!(error, SteepError::NotFound), "{error:?}");
    let after = page(&db, "page_t").await;
    assert_eq!(after.content, "# old body");
    assert_eq!(after.stale_reason.as_deref(), Some("source_updated"));
}

#[tokio::test]
async fn the_steep_write_rechecks_the_space_inside_its_transaction() {
    let (db, _dir) = test_db().await;
    two_source_page(&db).await;
    set_page_space(&db, "page_t", "other").await;
    let fence = db.try_get_page_fence("page_t").await.unwrap().unwrap();
    let version = page(&db, "page_t").await.version;

    let error = crate::post_write::steep_update_page(
        &db,
        "page_t",
        UpdatePageRequest {
            content: BODY_A.to_string(),
            source_memory_ids: vec!["mem_a".into(), "mem_b".into()],
            expected_version: Some(version),
            caller_id: None,
            operation_id: None,
        },
        Some("claude-code"),
        Some(ReadScope::Space("test".into())),
        fence.source_revision,
        None,
        None,
        None,
    )
    .await
    .unwrap_err();
    assert!(matches!(error, WenlanError::NotFound(_)), "{error:?}");
    assert_eq!(page(&db, "page_t").await.content, "# old body");
}

#[tokio::test]
async fn a_note_the_user_edited_gets_a_code_card_and_leaves_the_list_until_they_decide() {
    use crate::code_basis::CODE_BASIS_STATE_PENDING;
    use crate::db::steep_code_test::{
        changed_note, judge_with, only, reasons, verdict, Repo, BODY, FIXED,
    };
    // Staging a revision card embeds it, so this one needs the embedder.
    let (db, _dir) = crate::db::tests::test_db().await;
    let repo = Repo::new();
    changed_note(&db, &repo, "page_u", "authored").await;
    db.test_primary_session()
        .await
        .execute("UPDATE pages SET user_edited = 1 WHERE id = 'page_u'", ())
        .await
        .unwrap();
    judge_with(
        &db,
        "page_u",
        &verdict("stale", "The note should say 48 bits."),
    )
    .await;

    let claimed = claim(&db, "page_u", &ReadScope::Global, None)
        .await
        .unwrap();
    assert_eq!(claimed.plan, STEEP_PLAN_REVIEW_CARD);
    let done = commit(
        &db,
        claimed.token.as_deref().unwrap(),
        STEEP_ACTION_REWRITE,
        Some(FIXED),
        &[],
        None,
        Some("claude-code"),
    )
    .await
    .unwrap();
    assert_eq!(done.outcome, "review_card");
    // Its sources did not change, so no lookup calls it outdated (UX-FIND-10).
    assert!(!crate::sentences::waits_for_an_answer(&db, "page_u").await);
    assert!(done.revision_card_id.is_some());
    assert_eq!(page(&db, "page_u").await.content, BODY);
    // The card settles nothing; the note just stops being offered.
    assert_eq!(only(&db, "page_u").await.state, CODE_BASIS_STATE_PENDING);
    assert!(reasons(&db, true).await.is_empty());
    assert!(matches!(
        claim(&db, "page_u", &ReadScope::Global, None).await,
        Err(SteepError::NotWaiting(_))
    ));
}

/// A memory too long for one stored part is handed over whole, and one that is
/// still there is no reason to drop what it says.
#[tokio::test]
async fn ux_ask_8_a_long_source_is_read_to_its_end() {
    let (db, _dir) = test_db().await;
    two_source_page(&db).await;
    memory(&db, "part_two", "A restore takes ten minutes.").await;
    db.test_primary_session()
        .await
        .execute(
            "UPDATE memories SET source_id = 'mem_b', chunk_index = 1 WHERE id = 'part_two'",
            (),
        )
        .await
        .unwrap();
    let claimed = claim(&db, "page_t", &ReadScope::Global, None)
        .await
        .unwrap();
    assert_eq!(
        claimed.sources[1].text,
        format!("{SRC_B}\nA restore takes ten minutes.")
    );
    rewrite(&db, &claimed.token.unwrap(), BODY_AB)
        .await
        .unwrap();

    db.set_page_stale("page_t", "source_updated").await.unwrap();
    let token = claim(&db, "page_t", &ReadScope::Global, None)
        .await
        .unwrap()
        .token
        .unwrap();
    let left_out = [SteepLeftOut {
        sentence: SRC_B.into(),
        why: "source_gone".into(),
        quote: None,
    }];
    let error = commit_saying(
        &db,
        &token,
        STEEP_ACTION_REWRITE,
        Some(BODY_A),
        &[],
        &left_out,
        None,
        None,
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(error.contains("its source is still there"), "{error}");
}

#[tokio::test]
async fn ux_ask_8_the_tool_hears_that_a_source_was_forgotten_and_what_rested_on_it() {
    let (db, _dir) = test_db().await;
    crate::page_waits::open_all(&db).await;
    two_source_page(&db).await;
    let token = claim(&db, "page_t", &ReadScope::Global, None)
        .await
        .unwrap()
        .token
        .unwrap();
    rewrite(&db, &token, BODY_AB).await.unwrap();
    db.forget_memory("mem_b", "you", "").await.unwrap();

    let claimed = claim(&db, "page_t", &ReadScope::Global, None)
        .await
        .unwrap();

    assert_eq!(claimed.stale_reason, "source_removed");
    assert!(
        claimed
            .note
            .contains("cite only what was removed:\n- Nightly backups copy"),
        "{}",
        claimed.note
    );
    let done = rewrite(&db, &claimed.token.unwrap(), BODY_A).await.unwrap();
    assert_eq!(done.outcome, "written");
    // Once it was dealt with, the next change is an ordinary one.
    let later = (chrono::Utc::now() + chrono::Duration::seconds(5)).to_rfc3339();
    db.keep_page_outdated("page_t", &later, "source_updated")
        .await
        .unwrap();
    let next = claim(&db, "page_t", &ReadScope::Global, None)
        .await
        .unwrap();
    assert_eq!(next.stale_reason, "source_updated");
}

/// A page that mostly rested on a forgotten source may get much shorter; any
/// other refusal of the write is said, and the page stays claimed.
#[tokio::test]
async fn ux_ask_8_a_refused_update_says_why_and_can_be_put_right() {
    let (db, _dir) = test_db().await;
    crate::page_waits::open_all(&db).await;
    two_source_page(&db).await;
    let token = claim(&db, "page_t", &ReadScope::Global, None)
        .await
        .unwrap()
        .token
        .unwrap();
    let many = format!(
        "{BODY_AB} Backups of the SQLite file go to iCloud Drive [2]. \
         iCloud Drive has the nightly backups [2]. The SQLite file has nightly backups [2]. \
         Nightly, iCloud Drive gets a copy of the SQLite file [2]."
    );
    rewrite(&db, &token, &many).await.unwrap();
    db.forget_memory("mem_b", "you", "").await.unwrap();
    let token = claim(&db, "page_t", &ReadScope::Global, None)
        .await
        .unwrap()
        .token
        .unwrap();

    let twice = format!("{BODY_A} {BODY_A}\n\n{BODY_A} {BODY_A}");
    let error = rewrite(&db, &token, &twice).await.unwrap_err();
    assert!(matches!(error, SteepError::Invalid(_)), "{error}");
    assert!(
        error.to_string().contains("repeats a whole paragraph"),
        "{error}"
    );

    assert!(BODY_A.len() * 2 < many.len());
    let done = rewrite(&db, &token, BODY_A).await.unwrap();
    assert_eq!(done.outcome, "written");
}

/// The old memory still says it; the newer one says otherwise.
#[tokio::test]
async fn ux_ask_8_a_newer_source_wins_over_one_that_still_says_it() {
    let apart = "The fee is now $12.";
    let both = "- The fee is $9.\n- Update in May: the fee is now $12.";
    for (newer, quote, lands) in [
        (apart, "$12", true),
        (apart, "$15", false),
        (apart, "The fee is $9.", false),
        (apart, "fee", false),
        // One source that tells what was so and what is so now.
        (both, "$12", true),
        (both, "$9", false),
        // About something else, in a newer source or in one that still says it.
        ("Members pay by card every month.", "by card", false),
        (
            "The fee is $9. Members pay by card every month.",
            "by card",
            false,
        ),
    ] {
        let (db, _dir) = test_db().await;
        memory(
            &db,
            "mem_a",
            "The fee is $9. Members pay by card every month.",
        )
        .await;
        db.age_memories(3600).await;
        memory(&db, "mem_b", newer).await;
        stale_page(&db, "page_t", &["mem_a", "mem_b"]).await;
        let before = "The fee is $9. Members pay by card every month.";
        db.update_page_content("page_t", before, &["mem_a", "mem_b"], "distill")
            .await
            .unwrap();
        db.set_page_stale("page_t", "source_updated").await.unwrap();
        let claimed = claim(&db, "page_t", &ReadScope::Global, None)
            .await
            .unwrap();
        let said = [SteepLeftOut {
            sentence: "The fee is $9.".into(),
            why: "no_longer_true".into(),
            quote: Some(quote.into()),
        }];
        let done = commit_saying(
            &db,
            &claimed.token.unwrap(),
            STEEP_ACTION_REWRITE,
            Some("Members pay by card every month [1]. New price: the fee is now $12 [2]."),
            &[],
            &said,
            None,
            None,
        )
        .await;
        assert_eq!(done.is_ok(), lands, "{newer} {quote}: {:?}", done.err());
    }
}

/// A passage was cut from a source that is still there. The page that repeats
/// it does not leave the list as "still accurate", nor by keeping it unsaid.
#[tokio::test]
async fn ux_ask_8_a_page_that_says_what_its_source_cut_stays_marked() {
    let (db, _dir) = crate::db::tests::test_db().await;
    crate::page_waits::open_all(&db).await;
    let cut = "Refunds are approved by hand every Friday.";
    memory(&db, "mem_a", &format!("{SRC_A} {cut}")).await;
    stale_page(&db, "page_t", &["mem_a"]).await;
    let global = ReadScope::Global;
    let claimed = claim(&db, "page_t", &global, None).await.unwrap();
    let body = format!("{BODY_A} Refunds are approved by hand every Friday [1].");
    let write = |token: String, body: String, said: Vec<SteepLeftOut>| {
        let db = &db;
        async move {
            let action = STEEP_ACTION_REWRITE;
            commit_saying(db, &token, action, Some(&body), &[], &said, None, None).await
        }
    };
    write(claimed.token.unwrap(), body.clone(), vec![])
        .await
        .unwrap();

    // Said in other words, it is still accurate.
    db.update_memory(
        "mem_a",
        &format!("{SRC_A} Each Friday, refunds are approved by hand."),
    )
    .await
    .unwrap();
    db.set_page_stale("page_t", "source_updated").await.unwrap();
    let token = claim(&db, "page_t", &global, None)
        .await
        .unwrap()
        .token
        .unwrap();
    commit(
        &db,
        &token,
        STEEP_ACTION_STILL_ACCURATE,
        None,
        &[],
        None,
        None,
    )
    .await
    .unwrap();

    db.update_memory("mem_a", SRC_A).await.unwrap();
    db.set_page_stale("page_t", "source_updated").await.unwrap();
    let claimed = claim(&db, "page_t", &global, None).await.unwrap();
    assert!(claimed.note.contains(cut), "{}", claimed.note);
    let token = claimed.token.unwrap();
    let refused = commit(
        &db,
        &token,
        STEEP_ACTION_STILL_ACCURATE,
        None,
        &[],
        None,
        None,
    )
    .await;
    let refused = refused.unwrap_err().to_string();
    assert!(refused.contains(cut), "{refused}");
    let kept = write(token.clone(), body, vec![]).await.unwrap_err();
    assert!(kept.to_string().contains(cut), "{kept}");
    assert!(page(&db, "page_t").await.stale_reason.is_some());

    // Checked again meanwhile, the page's citations no longer say that its
    // source once said it.
    let recheck = serde_json::json!([
        {"occurrence": 1, "marker": 1, "source_kind": "memory", "locator": "mem_a",
         "score": 1.0, "status": "verified", "scope": "sentence"},
        {"occurrence": 2, "marker": 1, "source_kind": "memory", "locator": "mem_a",
         "score": 0.1, "status": "unverified", "scope": "paragraph"},
    ]);
    db.set_page_citations("page_t", Some(&recheck.to_string()))
        .await
        .unwrap();
    db.update_memory("mem_a", &format!("{SRC_A} It is free."))
        .await
        .unwrap();
    db.steep_leases().release("page_t", &token);
    let token = claim(&db, "page_t", &global, None).await.unwrap();
    assert!(token.note.contains(cut), "{}", token.note);
    let token = token.token.unwrap();

    let said = vec![SteepLeftOut {
        sentence: cut.into(),
        why: "source_gone".into(),
        quote: None,
    }];
    write(token, BODY_A.into(), said).await.unwrap();
    let after = page(&db, "page_t").await;
    assert_eq!((after.content.as_str(), after.stale_reason), (BODY_A, None));
}

/// A section goes from a file, or the whole file does. The lines the page took
/// from it are named although they cite nothing, code and list items too, and
/// the page is not called up to date while one is left.
#[tokio::test]
async fn ux_ask_8_uncited_lines_from_a_cut_part_are_named() {
    let kept = "Members pay by card every month [1].";
    let lost = [
        "- Refunds are approved by hand every Friday.",
        "billing refund --approve",
    ];
    let body = format!(
        "{kept}\n\n## Refunds\n\n{}\n\n```bash\n{}\n```",
        lost[0], lost[1]
    );
    let section = "Refunds are approved by hand every Friday.\n\nbilling refund --approve";
    for whole in [false, true] {
        let (db, _dir) = crate::db::tests::test_db().await;
        crate::page_waits::open_all(&db).await;
        let fee = "Members pay by card every month.";
        let one = if whole {
            fee.into()
        } else {
            format!("{fee}\n\n{section}")
        };
        memory(&db, "mem_a", &one).await;
        memory(&db, "mem_b", if whole { section } else { SRC_A }).await;
        stale_page(&db, "page_t", &["mem_a", "mem_b"]).await;
        db.update_page_content("page_t", &body, &["mem_a", "mem_b"], "re_distill")
            .await
            .unwrap();
        if whole {
            db.delete_by_source_id("memory", "mem_b").await.unwrap();
        } else {
            db.update_memory("mem_a", fee).await.unwrap();
        }
        let global = ReadScope::Global;
        let claimed = claim(&db, "page_t", &global, None).await.unwrap();
        for line in lost {
            assert!(claimed.note.contains(line), "{line}: {}", claimed.note);
        }
        assert!(!claimed.note.contains("Members pay"), "{}", claimed.note);
        let token = claimed.token.unwrap();
        let write = |body: String, said: Vec<SteepLeftOut>| {
            let (db, token) = (&db, token.clone());
            async move {
                let action = STEEP_ACTION_REWRITE;
                commit_saying(db, &token, action, Some(&body), &[], &said, None, None).await
            }
        };
        let refused = write(body.clone(), vec![]).await.unwrap_err().to_string();
        assert!(refused.contains(lost[1]), "{refused}");
        assert!(page(&db, "page_t").await.stale_reason.is_some());
        let said = vec![SteepLeftOut {
            sentence: lost[0].into(),
            why: "source_gone".into(),
            quote: None,
        }];
        write(kept.into(), said).await.unwrap();
        let after = page(&db, "page_t").await;
        assert_eq!((after.content.as_str(), after.stale_reason), (kept, None));
    }
}

/// Pages of the shapes that failed the test on new pages: every line of what
/// went is named, whatever it is, and nothing else.
#[tokio::test]
async fn ux_ask_8_each_line_of_what_went_is_named_and_no_other() {
    let kettle = "Pebble is a small kettle controller.";
    let timer = "## Boil on a timer\n\nYou can start a boil at a set time.\n\n\
        Write the time in the config file:\n\n```toml\n[timer]\nstart = \"06:30\"\n```\n\n\
        - The timer needs the clock module.\n- It repeats every day.\n\n\
        Hold the button to cancel a timer.";
    let rinse = "## Cleaning\n\nRinse the tank once a week.";
    let rules = "1. Read the rules folder.\n";
    let preview = "2. Show a short preview:\n```\n### no-late-mail\n**Status**: \u{2705} On\n```\n";
    let ask = "3. Ask which rule to change.";
    let delay = "The delay is on by default.";
    let chinese =
        "\u{58F6}\u{88E1}\u{7684}\u{6C34}\u{6BCF}\u{5929}\u{63DB}\u{4E00}\u{6B21}\u{3002}";
    for (page_text, one, two, left, named, not) in [
        (
            format!("{kettle}\n\n{timer}\n\n{rinse}"),
            kettle.to_string(),
            format!("{timer}\n\n{rinse}"),
            Some(rinse.to_string()),
            vec![
                "set time",
                "Write the time",
                "[timer]",
                "06:30",
                "clock module",
                "repeats every day",
                "Hold the button",
            ],
            vec!["Pebble", "Rinse"],
        ),
        (
            format!("{kettle}\n\n{timer}"),
            kettle.to_string(),
            timer.to_string(),
            None,
            vec!["Write the time", "06:30", "clock module"],
            vec!["Pebble"],
        ),
        (
            format!("{rules}{preview}{ask}"),
            format!("{rules}{preview}{ask}"),
            kettle.to_string(),
            None,
            vec![],
            vec!["Read the rules", "short preview", "\n- ```"],
        ),
        (
            format!("Otter answers in the team room.\n\n\u{1F9A6}\n\n{delay}"),
            "Otter answers in the team room. \u{1F9A6} Replies can be delayed.".to_string(),
            delay.to_string(),
            None,
            vec![delay],
            vec!["\u{1F9A6}", "Otter answers"],
        ),
        // A number that changed; the words around it did not.
        (
            format!("{kettle}\n\n- Retention: 30 days"),
            kettle.to_string(),
            "Retention: 30 days".to_string(),
            Some("Retention: 90 days".to_string()),
            vec!["No source says all of this", "30 days"],
            vec!["Pebble"],
        ),
        // The new number starts with the old one.
        (
            format!("{kettle}\n\n- timeout = 30"),
            kettle.to_string(),
            "timeout = 30".to_string(),
            Some("timeout = 300".to_string()),
            vec!["No source says all of this", "timeout = 30"],
            vec!["Pebble"],
        ),
        // Nothing to go by: said so, and they may stay.
        (
            format!("{kettle}\n\n{chinese}\n\nIt is 5 cm.\n\nWe pay $12."),
            format!("{kettle} We pay $12 a year."),
            "Its lid is made of steel.".to_string(),
            None,
            vec!["can't tell whether", chinese, "5 cm"],
            vec!["No source says all of this", "Pebble", "$12"],
        ),
    ] {
        let (db, _dir) = crate::db::tests::test_db().await;
        crate::page_waits::open_all(&db).await;
        memory(&db, "mem_a", &one).await;
        memory(&db, "mem_b", &two).await;
        stale_page(&db, "page_t", &["mem_a", "mem_b"]).await;
        db.update_page_content("page_t", &page_text, &["mem_a", "mem_b"], "re_distill")
            .await
            .unwrap();
        match left {
            Some(left) => db.update_memory("mem_b", &left).await.unwrap(),
            None => db.delete_by_source_id("memory", "mem_b").await.unwrap(),
        }
        let claimed = claim(&db, "page_t", &ReadScope::Global, None)
            .await
            .unwrap();
        for line in named {
            assert!(claimed.note.contains(line), "{line}: {}", claimed.note);
        }
        for line in not {
            assert!(!claimed.note.contains(line), "{line}: {}", claimed.note);
        }
    }
}

/// With a source gone, a line no other source says may have come from it, so a
/// page with one is not up to date.
#[tokio::test]
async fn ux_ask_8_a_line_wenlan_cannot_check_keeps_the_page_marked() {
    let (db, _dir) = crate::db::tests::test_db().await;
    crate::page_waits::open_all(&db).await;
    memory(&db, "mem_a", "Members pay by card every month.").await;
    memory(&db, "mem_b", "Refunds are approved by hand every Friday.").await;
    let odd = "Money goes back once someone looks at it.";
    let body = format!("Members pay by card every month [1]. {odd}");
    stale_page(&db, "page_t", &["mem_a", "mem_b"]).await;
    db.update_page_content("page_t", &body, &["mem_a", "mem_b"], "re_distill")
        .await
        .unwrap();
    db.delete_by_source_id("memory", "mem_b").await.unwrap();
    let claimed = claim(&db, "page_t", &ReadScope::Global, None)
        .await
        .unwrap();
    assert!(claimed.note.contains(odd), "{}", claimed.note);
    let refused = rewrite(&db, &claimed.token.unwrap(), &body).await;
    assert!(refused.unwrap_err().to_string().contains(odd));
    assert!(page(&db, "page_t").await.stale_reason.is_some());
}

/// A true sentence that stands on the page three times still does after an
/// update about something else.
#[tokio::test]
async fn ux_ask_8_a_repeated_sentence_stays() {
    let (db, _dir) = test_db().await;
    memory(&db, "mem_a", "Members pay by card every month.").await;
    let pay = "Members pay by card every month [1].";
    let body = format!("{pay}\n\n## Fees\n\n{pay}\n\n## Billing\n\n{pay}");
    let token = claimed_page(&db, &body, &["mem_a"]).await;
    let said = [SteepLeftOut {
        sentence: "Members pay by card every month.".into(),
        why: "repeated".into(),
        quote: Some("Members pay by card every month.".into()),
    }];
    let action = STEEP_ACTION_REWRITE;
    let refused = commit_saying(&db, &token, action, Some(pay), &[], &said, None, None).await;
    let refused = refused.unwrap_err().to_string();
    assert!(refused.contains("said both before"), "{refused}");
}

/// A page as a tool wrote it, waiting for an update, claimed.
async fn claimed_page(db: &MemoryDB, body: &str, sources: &[&str]) -> String {
    stale_page(db, "page_t", sources).await;
    db.update_page_content("page_t", body, sources, "re_distill")
        .await
        .unwrap();
    db.set_page_stale("page_t", "source_updated").await.unwrap();
    let claimed = claim(db, "page_t", &ReadScope::Global, None).await;
    claimed.unwrap().token.unwrap()
}

#[tokio::test]
async fn ux_ask_8_a_value_left_in_another_place_is_asked_about_once() {
    let (db, _dir) = test_db().await;
    memory(&db, "mem_a", "The Tally plan costs $15 a month.").await;
    let body = "The Tally plan costs $12 a month [1].\n\nA year of the Tally plan is twelve \
                payments of $12 [1].\n\nLunch on Friday was $12 too [1].";
    let token = claimed_page(&db, body, &["mem_a"]).await;
    let half = body.replacen("$12", "$15", 1);
    let said = vec![SteepLeftOut {
        sentence: "The Tally plan costs $12 a month.".into(),
        why: "no_longer_true".into(),
        quote: Some("costs $15 a month".into()),
    }];
    let write = || {
        let action = STEEP_ACTION_REWRITE;
        commit_saying(&db, &token, action, Some(&half), &[], &said, None, None)
    };
    let asked = write().await.unwrap_err().to_string();
    assert!(asked.contains("$12: a year of the tally plan"), "{asked}");
    assert!(!asked.contains("lunch"), "{asked}");
    // The same again is the answer that it is right.
    assert_eq!(write().await.unwrap().outcome, "written");
}

/// On 2026-12-29 three pages were refused again and again for sentences their
/// sources never said, which the update had to keep word for word.
#[tokio::test]
async fn an_update_answers_only_for_the_sentences_it_writes() {
    let (db, _dir) = test_db().await;
    memory(&db, "mem_a", SRC_A).await;
    memory(&db, "mem_b", "每晚的備份會存到雲端硬碟。").await;
    let old = "Refunds take a week [1].\n\nGuests may not export reports [1].\n\n\
               Winter tires go on in November [1].";
    let token = claimed_page(&db, old, &["mem_a", "mem_b"]).await;

    let invented = "The office parrot answers every support call.";
    for cite in ["", " [1]"] {
        let refused = rewrite(&db, &token, &format!("{old}\n\n{invented}{cite}")).await;
        let refused = refused.unwrap_err();
        assert!(matches!(refused, SteepError::CitationGate(_)));
        let refused = refused.to_string();
        assert!(refused.ends_with(&format!("\n- {invented}")), "{refused}");
    }

    // One in another language than its source can't share its words.
    let body = format!("{old}\n\n{BODY_A}\n\nBackups go to a cloud drive each night [2].");
    let done = rewrite(&db, &token, &body).await.unwrap();
    assert_eq!(done.outcome, "written");
}

/// A sentence with more to say than its short source stays said while that
/// source stands, whatever changes in another one.
#[tokio::test]
async fn ux_ask_8_a_short_source_that_stands_keeps_its_sentence() {
    let (db, _dir) = crate::db::tests::test_db().await;
    memory(&db, "mem_a", "Tally uses SQLite.").await;
    memory(&db, "mem_b", SRC_B).await;
    stale_page(&db, "page_t", &["mem_a", "mem_b"]).await;
    let global = ReadScope::Global;
    let token = claim(&db, "page_t", &global, None).await.unwrap().token;
    let long = "Tally, the invoice app for small shops in Taiwan, keeps its books in SQLite";
    let body = format!("{long} [1]. Nightly backups copy the SQLite file to iCloud Drive [2].");
    rewrite(&db, &token.unwrap(), &body).await.unwrap();

    db.update_memory("mem_b", &format!("{SRC_B} They run at two."))
        .await
        .unwrap();
    db.set_page_stale("page_t", "source_updated").await.unwrap();
    let claimed = claim(&db, "page_t", &global, None).await.unwrap();
    assert!(!claimed.note.contains(long), "{}", claimed.note);
}

#[test]
fn ux_ask_8_a_line_one_of_whose_sources_a_check_backed_is_settled() {
    let cite = |occurrence: u32, status: &str| -> wenlan_types::authorship::SentenceCitation {
        serde_json::from_value(serde_json::json!({
            "occurrence": occurrence, "marker": occurrence, "source_kind": "memory",
            "locator": format!("mem_{occurrence}"), "status": status,
        }))
        .unwrap()
    };
    assert!(super::not_backed(&[cite(1, "unverified")], &[]));
    assert!(!super::not_backed(
        &[cite(1, "unverified"), cite(2, "verified")],
        &[]
    ));
    assert!(!super::not_backed(&[cite(1, "unevaluated")], &[]));
}

#[tokio::test]
async fn ux_ask_8_one_lost_citation_keeps_the_page_marked_but_not_the_sentence_gone() {
    let words = "Nightly backups copy the SQLite file to iCloud Drive";
    let line = format!("{words} [1][2].");
    for other in ["verified", "unverified"] {
        let (db, _dir) = test_db().await;
        memory(&db, "mem_a", words).await;
        memory(
            &db,
            "mem_b",
            &format!("{words}. Restores work every Friday."),
        )
        .await;
        let sources: Vec<_> = ["mem_a", "mem_b"]
            .iter()
            .zip(1..)
            .map(|(id, index)| crate::citations::NumberedSource {
                index,
                source_kind: "memory".into(),
                locator: (*id).into(),
                text: words.into(),
            })
            .collect();
        let (_, cites, _) = crate::citations::process_citation_output(&line, &sources);
        db.insert_page_with_kind(
            "page_t",
            "Notes",
            None,
            &line,
            None,
            Some("test"),
            &["mem_a", "mem_b"],
            &chrono::Utc::now().to_rfc3339(),
            "distilled",
            "confirmed",
            None,
            Some(&serde_json::to_string(&cites).unwrap()),
        )
        .await
        .unwrap();
        db.update_memory("mem_a", "The backup schedule is undecided.")
            .await
            .unwrap();
        db.set_page_stale("page_t", "source_updated").await.unwrap();
        let mut read = page(&db, "page_t").await;
        read.citations[0].disproven = true;
        read.citations[0].status = "unverified".into();
        read.citations[0].checked_by = Some("test".into());
        read.citations[1].status = other.into();
        read.citations[1].checked_by = Some("test".into());
        db.set_page_citations(
            "page_t",
            Some(&serde_json::to_string(&read.citations).unwrap()),
        )
        .await
        .unwrap();
        assert!(says_what_was_cut(&db, "page_t").await.unwrap(), "{other}");
        let read = page(&db, "page_t").await;
        let named = said_no_more(&db, &read).await.unwrap();
        assert!(named.contains(&line), "{other}: {named:?}");
        let sources = surviving_sources(&db, &read.source_memory_ids)
            .await
            .unwrap();
        let cut = cut_from_sources(&db, &read, &sources, &[], false)
            .await
            .unwrap();
        assert!(!cut.gone.contains(&line), "{other}");
        let claim = claim(&db, "page_t", &ReadScope::Global, None)
            .await
            .unwrap();
        let token = claim.token.unwrap();
        let error = commit(
            &db,
            &token,
            STEEP_ACTION_STILL_ACCURATE,
            None,
            &[],
            None,
            None,
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(
            error.contains(&line) && error.contains("another source") && error.contains("[1]"),
            "{error}"
        );
        let left = [SteepLeftOut {
            sentence: line.clone(),
            why: "source_gone".into(),
            quote: None,
        }];
        let error = commit_saying(
            &db,
            &token,
            STEEP_ACTION_REWRITE,
            Some("Restores work every Friday [2]."),
            &[],
            &left,
            None,
            None,
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(error.contains("Not accepted"), "{error}");
        let rewritten = format!("{words} [2].");
        assert_eq!(
            rewrite(&db, &token, &rewritten).await.unwrap().outcome,
            "written"
        );
        assert_eq!(page(&db, "page_t").await.content, rewritten);
    }
}

#[tokio::test]
async fn ux_ask_8_a_short_line_counts_as_gone_only_once_its_note_changed() {
    let cases = [
        (
            "### Paper for the next batch\n\nThe printer needs these colours. [1]\n\n| Copy | Paper |\n| --- | --- |\n| Top | Yellow |\n| Bottom | White |",
            "Order slips at the pottery stall\n\nNext batch for printer: top yellow, bottom white.",
            "We decided to print the top copy of the next batch of pottery order slips on pink paper instead of yellow.",
            "Order slips at the pottery stall\n\nNext batch for printer: top pink, bottom white.",
            "The printer needs these colours. [1]",
        ),
        (
            "### What to record\n\n- Which paw he lifts [1]\n- Where he was walking [1]\n- Whether he stopped to rest [1]",
            "Record paw lifted, walking location and whether he stopped to rest.",
            "We decided to give the clinic Brisketuff's limp update in person instead of calling.",
            "Record walking location and whether he stopped to rest.",
            "- Which paw he lifts [1]",
        ),
        (
            "### Shipping schedule for Monday pickup\n\n- Overnight express surcharge $12 [1]",
            "Shipping schedule for Monday pickup. Express fee is $12.",
            "We decided to pack the Monday parcels in paper instead of foam.",
            "Shipping schedule for Monday pickup. Express fee is $18.",
            "- Overnight express surcharge $12 [1]",
        ),
        // An imported chat that grew: nothing records that it did.
        (
            "### What to record\n\n- Which paw he lifts [1]\n- Where he was walking [1]\n- Whether he stopped to rest [1]",
            "Record paw lifted, walking location and whether he stopped to rest.",
            "We decided to give the clinic Brisketuff's limp update in person instead of calling.",
            "Record paw lifted, walking location and whether he stopped to rest. No, leave the paw out.",
            "- Which paw he lifts [1]",
        ),
    ];
    for (at, (body, source, decision, later, line)) in cases.into_iter().enumerate() {
        let chat = at == 3;
        let id = if chat { "import_claude_a" } else { "mem_a" };
        let (db, _dir) = crate::db::tests::test_db().await;
        memory(&db, id, source).await;
        let numbered = crate::citations::NumberedSource {
            index: 1,
            source_kind: "memory".into(),
            locator: id.into(),
            text: source.into(),
        };
        let (_, cites, _) = crate::citations::process_citation_output(body, &[numbered]);
        assert!(cites[0].shares_words() && cites[0].scope == "sentence");
        db.insert_page_with_kind(
            "page_t",
            "Notes",
            None,
            body,
            None,
            Some("test"),
            &[id],
            &chrono::Utc::now().to_rfc3339(),
            "distilled",
            "confirmed",
            None,
            Some(&serde_json::to_string(&cites).unwrap()),
        )
        .await
        .unwrap();
        memory(&db, "mem_b", decision).await;
        db.link_page_source("page_t", "mem_b", "manual")
            .await
            .unwrap();
        let next = claim(&db, "page_t", &ReadScope::Global, None)
            .await
            .unwrap();
        assert_eq!(next.plan, STEEP_PLAN_REWRITE, "case {at}: {}", next.note);
        assert!(next.sources.iter().any(|s| s.text == decision), "case {at}");
        assert!(
            !says_what_was_cut(&db, "page_t").await.unwrap(),
            "case {at}: {}",
            next.note
        );
        if chat {
            db.extend_raw_import_memory(id, later).await.unwrap();
        } else {
            db.update_memory(id, later).await.unwrap();
        }
        let cut = said_no_more(&db, &page(&db, "page_t").await).await.unwrap();
        assert!(
            cut.iter().any(|text| text == line),
            "case {at}, {line}: {cut:?}"
        );
        // A check that read the grown chat and could not settle the line.
        if chat {
            let mut read = page(&db, "page_t").await;
            for cite in &mut read.citations {
                let (version, text) = db.cited_source_state(id).await.unwrap().unwrap();
                cite.cited_version = Some(version);
                cite.cited_digest = Some(crate::db::sentence_history::cited_text_digest(&text));
                cite.checked_by = Some("unsettled".into());
            }
            let json = serde_json::to_string(&read.citations).unwrap();
            db.set_page_citations("page_t", Some(&json)).await.unwrap();
            let read = page(&db, "page_t").await;
            assert!(read.citations.iter().all(|cite| cite.checked_by.is_some()));
            let cut = said_no_more(&db, &read).await.unwrap();
            assert!(cut.iter().any(|text| text == line), "{cut:?}");
        }
    }
}

#[tokio::test]
async fn ux_who_2_a_move_and_rename_leave_the_text_the_ais_own() {
    let (db, _dir) = crate::db::tests::test_db().await;
    let global = ReadScope::Global;
    db.create_space("test", None, false).await.unwrap();
    memory(&db, "mem_a", SRC_A).await;
    memory(&db, "mem_b", SRC_B).await;
    for (id, mine) in [("ai", false), ("mixed", true)] {
        db.insert_page_with_basis(
            id,
            id,
            None,
            BODY_A,
            None,
            None,
            &["mem_a", "mem_b"],
            &chrono::Utc::now().to_rfc3339(),
            "authored",
            "unconfirmed",
            None,
            None,
            &[],
            "codex",
            None,
            &[],
            None,
        )
        .await
        .unwrap();
        db.set_page_space(id, Some("test"), 1, &global)
            .await
            .unwrap();
        let title = format!("Invoices {id}");
        crate::post_write::rename_page(&db, id, &title, 2, &global, None)
            .await
            .unwrap();
        if mine {
            db.update_page_content(
                id,
                &format!("{BODY_A}\nI keep paper receipts."),
                &["mem_a", "mem_b"],
                "revision_accept",
            )
            .await
            .unwrap();
        }
        db.set_page_stale(id, "source_updated").await.unwrap();
        let before = page(&db, id).await;
        let work = claim(&db, id, &global, None).await.unwrap();
        let done = rewrite(&db, &work.token.unwrap(), BODY_AB).await.unwrap();
        let after = page(&db, id).await;
        assert_eq!(after.title, title);
        assert_eq!(after.space.as_deref(), Some("test"));
        assert_eq!(
            db.get_pending_revision_for(id).await.unwrap().is_some(),
            mine
        );
        if mine {
            assert_eq!(work.plan, STEEP_PLAN_REVIEW_CARD);
            assert_eq!(done.outcome, "review_card");
            assert_eq!(after.content, before.content);
        } else {
            assert_eq!(work.plan, STEEP_PLAN_REWRITE);
            assert_eq!(done.outcome, "written");
            assert_eq!(after.content, BODY_AB);
        }
    }
}
