// SPDX-License-Identifier: Apache-2.0
//! The original files a page names, and whether they are still what it describes.
//!
//! A picture, video or sound counts wherever the page names it: any full path in
//! backticks, in a list, a table or a sentence. On a material card, a `> [!material]
//! Title` callout, any other file or folder counts too: elsewhere those are mostly
//! code, which changes all the time. An original stays where it is and is never
//! copied. `db/page_files.rs` keeps what each original looked like when it was
//! first seen or last said to be fine; everything else is worked out when asked.
//!
//! A look costs one `stat` per file. Content is read only when the date changed
//! and the size did not, and then at most [`SAMPLE_BLOCKS`] blocks, so a folder
//! of films costs nothing to follow. A big file edited in place, to the byte,
//! outside those blocks reads as unchanged.

use crate::db::MemoryDB;
use crate::error::WenlanError;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{ErrorKind, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;
pub use wenlan_types::page_files::media_type;
use wenlan_types::page_files::{
    is_followed_anywhere, is_full_path, names_originals, PageFile, PageFileAction, PageFileDropped,
    PageFileKind, PageFileState, PageFileUse,
};

const BLOCK: u64 = 64 * 1024;
const SAMPLE_BLOCKS: u64 = 64;
/// Files of one folder that are remembered, so a folder of frames cannot fill the
/// library. A change to a file past these is not noticed, and the card says so.
const FOLDER_ENTRIES: usize = 5_000;
/// How long one page's files may take before they read as not looked at.
const LOOK_TIMEOUT: Duration = Duration::from_secs(10);
const FIND_TIME: Duration = Duration::from_secs(5);
/// Looks that may run at once. A disk that never answers holds its place, so it
/// cannot take every worker thread.
static LOOKS: LazyLock<Arc<Semaphore>> = LazyLock::new(|| Arc::new(Semaphore::new(4)));

/// An original as one card, or the page's own text, names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedFile {
    /// The card's title, or the file's own name in the text.
    pub card: String,
    pub in_text: bool,
    pub path: String,
    /// Only a card's line drops the material for every page; the text's own
    /// words stay in `said`.
    pub dropped: Option<PageFileDropped>,
    pub said: Option<String>,
}

/// Another page that names originals, to compare another page's originals with.
#[derive(Debug, Clone)]
pub struct CardPage {
    pub id: String,
    pub title: String,
    pub content: String,
}

/// What an original looked like when it was last fine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Seen {
    File {
        len: u64,
        mtime_ns: i64,
        /// `None` when the content was not on this disk (a cloud placeholder).
        digest: Option<String>,
    },
    /// Name and size of everything directly in the folder. Files added later
    /// are not a change to what the card describes.
    Folder {
        entries: Vec<(String, u64)>,
        /// When each entry was last changed, in the same order: a file replaced
        /// by one of the same size shows only here. Empty in a row from before
        /// dates were kept, until the next look.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        dates: Vec<i64>,
    },
}

fn on_disk(path: &str) -> Option<PathBuf> {
    match path.strip_prefix("~/") {
        Some(rest) => Some(dirs::home_dir()?.join(rest)),
        None => Some(PathBuf::from(path)),
    }
}

/// Whether there is a file or a folder at a full path now.
async fn is_there(path: &str) -> bool {
    let Some(disk) = Some(path)
        .filter(|path| is_full_path(path))
        .and_then(on_disk)
    else {
        return false;
    };
    off_thread(FIND_TIME, move || disk.exists()).await == Some(true)
}

/// Whether a file can be opened and read to its end: a pipe, or a disk that does
/// not answer, cannot.
pub async fn is_plain_file(path: &Path) -> bool {
    let path = path.to_owned();
    off_thread(FIND_TIME, move || path.is_file()).await == Some(true)
}

/// A card line that says the material is not used any more: `Dropped`, then
/// maybe the card picked instead, then the reason after a colon.
#[derive(Clone)]
struct DroppedLine {
    /// What follows `Dropped for`, the reason included.
    instead: Option<String>,
    reason: String,
}

const COLONS: [char; 2] = [':', '：'];

