// SPDX-License-Identifier: Apache-2.0
//! Bring in a rule line that points to a Markdown file as a read-when-needed
//! item (UX-SKILL-28/29), instead of copying the pointer as dead text.
//!
//! A pointing line reads "<when>: read <path>", for example
//! "Before opening a pull request: read `rules/pr-proof.md`". It sits beside
//! the `@path` imports that UX-SKILL-22 already names, scanned with the same
//! fence-aware line reader and resolved with the same import path rules and
//! the same capability-confined home reader. Only depth 1 is followed: the
//! pointed file's own pointers stay as text.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

use wenlan_types::rulesync::RulesSetupCode as Code;

use super::{import_path, AdoptionSkip, Home};
use crate::rulesync_personal::credentials::credential_line_numbers;
use crate::rulesync_personal::{
    check_read_when_needed_name, read_when_needed_path, ReadWhenNeeded, READ_WHEN_NEEDED_BODY_MAX,
};

/// What a home path inside brought-in item text becomes.
pub const SCRUBBED_HOME_PATH: &str = "[home path]";

/// Kept lines say why, in the plan's skipped list, without echoing the text.
const KEPT: &str = "so its line stays in your rules as written";

pub(super) struct PointedFiles<'a> {
    home: &'a Home,
    /// Folders the import already reads rules from, relative to home.
    folders: BTreeSet<PathBuf>,
    /// Rule files and skill folders inside those folders, never followed.
    excluded: BTreeSet<PathBuf>,
    pub items: BTreeMap<String, ReadWhenNeeded>,
    followed: BTreeMap<PathBuf, String>,
    pub skipped: BTreeMap<PathBuf, AdoptionSkip>,
}

enum Outcome {
    /// Not a pointer to a file Wenlan could follow: the line is ordinary text.
    Text,
    /// Brought in as an item, so the line is dropped.
    Followed,
    /// Refused with a reason; the line stays.
    Refused,
}

impl<'a> PointedFiles<'a> {
    pub(super) fn new(
        home: &'a Home,
        folders: impl IntoIterator<Item = PathBuf>,
        excluded: impl IntoIterator<Item = PathBuf>,
    ) -> Self {
        Self {
            home,
            folders: folders
                .into_iter()
                .filter(|folder| !folder.as_os_str().is_empty())
                .collect(),
            excluded: excluded.into_iter().collect(),
            items: BTreeMap::new(),
            followed: BTreeMap::new(),
            skipped: BTreeMap::new(),
        }
    }

    /// `text` came from the rule file at `source`; `tool` is None for the
    /// shared rules. Returns the text without the lines that were followed.
    pub(super) fn follow(&mut self, source: &Path, text: &str, tool: Option<&str>) -> String {
        let mut kept = String::with_capacity(text.len());
        let mut copied_to = 0;
        for (range, line) in crate::skill_grow::lines_outside_code_fences(text) {
            let Some((when, target)) = pointer_line(line) else {
                continue;
            };
            if !matches!(self.take(source, when, target, tool), Outcome::Followed) {
                continue;
            }
            kept.push_str(&text[copied_to..range.start]);
            let rest = &text[range.end..];
            copied_to = range.end
                + if rest.starts_with("\r\n") {
                    2
                } else {
                    usize::from(rest.starts_with('\n'))
                };
        }
        kept.push_str(&text[copied_to..]);
        kept
    }

    fn take(&mut self, source: &Path, when: &str, target: &str, tool: Option<&str>) -> Outcome {
        let path = match self.resolve(source, target) {
            Ok(Some(path)) => path,
            Ok(None) => return Outcome::Text,
            Err(reason) => {
                self.refuse(PathBuf::from(target), Code::ReadFailed, reason);
                return Outcome::Refused;
            }
        };
        if let Some(name) = self.followed.get(&path) {
            let item = self.items.get_mut(name).expect("followed item");
            match tool {
                Some(tool) if !item.only.is_empty() => {
                    item.only.insert(tool.to_owned());
                }
                _ => item.only.clear(),
            }
            return Outcome::Followed;
        }
        if self.skipped.contains_key(&path) {
            return Outcome::Refused;
        }
        match self.load(&path, when) {
            Ok((name, mut item)) => {
                item.only = tool.map(str::to_owned).into_iter().collect();
                self.followed.insert(path, name.clone());
                self.items.insert(name, item);
                Outcome::Followed
            }
            Err((code, reason)) => {
                self.refuse(path, code, &reason);
                Outcome::Refused
            }
        }
    }

