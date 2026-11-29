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
const KEPT: &str = "so the line pointing to it stays in your rules as written";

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
    /// Folders of the tool rule files and the shared source, lower case.
    folders: BTreeSet<String>,
    /// Rule files Wenlan already reads, lower case: never a pointer.
    rule_files: BTreeSet<String>,
    /// Skill folders, lower case: never followed.
    skill_folders: BTreeSet<String>,
    pub items: BTreeMap<String, ReadWhenNeeded>,
    /// Followed path, with its item name and the "when" it was followed with.
    followed: BTreeMap<PathBuf, (String, String)>,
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

/// A home-relative path in one spelling for comparison: `/` between parts,
/// lower case, since macOS and Windows homes ignore case.
fn key(path: &Path) -> String {
    path.components()
        .map(|part| part.as_os_str().to_string_lossy().to_lowercase())
        .collect::<Vec<_>>()
        .join("/")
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
        Self {
            home,
            folders: keys(&mut folders.into_iter()),
            rule_files: keys(&mut rule_files.into_iter()),
            skill_folders: keys(&mut skill_folders.into_iter()),
            items: BTreeMap::new(),
            followed: BTreeMap::new(),
            skipped: BTreeMap::new(),
        }
    }

    /// `tool` is None for the shared rules. Returns the text without the
    /// lines that were followed.
    pub(super) fn follow(&mut self, origin: &Origin, text: &str, tool: Option<&str>) -> String {
        let mut kept = String::with_capacity(text.len());
        let mut copied_to = 0;
        for (range, line) in crate::skill_grow::lines_outside_code_fences(text) {
            let Some((when, target)) = pointer_line(line) else {
                continue;
            };
            // A relative pointer in text whose file is not known stays text.
            let Some(source) = origin.file_of(line) else {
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
                self.refuse(PathBuf::from(target), &reason);
                return Outcome::Refused;
            }
        };
        if let Some((name, followed_when)) = self.followed.get(&path) {
            if followed_when != when {
                let reason = format!(
                    "another line already points to this file with a different \"when\" sentence, {KEPT}"
                );
                self.refuse(path, &reason);
                return Outcome::Refused;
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
        if self.skipped.contains_key(&path) {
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
                self.followed.insert(path, (name.clone(), when.to_owned()));
                self.items.insert(name, item);
                Outcome::Followed
            }
            Err(reason) => {
                self.refuse(path, &reason);
                Outcome::Refused
            }
        }
    }

    fn refuse(&mut self, path: PathBuf, reason: &str) {
        self.skipped
            .entry(path)
            .or_insert_with(|| AdoptionSkip::new(Code::PointedFileKept, reason.to_owned()));
    }

    /// The home-relative path a pointer names. `Ok(None)` is not a pointer
    /// Wenlan follows: outside the rule folders, or a rule file itself.
    fn resolve(&self, source: &Path, target: &str) -> Result<Option<PathBuf>, String> {
        let named = Path::new(target);
        let joined = if named.is_absolute() {
            match self.home.relative_target(named) {
                Ok(path) => path.to_path_buf(),
                Err(_) => return Ok(None),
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
                _ => return Ok(None),
            }
        }
        let lower = key(&path);
        let Some(folder) = self.folders.iter().find(|folder| within(&lower, folder)) else {
            return Ok(None);
        };
        if self.rule_files.contains(&lower) {
            return Ok(None);
        }
        // A dot folder or dotfile (a Git checkout, tool state) and a Windows
        // short name (HIDDEN~1) are never followed, nor is a skill.
        let hidden = lower[folder.len() + 1..]
            .split('/')
            .any(|part| part.starts_with('.') || part.contains('~'));
        if hidden {
            return Err(format!(
                "the pointed file is in a hidden folder or is a hidden file, {KEPT}"
            ));
        }
        if self
            .skill_folders
            .iter()
            .any(|skills| within(&lower, skills))
        {
            return Err(format!("the pointed file belongs to a skill, {KEPT}"));
        }
        Ok(Some(path))
    }

    fn load(&self, path: &Path, when: &str) -> Result<(String, ReadWhenNeeded), String> {
        let refused = |what: &str| format!("the pointed file {what}, {KEPT}");
        let node = match self.home.resolve(path) {
            Ok(Some(node)) => node,
            Ok(None) => return Err(refused("is missing")),
            Err(_) => return Err(refused("cannot be read")),
        };
        if node.symlink_hops != 0 {
            return Err(refused("is a link or is inside a linked folder"));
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
            // Like a rule file with a key: the text itself is never shown.
            return Err(refused("holds text that looks like a key"));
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
        let item = ReadWhenNeeded::parse_document(&document)
            .map_err(|error| format!("{error:#} The line pointing to it stays as written."))?;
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

/// "<when>: read <path>", optionally as a list item, with the path in
/// backticks or bare. An `@path` is a Claude import and a URL is a link;
/// neither is a pointer.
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
        && !target.contains("://")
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

fn name_char(character: char) -> bool {
    character.is_alphanumeric() || matches!(character, '-' | '_')
}

/// How many bytes of `rest` start a home path, or None.
fn home_path_start(rest: &str, homes: &[&str]) -> Option<usize> {
    let ends_name = |after: &str| after.chars().next().is_none_or(|c| !name_char(c));
    for home in homes.iter().filter(|home| home.len() > 1) {
        if rest.starts_with(home) && ends_name(&rest[home.len()..]) {
            return Some(home.len());
        }
    }
    for prefix in ["~/", "~\\", "$HOME/", "$HOME\\", "${HOME}"] {
        if rest.starts_with(prefix) {
            return Some(prefix.len());
        }
    }
    if rest.starts_with("/root") && ends_name(&rest[5..]) {
        return Some(5);
    }
    let lower = rest.get(..7).map(str::to_ascii_lowercase);
    let named = |prefix: usize| rest[prefix..].chars().next().is_some_and(name_char);
    if (rest.starts_with("/Users/") || matches!(lower.as_deref(), Some("\\users\\"))) && named(7) {
        return Some(7);
    }
    if rest.starts_with("/home/") && named(6) {
        return Some(6);
    }
    None
}

/// Replace each home path (`~/…`, `$HOME/…`, `/Users/<name>…`,
/// `/home/<name>…`, `/root…`, `C:\Users\<name>…`, and each of `homes`)
/// with a placeholder, wherever it appears, so brought-in text names no
/// person's folders.
fn scrub_paths(text: &str, homes: &[&str]) -> String {
    const ENDS: &[char] = &['`', '"', '\'', ')', '>', ']', ',', ';'];
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < text.len() {
        let rest = &text[index..];
        if home_path_start(rest, homes).is_some() {
            // A drive letter belongs to the path: `C:\Users\…`, `C:/Users/…`.
            let bytes = out.as_bytes();
            if bytes.len() >= 2
                && bytes[bytes.len() - 1] == b':'
                && bytes[bytes.len() - 2].is_ascii_alphabetic()
                && (bytes.len() == 2 || !bytes[bytes.len() - 3].is_ascii_alphanumeric())
            {
                out.truncate(out.len() - 2);
            }
            let end = rest
                .find(|c: char| c.is_whitespace() || ENDS.contains(&c))
                .unwrap_or(rest.len());
            out.push_str(SCRUBBED_HOME_PATH);
            index += end.max(1);
            continue;
        }
        let character = rest.chars().next().expect("non-empty rest");
        out.push(character);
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
            "Before a PR: read https://example.com/guide.md",
            "Before a PR: read `file:///tmp/guide.md`",
            ": read rules/pr-proof.md",
        ] {
            assert_eq!(pointer_line(text), None, "{text}");
        }
    }

    #[test]
    fn rulesync_scrub_replaces_every_home_path_form() {
        let home = "/home/ada";
        let text = concat!(
            "Run ~/bin/check, see /Users/ada/notes.md and `/home/ada/x` or C:\\Users\\ada\\y.\n",
            "WSL /mnt/c/Users/ada/w, file:///Users/ada/z.md, -I/home/ada/include, /root/.ssh.\n",
            "Also $HOME/a, ${HOME}/b and C:/Users/ada/c.\n",
            "The real home/home/ada/q and /home/ada alone.\n",
        );
        let scrubbed = scrub_paths(text, &[home]);
        for leaked in [
            "~/",
            "/Users/",
            "\\Users\\",
            "/home/",
            "ada",
            "/root",
            "HOME",
            "C:",
        ] {
            assert!(!scrubbed.contains(leaked), "{leaked} in {scrubbed}");
        }
        assert!(scrubbed.contains("WSL /mnt/c[home path],"), "{scrubbed}");
        assert!(scrubbed.contains("file://[home path],"), "{scrubbed}");
        assert!(scrubbed.contains("-I[home path],"), "{scrubbed}");
        // A different person's folder next to this home is still a home path,
        // but the boundary keeps this home's own path from eating its name.
        let other = scrub_paths("Ask /home/adam and /homework/x and /rooted.", &[home]);
        assert_eq!(other, "Ask [home path] and /homework/x and /rooted.");
        let real = scrub_paths("Use /data/ada/x and /data/adam/y.", &["/data/ada"]);
        assert_eq!(real, "Use [home path] and /data/adam/y.");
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
