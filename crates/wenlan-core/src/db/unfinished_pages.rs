// SPDX-License-Identifier: Apache-2.0
//! Pages the person is still writing, for their own AI tools' lookups.
//!
//! A new page stays a draft until the person leaves it, and search reads only
//! finished pages, so a tool asked about the page on the person's screen said
//! there was none. A draft has no vector and may stop mid-sentence, so it never
//! ranks among the finished pages: the few the question names come beside them,
//! as unfinished. Only names are compared: any two everyday words are somewhere
//! in a longer page, so its text would offer it for questions it has no part in. A team member's draft on a shared server is theirs
//! alone and never comes along.

use super::MemoryDB;
use crate::error::WenlanError;
use crate::read_scope::ReadScope;
use std::collections::HashSet;
use wenlan_types::responses::LinkedPage;

/// Newest drafts a lookup reads.
const DRAFTS_READ: usize = 200;

impl MemoryDB {
    /// The person's own drafts that `query` names, newest first, at most `cap`,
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
            // A title alone says nothing a tool could use.
            !page.content.trim().is_empty()
                && !members.contains(&page.id)
                && names_page(
                    query,
                    &super::page_drafts::initial_note_title(&page.title, &page.content),
                )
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

/// Characters a Chinese question is built around, as `the` and `what` are in
/// English; they part the words that say what it is about.
const FUNCTION_CHARS: &str = "的了是在和與与要有沒没嗎吗呢吧啊我你您他她它們们這这那哪什麼么怎誰谁不也都就把被給给從从到對对說说寫写";

/// Words of asking, which search's own list of common words keeps.
const ASKING_WORDS: &[&str] = &[
    "i", "me", "my", "we", "us", "our", "you", "your", "can", "could", "should", "would", "about",
    "please", "tell", "show", "find", "read", "page", "draft", "say", "write", "wrote",
];

/// The parts of a text that say what it is about: words without the common
/// ones and, where words have no space between them, each pair of characters.
fn pieces(text: &str) -> Vec<String> {
    let mut pieces = Vec::new();
    let text = text.to_lowercase();
    for word in text.split(|c: char| !c.is_alphanumeric() || FUNCTION_CHARS.contains(c)) {
        if word.is_empty()
            || ASKING_WORDS.contains(&word)
            || crate::retrieval::fts_query::stopwords().contains(word)
        {
            continue;
        }
        let chars: Vec<char> = word.chars().collect();
        if unspaced(word) && chars.len() > 2 {
            pieces.extend(chars.windows(2).map(|pair| pair.iter().collect::<String>()));
        } else {
            pieces.push(word.to_string());
        }
    }
    pieces
}

/// Chinese and Japanese put no space between words.
fn unspaced(text: &str) -> bool {
    text.chars().any(|c| c >= '\u{2E80}')
}

/// The same word, or one that begins the other ("counter", "counters"). Short
/// words count only whole: "car" is not "care".
fn same_word(a: &str, b: &str) -> bool {
    let shorter = a.chars().count().min(b.chars().count());
    a == b || (shorter >= 4 && (a.starts_with(b) || b.starts_with(a)))
}

/// A text as its words only, lowercase.
fn plain(text: &str) -> String {
    let text = text.to_lowercase();
    let words: Vec<&str> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    words.join(" ")
}

/// Whether `query` names the page called `title`: it is the title, it says all
/// of a title with two or more words of its own, or it asks for nothing that is
/// not in the title ("find my plan", "Plan"). A title of common words only
/// ("To do") is said in too many questions, so the question has to be it.
fn names_page(query: &str, title: &str) -> bool {
    let name = plain(title);
    if name.is_empty() {
        return false;
    }
    if plain(query) == name {
        return true;
    }
    // One character is no topic: "裡" is left over from "在哪裡".
    let topics = |text: &str| -> Vec<String> {
        let mut pieces = pieces(text);
        pieces.retain(|piece| piece.chars().count() > 1);
        pieces
    };
    let within = |words: &[String], all: &[String]| {
        !words.is_empty()
            && words
                .iter()
                .all(|word| all.iter().any(|a| same_word(word, a)))
    };
    let (asked, name) = (topics(query), topics(title));
    within(&asked, &name) || (name.len() > 1 && within(&name, &asked))
}

#[cfg(test)]
mod tests {
    use super::names_page;
    use crate::db::tests::test_db;
    use crate::read_scope::ReadScope;

    #[test]
    fn a_question_names_a_page_by_its_title() {
        for (query, title) in [
            ("kitchen plan", "Kitchen plan"),
            ("what does my Kitchen Plan say about tiles", "Kitchen plan"),
            ("the kitchen page", "Kitchen plan"),
            ("kitchens", "Kitchen plan"),
            ("what's my plan", "Plan"),
            ("find my plan", "Plan"),
            ("about us", "About us"),
            ("draft", "Draft"),
            ("我的廚房計畫寫了什麼", "廚房計畫"),
            ("廚房計畫", "廚房計畫"),
            ("計畫在哪裡", "計畫"),
            ("API 計畫寫到哪裡", "API 計畫"),
            ("我是誰", "我是誰"),
            ("貓", "貓"),
        ] {
            assert!(names_page(query, title), "{query} / {title}");
        }
    }

    #[test]
    fn an_everyday_question_names_no_page() {
        for (query, title) in [
            ("garden plan", "Kitchen plan"),
            ("kitchen lease contract", "Kitchen plan"),
            ("the auth plan for the API", "Plan"),
            ("can you check my notes about the API", "My notes"),
            ("what did we decide about pricing", "Meeting with Sam"),
            ("what is the", "Kitchen plan"),
            ("what do I need to do today", "To do"),
            ("tell me about us history", "About us"),
            ("", "Kitchen plan"),
            ("anything", ""),
            ("怎麼做", "日記"),
            ("今天的天氣", "日記"),
            ("花園要漆什麼顏色", "廚房計畫"),
        ] {
            assert!(!names_page(query, title), "{query} / {title}");
        }
    }

    #[tokio::test]
    async fn ux_find_12_an_ai_tool_finds_the_page_being_written_in_its_space_only() {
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
