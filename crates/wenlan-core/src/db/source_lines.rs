// SPDX-License-Identifier: Apache-2.0
//! Which lines of a page a source said before it changed.
//!
//! When a part of a source is cut, or a whole source goes, only the old text
//! can tell which lines of a page came from it: a heading, a list item or a
//! line that cites nothing names no source. So each change of a source notes
//! them while the old text is still there. Only the fingerprints of the page's
//! own lines are kept, each with a count of words, and those of the source's
//! sentences that were close to one, never a word of the source.
use super::{metadata_json, MemoryDB};
use crate::{pages::Page, WenlanError};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

fn sql(error: libsql::Error) -> WenlanError {
    WenlanError::VectorDb(format!("source lines: {error}"))
}

pub(super) fn key(page_id: &str) -> String {
    format!("page_said_lines:{page_id}")
}

/// Under which name the date the page was written is kept beside its lines.
const WRITTEN: &str = "written";

/// What was noted since the page was last brought up to date; what was cut
/// before that is settled.
fn since(noted: &BTreeMap<String, Said>, last_compiled: &str) -> bool {
    let written = noted.get(WRITTEN);
    written.is_none_or(|written| written.from.contains(last_compiled))
}

/// A source's text, ready to be asked for one line after another.
pub(crate) struct SourceText {
    lowered: String,
    passages: Vec<Passage>,
}

/// What one passage, or a line, has.
#[derive(Default)]
struct Passage {
    /// The words that carry it.
    words: HashSet<String>,
    /// The short ones, such as "AWS", without the commonest.
    short: HashSet<String>,
    numbers: HashSet<String>,
}

impl Passage {
    fn new(text: &str) -> Self {
        Self {
            words: words(text),
            short: short_words(text),
            numbers: numbers(text),
        }
    }

    fn join(&mut self, other: &Self) {
        self.words.extend(other.words.iter().cloned());
        self.short.extend(other.short.iter().cloned());
        self.numbers.extend(other.numbers.iter().cloned());
    }

    /// What of it none of the `others` has.
    fn without(mut self, others: &[&Self]) -> Self {
        for other in others {
            self.words.retain(|word| !other.words.contains(word));
            self.short.retain(|word| !other.short.contains(word));
            self.numbers
                .retain(|number| !other.numbers.contains(number));
        }
        self
    }

    fn len(&self) -> usize {
        self.words.len() + self.short.len()
    }

    fn shares(&self, line: &Self) -> usize {
        line.words.intersection(&self.words).count() + line.short.intersection(&self.short).count()
    }

    /// How many words of the line it has, when it has half of those that carry
    /// it and every number.
    fn says(&self, line: &Self) -> Option<usize> {
        let carry = line.words.intersection(&self.words).count();
        (carry > 0 && carry * 2 >= line.words.len() && line.numbers.is_subset(&self.numbers))
            .then(|| self.shares(line))
    }
}

/// Whether a sentence is about what the line says, whatever value it gives.
/// A line of short words only, such as "Fee: $12", goes by those.
fn close(line: &Passage, sentence: &Passage) -> bool {
    let half = |line: &HashSet<String>, sentence: &HashSet<String>| {
        let shared = line.intersection(sentence).count();
        shared > 0 && shared * 2 >= line.len()
    };
    if line.words.is_empty() {
        half(&line.short, &sentence.short)
    } else {
        half(&line.words, &sentence.words) || same_subject(line, sentence)
    }
}

/// Whether a new memory is about something the page says and says it another
/// way: with another value, or in words the page does not have.
pub(crate) fn may_correct(page: &str, memory: &str) -> bool {
    let units = |text: &str| crate::authorship::sentence_units(text).into_iter();
    let page_says = SourceText::new(page);
    let lines: Vec<Passage> = units(page)
        .map(|unit| Passage::new(&crate::authorship::bare(&unit.text)))
        .collect();
    units(memory)
        .map(|unit| (page_says.best(&unit.text), Passage::new(&unit.text)))
        .filter(|(said, new)| said.is_none_or(|said| said < new.len()))
        .any(|(_, new)| lines.iter().any(|line| same_subject(line, &new)))
}

/// Whether a sentence of one text and one of the other are about the same.
pub(crate) fn same_thing(one: &str, other: &str) -> bool {
    let said = |text: &str| -> Vec<Passage> {
        let units = crate::authorship::sentence_units(text).into_iter();
        units
            .map(|unit| Passage::new(&crate::authorship::bare(&unit.text)))
            .collect()
    };
    let others = said(other);
    said(one)
        .iter()
        .any(|line| others.iter().any(|other| same_subject(line, other)))
}

