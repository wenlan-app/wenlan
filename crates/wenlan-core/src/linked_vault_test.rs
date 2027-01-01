// SPDX-License-Identifier: Apache-2.0
use super::*;
use std::time::{Duration, SystemTime};

thread_local! {
    /// The file [`read_seen`] fails to read, for a test.
    pub(super) static UNREADABLE: std::cell::RefCell<Option<PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

fn cannot_read(path: Option<PathBuf>) {
    UNREADABLE.with(|name| *name.borrow_mut() = path);
}

struct Setup {
    _dir: tempfile::TempDir,
    vault: PathBuf,
    pages: PathBuf,
    state: PathBuf,
    link: LinkedVault,
}

fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let vault = dir.path().join("second-brain");
    let pages = dir.path().join("pages");
    let state = dir.path().join("data/linked-vaults");
    std::fs::create_dir_all(&vault).unwrap();
    std::fs::create_dir_all(&pages).unwrap();
    let link = LinkedVault {
        path: vault.clone(),
        folder: "second-brain".into(),
        ai_edits: None,
        linked_at: None,
        github: None,
    };
    Setup {
        _dir: dir,
        vault,
        pages,
        state,
        link,
    }
}

impl Setup {
    fn wiki(&self, rel: &str) -> PathBuf {
        self.pages.join("second-brain").join(rel)
    }

    /// A pass a minute from now, so every file has settled.
    fn pass(&self) -> BridgeStats {
        self.pass_in(Duration::from_secs(60))
    }

    fn pass_in(&self, after: Duration) -> BridgeStats {
        bridge_pass_at(
            &self.link,
            &self.pages,
            &self.state,
            SystemTime::now() + after,
        )
        .unwrap()
    }

    fn put_vault(&self, rel: &str, text: &str) {
        let path = self.vault.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn put_wiki(&self, rel: &str, text: &str) {
        let path = self.wiki(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn vault_text(&self, rel: &str) -> Option<String> {
        std::fs::read_to_string(self.vault.join(rel)).ok()
    }

    fn wiki_text(&self, rel: &str) -> Option<String> {
        std::fs::read_to_string(self.wiki(rel)).ok()
    }

    /// What the page watcher does when it makes a Wiki copy a page.
    fn stamp(&self, rel: &str, id: &str) {
        let text = self.wiki_text(rel).unwrap();
        let stamped = match text.strip_prefix("---\n") {
            Some(rest) => format!("---\norigin_id: {id}\n{rest}"),
            None => format!("---\norigin_id: {id}\n---\n\n{text}"),
        };
        std::fs::write(self.wiki(rel), stamped).unwrap();
    }

    /// Every file under the vault, relative, with its bytes.
    fn vault_snapshot(&self) -> BTreeMap<String, Vec<u8>> {
        fn walk(dir: &Path, root: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let entry = entry.unwrap();
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, root, out);
                } else {
                    let rel = path
                        .strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .into_owned();
                    out.insert(rel, std::fs::read(&path).unwrap());
                }
            }
        }
        let mut out = BTreeMap::new();
        walk(&self.vault, &self.vault, &mut out);
        out
    }
}

const NOTE: &str =
    "---\ntags: [book]\naliases: [DW]\n---\nFour hours a day.\n\nSee [[Atomic Habits]].\n";

#[test]
fn linking_a_vault_changes_nothing_in_it() {
    let s = setup();
    s.put_vault("讀書筆記/深度工作.md", NOTE);
    s.put_vault("收件匣.md", "no frontmatter\n");
    s.put_vault(".obsidian/app.json", "{}");
    s.put_vault("attachments/cover.png", "png");
    let before = s.vault_snapshot();

    let stats = s.pass();
    assert_eq!(stats.to_wiki, 2, "{stats:?}");
    assert_eq!(s.wiki_text("讀書筆記/深度工作.md").as_deref(), Some(NOTE));
    assert_eq!(
        s.wiki_text("收件匣.md").as_deref(),
        Some("no frontmatter\n")
    );
    assert!(!s.wiki(".obsidian/app.json").exists());

    // The page watcher stamps the copies; a later pass still leaves the vault alone.
    s.stamp("讀書筆記/深度工作.md", "page_1");
    s.stamp("收件匣.md", "page_2");
    let mut stats = s.pass();
    stats.new_pages.sort();
    assert_eq!(
        stats,
        BridgeStats {
            new_pages: vec!["page_1".into(), "page_2".into()],
            ..BridgeStats::default()
        }
    );
    assert_eq!(
        s.vault_snapshot(),
        before,
        "the vault must be byte-identical"
    );
}

