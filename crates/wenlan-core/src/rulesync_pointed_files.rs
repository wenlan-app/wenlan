// SPDX-License-Identifier: Apache-2.0
//! Bring in a rule line that points to a Markdown file as a read-when-needed
//! item (UX-SKILL-28/29), instead of copying the pointer as dead text.
//!
//! A pointing sentence reads "<when>: read <path>", for example
//! "Before opening a pull request: read `rules/pr-proof.md`", or the same
//! with a comma after a "when" word ("Before a merge, read …"); one line can
//! hold several. It sits beside
//! the `@path` imports that UX-SKILL-22 already names, scanned with the same
//! fence-aware line reader and resolved with the same import path rules and
//! the same capability-confined home reader. Only depth 1 is followed: the
//! pointed file's own pointers stay as text.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::path::{Component, Path, PathBuf};

use wenlan_types::rulesync::RulesSetupCode as Code;

use super::{import_path, AdoptionSkip, Home};
use crate::rulesync_personal::credentials::credential_line_numbers;
use crate::rulesync_personal::{
    check_read_when_needed_name, read_when_needed_path, ReadWhenNeeded, READ_WHEN_NEEDED_BODY_MAX,
};
use crate::rulesync_personal_files::LOCATIONS;

/// The longest "when" sentence a read-when-needed item takes.
const WHEN_MAX: usize = 200;

/// Where the lines of one rules text came from: the file it was read from,
/// then the files it imported, so a relative pointer resolves against the
/// folder of the file that holds it.
pub(super) struct Origin<'t> {
    pub own: Option<(&'t Path, &'t str)>,
    pub imported: Vec<(&'t Path, &'t str)>,
}

impl Origin<'_> {
    /// The one file that holds `line`, or None when that is not known.
    fn file_of(&self, line: &str) -> Option<&Path> {
        let holds = |text: &str| {
            text.lines()
                .any(|own| own.strip_suffix('\r').unwrap_or(own) == line)
        };
        if let Some((path, _)) = self.own.filter(|(_, text)| holds(text)) {
            return Some(path);
        }
        let mut holders = self
            .imported
            .iter()
            .filter(|(_, text)| holds(text))
            .map(|(path, _)| *path);
        let first = holders.next()?;
        holders.next().is_none().then_some(first)
    }
}

pub(super) struct PointedFiles<'a> {
    home: &'a Home,
    /// Folders of the tool rule files and the shared source.
    folders: BTreeSet<String>,
    /// Rule files Wenlan already reads, and the command and subagent folders
    /// Bring in already adopts: never a pointer.
    brought_in: BTreeSet<String>,
    /// Skill folders: refused.
    skill_folders: BTreeSet<String>,
    pub items: BTreeMap<String, ReadWhenNeeded>,
    /// Followed path's [`key`], with its item name and the "when" it was
    /// followed with.
    followed: BTreeMap<String, (String, String)>,
    pub skipped: BTreeMap<PathBuf, AdoptionSkip>,
    /// The [`key`] of each skipped path: on macOS and Windows `PR.md` and
    /// `pr.md` are one file and get one row.
    skipped_keys: BTreeSet<String>,
}

enum Outcome {
    /// Not a pointer to a file Wenlan could follow: the line is ordinary text.
    Text,
    /// Brought in as an item, so the line is dropped.
    Followed,
    /// Refused with a reason; the line stays.
    Refused,
}

