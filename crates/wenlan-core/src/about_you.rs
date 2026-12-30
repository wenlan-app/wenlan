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
/// Changes kept whole, so Undo can take them back. Of older ones only the
/// lines they took off are kept.
const KEPT_STEPS: usize = 50;
/// Saves remembered, so one sent again is not made twice.
const KEPT_SAVES: usize = 8;
/// The person's saves while they type are one change.
const TYPING_SECS: i64 = 600;
/// An AI tool can leave a change unsaid, or say it and not report that, so
/// this many chats are asked to pass it on.
const TELLING_CHATS: u8 = 3;
/// A chat can read the page more than once as it starts, so reads this close
/// together count as one chat.
const ONE_START_SECS: i64 = 600;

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
    /// How many chats were asked to pass each of `untold` on, and when last.
    #[serde(default)]
    asked: BTreeMap<String, (u8, i64)>,
    /// Lines taken off by changes no longer in `history`, by [`key`].
    #[serde(default)]
    off: BTreeMap<String, String>,
    /// The person's last saves, by the editor's own name for each.
    #[serde(default)]
    saves: Vec<String>,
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
    /// Lines a newer fact took the place of, by [`key`].
    #[serde(default)]
    replaced: Vec<String>,
    /// The last day of each plan this took off the page, by [`key`], for Undo.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    until: BTreeMap<String, NaiveDate>,
    /// Undo took it back, or it is itself an Undo.
    #[serde(default)]
    settled: bool,
}

impl Step {
    /// Keep the last day of each plan that is on the page now, by `live`, and
    /// not after this.
    fn keep_last_days(&mut self, live: &BTreeMap<String, NaiveDate>) {
        let on: BTreeSet<String> = facts(&self.after).iter().map(|line| key(line)).collect();
        self.until.extend(live.clone());
        self.until.retain(|line, _| !on.contains(line));
    }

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

/// The same fact, however it is cased, spaced or ended. `+` and `#` count:
/// C, C++ and C# are three facts.
fn key(line: &str) -> String {
    line.split(|c: char| !c.is_alphanumeric() && !matches!(c, '+' | '#'))
        .filter(|word| word.contains(char::is_alphanumeric))
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

pub(crate) fn same_fact(a: &str, b: &str) -> bool {
    key(a) == key(b)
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
    today: NaiveDate,
    _writer: MutexGuard<'static, ()>,
}

fn no_words(fact: &AboutYouFact) -> bool {
    fact.said.trim().is_empty()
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
            // The parser's own words could repeat a line, so they stay here.
            Ok(bytes) => {
                serde_json::from_slice(&bytes).map_err(|_| invalid(refusal::RECORD_BROKEN))?
            }
            Err(error) if error.kind() == ErrorKind::NotFound => Record::default(),
            Err(error) => return Err(error.into()),
        };
        let mut store = Self {
            dir: dir.to_path_buf(),
            text: read_page(&dir.join(FILE_NAME))?,
            record,
            now,
            today,
            _writer: writer,
        };
        store.take_in_hand_edit()?;
        store.drop_past_plans()?;
        Ok(store)
    }

    pub fn page(&self) -> AboutYou {
        let lines = facts(&self.text);
        // Only what is still true of the page, in the words it has now: the
        // person may have changed or taken off one of a change's lines since.
        // What a line now gone replaced is not known, so the replaced lines
        // are then left out too.
        let still_true = |step: &Step| {
            let mut change = step.change();
            let now = |line: &String| {
                let same = lines.iter().find(|now| *now == line);
                same.or_else(|| lines.iter().find(|now| key(now) == key(line)))
                    .cloned()
            };
            let added: Vec<String> = change.added.iter().filter_map(now).collect();
            if added.len() == change.added.len() {
                change.removed.retain(|line| now(line).is_none());
            } else {
                change.removed.clear();
            }
            change.added = added;
            change
        };
        AboutYou {
            lines: lines.clone(),
            version: version(&self.text),
            last_change: self
                .record
                .history
                .iter()
                .rev()
                .find(|step| step.by.is_some() && self.stands(step))
                .map(still_true),
            untold: self
                .record
                .history
                .iter()
                .filter(|step| self.record.untold.contains(&step.id) && self.stands(step))
                .map(still_true)
                .collect(),
            text: self.text.clone(),
            start_text: String::new(),
        }
    }