fn dropped_line(line: &str) -> Option<DroppedLine> {
    fn after<'a>(text: &'a str, word: &str) -> Option<&'a str> {
        text.get(..word.len())
            .filter(|start| start.eq_ignore_ascii_case(word))
            .map(|_| &text[word.len()..])
    }
    let rest = ["dropped", "弃用", "棄用"]
        .iter()
        .find_map(|word| after(line.trim(), word))?;
    let instead = [" for ", "，改用", ",改用", "改用"]
        .iter()
        .find_map(|word| after(rest, word));
    let (head, reason) = rest.split_once(COLONS).unwrap_or((rest, ""));
    // "Dropped frames: none" is a line of detail like any other.
    let alone = head.trim_end_matches(['.', '。']).trim().is_empty();
    (alone || instead.is_some()).then(|| DroppedLine {
        instead: instead.map(str::to_owned),
        reason: reason.trim().to_owned(),
    })
}

/// Longest thing a page can say about a file that is passed on.
const SAID_CHARS: usize = 300;

/// What a page says came of a file, when `text` starts with it: `Picked` or
/// `Dropped`, alone, with `for ...`, or with a reason after a colon. With nothing
/// after its colon it is a label for what comes next.
fn decision(text: &str) -> Option<String> {
    const ENDS: &[char] = &['.', '。', ',', '，', ';', ' '];
    let start = text.trim_start_matches(|c: char| !c.is_alphanumeric());
    let before = &text[..text.len() - start.len()];
    let mut line = start.trim().trim_end_matches(ENDS);
    if before.contains(['(', '（']) {
        line = line.trim_end_matches([')', '）']).trim_end_matches(ENDS);
    }
    if line.ends_with(COLONS) {
        return None;
    }
    let picked = || {
        let rest = ["Picked", "选用", "選用", "选了", "選了"]
            .iter()
            .find_map(|word| {
                line.get(..word.len())
                    .filter(|start| start.eq_ignore_ascii_case(word))
                    .map(|_| &line[word.len()..])
            })?;
        let head = rest.split_once(COLONS).map_or(rest, |(head, _)| head);
        (head.trim().is_empty() || head.starts_with(" for ")).then_some(())
    };
    (dropped_line(line).is_some() || picked().is_some())
        .then(|| line.chars().take(SAID_CHARS).collect())
}

/// Where one part of a sentence ends.
const STOPS: &[char] = &['.', '。', ',', '，', ';', '；'];

/// Where the last part of a sentence starts, at the mark before it. The one in
/// "1.5x" ends nothing.
fn last_part(words: &str) -> usize {
    words
        .rmatch_indices(STOPS)
        .find(|(at, stop)| {
            !stop.is_ascii()
                || !words[at + stop.len()..].starts_with(|next: char| next.is_ascii_alphanumeric())
        })
        .map_or(0, |(at, _)| at)
}

/// Reads what the text says about the files it names: the words after a path, up
/// to the end of its list item, table row or paragraph. `a`, `b` side by side
/// share them.
#[derive(Default)]
struct Said {
    /// The files the words are about, by their place in the list.
    about: Vec<usize>,
    words: String,
    /// The line of the last path has ended.
    ended: bool,
    /// What the list items around this one are about.
    around: Vec<Vec<usize>>,
}

impl Said {
    fn line_ends(&mut self, files: &mut [NamedFile]) {
        if let Some(said) = decision(&self.words) {
            for at in &self.about {
                files[*at].said.get_or_insert_with(|| said.clone());
            }
        }
        self.words.clear();
        self.ended = true;
    }

    /// `Dropped for` waits for the name of what was picked instead.
    fn wants_a_name(&self) -> bool {
        let words = self
            .words
            .trim_start_matches(|c: char| !c.is_alphanumeric());
        !self.about.is_empty()
            && words.trim_end().ends_with(" for")
            && decision(&format!("{words} it")).is_some()
            && decision(&format!("{} it", &words[last_part(words)..])).is_some()
    }

    fn names(&mut self, at: usize, files: &mut [NamedFile]) {
        let apart = self.ended || self.words.chars().any(char::is_alphanumeric);
        // "Kept `a`, dropped `b`" or "Dropped: `b`": the last part leads to this
        // file and is not about the last one. So does the part before a bracket,
        // "The backup (`b`)", when there is one before it.
        let words = self.words.trim_end();
        let cut = if words.ends_with(char::is_alphanumeric) || words.ends_with(COLONS) {
            Some(last_part(words))
        } else {
            words
                .strip_suffix(['(', '（'])
                .map(|before| match last_part(before) {
                    0 => before.len(),
                    at => at,
                })
        };
        if let Some(cut) = cut {
            // "Kept `a`. Dropped: the copy, saved as `b`": a new sentence that
            // runs on to this file is about neither for sure.
            let new_sentence = words.trim_start().starts_with(['.', '。']);
            let runs_on = !words[cut..].starts_with(['.', '。']);
            let cut = if new_sentence && runs_on { 0 } else { cut };
            self.words.truncate(cut);
        }
        self.line_ends(files);
        if apart {
            self.about.clear();
        }
        self.about.push(at);
        self.ended = false;
    }

