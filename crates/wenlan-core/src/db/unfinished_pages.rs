// SPDX-License-Identifier: Apache-2.0
//! Pages the person is still writing, for their own AI tools' lookups.
//!
//! A new page stays a draft until the person leaves it, and search reads only
//! finished pages, so a tool asked about the page on the person's screen said
//! there was none. A draft has no vector and may stop mid-sentence, so it never
//! ranks among the finished pages: the few that fit the words come beside them,
//! named as unfinished. A team member's draft on a shared server is theirs
//! alone and never comes along.

use super::MemoryDB;
use crate::error::WenlanError;
use crate::read_scope::ReadScope;
use std::collections::HashSet;
use wenlan_types::responses::LinkedPage;

/// Newest drafts a lookup reads.
const DRAFTS_READ: usize = 200;

impl MemoryDB {
    /// The person's own drafts that fit `query`, newest first, at most `cap`,
    /// under the same Space and tier rules as a finished page.
    pub async fn unfinished_pages_for(
        &self,
        query: &str,
        scope: &ReadScope,
        caller_trust: &str,
        cap: usize,
    ) -> Result<Vec<LinkedPage>, WenlanError> {
        // Pages as a class need tier 2, the same floor as the ranked pages.
        if cap == 0 || !crate::router::classify::tier_allowed(caller_trust, 2) {
            return Ok(Vec::new());
        }
        let mut drafts = self
            .list_pages_scoped_browse("draft", DRAFTS_READ as i64, 0, scope)
            .await?;
        if drafts.is_empty() {
            return Ok(Vec::new());
        }
        let members = self.member_owned_draft_ids().await?;
        drafts.retain(|page| {
            !members.contains(&page.id) && fits_query(query, &page.title, &page.content)
        });
        Ok(self
            .pages_within_source_tier(drafts, caller_trust)
            .await
            .into_iter()
            .take(cap)
            .map(|page| LinkedPage {
                title: super::page_drafts::initial_note_title(&page.title, &page.content),
                point: super::linked_pages::page_point(&page.content),
                linked_from: Vec::new(),
                confirmed: true,
                updated: super::linked_pages::updated_day(&page.last_modified),
                waiting_for_update: false,
                id: page.id,
                space: page.space,
            })
            .collect())
    }

    async fn member_owned_draft_ids(&self) -> Result<HashSet<String>, WenlanError> {
        let read_error = |e: libsql::Error| WenlanError::VectorDb(format!("draft owners: {e}"));
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                "SELECT page_id FROM page_draft_create_requests WHERE owner_member_id IS NOT NULL",
                (),
            )
            .await
            .map_err(read_error)?;
        let mut ids = HashSet::new();
        while let Some(row) = rows.next().await.map_err(read_error)? {
            ids.insert(row.get(0).map_err(read_error)?);
        }
        Ok(ids)
    }
}

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty() && !crate::retrieval::fts_query::stopwords().contains(word))
        .map(str::to_string)
        .collect()
}

/// Chinese and Japanese put no space between words.
fn unspaced(text: &str) -> bool {
    text.chars().any(|c| c >= '\u{2E80}')
}

/// Whether a draft is what `query` asks about: the query names its title, or
/// two thirds of the query's words are on the page.
fn fits_query(query: &str, title: &str, content: &str) -> bool {
    let asked = words(query);
    if asked.is_empty() {
        return false;
    }
    let titled = words(title);
    let named = |word: &String| {
        asked.contains(word) || (unspaced(word) && asked.iter().any(|a| a.contains(word.as_str())))
    };
    if !titled.is_empty() && titled.iter().all(named) {
        return true;
    }
    let page = format!("{title}\n{content}").to_lowercase();
    let on_page = words(&page);
    let found = asked
        .iter()
        .filter(|asked| {
            if unspaced(asked) {
                page.contains(asked.as_str())
            } else {
                on_page.iter().any(|word| word.starts_with(asked.as_str()))
            }
        })
        .count();
    found * 3 >= asked.len() * 2
}

#[cfg(test)]
mod tests {
    use super::fits_query;
    use crate::db::tests::test_db;
    use crate::read_scope::ReadScope;

    #[test]
    fn a_draft_fits_when_it_is_named_or_holds_most_of_the_words() {
        let body = "Paint the cabinets green. Ask Mira about the countertop.";
        for query in [
            "kitchen plan",
            "what does my Kitchen Plan say about tiles",
            "countertop",
            "cabinet paint colour",
        ] {
            assert!(fits_query(query, "Kitchen plan", body), "{query}");
        }
        for query in ["garden plan", "what is the", "", "kitchen lease contract"] {
            assert!(!fits_query(query, "Kitchen plan", body), "{query}");
        }
        assert!(!fits_query("anything", "", "Other words"));
        assert!(fits_query("我的廚房計畫寫了什麼", "廚房計畫", ""));
        assert!(fits_query("櫥櫃", "廚房計畫", "把櫥櫃漆成綠色"));
        assert!(!fits_query("花園", "廚房計畫", "把櫥櫃漆成綠色"));
    }

    #[tokio::test]
    async fn an_ai_tool_finds_the_page_being_written_in_its_space_only() {
        let (db, _tmp) = test_db().await;
        db.create_space("work", None, false).await.unwrap();
        let draft = db
            .create_page_draft(
                "Kitchen plan",
                "Paint it green, and then",
                Some("work"),
                Some("work"),
            )
            .await
            .unwrap();
        let work = ReadScope::Space("work".to_string());
        let find = |scope: ReadScope, trust: &'static str| {
            let db = &db;
            async move {
                db.unfinished_pages_for("kitchen plan", &scope, trust, 2)
                    .await
                    .unwrap()
            }
        };

        let found = find(work.clone(), "full").await;
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, draft.id);
        assert_eq!(found[0].point, "Paint it green, and then");
        assert_eq!(find(ReadScope::Global, "full").await.len(), 1);
        assert!(find(ReadScope::Space("home".to_string()), "full")
            .await
            .is_empty());
        assert!(find(work.clone(), "unknown").await.is_empty());

        // A finished page is found by search itself.
        db.publish_page_draft(&draft.id, draft.version)
            .await
            .unwrap();
        assert!(find(work, "full").await.is_empty());
    }

    #[tokio::test]
    async fn a_team_members_draft_stays_theirs() {
        let (db, _tmp) = test_db().await;
        let draft = db
            .create_page_draft("Kitchen plan", "Paint it green", None, None)
            .await
            .unwrap();
        db.conn
            .lock()
            .await
            .execute(
                "INSERT OR REPLACE INTO page_draft_create_requests
                   (page_id, title, content, space, workspace, folder_path, owner_member_id)
                 VALUES (?1, 'Kitchen plan', 'Paint it green', NULL, NULL, '', 'member-1')",
                libsql::params![draft.id.clone()],
            )
            .await
            .unwrap();

        let found = db
            .unfinished_pages_for("kitchen plan", &ReadScope::Global, "full", 2)
            .await
            .unwrap();
        assert!(found.is_empty());
    }
}
