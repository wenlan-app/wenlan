// SPDX-License-Identifier: Apache-2.0

//! A made-up home with the shapes a long-used setup holds, for tests.
//!
//! Every name and every line here is invented. The shapes (how many, how
//! big, which kind of link) come from `scripts/real-setup-shapes.py`, which
//! prints the structure of a real setup and never a name or a line of it.
//! A bug a walk on a real setup finds gets a made-up file of that shape
//! here, in the same change as its fix.
//!
//! [`build`] writes the long-used home; [`NewUser`] writes the three homes
//! a person who just installed their first AI tool has.

use std::fs;
use std::path::Path;

/// The rule file a person has in Claude Code, by hand, after a year.
pub(crate) const CLAUDE_RULES: &str = ".claude/CLAUDE.md";
/// The rule file a person has in Codex.
pub(crate) const CODEX_RULES: &str = ".codex/AGENTS.md";

/// What a folded (`>-`) description says once it is read.
pub(crate) const FOLDED_DESCRIPTION: &str =
    "Tidy the notes of a meeting into decisions and next steps.";

/// One folder entry of a tool's skills folder, by the shape it has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Entry {
    /// A folder with a `SKILL.md`: a skill.
    Skill,
    /// A folder with files and no `SKILL.md`.
    NoSkillMd,
    /// A folder that holds only empty folders.
    OnlyEmptyFolders,
    /// A link whose target is gone.
    DeadLink,
    /// A link to a file, or a plain file, beside the skill folders.
    Loose,
    /// A dot-named folder a tool keeps for itself.
    ToolOwned,
}

/// Every entry [`build`] puts in Claude Code's skills folder.
pub(crate) const CLAUDE_ENTRIES: &[(&str, Entry)] = &[
    ("tidy-notes", Entry::Skill),
    ("long-guide", Entry::Skill),
    ("run-checks", Entry::Skill),
    ("pair-review", Entry::Skill),
    ("say-less", Entry::Skill),
    ("quoted-words", Entry::Skill),
    ("gone-one", Entry::DeadLink),
    ("gone-two", Entry::DeadLink),
    ("loose-parts", Entry::NoSkillMd),
    ("empty-shell", Entry::OnlyEmptyFolders),
    ("index-link.md", Entry::Loose),
    ("notes.txt", Entry::Loose),
    (".tool-cache", Entry::ToolOwned),
];

/// The skill with hundreds of files, when [`Shapes::huge_files`] is set.
pub(crate) const HUGE: &str = "big-kit";
/// How many files [`HUGE`] holds, its `SKILL.md` included.
pub(crate) const HUGE_FILES: usize = 668;
/// The skill whose description is far longer than a list can show.
pub(crate) const LONG_DESCRIPTION: &str = "say-less";

/// The 1,015 characters [`LONG_DESCRIPTION`] describes itself with.
pub(crate) fn long_description() -> String {
    let mut text = String::new();
    let mut sentence = 0;
    while text.chars().count() < 1_015 {
        sentence += 1;
        text.push_str(&format!("Use it when answer {sentence} runs long. "));
    }
    text.chars().take(1_014).collect::<String>() + "."
}

/// The folder under which the single-file skills of [`Shapes::many`] sit.
pub(crate) const MANY_PREFIX: &str = "small-";

/// Which of the costly shapes to write. The cheap ones are always written.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Shapes {
    /// One skill of this many files, eleven folders deep, with one big file,
    /// files that are not text and three that can run. The real one holds
    /// [`HUGE_FILES`] files in 19 MB; a test that runs on every change asks
    /// for fewer. Zero writes no such skill.
    pub(crate) huge_files: usize,
    /// This many more single-file skills in Claude Code's folder, of 2 to
    /// 45 KB each.
    pub(crate) many: usize,
}

