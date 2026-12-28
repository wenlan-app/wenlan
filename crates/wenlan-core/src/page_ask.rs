// SPDX-License-Identifier: Apache-2.0
//! The page changes that wait for the person and that their AI tool's own
//! question box can show whole (UX-CHAT-24), and the yes to one of them.
//!
//! A change the box cannot show honestly is not listed, and is answered in
//! Wenlan: too long for one question, hidden characters, a link or an HTML
//! tag, a change of more than sentences (a code fence, a sign, indentation),
//! only source numbers moved, or a page that changed since.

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

/// What a yes to one ask lands.
enum Lands {
    /// The waiting card, with the body that was shown.
    Card(String),
    Suggestions(Vec<SentenceProposal>),
}

/// Everything on `page_id` the question box can ask about.
pub async fn waiting(db: &MemoryDB, page_id: &str) -> Result<Vec<AiToolPageChange>, WenlanError> {
    let asks = asks(db, page_id).await?;
    Ok(asks.into_iter().map(|(ask, _)| ask).collect())
}

async fn asks(db: &MemoryDB, page_id: &str) -> Result<Vec<(AiToolPageChange, Lands)>, WenlanError> {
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
            let shown = ask(
                &card.card_id,
                &page.title,
                about,
                changes,
                page.version,
                &exact,
            );
            asks.extend(shown.map(|ask| (ask, Lands::Card(body.clone()))));
        }
    }

    let suggested = newest_per_sentence(sentences.proposals.clone());
    // Line breaks in one would land as more than the sentence it shows.
    if !suggested.is_empty() && !suggested.iter().any(|p| p.after.trim().contains('\n')) {
        let about = if locked {
            AiToolPageAbout::Locked
        } else if suggested.iter().all(|p| is_persons(&p.sentence_hash)) {
            AiToolPageAbout::YourSentences
        } else {
            AiToolPageAbout::Page
        };
        let changes = PageChanges {
            lines: suggested
                .iter()
                .map(|p| line(Some(&p.before), Some(&p.after)))
                .collect(),
            sources: suggested
                .iter()
                .any(|p| marks(&p.before) != marks(&p.after)),
        };
        let mut exact = vec![page.content.as_str()];
        exact.extend(suggested.iter().flat_map(|p| [p.id.as_str(), &p.after]));
        let shown = ask(
            SENTENCE_SUGGESTIONS,
            &page.title,
            about,
            changes,
            page.version,
            &exact,
        );
        asks.extend(shown.map(|ask| (ask, Lands::Suggestions(suggested))));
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
    let Some((shown, lands)) = asks(db, page_id)
        .await?
        .into_iter()
        .find(|(ask, _)| ask.id == id)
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
    let suggestions = match lands {
        Lands::Card(body) => {
            if db.staged_card_body(id).await?.as_ref() != Some(&body) {
                return Err(WenlanError::Conflict(
                    "The change was rewritten while it was answered. Nothing changed.".into(),
                ));
            }
            crate::post_write::accept_pending_revision_with_knowledge_path(
                db,
                id,
                "human",
                knowledge_path,
            )
            .await?;
            return Ok(shown.changes.len());
        }
        Lands::Suggestions(suggestions) => suggestions,
    };
    let mut landed = 0;
    for proposal in suggestions {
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
    changes: PageChanges,
    version: i64,
    exact: &[&str],
) -> Option<AiToolPageChange> {
    let PageChanges {
        lines: changes,
        sources: sources_change,
    } = changes;
    let texts = || changes.iter().flat_map(|c| [&c.now, &c.new]).flatten();
    let length: usize = texts().map(|t| LINE_WORDS + t.chars().count()).sum();
    // A box that draws Markdown would hide a link's address or an HTML tag,
    // and draw an entity ("&zwnj;") as something else.
    let hidden = |text: &str| {
        let after = |sign: char| text.split(sign).skip(1);
        text.chars().any(|c| c.is_control() || is_invisible(c))
            || text.contains("](")
            || after('<')
                .any(|rest| rest.starts_with(|c: char| c.is_alphabetic() || "!/?".contains(c)))
            || after('&').any(|rest| {
                rest.split_once(';').is_some_and(|(name, _)| {
                    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '#')
                })
            })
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
        sources_change,
        token: hex::encode(hash.finalize()),
    })
}

