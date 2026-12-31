// SPDX-License-Identifier: Apache-2.0
//! Two computers and GitHub, as two real clones and a bare repository. Only
//! GitHub's answer about the repository comes from a stand-in.

use super::*;
use crate::github_sign_in::github_sign_in_test::{private_data_dir, signed_in, FakeGithub};
use serde_json::json;

const SLUG: &str = "alex/journal";

struct World {
    root: tempfile::TempDir,
    fake: FakeGithub,
    sign_in: Arc<GithubSignIn>,
}

/// One computer's copy of the folder.
struct Computer {
    folder: Folder,
    url: String,
    sign_in: Arc<GithubSignIn>,
}

fn git(dir: &Path, args: &[&str]) -> String {
    let output = plain_git(dir)
        .args(["-c", "user.name=Alex", "-c", "user.email=alex@example.com"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

impl World {
    /// GitHub holds these files, and says the repository is private.
    async fn new(files: &[(&str, &str)]) -> Self {
        let root = private_data_dir();
        let bare = root.path().join("github.git");
        git(
            root.path(),
            &["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()],
        );
        let seed = root.path().join("seed");
        git(
            root.path(),
            &["init", "-q", "-b", "main", seed.to_str().unwrap()],
        );
        for (name, text) in files {
            put(&seed, name, text);
        }
        git(&seed, &["add", "-A", "-f"]);
        git(&seed, &["commit", "-q", "-m", "start"]);
        git(&seed, &["push", "-q", bare.to_str().unwrap(), "main"]);
        let fake = FakeGithub::start();
        let data = root.path().join("data");
        std::fs::create_dir(&data).unwrap();
        let sign_in = signed_in(&fake, &data, 28_800).await;
        let world = Self {
            root,
            fake,
            sign_in,
        };
        world.visibility("private");
        world
    }

    fn visibility(&self, visibility: &str) {
        self.fake.on(
            "GET /api/repos/alex/journal",
            vec![(200, about(visibility))],
        );
    }

    fn url(&self) -> String {
        self.root
            .path()
            .join("github.git")
            .to_str()
            .unwrap()
            .to_owned()
    }

    fn computer(&self, name: &str) -> Computer {
        let path = self.root.path().join(name);
        git(
            self.root.path(),
            &["clone", "-q", &self.url(), path.to_str().unwrap()],
        );
        git(
            &path,
            &[
                "remote",
                "set-url",
                "origin",
                "https://github.com/alex/journal.git",
            ],
        );
        for name in git(&path, &["ls-files", "-z"]).split('\0') {
            if !name.is_empty() {
                a_minute_ago(&path.join(name));
            }
        }
        Computer {
            folder: Folder {
                path,
                holds: Holds::Notes,
                repository: SLUG.into(),
                may_delete: MayDelete::default(),
            },
            url: self.url(),
            sign_in: self.sign_in.clone(),
        }
    }

    /// What GitHub holds: `name: text` for every file.
    fn on_github(&self) -> Vec<String> {
        let bare = PathBuf::from(self.url());
        let names = git(&bare, &["ls-tree", "-r", "-z", "--name-only", "main"]);
        names
            .split('\0')
            .filter(|name| !name.is_empty())
            .map(|name| format!("{name}: {}", git(&bare, &["show", &format!("main:{name}")])))
            .collect()
    }

    fn head(&self) -> String {
        git(&PathBuf::from(self.url()), &["rev-parse", "main"])
    }
}

fn about(visibility: &str) -> serde_json::Value {
    json!({"full_name": SLUG, "private": visibility != "public", "visibility": visibility})
}

/// Write a file as if a minute ago, and later than it was written before: Git
/// takes a file of the same size and the same second for unchanged.
fn put(dir: &Path, name: &str, text: &str) {
    let path = dir.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let before = std::fs::metadata(&path).and_then(|file| file.modified());
    std::fs::write(&path, text).unwrap();
    a_minute_ago(&path);
    let ago = std::fs::metadata(&path).unwrap().modified().unwrap();
    let step = Duration::from_secs(1);
    if let Ok(before) = before.map(|at| at + step) {
        if before > ago && before < ago + 10 * step {
            modified(&path, before);
        }
    }
}

fn a_minute_ago(path: &Path) {
    modified(path, SystemTime::now() - Duration::from_secs(60));
}

fn modified(path: &Path, at: SystemTime) {
    let file = std::fs::File::options().write(true).open(path).unwrap();
    file.set_modified(at).unwrap();
}

impl Computer {
    fn dir(&self) -> &Path {
        &self.folder.path
    }

    fn put(&self, name: &str, text: &str) {
        put(self.dir(), name, text);
    }

    fn read(&self, name: &str) -> Option<String> {
        std::fs::read_to_string(self.dir().join(name)).ok()
    }

    async fn sync(&self) -> Pass {
        self.sync_while(&|| true).await
    }

    async fn sync_while(&self, wanted: Wanted<'_>) -> Pass {
        ended(sync_once(&self.folder, &self.sign_in, self.url.clone(), wanted).await)
    }

    async fn synced(&self) -> (usize, usize) {
        match self.sync().await {
            Pass::Same { sent, received, .. } => (sent, received),
            other => panic!("{other:?}"),
        }
    }

    async fn stopped(&self) -> FolderSyncProblem {
        let before = self.state();
        match self.sync().await {
            Pass::Stopped(problem) => {
                assert_eq!(self.state(), before, "nothing changed here");
                problem
            }
            other => panic!("{other:?}"),
        }
    }

    /// The files as Git sees them, the last commit, and what is staged.
    fn state(&self) -> (String, String) {
        (
            git(self.dir(), &["status", "--porcelain=v2", "--branch"]),
            git(self.dir(), &["stash", "list"]),
        )
    }

    /// The person's own Git finds nothing left to do or to clean up.
    fn is_tidy(&self) {
        assert_eq!(git(self.dir(), &["status", "--porcelain"]), "");
        assert!(!git(self.dir(), &["status"]).contains("ahead of"));
        for name in [MARK, MERGE_INDEX, "index.lock", "MERGE_HEAD"] {
            assert!(!self.dir().join(".git").join(name).exists(), "{name}");
        }
        assert_eq!(git(self.dir(), &["for-each-ref", SENT, MADE]), "");
    }
}

#[tokio::test]
async fn ux_sign_3_an_edit_on_each_computer_reaches_the_other() {
    let world = World::new(&[("plan.md", "March"), ("trips/japan.md", "Tokyo")]).await;
    let (laptop, desktop) = (world.computer("laptop"), world.computer("desktop"));
    assert_eq!(laptop.synced().await, (0, 0));

    laptop.put("plan.md", "April");
    laptop.put("Café.md", "new");
    desktop.put("trips/japan.md", "Kyoto");
    desktop.put("photo.png", "picture");
    assert_eq!(laptop.synced().await, (2, 0));
    assert_eq!(desktop.synced().await, (2, 2));
    assert_eq!(laptop.synced().await, (0, 2));

    for computer in [&laptop, &desktop] {
        assert_eq!(computer.read("plan.md").as_deref(), Some("April"));
        assert_eq!(computer.read("Café.md").as_deref(), Some("new"));
        assert_eq!(computer.read("trips/japan.md").as_deref(), Some("Kyoto"));
        assert_eq!(computer.read("photo.png").as_deref(), Some("picture"));
        computer.is_tidy();
    }
    assert_eq!(world.on_github().len(), 4);
    // Nothing to do is nothing done: no empty commits.
    let head = world.head();
    assert_eq!(laptop.synced().await, (0, 0));
    assert_eq!(desktop.synced().await, (0, 0));
    assert_eq!(world.head(), head);
}

#[tokio::test]
async fn renames_and_a_few_deletes_reach_the_other_side() {
    let world = World::new(&[("a.md", "one"), ("b.md", "two"), ("c.md", "three")]).await;
    let (laptop, desktop) = (world.computer("laptop"), world.computer("desktop"));
    std::fs::create_dir(laptop.dir().join("old")).unwrap();
    std::fs::rename(laptop.dir().join("a.md"), laptop.dir().join("old/A.md")).unwrap();
    std::fs::remove_file(laptop.dir().join("b.md")).unwrap();
    assert_eq!(laptop.synced().await.0, 2);
    assert_eq!(desktop.synced().await.1, 2);
    assert_eq!(desktop.read("old/A.md").as_deref(), Some("one"));
    assert_eq!((desktop.read("a.md"), desktop.read("b.md")), (None, None));
    desktop.is_tidy();
}

#[tokio::test]
async fn ux_sign_3_settings_and_ignored_files_are_not_sent() {
    let world = World::new(&[
        ("a.md", "one"),
        (".gitignore", "drafts/\n"),
        (".obsidian/app.json", "{}"),
    ])
    .await;
    let laptop = world.computer("laptop");
    laptop.put(".obsidian/app.json", r#"{"key":"secret"}"#);
    laptop.put(".obsidian/plugins/x/data.json", "secret");
    laptop.put(".env", "secret");
    laptop.put("trips/.hidden/x.md", "secret");
    laptop.put("drafts/b.md", "secret");
    laptop.put("b.md", "two");
    assert_eq!(laptop.synced().await, (1, 0));
    let held = world.on_github().join("\n");
    assert!(
        held.contains("b.md: two") && !held.contains("secret"),
        "{held}"
    );
    // The person's own change to a tracked dot file is still theirs to commit.
    assert_eq!(
        git(laptop.dir(), &["diff", "--name-only"]),
        ".obsidian/app.json"
    );
}

#[tokio::test]
async fn ux_sign_5_both_versions_are_kept_when_both_sides_changed_a_note() {
    let world = World::new(&[("trips/a.md", "one"), ("photo.png", "one"), ("b.md", "b")]).await;
    let (laptop, desktop) = (world.computer("laptop"), world.computer("desktop"));
    for (computer, text) in [(&laptop, "laptop"), (&desktop, "desktop")] {
        computer.put("trips/a.md", text);
        computer.put("photo.png", text);
        // Made on both, with the same name.
        computer.put("Makefile", text);
        computer.put("same.md", "the same on both");
    }
    laptop.synced().await;
    let Pass::Same { kept, .. } = desktop.sync().await else {
        panic!("not the same");
    };
    let today = chrono::Local::now().format("%Y-%m-%d");
    let second = [
        format!("Makefile (other version, {today})"),
        format!("photo (other version, {today}).png"),
        format!("trips/a (other version, {today}).md"),
    ];
    assert_eq!(kept, second);
    laptop.synced().await;
    for computer in [&laptop, &desktop] {
        for (first, second) in ["Makefile", "photo.png", "trips/a.md"].iter().zip(&second) {
            assert_eq!(computer.read(first).as_deref(), Some("laptop"), "{first}");
            assert_eq!(computer.read(second).as_deref(), Some("desktop"));
        }
        computer.is_tidy();
    }
    assert_eq!(world.on_github().len(), 8);

    // Said on every computer, for as long as they are there.
    let Pass::Same { kept, .. } = laptop.sync().await else {
        panic!("not the same");
    };
    assert_eq!(kept, second);

    // Again on the same day: neither version takes the place of the first.
    laptop.put("trips/a.md", "laptop again");
    laptop.synced().await;
    desktop.put("trips/a.md", "desktop again");
    desktop.synced().await;
    let third = format!("trips/a (other version, {today} 2).md");
    assert_eq!(desktop.read(&third).as_deref(), Some("desktop again"));
    assert_eq!(desktop.read(&second[2]).as_deref(), Some("desktop"));

    // The person keeps the second one only: nothing is left to say about it.
    std::fs::remove_file(desktop.dir().join("photo.png")).unwrap();
    let Pass::Same { kept, .. } = desktop.sync().await else {
        panic!("not the same");
    };
    assert_eq!(kept, [&second[0], &third, &second[2]].map(String::clone));
}

#[tokio::test]
async fn ux_sign_5_a_long_name_leaves_room_for_the_second_version() {
    let title = "\u{8a18}".repeat(80);
    let long = format!("{title}.md");
    let world = World::new(&[(long.as_str(), "one")]).await;
    let (laptop, desktop) = (world.computer("laptop"), world.computer("desktop"));
    laptop.put(&long, "laptop");
    laptop.synced().await;
    desktop.put(&long, "desktop");
    let Pass::Same { kept, .. } = desktop.sync().await else {
        panic!("not the same");
    };
    assert!(kept[0].len() <= LONGEST_NAME, "{}", kept[0]);
    assert_eq!(desktop.read(&kept[0]).as_deref(), Some("desktop"));
    laptop.synced().await;
    assert_eq!(laptop.read(&kept[0]).as_deref(), Some("desktop"));
}

#[tokio::test]
async fn ux_sign_4_a_file_named_like_a_folder_on_the_other_side_stops_and_stays() {
    for before in ["", "one"] {
        for file_is_on_github in [false, true] {
            let mut start = vec![("a.md", "a")];
            if !before.is_empty() {
                start.push(("ideas", before));
            }
            let world = World::new(&start).await;
            let (laptop, desktop) = (world.computer("laptop"), world.computer("desktop"));
            let (file, folder) = if file_is_on_github {
                (&laptop, &desktop)
            } else {
                (&desktop, &laptop)
            };
            let _ = std::fs::remove_file(folder.dir().join("ideas"));
            folder.put("ideas/one.md", "in a folder");
            file.put("ideas", "a file");
            laptop.synced().await;
            assert_eq!(
                desktop.stopped().await,
                FolderSyncProblem::BothChanged {
                    files: vec!["ideas".into()]
                }
            );
            assert_eq!(file.read("ideas").as_deref(), Some("a file"));
            assert_eq!(folder.read("ideas/one.md").as_deref(), Some("in a folder"));
        }
    }
}

#[tokio::test]
async fn ux_sign_5_a_note_deleted_on_one_side_and_changed_on_the_other_stays() {
    let world = World::new(&[("a.md", "one"), ("b.md", "two"), ("c.md", "three")]).await;
    let (laptop, desktop) = (world.computer("laptop"), world.computer("desktop"));
    std::fs::remove_file(laptop.dir().join("a.md")).unwrap();
    laptop.put("b.md", "changed");
    laptop.synced().await;
    desktop.put("a.md", "changed");
    std::fs::remove_file(desktop.dir().join("b.md")).unwrap();
    desktop.synced().await;
    laptop.synced().await;
    for computer in [&laptop, &desktop] {
        assert_eq!(computer.read("a.md").as_deref(), Some("changed"));
        assert_eq!(computer.read("b.md").as_deref(), Some("changed"));
        computer.is_tidy();
    }
    assert_eq!(world.on_github().len(), 3);
}

/// So many at once is no person writing, but a tool that went over all notes.
#[tokio::test]
async fn ux_sign_4_many_files_changed_on_both_sides_stops_and_touches_nothing() {
    let names: Vec<String> = (0..=MANY_GONE).map(|n| format!("n{n}.md")).collect();
    let files: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), "one")).collect();
    let world = World::new(&files).await;
    let (laptop, desktop) = (world.computer("laptop"), world.computer("desktop"));
    for name in &names {
        laptop.put(name, "laptop");
        desktop.put(name, "desktop");
    }
    laptop.synced().await;
    let head = world.head();
    assert!(matches!(
        desktop.stopped().await,
        FolderSyncProblem::BothChanged { .. }
    ));
    assert_eq!(world.head(), head);
}

#[tokio::test]
async fn a_settings_file_changed_on_both_sides_stops() {
    let world = World::new(&[("a.md", "one"), (".obsidian/workspace.json", "{}")]).await;
    let (laptop, desktop) = (world.computer("laptop"), world.computer("desktop"));
    laptop.put(".obsidian/workspace.json", "laptop");
    git(laptop.dir(), &["commit", "-q", "-am", "by hand"]);
    laptop.synced().await;
    desktop.put(".obsidian/workspace.json", "desktop");
    assert_eq!(
        desktop.stopped().await,
        FolderSyncProblem::BothChanged {
            files: vec![".obsidian/workspace.json".into()]
        }
    );
    // One GitHub has and Git here never saw is not written over either.
    git(desktop.dir(), &["checkout", "-q", "--", ".obsidian"]);
    desktop.synced().await;
    laptop.put(".obsidian/hotkeys.json", "laptop");
    git(laptop.dir(), &["add", "-f", ".obsidian/hotkeys.json"]);
    git(laptop.dir(), &["commit", "-q", "-m", "by hand"]);
    laptop.synced().await;
    desktop.put(".obsidian/hotkeys.json", "desktop");
    assert_eq!(
        desktop.stopped().await,
        FolderSyncProblem::BothChanged {
            files: vec![".obsidian/hotkeys.json".into()]
        }
    );
}

#[tokio::test]
async fn ux_sign_4_many_files_gone_at_once_deletes_none_until_the_person_says_so() {
    // Settings files do not make the notes seem few.
    let names: Vec<String> = (0..60)
        .map(|n| format!("n{n}.md"))
        .chain((0..200).map(|n| format!(".obsidian/plugins/{n}.json")))
        .collect();
    let files: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), n.as_str())).collect();
    let world = World::new(&files).await;
    let (mut laptop, mut desktop) = (world.computer("laptop"), world.computer("desktop"));
    for name in &names[..30] {
        std::fs::remove_file(laptop.dir().join(name)).unwrap();
    }
    assert_eq!(
        laptop.stopped().await,
        FolderSyncProblem::ManyGone {
            count: 30,
            on_github: false
        }
    );
    assert_eq!(world.on_github().len(), 260);
    // A yes to 30 on GitHub is no yes to 31, nor to any in the folder.
    let yes = |on_github, in_folder| MayDelete {
        on_github,
        in_folder,
    };
    std::fs::remove_file(laptop.dir().join(&names[30])).unwrap();
    for no in [yes(30, 0), yes(0, 60)] {
        laptop.folder.may_delete = no;
        assert_eq!(
            laptop.stopped().await,
            FolderSyncProblem::ManyGone {
                count: 31,
                on_github: false
            }
        );
    }
    assert_eq!(world.on_github().len(), 260);
    laptop.folder.may_delete = yes(31, 0);
    laptop.synced().await;
    assert_eq!(world.on_github().len(), 229);
    // Nor on the other computer, which did not say so.
    desktop.folder.may_delete = yes(60, 0);
    assert_eq!(
        desktop.stopped().await,
        FolderSyncProblem::ManyGone {
            count: 31,
            on_github: true
        }
    );
    // Many gone on both sides takes a yes to each.
    for name in &names[31..60] {
        std::fs::remove_file(desktop.dir().join(name)).unwrap();
    }
    desktop.folder.may_delete = yes(29, 0);
    assert!(matches!(
        desktop.stopped().await,
        FolderSyncProblem::ManyGone {
            on_github: true,
            ..
        }
    ));
    desktop.folder.may_delete = yes(29, 31);
    desktop.synced().await;
    assert_eq!(world.on_github().len(), 200);
    // Every note of a small folder is many.
    let small = World::new(&[("a.md", "one"), ("b.md", "two")]).await;
    let laptop = small.computer("laptop");
    for name in ["a.md", "b.md"] {
        std::fs::remove_file(laptop.dir().join(name)).unwrap();
    }
    assert!(matches!(
        laptop.stopped().await,
        FolderSyncProblem::ManyGone { count: 2, .. }
    ));
}

