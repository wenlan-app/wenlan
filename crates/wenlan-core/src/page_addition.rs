// SPDX-License-Identifier: Apache-2.0
//! What page growth writes: a new memory adds a passage to a page and changes
//! nothing else. Until 2026-12-27 the model wrote the whole page out again,
//! and an on-device model dropped sentences, headings and citations that had
//! nothing to do with the new memory.

use crate::authorship::{sentence_units, SentenceUnit};
use crate::citations::{marker_spans, NumberedSource};
use crate::pages::Page;
use std::collections::HashSet;

/// What a sentence about the task, not about the page's subject, names. Small
/// models write "The new memory repeats the page" instead of adding nothing.
const TASK_WORDS: [&str; 14] = [
    "new memory",
    "the memory",
    "this memory",
    "the page",
    "this page",
    "wiki page",
    "新記憶",
    "新的記憶",
    "這則記憶",
    "這個頁面",
    "新记忆",
    "新的记忆",
    "这条记忆",
    "这个页面",
];

#[derive(Debug)]
pub(crate) enum Addition {
    /// The page with the passage in it.
    Adds {
        content: String,
        /// The citations of the whole body, and a line for the changelog.
        /// `None` when the page has no records yet or they do not match its
        /// text: then the background pass works all of them out.
        citations: Option<(String, String)>,
    },
    /// The page already says all of it, or is about something else.
    Nothing,
    /// The answer cannot be used; the page stays as it is.
    Refused(String),
}

/// The number the page's text cites `source_id` by once it is a source: its
/// place in the source list, or a number the text does not use yet when that
/// one stands for something else, such as a source that is gone. On a page with
/// no citation records, as when a source just changed, the text's numbers are
/// places in the list.
fn marker_for(page: &Page, source_id: &str) -> u32 {
    let mut sources = page.source_memory_ids.clone();
    if !sources.iter().any(|id| id == source_id) {
        sources.push(source_id.to_string());
    }
    let place = crate::citations::source_ids_in_marker_order(&sources, &page.citations)
        .iter()
        .position(|id| id == source_id)
        .and_then(|at| u32::try_from(at + 1).ok())
        .unwrap_or(1);
    let mut used = HashSet::new();
    for ((start, end), occurrence) in marker_spans(&page.content).into_iter().zip(1u32..) {
        let written = page.content[start..end].trim_matches(|c: char| !c.is_ascii_digit());
        let number: u32 = written.parse().unwrap_or(0);
        let its_own = if page.citations.is_empty() {
            number == place && page.source_memory_ids.iter().any(|id| id == source_id)
        } else {
            page.citations
                .iter()
                .any(|c| c.occurrence == occurrence && c.locator == source_id)
        };
        if !its_own {
            used.insert(number);
        }
    }
    (place..).find(|n| !used.contains(n)).unwrap_or(place)
}

