// SPDX-License-Identifier: Apache-2.0
//! "About you" (UX-YOU-1): one short page of facts about the person.
//!
//! It is one Markdown file, `USER.md` in Wenlan's own folder, and not a row in
//! the page database: nothing that shares, searches, exports or tidies pages
//! can reach it, so it never gets to a team. What was changed, by whom and
//! from which words is kept beside it, so any change can be taken back and a
//! line that was taken off is not written again from an old chat.

use crate::error::WenlanError;
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use wenlan_types::about_you::{
    refusal, told, AboutYou, AboutYouChange, AboutYouChanged, AboutYouFact,
};

pub const FILE_NAME: &str = "USER.md";
const RECORD_NAME: &str = "about-you.json";
const TITLE: &str = "# About you";
/// Who made a change Wenlan made by itself.
pub const WENLAN: &str = "wenlan";
/// The page is read whole, so a file far past a page is refused, not read.
const MAX_FILE_BYTES: u64 = 64 * 1024;
/// A fact is one sentence. Longer than this, it is a paragraph.
const MAX_FACT_CHARS: usize = 300;
/// The person's saves while they type are one change.
const TYPING_SECS: i64 = 600;

/// One writer at a time in the daemon, which owns the file.
static WRITER: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Record {
    #[serde(default)]
    history: Vec<Step>,
    /// The last day a line is true, by [`key`].
    #[serde(default)]
    until: BTreeMap<String, NaiveDate>,
    /// Changes made in the night that no AI tool has passed on yet.
    #[serde(default)]
    untold: BTreeSet<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Step {
    id: String,
    at: i64,
    #[serde(default)]
    by: Option<String>,
    before: String,
    after: String,
    /// The person's own words behind it.
    #[serde(default)]
    said: Vec<String>,
    /// Undo took it back, or it is itself an Undo.
    #[serde(default)]
    settled: bool,
}

impl Step {
    fn change(&self) -> AboutYouChange {
        let (before, after) = (facts(&self.before), facts(&self.after));
        AboutYouChange {
            id: self.id.clone(),
            at: self.at,
            by: self.by.clone(),
            added: not_in(&after, &before),
            removed: not_in(&before, &after),
        }
    }
}

fn not_in(lines: &[String], other: &[String]) -> Vec<String> {
    let other: BTreeSet<String> = other.iter().map(|line| key(line)).collect();
    lines
        .iter()
        .filter(|line| !other.contains(&key(line)))
        .cloned()
        .collect()
}

/// The last day a new line stands, by its key; `None` for a lasting fact.
type LastDays = Vec<(String, Option<NaiveDate>)>;

fn invalid(message: impl Into<String>) -> WenlanError {
    WenlanError::Validation(message.into())
}

/// The same fact, however it is cased, spaced or ended.
fn key(line: &str) -> String {
    line.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn without_marker(line: &str) -> &str {
    let line = line.trim();
    for marker in ["- ", "* ", "+ "] {
        if let Some(rest) = line.strip_prefix(marker) {
            return rest.trim();
        }
    }
    line
}

/// The facts on the page: every line that is not a heading.
fn facts(text: &str) -> Vec<String> {
    text.lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .map(without_marker)
        .filter(|line| !key(line).is_empty())
        .map(str::to_owned)
        .collect()
}

fn version(text: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(&Sha256::digest(text.as_bytes())[..8])
}

/// The page in `dir`, held for one read or change.
pub struct Store {
    dir: PathBuf,
    text: String,
    record: Record,
    now: i64,
    _writer: MutexGuard<'static, ()>,
}

impl Store {
    /// The page of this daemon's own library.
    pub fn open() -> Result<Self, WenlanError> {
        Self::open_in(
            &crate::config::wenlan_home(),
            chrono::Utc::now().timestamp(),
            chrono::Local::now().date_naive(),
        )
    }

    /// The page in `dir`, at a given time.
    pub fn open_in(dir: &Path, now: i64, today: NaiveDate) -> Result<Self, WenlanError> {
        let writer = WRITER.lock().unwrap_or_else(|held| held.into_inner());
        let record = match std::fs::read(dir.join(RECORD_NAME)) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(error) if error.kind() == ErrorKind::NotFound => Record::default(),
            Err(error) => return Err(error.into()),
        };
        let mut store = Self {
            dir: dir.to_path_buf(),
            text: read_page(&dir.join(FILE_NAME))?,
            record,
            now,
            _writer: writer,
        };
        store.take_in_hand_edit()?;
        store.drop_past_plans(today)?;
        Ok(store)
    }

    pub fn page(&self) -> AboutYou {
        AboutYou {
            lines: facts(&self.text),
            version: version(&self.text),
            last_change: self.last_open().map(Step::change),
            untold: self
                .record
                .history
                .iter()
                .filter(|step| self.record.untold.contains(&step.id))
                .map(Step::change)
                .collect(),
            text: self.text.clone(),
        }
    }

    /// Lines that were on the page and were taken off, by the person, a newer
    /// fact or the end of a plan.
    pub fn taken_off(&self) -> Vec<String> {
        let mut off: BTreeMap<String, String> = BTreeMap::new();
        for step in &self.record.history {
            let change = step.change();
            for line in change.added {
                off.remove(&key(&line));
            }
            for line in change.removed {
                off.insert(key(&line), line);
            }
        }
        off.into_values().collect()
    }

    /// Whether the page was ever written, by anyone.
    pub fn is_new(&self) -> bool {
        self.record.history.is_empty()
    }

    /// The person's own edit of the page.
    pub fn save(&mut self, text: &str, from: &str) -> Result<AboutYouChanged, WenlanError> {
        if text.len() as u64 > MAX_FILE_BYTES {
            return Err(invalid(refusal::TOO_LONG_PAGE));
        }
        let mut text = tidy(text);
        if from != version(&self.text) {
            // An AI tool changed the page while the person typed: both stay
            // when they changed different lines.
            let opened = self
                .record
                .history
                .iter()
                .rev()
                .map(|step| step.after.as_str())
                .chain([""])
                .find(|after| version(after) == from);
            text = opened
                .and_then(|opened| {
                    crate::rulesync_personal::merge_rule_text(opened, &self.text, &text).ok()
                })
                .ok_or_else(|| WenlanError::Conflict(refusal::CHANGED_SINCE.into()))?;
        }
        // A save while the person types is part of the same change.
        let typing = self.record.history.last().is_some_and(|step| {
            step.by.is_none() && !step.settled && self.now - step.at < TYPING_SECS
        });
        if typing && text != self.text {
            let mut step = self.record.history.pop().expect("a last step");
            step.after = text.clone();
            step.at = self.now;
            if step.after != step.before {
                self.record.history.push(step);
            }
            self.write(text)?;
            return Ok(self.changed(None));
        }
        let change = self.step(text, None, Vec::new(), false)?;
        Ok(self.changed(change))
    }

    /// Facts an AI tool heard from the person, or lines they asked to take
    /// off. All of it goes on, or none.
    pub fn change(
        &mut self,
        add: &[AboutYouFact],
        remove: &[String],
        by: &str,
    ) -> Result<AboutYouChanged, WenlanError> {
        if add.is_empty() && remove.is_empty() {
            return Err(invalid(refusal::NOTHING_GIVEN));
        }
        let (text, until) = self.edited(add, remove)?;
        let said = add.iter().map(|fact| fact.said.trim().to_owned()).collect();
        for (line, day) in until {
            match day {
                Some(day) => self.record.until.insert(line, day),
                None => self.record.until.remove(&line),
            };
        }
        let change = self.step(tidy(&text), Some(by.to_owned()), said, false)?;
        if let Some(change) = change.as_ref().filter(|_| by == WENLAN) {
            self.record.untold.insert(change.id.clone());
        }
        self.write_record()?;
        Ok(self.changed(change))
    }

    /// Whether the page would take this fact as it stands now.
    pub fn accepts(&self, fact: &AboutYouFact) -> Result<(), WenlanError> {
        self.edited(std::slice::from_ref(fact), &[]).map(|_| ())
    }

    /// The page with these changes on it, and the last day of each line added.
    fn edited(
        &self,
        add: &[AboutYouFact],
        remove: &[String],
    ) -> Result<(String, LastDays), WenlanError> {
        let off: BTreeSet<String> = self.taken_off().iter().map(|line| key(line)).collect();
        let mut text = self.text.clone();
        let mut until = Vec::new();
        for line in remove {
            text = replace_line(&text, line, None).ok_or_else(|| invalid(refusal::NOT_ON_PAGE))?;
        }
        for fact in add {
            let line = checked_fact(&fact.fact)?;
            if fact.said.trim().is_empty() {
                return Err(invalid(refusal::NO_WORDS));
            }
            let last_day = fact.until.as_deref().map(last_day).transpose()?;
            if off.contains(&key(&line)) && !fact.said_again {
                return Err(invalid(refusal::TAKEN_OFF));
            }
            let there = facts(&text).iter().any(|have| key(have) == key(&line));
            text = match &fact.replaces {
                Some(old) if key(old) != key(&line) => {
                    replace_line(&text, old, (!there).then_some(line.as_str()))
                        .ok_or_else(|| invalid(refusal::NOT_ON_PAGE))?
                }
                _ if there => text,
                _ => add_line(&text, &line, last_day.is_some()),
            };
            until.push((key(&line), last_day));
        }
        Ok((text, until))
    }

    /// Take one change back, the last one when no id is given. What was
    /// written since stays.
    pub fn undo(
        &mut self,
        id: Option<&str>,
        by: Option<&str>,
    ) -> Result<AboutYouChanged, WenlanError> {
        let at = match id {
            Some(id) => self
                .record
                .history
                .iter()
                .position(|step| step.id == id && !step.settled),
            None => self.record.history.iter().rposition(|step| !step.settled),
        };
        let Some(at) = at else {
            return Err(invalid(refusal::NOTHING_TO_UNDO));
        };
        let step = self.record.history[at].clone();
        let text = if step.after == self.text {
            step.before.clone()
        } else {
            crate::rulesync_personal::merge_rule_text(&step.after, &self.text, &step.before)
                .map_err(|_| WenlanError::Conflict(refusal::CHANGED_AGAIN.into()))?
        };
        self.record.history[at].settled = true;
        self.record.untold.remove(&step.id);
        let change = self.step(tidy(&text), by.map(str::to_owned), Vec::new(), true)?;
        self.write_record()?;
        Ok(self.changed(change))
    }

    /// The person has been told of these.
    pub fn mark_told(&mut self, ids: &[String]) -> Result<(), WenlanError> {
        let before = self.record.untold.len();
        self.record.untold.retain(|id| !ids.contains(id));
        if self.record.untold.len() != before {
            self.write_record()?;
        }
        Ok(())
    }

    fn last_open(&self) -> Option<&Step> {
        self.record.history.iter().rev().find(|step| !step.settled)
    }

    fn changed(&self, change: Option<AboutYouChange>) -> AboutYouChanged {
        AboutYouChanged {
            told: change
                .as_ref()
                .map_or_else(|| "Your About you page already says that.".into(), told),
            page: self.page(),
            change,
        }
    }

    /// Record and write one change; nothing when it changes nothing.
    fn step(
        &mut self,
        after: String,
        by: Option<String>,
        said: Vec<String>,
        settled: bool,
    ) -> Result<Option<AboutYouChange>, WenlanError> {
        if after == self.text {
            return Ok(None);
        }
        let step = Step {
            id: uuid::Uuid::new_v4().simple().to_string()[..12].to_owned(),
            at: self.now,
            by,
            before: self.text.clone(),
            after: after.clone(),
            said,
            settled,
        };
        let change = step.change();
        self.record.history.push(step);
        self.write(after)?;
        Ok(Some(change))
    }

    /// The person edited `USER.md` in another editor: their edit stands.
    fn take_in_hand_edit(&mut self) -> Result<(), WenlanError> {
        let known = self
            .record
            .history
            .last()
            .map_or(String::new(), |step| step.after.clone());
        if known == self.text {
            return Ok(());
        }
        let found = std::mem::replace(&mut self.text, known);
        self.step(found, None, Vec::new(), false)?;
        Ok(())
    }

    fn drop_past_plans(&mut self, today: NaiveDate) -> Result<(), WenlanError> {
        let past: BTreeSet<String> = self
            .record
            .until
            .iter()
            .filter(|(_, day)| **day < today)
            .map(|(line, _)| line.clone())
            .collect();
        if past.is_empty() {
            return Ok(());
        }
        let mut text = self.text.clone();
        for line in facts(&self.text) {
            if past.contains(&key(&line)) {
                text = replace_line(&text, &line, None).unwrap_or(text);
            }
        }
        self.record.until.retain(|line, _| !past.contains(line));
        if self
            .step(tidy(&text), Some(WENLAN.into()), Vec::new(), false)?
            .is_none()
        {
            self.write_record()?;
        }
        Ok(())
    }

    /// The page first: if the record is not written after it, the next read
    /// takes the page in as a hand edit, and nothing on it is lost.
    fn write(&mut self, text: String) -> Result<(), WenlanError> {
        let page = if text.is_empty() {
            format!("{TITLE}\n")
        } else {
            format!("{TITLE}\n\n{text}\n")
        };
        write_private(&self.dir, FILE_NAME, page.as_bytes())?;
        self.text = text;
        self.write_record()
    }

    fn write_record(&self) -> Result<(), WenlanError> {
        write_private(
            &self.dir,
            RECORD_NAME,
            &serde_json::to_vec_pretty(&self.record)?,
        )
    }
}

fn read_page(path: &Path) -> Result<String, WenlanError> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(String::new()),
        Err(error) => return Err(error.into()),
    };
    if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
        return Err(invalid(refusal::NOT_A_PAGE));
    }
    let text = String::from_utf8(std::fs::read(path)?).map_err(|_| invalid(refusal::NOT_TEXT))?;
    let text = text.replace("\r\n", "\n");
    let body = match text.trim_start_matches('\u{feff}').split_once('\n') {
        Some((first, rest)) if first.trim_end() == TITLE => rest,
        None if text.trim_end() == TITLE => "",
        _ => &text,
    };
    Ok(tidy(body))
}

