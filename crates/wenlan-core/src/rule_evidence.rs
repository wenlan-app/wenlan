// SPDX-License-Identifier: Apache-2.0
//! The evidence bar for a rule (UX-SKILL-51). A line a page gives passes only
//! when every sentence it quotes is the person's own words: written, edited or
//! accepted by them. A sentence Wenlan or an AI wrote stays on its page as
//! what Wenlan knows and never reaches their tools. The weekly pass
//! (UX-SKILL-54) uses the same type for what the person typed in two or more
//! separate conversations.
//!
//! A sentence whose writer nobody can name (a page older than per-version
//! history) does not count as the person's here: it is probably why lines
//! with an "unknown" origin looked traced.

use std::collections::{BTreeSet, HashMap};

use wenlan_types::authorship::{PageSentencesResponse, SentenceAuthor};
use wenlan_types::SkillLine;

use crate::db::MemoryDB;
use crate::skill_grow::{citation_free, sentences_quoted, whole_sentence_matches};
use crate::WenlanError;

/// How many separate conversations something the person typed must show up
/// in for the weekly pass (UX-SKILL-54). A page line never counts these.
pub const SESSIONS_NEEDED: usize = 2;

/// What a line rests on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Evidence {
    /// What the line quotes is the person's own: written, edited or accepted
    /// by them. Also a line they wrote, saved or edited.
    pub own_words: bool,
    /// The separate conversations behind the line, as `tool:external id`. One
    /// chat imported twice counts once.
    pub sessions: BTreeSet<String>,
    /// The memories the quoted sentences cite.
    pub memory_ids: BTreeSet<String>,
}

impl Evidence {
    /// The bar: the person's own words, or two separate conversations.
    pub fn passes(&self) -> bool {
        self.own_words || self.sessions.len() >= SESSIONS_NEEDED
    }

    /// Evidence that needs no lookup: the person made this line themselves.
    pub fn the_persons_own() -> Self {
        Self {
            own_words: true,
            ..Self::default()
        }
    }
}

/// Whether a page sentence's own words are the person's: they wrote, edited
/// or accepted it. An AI's sentence, an AI chat's imported words and a
/// sentence nobody can name the writer of are not.
fn sentence_is_the_persons(author: SentenceAuthor) -> bool {
    author == SentenceAuthor::Person
}

/// Who wrote what, read once per page for one pass.
#[derive(Default)]
pub struct SentenceReads {
    pages: HashMap<String, PageSentencesResponse>,
}

impl SentenceReads {
    async fn of(
        &mut self,
        db: &MemoryDB,
        page_id: &str,
    ) -> Result<&PageSentencesResponse, WenlanError> {
        if !self.pages.contains_key(page_id) {
            let sentences = crate::sentences::page_sentences(db, page_id).await?;
            self.pages.insert(page_id.to_string(), sentences);
        }
        Ok(&self.pages[page_id])
    }
}

/// The evidence behind what `quote` says on page `page_id`. Nothing quoted
/// that can be found on the page as it is now gives no evidence.
pub async fn line_evidence(
    db: &MemoryDB,
    page_id: &str,
    quote: &str,
) -> Result<Evidence, WenlanError> {
    line_evidence_with(db, &mut SentenceReads::default(), page_id, quote).await
}

/// [`line_evidence`] with page reads shared across one pass.
pub async fn line_evidence_with(
    db: &MemoryDB,
    reads: &mut SentenceReads,
    page_id: &str,
    quote: &str,
) -> Result<Evidence, WenlanError> {
    Ok(quoted_evidence(db, reads, page_id, quote).await?.0)
}

