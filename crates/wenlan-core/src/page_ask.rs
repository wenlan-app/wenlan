// SPDX-License-Identifier: Apache-2.0
//! The page changes that wait for the person and that their AI tool's own
//! question box can show whole (UX-CHAT-24), and the yes to one of them.
//!
//! A change the box cannot show honestly is not listed, and is answered in
//! Wenlan: too long for one question, hidden characters, a link or an HTML
//! tag, a change that shows no words (only source numbers moved), or a page
//! that changed since.

use crate::authorship::{align, sentence_units, AlignOp, SentenceUnit};
use crate::db::MemoryDB;
use crate::error::WenlanError;
use crate::skill_registry::is_invisible;
use sha2::{Digest, Sha256};
use std::path::Path;
use wenlan_types::authorship::{AiEditMode, SentenceAuthor, SentenceProposal};
use wenlan_types::page_ask::{
    AiToolPageAbout, AiToolPageChange, AiToolPageLine, SENTENCE_SUGGESTIONS,
};

/// The most characters one question may show, as for a rule change.
const MOST_ASKED_TEXT: usize = 4_000;
/// Room for the words the question puts around each sentence.
const LINE_WORDS: usize = 40;

/// Everything on `page_id` the question box can ask about.
pub async fn waiting(db: &MemoryDB, page_id: &str) -> Result<Vec<AiToolPageChange>, WenlanError> {
    let page = db
        .get_page(page_id)
        .await?
        .ok_or_else(|| WenlanError::NotFound(format!("Page not found: {page_id}")))?;
    let sentences = crate::sentences::page_sentences(db, page_id).await?;
    let locked = sentences.ai_edits == AiEditMode::Locked;
    let is_persons = |hash: &str| {
        sentences
            .sentences
            .iter()
            .any(|s| s.hash == hash && s.author == SentenceAuthor::Person)
    };
    let mut asks = Vec::new();

    for card in db.open_page_cards().await? {
        if card.page_id != page_id || card.local_only || card.page_version != Some(page.version) {
            continue;
        }
        let Some(body) = db.staged_card_body(&card.card_id).await? else {
            continue;
        };
        let about = if locked {
            AiToolPageAbout::Locked
        } else if sentences
            .sentences
            .iter()
            .any(|s| s.author == SentenceAuthor::Person)
        {
            AiToolPageAbout::HoldsYourSentences
        } else {
            AiToolPageAbout::Page
        };
        if let Some(changes) = page_changes(&page.content, &body) {
            let exact = [card.card_id.as_str(), &page.content, &body];
            asks.extend(ask(
                &card.card_id,
                &page.title,
                about,
                changes,
                page.version,
                &exact,
            ));
        }
    }

    let suggested = newest_per_sentence(sentences.proposals.clone());
    if !suggested.is_empty() {
        let about = if locked {
            AiToolPageAbout::Locked
        } else if suggested.iter().all(|p| is_persons(&p.sentence_hash)) {
            AiToolPageAbout::YourSentences
        } else {
            AiToolPageAbout::Page
        };
        let changes = suggested
            .iter()
            .map(|p| line(Some(&p.before), Some(&p.after)))
            .collect();
        let mut exact = vec![page.content.as_str()];
        exact.extend(suggested.iter().flat_map(|p| [p.id.as_str(), &p.after]));
        asks.extend(ask(
            SENTENCE_SUGGESTIONS,
            &page.title,
            about,
            changes,
            page.version,
            &exact,
        ));
    }
    Ok(asks)
}

/// The person's yes to the change `id`, exactly as `token` was shown: it lands
/// as accepting it in Wenlan does. Returns how many of its changes landed.
pub async fn accept(
    db: &MemoryDB,
    page_id: &str,
    id: &str,
    token: &str,
    knowledge_path: Option<&Path>,
) -> Result<usize, WenlanError> {
    let Some(shown) = waiting(db, page_id)
        .await?
        .into_iter()
        .find(|ask| ask.id == id)
    else {
        return Err(WenlanError::NotFound(
            "This change is not waiting for an answer here. Please answer it in Wenlan.".into(),
        ));
    };
    if shown.token != token {
        return Err(WenlanError::Conflict(
            "The change waiting is not the one that was shown. Ask again to see the current one."
                .into(),
        ));
    }
    if id != SENTENCE_SUGGESTIONS {
        crate::post_write::accept_pending_revision_with_knowledge_path(
            db,
            id,
            "human",
            knowledge_path,
        )
        .await?;
        return Ok(shown.changes.len());
    }
    let proposals = crate::sentences::page_sentences(db, page_id)
        .await?
        .proposals;
    let mut landed = 0;
    for proposal in newest_per_sentence(proposals) {
        let accepted = crate::sentences::accept_sentence_proposal(
            db,
            page_id,
            &proposal.id,
            None,
            knowledge_path,
        )
        .await;
        match accepted {
            Ok(_) => landed += 1,
            // The page moved under the answer: say how much landed.
            Err(error) if landed > 0 => {
                log::warn!("[page_ask] an accepted suggestion did not land: {error}");
                break;
            }
            Err(error) => return Err(error),
        }
    }
    Ok(landed)
}