/// Written whole beside the old file and swapped in, readable by this user
/// only (a temp file is made so).
fn write_private(dir: &Path, name: &str, bytes: &[u8]) -> Result<(), WenlanError> {
    std::fs::create_dir_all(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(dir.join(name)).map_err(|error| error.error)?;
    Ok(())
}

/// No blank lines at either end, and no spaces left behind on empty lines.
fn tidy(text: &str) -> String {
    let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    lines.join("\n").trim_matches('\n').to_owned()
}

fn checked_fact(fact: &str) -> Result<String, WenlanError> {
    let line = without_marker(fact).trim_start_matches('#').trim();
    // Lines on the page end without a full stop.
    let line = line.trim_end_matches(['.', '。']);
    if key(line).is_empty() {
        return Err(invalid(refusal::EMPTY_FACT));
    }
    if line.chars().count() > MAX_FACT_CHARS || line.contains(['\n', '\r']) {
        return Err(invalid(refusal::LONG_FACT));
    }
    if line
        .chars()
        .any(|c| c.is_control() || crate::skill_registry::is_invisible(c))
    {
        return Err(invalid(refusal::HIDDEN_CHARACTERS));
    }
    if !crate::rulesync_personal::credentials::credential_line_numbers(line).is_empty() {
        return Err(invalid(refusal::HOLDS_A_KEY));
    }
    Ok(line.to_owned())
}

fn last_day(day: &str) -> Result<NaiveDate, WenlanError> {
    NaiveDate::parse_from_str(day.trim(), "%Y-%m-%d").map_err(|_| invalid(refusal::NOT_A_DAY))
}

/// `text` with the line that says `old` changed to `new`, or taken off. A
/// heading left with nothing under it goes too. `None` when no line says it.
fn replace_line(text: &str, old: &str, new: Option<&str>) -> Option<String> {
    let wanted = key(without_marker(old));
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let at = lines.iter().position(|line| {
        !line.trim_start().starts_with('#')
            && !wanted.is_empty()
            && key(without_marker(line)) == wanted
    })?;
    match new {
        Some(new) => {
            let start = lines[at].len() - lines[at].trim_start().len();
            let marker = if without_marker(&lines[at]).len() < lines[at].trim().len() {
                &lines[at][start..start + 2]
            } else {
                ""
            };
            lines[at] = format!("{}{marker}{new}", &lines[at][..start]);
        }
        None => {
            lines.remove(at);
            let above = lines[..at].iter().rposition(|line| !line.trim().is_empty());
            let below = lines[at..].iter().find(|line| !line.trim().is_empty());
            if let Some(heading) = above.filter(|i| lines[*i].starts_with('#')) {
                if below.is_none_or(|line| line.starts_with('#')) {
                    lines.drain(heading..at);
                }
            }
        }
    }
    Some(lines.join("\n"))
}

const YOU: [&str; 2] = ["You", "你"];
const RIGHT_NOW: [&str; 2] = ["Right now", "目前"];

/// `text` with one more line, in the section it belongs to. The person may
/// have renamed or removed the sections; then it goes at the end.
fn add_line(text: &str, line: &str, plan: bool) -> String {
    let names = if plan { RIGHT_NOW } else { YOU };
    let heading = |line: &str, names: [&str; 2]| {
        line.strip_prefix('#')
            .is_some_and(|rest| names.contains(&rest.trim_start_matches('#').trim()))
    };
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let section = lines.iter().position(|line| heading(line, names));
    let end = |from: usize, lines: &[String]| {
        lines[from..]
            .iter()
            .position(|line| line.starts_with('#'))
            .map_or(lines.len(), |next| from + next)
    };
    let new_line = format!("- {line}");
    if let Some(section) = section {
        let end = end(section + 1, &lines);
        let last = lines[..end]
            .iter()
            .rposition(|line| !line.trim().is_empty())
            .unwrap_or(section);
        let mut put = vec![new_line];
        if last == section {
            put.insert(0, String::new());
        }
        lines.splice(last + 1..last + 1, put);
        return lines.join("\n");
    }
    let chinese = line.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c));
    let block = format!("## {}\n\n{new_line}", names[usize::from(chinese)]);
    if plan || text.is_empty() {
        return format!("{text}\n\n{block}");
    }
    match lines.iter().position(|line| heading(line, RIGHT_NOW)) {
        // Only plans so far: who the person is comes above them.
        Some(0) => format!("{block}\n\n{text}"),
        Some(at) => format!(
            "{}\n{new_line}\n\n{}",
            lines[..at].join("\n").trim_end(),
            lines[at..].join("\n")
        ),
        None => format!("{text}\n{new_line}"),
    }
}

#[cfg(test)]
#[path = "about_you_test.rs"]
mod tests;