#[tokio::test]
async fn ux_sign_3_nothing_is_sent_unless_github_says_private_each_time() {
    let world = World::new(&[("a.md", "one")]).await;
    let laptop = world.computer("laptop");
    laptop.put("a.md", "two");
    let head = world.head();
    world.visibility("public");
    assert_eq!(laptop.stopped().await, FolderSyncProblem::NotPrivate);
    world
        .fake
        .on("GET /api/repos/alex/journal", vec![(404, json!({}))]);
    assert_eq!(laptop.stopped().await, FolderSyncProblem::NotAllowed);
    // Made public between the first look and the sending.
    world.fake.on(
        "GET /api/repos/alex/journal",
        vec![(200, about("private")), (200, about("public"))],
    );
    assert_eq!(laptop.stopped().await, FolderSyncProblem::NotPrivate);
    assert_eq!(world.head(), head);
    world.visibility("private");
    laptop.synced().await;
    assert_ne!(world.head(), head);
}

#[tokio::test]
async fn ux_sign_9_nothing_is_sent_once_it_was_stopped_on_the_way() {
    let world = World::new(&[("a.md", "one")]).await;
    let laptop = world.computer("laptop");
    laptop.put("a.md", "two");
    let head = world.head();
    assert!(matches!(laptop.sync_while(&|| false).await, Pass::Later(_)));
    assert_eq!(world.head(), head);
    assert_eq!(laptop.read("a.md").as_deref(), Some("two"));
    // Connected again, it goes on.
    laptop.synced().await;
    assert_ne!(world.head(), head);
}