    /// Lines that were on the page and were taken off, by the person, a newer
    /// fact or the end of a plan.
    pub fn taken_off(&self) -> Vec<String> {
        let mut off = self.record.off.clone();
        for step in &self.record.history {
            note_off(&mut off, step);
        }
        off.into_values().collect()
    }

    /// Lines a newer fact took the place of, and when. They were true once, so
    /// unlike other lines that were taken off they may become true again.
    pub fn replaced(&self) -> Vec<(String, i64)> {
        let mut replaced = BTreeMap::new();
        for step in &self.record.history {
            let change = step.change();
            for line in &change.added {
                replaced.remove(&key(line));
            }
            for line in change.removed {
                if !step.settled && step.replaced.contains(&key(&line)) {
                    replaced.insert(key(&line), (line, step.at));
                } else {
                    replaced.remove(&key(&line));
                }
            }
        }
        replaced.into_values().collect()
    }

    /// When each line on the page was written, top to bottom. A line older
    /// than the kept changes counts as written with the oldest of them.
    pub fn written_at(&self) -> Vec<i64> {
        let oldest = self.record.history.first().map_or(0, |step| step.at);
        let mut at = BTreeMap::new();
        for step in &self.record.history {
            for line in step.change().added {
                at.insert(key(&line), step.at);
            }
        }
        facts(&self.text)
            .iter()
            .map(|line| at.get(&key(line)).copied().unwrap_or(oldest))
            .collect()
    }

    /// Whether what a change did is still so on the page, so telling of it
    /// and offering Undo makes sense.
    fn stands(&self, step: &Step) -> bool {
        let now: BTreeSet<String> = facts(&self.text).iter().map(|line| key(line)).collect();
        let on = |line: &String| now.contains(&key(line));
        let change = step.change();
        !step.settled
            && if change.added.is_empty() {
                change.removed.iter().any(|line| !on(line))
            } else {
                change.added.iter().any(on)
            }
    }

    /// Whether the page was ever written, by anyone.
    pub fn is_new(&self) -> bool {
        self.record.history.is_empty()
    }

    /// [`Self::save`], made once however often the editor sends it.
    pub fn save_once(
        &mut self,
        id: &str,
        text: &str,
        base: &str,
    ) -> Result<AboutYouChanged, WenlanError> {
        if self.record.saves.iter().any(|made| made == id) {
            return Ok(self.changed(None));
        }
        if !id.is_empty() {
            self.record.saves.push(id.to_owned());
            let old = self.record.saves.len().saturating_sub(KEPT_SAVES);
            self.record.saves.drain(..old);
        }
        let changed = self.save(text, base)?;
        self.write_record()?;
        Ok(changed)
    }