/// Whether two sentences share half of what the shorter one says, and more
/// than a single word of a longer one.
fn same_subject(one: &Passage, other: &Passage) -> bool {
    let shared = one.shares(other);
    let (short, long) = (one.len().min(other.len()), one.len().max(other.len()));
    // Chinese comes in pieces of two characters, and each word that changes
    // breaks those beside it too.
    let pieces = one.words.iter().filter(|word| !word.is_ascii()).count();
    let part = if pieces * 2 > one.words.len() { 3 } else { 2 };
    shared * part >= short && (shared > 1 || (shared == 1 && long < 4))
}

/// The sentences of one source, to tell a new one from those it had before.
pub(crate) struct Sentences {
    pub(crate) source_id: String,
    /// Fingerprint and words of each.
    all: Vec<(String, Passage)>,
}

impl Sentences {
    pub(crate) fn new(source_id: &str, text: &str) -> Self {
        let units = crate::authorship::sentence_units(text).into_iter();
        Self {
            source_id: source_id.to_string(),
            all: units
                .map(|unit| (unit.hash, Passage::new(&unit.text)))
                .collect(),
        }
    }

    fn close_to<'a>(&'a self, line: &'a Passage) -> impl Iterator<Item = &'a String> {
        let all = self.all.iter();
        all.filter(|(_, said)| close(line, said))
            .map(|(hash, _)| hash)
    }

    fn touches(&self, line: &Passage) -> bool {
        self.all.iter().any(|(_, said)| said.shares(line) > 0)
    }

    /// Whether every sentence is new: with one that was there `before`, the
    /// others may be about something else.
    pub(crate) fn all_new(&self, before: &BTreeSet<String>) -> bool {
        !self.all.is_empty() && self.all.iter().all(|(hash, _)| !before.contains(hash))
    }
}

/// Under which name a memory's sentences are kept beside the page's lines.
pub(crate) fn memory_key(source_id: &str) -> String {
    format!("memory:{source_id}")
}

impl SourceText {
    pub(crate) fn new(text: &str) -> Self {
        let text = text.replace('\r', "");
        Self {
            lowered: one_line(&text),
            passages: text.split("\n\n").map(Passage::new).collect(),
        }
    }

    /// Whether one passage has the line, or half of its words and every number.
    pub(crate) fn says(&self, line: &str) -> bool {
        self.best(line).is_some()
    }

    /// How many words of the line the passage that says it has; all of them
    /// when it has the line as it is.
    pub(crate) fn best(&self, line: &str) -> Option<usize> {
        let line = one_line(&crate::authorship::bare(line));
        let line = line.trim_start_matches('#').trim();
        let whole = line.trim_end_matches(['.', '!', '?', ':', ';', ',']);
        let words = Passage::new(line);
        if whole.is_empty() || stands_in(&self.lowered, whole) {
            return Some(words.len());
        }
        let passages = self.passages.iter();
        passages.filter_map(|said| said.says(&words)).max()
    }

    /// The same, also over a blank line that came between its words.
    fn best_over_a_break(&self, line: &str) -> Option<usize> {
        let words = Passage::new(&crate::authorship::bare(line));
        let shares: Vec<usize> = self.passages.iter().map(|p| p.shares(&words)).collect();
        let split = self.passages.windows(2).zip(shares.windows(2));
        // Joined only where each has something of the line.
        let split = split.filter(|(_, shares)| shares.iter().all(|count| *count > 0));
        let split = split.filter_map(|(two, shares)| {
            let mut both = Passage::default();
            two.iter().for_each(|passage| both.join(passage));
            both.says(&words)
                .filter(|count| *count > shares[0].max(shares[1]))
        });
        split.max().max(self.best(line))
    }
}

/// The words and numbers of a line that its new wording does not have.
pub(crate) struct OldWords(Passage);

impl OldWords {
    /// Whether this line went for the same reason: it has some of those old
    /// words, and one sentence still says half of what else it says.
    pub(crate) fn explain(&self, now: &[Sentences], line: &str) -> bool {
        let line = Passage::new(&crate::authorship::bare(line));
        let same = self.0.shares(&line) + self.0.numbers.intersection(&line.numbers).count();
        let rest = line.without(&[&self.0]);
        let mut said = now.iter().flat_map(|source| source.all.iter());
        same > 0
            && rest.len() > 0
            && said.any(|(_, said)| {
                said.shares(&rest) * 2 >= rest.len() && rest.numbers.is_subset(&said.numbers)
            })
    }
}