#[test]
fn an_edit_in_obsidian_reaches_the_page_and_keeps_its_id() {
    let s = setup();
    s.put_vault("a.md", NOTE);
    s.pass();
    s.stamp("a.md", "page_1");
    s.pass();

    let edited = NOTE.replace("Four hours", "Three hours");
    s.put_vault("a.md", &edited);
    let stats = s.pass();
    assert_eq!(stats.to_wiki, 1, "{stats:?}");
    let copy = s.wiki_text("a.md").unwrap();
    assert!(
        copy.starts_with("---\norigin_id: page_1\ntags: [book]"),
        "{copy}"
    );
    assert!(copy.contains("Three hours"));
    assert_eq!(s.vault_text("a.md").as_deref(), Some(edited.as_str()));
}

#[test]
fn an_edit_in_wenlan_is_saved_to_the_note_without_the_id_line() {
    let s = setup();
    s.put_vault("a.md", NOTE);
    s.put_vault("plain.md", "Hello\n");
    s.pass();
    s.stamp("a.md", "page_1");
    s.stamp("plain.md", "page_2");
    s.pass();

    // What the page writer puts in the file after an edit in the app.
    s.put_wiki(
        "a.md",
        "---\norigin_id: page_1\ntags: [book]\naliases: [DW]\n---\n\nFive hours a day.\n\nSee [[Atomic Habits]].\n",
    );
    s.put_wiki("plain.md", "---\norigin_id: page_2\n---\n\nHello there\n");
    let stats = s.pass();
    assert_eq!(stats.to_vault, 2, "{stats:?}");
    assert_eq!(
        s.vault_text("a.md").as_deref(),
        Some("---\ntags: [book]\naliases: [DW]\n---\n\nFive hours a day.\n\nSee [[Atomic Habits]].\n")
    );
    assert_eq!(s.vault_text("plain.md").as_deref(), Some("Hello there\n"));
    // And it settles: the next pass copies nothing back.
    assert_eq!(s.pass(), BridgeStats::default());
}

#[test]
fn a_rewrite_that_only_moves_blank_lines_leaves_the_note_alone() {
    let s = setup();
    s.put_vault("a.md", NOTE);
    s.pass();
    s.stamp("a.md", "page_1");
    s.pass();
    // The page writer puts a blank line after the frontmatter.
    s.put_wiki(
        "a.md",
        "---\norigin_id: page_1\ntags: [book]\naliases: [DW]\n---\n\nFour hours a day.\n\nSee [[Atomic Habits]].\n",
    );
    let stats = s.pass();
    assert_eq!(stats.to_vault, 0, "{stats:?}");
    assert_eq!(s.vault_text("a.md").as_deref(), Some(NOTE));
}

#[test]
fn a_page_made_in_the_folder_becomes_a_note() {
    let s = setup();
    s.put_wiki("專案/新想法.md", "---\norigin_id: page_9\n---\n\nAn idea\n");
    let stats = s.pass();
    assert_eq!(stats.to_vault, 1, "{stats:?}");
    assert_eq!(s.vault_text("專案/新想法.md").as_deref(), Some("An idea\n"));
}

#[test]
fn both_sides_changed_keeps_the_vault() {
    let s = setup();
    s.put_vault("a.md", "one\n");
    s.pass();
    s.stamp("a.md", "page_1");
    s.pass();
    s.put_vault("a.md", "from obsidian\n");
    s.put_wiki("a.md", "---\norigin_id: page_1\n---\n\nfrom wenlan\n");
    let stats = s.pass();
    assert_eq!((stats.vault_won, stats.to_wiki), (1, 1), "{stats:?}");
    assert_eq!(s.vault_text("a.md").as_deref(), Some("from obsidian\n"));
    assert_eq!(
        s.wiki_text("a.md").as_deref(),
        Some("---\norigin_id: page_1\n---\n\nfrom obsidian\n")
    );
}