    fn item_starts(&mut self, files: &mut [NamedFile]) {
        self.line_ends(files);
        self.around.push(self.about.clone());
    }

    /// The items under a file's own go on about that file.
    fn item_ends(&mut self, files: &mut [NamedFile]) {
        self.line_ends(files);
        self.about = self.around.pop().unwrap_or_default();
    }

    fn block_ends(&mut self, files: &mut [NamedFile]) {
        self.line_ends(files);
        self.about.clear();
    }
}

impl DroppedLine {
    /// The card picked instead goes by the name it has on its page, which may
    /// hold a colon of its own.
    fn among(self, titles: &[String]) -> PageFileDropped {
        let text = self.instead.unwrap_or_default();
        let ends = text
            .rmatch_indices(COLONS)
            .map(|(at, colon)| (at, &text[at + colon.len()..]));
        let named = std::iter::once((text.len(), ""))
            .chain(ends)
            .find_map(|(end, reason)| {
                let wanted = text[..end]
                    .trim()
                    .trim_end_matches(['.', '。'])
                    .to_lowercase();
                let title = titles.iter().find(|title| title.to_lowercase() == wanted)?;
                Some((title.clone(), reason.trim().to_owned()))
            });
        let (picked, reason) =
            named.map_or((None, self.reason), |(title, reason)| (Some(title), reason));
        PageFileDropped {
            reason,
            picked,
            on: None,
        }
    }
}

/// The originals `content` names, each once: those of its material cards, then
/// those only its text names, both in page order.
pub fn named_files(content: &str) -> Vec<NamedFile> {
    use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd, TextMergeStream};
    if !names_originals(content) {
        return Vec::new();
    }
    let mut files: Vec<NamedFile> = Vec::new();
    let mut in_text: Vec<NamedFile> = Vec::new();
    let mut said = Said::default();
    let mut in_code = false;
    let mut quotes = 0usize;
    // The title of the card being read; empty until its first line is known.
    let mut card: Option<String> = None;
    let mut first_line = false;
    // The card's current line, its `Dropped` line, and that of every file.
    let mut line = String::new();
    let mut dropped: Option<DroppedLine> = None;
    let mut card_said: Option<String> = None;
    let mut lines: Vec<(Option<DroppedLine>, Option<String>)> = Vec::new();
    let mut titles: Vec<String> = Vec::new();
    for event in TextMergeStream::new(Parser::new_ext(content, Options::ENABLE_TABLES)) {
        if card.is_none() {
            match &event {
                Event::Start(Tag::CodeBlock(_)) => in_code = true,
                Event::End(TagEnd::CodeBlock) => in_code = false,
                Event::Text(text) if !in_code => said.words.push_str(text),
                Event::InlineHtml(tag) if tag.starts_with("<br") => said.line_ends(&mut in_text),
                Event::Start(Tag::Item) => said.item_starts(&mut in_text),
                Event::End(TagEnd::Item) => said.item_ends(&mut in_text),
                Event::End(TagEnd::Paragraph) if said.around.is_empty() => {
                    said.block_ends(&mut in_text);
                }
                Event::End(TagEnd::TableRow | TagEnd::TableHead | TagEnd::Heading(_)) => {
                    said.block_ends(&mut in_text);
                }
                Event::SoftBreak
                | Event::HardBreak
                | Event::End(TagEnd::Paragraph | TagEnd::TableCell) => {
                    said.line_ends(&mut in_text);
                }
                _ => {}
            }
        }
        match event {
            Event::Start(Tag::BlockQuote(_)) => {
                quotes += 1;
                first_line = quotes == 1;
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                quotes = quotes.saturating_sub(1);
                if quotes == 0 {
                    titles.extend(card.take().map(|title| title.trim().to_owned()));
                    lines.resize(files.len(), (dropped.take(), card_said.take()));
                }
            }
            Event::Text(text) if first_line => {
                match text
                    .get(..11)
                    .filter(|mark| mark.eq_ignore_ascii_case("[!material]"))
                {
                    Some(_) if card.is_none() => {
                        card = Some(text[11..].trim_start_matches(['+', '-']).to_owned());
                    }
                    _ => match card.as_mut() {
                        Some(title) => title.push_str(&text),
                        None => first_line = false,
                    },
                }
            }
            Event::Text(text) if card.is_some() => line.push_str(&text),
            Event::SoftBreak
            | Event::HardBreak
            | Event::End(TagEnd::Paragraph | TagEnd::Item | TagEnd::Heading(_)) => {
                first_line = false;
                dropped = dropped.or_else(|| dropped_line(&line));
                card_said = card_said.or_else(|| decision(&line));
                line.clear();
            }
            // A cell is no line of its own: "Dropped" may be a column's name.
            Event::End(TagEnd::TableCell) => line.clear(),
            Event::Code(code) => {
                if let Some(title) = &card {
                    let path = code.trim();
                    if !is_full_path(path) {
                        line.push_str(path);
                    }
                    if is_full_path(path) && !files.iter().any(|file| file.path == path) {
                        files.push(NamedFile {
                            card: title.trim().to_owned(),
                            in_text: false,
                            path: path.to_owned(),
                            dropped: None,
                            said: None,
                        });
                    }
                } else {
                    first_line = false;
                    let path = code.trim();
                    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
                    let instead = said.wants_a_name();
                    if instead || !is_followed_anywhere(path) {
                        said.words.push_str(name);
                    }
                    if is_followed_anywhere(path) {
                        if !instead {
                            said.names(in_text.len(), &mut in_text);
                        }
                        in_text.push(NamedFile {
                            card: name.to_owned(),
                            in_text: true,
                            path: path.to_owned(),
                            dropped: None,
                            said: None,
                        });
                    }
                }
            }
            _ => {}
        }
    }
    for (file, (line, words)) in files.iter_mut().zip(lines) {
        file.dropped = line.map(|line| line.among(&titles));
        file.said = words;
    }
    for file in in_text {
        match files.iter_mut().find(|named| named.path == file.path) {
            Some(named) => named.said = named.said.take().or(file.said),
            None => files.push(file),
        }
    }
    files
}