pub(crate) fn put(home: &Path, path: &str, bytes: impl AsRef<[u8]>) {
    let path = home.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

#[cfg(unix)]
pub(crate) fn link(home: &Path, path: &str, target: &str) {
    let path = home.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(target, path).unwrap();
}

#[cfg(unix)]
fn can_run(home: &Path, path: &str) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(home.join(path), fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(not(unix))]
fn can_run(_home: &Path, _path: &str) {}

/// Made-up prose of exactly `bytes` bytes, in lines.
pub(crate) fn prose(about: &str, bytes: usize) -> String {
    let mut text = String::with_capacity(bytes + 80);
    let mut line = 0;
    while text.len() < bytes {
        line += 1;
        text.push_str(&format!(
            "Step {line} of {about}: read the request again, then write one plain sentence.\n"
        ));
    }
    text.truncate(bytes.saturating_sub(1));
    text.push('\n');
    text
}

/// A `SKILL.md` with a plain one-line description.
pub(crate) fn skill_md(name: &str, description: &str, body: &str) -> String {
    format!("---\nname: {name}\ndescription: {description}\n---\n\n{body}")
}

/// A `SKILL.md` whose description is folded over two lines with `>-`, as
/// most hand-written skills have it, and reads [`FOLDED_DESCRIPTION`].
pub(crate) fn folded_skill_md(name: &str, more_keys: &str, body: &str) -> String {
    format!(
        "---\nname: {name}\ndescription: >-\n  Tidy the notes of a meeting\n  into decisions and next steps.\n{more_keys}---\n\n{body}"
    )
}

/// The ten other front-matter keys the biggest real skill carries.
const MORE_KEYS: &str = "version: 2.4.1\nargument-hint: \"[topic]\"\nallowed-tools: Read, Grep\nhomepage: https://example.com/big-kit\nrepository: https://example.com/big-kit.git\nauthor: Example Author\nlicense: MIT\nuser-invocable: true\nmetadata:\n  kind: example\n";

/// A hand-written rule file a year old: about 11 KB in 112 lines, two `#`
/// and eight `##` headings, an HTML comment, a 649-character line and
/// about a hundred characters that are not ASCII.
pub(crate) fn long_rule_file() -> String {
    let mut text = String::from("# How I work\n\n<!-- kept by hand since the first week -->\n\n");
    for section in 1..=8 {
        if section == 5 {
            text.push_str("# Projects\n\n");
        }
        text.push_str(&format!("## Part {section}\n\n"));
        for rule in 1..=9 {
            text.push_str(&format!(
                "- Rule {section}.{rule}: keep the answer short, say what was checked and what was only guessed, and stop.\n"
            ));
        }
        text.push('\n');
    }
    // 回覆請用繁體中文，句子要短，先講結論。 is 20 characters; five of them.
    for _ in 0..5 {
        text.push_str("- 回覆請用繁體中文，句子要短，先講結論。\n");
    }
    text.push_str(&format!("- {}\n", "long ".repeat(129) + "end"));
    text.push_str(&prose(
        "the rule file",
        11_000usize.saturating_sub(text.len()),
    ));
    text
}

/// Writes the long-used home under `home`. The rule files are left to the
/// caller, who knows which journey it runs; [`long_rule_file`] is the shape
/// to put there.
pub(crate) fn build(home: &Path, shapes: Shapes) {
    let claude = ".claude/skills";
    // A plain skill, as most are: one file, a folded description.
    put(
        home,
        &format!("{claude}/tidy-notes/SKILL.md"),
        folded_skill_md("tidy-notes", "", "Write the decisions first.\n"),
    );
    // An 87 KB `SKILL.md`.
    put(
        home,
        &format!("{claude}/long-guide/SKILL.md"),
        skill_md(
            "long-guide",
            "A long guide.",
            &prose("the long guide", 87_000),
        ),
    );
    // Scripts that can run, six folders deep.
    put(
        home,
        &format!("{claude}/run-checks/SKILL.md"),
        folded_skill_md("run-checks", "", "Run `scripts/check.sh`.\n"),
    );
    put(
        home,
        &format!("{claude}/run-checks/scripts/check.sh"),
        "#!/bin/sh\necho checked\n",
    );
    put(
        home,
        &format!("{claude}/run-checks/scripts/a/b/c/d/e/deep.py"),
        "#!/usr/bin/env python3\nprint('deep')\n",
    );
    can_run(home, &format!("{claude}/run-checks/scripts/check.sh"));
    can_run(
        home,
        &format!("{claude}/run-checks/scripts/a/b/c/d/e/deep.py"),
    );
    // The same skill in two tools, six bytes apart.
    put(
        home,
        &format!("{claude}/pair-review/SKILL.md"),
        skill_md(
            "pair-review",
            "Review in pairs.",
            &prose("the review", 4_550),
        ),
    );
    put(
        home,
        ".codex/skills/pair-review/SKILL.md",
        skill_md(
            "pair-review",
            "Review in pairs.",
            &prose("the review", 4_556),
        ),
    );
    // Three files and no `SKILL.md`.
    for file in ["draft.md", "notes.md", "todo.txt"] {
        put(
            home,
            &format!("{claude}/loose-parts/{file}"),
            "Half done.\n",
        );
    }
    // Only empty folders.
    fs::create_dir_all(home.join(claude).join("empty-shell/inner/deeper")).unwrap();
    // A plain file beside the skill folders.
    put(home, &format!("{claude}/notes.txt"), "Not a skill.\n");
    // A dot folder the tool keeps for itself: 53 files, no `SKILL.md`.
    for file in 0..53 {
        put(
            home,
            &format!("{claude}/.tool-cache/entry-{file:02}.json"),
            "{\"cached\": true}\n",
        );
    }
    // A tool's 663-line settings file beside its rule file.
    put(
        home,
        ".codex/config.toml",
        (1..=663)
            .map(|line| format!("# setting {line}\n"))
            .collect::<String>(),
    );
    // Ten shared skills.
    for skill in 0..10 {
        let name = format!("shared-{skill:02}");
        put(
            home,
            &format!(".agents/skills/{name}/SKILL.md"),
            folded_skill_md(&name, "", &prose(&name, 2_000 + skill * 900)),
        );
    }
    #[cfg(unix)]
    {
        // Two entries whose target is gone, and one beside the skills folder.
        link(
            home,
            &format!("{claude}/gone-one"),
            "../../moved-away/gone-one",
        );
        link(
            home,
            &format!("{claude}/gone-two"),
            "/nowhere/at/all/gone-two",
        );
        link(home, ".claude/old-setup", "../moved-away/old-setup");
        // A link to a file beside the skill folders.
        put(home, "notes/index.md", "An index.\n");
        link(
            home,
            &format!("{claude}/index-link.md"),
            "../../notes/index.md",
        );
        // A tool's skill that is a link to the shared one.
        link(
            home,
            &format!("{claude}/shared-00"),
            "../../.agents/skills/shared-00",
        );
    }
    for skill in 0..shapes.many {
        let name = format!("{MANY_PREFIX}{skill:02}");
        put(
            home,
            &format!("{claude}/{name}/SKILL.md"),
            folded_skill_md(&name, "", &prose(&name, 2_000 + (skill % 9) * 5_300)),
        );
    }
    // A description of 1,015 characters, folded, and a quoted one.
    put(
        home,
        &format!("{claude}/{LONG_DESCRIPTION}/SKILL.md"),
        format!(
            "---\nname: {LONG_DESCRIPTION}\ndescription: >-\n{}---\n\nSay less.\n",
            long_description()
                .split_inclusive(". ")
                .map(|sentence| format!("  {}\n", sentence.trim_end()))
                .collect::<String>()
        ),
    );
    put(
        home,
        &format!("{claude}/quoted-words/SKILL.md"),
        "---\nname: quoted-words\ndescription: \"Use when: the words are quoted.\"\n---\n\nQuote them.\n",
    );
    if shapes.huge_files > 0 {
        huge_skill(home, &format!("{claude}/{HUGE}"), shapes.huge_files);
    }
}

/// `files` files, eleven folders deep: a 43 KB `SKILL.md` with eleven
/// front-matter keys, one 4 MB file, files that are not text and three
/// that can run. At [`HUGE_FILES`] it is 19 MB.
fn huge_skill(home: &Path, folder: &str, files: usize) {
    put(
        home,
        &format!("{folder}/SKILL.md"),
        folded_skill_md(HUGE, MORE_KEYS, &prose("the big kit", 43_000)),
    );
    // Not text: the bytes are no valid UTF-8.
    let not_text = |bytes: usize| -> Vec<u8> {
        (0..bytes)
            .map(|at| [0xff, 0xfb, 0x90, 0x00][at % 4])
            .collect()
    };
    // 4 MB at full size; a quarter of a megabyte otherwise, which a debug
    // build reads in well under a second.
    let voice = if files >= HUGE_FILES {
        4 << 20
    } else {
        1 << 18
    };
    put(home, &format!("{folder}/media/voice.mp3"), not_text(voice));
    let scripts = ["tools/build.sh", "tools/check.py", "tools/pack.sh"];
    for script in scripts {
        put(home, &format!("{folder}/{script}"), "#!/bin/sh\necho ok\n");
        can_run(home, &format!("{folder}/{script}"));
    }
    let kinds = ["md", "png", "jpeg", "tgz", "pyc", "log", "map", "json"];
    let deep = "a/b/c/d/e/f/g/h/i/j";
    let rest = files.saturating_sub(2 + scripts.len());
    for file in 0..rest {
        let kind = kinds[file % kinds.len()];
        let under = &deep[..(file % 10) * 2 + 1];
        let path = format!("{folder}/{under}/part-{file:03}.{kind}");
        if kind == "md" || kind == "json" || kind == "log" {
            put(home, &path, prose("a part", 22_500));
        } else {
            put(home, &path, not_text(22_500));
        }
    }
}

/// The three homes of a person who installed their first AI tool today.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NewUser {
    /// Only Claude Code's rule file.
    OnlyClaude,
    /// Only Codex's rule file.
    OnlyCodex,
    /// No AI tool has written anything yet.
    Nothing,
}

