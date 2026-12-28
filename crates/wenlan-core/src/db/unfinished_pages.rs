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
            // A title alone says nothing a tool could use.
            !page.content.trim().is_empty()
                && !members.contains(&page.id)
                && fits_query(query, &page.title, &page.content)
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

/// How much of a draft is compared with the question.
const COMPARED_CHARS: usize = 20_000;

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

/// A text as its words only, lowercase, so that it can be looked for whole.
fn plain(text: &str) -> String {
    let text = text.to_lowercase();
    let words: Vec<&str> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    format!(" {} ", words.join(" "))
}

/// Whether the question says the page's name. A name with a single word of its
/// own ("My notes", "Plan") is said by chance too often, so it has to be the
/// whole question.
fn says_title(query: &str, title: &str) -> bool {
    let (asked, name) = (plain(query), plain(title));
    if name.trim().is_empty() {
        return false;
    }
    if asked == name {
        return true;
    }
    pieces(title).len() != 1
        && if unspaced(&name) {
            name.trim().chars().count() > 2 && asked.contains(name.trim())
        } else {
            name.trim().contains(' ') && asked.contains(&name)
        }
}

/// Whether a draft is what `query` asks about: the query says its title, or at
/// least half of what it is about is on the page. Two topics need two matches,
/// and one character is no topic by itself.
fn fits_query(query: &str, title: &str, content: &str) -> bool {
    if says_title(query, title) {
        return true;
    }
    let asked = pieces(query);
    let start: String = content.chars().take(COMPARED_CHARS).collect();
    let page = format!("{title}\n{start}").to_lowercase();
    let on_page = pieces(&page);
    let is_topic = |piece: &&String| piece.chars().count() > 1;
    let found: Vec<&String> = asked
        .iter()
        .filter(|asked| {
            if unspaced(asked) {
                page.contains(asked.as_str())
            } else {
                on_page.iter().any(|word| same_word(asked, word))
            }
        })
        .collect();
    let topics = asked.iter().filter(is_topic).count();
    found.iter().any(is_topic) && found.len() >= topics.min(2) && found.len() * 2 >= asked.len()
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
            "countertops",
            "cabinet paint colour",
        ] {
            assert!(fits_query(query, "Kitchen plan", body), "{query}");
        }
        for query in [
            "garden plan",
            "what is the",
            "",
            "kitchen lease contract",
            "ask",
        ] {
            let fits = fits_query(query, "Kitchen plan", "Paint it, taskbar and all.");
            assert!(!fits, "{query}");
        }
        assert!(!fits_query("anything", "", "Other words"));
        // A one-word title is no name, but it is found by that word alone.
        assert!(!fits_query("the auth plan for the API", "Plan", "Buy milk"));
        assert!(fits_query("plan", "Plan", "Buy milk"));
        // The words of asking are no topic.
        let mine = "can you check my notes about the API";
        assert!(!fits_query(mine, "My notes", "Buy milk"));
        let roses = "I decided on roses, and wrote about them";
        assert!(!fits_query("what did I decide about pricing", "", roses));
        for query in ["tell me about roses", "read my draft about roses"] {
            assert!(fits_query(query, "", roses), "{query}");
        }
        for query in ["what's my plan", "find my plan"] {
            assert!(fits_query(query, "Plan", "Buy milk"), "{query}");
        }
        // A name made of such words is still a name.
        for query in ["about us", "what does the About us page say"] {
            assert!(fits_query(query, "About us", "Buy milk"), "{query}");
        }
        assert!(fits_query("draft", "Draft", "Buy milk"));
    }

    #[test]
    fn a_draft_fits_a_question_in_chinese() {
        let body = "把櫥櫃漆成綠色，檯面問問小美。";
        for query in [
            "我的廚房計畫寫了什麼",
            "櫥櫃",
            "櫥櫃要漆什麼顏色",
            "廚房的櫥櫃顏色",
            "櫥櫃怎麼樣",
        ] {
            assert!(fits_query(query, "廚房計畫", body), "{query}");
        }
        for query in ["花園", "花園要漆什麼顏色", "這是什麼", "下週的旅行安排"]
        {
            assert!(!fits_query(query, "廚房計畫", body), "{query}");
        }
        let diary = "今天很累，因為工作沒做完，下次早點來。";
        for query in [
            "怎麼做",
            "這是為什麼",
            "為什麼壞了",
            "今天的天氣",
            "今天有什麼會議",
        ] {
            assert!(!fits_query(query, "日記", diary), "{query}");
        }
        for (query, title) in [
            ("計畫在哪裡", "計畫"),
            ("API 計畫寫到哪裡", "API 計畫"),
            ("我是誰", "我是誰"),
            ("貓", "貓"),
        ] {
            assert!(fits_query(query, title, diary), "{query}");
        }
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