    fn refuse(&mut self, path: PathBuf, code: Code, reason: &str) {
        self.skipped
            .entry(path)
            .or_insert_with(|| AdoptionSkip::new(code, reason.to_owned()));
    }

    /// The home-relative path a pointer names, if it is inside a rule folder.
    /// `Ok(None)` is a path that names a rule file itself.
    fn resolve(&self, source: &Path, target: &str) -> Result<Option<PathBuf>, &'static str> {
        const OUTSIDE: &str =
            "the pointed file is outside the folders your rules come from, so its line stays in your rules as written";
        let named = Path::new(target);
        let joined = if named.is_absolute() {
            self.home
                .relative_target(named)
                .map_err(|_| OUTSIDE)?
                .to_path_buf()
        } else {
            import_path(source, target)
        };
        let mut path = PathBuf::new();
        for part in joined.components() {
            match part {
                Component::Normal(part) => path.push(part),
                Component::CurDir => {}
                Component::ParentDir if path.pop() => {}
                _ => return Err(OUTSIDE),
            }
        }
        if self.excluded.contains(&path) {
            return Ok(None);
        }
        let inside = self.folders.iter().any(|folder| {
            path.strip_prefix(folder).is_ok_and(|rest| {
                // A dotfile or dot folder (a Git checkout, tool state) is
                // never followed, even inside a rule folder.
                rest.components().next().is_some()
                    && rest
                        .iter()
                        .all(|part| !part.to_string_lossy().starts_with('.'))
            })
        });
        let excluded = self.excluded.iter().any(|skip| path.starts_with(skip));
        if !inside || excluded {
            return Err(OUTSIDE);
        }
        Ok(Some(path))
    }

    fn load(&self, path: &Path, when: &str) -> Result<(String, ReadWhenNeeded), (Code, String)> {
        let refused = |what: &str| (Code::ReadFailed, format!("the pointed file {what}, {KEPT}"));
        let node = match self.home.resolve(path) {
            Ok(Some(node)) => node,
            Ok(None) => return Err(refused("is missing")),
            Err(_) => return Err(refused("cannot be read")),
        };
        if node.symlink_hops != 0 {
            return Err(refused("is a link"));
        }
        if !node.metadata.is_file() {
            return Err(refused("cannot be read"));
        }
        let limit = READ_WHEN_NEEDED_BODY_MAX as u64;
        if node.metadata.len() > limit {
            return Err(refused("is larger than 64 KiB"));
        }
        let text = self
            .home
            .bytes(&node, limit, "the read-when-needed size limit")
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .ok_or_else(|| refused("cannot be read"))?;
        if !credential_line_numbers(&text).is_empty() {
            // Like a rule file with a key: named by position only.
            return Err((
                Code::RuleUnavailable,
                format!("the pointed file holds text that looks like a key, {KEPT}"),
            ));
        }
        let name = item_name(path).ok_or_else(|| refused("has a name Wenlan cannot use"))?;
        if self.items.contains_key(&name) {
            return Err(refused("has the same name as another pointed file"));
        }
        if !matches!(
            self.home.dir.symlink_metadata(read_when_needed_path(&name)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound
        ) {
            return Err(refused("would replace a file already at its Wenlan path"));
        }
        let document = format!("When: {}\n\n{}", self.scrub(when), self.scrub(&text));
        let item = ReadWhenNeeded::parse_document(&document).map_err(|error| {
            (
                Code::ReadFailed,
                format!("{error:#} The line stays in your rules as written."),
            )
        })?;
        Ok((name, item))
    }
}

impl PointedFiles<'_> {
    /// This home's own path first, whatever it is called, then every
    /// common home path form.
    fn scrub(&self, text: &str) -> String {
        let mut text = text.to_owned();
        for home in [&self.home.canonical, &self.home.supplied] {
            if let Some(home) = home.to_str().filter(|home| home.len() > 1) {
                text = text.replace(home, "~");
            }
        }
        scrub_home_paths(&text)
    }
}