#[tokio::test]
async fn a_push_address_that_points_elsewhere_is_not_used() {
    let world = World::new(&[("a.md", "one")]).await;
    let laptop = world.computer("laptop");
    let other = world.root.path().join("other.git");
    git(
        world.root.path(),
        &["init", "-q", "--bare", other.to_str().unwrap()],
    );
    let other = other.to_str().unwrap();
    git(
        laptop.dir(),
        &["remote", "set-url", "--push", "origin", other],
    );
    let root = world.root.path().to_str().unwrap();
    // Git's own rewriting of addresses, for all and for pushes.
    git(
        laptop.dir(),
        &["config", &format!("url.{other}.insteadOf"), root],
    );
    git(
        laptop.dir(),
        &[
            "config",
            &format!("url.{other}.pushInsteadOf"),
            &world.url()[..root.len() + 4],
        ],
    );
    laptop.put("a.md", "two");
    assert_eq!(laptop.synced().await, (1, 0));
    assert_eq!(world.on_github(), vec!["a.md: two"]);
    assert_eq!(git(Path::new(other), &["for-each-ref"]), "");
    // A folder that belongs to another repository now is left alone.
    git(
        laptop.dir(),
        &[
            "remote",
            "set-url",
            "origin",
            "git@github.com:alex/other.git",
        ],
    );
    assert_eq!(laptop.stopped().await, FolderSyncProblem::PointsElsewhere);
}