impl NewUser {
    pub(crate) const ALL: [Self; 3] = [Self::OnlyClaude, Self::OnlyCodex, Self::Nothing];

    /// The files of this home, as paths under it and their text.
    pub(crate) fn files(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::OnlyClaude => &[(CLAUDE_RULES, "Answer in short sentences.\n")],
            Self::OnlyCodex => &[(CODEX_RULES, "Run the tests before you say done.\n")],
            Self::Nothing => &[],
        }
    }

    pub(crate) fn build(self, home: &Path) {
        for (path, text) in self.files() {
            put(home, path, text);
        }
    }
}

/// What is at one path of a home: used to say a journey left it alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum At {
    Folder,
    File(Vec<u8>),
    Link(std::path::PathBuf),
}

/// Every path under `dir` and what is there. Links are listed, not
/// followed, so a link whose target is gone is still an entry.
pub(crate) fn snapshot(dir: &Path) -> std::collections::BTreeMap<std::path::PathBuf, At> {
    fn walk(root: &Path, dir: &Path, out: &mut std::collections::BTreeMap<std::path::PathBuf, At>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries {
            let path = entry.unwrap().path();
            let relative = path.strip_prefix(root).unwrap().to_owned();
            let metadata = fs::symlink_metadata(&path).unwrap();
            if metadata.file_type().is_symlink() {
                out.insert(relative, At::Link(fs::read_link(&path).unwrap()));
            } else if metadata.is_dir() {
                out.insert(relative, At::Folder);
                walk(root, &path, out);
            } else {
                out.insert(relative, At::File(fs::read(&path).unwrap()));
            }
        }
    }
    let mut out = std::collections::BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}