#[test]
fn a_note_git_left_a_conflict_in_waits_until_it_is_settled() {
    let s = setup();
    s.put_vault("plan.md", "Launch in March.\n");
    s.pass();

    let conflict = "<<<<<<< HEAD\nLaunch in April.\n=======\nLaunch in May.\n>>>>>>> laptop\n";
    s.put_vault("plan.md", conflict);
    s.put_vault("new.md", conflict);
    s.put_wiki("plan.md", "Launch in March, says Wenlan.\n");
    s.pass();
    assert_eq!(
        std::fs::read_to_string(s.wiki("plan.md")).unwrap(),
        "Launch in March, says Wenlan.\n"
    );
    assert!(!s.wiki("new.md").exists());
    assert_eq!(
        std::fs::read_to_string(s.vault.join("plan.md")).unwrap(),
        conflict,
        "the conflict is the person's to settle"
    );
    let waiting = || held_notes(&s.link, &s.pages, &s.state).unwrap().conflicts;
    assert_eq!(waiting().unwrap().notes, ["new.md", "plan.md"]);

    s.put_vault("plan.md", "Launch in May.\n");
    let example = format!("How a conflict looks:\n```\n{conflict}```\n");
    s.put_vault("new.md", &example);
    assert_eq!(waiting(), None, "settled, also before the next pass");
    s.pass();
    assert_eq!(
        std::fs::read_to_string(s.wiki("plan.md")).unwrap(),
        "Launch in May.\n"
    );
    assert_eq!(std::fs::read_to_string(s.wiki("new.md")).unwrap(), example);
}

#[test]
fn a_git_conflict_is_told_from_an_example_of_one() {
    let conflict = "<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> laptop\n";
    let real = [
        conflict.replace('\n', "\r\n"),
        // Around the line that opens a code block.
        "<<<<<<< HEAD\n```sh\n=======\n```bash\n>>>>>>> laptop\nls\n```\n".to_string(),
        format!("```\n{conflict}```\n\n{conflict}"),
    ];
    for text in real {
        assert!(has_git_conflict(text.as_bytes()), "{text}");
    }
    let not = [
        format!("````\n```\n{conflict}```\n````\n"),
        "A heading\n=======\n".to_string(),
    ];
    for text in not {
        assert!(!has_git_conflict(text.as_bytes()), "{text}");
    }
}

#[test]
fn a_note_renamed_in_obsidian_keeps_its_page() {
    let s = setup();
    s.put_vault("a.md", NOTE);
    s.pass();
    s.stamp("a.md", "page_1");
    s.pass();
    std::fs::create_dir_all(s.vault.join("書")).unwrap();
    std::fs::rename(s.vault.join("a.md"), s.vault.join("書/b.md")).unwrap();
    let stats = s.pass();
    assert_eq!(stats.renamed, 1, "{stats:?}");
    assert_eq!(stats.removed_from_wiki, 0);
    assert!(!s.wiki("a.md").exists());
    assert!(s
        .wiki_text("書/b.md")
        .unwrap()
        .contains("origin_id: page_1"));
}

#[test]
fn a_page_renamed_in_wenlan_renames_the_note() {
    let s = setup();
    s.put_vault("a.md", "---\ntitle: A\n---\nbody\n");
    s.pass();
    s.stamp("a.md", "page_1");
    s.pass();
    // A rename in the app moves the file and updates its title line.
    std::fs::remove_file(s.wiki("a.md")).unwrap();
    s.put_wiki("B.md", "---\norigin_id: page_1\ntitle: B\n---\n\nbody\n");
    let stats = s.pass();
    assert_eq!((stats.renamed, stats.moved_to_trash), (1, 0), "{stats:?}");
    assert!(s.vault_text("a.md").is_none());
    assert_eq!(
        s.vault_text("B.md").as_deref(),
        Some("---\ntitle: B\n---\n\nbody\n")
    );
}

#[test]
fn a_note_deleted_in_obsidian_removes_its_copy() {
    let s = setup();
    s.put_vault("a.md", "x\n");
    s.pass();
    s.stamp("a.md", "page_1");
    s.pass();
    std::fs::remove_file(s.vault.join("a.md")).unwrap();
    let stats = s.pass();
    assert_eq!(stats.removed_from_wiki, 1, "{stats:?}");
    assert!(!s.wiki("a.md").exists());
}

#[test]
fn a_page_deleted_in_wenlan_moves_the_note_to_obsidian_trash() {
    let s = setup();
    s.put_vault("a.md", "x\n");
    s.pass();
    s.stamp("a.md", "page_1");
    s.pass();
    std::fs::remove_file(s.wiki("a.md")).unwrap();
    let stats = s.pass();
    assert_eq!(stats.moved_to_trash, 1, "{stats:?}");
    assert!(s.vault_text("a.md").is_none());
    assert_eq!(s.vault_text(".trash/a.md").as_deref(), Some("x\n"));
}