/// How many words of a line one source says, or all of them together where no
/// single one says it.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Said {
    alone: Option<usize>,
    together: Option<usize>,
    /// The sources that said it, while they did.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub(crate) from: BTreeSet<String>,
    /// Fingerprints of their sentences about the same thing, while they said it.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub(crate) before: BTreeSet<String>,
}

impl Said {
    fn by(texts: &[SourceText], line: &str) -> Option<Self> {
        let said = Self {
            alone: texts.iter().filter_map(|text| text.best(line)).max(),
            together: say_together(texts, line),
            ..Self::default()
        };
        said.alone.or(said.together).map(|_| said)
    }

    /// Whether a source that said the line has a new sentence about the same
    /// thing: its new wording, or its new value.
    /// What of the line is in none of them comes back: the old words.
    pub(crate) fn new_wording(&self, now: &[Sentences], line: &str) -> Option<OldWords> {
        let line = Passage::new(&crate::authorship::bare(line));
        let sources = now.iter();
        let sources = sources.filter(|source| self.from.contains(&source.source_id));
        let new: Vec<&Passage> = sources
            .flat_map(|source| source.all.iter())
            .filter(|(hash, said)| !self.before.contains(hash) && close(&line, said))
            .map(|(_, said)| said)
            .collect();
        (!new.is_empty()).then(|| OldWords(line.without(&new)))
    }

    /// Whether the sources still say that much of the line. Another source that
    /// has the old word or number of something else does not count.
    pub(crate) fn still(&self, texts: &[SourceText], line: &str) -> bool {
        match self.alone {
            Some(_) => {
                let texts = texts.iter();
                texts.filter_map(|text| text.best_over_a_break(line)).max() >= self.alone
            }
            None => say_together(texts, line) >= self.together,
        }
    }
}

/// Whether `text` has `line`, not as a piece of a longer word or number.
fn stands_in(text: &str, line: &str) -> bool {
    let joins = |c: char| c.is_ascii_alphanumeric();
    text.match_indices(line).any(|(at, _)| {
        let (before, after) = (&text[..at], &text[at + line.len()..]);
        let mut next = after.chars();
        let goes_on = match next.next() {
            Some('.' | ',') => next.next().is_some_and(|c| c.is_ascii_digit()),
            Some(c) => joins(c),
            None => false,
        } && line.ends_with(joins);
        let mut last = before.chars().rev();
        let began = match last.next() {
            Some('.' | ',') => last.next().is_some_and(|c| c.is_ascii_digit()),
            Some(c) => joins(c),
            None => false,
        } && line.starts_with(joins);
        !goes_on && !began
    })
}

/// The same as [`SourceText::best`] for several sources together, each with the
/// passage closest to the line.
pub(crate) fn say_together<'a>(
    texts: impl IntoIterator<Item = &'a SourceText>,
    line: &str,
) -> Option<usize> {
    let line = Passage::new(&crate::authorship::bare(line));
    let mut said = Passage::default();
    for text in texts {
        let near = text.passages.iter().filter(|part| part.shares(&line) > 0);
        if let Some(closest) = near.max_by_key(|passage| passage.shares(&line)) {
            said.join(closest);
        }
    }
    said.says(&line)
}

/// Whether a line has a word to be found in other words, not only as it is.
pub(crate) fn has_words(line: &str) -> bool {
    !words(line).is_empty()
}

fn numbers(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_ascii_digit() && !matches!(c, '.' | ','))
        .map(|number| number.trim_matches(['.', ',']).replace(',', ""))
        .filter(|number| !number.is_empty())
        .collect()
}

fn words(text: &str) -> HashSet<String> {
    let words = crate::faithfulness::content_tokens(text);
    words.into_iter().collect()
}

fn short_words(text: &str) -> HashSet<String> {
    const COMMON: [&str; 44] = [
        "a", "i", "an", "the", "of", "to", "in", "on", "at", "by", "for", "and", "or", "is", "are",
        "was", "be", "it", "its", "as", "we", "our", "us", "you", "he", "she", "his", "her", "do",
        "so", "if", "but", "may", "can", "has", "had", "all", "any", "one", "up", "out", "now",
        "per", "via",
    ];
    text.split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|word| word.len() < 4 && word.chars().all(|c| c.is_ascii_alphabetic()))
        .filter(|word| !word.is_empty() && !COMMON.contains(&word.as_str()))
        .collect()
}

fn one_line(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    words.join(" ").to_lowercase()
}

