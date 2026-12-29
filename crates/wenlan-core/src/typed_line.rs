// SPDX-License-Identifier: Apache-2.0
//! What the person typed that a memory comes from, or nothing (UX-ASK-7).
//!
//! An AI tool says which lines a memory comes from, and an AI can be wrong or
//! be told so by a file it read. So the line counts only when it stands in a
//! message the person typed, in the transcript their AI tool keeps on this
//! computer. A conversation a program or another assistant ran, quoted or
//! pasted text, and a transcript that cannot be read count for nothing.

use std::path::Path;

use wenlan_types::conversations::{ConversationLine, ConversationSpeaker};

use crate::conversation_intake::{read_claude_code, read_codex};
use crate::db::sessions::SaidAnchor;
use crate::db::MemoryDB;
use crate::error::WenlanError;
use crate::post_ingest::overlap_terms;
use crate::post_write::PERSON_ASKED_MAX_CHARS;
use crate::read_scope::ReadScope;
use crate::said_lines::{said_score, MIN_SAID_SCORE};

/// A longer message is taken for a pasted file, mail or log.
const MAX_TYPED_CHARS: usize = 2_000;

/// The line the person typed that `memory_id` comes from.
pub async fn typed_line(db: &MemoryDB, memory_id: &str) -> Result<Option<String>, WenlanError> {
    let Some(anchor) = db.memory_said_anchor(memory_id, &ReadScope::Global).await? else {
        return Ok(None);
    };
    let Some(id) = anchor.session_id.as_deref() else {
        return Ok(None);
    };
    let Some(found) = db.searchable_conversation(id, &ReadScope::Global).await? else {
        return Ok(None);
    };
    let session = found.session;
    tokio::task::spawn_blocking(move || {
        let path = session.transcript_path.unwrap_or_default();
        typed_in(&session.tool, Path::new(&path), &anchor)
    })
    .await
    .map_err(|e| WenlanError::Generic(format!("read what the person typed: {e}")))
}

fn typed_in(tool: &str, path: &Path, anchor: &SaidAnchor) -> Option<String> {
    let messages: Vec<String> = match tool {
        "claude-code" => {
            let whole = read_claude_code(path)?;
            if whole.automated || whole.on_behalf {
                return None;
            }
            // Every message, not only the ones kept to name the conversation.
            crate::transcript_lines::conversation_lines(tool, path)?
                .iter()
                .filter(|line| line.speaker == ConversationSpeaker::You)
                .map(|line| line.text.clone())
                .collect()
        }
        "codex" => {
            let whole = read_codex(path)?;
            if whole.automated || whole.on_behalf {
                return None;
            }
            whole.said
        }
        _ => return None,
    };
    pick(
        &messages,
        &anchor.kept,
        anchor.line.as_deref(),
        &anchor.text,
    )
}

/// The line the AI tool named, when the person typed it, and otherwise the
/// one they typed that says the same as the memory.
fn pick(
    messages: &[String],
    kept: &[ConversationLine],
    named: Option<&str>,
    memory: &str,
) -> Option<String> {
    let typed: Vec<String> = messages.iter().map(|m| own_words(m)).collect();
    let fits = |text: &str| {
        let chars = text.chars().count();
        chars > 0 && chars <= PERSON_ASKED_MAX_CHARS
    };
    let quotes = kept
        .iter()
        .rev()
        .filter(|line| line.speaker == ConversationSpeaker::You)
        .map(|line| line.text.as_str())
        .chain(named);
    for quote in quotes {
        let quote = squash(quote);
        if fits(&quote) && typed.iter().any(|message| squash(message).contains(&quote)) {
            return Some(quote);
        }
    }
    let words = overlap_terms(memory);
    typed
        .iter()
        .flat_map(|message| message.lines())
        .map(squash)
        .filter(|line| fits(line))
        .map(|line| (said_score(&words, &overlap_terms(&line)), line))
        .filter(|(score, _)| *score >= MIN_SAID_SCORE)
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, line)| line)
}

fn squash(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A message without what the person only passed on: quoted lines, code
/// blocks, and all of it when it is a mail, tagged as pasted, or too long to
/// have been typed.
fn own_words(message: &str) -> String {
    let passed_on = message.chars().count() > MAX_TYPED_CHARS
        || message.contains("<pasted")
        || message.contains("[Pasted text")
        || message.lines().any(|line| {
            let line = line.trim_start();
            ["From: ", "Subject: ", "寄件者：", "发件人："]
                .iter()
                .any(|head| line.starts_with(head))
        });
    if passed_on {
        return String::new();
    }
    let mut code = false;
    let mut out = Vec::new();
    for line in message.lines() {
        let start = line.trim_start();
        if start.starts_with("```") || start.starts_with("~~~") {
            code = !code;
            continue;
        }
        if !code && !start.starts_with('>') {
            out.push(line);
        }
    }
    out.join("\n")
}

#[cfg(test)]
#[path = "typed_line_test.rs"]
mod typed_line_test;