#[test]
fn a_vault_that_is_gone_deletes_nothing() {
    let s = setup();
    for n in 0..30 {
        s.put_vault(&format!("n{n}.md"), &format!("note {n}\n"));
    }
    s.pass();
    // The whole vault disappears (a drive unplugged, a sync app mid-way).
    let moved = s.vault.with_file_name("elsewhere");
    std::fs::rename(&s.vault, &moved).unwrap();
    assert!(bridge_pass(&s.link, &s.pages, &s.state).is_err());
    // Or only its notes go at once.
    std::fs::create_dir_all(&s.vault).unwrap();
    let stats = s.pass();
    assert_eq!(stats.held_gone, Some(30), "{stats:?}");
    assert_eq!(stats.removed_from_wiki, 0);
    assert!(s.wiki("n0.md").exists());
}

#[test]
fn a_held_note_stays_held_when_fewer_are_gone() {
    let s = setup();
    let name = |n: usize| format!("n{n}.md");
    for n in 0..100 {
        s.put_vault(&name(n), &format!("note {n}\n"));
    }
    s.pass();
    for n in 0..30 {
        std::fs::remove_file(s.vault.join(name(n))).unwrap();
    }
    assert_eq!(s.pass().held_gone, Some(30));
    // Ten are back. Twenty gone would be an ordinary delete on their own.
    for n in 0..10 {
        s.put_vault(&name(n), &format!("note {n}\n"));
    }
    let stats = s.pass();
    assert_eq!((stats.held_gone, stats.removed_from_wiki), (Some(20), 0));
    let held = held_notes(&s.link, &s.pages, &s.state).unwrap();
    let kept_pages = held.kept_pages.unwrap().notes;
    assert_eq!((kept_pages.len(), held.kept_notes), (20, None));
    assert!(kept_pages.contains(&name(10)));
    // The rest come back and nothing is held any more: one delete is a delete.
    for n in 10..30 {
        s.put_vault(&name(n), &format!("note {n}\n"));
    }
    assert_eq!(
        held_notes(&s.link, &s.pages, &s.state).unwrap(),
        Default::default(),
        "nothing is kept any more, also before the next pass"
    );
    assert_eq!(s.pass().held_gone, None);
    std::fs::remove_file(s.vault.join(name(0))).unwrap();
    assert_eq!(s.pass().removed_from_wiki, 1);
}

#[test]
fn a_big_delete_that_was_meant_does_not_hold_later_ones() {
    let s = setup();
    let name = |n: usize| format!("n{n}.md");
    for n in 0..100 {
        s.put_vault(&name(n), &format!("note {n}\n"));
    }
    // One note was never on this computer.
    s.put_vault(".away.md.icloud", "placeholder");
    s.pass();
    for n in 0..30 {
        std::fs::remove_file(s.vault.join(name(n))).unwrap();
    }
    assert_eq!(s.pass().held_gone, Some(30));
    // Soon after, it may still be the same loss.
    std::fs::remove_file(s.vault.join(name(40))).unwrap();
    assert_eq!(s.pass().held_gone, Some(31));
    std::fs::remove_file(s.vault.join(name(50))).unwrap();
    std::fs::remove_file(s.wiki(&name(60))).unwrap();
    let stats = s.pass_in(Duration::from_secs(2 * 60 * 60));
    assert_eq!(
        (
            stats.held_gone,
            stats.removed_from_wiki,
            stats.moved_to_trash
        ),
        (Some(31), 1, 1),
        "{stats:?}"
    );
}

#[test]
fn many_gone_are_held_also_while_a_new_note_is_only_online() {
    let s = setup();
    let name = |n: usize| format!("n{n}.md");
    for n in 0..100 {
        s.put_vault(&name(n), &format!("note {n}\n"));
    }
    s.pass();
    s.put_vault(".x.md.icloud", "placeholder");
    for n in 0..30 {
        std::fs::remove_file(s.vault.join(name(n))).unwrap();
    }
    assert_eq!(s.pass().held_gone, Some(30));
    // Half are back and the new note is here: the rest stay held.
    for n in 0..15 {
        s.put_vault(&name(n), &format!("note {n}\n"));
    }
    std::fs::rename(s.vault.join(".x.md.icloud"), s.vault.join("x.md")).unwrap();
    let stats = s.pass();
    assert_eq!((stats.held_gone, stats.removed_from_wiki), (Some(15), 0));
}