#[tokio::test]
async fn the_folders_hooks_do_not_run_and_the_token_is_in_no_file() {
    let world = World::new(&[("a.md", "one")]).await;
    let laptop = world.computer("laptop");
    for hook in ["pre-push", "reference-transaction", "post-index-change"] {
        let path = laptop.dir().join(".git/hooks").join(hook);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            format!("#!/bin/sh\necho ran > ../ran-{hook}\nexit 1\n"),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    laptop.put("a.md", "two");
    laptop.synced().await;
    let kept = Command::new("grep")
        .args(["-r", "-l", "ghu_"])
        .arg(laptop.dir())
        .output();
    if let Ok(kept) = kept {
        assert!(kept.stdout.is_empty());
    }
    assert!(!std::fs::read_dir(world.root.path())
        .unwrap()
        .any(|entry| entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with("ran-")));
}

#[tokio::test]
async fn ux_sign_4_folders_wenlan_must_not_touch_say_why() {
    use FolderSyncProblem::*;
    type Break = fn(&Path);
    let cases: [(Break, FolderSyncProblem); 12] = [
        (
            |dir| {
                put(
                    dir,
                    ".obsidian/community-plugins.json",
                    r#"["obsidian-git"]"#,
                )
            },
            ObsidianGit,
        ),
        (
            |dir| {
                git(dir, &["checkout", "-q", "--detach"]);
            },
            NoBranch,
        ),
        (
            |dir| {
                put(dir, "a.md", "staged");
                git(dir, &["add", "a.md"]);
            },
            StagedChanges,
        ),
        (
            |dir| std::fs::write(dir.join(".git/MERGE_HEAD"), "x").unwrap(),
            MergeOpen,
        ),
        (
            |dir| {
                put(dir, ".gitattributes", "*.png filter=lfs diff=lfs");
                git(dir, &["add", ".gitattributes"]);
                git(dir, &["commit", "-q", "-m", "x"]);
            },
            NotSupported,
        ),
        (
            |dir| {
                put(dir, ".git/info/attributes", "*.png filter=lfs");
                put(dir, "photo.png", "x");
            },
            NotSupported,
        ),
        (
            |dir| {
                git(dir, &["update-index", "--skip-worktree", "a.md"]);
                put(dir, "a.md", "kept to this computer");
            },
            NotSupported,
        ),
        (
            |dir| {
                git(dir, &["init", "-q", "empty"]);
                put(dir, "empty/a.md", "x");
            },
            NotSupported,
        ),
        (
            |dir| {
                git(
                    dir,
                    &["checkout", "-q", "-b", "draft", "--track", "origin/main"],
                );
            },
            OtherBranch,
        ),
        (
            |dir| {
                git(dir, &["init", "-q", "inner"]);
                put(dir, "inner/a.md", "x");
                git(&dir.join("inner"), &["add", "-A"]);
                git(&dir.join("inner"), &["commit", "-q", "-m", "x"]);
            },
            NotSupported,
        ),
        (
            |dir| {
                git(dir, &["checkout", "-q", "--orphan", "fresh"]);
                git(dir, &["rm", "-rq", "--cached", "."]);
            },
            NothingSavedYet,
        ),
        (
            |dir| {
                let file = std::fs::File::create(dir.join("film.mov")).unwrap();
                file.set_len(LARGEST_FILE + 1).unwrap();
                file.set_modified(SystemTime::now() - Duration::from_secs(60))
                    .unwrap();
            },
            TooLarge {
                file: "film.mov".into(),
            },
        ),
    ];
    let world = World::new(&[("a.md", "one")]).await;
    let head = world.head();
    for (number, (broken, expected)) in cases.into_iter().enumerate() {
        let computer = world.computer(&format!("case{number}"));
        broken(computer.dir());
        let before = git(computer.dir(), &["status", "--porcelain"]);
        assert_eq!(computer.sync().await, Pass::Stopped(expected), "{number}");
        assert_eq!(git(computer.dir(), &["status", "--porcelain"]), before);
    }
    assert_eq!(world.head(), head);
    // A folder inside a repository would send the rest of it along.
    let mut inside = world.computer("inside");
    std::fs::create_dir(inside.dir().join("notes")).unwrap();
    inside.folder.path.push("notes");
    assert_eq!(inside.sync().await, Pass::Stopped(NotARepository));
    inside.folder.path = world.root.path().join("data");
    assert_eq!(inside.sync().await, Pass::Stopped(NotARepository));
}

/// The notes would become part of the library's own files.
#[tokio::test]
async fn ux_sign_9_a_notes_folder_is_not_kept_where_the_library_is() {
    let world = World::new(&[("README.md", "notes")]).await;
    let (laptop, desktop) = (world.computer("laptop"), world.computer("desktop"));
    let library = format!("{}/{}", library::SYNC_DATA, crate::shared_space::SPACE_FILE);
    desktop.put(&library, "{}");
    git(desktop.dir(), &["add", "."]);
    git(desktop.dir(), &["commit", "-qm", "library"]);
    git(desktop.dir(), &["push", "-q", &world.url(), "main"]);
    let head = world.head();

    laptop.put("plan.md", "April");
    assert_eq!(laptop.stopped().await, FolderSyncProblem::HoldsLibrary);
    assert_eq!(laptop.read(&library), None);
    assert_eq!(world.head(), head);
}

#[tokio::test]
async fn offline_or_mid_edit_waits_and_changes_nothing() {
    let world = World::new(&[("a.md", "one")]).await;
    let mut laptop = world.computer("laptop");
    std::fs::write(laptop.dir().join("a.md"), "being written").unwrap();
    let before = laptop.state();
    assert!(matches!(laptop.sync().await, Pass::Busy(_)));
    laptop.url = world.root.path().join("nowhere").to_str().unwrap().into();
    laptop.put("a.md", "two");
    assert!(matches!(laptop.sync().await, Pass::Failed(_)));
    assert_eq!(laptop.state(), before);
    laptop.url = world.url();
    assert_eq!(laptop.synced().await, (1, 0));
}

fn refuse_all(hook: &Path) {
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(
        hook,
        "#!/bin/sh\necho 'GH013: a key in key.md' >&2\nexit 1\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

#[tokio::test]
async fn a_push_github_refuses_leaves_nothing_behind() {
    let world = World::new(&[("a.md", "one")]).await;
    let laptop = world.computer("laptop");
    let hook = PathBuf::from(world.url()).join("hooks/pre-receive");
    refuse_all(&hook);
    laptop.put("key.md", "secret");
    // `plain_git` turns hooks off with `-c`, which the other side's Git does
    // not see.
    match laptop.stopped().await {
        FolderSyncProblem::SendRefused { said } => assert!(said.contains("GH013"), "{said}"),
        other => panic!("{other:?}"),
    }
    // Once the key is out of the note, no commit holds it.
    std::fs::remove_file(hook).unwrap();
    laptop.put("key.md", "no key");
    laptop.synced().await;
    let all = git(&PathBuf::from(world.url()), &["log", "-p", "main"]);
    assert!(!all.contains("+secret"), "{all}");
}

/// A pass cut off at each step is finished by the next one, and nothing of
/// either side is lost or taken back.
#[tokio::test]
async fn ux_sign_4_a_pass_cut_off_anywhere_is_finished_by_the_next() {
    for cut in 0..5 {
        let world = World::new(&[("a.md", "one"), ("b.md", "two"), ("c.md", "three")]).await;
        let (laptop, desktop) = (world.computer("laptop"), world.computer("desktop"));
        desktop.put("a.md", "desktop");
        desktop.put("new.md", "desktop");
        desktop.synced().await;
        laptop.put("b.md", "laptop");

        let here = Here::look(&laptop.folder).unwrap_or_else(|_| panic!("fit"));
        let github = GitHub {
            url: laptop.url.clone(),
            token: "x".into(),
        };
        let plan = here
            .plan(&github, MayDelete::default())
            .unwrap_or_else(|_| panic!("plan"));
        let ok = |step: Result<String, End>| {
            step.unwrap_or_else(|_| panic!("step"));
        };
        // The steps of `carry_out`, up to the cut.
        ok(here.run(&["update-ref", &here.sent, &plan.ours]));
        here.push(&github, &plan.result)
            .unwrap_or_else(|_| panic!("push"));
        if cut > 0 {
            let mark = format!("{} {}", plan.ours, plan.result);
            std::fs::write(here.git_dir.join(MARK), mark).unwrap();
            std::fs::write(here.git_dir.join("index.lock"), LOCKED).unwrap();
            ok(here.run(&["update-ref", &here.branch, &plan.ours, &plan.head]));
        }
        if cut == 4 {
            // Killed inside the checkout: one file is half there, one not at
            // all, and Git's own lock stays behind.
            std::fs::write(laptop.dir().join("a.md"), "desk").unwrap();
            std::fs::write(here.git_dir.join("wenlan-index.lock"), "").unwrap();
        } else if cut > 1 {
            ok(here.run(&["read-tree", "-m", "-u", &plan.ours, &plan.result]));
        }
        if cut == 3 {
            ok(here.run(&["update-ref", &here.branch, &plan.result, &plan.ours]));
        }
        for name in ["a.md", "new.md"] {
            if laptop.dir().join(name).exists() {
                a_minute_ago(&laptop.dir().join(name));
            }
        }
        // The person goes on writing meanwhile, also in what was sent.
        laptop.put("b.md", "laptop, later");
        laptop.put("c.md", "laptop, later");
        if cut == 1 || cut == 4 {
            // What it puts back is new, so it looks again in a while.
            assert!(matches!(laptop.sync().await, Pass::Busy(_)));
            for name in ["a.md", "new.md"] {
                a_minute_ago(&laptop.dir().join(name));
            }
        }
        laptop.synced().await;
        desktop.synced().await;
        for computer in [&laptop, &desktop] {
            assert_eq!(computer.read("a.md").as_deref(), Some("desktop"), "{cut}");
            assert_eq!(computer.read("new.md").as_deref(), Some("desktop"));
            assert_eq!(computer.read("b.md").as_deref(), Some("laptop, later"));
            assert_eq!(computer.read("c.md").as_deref(), Some("laptop, later"));
            computer.is_tidy();
        }
    }
}

#[tokio::test]
async fn an_edit_made_while_sending_is_kept_and_sent_next() {
    let world = World::new(&[("a.md", "one"), ("b.md", "two")]).await;
    let (laptop, desktop) = (world.computer("laptop"), world.computer("desktop"));
    desktop.put("a.md", "desktop");
    desktop.synced().await;
    laptop.put("b.md", "laptop");
    let here = Here::look(&laptop.folder).unwrap_or_else(|_| panic!("fit"));
    let github = GitHub {
        url: laptop.url.clone(),
        token: "x".into(),
    };
    let plan = here
        .plan(&github, MayDelete::default())
        .unwrap_or_else(|_| panic!("plan"));
    laptop.put("a.md", "typed meanwhile");
    assert!(matches!(here.carry_out(&github, plan), Err(End::Failed(_))));
    assert_eq!(laptop.read("a.md").as_deref(), Some("typed meanwhile"));
    // Both sides changed it now, so both are kept.
    a_minute_ago(&laptop.dir().join("a.md"));
    let Pass::Same { kept, .. } = laptop.sync().await else {
        panic!("not the same");
    };
    assert_eq!(laptop.read("a.md").as_deref(), Some("desktop"));
    assert_eq!(laptop.read(&kept[0]).as_deref(), Some("typed meanwhile"));
}

#[tokio::test]
async fn names_this_computer_cannot_keep_apart_are_not_brought_in() {
    let world = World::new(&[("note.md", "one")]).await;
    let (laptop, desktop) = (world.computer("laptop"), world.computer("desktop"));
    // As Git sets it on a Mac or Windows disk.
    git(desktop.dir(), &["config", "core.ignoreCase", "true"]);
    laptop.put("Note.md", "another");
    if laptop.read("note.md").as_deref() != Some("one") {
        return; // This disk cannot hold both, so the case cannot be made.
    }
    laptop.synced().await;
    assert_eq!(
        desktop.stopped().await,
        FolderSyncProblem::SameName {
            files: vec!["note.md".into()]
        }
    );
}

#[tokio::test]
async fn a_branch_github_does_not_have_yet_is_made_there() {
    let world = World::new(&[("a.md", "one")]).await;
    let laptop = world.computer("laptop");
    git(laptop.dir(), &["checkout", "-q", "-b", "notes"]);
    laptop.put("b.md", "two");
    assert_eq!(laptop.synced().await, (2, 0));
    let bare = PathBuf::from(world.url());
    assert_eq!(git(&bare, &["show", "notes:b.md"]), "two");
}

/// Someone took a commit back on GitHub, such as one that held a secret.
#[tokio::test]
async fn what_was_taken_back_on_github_is_not_sent_again() {
    let world = World::new(&[("a.md", "one")]).await;
    let laptop = world.computer("laptop");
    let start = world.head();
    laptop.put("a.md", "a secret");
    laptop.synced().await;
    let bare = PathBuf::from(world.url());
    git(&bare, &["update-ref", "refs/heads/main", &start]);
    for _ in 0..2 {
        assert_eq!(laptop.stopped().await, FolderSyncProblem::TakenBackOnGithub);
        assert_eq!(world.head(), start);
    }
    // Settled by bringing the folder to what GitHub has.
    git(laptop.dir(), &["reset", "-q", "--hard", &start]);
    assert_eq!(laptop.synced().await, (0, 0));
    git(&bare, &["update-ref", "-d", "refs/heads/main"]);
    assert_eq!(laptop.stopped().await, FolderSyncProblem::TakenBackOnGithub);
}

#[tokio::test]
async fn an_ignored_file_where_github_has_a_folder_is_kept() {
    let world = World::new(&[("a.md", "one"), (".gitignore", "drafts\n")]).await;
    let (laptop, desktop) = (world.computer("laptop"), world.computer("desktop"));
    laptop.put("drafts", "only here");
    desktop.put("drafts/b.md", "two");
    git(desktop.dir(), &["add", "-f", "drafts/b.md"]);
    git(desktop.dir(), &["commit", "-q", "-m", "by hand"]);
    desktop.synced().await;
    assert_eq!(
        laptop.stopped().await,
        FolderSyncProblem::BothChanged {
            files: vec!["drafts/b.md".into()]
        }
    );
    assert_eq!(laptop.read("drafts").as_deref(), Some("only here"));
}

/// The push got there and its answer did not.
#[tokio::test]
async fn a_lost_answer_does_not_send_or_lose_anything_twice() {
    let world = World::new(&[("a.md", "one")]).await;
    let laptop = world.computer("laptop");
    laptop.put("a.md", "two");
    let here = Here::look(&laptop.folder).unwrap_or_else(|_| panic!("fit"));
    let mut github = GitHub {
        url: laptop.url.clone(),
        token: "x".into(),
    };
    let plan = here
        .plan(&github, MayDelete::default())
        .unwrap_or_else(|_| panic!("plan"));
    here.push(&github, &plan.result)
        .unwrap_or_else(|_| panic!("push"));
    github.url = world.root.path().join("gone").to_str().unwrap().into();
    assert!(matches!(here.carry_out(&github, plan), Err(End::Failed(_))));
    laptop.put("a.md", "three");
    assert_eq!(laptop.synced().await, (1, 0));
    assert_eq!(world.on_github(), vec!["a.md: three"]);
    laptop.is_tidy();
}

/// The person uses Git by hand while Wenlan sends.
#[tokio::test]
async fn git_by_hand_while_sending_is_left_as_it_is() {
    type ByHand = fn(&Path);
    let cases: [(ByHand, &str); 3] = [
        (
            |dir| {
                git(dir, &["add", "b.md"]);
            },
            "A  b.md",
        ),
        (
            |dir| {
                git(dir, &["checkout", "-q", "-b", "draft"]);
            },
            "?? b.md",
        ),
        (
            |dir| std::fs::write(dir.join(".git/index.lock"), "").unwrap(),
            "?? b.md",
        ),
    ];
    for (number, (by_hand, left)) in cases.into_iter().enumerate() {
        let world = World::new(&[("a.md", "one")]).await;
        let laptop = world.computer("laptop");
        laptop.put("a.md", "two");
        let here = Here::look(&laptop.folder).unwrap_or_else(|_| panic!("fit"));
        let github = GitHub {
            url: laptop.url.clone(),
            token: "x".into(),
        };
        let plan = here
            .plan(&github, MayDelete::default())
            .unwrap_or_else(|_| panic!("plan"));
        laptop.put("b.md", "by hand");
        by_hand(laptop.dir());
        assert!(here.carry_out(&github, plan).is_err(), "{number}");
        assert_eq!(world.on_github(), vec!["a.md: two"]);
        let status = git(laptop.dir(), &["status", "--porcelain"]);
        assert!(status.contains(left), "{number}: {status}");
        assert!(status.contains("M a.md"), "{number}: {status}");
    }
}

#[tokio::test]
async fn a_rule_that_could_win_over_the_address_stops_it() {
    let world = World::new(&[("a.md", "one")]).await;
    let laptop = world.computer("laptop");
    for rule in ["url.elsewhere.insteadOf", "url.else where.pushInsteadOf"] {
        git(laptop.dir(), &["config", rule, &world.url()]);
        assert_eq!(laptop.stopped().await, FolderSyncProblem::NotSupported);
        git(laptop.dir(), &["config", "--unset", rule]);
    }
}

/// A Mac or Windows disk holds one file for both names, so each pass would
/// take one for deleted or changed.
#[tokio::test]
async fn two_names_already_in_the_folder_that_this_disk_takes_for_one() {
    let world = World::new(&[("note.md", "one"), ("b.md", "two")]).await;
    let laptop = world.computer("laptop");
    // Put in by Git alone, as a Mac or Windows disk cannot hold both.
    let note = git(laptop.dir(), &["rev-parse", "HEAD:b.md"]);
    let entry = format!("100644,{note},Note.md");
    let both = ["-c", "core.ignoreCase=false", "update-index", "--add"];
    git(
        laptop.dir(),
        &[&both[..], &["--cacheinfo", &entry]].concat(),
    );
    git(laptop.dir(), &["commit", "-q", "-m", "by hand"]);
    git(laptop.dir(), &["config", "core.ignoreCase", "true"]);
    let names = git(laptop.dir(), &["ls-tree", "--name-only", "HEAD"]);
    assert_eq!(names.lines().count(), 3, "{names}");
    let head = world.head();
    assert!(matches!(
        laptop.stopped().await,
        FolderSyncProblem::SameName { .. }
    ));
    assert_eq!(world.head(), head);
}

/// A note GitHub refused, then ignored by the person, stays here.
#[tokio::test]
async fn a_note_ignored_after_a_stop_is_not_sent() {
    let world = World::new(&[("a.md", "one")]).await;
    let laptop = world.computer("laptop");
    let hook = PathBuf::from(world.url()).join("hooks/pre-receive");
    refuse_all(&hook);
    laptop.put("key.md", "secret");
    laptop.stopped().await;
    std::fs::remove_file(hook).unwrap();
    laptop.put(".gitignore", "key.md\n");
    laptop.put("a.md", "two");
    laptop.synced().await;
    assert_eq!(world.on_github(), vec!["a.md: two"]);
}

#[tokio::test]
async fn names_with_spaces_at_their_ends_go_both_ways() {
    if cfg!(windows) {
        return; // Windows takes no such names.
    }
    let world = World::new(&[("a.md", "one")]).await;
    let (laptop, desktop) = (world.computer("laptop"), world.computer("desktop"));
    laptop.put(" a.md", "led by a space");
    laptop.put("z.md ", "ended by one");
    assert_eq!(laptop.synced().await, (2, 0));
    assert_eq!(desktop.synced().await, (0, 2));
    assert_eq!(desktop.read(" a.md").as_deref(), Some("led by a space"));
    assert_eq!(desktop.read("z.md ").as_deref(), Some("ended by one"));
}

/// Notes the other branch does not have are not deleted on this one.
#[tokio::test]
async fn another_branch_checked_out_meanwhile_is_not_taken_for_edits() {
    let world = World::new(&[("a.md", "one")]).await;
    let laptop = world.computer("laptop");
    git(laptop.dir(), &["branch", "-q", "draft"]);
    laptop.put("b.md", "two");
    laptop.synced().await;
    let head = world.head();
    let here = Here::look(&laptop.folder).unwrap_or_else(|_| panic!("fit"));
    git(laptop.dir(), &["checkout", "-q", "draft"]);
    let github = GitHub {
        url: laptop.url.clone(),
        token: "x".into(),
    };
    assert!(matches!(
        here.plan(&github, MayDelete::default()),
        Err(End::Later(_))
    ));
    assert_eq!(world.head(), head);
    git(laptop.dir(), &["checkout", "-q", "main"]);
    laptop.synced().await;
    assert_eq!(laptop.read("b.md").as_deref(), Some("two"));
}

/// The first look at a computer that still has what was taken back.
#[tokio::test]
async fn what_was_taken_back_before_connecting_is_not_sent_again() {
    let world = World::new(&[("a.md", "one")]).await;
    let start = world.head();
    let laptop = world.computer("laptop");
    laptop.put("a.md", "a secret");
    laptop.synced().await;
    let desktop = world.computer("desktop");
    let bare = PathBuf::from(world.url());
    git(&bare, &["update-ref", "refs/heads/main", &start]);
    assert_eq!(
        desktop.stopped().await,
        FolderSyncProblem::TakenBackOnGithub
    );
    assert_eq!(world.head(), start);
}

/// Cut off with every file in place: what differs since is the person's.
#[tokio::test]
async fn an_edit_after_a_crash_is_not_undone() {
    let world = World::new(&[("a.md", "one"), ("b.md", "two")]).await;
    let (laptop, desktop) = (world.computer("laptop"), world.computer("desktop"));
    desktop.put("a.md", "one\ntwo\nthree");
    desktop.put("new.md", "new");
    desktop.synced().await;
    let before = git(laptop.dir(), &["rev-parse", "HEAD"]);
    laptop.synced().await;
    let after = git(laptop.dir(), &["rev-parse", "HEAD"]);
    std::fs::write(
        laptop.dir().join(".git").join(MARK),
        format!("{before} {after}"),
    )
    .unwrap();
    laptop.put("a.md", "one\n");
    std::fs::remove_file(laptop.dir().join("new.md")).unwrap();
    laptop.synced().await;
    assert_eq!(world.on_github(), vec!["a.md: one", "b.md: two"]);
}

#[tokio::test]
async fn a_settings_file_that_is_the_same_on_both_sides_already_is_no_change() {
    let world = World::new(&[("a.md", "one"), (".b", "one"), (".c", "one")]).await;
    let (laptop, desktop) = (world.computer("laptop"), world.computer("desktop"));
    laptop.put(".gitignore", "drafts\n");
    laptop.put(".b", "two");
    std::fs::remove_file(laptop.dir().join(".c")).unwrap();
    git(laptop.dir(), &["add", "-A"]);
    git(laptop.dir(), &["commit", "-q", "-m", "by hand"]);
    laptop.synced().await;
    desktop.put(".gitignore", "drafts\n");
    desktop.put(".b", "two");
    std::fs::remove_file(desktop.dir().join(".c")).unwrap();
    assert_eq!(desktop.synced().await, (0, 3));
    desktop.is_tidy();
}

#[tokio::test]
async fn a_pass_that_stops_each_time_leaves_one_commit() {
    let world = World::new(&[("a.md", "one")]).await;
    let laptop = world.computer("laptop");
    refuse_all(&PathBuf::from(world.url()).join("hooks/pre-receive"));
    laptop.put("a.md", "two");
    laptop.stopped().await;
    let made = git(laptop.dir(), &["rev-parse", MADE]);
    laptop.stopped().await;
    assert_eq!(git(laptop.dir(), &["rev-parse", MADE]), made);
}

/// Another branch checked out while Wenlan sends: back on the first one, what
/// was sent comes in and is not taken back.
#[tokio::test]
async fn another_branch_checked_out_while_sending_takes_nothing_back() {
    let world = World::new(&[("a.md", "one")]).await;
    let laptop = world.computer("laptop");
    laptop.put("a.md", "two");
    laptop.put("new.md", "new");
    let here = Here::look(&laptop.folder).unwrap_or_else(|_| panic!("fit"));
    let github = GitHub {
        url: laptop.url.clone(),
        token: "x".into(),
    };
    let plan = here
        .plan(&github, MayDelete::default())
        .unwrap_or_else(|_| panic!("plan"));
    git(laptop.dir(), &["checkout", "-q", "-b", "draft"]);
    assert!(here.carry_out(&github, plan).is_err());
    git(laptop.dir(), &["add", "-A"]);
    git(laptop.dir(), &["commit", "-q", "-m", "by hand"]);
    git(laptop.dir(), &["checkout", "-q", "main"]);
    a_minute_ago(&laptop.dir().join("a.md"));
    assert_eq!(laptop.synced().await, (0, 2));
    assert_eq!(world.on_github(), vec!["a.md: two", "new.md: new"]);
    assert_eq!(laptop.read("a.md").as_deref(), Some("two"));
}

/// Pushed by hand while Wenlan was stopped, and taken back since.
#[tokio::test]
async fn what_was_pushed_by_hand_and_taken_back_is_not_sent_again() {
    let world = World::new(&[("a.md", "one")]).await;
    let laptop = world.computer("laptop");
    laptop.synced().await;
    let start = world.head();
    laptop.put("a.md", "a secret");
    git(laptop.dir(), &["commit", "-q", "-am", "by hand"]);
    let bare = PathBuf::from(world.url());
    git(laptop.dir(), &["push", "-q", &world.url(), "main"]);
    let pushed = world.head();
    git(
        laptop.dir(),
        &["update-ref", "refs/remotes/origin/main", &pushed],
    );
    git(&bare, &["update-ref", "refs/heads/main", &start]);
    assert_eq!(laptop.stopped().await, FolderSyncProblem::TakenBackOnGithub);
    assert_eq!(world.head(), start);
}

/// Another program's Git may be at work in the person's own folder, however
/// old its lock is. Only Wenlan's own names are cleaned up there.
#[tokio::test]
async fn a_lock_in_the_persons_folder_stays_and_wenlans_own_goes() {
    let world = World::new(&[("a.md", "one")]).await;
    let laptop = world.computer("laptop");
    laptop.synced().await;
    let git_dir = laptop.dir().join(".git");
    let own = git_dir.join("refs/wenlan/sent/left.lock");
    let theirs = ["index.lock", "refs/heads/main.lock"].map(|name| git_dir.join(name));
    std::fs::create_dir_all(own.parent().unwrap()).unwrap();
    for lock in theirs.iter().chain([&own]) {
        std::fs::write(lock, "").unwrap();
        modified(lock, SystemTime::now() - Duration::from_secs(3600));
    }
    laptop.put("a.md", "two");
    assert!(Here::look(&laptop.folder).is_err());
    assert!(!own.exists());
    assert!(theirs.iter().all(|lock| lock.exists()));
}