/// Put what `answer` says into `page`, each sentence citing `source`. Every
/// byte the page had stays, and so does every citation. A sentence `source`
/// does not back is left out.
pub(crate) fn add_to_page(page: &Page, source: &NumberedSource, answer: &str) -> Addition {
    let answer = crate::llm_provider::strip_think_tags(answer);
    let answer = crate::citations::strip_markers(without_fence(&answer));
    let answer = match verdict(&answer) {
        Some((true, passage)) => without_fence(passage).to_string(),
        Some((false, _)) => return Addition::Nothing,
        None => return Addition::Refused("the answer does not say whether it is new".into()),
    };
    if answer.trim().is_empty() {
        return Addition::Refused("the answer was empty".into());
    }
    if answer.contains("<!--") {
        return Addition::Refused("the answer holds a hidden comment".into());
    }
    if answer
        .lines()
        .map(str::trim_start)
        .any(|line| line.starts_with('|') || fence(line).is_some())
    {
        return Addition::Refused("the answer holds code or a table".into());
    }
    if crate::retrieval::integrity::starts_with_preamble(&answer) {
        return Addition::Refused("the answer is a chat reply".into());
    }
    let passage = only_new(&page.content, &answer, &source.text);
    if passage.is_empty() {
        return Addition::Nothing;
    }
    if crate::retrieval::integrity::looks_cut_off(&passage) {
        return Addition::Refused("the answer stops mid-sentence".into());
    }
    let only = [NumberedSource {
        index: 1,
        ..source.clone()
    }];
    let check = |text: &str| crate::citations::process_citation_output(text, &only);
    let said = numbers_backed_by(&source.text);
    let passage = without(&passage, |unit| {
        // The "1." of a list says nothing.
        let text = unit.text.trim_start_matches(|c: char| c.is_ascii_digit());
        let text = text.strip_prefix(". ").unwrap_or(&unit.text);
        if !numbers(text).is_subset(&said) {
            return true;
        }
        // "It is on." shares no word that tells.
        let backed = if crate::faithfulness::content_tokens(&unit.norm).is_empty() {
            source.text.contains(&unit.norm)
        } else {
            check(&cite_each_sentence(&unit.text)).2.verified > 0
        };
        !backed
    });
    if passage.is_empty() {
        return Addition::Refused("the new memory does not back the answer".into());
    }
    let (passage, mut added, stats) = check(&cite_each_sentence(&passage));
    let marker = marker_for(page, &source.locator);
    let mut text = passage.trim().to_string();
    for (start, end) in marker_spans(&text).into_iter().rev() {
        text.replace_range(start..end, &format!("[{marker}]"));
    }

    let at = place_for(&page.content, &text);
    let (head, tail) = page.content.split_at(at);
    let above = if head.trim().is_empty() { "" } else { "\n\n" };
    let below = if above.is_empty() && !tail.trim().is_empty() {
        "\n\n"
    } else {
        ""
    };
    let content = format!("{head}{above}{text}{below}{tail}");
    if let Some(damage) = crate::retrieval::integrity::rewrite_damage(&page.content, &content, true)
    {
        return Addition::Refused(format!("with the answer in it, {damage}"));
    }
    // A page with sources and no records still waits for its first ones.
    let waits = page.citations.is_empty() && !page.source_memory_ids.is_empty();
    if waits || !crate::citations::citations_line_up(&page.content, &page.citations) {
        return Addition::Adds {
            content,
            citations: None,
        };
    }

    let before = count(
        &marker_spans(&page.content)
            .into_iter()
            .filter(|&(start, _)| start < at)
            .collect::<Vec<_>>(),
    );
    let new = count(&marker_spans(&text));
    let mut citations = page.citations.clone();
    for record in citations.iter_mut().filter(|c| c.occurrence > before) {
        record.occurrence += new;
    }
    for record in &mut added {
        record.occurrence += before;
        record.marker = marker;
    }
    citations.append(&mut added);
    citations.sort_by_key(|c| c.occurrence);
    let json = serde_json::to_string(&citations).unwrap_or_else(|_| "[]".to_string());
    Addition::Adds {
        content,
        citations: Some((json, stats.summary())),
    }
}

fn count(spans: &[(usize, usize)]) -> u32 {
    u32::try_from(spans.len()).unwrap_or(u32::MAX)
}

/// The answer out of the code fence some models put around all of it.
fn without_fence(answer: &str) -> &str {
    let answer = answer.trim();
    answer
        .strip_prefix("```")
        .and_then(|rest| rest.split_once('\n'))
        .and_then(|(_, rest)| rest.strip_suffix("```"))
        .map_or(answer, str::trim)
}

/// The word the answer opens with, as whether there is something to add, and
/// what follows it. `None` when it opens with none of the three. In small
/// letters it counts only when it stands alone: "New evidence shows" is text.
fn verdict(answer: &str) -> Option<(bool, &str)> {
    let word = answer.trim_start_matches(|c: char| !c.is_alphanumeric());
    let end = word
        .find(|c: char| !c.is_alphanumeric())
        .unwrap_or(word.len());
    let (word, rest) = word.split_at(end);
    let alone = matches!(
        rest.chars().next(),
        None | Some('\n' | '\r' | ':' | '：' | '.' | '。' | '*' | '`')
    );
    if !alone && word != word.to_uppercase() {
        return None;
    }
    // Only what closes the word goes, on its own line: the text after it may
    // open with a sign of its own ("-5 °C", "**Price**").
    let rest = rest.trim_start_matches(|c: char| "`*:：.。)] \t".contains(c));
    let dash = rest.trim_start_matches(['-', '–', '—']);
    let rest = if dash.starts_with(' ') { dash } else { rest };
    match word.to_uppercase().as_str() {
        "NEW" => Some((true, rest.trim())),
        "SAME" | "OTHER" | "NOTHING" => Some((false, rest)),
        _ => None,
    }
}