#[test]
fn a_note_whose_name_another_page_took_goes_to_the_trash() {
    let s = setup();
    for name in ["a.md", "b.md", "c.md"] {
        s.put_vault(name, name);
    }
    s.pass();
    s.stamp("a.md", "page_1");
    s.stamp("b.md", "page_2");
    s.pass();
    // b is only online when its page is deleted and a's page takes its name.
    std::fs::rename(s.vault.join("b.md"), s.vault.join(".b.md.icloud")).unwrap();
    std::fs::remove_file(s.wiki("b.md")).unwrap();
    s.pass();
    std::fs::rename(s.wiki("a.md"), s.wiki("b.md")).unwrap();
    s.pass();
    std::fs::rename(s.vault.join(".b.md.icloud"), s.vault.join("b.md")).unwrap();
    s.pass();
    assert_eq!(s.vault_text("b.md").as_deref(), Some("a.md"));
    assert_eq!(s.vault_text(".trash/b.md").as_deref(), Some("b.md"));
}

#[test]
fn a_small_vault_that_is_suddenly_empty_deletes_nothing() {
    for empty_vault in [true, false] {
        let s = setup();
        let names = ["a.md", "b.md", "c.md"];
        for name in names {
            s.put_vault(name, name);
        }
        s.pass();
        let side = if empty_vault {
            s.vault.clone()
        } else {
            s.wiki("")
        };
        for name in names {
            std::fs::remove_file(side.join(name)).unwrap();
        }
        assert_eq!(s.pass().held_gone, Some(3));
        // One is back, then the side empties again.
        std::fs::write(side.join("a.md"), "a.md").unwrap();
        assert_eq!(s.pass().held_gone, Some(2));
        std::fs::remove_file(side.join("a.md")).unwrap();
        let stats = s.pass();
        assert_eq!(stats.held_gone, Some(3), "{stats:?}");
        assert_eq!(stats.removed_from_wiki + stats.moved_to_trash, 0);
    }
}

#[test]
fn a_note_icloud_keeps_online_is_not_a_deleted_note() {
    let s = setup();
    for name in ["sub/a.md", "b.md", "c.md"] {
        s.put_vault(name, "x\n");
    }
    s.pass();
    let away = s.vault.join("sub/.a.md.icloud");
    std::fs::rename(s.vault.join("sub/a.md"), &away).unwrap();
    // An edit in Wenlan waits too, instead of making a second note.
    s.put_wiki("sub/a.md", "edited\n");
    assert_eq!(s.pass(), BridgeStats::default());
    assert_eq!(s.wiki_text("sub/a.md").as_deref(), Some("edited\n"));
    assert!(!s.vault.join("sub/a.md").exists());
    // Another note deleted meanwhile is still an ordinary delete.
    std::fs::remove_file(s.vault.join("b.md")).unwrap();
    assert_eq!(s.pass().removed_from_wiki, 1);
    // Back on this computer, the edit reaches it.
    std::fs::rename(&away, s.vault.join("sub/a.md")).unwrap();
    assert_eq!(s.pass().to_vault, 1);
    assert_eq!(s.vault_text("sub/a.md").as_deref(), Some("edited\n"));
}

#[test]
fn a_note_that_fails_to_read_on_either_side_is_left_alone() {
    for in_vault in [true, false] {
        let s = setup();
        let side = if in_vault {
            s.vault.join("a.md")
        } else {
            s.wiki("a.md")
        };
        for name in ["a.md", "b.md", "c.md"] {
            s.put_vault(name, name);
        }
        s.pass();
        cannot_read(Some(side.clone()));
        // Another note with the same text is not taken for its new name.
        s.put_vault("copy.md", "a.md");
        let stats = s.pass();
        assert_eq!(
            (stats.renamed, stats.to_wiki),
            (0, 1),
            "{side:?}: {stats:?}"
        );
        assert_eq!(stats.removed_from_wiki + stats.moved_to_trash, 0);
        cannot_read(None);
        assert_eq!(s.pass(), BridgeStats::default(), "{side:?}");
        assert!(s.vault.join("a.md").exists() && s.wiki("a.md").exists());
    }
}