/// The names a path goes through, from the top.
fn steps(path: &str) -> Vec<String> {
    let full = on_disk(path).map_or_else(|| path.to_owned(), |disk| disk.display().to_string());
    let windows = full.as_bytes().get(1) == Some(&b':');
    full.split(|c| c == '/' || (windows && c == '\\'))
        .filter(|step| !step.is_empty())
        // Windows reads a name the same in any case.
        .map(|step| {
            if windows {
                step.to_lowercase()
            } else {
                step.to_owned()
            }
        })
        .collect()
}

/// Which of `cards` is for the file at `path`: its own, else its nearest folder's.
fn nearest<'a>(path: &[String], cards: impl IntoIterator<Item = &'a Vec<String>>) -> Option<usize> {
    cards
        .into_iter()
        .enumerate()
        .filter(|(_, card)| path.starts_with(card))
        // The first of two that name the same place.
        .min_by_key(|(_, card)| std::cmp::Reverse(card.len()))
        .map(|(at, _)| at)
}

/// Say for each of a page's originals which `others` name it too,
/// and why one of them dropped it. A card for a folder is also for its files,
/// except one that has a nearer card on the folder's page: a film that uses the
/// sound of a folder does not use the clips beside it.
pub fn compare_with_pages(files: &mut [PageFile], others: &[CardPage]) {
    let own: Vec<Vec<String>> = files.iter().map(|file| steps(&file.path)).collect();
    for page in others {
        let named: Vec<(NamedFile, Vec<String>)> = named_files(&page.content)
            .into_iter()
            .map(|file| {
                let steps = steps(&file.path);
                (file, steps)
            })
            .collect();
        let to_use = |theirs: &NamedFile| PageFileUse {
            page_id: page.id.clone(),
            title: page.title.clone(),
            card: theirs.card.clone(),
            said: theirs.said.clone(),
        };
        for (file, mine) in files.iter_mut().zip(&own) {
            // Their card for this very file, else for the nearest folder it is in.
            let over = nearest(mine, named.iter().map(|(_, steps)| steps)).map(|at| &named[at].0);
            // Else one inside this folder that no nearer card here is for.
            let inside = || {
                named
                    .iter()
                    .find(|(_, steps)| nearest(steps, &own).is_some_and(|at| own[at] == *mine))
                    .map(|(theirs, _)| theirs)
            };
            if let Some(theirs) = over.or_else(inside) {
                file.also_in.push(to_use(theirs));
            }
            if file.dropped.is_none() {
                file.dropped = over.and_then(|theirs| {
                    Some(PageFileDropped {
                        on: Some(to_use(theirs)),
                        ..theirs.dropped.clone()?
                    })
                });
            }
        }
    }
}