/// Two suggestions on one sentence cannot both land: the newest is asked about.
fn newest_per_sentence(proposals: Vec<SentenceProposal>) -> Vec<SentenceProposal> {
    let mut kept: Vec<SentenceProposal> = Vec::new();
    for proposal in proposals {
        kept.retain(|p| p.sentence_hash != proposal.sentence_hash);
        kept.push(proposal);
    }
    kept
}

/// The ask, or `None` when one question box cannot show all of it.
fn ask(
    id: &str,
    title: &str,
    about: AiToolPageAbout,
    changes: Vec<AiToolPageLine>,
    version: i64,
    exact: &[&str],
) -> Option<AiToolPageChange> {
    let texts = || changes.iter().flat_map(|c| [&c.now, &c.new]).flatten();
    let length: usize = texts().map(|t| LINE_WORDS + t.chars().count()).sum();
    // A box that draws Markdown would hide a link's address or an HTML tag.
    let hidden = |text: &str| {
        let next = |(at, _): (usize, &str)| text[at + 1..].chars().next();
        text.chars().any(|c| c.is_control() || is_invisible(c))
            || text.contains("](")
            || (text.match_indices('<').filter_map(next))
                .any(|c| c.is_alphabetic() || matches!(c, '!' | '/' | '?'))
    };
    if changes.is_empty() || length > MOST_ASKED_TEXT || hidden(title) || texts().any(|t| hidden(t))
    {
        return None;
    }
    // With lengths, so no two lists of texts share a token.
    let mut hash = Sha256::new();
    hash.update(version.to_le_bytes());
    for text in exact {
        hash.update(text.len().to_le_bytes());
        hash.update(text);
    }
    Some(AiToolPageChange {
        id: id.into(),
        title: title.into(),
        about,
        changes,
        token: hex::encode(hash.finalize()),
    })
}

/// Every sentence `after` adds, changes or takes out, in page order. `None`
/// when something else changes too that the sentences would not show.
fn page_changes(before: &str, after: &str) -> Option<Vec<AiToolPageLine>> {
    // A line of signs only (a table rule, a code fence) is in no sentence.
    let signs = |body: &str| -> Vec<String> {
        body.lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.chars().any(char::is_alphanumeric))
            .map(String::from)
            .collect()
    };
    if signs(before) != signs(after) {
        return None;
    }
    let units = (sentence_units(before), sentence_units(after));
    let (old, new) = (norms(&units.0), norms(&units.1));
    let mut out = Vec::new();
    let (mut removed, mut added) = (Vec::new(), Vec::new());
    // A sentence rewritten past recognition is one change, as in the page's
    // history: removals and additions in one place pair up in order.
    let flush = |out: &mut Vec<_>, removed: &mut Vec<usize>, added: &mut Vec<usize>| {
        for at in 0..removed.len().max(added.len()) {
            let now = removed.get(at).map(|&o| old[o]);
            out.push(line(now, added.get(at).map(|&n| new[n])));
        }
        removed.clear();
        added.clear();
    };
    for op in align(&old, &new) {
        match op {
            AlignOp::Equal(..) => flush(&mut out, &mut removed, &mut added),
            AlignOp::Replace(o, n) => {
                flush(&mut out, &mut removed, &mut added);
                out.push(line(Some(old[o]), Some(new[n])));
            }
            AlignOp::Delete(o) => removed.push(o),
            AlignOp::Insert(n) => added.push(n),
        }
    }
    flush(&mut out, &mut removed, &mut added);
    Some(out)
}

fn norms(units: &[SentenceUnit]) -> Vec<&str> {
    units.iter().map(|unit| unit.norm.as_str()).collect()
}

/// One change as the person reads it, without source numbers.
fn line(now: Option<&str>, new: Option<&str>) -> AiToolPageLine {
    let shown = |text: &str| {
        let text = crate::authorship::normalize_sentence(text);
        (!text.is_empty()).then_some(text)
    };
    AiToolPageLine {
        now: now.and_then(shown),
        new: new.and_then(shown),
    }
}

#[cfg(test)]
#[path = "page_ask_test.rs"]
mod tests;