/// Note the lines of the page that `sources` say now. Call it in the
/// transaction that changes them, before their rows go.
pub(super) async fn note_lines_on(
    conn: &libsql::Connection,
    page_id: &str,
    sources: &[(String, String)],
) -> Result<(), WenlanError> {
    let mut rows = conn
        .query(
            "SELECT content, stale_reason IS NULL, last_compiled FROM pages WHERE id = ?1",
            [page_id],
        )
        .await
        .map_err(sql)?;
    let Some(row) = rows.next().await.map_err(sql)? else {
        return Ok(());
    };
    let units = crate::authorship::sentence_units(&row.get::<String>(0).map_err(sql)?);
    let up_to_date = row.get::<i64>(1).map_err(sql)? != 0;
    let written: String = row.get(2).map_err(sql)?;
    drop(rows);
    let key = key(page_id);
    let kept: Option<BTreeMap<String, Said>> = metadata_json::load(conn, &key, sql).await?;
    let noted = kept
        .clone()
        .filter(|noted| !up_to_date && since(noted, &written))
        .unwrap_or_default();
    // All of this page's own sources: a line can rest on two of them.
    let mut rows = conn
        .query(
            "WITH linked(id) AS (
                 SELECT dst_id FROM edges
                 WHERE src_kind = 'page' AND src_id = ?1 AND edge_type = 'cites'
                   AND valid_until IS NULL
                 UNION
                 SELECT listed.value
                 FROM pages p, json_each(COALESCE(p.source_memory_ids, '[]')) listed
                 WHERE p.id = ?1)
             SELECT source, source_id FROM memories WHERE source_id IN (SELECT id FROM linked)
             UNION
             SELECT source, source_id FROM memories WHERE id IN (SELECT id FROM linked)",
            [page_id],
        )
        .await
        .map_err(sql)?;
    let mut own: Vec<(String, String)> = Vec::new();
    while let Some(row) = rows.next().await.map_err(sql)? {
        own.push((row.get(0).map_err(sql)?, row.get(1).map_err(sql)?));
    }
    drop(rows);
    if !own.iter().any(|one| sources.contains(one)) {
        return Ok(());
    }
    let mut texts = Vec::new();
    let mut parts = Vec::new();
    let mut memories = Vec::new();
    for (source, source_id) in &own {
        let mut rows = conn
            .query(
                "SELECT content FROM memories WHERE source = ?1 AND source_id = ?2
                    AND typeof(content) = 'text'
                 ORDER BY chunk_index",
                libsql::params![source.as_str(), source_id.as_str()],
            )
            .await
            .map_err(sql)?;
        let mut chunks = Vec::new();
        while let Some(row) = rows.next().await.map_err(sql)? {
            chunks.push(row.get::<String>(0).map_err(sql)?);
        }
        if !chunks.is_empty() {
            let text = chunks.join("\n\n");
            texts.push(SourceText::new(&text));
            parts.push(Sentences::new(source_id, &text));
            let kind = MemoryDB::resolve_one_source_kind(conn, source_id)
                .await
                .map_err(sql)?;
            if kind == "memory" {
                memories.push(parts.len() - 1);
            }
        }
    }
    let mut now: BTreeMap<String, Said> = units
        .into_iter()
        .filter_map(|unit| {
            let mut now = Said::by(&texts, &unit.text);
            if let Some(now) = &mut now {
                let line = Passage::new(&crate::authorship::bare(&unit.text));
                for (text, part) in texts.iter().zip(&parts) {
                    // One that rests on several: each that has a part of it.
                    let part_of_it = now.alone.is_none() && part.touches(&line);
                    if part_of_it || text.says(&unit.text) {
                        now.from.insert(part.source_id.clone());
                        now.before.extend(part.close_to(&line).cloned());
                    }
                }
            }
            let most = match (noted.get(&unit.hash).cloned(), now) {
                (Some(mut was), Some(now)) => {
                    // Once they stopped saying it, what they say about it is
                    // the new wording, not one from before.
                    if was.still(&texts, &unit.text) {
                        was.from.extend(now.from);
                        was.before.extend(now.before);
                    }
                    was.alone = was.alone.max(now.alone);
                    was.together = was.together.max(now.together);
                    was
                }
                (was, now) => was.or(now)?,
            };
            Some((unit.hash, most))
        })
        .collect();
    for part in memories.iter().map(|at| &parts[*at]) {
        let key = memory_key(&part.source_id);
        let mut said = noted.get(&key).cloned().unwrap_or_default();
        said.before
            .extend(part.all.iter().map(|(hash, _)| hash.clone()));
        now.insert(key, said);
    }
    let written = Said {
        from: BTreeSet::from([written]),
        ..Said::default()
    };
    now.insert(WRITTEN.to_string(), written);
    if Some(&now) != kept.as_ref() {
        metadata_json::save(conn, &key, &now, sql).await?;
    }
    Ok(())
}