fn kind_of(path: &str, seen: Option<&Seen>) -> PageFileKind {
    if matches!(seen, Some(Seen::Folder { .. })) || path.ends_with(['/', '\\']) {
        return PageFileKind::Folder;
    }
    match media_type(path).and_then(|mime| mime.split('/').next()) {
        Some("image") => PageFileKind::Image,
        Some("video") => PageFileKind::Video,
        Some("audio") => PageFileKind::Audio,
        _ => PageFileKind::Other,
    }
}

/// Whether reading the file would first download it from a cloud drive.
#[cfg(target_os = "macos")]
fn is_placeholder(metadata: &std::fs::Metadata) -> bool {
    use std::os::macos::fs::MetadataExt;
    const SF_DATALESS: u32 = 0x4000_0000;
    metadata.st_flags() & SF_DATALESS != 0
}
#[cfg(windows)]
fn is_placeholder(metadata: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    // FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS | FILE_ATTRIBUTE_OFFLINE
    metadata.file_attributes() & (0x0040_0000 | 0x1000) != 0
}
#[cfg(not(any(target_os = "macos", windows)))]
fn is_placeholder(_: &std::fs::Metadata) -> bool {
    false
}

/// A small file whole; a big one by evenly spread blocks, first and last
/// included.
fn digest(path: &Path, len: u64) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    if len <= BLOCK * SAMPLE_BLOCKS {
        std::io::copy(&mut file.take(BLOCK * SAMPLE_BLOCKS), &mut hasher)?;
    } else {
        for block in 0..SAMPLE_BLOCKS {
            let at = u128::from(len - BLOCK) * u128::from(block) / u128::from(SAMPLE_BLOCKS - 1);
            file.seek(SeekFrom::Start(at as u64))?;
            std::io::copy(&mut (&mut file).take(BLOCK), &mut hasher)?;
        }
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

fn mtime_ns(metadata: &std::fs::Metadata) -> i64 {
    metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .and_then(|age| i64::try_from(age.as_nanos()).ok())
        .unwrap_or(0)
}

fn see(path: &Path, metadata: &std::fs::Metadata) -> std::io::Result<Seen> {
    if metadata.is_dir() {
        let mut found = Vec::new();
        for entry in std::fs::read_dir(path)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            // Follows a link, like the file the person sees in the folder.
            // A folder's own date changes with what is in it, which is not followed.
            let (len, date) = std::fs::metadata(entry.path())
                .ok()
                .filter(std::fs::Metadata::is_file)
                .map_or((0, 0), |file| (file.len(), mtime_ns(&file)));
            found.push(((name, len), date));
        }
        found.sort();
        let (entries, dates) = found.into_iter().unzip();
        return Ok(Seen::Folder { entries, dates });
    }
    if !metadata.is_file() {
        return Err(std::io::Error::from(ErrorKind::Unsupported));
    }
    let len = metadata.len();
    Ok(Seen::File {
        len,
        mtime_ns: mtime_ns(metadata),
        digest: if is_placeholder(metadata) {
            None
        } else {
            Some(digest(path, len)?)
        },
    })
}

impl Seen {
    /// What is kept: the first files of a very big folder. They are compared with
    /// all that is there, so files added later do not push one out of sight.
    fn without_excess(mut self) -> Self {
        if let Self::Folder { entries, dates } = &mut self {
            entries.truncate(FOLDER_ENTRIES);
            dates.truncate(FOLDER_ENTRIES);
        }
        self
    }
}

struct Look {
    state: PageFileState,
    changed_files: Vec<String>,
    new_files: Vec<String>,
    /// How many files of a very big folder are past those that are followed.
    not_checked: usize,
    /// What to remember instead of what was remembered.
    remember: Option<Seen>,
}

impl Look {
    fn just(state: PageFileState) -> Self {
        Self {
            state,
            changed_files: Vec::new(),
            new_files: Vec::new(),
            not_checked: 0,
            remember: None,
        }
    }
}