/// Why a pointed file is not brought in. The code names the reason for the
/// app; the sentence is the terminal's.
struct Refusal(Code, &'static str);

impl Refusal {
    fn skip(&self) -> AdoptionSkip {
        AdoptionSkip::new(
            self.0,
            format!("{}, so the line pointing to it stays as written", self.1),
        )
    }
}

const MISSING: Refusal = Refusal(Code::PointedFileMissing, "the pointed file is missing");
const UNREADABLE: Refusal = Refusal(
    Code::PointedFileUnreadable,
    "the pointed file cannot be read safely",
);
const NOT_A_FILE: Refusal = Refusal(Code::PointedFileNotFile, "the pointed path is a folder");
const NOT_TEXT: Refusal = Refusal(
    Code::PointedFileNotText,
    "the pointed file is not plain text",
);
const LINK: Refusal = Refusal(
    Code::PointedFileLink,
    "the pointed file is a link or sits in a linked folder",
);
const TOO_LARGE: Refusal = Refusal(
    Code::PointedFileTooLarge,
    "the pointed file is larger than 64 KiB",
);
const EMPTY: Refusal = Refusal(Code::PointedFileEmpty, "the pointed file is empty");
const KEY: Refusal = Refusal(
    Code::PointedFileKey,
    "the pointed file holds text that looks like a key",
);
const HIDDEN: Refusal = Refusal(
    Code::PointedFileHidden,
    "the pointed file is in a hidden folder",
);
const SKILL: Refusal = Refusal(
    Code::PointedFileSkill,
    "the pointed file belongs to a skill",
);
const UNSUPPORTED: Refusal = Refusal(
    Code::PointedFilePathUnsupported,
    "Wenlan can't follow this path",
);
const NAME_UNUSABLE: Refusal = Refusal(
    Code::PointedFileNameUnusable,
    "Wenlan can't make a rule name from the pointed file's name",
);
const NAME_TAKEN: Refusal = Refusal(
    Code::PointedFileNameTaken,
    "another pointed file has the same name",
);
const EXISTS: Refusal = Refusal(
    Code::PointedFileExists,
    "a file is already where Wenlan would put this one",
);
const WHEN_CONTROL: Refusal = Refusal(
    Code::PointedFileWhenControl,
    "the text saying when to read it holds a tab or another control character",
);
const WHEN_TOO_LONG: Refusal = Refusal(
    Code::PointedFileWhenTooLong,
    "the text saying when to read it is longer than 200 characters",
);

/// A home-relative path in one spelling for comparison, `/` between parts.
/// macOS and Windows homes ignore case, so there it is lower case too.
fn key(path: &Path) -> String {
    let joined = path
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/");
    if cfg!(any(target_os = "macos", windows)) {
        joined.to_lowercase()
    } else {
        joined
    }
}

fn within(path: &str, folder: &str) -> bool {
    path.strip_prefix(folder)
        .is_some_and(|rest| rest.starts_with('/') && rest.len() > 1)
}

impl<'a> PointedFiles<'a> {
    pub(super) fn new(
        home: &'a Home,
        folders: impl IntoIterator<Item = PathBuf>,
        rule_files: impl IntoIterator<Item = PathBuf>,
        skill_folders: impl IntoIterator<Item = PathBuf>,
    ) -> Self {
        let keys = |paths: &mut dyn Iterator<Item = PathBuf>| {
            paths
                .map(|path| key(&path))
                .filter(|path| !path.is_empty())
                .collect::<BTreeSet<_>>()
        };
        let personal = LOCATIONS
            .iter()
            .map(|location| PathBuf::from(location.directory));
        Self {
            home,
            folders: keys(&mut folders.into_iter()),
            brought_in: keys(&mut rule_files.into_iter().chain(personal)),
            skill_folders: keys(&mut skill_folders.into_iter()),
            items: BTreeMap::new(),
            followed: BTreeMap::new(),
            skipped: BTreeMap::new(),
            skipped_keys: BTreeSet::new(),
        }
    }

    /// `tool` is None for the shared rules. Returns the text without the
    /// lines that were followed.
    pub(super) fn follow(&mut self, origin: &Origin, text: &str, tool: Option<&str>) -> String {
        let mut kept = String::with_capacity(text.len());
        let mut copied_to = 0;
        for (range, line) in crate::skill_grow::lines_outside_code_fences(text) {
            let found: Vec<_> = pointers(line)
                .into_iter()
                .filter(|pointer| pointer.ends_sentence)
                .collect();
            if found.is_empty() {
                continue;
            }
            // A relative pointer in text whose file is not known stays text.
            let Some(source) = origin.file_of(line) else {
                continue;
            };
            // Each followed sentence leaves the line; any other sentence on
            // it stays where the person wrote it.
            let mut rest = String::with_capacity(line.len());
            let mut rest_from = 0;
            for pointer in found {
                if !matches!(
                    self.take(source, pointer.when, pointer.target, tool),
                    Outcome::Followed
                ) {
                    continue;
                }
                rest.push_str(&line[rest_from..pointer.sentence.start]);
                rest_from = pointer.sentence.end;
            }
            if rest_from == 0 {
                continue;
            }
            rest.push_str(&line[rest_from..]);
            kept.push_str(&text[copied_to..range.start]);
            if rest[list_item_start(&rest)..].trim().is_empty() {
                let after = &text[range.end..];
                copied_to = range.end
                    + if after.starts_with("\r\n") {
                        2
                    } else {
                        usize::from(after.starts_with('\n'))
                    };
            } else {
                kept.push_str(rest.trim_end());
                copied_to = range.end;
            }
        }
        kept.push_str(&text[copied_to..]);
        kept
    }

    fn take(&mut self, source: &Path, when: &str, target: &str, tool: Option<&str>) -> Outcome {
        let path = match self.resolve(source, target) {
            Resolved::Text => return Outcome::Text,
            Resolved::Refused(path, refusal) => return self.refuse(path, &refusal),
            Resolved::Path(path) => path,
        };
        if let Some((name, followed_when)) = self.followed.get(&key(&path)) {
            // Another "when" for a file already brought in stays a valid line.
            if followed_when != when {
                return Outcome::Text;
            }
            let item = self.items.get_mut(name).expect("followed item");
            match tool {
                Some(tool) if !item.only.is_empty() => {
                    item.only.insert(tool.to_owned());
                }
                _ => item.only.clear(),
            }
            return Outcome::Followed;
        }
        if self.skipped_keys.contains(&key(&path)) {
            return Outcome::Refused;
        }
        // A bare file name that is not next to the rules file most likely
        // names a project file ("Tip: read CONTRIBUTING.md"): plain text.
        if !target.contains(['/', '\\']) && matches!(self.home.resolve(&path), Ok(None)) {
            return Outcome::Text;
        }
        match self.load(&path, when) {
            Ok((name, mut item)) => {
                item.only = tool.map(str::to_owned).into_iter().collect();
                self.followed
                    .insert(key(&path), (name.clone(), when.to_owned()));
                self.items.insert(name, item);
                Outcome::Followed
            }
            Err(refusal) => self.refuse(path, &refusal),
        }
    }

    /// Rows are keyed by the home-relative path the pointer resolved to.
    fn refuse(&mut self, path: PathBuf, refusal: &Refusal) -> Outcome {
        if self.skipped_keys.insert(key(&path)) {
            self.skipped.insert(path, refusal.skip());
        }
        Outcome::Refused
    }

    fn resolve(&self, source: &Path, target: &str) -> Resolved {
        let named = Path::new(target);
        let joined = if named.is_absolute() {
            match self.home.relative_target(named) {
                Ok(path) => path.to_path_buf(),
                Err(_) => return Resolved::Text,
            }
        } else {
            import_path(source, target)
        };
        let mut path = PathBuf::new();
        for part in joined.components() {
            match part {
                Component::Normal(part) => path.push(part),
                Component::CurDir => {}
                Component::ParentDir if path.pop() => {}
                _ => return Resolved::Text,
            }
        }
        let spelled = key(&path);
        let Some(folder) = self.folders.iter().find(|folder| within(&spelled, folder)) else {
            return Resolved::Text;
        };
        if self.brought_in.contains(&spelled)
            || self
                .brought_in
                .iter()
                .any(|brought| within(&spelled, brought))
        {
            return Resolved::Text;
        }
        let parts: Vec<_> = spelled[folder.len() + 1..].split('/').collect();
        // A dot folder or dotfile (a Git checkout, tool state) is never
        // followed. A `~` in a part can be a Windows short name (HIDDEN~1).
        if parts.iter().any(|part| part.starts_with('.')) {
            return Resolved::Refused(path, HIDDEN);
        }
        if parts.iter().any(|part| part.contains('~')) {
            return Resolved::Refused(path, UNSUPPORTED);
        }
        if self
            .skill_folders
            .iter()
            .any(|skills| within(&spelled, skills))
        {
            return Resolved::Refused(path, SKILL);
        }
        Resolved::Path(path)
    }

    fn load(&self, path: &Path, when: &str) -> Result<(String, ReadWhenNeeded), Refusal> {
        let node = match self.home.resolve(path) {
            Ok(Some(node)) => node,
            Ok(None) => return Err(MISSING),
            Err(_) => return Err(UNREADABLE),
        };
        if node.symlink_hops != 0 {
            return Err(LINK);
        }
        if node.metadata.is_dir() {
            return Err(NOT_A_FILE);
        }
        if !node.metadata.is_file() {
            return Err(UNREADABLE);
        }
        let limit = READ_WHEN_NEEDED_BODY_MAX as u64;
        if node.metadata.len() > limit {
            return Err(TOO_LARGE);
        }
        let bytes = self
            .home
            .bytes(&node, limit, "the read-when-needed size limit")
            .map_err(|_| UNREADABLE)?;
        let text = String::from_utf8(bytes).map_err(|_| NOT_TEXT)?;
        if text.contains('\0') {
            return Err(NOT_TEXT);
        }
        if !credential_line_numbers(&text).is_empty() {
            // Like a rule file with a key: the text itself is never shown.
            return Err(KEY);
        }
        let body = self.scrub(&text);
        let body = body.replace("\r\n", "\n");
        let body = body.trim_start_matches('\n').trim_end();
        if body.is_empty() {
            return Err(EMPTY);
        }
        let body = format!("{body}\n");
        if body.len() > READ_WHEN_NEEDED_BODY_MAX {
            return Err(TOO_LARGE);
        }
        let when = self.scrub(when);
        if when.chars().any(char::is_control) {
            return Err(WHEN_CONTROL);
        }
        if when.chars().count() > WHEN_MAX {
            return Err(WHEN_TOO_LONG);
        }
        let name = item_name(path).ok_or(NAME_UNUSABLE)?;
        if self.items.contains_key(&name) {
            return Err(NAME_TAKEN);
        }
        if !matches!(
            self.home.dir.symlink_metadata(read_when_needed_path(&name)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound
        ) {
            return Err(EXISTS);
        }
        let item = ReadWhenNeeded::parse_document(&format!("When: {when}\n\n{body}"))
            .map_err(|_| UNREADABLE)?;
        Ok((name, item))
    }

    /// Every home path form, with this home's own path whatever it is called.
    fn scrub(&self, text: &str) -> String {
        let homes: Vec<&str> = [&self.home.canonical, &self.home.supplied]
            .into_iter()
            .filter_map(|home| home.to_str())
            .collect();
        scrub_paths(text, &homes)
    }
}

enum Resolved {
    Text,
    Refused(PathBuf, Refusal),
    Path(PathBuf),
}

/// One pointer sentence in a rule line.
struct Pointer<'l> {
    /// The bytes of the line the sentence takes, with the spaces after it.
    sentence: Range<usize>,
    when: &'l str,
    target: &'l str,
    /// No other clause or path follows the path in its sentence. Only such a
    /// pointer is followed; the others stay text but can still lead nowhere.
    ends_sentence: bool,
}

/// Words a "when" before a comma starts with: "Before a merge, read
/// `rules/merge.md`." Any other sentence with a comma before "read" is
/// ordinary text ("The guide says, read …").
const COMMA_WHEN_WORDS: [&str; 11] = [
    "before", "after", "when", "whenever", "while", "during", "if", "once", "for", "to", "on",
];

/// Where the words of a line start, after its indent and list marker.
fn list_item_start(line: &str) -> usize {
    let body = line.trim_start();
    let numbered = body
        .trim_start_matches(|c: char| c.is_ascii_digit())
        .strip_prefix(['.', ')'])
        .filter(|rest| body.starts_with(|c: char| c.is_ascii_digit()) && rest.starts_with(' '));
    let item = ["- ", "* ", "+ "]
        .iter()
        .find_map(|marker| body.strip_prefix(marker))
        .or(numbered)
        .unwrap_or(body)
        .trim_start();
    line.len() - item.len()
}

/// The sentences of a line from `start`, each with the spaces after it. A
/// sentence ends at `.`, `!` or `?` outside backticks, followed by a space
/// and a capital letter, so a path ("rules/a.md") does not end one, and
/// not after an abbreviation ("e.g. Vercel").
pub(crate) fn sentences(line: &str, start: usize) -> Vec<Range<usize>> {
    let mut spans = Vec::new();
    let mut begin = start;
    let mut code = false;
    for (at, character) in line[start..].char_indices() {
        let at = start + at;
        if character == '`' {
            code = !code;
        }
        if code || !matches!(character, '.' | '!' | '?') {
            continue;
        }
        let after = &line[at + 1..];
        let next = after.trim_start();
        if next.len() == after.len()
            || !next.starts_with(char::is_uppercase)
            || (character == '.' && abbreviation(&line[begin..at]))
        {
            continue;
        }
        let end = line.len() - next.len();
        spans.push(begin..end);
        begin = end;
    }
    if begin < line.len() {
        spans.push(begin..line.len());
    }
    spans
}

/// Whether the last word of `text` is an abbreviation when a period follows
/// it: "e.g", "i.e", a single letter, or a common short form.
fn abbreviation(text: &str) -> bool {
    let word = text
        .rsplit(char::is_whitespace)
        .next()
        .unwrap_or_default()
        .trim_start_matches(|c: char| !c.is_alphanumeric());
    if !word.chars().all(|c| c.is_alphabetic() || c == '.')
        || word.to_ascii_lowercase().ends_with(".md")
    {
        return false;
    }
    let single_letter = word.chars().count() == 1;
    word.contains('.')
        || single_letter
        || [
            "etc", "vs", "cf", "mr", "mrs", "ms", "dr", "st", "no", "approx", "incl", "fig",
        ]
        .iter()
        .any(|short| word.eq_ignore_ascii_case(short))
}

/// Every pointer sentence in a rule line, optionally a list item: "<when>:
/// read <path>" or "<when>: see <path>", or the same with a comma when the
/// "when" starts with one of [`COMMA_WHEN_WORDS`]; the path bare, in
/// backticks or as a Markdown link, and words after it in its sentence that
/// only qualify it ("first"); with another clause or path after it the
/// pointer is not [`Pointer::ends_sentence`]. An `@path` is a Claude import and a URL is a link; neither is a pointer.
fn pointers(line: &str) -> Vec<Pointer<'_>> {
    sentences(line, list_item_start(line))
        .into_iter()
        .filter_map(|sentence| {
            let (when, (target, ends_sentence)) =
                pointer_sentence(line[sentence.clone()].trim_end())?;
            Some(Pointer {
                sentence,
                when,
                target,
                ends_sentence,
            })
        })
        .collect()
}