/// A teammate's sentence can remain in an accepted Space rule without
/// counting as this person's words for a new rule (UX-SKILL-9).
async fn quoted_evidence(
    db: &MemoryDB,
    reads: &mut SentenceReads,
    page_id: &str,
    quote: &str,
) -> Result<(Evidence, bool), WenlanError> {
    let sentences = reads.of(db, page_id).await?;
    let texts: Vec<&str> = sentences
        .sentences
        .iter()
        .map(|sentence| sentence.text.as_str())
        .collect();
    let quoted = sentences_quoted(quote, &texts);
    if quoted.is_empty() {
        return Ok((Evidence::default(), false));
    }
    // Only the person's own words make a rule (Qi-Xuan, 2026-12-11: "only my
    // own words"). A sentence an AI wrote stays a page sentence, even when it
    // cites a memory of theirs or turns up in many conversations.
    let mut evidence = Evidence {
        own_words: true,
        ..Evidence::default()
    };
    let mut all_human = true;
    for index in quoted {
        let sentence = &sentences.sentences[index];
        evidence.memory_ids.extend(
            sentence
                .citations
                .iter()
                .filter(|citation| citation.source_kind == "memory")
                .map(|citation| citation.locator.clone()),
        );
        all_human &= sentence_is_the_persons(sentence.author);
        if all_human && sentence.accepted {
            let version = db
                .get_page_history_at(page_id, sentence.since_version)
                .await?;
            all_human &= match version {
                Some(version) if version.edited_by == crate::post_write::PERSON_ASKED => {
                    let log = db.get_page_changelog(page_id).await?;
                    wenlan_types::responses::PageChangelogEntry::parse_changelog(&log)
                        .unwrap_or_default()
                        .iter()
                        .find(|entry| {
                            entry.version == version.version && entry.edited_by == version.edited_by
                        })
                        .and_then(|entry| entry.person_asked.as_deref())
                        .is_some_and(|words| {
                            whole_sentence_matches(words, &citation_free(&sentence.text))
                        })
                }
                Some(_) => true,
                None => false,
            };
        }
        evidence.own_words &= all_human && sentence.shared_by.is_none();
    }
    Ok((evidence, all_human))
}

/// The evidence behind a rule line of a page: a line the person wrote, saved
/// or edited, or a confirmed preference, passes at once; any other is
/// checked against what it quotes.
pub async fn skill_line_evidence(
    db: &MemoryDB,
    reads: &mut SentenceReads,
    line: &SkillLine,
) -> Result<Evidence, WenlanError> {
    if person_made(line) {
        return Ok(Evidence::the_persons_own());
    }
    line_evidence_with(db, reads, &line.source_page_id, &line.source_quote).await
}

fn person_made(line: &SkillLine) -> bool {
    line.hand_written
        || line.saved_from.is_some()
        || line.person_edited
        || line.id.starts_with("preference:")
}

/// Whether an AI wrote a sentence a rule line of a page quotes. A line the
/// person wrote, saved or edited, or a confirmed preference, never is.
pub async fn skill_line_ai_wrote(
    db: &MemoryDB,
    reads: &mut SentenceReads,
    line: &SkillLine,
) -> Result<bool, WenlanError> {
    if person_made(line) {
        return Ok(false);
    }
    let (evidence, all_human) =
        quoted_evidence(db, reads, &line.source_page_id, &line.source_quote).await?;
    Ok(!all_human || (line.general && !evidence.own_words))
}

/// Whether a sentence the line quotes is on the page now, written by an AI
/// and never accepted by the person. False when that can't be told: the page
/// was reworded since, or the writer is unknown.
pub async fn quotes_an_ai_sentence(
    db: &MemoryDB,
    reads: &mut SentenceReads,
    line: &SkillLine,
) -> Result<bool, WenlanError> {
    let sentences = &reads.of(db, &line.source_page_id).await?.sentences;
    let texts: Vec<&str> = sentences.iter().map(|s| s.text.as_str()).collect();
    Ok(!person_made(line)
        && sentences_quoted(&line.source_quote, &texts)
            .into_iter()
            .any(|i| sentences[i].author == SentenceAuthor::Ai && !sentences[i].accepted))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bar_is_the_persons_words_or_two_separate_conversations() {
        let mut evidence = Evidence::default();
        assert!(!evidence.passes());
        evidence.sessions.insert("claude-code:a".into());
        assert!(!evidence.passes(), "one conversation is not enough");
        evidence.sessions.insert("claude-code:a".into());
        assert!(!evidence.passes(), "the same chat twice is one");
        evidence.sessions.insert("codex:b".into());
        assert!(evidence.passes());
        assert!(Evidence::the_persons_own().passes());
    }

    #[test]
    fn a_sentence_nobody_can_name_the_writer_of_is_not_the_persons() {
        assert!(sentence_is_the_persons(SentenceAuthor::Person));
        for other in [
            SentenceAuthor::Unknown,
            SentenceAuthor::Ai,
            SentenceAuthor::Original,
        ] {
            assert!(!sentence_is_the_persons(other), "{other:?}");
        }
    }
}