#[test]
fn a_note_renamed_while_only_online_keeps_its_page() {
    let s = setup();
    for name in ["a.md", "b.md", "c.md"] {
        s.put_vault(name, name);
    }
    s.pass();
    s.stamp("a.md", "page_1");
    s.pass();
    std::fs::rename(s.vault.join("a.md"), s.vault.join(".new.md.icloud")).unwrap();
    assert_eq!(s.pass(), BridgeStats::default());
    assert!(s.wiki("a.md").exists());
    std::fs::rename(s.vault.join(".new.md.icloud"), s.vault.join("new.md")).unwrap();
    assert_eq!(s.pass().renamed, 1);
    assert!(s.wiki_text("new.md").unwrap().contains("page_1"));
}

#[test]
fn a_page_renamed_onto_a_note_that_is_only_online_waits() {
    let s = setup();
    for name in ["a.md", "b.md", "c.md"] {
        s.put_vault(name, name);
    }
    s.pass();
    s.stamp("a.md", "page_1");
    s.pass();
    s.put_vault(".new.md.icloud", "placeholder");
    // Only online since before the rename.
    assert_eq!(s.pass(), BridgeStats::default());
    std::fs::rename(s.wiki("a.md"), s.wiki("new.md")).unwrap();
    assert_eq!(s.pass(), BridgeStats::default());
    assert_eq!(s.vault_text("a.md").as_deref(), Some("a.md"));
    assert!(!s.vault.join("new.md").exists() && !s.vault.join(".trash").exists());
}

#[test]
fn a_note_still_being_saved_waits() {
    let s = setup();
    s.put_vault("a.md", "x\n");
    let stats = bridge_pass(&s.link, &s.pages, &s.state).unwrap();
    assert_eq!(stats.to_wiki, 0, "{stats:?}");
    assert!(!s.wiki("a.md").exists());
}

#[test]
fn the_id_line_is_taken_out_exactly() {
    assert_eq!(
        without_id_line("---\norigin_id: p\n---\n\nHello\n"),
        "Hello\n"
    );
    assert_eq!(
        without_id_line("---\norigin_id: p\ntags: [a]\n---\nBody\n"),
        "---\ntags: [a]\n---\nBody\n"
    );
    assert_eq!(
        without_id_line("---\r\norigin_id: p\r\ntags: [a]\r\n---\r\nBody\r\n"),
        "---\r\ntags: [a]\r\n---\r\nBody\r\n"
    );
    assert_eq!(without_id_line("no frontmatter"), "no frontmatter");
    assert_eq!(
        without_id_line("---\ntags: [a]\n---\nx"),
        "---\ntags: [a]\n---\nx"
    );
}

#[test]
fn a_vault_inside_the_pages_folder_or_around_it_is_refused() {
    let s = setup();
    let own = [s.vault.join("not-here")];
    let inner = s.pages.join("inner");
    std::fs::create_dir_all(&inner).unwrap();
    assert!(check_link(&inner, &s.pages, &own, "inner2", &[]).is_err());
    let outer = s.pages.parent().unwrap().to_path_buf();
    assert!(check_link(&outer, &s.pages, &own, "x", &[]).is_err());
    check_link(&s.vault, &s.pages, &own, "second-brain", &[]).unwrap();
    assert!(check_link(
        &s.vault,
        &s.pages,
        &own,
        "second-brain",
        std::slice::from_ref(&s.link)
    )
    .is_err());
}

/// The page about the person is in Wenlan's own folder (UX-YOU-5).
#[test]
fn ux_you_5_wenlans_own_folders_are_never_linked_as_notes() {
    let s = setup();
    // Two folders, as on an installed Wenlan: `~/.wenlan` and the data one.
    let (home, data) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let own = [home.path().to_path_buf(), data.path().to_path_buf()];
    let inside = data.path().join("linked-vaults");
    std::fs::create_dir_all(&inside).unwrap();
    for folder in [home.path(), data.path(), inside.as_path()] {
        let refused = check_link(folder, &s.pages, &own, "x", &[]).unwrap_err();
        assert!(
            refused
                .to_string()
                .contains("linked_vault_overlaps_pages_folder"),
            "{refused}"
        );
    }
    // What the daemon passes names the folder the page is kept in.
    assert!(crate::config::own_folders().contains(&crate::config::wenlan_home()));
}