/// Keep what was noted about a source that gets a new id.
pub(super) async fn follow_renamed_source_on(
    conn: &libsql::Connection,
    page_id: &str,
    old: &str,
    new: &str,
) -> Result<(), WenlanError> {
    let key = key(page_id);
    let Some(mut noted) = metadata_json::load::<BTreeMap<String, Said>>(conn, &key, sql).await?
    else {
        return Ok(());
    };
    let mut renamed = false;
    for said in noted.values_mut() {
        if said.from.remove(old) {
            said.from.insert(new.to_string());
            renamed = true;
        }
    }
    if renamed {
        metadata_json::save(conn, &key, &noted, sql).await?;
    }
    Ok(())
}

/// Keep what was noted when a page gets a new id.
pub(super) async fn carry_on(
    conn: &libsql::Connection,
    old: &str,
    new: &str,
) -> Result<(), WenlanError> {
    conn.execute(
        "UPDATE OR IGNORE app_metadata SET key = ?2 WHERE key = ?1",
        libsql::params![key(old), key(new)],
    )
    .await
    .map_err(sql)?;
    Ok(())
}

impl MemoryDB {
    /// Fingerprints of the page's lines that a source said before it changed,
    /// each with how many of its words one passage had.
    pub(crate) async fn lines_sources_said(
        &self,
        page: &Page,
    ) -> Result<HashMap<String, Said>, WenlanError> {
        let conn = self.conn.lock().await;
        let noted: Option<BTreeMap<String, Said>> =
            metadata_json::load(&conn, &key(&page.id), sql).await?;
        let noted = noted.filter(|noted| since(noted, &page.last_compiled));
        Ok(noted.unwrap_or_default().into_iter().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::{say_together, Said, SourceText};

    #[test]
    fn ux_ask_8_a_line_is_said_whole_and_with_its_numbers() {
        let source = SourceText::new("The fee is $120 a month.\n\nIt costs $1.50, by card.");
        for (line, said) in [
            ("The fee is $120.", true),
            ("The fee is $12.", false),
            ("- It costs $1.50", true),
            ("It costs $1.", false),
            ("The monthly fee is $90", false),
        ] {
            assert_eq!(source.says(line), said, "{line}");
        }
        let one = SourceText::new("Rules.\n\nMembers pay a $12 fee by card.");
        let two = SourceText::new("Orders ship within 30 days.");
        let line = "Members pay a $12 fee by card, and orders ship within 30 days [1][2].";
        assert!(!one.says(line) && !two.says(line));
        // Nor does another source, or the next passage, stand in for what changed.
        for (line, was, now, other) in [
            (
                "Retention: 30 days",
                "Retention: 30 days",
                "Retention: 90 days",
                "Backups are kept for 30 days.",
            ),
            (
                "Billing jobs run every night on AWS.",
                "The billing jobs run on AWS every night.",
                "The billing jobs run on GCP every night.",
                "The website runs on AWS.",
            ),
            (
                "The timeout is 30 seconds",
                "The timeout is 30 seconds.",
                "The timeout is 90 seconds.\n\nGive up after 30 tries.",
                "Tries are free.",
            ),
        ] {
            let texts = |one: &str| [SourceText::new(one), SourceText::new(other)];
            let said = Said::by(&texts(was), line).unwrap();
            assert!(said.still(&texts(was), line), "{line}");
            assert!(!said.still(&texts(now), line), "{line}");
        }
        // Short words count, and a new blank line takes nothing away.
        let line = "Billing jobs run every night on AWS.";
        let aws = SourceText::new("The billing jobs run on AWS every night.");
        let gcp = SourceText::new("The billing jobs run on GCP every night.");
        assert!(gcp.best(line) < aws.best(line));
        let line = "Billing charges members by card nightly and sends receipts.";
        let text = "Billing runs nightly. It charges members by card and sends receipts.";
        let split = text.replace(". It", ".\n\nIt");
        let before = SourceText::new(text).best(line);
        assert!(before.is_some());
        assert_eq!(SourceText::new(&split).best_over_a_break(line), before);
        let line = "Members pay a $12 fee by card, and orders ship within 30 days [1][2].";
        assert_eq!(say_together([&one, &two], line), Some(8));
        assert_eq!(say_together([&one, &two], &line.replace("30", "90")), None);
    }
}