/// The answer without headings, without sentences the page has word for word,
/// and without sentences about the task. A memory about pages or memories may
/// say such words itself, so then every sentence stays.
fn only_new(page: &str, answer: &str, memory: &str) -> String {
    // Without spaces: a mark taken out of "text [3]." leaves "text .".
    let bare = |norm: &str| norm.split_whitespace().collect::<String>();
    let known: HashSet<String> = sentence_units(page).iter().map(|u| bare(&u.norm)).collect();
    let memory = memory.to_lowercase();
    let about_them = ["page", "memor", "頁", "页", "記憶", "记忆"]
        .iter()
        .any(|noun| memory.contains(noun));
    let prose = answer
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n");
    without(&prose, |unit| {
        let text = unit.text.to_lowercase();
        known.contains(&bare(&unit.norm))
            || (!about_them && TASK_WORDS.iter().any(|words| text.contains(words)))
    })
}

/// `text` without the sentences `drop` picks, and without a line that only had
/// those: a list mark on its own says nothing.
fn without(text: &str, drop: impl Fn(&SentenceUnit) -> bool) -> String {
    let mut lines = Vec::new();
    for line in text.lines() {
        let mut kept = line.to_string();
        for unit in sentence_units(line).into_iter().rev().filter(|u| drop(u)) {
            kept.replace_range(unit.start..unit.end, "");
        }
        if line.trim().is_empty() || kept.chars().any(char::is_alphanumeric) {
            lines.push(if kept == line {
                kept
            } else {
                kept.trim().to_string()
            });
        }
    }
    lines.join("\n").trim().to_string()
}

/// The numbers in `text`, so that "1,000" is 1000, "9.50" is 9.5 and "two" is
/// 2. The word check looks at longer words only: "90 days" passed against "30
/// days".
fn numbers(text: &str) -> HashSet<String> {
    const WORDS: [&str; 11] = [
        "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve",
    ];
    const TENS: [&str; 8] = [
        "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
    ];
    let place = |list: &[&str], word: &str| list.iter().position(|w| *w == word).map(|at| at + 2);
    text.split(|c: char| !c.is_alphanumeric() && c != '.' && c != ',')
        .flat_map(|word| {
            let lower = word
                .trim_end_matches(['.', ','])
                .trim_start_matches(',')
                .to_lowercase();
            let spelled =
                place(&WORDS, &lower).or_else(|| place(&TENS, &lower).map(|tens| tens * 10));
            let written = lower
                .split(|c: char| !c.is_ascii_digit() && c != '.' && c != ',')
                .map(|run| run.trim_end_matches(['.', ',']).replace(',', ""))
                .filter(|run| !run.is_empty())
                .map(|run| match run.split_once('.') {
                    Some((whole, part)) if !part.contains('.') => {
                        let part = part.trim_end_matches('0');
                        let dot = if part.is_empty() { "" } else { "." };
                        format!("{}{dot}{part}", plain(whole))
                    }
                    Some(_) => run,
                    None => plain(&run).to_string(),
                });
            spelled
                .map(|n| n.to_string())
                .into_iter()
                .chain(written)
                .collect::<Vec<_>>()
        })
        .collect()
}

/// What a passage may say from `text`: also 1 for "one", and a month's number.
/// In a passage those words are not read, "one" being mostly no number.
fn numbers_backed_by(text: &str) -> HashSet<String> {
    const MONTHS: [&str; 12] = [
        "january",
        "february",
        "march",
        "april",
        "may",
        "june",
        "july",
        "august",
        "september",
        "october",
        "november",
        "december",
    ];
    let mut backed = numbers(text);
    for word in text.split(|c: char| !c.is_alphanumeric()) {
        if word.eq_ignore_ascii_case("one") {
            backed.insert("1".into());
        } else if word.starts_with(|c: char| c.is_ascii_uppercase()) {
            let word = word.to_ascii_lowercase();
            let short = word.len() == 3 || word == "sept";
            let month = |m: &&str| *m == word || (short && m.starts_with(&word));
            if let Some(at) = MONTHS.iter().position(month) {
                backed.insert((at + 1).to_string());
            }
        }
    }
    backed
}

/// "08" is 8.
fn plain(whole: &str) -> &str {
    let short = whole.trim_start_matches('0');
    if short.is_empty() {
        "0"
    } else {
        short
    }
}

fn cite_each_sentence(passage: &str) -> String {
    let mut cited = passage.to_string();
    for unit in sentence_units(passage).into_iter().rev() {
        let words = unit
            .text
            .trim_end_matches(['.', '!', '?', '。', '！', '？']);
        cited.insert_str(unit.start + words.len(), " [1]");
    }
    cited
}

