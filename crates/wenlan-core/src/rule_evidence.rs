// SPDX-License-Identifier: Apache-2.0
//! The evidence bar for a rule a page gives (UX-SKILL-51): the line passes
//! when what it quotes is the person's own words, or when it shows up in two
//! or more separate conversations. Wenlan applies such a line to the person's
//! tools by itself and tells them after; a line that fails stays on its page
//! and does not reach their tools.
//!
//! A sentence whose writer nobody can name (a page older than per-version
//! history) does not count as the person's here: it is probably why lines
//! with an "unknown" origin looked traced.

use std::collections::{BTreeSet, HashMap};

use wenlan_types::authorship::{PageSentencesResponse, SentenceAuthor};
use wenlan_types::SkillLine;

use crate::db::MemoryDB;
use crate::skill_grow::sentences_quoted;
use crate::WenlanError;

/// How many separate conversations a line must show up in when none of its
/// words is the person's own.
pub const SESSIONS_NEEDED: usize = 2;

/// What a line rests on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Evidence {
    /// What the line quotes is the person's own: written, edited or accepted
    /// by them, kept with a memory that holds their words, or on a page that
    /// follows only their pages. Also a line they wrote, saved or edited.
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

fn page_is_the_persons(sentences: &PageSentencesResponse) -> bool {
    !sentences.sentences.is_empty()
        && sentences
            .sentences
            .iter()
            .all(|sentence| sentence_is_the_persons(sentence.author))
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

/// Whether a cited memory keeps something the person said: the line they
/// typed that a night kept with it, or a line of theirs the AI tool sent with
/// it when saving.
async fn memory_keeps_the_persons_words(
    db: &MemoryDB,
    memory_id: &str,
) -> Result<bool, WenlanError> {
    let Some(anchor) = db
        .memory_said_anchor(memory_id, &crate::read_scope::ReadScope::Global)
        .await?
    else {
        return Ok(false);
    };
    Ok(anchor.line.is_some()
        || anchor
            .kept
            .iter()
            .any(|line| line.speaker == wenlan_types::conversations::ConversationSpeaker::You))
}

/// Whether a page follows only pages that are wholly the person's: one step,
/// with every basis still there.
async fn follows_only_the_persons_pages(
    db: &MemoryDB,
    reads: &mut SentenceReads,
    page_id: &str,
) -> Result<bool, WenlanError> {
    let bases = db.list_page_basis(page_id).await?;
    if bases.is_empty() || bases.iter().any(|basis| basis.current_version.is_none()) {
        return Ok(false);
    }
    for basis in bases {
        if !page_is_the_persons(reads.of(db, &basis.basis_page_id).await?) {
            return Ok(false);
        }
    }
    Ok(true)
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
    let sentences = reads.of(db, page_id).await?;
    let texts: Vec<&str> = sentences
        .sentences
        .iter()
        .map(|sentence| sentence.text.as_str())
        .collect();
    let quoted = sentences_quoted(quote, &texts);
    if quoted.is_empty() {
        return Ok(Evidence::default());
    }
    let mut evidence = Evidence::default();
    // Per quoted sentence: the memories it cites, and whether it is the
    // person's own without them.
    let mut cited: Vec<(bool, Vec<String>)> = Vec::new();
    for index in quoted {
        let sentence = &sentences.sentences[index];
        let memories: Vec<String> = sentence
            .citations
            .iter()
            .filter(|citation| citation.source_kind == "memory")
            .map(|citation| citation.locator.clone())
            .collect();
        evidence.memory_ids.extend(memories.iter().cloned());
        cited.push((sentence_is_the_persons(sentence.author), memories));
    }
    let mut own_words = true;
    for (persons, memories) in cited {
        if persons {
            continue;
        }
        let mut traced = false;
        for memory in &memories {
            if memory_keeps_the_persons_words(db, memory).await? {
                traced = true;
                break;
            }
        }
        if !traced && !follows_only_the_persons_pages(db, reads, page_id).await? {
            own_words = false;
            break;
        }
    }
    evidence.own_words = own_words;
    for memory in evidence.memory_ids.clone() {
        for (tool, external_id) in db.memory_session_keys(&memory).await? {
            evidence.sessions.insert(format!("{tool}:{external_id}"));
        }
    }
    Ok(evidence)
}

/// The evidence behind a rule line of a page: a line the person wrote, saved
/// or edited, or a confirmed preference, passes at once; any other is
/// checked against what it quotes.
pub async fn skill_line_evidence(
    db: &MemoryDB,
    reads: &mut SentenceReads,
    line: &SkillLine,
) -> Result<Evidence, WenlanError> {
    if line.hand_written
        || line.saved_from.is_some()
        || line.person_edited
        || line.id.starts_with("preference:")
    {
        return Ok(Evidence::the_persons_own());
    }
    line_evidence_with(db, reads, &line.source_page_id, &line.source_quote).await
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