fn look(path: &str, before: Option<&Seen>) -> Look {
    let Some(disk) = on_disk(path) else {
        return Look::just(PageFileState::Unreadable);
    };
    let metadata = match std::fs::metadata(&disk) {
        Ok(metadata) => metadata,
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            return Look::just(if before.is_some() {
                PageFileState::Missing
            } else {
                PageFileState::NotHere
            });
        }
        Err(_) => return Look::just(PageFileState::Unreadable),
    };
    if let Some(Seen::File {
        len, mtime_ns: at, ..
    }) = before
    {
        if metadata.is_file() && metadata.len() == *len && mtime_ns(&metadata) == *at {
            return Look::just(PageFileState::Ok);
        }
        if metadata.is_file() && metadata.len() != *len {
            return Look::just(PageFileState::Changed);
        }
    }
    let Ok(now) = see(&disk, &metadata) else {
        return Look::just(PageFileState::Unreadable);
    };
    match (before, &now) {
        (None, _) => Look {
            not_checked: match &now {
                Seen::Folder { entries, .. } => entries.len().saturating_sub(FOLDER_ENTRIES),
                Seen::File { .. } => 0,
            },
            remember: Some(now.without_excess()),
            ..Look::just(PageFileState::Ok)
        },
        (
            Some(Seen::File {
                digest: Some(then), ..
            }),
            Seen::File {
                digest: Some(is), ..
            },
        ) if then == is => {
            // Only its date changed (it was copied or opened and saved as is).
            Look {
                remember: Some(now),
                ..Look::just(PageFileState::Ok)
            }
        }
        (
            Some(Seen::Folder {
                entries: then,
                dates: then_dates,
            }),
            Seen::Folder {
                entries: is,
                dates: is_dates,
            },
        ) => {
            let is_now: HashMap<&(String, u64), i64> =
                is.iter().zip(is_dates.iter().copied()).collect();
            let known: HashSet<&String> = then.iter().map(|(name, _)| name).collect();
            // Of a very big folder only the first files were remembered.
            let new_files = if then.len() < FOLDER_ENTRIES {
                is.iter()
                    .map(|(name, _)| name)
                    .filter(|name| !known.contains(name))
                    .cloned()
                    .collect()
            } else {
                Vec::new()
            };
            let changed: Vec<String> = then
                .iter()
                .enumerate()
                .filter(|(at, entry)| match is_now.get(entry) {
                    Some(date) => then_dates.get(*at).is_some_and(|then| then != date),
                    None => true,
                })
                .map(|(_, (name, _))| name.clone())
                .collect();
            let not_checked = if is.len() <= FOLDER_ENTRIES {
                0
            } else {
                is.iter().filter(|(name, _)| !known.contains(name)).count()
            };
            let dates_missing = then_dates.is_empty() && !then.is_empty();
            Look {
                remember: (changed.is_empty() && dates_missing).then(|| Seen::Folder {
                    entries: then.clone(),
                    dates: then.iter().map(|entry| is_now[entry]).collect(),
                }),
                state: if changed.is_empty() {
                    PageFileState::Ok
                } else {
                    PageFileState::Changed
                },
                changed_files: changed,
                new_files,
                not_checked,
            }
        }
        _ => Look::just(PageFileState::Changed),
    }
}

/// Run file work off the async threads; `None` when the disk does not answer
/// in time.
async fn off_thread<T: Send + 'static>(
    limit: Duration,
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    tokio::time::timeout(limit, async {
        let place = LOOKS.clone().acquire_owned().await.ok()?;
        tokio::task::spawn_blocking(move || {
            let done = work();
            drop(place);
            done
        })
        .await
        .ok()
    })
    .await
    .ok()
    .flatten()
}