fn pointer_sentence(sentence: &str) -> Option<(&str, (&str, bool))> {
    let after = |separator: char| {
        sentence.match_indices(separator).find_map(|(at, _)| {
            let when = sentence[..at].trim();
            let target = verb_target(sentence[at + 1..].trim_start())?;
            (!when.is_empty()).then_some((when, target))
        })
    };
    after(':').or_else(|| {
        let first = sentence.split_whitespace().next()?;
        COMMA_WHEN_WORDS
            .iter()
            .any(|word| first.eq_ignore_ascii_case(word))
            .then(|| after(','))
            .flatten()
    })
}

/// The Markdown path right after "read " or "see " at the start of `rest`,
/// and whether nothing but words qualifying it follow it.
fn verb_target(rest: &str) -> Option<(&str, bool)> {
    let rest = ["read ", "see "].iter().find_map(|verb| {
        rest.get(..verb.len())
            .filter(|start| start.eq_ignore_ascii_case(verb))
            .map(|_| rest[verb.len()..].trim_start())
    })?;
    let (target, tail) = if let Some(link) = rest.strip_prefix('[') {
        let (_, after) = link.split_once("](")?;
        after.split_once(')')?
    } else if let Some(code) = rest.strip_prefix('`') {
        code.split_once('`')?
    } else {
        let word = rest.split_whitespace().next()?;
        let target = word.trim_end_matches(['.', ',', ';', ':', '!', '?']);
        (target, &rest[target.len()..])
    };
    // Words after the path may only qualify it ("first", "and follow it"):
    // another clause or another path there would be lost with the line.
    let tail = tail
        .trim()
        .trim_end_matches(['.', ',', ';', ':', '!', '?'])
        .trim();
    let ends_sentence = !tail.contains([',', ';', ':', '`', '(', '['])
        && !tail.to_ascii_lowercase().contains(".md");
    let markdown = Path::new(target)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("md"));
    (markdown
        && !target.starts_with('@')
        && !target.contains("://")
        && !target.contains(char::is_whitespace))
    .then_some((target, ends_sentence))
}