/// The change from one body to another as the box shows it.
#[derive(Debug, PartialEq)]
struct PageChanges {
    lines: Vec<AiToolPageLine>,
    /// A sentence cites other sources than before.
    sources: bool,
}

/// Every sentence `after` adds, changes or takes out, in page order. `None`
/// when something else changes too that the sentences would not show: signs,
/// a code fence, indentation or spacing around or inside a sentence that stays.
fn page_changes(before: &str, after: &str) -> Option<PageChanges> {
    let (before, after) = (before.replace("\r\n", "\n"), after.replace("\r\n", "\n"));
    let (before, after) = (before.as_str(), after.as_str());
    let units = (sentence_units(before), sentence_units(after));
    let (old, new) = (norms(&units.0), norms(&units.1));
    let mut out = PageChanges {
        lines: Vec::new(),
        sources: false,
    };
    let (mut removed, mut added) = (Vec::new(), Vec::new());
    // Where the last pair of matching sentences ended on each side.
    let mut at = (0, 0);
    for op in align(&old, &new) {
        let (o, n) = match op {
            AlignOp::Equal(o, n) | AlignOp::Replace(o, n) => (o, n),
            AlignOp::Delete(o) => {
                removed.push(o);
                continue;
            }
            AlignOp::Insert(n) => {
                added.push(n);
                continue;
            }
        };
        let (was, is) = (&units.0[o], &units.1[n]);
        let between = (&before[at.0..was.start], &after[at.1..is.start]);
        between_matches(between, (&units.0, &removed), (&units.1, &added))?;
        at = (was.end, is.end);
        flush(&mut out, (&units.0, &mut removed), (&units.1, &mut added));
        out.sources |= marks(&was.text) != marks(&is.text);
        let words = crate::citations::strip_markers;
        if matches!(op, AlignOp::Replace(..)) {
            out.lines.push(line(Some(old[o]), Some(new[n])));
        } else if words(&was.text) != words(&is.text) {
            return None;
        }
    }
    let between = (before[at.0..].trim_end(), after[at.1..].trim_end());
    between_matches(between, (&units.0, &removed), (&units.1, &added))?;
    flush(&mut out, (&units.0, &mut removed), (&units.1, &mut added));
    Some(out)
}

/// The source numbers of a sentence, in order.
fn marks(text: &str) -> Vec<&str> {
    let spans = crate::citations::marker_spans(text).into_iter();
    spans.map(|(start, end)| &text[start..end]).collect()
}

/// Whether what stands between two matching sentences changes only by the
/// sentences `gone` and `come`, which the box shows. A sign or a code fence
/// next to one of those could move unseen, so then it does not.
fn between_matches(
    (was, is): (&str, &str),
    (old, gone): (&[SentenceUnit], &[usize]),
    (new, come): (&[SentenceUnit], &[usize]),
) -> Option<()> {
    if gone.is_empty() && come.is_empty() {
        return (was == is).then_some(());
    }
    // The indentation of the sentence that stays after them.
    let indent = |text: &str| {
        let (_, last) = text.rsplit_once('\n')?;
        last.trim().is_empty().then(|| last.to_string())
    };
    if let (Some(was), Some(is)) = (indent(was), indent(is)) {
        if was != is {
            return None;
        }
    }
    let signs = |text: &str| text.chars().filter(|c| !c.is_whitespace()).count();
    let in_units = |units: &[SentenceUnit], ids: &[usize]| -> usize {
        ids.iter().map(|&at| signs(&units[at].text)).sum()
    };
    (signs(was) == in_units(old, gone) && signs(is) == in_units(new, come)).then_some(())
}

/// A sentence rewritten past recognition is one change, as in the page's
/// history: removals and additions in one place pair up in order.
fn flush(
    out: &mut PageChanges,
    (old, removed): (&[SentenceUnit], &mut Vec<usize>),
    (new, added): (&[SentenceUnit], &mut Vec<usize>),
) {
    for at in 0..removed.len().max(added.len()) {
        let now = removed.get(at).map(|&o| &old[o]);
        let then = added.get(at).map(|&n| &new[n]);
        if let (Some(now), Some(then)) = (now, then) {
            out.sources |= marks(&now.text) != marks(&then.text);
        }
        let norm = |unit: Option<&SentenceUnit>| unit.map(|unit| unit.norm.clone());
        out.lines
            .push(line(norm(now).as_deref(), norm(then).as_deref()));
    }
    removed.clear();
    added.clear();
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