/// Look at every original the page names. A file seen for the first time is
/// remembered as it is now. One only the text names that was never seen is left
/// out: the page may speak of another computer, and nobody made a card for it.
pub async fn look_at_page_files(
    db: &MemoryDB,
    page_id: &str,
    content: &str,
) -> Result<Vec<PageFile>, WenlanError> {
    let named = named_files(content);
    if named.is_empty() {
        return Ok(Vec::new());
    }
    let known = db.page_file_rows(page_id).await?;
    let asked: Vec<(String, Option<Seen>, bool)> = named
        .iter()
        .map(|file| match known.get(&file.path) {
            Some(row) => (file.path.clone(), row.seen.clone(), row.stopped),
            None => (file.path.clone(), None, false),
        })
        .collect();
    // Files looked at in time count, so a slow disk gets further each time.
    let done: Arc<Mutex<Vec<Look>>> = Arc::default();
    {
        let (asked, done) = (asked.clone(), done.clone());
        let until = Instant::now() + LOOK_TIMEOUT;
        off_thread(LOOK_TIMEOUT, move || {
            for (path, seen, stopped) in &asked {
                if Instant::now() >= until {
                    break;
                }
                let found = if *stopped {
                    Look::just(PageFileState::Stopped)
                } else {
                    look(path, seen.as_ref())
                };
                done.lock().unwrap_or_else(|e| e.into_inner()).push(found);
            }
        })
        .await;
    }
    let mut looks = std::mem::take(&mut *done.lock().unwrap_or_else(|e| e.into_inner()));
    for (_, _, stopped) in asked.iter().skip(looks.len()) {
        looks.push(Look::just(if *stopped {
            PageFileState::Stopped
        } else {
            PageFileState::Unreadable
        }));
    }
    let places: HashSet<Vec<String>> = named.iter().map(|file| steps(&file.path)).collect();
    let mut files = Vec::with_capacity(named.len());
    for ((file, (_, seen, _)), look) in named.into_iter().zip(asked).zip(looks) {
        let kind = kind_of(&file.path, look.remember.as_ref().or(seen.as_ref()));
        if let Some(now) = &look.remember {
            db.remember_page_file(page_id, &file.path, seen.as_ref(), now)
                .await?;
        }
        let never_seen = seen.is_none()
            && matches!(
                look.state,
                PageFileState::NotHere | PageFileState::Unreadable
            );
        if file.in_text && never_seen {
            continue;
        }
        let new_files = look
            .new_files
            .into_iter()
            .filter(|name| !places.contains(&steps(&format!("{}/{name}", file.path))))
            .collect();
        files.push(PageFile {
            card: file.card,
            path: file.path,
            kind,
            state: look.state,
            new_files,
            changed_files: look.changed_files,
            also_in: Vec::new(),
            dropped: file.dropped,
            said: file.said,
            not_checked: look.not_checked,
        });
    }
    Ok(files)
}

fn not_named() -> WenlanError {
    WenlanError::NotFound("this page does not name that file".into())
}

/// Say the card holds for the file as it is now, or stop following it.
pub async fn settle_page_file(
    db: &MemoryDB,
    page_id: &str,
    content: &str,
    path: &str,
    action: PageFileAction,
) -> Result<PageFile, WenlanError> {
    let file = named_files(content)
        .into_iter()
        .find(|file| file.path == path)
        .ok_or_else(not_named)?;
    let answer = |kind, state| PageFile {
        card: file.card.clone(),
        path: file.path.clone(),
        kind,
        state,
        changed_files: Vec::new(),
        new_files: Vec::new(),
        also_in: Vec::new(),
        dropped: file.dropped.clone(),
        said: file.said.clone(),
        not_checked: 0,
    };
    if action == PageFileAction::Stop {
        db.stop_page_file(page_id, path).await?;
        return Ok(answer(kind_of(path, None), PageFileState::Stopped));
    }
    // What came into a folder is accepted with it, so the answer names it.
    let rows = db.page_file_rows(page_id).await?;
    let seen = rows.get(path).and_then(|row| row.seen.as_ref());
    let new_files = if matches!(seen, Some(Seen::Folder { .. })) {
        let files = look_at_page_files(db, page_id, content).await?;
        let mine = files.into_iter().find(|file| file.path == path);
        mine.map(|file| file.new_files).unwrap_or_default()
    } else {
        Vec::new()
    };
    let asked = path.to_owned();
    let look = off_thread(LOOK_TIMEOUT, move || look(&asked, None)).await;
    let not_checked = look.as_ref().map_or(0, |look| look.not_checked);
    match look.and_then(|look| look.remember) {
        Some(now) => {
            db.settle_page_file_as(page_id, path, &now).await?;
            Ok(PageFile {
                new_files,
                not_checked,
                ..answer(kind_of(path, Some(&now)), PageFileState::Ok)
            })
        }
        // A stopped file that is still gone is followed again, and says it is gone.
        None if db.follow_page_file(page_id, path).await? => {
            look_at_page_files(db, page_id, content)
                .await?
                .into_iter()
                .find(|file| file.path == path)
                .ok_or_else(not_named)
        }
        None => Err(WenlanError::Conflict(
            "the file cannot be found or read now, so there is nothing to follow".into(),
        )),
    }
}

/// Whether what is at `path` is the original that was `seen`.
fn is_same(path: &Path, metadata: &std::fs::Metadata, seen: &Seen) -> bool {
    match seen {
        Seen::File {
            len,
            digest: Some(then),
            ..
        } => {
            metadata.is_file()
                && metadata.len() == *len
                && !is_placeholder(metadata)
                && digest(path, *len).is_ok_and(|now| now == *then)
        }
        Seen::File { .. } => false,
        Seen::Folder { entries, .. } => {
            metadata.is_dir()
                && !entries.is_empty()
                && matches!(see(path, metadata), Ok(Seen::Folder { entries: now, .. })
                    if entries.iter().all(|entry| now.binary_search(entry).is_ok()))
        }
    }
}