/// A pointer in saved rules that leads nowhere for some tools: Bring in
/// before pointed files were followed left such lines as text, and a
/// relative path stops resolving once the line reaches another tool's folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeadPointer {
    /// The path as the line writes it.
    pub target: String,
    /// The name a read-when-needed item for this file would have.
    pub name: Option<String>,
    /// The tools whose rule file the path does not resolve from.
    pub tools: BTreeSet<String>,
}

/// Every pointer in `texts` whose file is not there for a tool the text
/// reaches. Each text comes with the tools it reaches and the home-relative
/// folder of each tool's rule file, which a relative path starts at.
pub fn dead_pointers<'t>(
    home: &Path,
    texts: impl IntoIterator<Item = (&'t str, Vec<(&'t str, &'t Path)>)>,
) -> Vec<DeadPointer> {
    let mut dead: BTreeMap<String, DeadPointer> = BTreeMap::new();
    for (text, tools) in texts {
        for (_, line) in crate::skill_grow::lines_outside_code_fences(text) {
            for pointer in pointers(line) {
                let target = Path::new(pointer.target);
                for (tool, folder) in &tools {
                    let path = if let Some(rest) = pointer
                        .target
                        .strip_prefix("~/")
                        .or_else(|| pointer.target.strip_prefix("~\\"))
                    {
                        home.join(rest)
                    } else if target.is_absolute() {
                        target.to_path_buf()
                    } else {
                        home.join(folder).join(target)
                    };
                    if std::fs::metadata(&path).is_ok_and(|metadata| metadata.is_file()) {
                        continue;
                    }
                    dead.entry(pointer.target.to_owned())
                        .or_insert_with(|| DeadPointer {
                            target: pointer.target.to_owned(),
                            name: item_name(target),
                            tools: BTreeSet::new(),
                        })
                        .tools
                        .insert((*tool).to_owned());
                }
            }
        }
    }
    dead.into_values().collect()
}