    /// The person's own edit of the page. `base` is the page as their editor
    /// last had it: what an AI tool changed since stays, except in a line the
    /// person changed too, where theirs stands.
    pub fn save(&mut self, text: &str, base: &str) -> Result<AboutYouChanged, WenlanError> {
        let text = merge(&tidy(base), &self.text, &tidy(text)).0;
        fits(&text)?;
        // A save while the person types is part of the same change.
        let typing = self.record.history.last().is_some_and(|step| {
            step.by.is_none() && !step.settled && self.now - step.at < TYPING_SECS
        });
        if typing && text != self.text {
            let mut step = self.record.history.pop().expect("a last step");
            step.after = text.clone();
            step.at = self.now;
            if step.after != step.before {
                step.keep_last_days(&self.record.until);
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
        if add.iter().any(no_words) {
            return Err(invalid(refusal::NO_WORDS));
        }
        self.change_without_words(add, remove, by)
    }

    /// The same from an app on the web, which never sends the person's exact
    /// words.
    pub fn change_without_words(
        &mut self,
        add: &[AboutYouFact],
        remove: &[String],
        by: &str,
    ) -> Result<AboutYouChanged, WenlanError> {
        if add.is_empty() && remove.is_empty() {
            return Err(invalid(refusal::NOTHING_GIVEN));
        }
        let (text, until) = self.edited(add, remove)?;
        let said = add
            .iter()
            .filter(|fact| !no_words(fact))
            .map(|fact| fact.said.trim().to_owned())
            .collect();
        // Only for lines that stay: one this takes off keeps the day it had.
        let on: BTreeSet<String> = facts(&text).iter().map(|line| key(line)).collect();
        for (line, day) in until.into_iter().filter(|(line, _)| on.contains(line)) {
            match day {
                Some(day) => self.record.until.insert(line, day),
                None => self.record.until.remove(&line),
            };
        }
        let change = self.step(tidy(&text), Some(by.to_owned()), said, false)?;
        if let (Some(_), Some(step)) = (&change, self.record.history.last_mut()) {
            step.replaced = add
                .iter()
                .filter_map(|fact| fact.replaces.as_deref())
                .map(|line| key(without_marker(line)))
                .collect();
        }
        if let Some(change) = change.as_ref().filter(|_| by == WENLAN) {
            self.record.untold.insert(change.id.clone());
        }
        self.write_record()?;
        Ok(self.changed(change))
    }

    /// Whether the page would take this fact as it stands now.
    pub fn accepts(&self, fact: &AboutYouFact) -> Result<(), WenlanError> {
        if no_words(fact) {
            return Err(invalid(refusal::NO_WORDS));
        }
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
            let last_day = fact.until.as_deref().map(last_day).transpose()?;
            if last_day.is_some_and(|day| day < self.today) {
                return Err(invalid(refusal::OVER));
            }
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
            // "Undo" said to an AI tool means what a tool did last, not what
            // the person typed since, and never that a plan's last day passed.
            None => self.record.history.iter().rposition(|step| {
                let plan_over = step.by.as_deref() == Some(WENLAN) && step.said.is_empty();
                self.stands(step) && !plan_over && (by.is_none() || step.by.is_some())
            }),
        };
        let Some(at) = at else {
            return Err(invalid(refusal::NOTHING_TO_UNDO));
        };
        let step = self.record.history[at].clone();
        let (text, clash) = merge(&step.after, &self.text, &step.before);
        if clash || !self.stands(&step) {
            return Err(WenlanError::Conflict(refusal::CHANGED_AGAIN.into()));
        }
        self.record.history[at].settled = true;
        self.record.untold.remove(&step.id);
        for line in not_in(&facts(&text), &facts(&self.text)) {
            if let Some(day) = step.until.get(&key(&line)) {
                self.record.until.insert(key(&line), *day);
            }
        }
        let change = self.step(tidy(&text), by.map(str::to_owned), Vec::new(), true)?;
        self.write_record()?;
        Ok(self.changed(change))
    }

    /// A chat starts and is asked to pass on the oldest change in `untold`:
    /// one a chat, so "forget that" is always about one.
    pub fn ask_to_tell(&mut self) -> Result<AboutYou, WenlanError> {
        let now = self.now;
        let same_start = |at: i64| now - at < ONE_START_SECS;
        let asked = &self.record.asked;
        self.record.untold.retain(|id| {
            asked
                .get(id)
                .is_none_or(|(chats, at)| *chats < TELLING_CHATS || same_start(*at))
        });
        let mut page = self.page();
        page.untold.truncate(1);
        if let Some(change) = page.untold.first() {
            let (chats, at) = self.record.asked.entry(change.id.clone()).or_default();
            if *chats == 0 || !same_start(*at) {
                *chats += 1;
                *at = now;
            }
        }
        if !self.record.asked.is_empty() {
            self.drop_told()?;
        }
        page.start_text = wenlan_types::about_you::start_text(&page);
        Ok(page)
    }

    /// The person has been told of these. Any other still waits.
    pub fn mark_told(&mut self, ids: &[&str]) -> Result<AboutYou, WenlanError> {
        self.record.untold.retain(|id| !ids.contains(&id.as_str()));
        self.drop_told()?;
        Ok(self.page())
    }

    fn drop_told(&mut self) -> Result<(), WenlanError> {
        let untold = &self.record.untold;
        self.record.asked.retain(|id, _| untold.contains(id));
        self.write_record()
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
        fits(&after)?;
        let mut step = Step {
            id: uuid::Uuid::new_v4().simple().to_string()[..12].to_owned(),
            at: self.now,
            by,
            before: self.text.clone(),
            after: after.clone(),
            said,
            replaced: Vec::new(),
            until: BTreeMap::new(),
            settled,
        };
        step.keep_last_days(&self.record.until);
        let change = step.change();
        self.record.history.push(step);
        while self.record.history.len() > KEPT_STEPS {
            let old = self.record.history.remove(0);
            note_off(&mut self.record.off, &old);
            self.record.untold.remove(&old.id);
        }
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

    fn drop_past_plans(&mut self) -> Result<(), WenlanError> {
        let past: BTreeSet<String> = self
            .record
            .until
            .iter()
            .filter(|(_, day)| **day < self.today)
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
        // A plan the person reworded or took off has no last day any more.
        let on: BTreeSet<String> = facts(&text).iter().map(|line| key(line)).collect();
        self.record.until.retain(|line, _| on.contains(line));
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
    let text = text.trim_start_matches('\u{feff}');
    let body = match text.split_once('\n') {
        Some((first, rest)) if first.trim_end() == TITLE => rest,
        None if text.trim_end() == TITLE => "",
        _ => text,
    };
    Ok(tidy(body))
}

/// The lines a change took off, and none it put back.
fn note_off(off: &mut BTreeMap<String, String>, step: &Step) {
    let change = step.change();
    for line in change.added {
        off.remove(&key(&line));
    }
    for line in change.removed {
        off.insert(key(&line), line);
    }
}

/// The page must stay small enough to be read again, title included.
fn fits(text: &str) -> Result<(), WenlanError> {
    if text.len() as u64 + 100 > MAX_FILE_BYTES {
        return Err(invalid(refusal::TOO_LONG_PAGE));
    }
    Ok(())
}

/// One line of the base changed, taken off, or lines put in before it.
#[derive(PartialEq)]
struct Edit {
    at: usize,
    takes_line: bool,
    lines: Vec<String>,
}

/// `None` when the two are too different to compare line by line.
fn edits(base: &str, after: &str) -> Option<Vec<Edit>> {
    let ended = |text: &str| match text {
        "" => String::new(),
        _ => format!("{text}\n"),
    };
    let changes = crate::rulesync_personal::line_changes(&ended(base), &ended(after)).ok()?;
    let mut edits = Vec::new();
    for change in changes {
        let (old, new) = (change.removed.len(), change.added.len());
        for n in 0..old {
            edits.push(Edit {
                at: change.start + n,
                takes_line: true,
                lines: change.added.get(n).cloned().into_iter().collect(),
            });
        }
        if new > old {
            edits.push(Edit {
                at: change.start + old,
                takes_line: false,
                lines: change.added[old..].to_vec(),
            });
        }
    }
    Some(edits)
}

/// `base` with what changed in `now` and in `mine`. A line changed in both
/// reads as in `mine`, and the second value says that happened. Lines put in
/// at the same place are all kept.
fn merge(base: &str, now: &str, mine: &str) -> (String, bool) {
    if now == base || now == mine {
        return (mine.to_owned(), false);
    }
    let (Some(theirs), Some(mine)) = (edits(base, now), edits(base, mine)) else {
        return (mine.to_owned(), true);
    };
    let mut clash = false;
    let mut all = Vec::new();
    for mut edit in theirs {
        let same_place = |other: &&Edit| other.at == edit.at && other.takes_line == edit.takes_line;
        if let Some(other) = mine.iter().find(same_place) {
            if edit.takes_line {
                clash |= *other != edit;
                continue;
            }
            edit.lines.retain(|line| !other.lines.contains(line));
        }
        all.push(edit);
    }
    all.extend(mine);
    all.sort_by_key(|edit| (edit.at, edit.takes_line));
    let mut all = all.into_iter().peekable();
    let mut text = String::new();
    let lines: Vec<&str> = base.lines().collect();
    for at in 0..=lines.len() {
        let mut kept = at < lines.len();
        while let Some(edit) = all.next_if(|edit| edit.at == at) {
            kept &= !edit.takes_line;
            text.extend(edit.lines);
        }
        if kept {
            text.push_str(lines[at]);
            text.push('\n');
        }
    }
    (tidy(&text), clash)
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