struct Block<'a> {
    end: usize,
    text: &'a str,
    heading: bool,
    /// Text a paragraph can follow: no heading, code or hidden comment.
    prose: bool,
}

/// Where the passage goes: after the paragraph it shares the most words with,
/// or after the last one. Never inside code or a list, and not among the open
/// questions.
fn place_for(page: &str, passage: &str) -> usize {
    let mut blocks = blocks(page);
    if let Some(open) = blocks.iter().position(|b| {
        b.heading && {
            let name = b.text.trim_start_matches('#').trim().to_lowercase();
            crate::page_check::OPEN_SECTIONS.contains(&name.as_str())
        }
    }) {
        blocks.truncate(open);
    }
    let wanted = crate::post_ingest::overlap_terms(passage);
    let score = |block: &Block| {
        let terms = crate::post_ingest::overlap_terms(block.text);
        let shared = terms.intersection(&wanted).count() as f64;
        shared / (terms.len().max(1) as f64).sqrt()
    };
    let best = blocks
        .iter()
        .enumerate()
        .filter(|(_, block)| block.prose)
        .max_by(|a, b| score(a.1).total_cmp(&score(b.1)))
        .map(|(at, _)| at);
    let Some(mut at) = best else {
        // Only headings, code or open questions.
        return blocks.last().map_or(0, |block| block.end);
    };
    while blocks.get(at + 1).is_some_and(|next| is_list(next.text)) {
        at += 1;
    }
    blocks[at].end
}

fn is_list(block: &str) -> bool {
    let line = block.lines().next().unwrap_or_default();
    let rest = line.trim_start_matches(|c: char| c.is_ascii_digit());
    line.starts_with([' ', '\t'])
        || ["- ", "* ", "+ "].iter().any(|mark| line.starts_with(mark))
        || (rest.len() < line.len() && (rest.starts_with(". ") || rest.starts_with(") ")))
}

/// The page's blocks: runs of lines with no blank line between them. A
/// heading is its own block, and a code fence, a hidden comment or the
/// properties at the top are one block whatever they hold.
fn blocks(page: &str) -> Vec<Block<'_>> {
    fn finish<'a>(
        page: &'a str,
        open: &mut Option<(usize, bool)>,
        end: usize,
        found: &mut Vec<Block<'a>>,
    ) {
        if let Some((start, special)) = open.take() {
            let text = &page[start..end];
            let heading = !special && is_heading(text);
            found.push(Block {
                end,
                text,
                heading,
                prose: !special && !heading,
            });
        }
    }
    let mut found = Vec::new();
    let mut open: Option<(usize, bool)> = None;
    let mut closes: Option<&str> = None;
    let (mut offset, mut end) = (0, 0);
    for raw in page.split_inclusive('\n') {
        let line = raw.trim_end();
        let start = offset;
        offset += raw.len();
        let trimmed = line.trim_start();
        let heading = closes.is_none() && is_heading(line);
        if closes.is_none() && (line.is_empty() || heading) {
            finish(page, &mut open, end, &mut found);
            if line.is_empty() {
                continue;
            }
        }
        let block = open.get_or_insert((start, false));
        if let Some(mark) = closes {
            let closed = if mark == "-->" {
                trimmed.contains(mark)
            } else {
                trimmed.starts_with(mark) && trimmed.trim_start_matches(&mark[..1]).is_empty()
            };
            if closed {
                closes = None;
            }
        } else if let Some(mark) = fence(trimmed).or((start == 0 && line == "---").then_some("---"))
        {
            block.1 = true;
            closes = Some(mark);
        } else if trimmed.starts_with("<!--") {
            block.1 = true;
            closes = (!trimmed.contains("-->")).then_some("-->");
        }
        end = start + line.len();
        if heading {
            finish(page, &mut open, end, &mut found);
        }
    }
    finish(page, &mut open, end, &mut found);
    found
}

fn is_heading(line: &str) -> bool {
    let rest = line.trim_start_matches('#');
    rest.len() < line.len() && rest.starts_with(' ') && !line.contains('\n')
}

/// The run of backticks or tildes that opens a code block.
fn fence(line: &str) -> Option<&str> {
    let mark = ['`', '~'].into_iter().find(|&c| line.starts_with(c))?;
    let run = &line[..line.len() - line.trim_start_matches(mark).len()];
    (run.len() >= 3).then_some(run)
}

#[cfg(test)]
#[path = "page_addition_test.rs"]
mod tests;
