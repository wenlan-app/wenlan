// SPDX-License-Identifier: Apache-2.0
//! What the person typed that a memory comes from, or nothing (UX-ASK-7).
//!
//! An AI tool says which lines a memory comes from, and an AI can be wrong or
//! be told so by a file it read. So the line counts only when it stands in a
//! message the person typed, in the transcript their AI tool keeps on this
//! computer. A conversation a program or another assistant ran, attachments,
//! quoted lines, code, mails and long pastes, and a transcript that cannot be
//! read count for nothing. This is a check, not a proof: a short paste without
//! a mark looks typed, so the model that checks the page is told to leave out
//! what only passes on someone else's words, and every change can be undone.

use std::path::Path;

use wenlan_types::conversations::{ConversationLine, ConversationSpeaker};
use wenlan_types::session_context::TranscriptRoots;

use crate::conversation_intake::typed_messages;
use crate::db::sessions::SaidAnchor;
use crate::db::MemoryDB;
use crate::error::WenlanError;
use crate::post_ingest::overlap_terms;
use crate::post_write::PERSON_ASKED_MAX_CHARS;
use crate::read_scope::ReadScope;
use crate::said_lines::{said_score, MIN_SAID_SCORE, SAVE_SLACK_SECS};

/// A longer message is taken for a pasted file, mail or log.
const MAX_TYPED_CHARS: usize = 2_000;

/// A line the person typed, whole, so a "don't" or a question mark stays with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypedLine {
    pub text: String,
    /// When, in Unix seconds.
    pub at: i64,
}

/// The line the person typed that `memory_id` comes from. `roots` is where the
/// AI tools keep their transcripts; one anywhere else is not read.
pub async fn typed_line(
    db: &MemoryDB,
    memory_id: &str,
    roots: &TranscriptRoots,
) -> Result<Option<TypedLine>, WenlanError> {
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
    let roots = roots.clone();
    tokio::task::spawn_blocking(move || {
        let path = session.transcript_path.unwrap_or_default();
        let path = Path::new(&path);
        if !kept_by_the_tool(&session.tool, &session.external_id, path, &roots) {
            return None;
        }
        pick(&typed_messages(&session.tool, path)?, &anchor)
    })
    .await
    .map_err(|e| WenlanError::Generic(format!("read what the person typed: {e}")))
}

/// Whether `path` is this conversation's file in the tool's own folder, once
/// links are followed. An AI tool names the path itself.
fn kept_by_the_tool(tool: &str, id: &str, path: &Path, roots: &TranscriptRoots) -> bool {
    let folder = match tool {
        "claude-code" => roots.claude_dir.as_ref().map(|dir| dir.join("projects")),
        "codex" => roots.codex_dir.as_ref().map(|dir| dir.join("sessions")),
        _ => None,
    };
    let real = |path: &Path| std::fs::canonicalize(path).ok();
    let (Some(folder), Some(path)) = (folder.and_then(|dir| real(&dir)), real(path)) else {
        return false;
    };
    path.starts_with(folder)
        && !id.is_empty()
        && path
            .file_stem()
            .is_some_and(|name| name.to_string_lossy().ends_with(id))
}

/// The line the AI tool named, when the person typed it, and otherwise the
/// one they typed that says the same as the memory. The newest wins. One that
/// seems to hold a secret or personal details is not used: it would go to the
/// model that checks the page and stay in the page's history.
fn pick(messages: &[(i64, String)], anchor: &SaidAnchor) -> Option<TypedLine> {
    // One typed later may speak of the decision and mean something else.
    let lines: Vec<TypedLine> = messages
        .iter()
        .filter(|(at, _)| *at <= anchor.saved_at + SAVE_SLACK_SECS)
        .flat_map(|(at, message)| {
            own_words(message)
                .lines()
                .flat_map(whole_thoughts)
                .map(|text| TypedLine { text, at: *at })
                .collect::<Vec<_>>()
        })
        .collect();
    let named = anchor
        .kept
        .iter()
        .rev()
        .filter(|line| line.speaker == ConversationSpeaker::You)
        .map(|line: &ConversationLine| line.text.as_str())
        .chain(anchor.line.as_deref())
        .map(squash)
        .filter(|quote| !quote.is_empty())
        .find_map(|quote| lines.iter().rev().find(|line| line.text.contains(&quote)));
    let words = overlap_terms(&anchor.text);
    let found = named.or_else(|| {
        lines
            .iter()
            .map(|line| (said_score(&words, &overlap_terms(&line.text)), line))
            .filter(|(score, _)| *score >= MIN_SAID_SCORE)
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, line)| line)
    })?;
    (!private(&found.text)).then(|| found.clone())
}

/// Whether the line seems to hold a secret or personal details. Naming one is
/// enough: "the password is ..." needs no mark that says where it starts.
fn private(line: &str) -> bool {
    let lower = line.to_lowercase();
    [
        "password",
        "passcode",
        "passphrase",
        "secret",
        "token",
        "api key",
        "api-key",
        "apikey",
        "密碼",
        "密码",
        "口令",
        "金鑰",
        "密钥",
        "パスワード",
    ]
    .iter()
    .any(|word| lower.contains(word))
        || crate::skill_grow::redact_for_model(line) != line
}

/// The line, or its sentences when it is too long to be kept with the change.
fn whole_thoughts(line: &str) -> Vec<String> {
    let line = squash(line);
    let fits = |text: &String| {
        let chars = text.chars().count();
        chars > 0 && chars <= PERSON_ASKED_MAX_CHARS
    };
    if fits(&line) {
        return vec![line];
    }
    crate::authorship::sentence_units(&line)
        .into_iter()
        .map(|unit| squash(&unit.text))
        .filter(fits)
        .collect()
}