/// The item name is the file stem as a lowercase slug.
fn item_name(path: &Path) -> Option<String> {
    let stem = path.file_stem()?.to_str()?;
    let mut name = String::new();
    for character in stem.chars() {
        if character.is_ascii_alphanumeric() {
            name.push(character.to_ascii_lowercase());
        } else if !name.is_empty() && !name.ends_with('-') {
            name.push('-');
        }
    }
    let name = name.trim_end_matches('-').to_owned();
    check_read_when_needed_name(&name).ok()?;
    Some(name)
}

fn name_char(character: char) -> bool {
    character.is_alphanumeric() || matches!(character, '-' | '_' | '.')
}

/// The length of a user name at the start of `rest`; a trailing `.` ends a
/// sentence, not a name.
fn name_len(rest: &str) -> usize {
    let end = rest.find(|c: char| !name_char(c)).unwrap_or(rest.len());
    rest[..end].trim_end_matches('.').len()
}

/// The length of a web address at the start of `rest`: `scheme://…` other
/// than `file://`, up to the next space or quote.
fn url_len(rest: &str) -> Option<usize> {
    let end = rest
        .find(|c: char| c.is_whitespace() || matches!(c, '`' | '"' | '\'' | '<' | '>'))
        .unwrap_or(rest.len());
    let scheme = rest[..end].find("://")?;
    let name = &rest[..scheme];
    let valid = name.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    (valid && !name.eq_ignore_ascii_case("file")).then_some(end)
}