/// "<when>: read <path>", optionally as a list item, with the path in
/// backticks or bare. An `@path` is a Claude import and never a pointer.
fn pointer_line(line: &str) -> Option<(&str, &str)> {
    let line = line.trim();
    let line = ["- ", "* ", "+ "]
        .iter()
        .find_map(|marker| line.strip_prefix(marker))
        .unwrap_or(line)
        .trim_start();
    let (colon, rest) = line.match_indices(':').find_map(|(at, _)| {
        let rest = line[at + 1..].trim_start();
        let verb = rest.get(..5)?;
        verb.eq_ignore_ascii_case("read ")
            .then(|| (at, rest[5..].trim()))
    })?;
    let when = line[..colon].trim();
    let target = rest.strip_suffix('.').unwrap_or(rest).trim_end();
    let target = target
        .strip_prefix('`')
        .and_then(|target| target.strip_suffix('`'))
        .unwrap_or(target);
    let markdown = Path::new(target)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("md"));
    (!when.is_empty()
        && markdown
        && !target.starts_with('@')
        && !target.contains(char::is_whitespace))
    .then_some((when, target))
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

/// Replace each home path (`~/…`, `/Users/…`, `/home/…`, `C:\Users\…`) with
/// a placeholder, so brought-in text names no person's folders.
pub fn scrub_home_paths(text: &str) -> String {
    const STARTS: [&str; 5] = ["~/", "~\\", "$HOME/", "/Users/", "/home/"];
    const BEFORE: &[char] = &['`', '"', '\'', '(', '<', '[', '=', ',', ':'];
    const AFTER: &[char] = &['`', '"', '\'', ')', '>', ']', ','];
    let windows_home = |rest: &str| {
        let bytes = rest.as_bytes();
        bytes.len() > 9
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && matches!(bytes[2], b'\\' | b'/')
            && (bytes[3..9].eq_ignore_ascii_case(b"users\\")
                || bytes[3..9].eq_ignore_ascii_case(b"users/"))
    };
    let mut out = String::with_capacity(text.len());
    let mut previous: Option<char> = None;
    let mut index = 0;
    while index < text.len() {
        let rest = &text[index..];
        let boundary = previous.is_none_or(|c| c.is_whitespace() || BEFORE.contains(&c));
        if boundary && (STARTS.iter().any(|start| rest.starts_with(start)) || windows_home(rest)) {
            let end = rest
                .find(|c: char| c.is_whitespace() || AFTER.contains(&c))
                .unwrap_or(rest.len());
            out.push_str(SCRUBBED_HOME_PATH);
            index += end;
            previous = Some(']');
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

    #[test]
    fn rulesync_pointer_lines_name_a_when_and_a_markdown_file() {
        assert_eq!(
            pointer_line("Before opening a pull request: read `rules/pr-proof.md`"),
            Some(("Before opening a pull request", "rules/pr-proof.md"))
        );
        assert_eq!(
            pointer_line("- When deploying: Read ~/.claude/deploy.md."),
            Some(("When deploying", "~/.claude/deploy.md"))
        );
        for text in [
            "@rules/pr-proof.md",
            "Before a PR: read @rules/pr-proof.md",
            "Read `rules/pr-proof.md` before a PR",
            "Before a PR: read rules/pr-proof.txt",
            "Before a PR: read the proof notes in rules/pr-proof.md",
            ": read rules/pr-proof.md",
        ] {
            assert_eq!(pointer_line(text), None, "{text}");
        }
    }

    #[test]
    fn rulesync_scrub_replaces_every_home_path_form() {
        let text = "Run ~/bin/check, see /Users/ada/notes.md and `/home/ada/x` or C:\\Users\\ada\\y.\nKeep https://example.com/home/page and a/home/b.\n";
        let scrubbed = scrub_home_paths(text);
        for leaked in ["~/", "/Users/", "/home/ada", "\\Users\\"] {
            assert!(!scrubbed.contains(leaked), "{scrubbed}");
        }
        assert!(scrubbed.contains("https://example.com/home/page"));
        assert!(scrubbed.contains("a/home/b"));
        assert_eq!(
            scrubbed.matches(SCRUBBED_HOME_PATH).count(),
            4,
            "{scrubbed}"
        );
    }

    #[test]
    fn rulesync_item_names_come_from_the_file_stem() {
        assert_eq!(
            item_name(Path::new(".claude/rules/PR_Proof.md")).as_deref(),
            Some("pr-proof")
        );
        assert_eq!(item_name(Path::new(".claude/rules/__.md")), None);
    }
}