#[test]
fn ux_anywhere_25_a_folder_in_the_library_is_never_connected() {
    let library = tempfile::tempdir().unwrap();
    for folder in ["pages", "rules", "spaces/Trips/pages", ".wenlan"] {
        std::fs::create_dir_all(library.path().join(folder)).unwrap();
    }
    std::fs::write(library.path().join(".wenlan/layout.json"), "{}").unwrap();
    let pages = library.path().join("pages");
    for folder in ["rules", "spaces/Trips", "spaces/Trips/pages", ""] {
        let refused = check_link(&library.path().join(folder), &pages, &[], "x", &[]);
        assert!(refused.is_err(), "{folder:?}");
    }
    // A vault with a Space's name gets a name of its own.
    let outside = tempfile::tempdir().unwrap();
    let vault = outside.path().join("Trips");
    std::fs::create_dir(&vault).unwrap();
    assert!(check_link(&vault, &pages, &[], "Trips", &[]).is_err());
    assert_eq!(folder_name_for(&vault, &pages, &[]), "Trips 2");
    check_link(&vault, &pages, &[], "Trips 2", &[]).unwrap();
}

#[test]
fn the_folder_name_is_the_vaults_own_and_never_a_taken_one() {
    let s = setup();
    assert_eq!(folder_name_for(&s.vault, &s.pages, &[]), "second-brain");
    std::fs::create_dir_all(s.pages.join("second-brain")).unwrap();
    std::fs::write(s.pages.join("second-brain/x.md"), "x").unwrap();
    assert_eq!(folder_name_for(&s.vault, &s.pages, &[]), "second-brain 2");
}

#[test]
fn a_note_page_is_reported_once_so_it_can_be_locked() {
    let s = setup();
    s.put_vault("收件匣.md", "# 收件匣\n");
    assert!(
        s.pass().new_pages.is_empty(),
        "no page yet before the watcher stamps the copy"
    );
    s.stamp("收件匣.md", "page_inbox");
    assert_eq!(s.pass().new_pages, vec!["page_inbox".to_string()]);
    assert!(
        s.pass().new_pages.is_empty(),
        "a page already reported is not reported again"
    );
    assert_eq!(
        page_ids(&s.link, &s.state).unwrap(),
        vec!["page_inbox".to_string()]
    );
}

#[test]
fn no_answer_about_ai_changes_counts_as_no() {
    let mut s = setup();
    assert!(!s.link.ai_may_edit());
    s.link.ai_edits = Some(false);
    assert!(!s.link.ai_may_edit());
    s.link.ai_edits = Some(true);
    assert!(s.link.ai_may_edit());
    let json = serde_json::to_string(&LinkedVault {
        path: "/v".into(),
        folder: "v".into(),
        ai_edits: None,
        linked_at: None,
        github: None,
    })
    .unwrap();
    assert_eq!(
        json, r#"{"path":"/v","folder":"v"}"#,
        "an old config keeps reading the same"
    );
}

#[test]
fn a_note_page_is_locked_until_the_person_lets_the_ai_in() {
    let mut s = setup();
    let vaults = |s: &Setup| vec![s.link.clone()];
    assert!(note_needs_lock(&vaults(&s), "second-brain/收件匣.md"));
    assert!(note_needs_lock(
        &vaults(&s),
        "second-brain/讀書筆記/深度工作.md"
    ));
    assert!(
        !note_needs_lock(&vaults(&s), "other/收件匣.md"),
        "a page outside the vault's folder"
    );
    assert!(
        !note_needs_lock(&vaults(&s), "second-brain.md"),
        "a page beside the folder"
    );
    s.link.ai_edits = Some(false);
    assert!(note_needs_lock(&vaults(&s), "second-brain/收件匣.md"));
    s.link.ai_edits = Some(true);
    assert!(!note_needs_lock(&vaults(&s), "second-brain/收件匣.md"));
}

/// With one note, "none left" is not yet a sign of a lost folder.
#[test]
fn ux_cli_4_a_deleted_pages_folder_leaves_a_vaults_only_note_alone() {
    let s = setup();
    s.put_vault("only.md", "The only note.\n");
    assert_eq!(s.pass().to_wiki, 1);
    std::fs::remove_dir_all(&s.pages).unwrap();
    std::fs::create_dir(&s.pages).unwrap();
    for _ in 0..2 {
        assert_eq!(s.pass().moved_to_trash, 0);
        assert!(s.vault.join("only.md").exists());
    }
}