/// Whether `words` stand in `line` as whole words, and one of them is new in
/// `after` compared with `before`: a "yes" or a word both have decides nothing.
/// Nor does a line that leaves out anything new in `after`: "in April" is not
/// "in April in Berlin".
pub(crate) fn decides(line: &str, words: &str, before: &str, after: &str) -> bool {
    let all_typed = all_theirs(line, before, after);
    let (line, words) = (plain(line), plain(words));
    let whole = !words.is_empty()
        && line.match_indices(&words).any(|(at, found)| {
            let joined = |a: Option<char>, b: Option<char>| {
                a.zip(b)
                    .is_some_and(|(a, b)| a.is_ascii_alphanumeric() && b.is_ascii_alphanumeric())
            };
            let end = at + found.len();
            !joined(line[..at].chars().next_back(), found.chars().next())
                && !joined(found.chars().next_back(), line[end..].chars().next())
        });
    let (before, after) = (terms(before), terms(after));
    whole
        && all_typed
        && terms(&words).iter().any(|word| {
            after.contains(word) && !before.contains(word) && !COMMON.contains(&word.as_str())
        })
}

/// Whether everything new in `after` stands in `line`: each word as often as it
/// comes on top of `before`, numbers whole (`10.10` is not `10`), money and
/// other signs too. A script written without spaces has no words to compare, so
/// there each run has to be put together from pieces of `before` and `line`,
/// and a piece of `line` has more than one character: `海南` is not in
/// `上海和南京`.
fn all_theirs(line: &str, before: &str, after: &str) -> bool {
    let (line_words, line_runs) = units(line);
    let (mut old_words, old_runs) = units(before);
    let (new_words, new_runs) = units(after);
    new_words.iter().all(|word| {
        let known = old_words.iter().position(|old| old == word);
        known.map(|at| old_words.swap_remove(at)).is_some()
            || line_words.contains(word)
            || LINKING.contains(&word.as_str())
    }) && new_runs
        .iter()
        .all(|run| made_of(run, &line_runs, &old_runs))
}

/// The words of `text` with its numbers and signs, and its runs of a script
/// written without spaces.
fn units(text: &str) -> (Vec<String>, Vec<String>) {
    let chars: Vec<char> = text.chars().flat_map(char::to_lowercase).collect();
    let (mut words, mut runs) = (String::new(), String::new());
    for (at, c) in chars.iter().copied().enumerate() {
        let digit = |at: Option<usize>| {
            at.and_then(|at| chars.get(at))
                .is_some_and(char::is_ascii_digit)
        };
        let cjk = crate::retrieval::integrity::is_cjk(c);
        runs.push(if cjk { c } else { ' ' });
        let in_number =
            matches!(c, '.' | ',' | ':') && digit(at.checked_sub(1)) && digit(Some(at + 1));
        if !cjk && (c.is_alphanumeric() || in_number) {
            words.push(c);
        } else if "$€£¥₩₹%°+=<>".contains(c) {
            words.extend([' ', c, ' ']);
        } else {
            words.push(' ');
        }
    }
    let split = |text: String| text.split_whitespace().map(str::to_string).collect();
    (split(words), split(runs))
}

/// Whether `run` is put together from the longest pieces of `old` and `line`.
fn made_of(run: &str, line: &[String], old: &[String]) -> bool {
    let stands = |piece: &str, runs: &[String]| runs.iter().any(|run| run.contains(piece));
    let mut rest = run;
    while !rest.is_empty() {
        let ends = rest.char_indices().map(|(at, c)| at + c.len_utf8());
        let ends: Vec<usize> = ends.collect();
        let piece = ends.iter().rev().map(|end| &rest[..*end]).find(|piece| {
            stands(piece, old)
                || (stands(piece, line) && (piece.chars().count() > 1 || *piece == run))
        });
        let Some(piece) = piece else {
            return false;
        };
        rest = &rest[piece.len()..];
    }
    true
}

/// Words a sentence may need to read well that change nothing it says.
const LINKING: &[&str] = &[
    "a", "an", "the", "this", "that", "is", "are", "be", "it", "its", "we", "our",
];

/// Words that stand in any sentence and decide nothing.
const COMMON: &[&str] = &[
    "the", "an", "and", "or", "is", "are", "be", "it", "its", "we", "our", "my", "your", "you",
    "they", "their", "this", "that", "in", "on", "at", "by", "to", "of", "for", "from", "with",
    "as", "so", "ok", "now", "will", "should", "can", "do", "does", "has", "have", "us",
];

/// Lowercased, with one space in place of everything that is no letter or digit.
fn plain(text: &str) -> String {
    let text: String = text
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .flat_map(char::to_lowercase)
        .collect();
    squash(&text)
}

/// [`overlap_terms`], and single digits: "3 days" and "5 days" differ in one.
fn terms(text: &str) -> std::collections::HashSet<String> {
    let mut terms = overlap_terms(text);
    let plain = plain(text);
    terms.extend(
        plain
            .split(' ')
            .filter(|word| word.len() == 1 && word.as_bytes()[0].is_ascii_digit())
            .map(str::to_string),
    );
    terms
}

fn squash(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A message without what the person only passed on: quoted lines, code
/// blocks, and all of it when it is a mail, tagged as pasted, or too long to
/// have been typed.
fn own_words(message: &str) -> String {
    // Codex in an editor puts the open files and the selected text in front.
    let message = match message.rsplit_once("My request for Codex:") {
        Some((_, request)) => request,
        None if message.trim_start().starts_with("# Context from my IDE") => "",
        None => message,
    };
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