/// Look for a moved or renamed original: in the nearest folder that is still
/// there, then one folder up at a time, never the whole home folder or disk.
fn find_near(path: &Path, seen: &Seen, home: Option<&Path>, until: Instant) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut visited: HashSet<PathBuf> = HashSet::new();
    let mut root = path.parent();
    while let Some(folder) = root {
        let too_wide = folder.components().count() < 3
            || home.is_some_and(|home| home == folder || home.starts_with(folder));
        if too_wide {
            break;
        }
        let mut queue = VecDeque::from([folder.to_path_buf()]);
        while let Some(next) = queue.pop_front() {
            if Instant::now() > until {
                return found;
            }
            if !visited.insert(next.clone()) {
                continue;
            }
            for entry in std::fs::read_dir(&next).into_iter().flatten().flatten() {
                let here = entry.path();
                // The entry itself, not where a link leads: no loops.
                let Ok(metadata) = entry.metadata() else {
                    continue;
                };
                if is_same(&here, &metadata, seen) {
                    found.push(here.clone());
                }
                if metadata.is_dir()
                    && !matches!(entry.file_name().to_str(), Some(".git" | "node_modules"))
                {
                    queue.push_back(here);
                }
            }
        }
        if !found.is_empty() {
            break;
        }
        root = folder.parent();
    }
    // The same name first.
    found.sort_by_key(|here| here.file_name() != path.file_name());
    found
}

/// Where a missing original is now, best match first. With `at`, whether it is
/// there: that place, or nothing.
pub async fn find_page_file(
    db: &MemoryDB,
    page_id: &str,
    content: &str,
    path: &str,
    at: Option<&str>,
) -> Result<Vec<String>, WenlanError> {
    if !named_files(content).iter().any(|file| file.path == path) {
        return Err(not_named());
    }
    if let Some(at) = at {
        return Ok(if is_there(at).await {
            vec![at.to_owned()]
        } else {
            Vec::new()
        });
    }
    let seen = db
        .page_file_rows(page_id)
        .await?
        .remove(path)
        .and_then(|row| row.seen);
    let (Some(seen), Some(disk)) = (seen, on_disk(path)) else {
        return Ok(Vec::new());
    };
    let folder = path.ends_with(['/', '\\']);
    let found = off_thread(FIND_TIME * 2, move || {
        let home = dirs::home_dir();
        find_near(&disk, &seen, home.as_deref(), Instant::now() + FIND_TIME)
    })
    .await
    .unwrap_or_default();
    Ok(found
        .into_iter()
        .map(|here| {
            let mut text = here.to_string_lossy().into_owned();
            if folder {
                text.push(std::path::MAIN_SEPARATOR);
            }
            text
        })
        .collect())
}

/// The file on disk behind an original `content` names, with its MIME type,
/// when a browser can show it. `name` picks one file of a folder.
pub fn showable(content: &str, path: &str, name: Option<&str>) -> Option<(PathBuf, &'static str)> {
    named_files(content).iter().find(|file| file.path == path)?;
    shown_file(path, name)
}

/// [`showable`] for a path already known to be on the page.
pub fn shown_file(path: &str, name: Option<&str>) -> Option<(PathBuf, &'static str)> {
    let mut disk = on_disk(path)?;
    if let Some(name) = name {
        if name.is_empty() || name.contains(['/', '\\', ':']) || name == ".." || name == "." {
            return None;
        }
        disk.push(name);
    }
    let mime = media_type(disk.to_str()?)?;
    Some((disk, mime))
}

#[cfg(test)]
#[path = "page_files_test.rs"]
mod tests;

// Here, not with the other tests: CI checks this file on every system.
#[cfg(all(test, unix))]
mod unreadable_tests {
    use super::{tests::states, PageFileState};

    #[tokio::test]
    async fn a_file_only_the_text_names_that_never_could_be_read_is_left_out() {
        let (db, _tmp) = crate::db::tests::test_db().await;
        let dir = tempfile::tempdir().unwrap();
        // A link to itself: there, and never readable, for any user.
        let file = dir.path().join("loop.mp4");
        std::os::unix::fs::symlink(&file, &file).unwrap();
        let path = file.display();
        assert!(states(&db, &format!("See `{path}`.")).await.is_empty());
        let card = format!("> [!material] Loop\n> `{path}`");
        assert_eq!(states(&db, &card).await[0].0, PageFileState::Unreadable);
    }
}