/// Written in place of a home folder that is not this person's, so a path
/// in another account's home never reads as one in theirs.
const OTHER_HOME: &str = "[another home folder]";

/// How many bytes at the start of `rest` are a home folder (without what
/// follows it), and whether it is this person's, or None. `token` says
/// whether a path can start here. A home is this person's when it is one of
/// `homes`, or its account name is one of `names` (the same account on
/// another computer: `/Users/ada` for `/home/ada`).
fn home_len(rest: &str, homes: &[&str], names: &[&str], token: bool) -> Option<(usize, bool)> {
    let ends_name = |after: &str| name_len(after) == 0;
    let own = |name: &str| names.iter().any(|own| own.eq_ignore_ascii_case(name));
    if let Some(inner) = rest.strip_prefix("file://") {
        return home_len(inner, homes, names, true).map(|(len, mine)| (len + 7, mine));
    }
    for home in homes.iter().filter(|home| home.len() > 1) {
        if rest.starts_with(home) && ends_name(&rest[home.len()..]) {
            return Some((home.len(), true));
        }
    }
    // `<users folder><sep><name>`, in every separator spelling.
    let users = |rest: &str| {
        for users in ["/Users/", "\\Users\\", "\\\\Users\\\\"] {
            let Some(head) = rest.get(..users.len()) else {
                continue;
            };
            if head.eq_ignore_ascii_case(users) {
                let name = name_len(&rest[users.len()..]);
                let account = &rest[users.len()..users.len() + name];
                return (name > 0).then(|| (users.len() + name, own(account)));
            }
        }
        None
    };
    if token {
        let bytes = rest.as_bytes();
        // A drive letter: `C:\Users\ada`, `C:/Users/ada`, `C:\\Users\\ada`.
        if bytes.len() > 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            if let Some((len, mine)) = users(&rest[2..]) {
                return Some((len + 2, mine));
            }
        }
        // WSL: `/mnt/c/Users/ada`.
        if let Some(drive) = rest.strip_prefix("/mnt/") {
            if drive
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphabetic)
            {
                if let Some((len, mine)) = users(&drive[1..]) {
                    return Some((len + 6, mine));
                }
            }
        }
        // `~ada/` is ada's home; `~/` already names no one.
        if let Some(user) = rest.strip_prefix('~') {
            let name = name_len(user);
            if name > 0 && user[name..].starts_with(['/', '\\']) {
                return Some((name + 1, own(&user[..name])));
            }
        }
    }
    if let Some(found) = users(rest) {
        return Some(found);
    }
    if let Some(user) = rest.strip_prefix("/home/") {
        let name = name_len(user);
        if name > 0 {
            return Some((name + 6, own(&user[..name])));
        }
    }
    if rest.starts_with("/root") && ends_name(&rest[5..]) {
        return Some((5, own("root")));
    }
    None
}

/// Replace the home folder at the start of each home path, so brought-in
/// text names no person's folders: this person's home becomes `~`
/// (`/Users/ada/bin/check` is `~/bin/check`) and anyone else's becomes
/// [`OTHER_HOME`]. Each of `homes` counts as this person's; web addresses are
/// left alone.
fn scrub_paths(text: &str, homes: &[&str]) -> String {
    let names: Vec<&str> = homes
        .iter()
        .filter_map(|home| home.rsplit(['/', '\\']).find(|part| !part.is_empty()))
        .collect();
    let mut out = String::with_capacity(text.len());
    let mut previous: Option<char> = None;
    let mut index = 0;
    while index < text.len() {
        let rest = &text[index..];
        let token = previous.is_none_or(|c| !(name_char(c) || matches!(c, '/' | '\\' | ':' | '~')));
        if token {
            if let Some(len) = url_len(rest) {
                out.push_str(&rest[..len]);
                previous = rest[..len].chars().next_back();
                index += len;
                continue;
            }
        }
        if let Some((len, mine)) = home_len(rest, homes, &names, token) {
            out.push_str(if mine { "~" } else { OTHER_HOME });
            previous = Some(if mine { '~' } else { ']' });
            index += len;
            continue;
        }
        let character = rest.chars().next().expect("non-empty rest");
        out.push(character);
        previous = Some(character);
        index += character.len_utf8();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// UX-SKILL-54: the pointer to the weekly pass's lessons rule is one the
    /// tools follow, so rewording its when-line cannot turn it into text.
    #[test]
    fn the_lessons_rule_pointer_is_followed() {
        let line = crate::rulesync_personal::read_when_needed_pointer(
            crate::weekly_retro::LESSONS_WHEN,
            std::path::Path::new("/home/me/.wenlan/rules/lessons-from-past-work.md"),
        );
        let found = found(&line);
        assert_eq!(found.len(), 1, "{line}");
        assert_eq!(
            found[0].1,
            "/home/me/.wenlan/rules/lessons-from-past-work.md"
        );
    }

    fn found(line: &str) -> Vec<(&str, &str, &str)> {
        pointers(line)
            .into_iter()
            .filter(|pointer| pointer.ends_sentence)
            .map(|pointer| (pointer.when, pointer.target, &line[pointer.sentence]))
            .collect()
    }

    #[test]
    fn rulesync_pointer_lines_name_a_when_and_a_markdown_file() {
        for (text, when, target) in [
            (
                "Before opening a pull request: read `rules/pr-proof.md`",
                "Before opening a pull request",
                "rules/pr-proof.md",
            ),
            (
                "- When deploying: Read ~/.claude/deploy.md.",
                "When deploying",
                "~/.claude/deploy.md",
            ),
            (
                "Before a review: read [the review notes](rules/review.md)",
                "Before a review",
                "rules/review.md",
            ),
            (
                "Before a release: see `rules/release.md` first.",
                "Before a release",
                "rules/release.md",
            ),
            (
                "Before a merge: read rules/merge.md before anything else",
                "Before a merge",
                "rules/merge.md",
            ),
            (
                "- Before a merge, read `rules/merge.md`.",
                "Before a merge",
                "rules/merge.md",
            ),
            (
                "Before multi-step work, unattended work, or a check, read rules/loop.md.",
                "Before multi-step work, unattended work, or a check",
                "rules/loop.md",
            ),
            (
                "if a test flakes, See `rules/flake.md`",
                "if a test flakes",
                "rules/flake.md",
            ),
            (
                "- Before deploying (e.g. Vercel): read `rules/deploy.md`.",
                "Before deploying (e.g. Vercel)",
                "rules/deploy.md",
            ),
            (
                "1. Before a merge, read `rules/merge.md`.",
                "Before a merge",
                "rules/merge.md",
            ),
            (
                "2) Before a PR: read rules/pr.md and follow it.",
                "Before a PR",
                "rules/pr.md",
            ),
            (
                "Before a release (e.g. a tag), read `rules/release.md`.",
                "Before a release (e.g. a tag)",
                "rules/release.md",
            ),
        ] {
            let found = found(text);
            assert_eq!(found.len(), 1, "{text}: {found:?}");
            assert_eq!((found[0].0, found[0].1), (when, target), "{text}");
        }
        for text in [
            "@rules/pr-proof.md",
            "Before a PR: read @rules/pr-proof.md",
            "Read `rules/pr-proof.md` before a PR",
            "Before a PR: read rules/pr-proof.txt",
            "Before a PR: read the proof notes in rules/pr-proof.md",
            "Before a PR, read the proof notes in rules/pr-proof.md",
            "Before a PR: read https://example.com/guide.md",
            "Before a PR: read [guide](https://example.com/guide.md)",
            "Before a PR: read `file:///tmp/guide.md`",
            ": read rules/pr-proof.md",
            "The guide says, read `rules/pr-proof.md`.",
            "Yes, read rules/pr-proof.md",
            "Invoke it only when asked; then read `rules/pr-proof.md`.",
            "Before using Muse, read `rules/muse.md`; use the current host's tools.",
            "Before a PR: read rules/pr-proof.md, then the checklist.",
            "Before a PR: read `rules/a.md` and `rules/b.md`.",
            "Before a PR: read rules/a.md and rules/b.md.",
        ] {
            assert!(found(text).is_empty(), "{text}");
        }
    }

    #[test]
    fn rulesync_dead_pointers_include_lines_left_as_text() {
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(home.path().join(".codex/rules")).unwrap();
        std::fs::write(home.path().join(".codex/rules/muse.md"), "Use Muse.\n").unwrap();
        // Words after the path keep this line as text in Bring in, but status
        // still names it where the file is not there.
        let text = "- Before using Muse, read `rules/muse.md`; use the current host's tools.\n";
        assert!(found(text.trim_end()).is_empty());
        let dead = dead_pointers(
            home.path(),
            [(
                text,
                vec![
                    ("Claude Code", Path::new(".claude")),
                    ("Codex", Path::new(".codex")),
                ],
            )],
        );
        assert_eq!(dead.len(), 1, "{dead:?}");
        assert_eq!(dead[0].target, "rules/muse.md");
        assert_eq!(dead[0].tools, BTreeSet::from(["Claude Code".to_string()]));
    }

    #[test]
    fn rulesync_pointer_lines_split_into_sentences() {
        let line = "- Before A, read `a.md`. Before B: read `b.v2.md`. Plain text stays! Before C, see c.md.";
        assert_eq!(
            found(line),
            [
                ("Before A", "a.md", "Before A, read `a.md`. "),
                ("Before B", "b.v2.md", "Before B: read `b.v2.md`. "),
                ("Before C", "c.md", "Before C, see c.md."),
            ]
        );
        // A sentence ends only before a capital letter, outside backticks,
        // and not after an abbreviation or a single letter.
        assert_eq!(sentences("A `x. Y` bb. cc. D", 0), [0..17, 17..18]);
        assert_eq!(sentences("e.g. Vercel. Next", 0), [0..13, 13..17]);
        assert_eq!(sentences("Plan A. Then B", 0).len(), 1);
    }

    #[test]
    fn rulesync_scrub_replaces_every_home_path_form() {
        let home = "/home/ada";
        for (text, scrubbed) in [
            ("Run ~/bin/check first.", "Run ~/bin/check first."),
            ("See /Users/ada/notes.md.", "See ~/notes.md."),
            ("See /users/ada/notes.md.", "See ~/notes.md."),
            ("Open `/home/ada/x`.", "Open `~/x`."),
            (
                "Use C:\\Users\\ada\\y or C:/Users/ada/z.",
                "Use ~\\y or ~/z.",
            ),
            ("JSON: \"C:\\\\Users\\\\ada\\\\w\"", "JSON: \"~\\\\w\""),
            ("WSL /mnt/c/Users/ada/w here", "WSL ~/w here"),
            ("Open file:///Users/ada/z.md now", "Open ~/z.md now"),
            ("cc -I/home/ada/include", "cc -I~/include"),
            ("Keys in /root/.ssh", "Keys in [another home folder]/.ssh"),
            ("Ask ~ada/notes and ~/notes", "Ask ~/notes and ~/notes"),
            ("The home /home/ada alone.", "The home ~ alone."),
            ("Also /home/adam/x", "Also [another home folder]/x"),
            (
                "Build in /home/build/out",
                "Build in [another home folder]/out",
            ),
            (
                "Bob's /Users/bob/shared",
                "Bob's [another home folder]/shared",
            ),
            ("Ask ~bob/notes", "Ask [another home folder]/notes"),
            ("Use C:\\Users\\Bob\\y", "Use [another home folder]\\y"),
            (
                "Keep $HOME/a, /homework/x, /rooted and notes~v2.md",
                "Keep $HOME/a, /homework/x, /rooted and notes~v2.md",
            ),
            (
                "Read https://example.com/Users/ada/page and https://x.io/home/ada",
                "Read https://example.com/Users/ada/page and https://x.io/home/ada",
            ),
        ] {
            assert_eq!(scrub_paths(text, &[home]), scrubbed, "{text}");
        }
        // This home's own path ends at a name boundary.
        assert_eq!(
            scrub_paths("Use /data/ada/x and /data/adam/y.", &["/data/ada"]),
            "Use ~/x and /data/adam/y."
        );
        // A home at /root is this person's own.
        assert_eq!(
            scrub_paths("Keys in /root/.ssh", &["/root"]),
            "Keys in ~/.ssh"
        );
    }

    #[test]
    fn rulesync_item_names_come_from_the_file_stem() {
        assert_eq!(
            item_name(Path::new(".claude/rules/PR_Proof.md")).as_deref(),
            Some("pr-proof")
        );
        assert_eq!(item_name(Path::new(".claude/rules/__.md")), None);
        assert_eq!(item_name(Path::new(".claude/rules/笔记.md")), None);
    }
}
