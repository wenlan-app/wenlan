// SPDX-License-Identifier: Apache-2.0
//! Two computers of one person, each with a library of its own, and GitHub as
//! a bare repository. Only GitHub's answer about the repository comes from a
//! stand-in.

use super::*;
use crate::db::MemoryDB;
use crate::github_sign_in::github_sign_in_test::{private_data_dir, signed_in, FakeGithub};
use crate::shared_space::{self, Scope, SyncTarget};
use serde_json::json;
use wenlan_types::requests::{CreateConceptRequest, UpdatePageRequest};

const REPO: &str = "alex/wenlan";

struct World {
    root: tempfile::TempDir,
    fake: FakeGithub,
    sign_in: Arc<GithubSignIn>,
}

struct Computer<'a> {
    world: &'a World,
    data: PathBuf,
    db: MemoryDB,
    /// Where its pages are files, for the tests that need them.
    pages: Option<PathBuf>,
}

fn git(dir: &Path, args: &[&str]) -> String {
    let mut command = plain_git(dir);
    command
        .args(["-c", "user.name=Alex", "-c", "user.email=alex@example.com"])
        .args(args);
    printed(command, args[0]).unwrap().trim().to_owned()
}

impl World {
    /// A new, empty, private repository.
    async fn new() -> Self {
        let root = private_data_dir();
        git(
            root.path(),
            &["init", "-q", "--bare", "-b", "main", "github.git"],
        );
        let fake = FakeGithub::start();
        let sign_in = signed_in(&fake, root.path(), 28_800).await;
        let world = Self {
            root,
            fake,
            sign_in,
        };
        world.visibility("private");
        world
    }

    fn visibility(&self, visibility: &str) {
        let about = json!({"full_name": REPO, "private": visibility != "public",
            "visibility": visibility});
        self.fake
            .on("GET /api/repos/alex/wenlan", vec![(200, about)]);
    }

    fn bare(&self) -> PathBuf {
        self.root.path().join("github.git")
    }

    fn url(&self) -> String {
        self.bare().to_str().unwrap().to_owned()
    }

    /// The person puts these files there by hand.
    fn holds(&self, files: &[(&str, &str)]) {
        let seed = tempfile::tempdir().unwrap();
        git(seed.path(), &["init", "-q", "-b", "main"]);
        for (name, text) in files {
            std::fs::write(seed.path().join(name), text).unwrap();
        }
        git(seed.path(), &["add", "-A"]);
        git(seed.path(), &["commit", "-q", "-m", "start"]);
        git(seed.path(), &["push", "-q", &self.url(), "main"]);
    }

    fn on_github(&self) -> Vec<String> {
        let names = git(
            &self.bare(),
            &["ls-tree", "-r", "-z", "--name-only", "main"],
        );
        let names = names.split('\0').filter(|name| !name.is_empty());
        names.map(str::to_owned).collect()
    }

    fn text(&self, name: &str) -> String {
        git(&self.bare(), &["show", &format!("main:{name}")])
    }

    async fn computer(&self, name: &str) -> Computer<'_> {
        let data = self.root.path().join(name);
        std::fs::create_dir(&data).unwrap();
        let db = MemoryDB::new(
            &data.join("wenlan.db"),
            Arc::new(crate::events::NoopEmitter),
        )
        .await
        .unwrap();
        db.create_space("Trips", None, false).await.unwrap();
        Computer {
            world: self,
            data,
            db,
            pages: None,
        }
    }
}

impl Computer<'_> {
    async fn prepare(&self) -> Result<PathBuf, End> {
        prepare_from(
            &self.data,
            REPO,
            Which::Here,
            &self.world.sign_in,
            self.world.url(),
        )
        .await
    }

    fn folder(&self) -> PathBuf {
        folder_for(&self.data, REPO).unwrap()
    }

    async fn pass(&self) -> Pass {
        self.pass_over(Which::Here).await
    }

    async fn pass_over(&self, which: Which) -> Pass {
        let none = MayDelete::default();
        let (sign_in, url) = (&self.world.sign_in, self.world.url());
        ended(sync_from(&self.data, REPO, none, which, sign_in, url, &|| true).await)
    }

    async fn library(&self) {
        let settings = self.data.join(shared_space::SETTINGS_FILE);
        let met = shared_space::meet(&self.db, &settings, &self.folder(), Default::default()).await;
        met.unwrap();
        Box::pin(shared_space::sync_space(
            &self.db,
            SyncTarget {
                scope: &Scope::Library,
                folder: &self.folder(),
                member_name: "Alex",
                settings_path: &self.data.join(shared_space::SETTINGS_FILE),
                knowledge_path: self.pages.as_deref(),
                member_id: None,
                host: None,
                rules_edit_proposals: &[],
            },
        ))
        .await
        .unwrap();
    }

    /// The person brings the library here and the one on GitHub together.
    async fn says_yes(&self) {
        let pass = self.pass().await;
        assert!(matches!(pass, Pass::Same { .. }), "{pass:?}");
        let (settings, folder) = (self.data.join(shared_space::SETTINGS_FILE), self.folder());
        let two =
            shared_space::two_libraries(&self.db, &settings, &folder, Default::default()).await;
        let library = two.unwrap().expect("they never met").library;
        shared_space::agree_to_library(&settings, &folder, &library)
            .await
            .unwrap();
    }

    /// What the daemon does by itself: take in, compare, send.
    async fn sync(&self) {
        for _ in 0..2 {
            let pass = self.pass().await;
            assert!(matches!(pass, Pass::Same { .. }), "{pass:?}");
            self.library().await;
        }
        let pass = self.pass().await;
        assert!(matches!(pass, Pass::Same { .. }), "{pass:?}");
    }

    async fn write(&self, title: &str, text: &str) -> String {
        let page = CreateConceptRequest {
            title: title.into(),
            content: text.into(),
            summary: None,
            entity_id: None,
            space: "Trips".to_string().into(),
            source_memory_ids: Vec::new(),
            creation_kind: Some("authored".into()),
            workspace: None,
        };
        let page = crate::post_write::create_page(&self.db, page, "unknown", None);
        page.await.unwrap().id
    }

    async fn delete_for_good(&self, id: &str) {
        let audit = crate::db::PageRemovalAudit {
            agent: "person",
            title: "",
        };
        self.db.delete_page_recorded(id, Some(audit)).await.unwrap();
    }

    async fn edit(&self, id: &str, text: &str) {
        let edit = UpdatePageRequest {
            content: text.into(),
            source_memory_ids: Vec::new(),
            expected_version: None,
            caller_id: None,
            operation_id: None,
        };
        crate::post_write::update_page_preserving_sources(&self.db, id, edit, "manual_edit", None)
            .await
            .unwrap();
    }

    async fn remember(&self, id: &str, text: &str) {
        let memory = crate::sources::RawDocument {
            source: "memory".into(),
            source_id: id.into(),
            content: text.into(),
            memory_type: Some("fact".into()),
            ..Default::default()
        };
        self.db.upsert_documents(vec![memory]).await.unwrap();
    }

    async fn remembers(&self, id: &str) -> bool {
        self.db.get_memory_detail(id).await.unwrap().is_some()
    }

    async fn read(&self, id: &str) -> Option<String> {
        let page = self.db.get_page(id).await.unwrap()?;
        Some(page.content)
    }

    fn computers(&self) -> usize {
        let file = shared_space::read_space_file(&self.folder().join(SYNC_DATA));
        file.unwrap().unwrap().devices.len()
    }
}

#[tokio::test]
async fn ux_sign_9_the_library_is_there_on_the_second_computer() {
    let world = World::new().await;
    let laptop = world.computer("laptop").await;
    let plan = laptop.write("Japan", "Tokyo first.").await;
    laptop.prepare().await.unwrap();
    assert!(
        git(&world.bare(), &["for-each-ref"]).is_empty(),
        "preparing sends nothing"
    );
    laptop.sync().await;

    // What the person finds on GitHub.
    assert_eq!(world.text(README), README_TEXT.trim());
    assert!(world.text("Pages/Trips/Japan.md").contains("Tokyo first."));
    let tops: BTreeSet<String> = world
        .on_github()
        .iter()
        .map(|name| name.split('/').next().unwrap().to_owned())
        .collect();
    assert_eq!(
        tops.into_iter().collect::<Vec<_>>(),
        [PAGES, README, SYNC_DATA]
    );

    // The desktop already has a page of its own; both end with both.
    let desktop = world.computer("desktop").await;
    let recipe = desktop.write("Bread", "Flour, water, salt.").await;
    desktop.prepare().await.unwrap();
    desktop.says_yes().await;
    desktop.sync().await;
    laptop.sync().await;
    assert_eq!(desktop.read(&plan).await.as_deref(), Some("Tokyo first."));
    assert_eq!(
        laptop.read(&recipe).await.as_deref(),
        Some("Flour, water, salt.")
    );
    assert_eq!((laptop.computers(), desktop.computers()), (2, 2));

    // Nothing to do is nothing done.
    let head = git(&world.bare(), &["rev-parse", "main"]);
    laptop.sync().await;
    desktop.sync().await;
    assert_eq!(git(&world.bare(), &["rev-parse", "main"]), head);

    // Connecting again finds the copy.
    assert_eq!(laptop.prepare().await.unwrap(), laptop.folder());
}

#[tokio::test]
async fn ux_sign_9_edits_on_both_computers_come_together() {
    let world = World::new().await;
    let laptop = world.computer("laptop").await;
    let desktop = world.computer("desktop").await;
    // Both start before either has sent anything.
    laptop.prepare().await.unwrap();
    desktop.prepare().await.unwrap();
    let plan = laptop.write("Japan", "Tokyo.\n\nBook the hotel.").await;
    let bread = desktop.write("Bread", "Flour.").await;
    laptop.library().await;
    desktop.library().await;
    laptop.sync().await;
    // The second one stops, and starts again from what GitHub has when the
    // person asks for it.
    assert_eq!(
        desktop.pass().await,
        Pass::Stopped(FolderSyncProblem::TakenBackOnGithub)
    );
    let pass = desktop.pass_over(Which::New).await;
    assert!(matches!(pass, Pass::Same { .. }), "{pass:?}");
    desktop.says_yes().await;
    desktop.sync().await;
    laptop.sync().await;
    assert_eq!(laptop.read(&bread).await.as_deref(), Some("Flour."));
    assert_eq!((laptop.computers(), desktop.computers()), (2, 2));

    laptop.edit(&plan, "Kyoto.\n\nBook the hotel.").await;
    desktop.edit(&plan, "Tokyo.\n\nThe hotel is booked.").await;
    laptop.library().await;
    desktop.library().await;
    laptop.sync().await;
    // The computer whose edit is the older puts the two together.
    for _ in 0..2 {
        desktop.sync().await;
        laptop.sync().await;
    }
    for computer in [&laptop, &desktop] {
        assert_eq!(
            computer.read(&plan).await.as_deref(),
            Some("Kyoto.\n\nThe hotel is booked.")
        );
    }
}

#[tokio::test]
async fn ux_sign_9_only_a_private_repository_of_its_own_is_used() {
    let world = World::new().await;
    let laptop = world.computer("laptop").await;
    let refused = |end| match end {
        Err(End::Stopped(problem)) => problem,
        other => panic!("{other:?}"),
    };
    world.visibility("public");
    assert_eq!(
        refused(laptop.prepare().await),
        FolderSyncProblem::NotPrivate
    );
    world.visibility("private");
    world.holds(&[("README.md", "my site"), ("index.html", "<html>")]);
    assert_eq!(
        refused(laptop.prepare().await),
        FolderSyncProblem::HoldsOtherFiles
    );
    // Nothing is left behind.
    let beside = laptop.folder().parent().unwrap().to_owned();
    assert_eq!(std::fs::read_dir(beside).unwrap().count(), 0);

    // What GitHub's own page for a new repository adds is fine, and stays.
    let world = World::new().await;
    world.holds(&[("README.md", "wenlan")]);
    let laptop = world.computer("laptop").await;
    laptop.prepare().await.unwrap();
    laptop.sync().await;
    assert_eq!(world.text(README), "wenlan");

    // Made public later: nothing more is sent.
    world.visibility("public");
    laptop.write("Japan", "Tokyo first.").await;
    laptop.library().await;
    assert_eq!(
        laptop.pass().await,
        Pass::Stopped(FolderSyncProblem::NotPrivate)
    );
    assert!(!world.on_github().iter().any(|name| name.contains("Japan")));
}

#[tokio::test]
async fn ux_sign_4_a_lost_copy_deletes_nothing_on_github() {
    let world = World::new().await;
    let laptop = world.computer("laptop").await;
    laptop.write("Japan", "Tokyo first.").await;
    laptop.write("Bread", "Flour.").await;
    laptop.prepare().await.unwrap();
    laptop.sync().await;
    let before = world.on_github();
    for lost in [SYNC_DATA, ".git", ""] {
        std::fs::remove_dir_all(laptop.folder().join(lost)).unwrap();
        laptop.sync().await;
        assert_eq!(world.on_github(), before, "{lost:?}");
        assert!(laptop.folder().join(SYNC_DATA).join(SPACE_FILE).exists());
    }
    let before = laptop.folder().with_file_name(".before-wenlan");
    assert!(before.is_dir(), "what was there is kept once");
}

/// Leave a file as a power cut can: there, and empty.
fn cut(file: &Path) {
    assert!(file.exists(), "{}", file.display());
    // Git writes its objects read-only.
    let _ = std::fs::remove_file(file);
    std::fs::write(file, "").unwrap();
}

fn files(folder: &Path) -> std::collections::BTreeSet<PathBuf> {
    let mut found = std::collections::BTreeSet::new();
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(files(&path));
        } else {
            found.insert(path);
        }
    }
    found
}

/// Nobody else uses this copy, so nobody could settle it there.
#[tokio::test]
async fn ux_sign_9_a_copy_a_power_cut_broke_is_made_again() {
    let world = World::new().await;
    let laptop = world.computer("laptop").await;
    let plan = laptop.write("Japan", "Day 0.").await;
    laptop.sync().await;
    let git_dir = laptop.folder().join(".git");
    let object = |name: &str| {
        let sha = git(&laptop.folder(), &["rev-parse", name]);
        format!("objects/{}/{}", &sha[..2], &sha[2..])
    };
    for (day, broken) in [
        "HEAD",
        "HEAD^{tree}",
        "main",
        "head",
        "config",
        "index",
        INDEX,
    ]
    .into_iter()
    .enumerate()
    {
        laptop.edit(&plan, &format!("Day {day}, sent.")).await;
        laptop.sync().await;
        // Not sent yet when the power goes.
        laptop.edit(&plan, &format!("Day {day}, here.")).await;
        laptop.library().await;
        cut(&git_dir.join(match broken {
            "HEAD" | "HEAD^{tree}" => object(broken),
            "main" => "refs/heads/main".into(),
            "head" => "HEAD".into(),
            name => name.into(),
        }));
        // Wenlan's own index is made again by the pass after.
        if broken == INDEX {
            laptop.pass().await;
        }
        laptop.sync().await;
        let sent = world.text("Pages/Trips/Japan.md");
        assert!(
            sent.contains(&format!("Day {day}, here.")),
            "{broken}: {sent}"
        );
    }
}

#[tokio::test]
async fn ux_sign_9_a_lock_left_by_a_power_cut_stops_nothing() {
    let world = World::new().await;
    let laptop = world.computer("laptop").await;
    let plan = laptop.write("Japan", "Day 0.").await;
    laptop.sync().await;
    let git_dir = laptop.folder().join(".git");
    let long_ago = SystemTime::now() - Duration::from_secs(120);
    let folder = Folder {
        path: laptop.folder(),
        holds: Holds::Library,
        repository: REPO.into(),
        may_delete: MayDelete::default(),
    };
    let own = Here::look(&folder).unwrap();
    for lock in [
        "index",
        "HEAD",
        "packed-refs",
        "refs/heads/main",
        &own.sent,
        MADE,
    ] {
        laptop.edit(&plan, &format!("After {lock}.")).await;
        laptop.library().await;
        let path = git_dir.join(format!("{lock}.lock"));
        // Git takes an empty folder of names away.
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let file = std::fs::File::create(&path).unwrap();
        // Another Git command may still be running.
        let pass = laptop.pass().await;
        assert!(matches!(pass, Pass::Failed(_)), "{lock}: {pass:?}");
        assert!(path.exists(), "{lock}");
        file.set_modified(long_ago).unwrap();
        laptop.sync().await;
        let sent = world.text("Pages/Trips/Japan.md");
        assert!(sent.contains(&format!("After {lock}.")), "{sent}");
    }
    // A name of Wenlan's own that the power cut left empty.
    for name in [&own.sent, &own.theirs, MADE] {
        let path = git_dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "").unwrap();
    }
    laptop.edit(&plan, "After all.").await;
    laptop.sync().await;
    assert!(world.text("Pages/Trips/Japan.md").contains("After all."));
}

/// Git 2.54 finds damage in an empty lock, and the whole copy was fetched again.
#[tokio::test]
async fn ux_sign_9_a_lock_in_the_way_is_no_damage() {
    let world = World::new().await;
    let laptop = world.computer("laptop").await;
    let plan = laptop.write("Japan", "Day 0.").await;
    laptop.sync().await;
    laptop.edit(&plan, "Day 1.").await;
    laptop.sync().await;
    let folder = laptop.folder();
    let lock = folder.join(".git/refs/heads/main.lock");
    std::fs::write(&lock, "").unwrap();
    let broken = || {
        let said = "git update-ref: fatal: update_ref failed for ref 'refs/heads/main': cannot \
                    lock ref 'refs/heads/main': Unable to create \
                    '/x/.git/refs/heads/main.lock': File exists.";
        is_broken(&folder, &End::Failed(said.into()))
    };
    assert!(!broken());
    // A page that is damaged too is still found.
    let names = git(&folder, &["ls-tree", "-r", "--name-only", "HEAD~1"]);
    let path = names.lines().find(|path| path.ends_with(".wlv")).unwrap();
    let sha = git(&folder, &["rev-parse", &format!("HEAD:{path}")]);
    let object = folder.join(format!(".git/objects/{}/{}", &sha[..2], &sha[2..]));
    let whole = std::fs::read(&object).unwrap();
    std::fs::remove_file(&object).unwrap();
    assert!(broken(), "gone");
    std::fs::write(&object, &whole[..whole.len() / 2]).unwrap();
    assert!(broken(), "cut off");
    std::fs::write(&object, whole).unwrap();
    assert!(!broken());
}

/// It would take the place of the good one on GitHub, and the page would not
/// sync again.
#[tokio::test]
async fn ux_sign_9_a_damaged_file_is_not_sent_and_the_page_still_syncs() {
    let world = World::new().await;
    let laptop = world.computer("laptop").await;
    let plan = laptop.write("Japan", "Tokyo first.").await;
    laptop.sync().await;
    let sync_data = laptop.folder().join(SYNC_DATA);
    let versions = |names: Vec<String>| -> BTreeSet<String> {
        names
            .into_iter()
            .filter(|name| name.ends_with(".wlv"))
            .collect()
    };
    let whole = |world: &World| {
        for name in world.on_github() {
            assert_ne!(world.text(&name), "", "{name}");
        }
    };

    // Sent before.
    let sent = versions(world.on_github());
    for name in &sent {
        cut(&laptop.folder().join(name));
    }
    cut(&sync_data.join(SPACE_FILE));
    laptop.sync().await;
    whole(&world);
    laptop.edit(&plan, "Kyoto first.").await;
    laptop.sync().await;
    assert!(world.text("Pages/Trips/Japan.md").contains("Kyoto first."));

    // Not sent yet.
    let sent = versions(world.on_github());
    laptop.edit(&plan, "Osaka first.").await;
    laptop.library().await;
    let here = git(
        &laptop.folder(),
        &["ls-files", "-o", "-z", "--exclude-standard", SYNC_DATA],
    );
    let new = versions(here.split('\0').map(str::to_owned).collect());
    let new: Vec<_> = new.difference(&sent).collect();
    assert_eq!(new.len(), 1);
    cut(&laptop.folder().join(new[0]));
    laptop.sync().await;
    whole(&world);
    let desktop = world.computer("desktop").await;
    desktop.sync().await;
    assert_eq!(desktop.read(&plan).await.as_deref(), Some("Osaka first."));
    laptop.edit(&plan, "Nara first.").await;
    laptop.sync().await;
    desktop.sync().await;
    assert_eq!(desktop.read(&plan).await.as_deref(), Some("Nara first."));
}

/// Both the file and what Git keeps of it: taking the file for new would
/// delete it on GitHub.
#[tokio::test]
async fn a_file_damaged_in_both_places_comes_back_from_github() {
    let world = World::new().await;
    let laptop = world.computer("laptop").await;
    laptop.write("Japan", "Tokyo first.").await;
    laptop.sync().await;
    let before = world.on_github();
    for name in before.iter().filter(|name| name.ends_with(".wlv")) {
        let sha = git(&laptop.folder(), &["rev-parse", &format!("HEAD:{name}")]);
        let object = format!(".git/objects/{}/{}", &sha[..2], &sha[2..]);
        cut(&laptop.folder().join(object));
        cut(&laptop.folder().join(name));
    }
    laptop.sync().await;
    assert_eq!(world.on_github(), before);
    for name in before.iter().filter(|name| name.starts_with(SYNC_DATA)) {
        assert!(!std::fs::read(laptop.folder().join(name))
            .unwrap()
            .is_empty());
    }
}

/// The page or memory would be made again from the version before it.
#[tokio::test]
async fn ux_sign_4_what_was_deleted_for_good_stays_deleted_when_the_copy_breaks() {
    let world = World::new().await;
    let laptop = world.computer("laptop").await;
    let plan = laptop.write("Japan", "Tokyo first.").await;
    let other = laptop.write("Bread", "Flour.").await;
    laptop
        .remember("ferry", "The ferry to Naxos leaves at seven.")
        .await;
    laptop.sync().await;
    laptop.delete_for_good(&plan).await;
    laptop.db.delete_memory_permanently("ferry").await.unwrap();
    laptop.library().await;
    cut(&laptop.folder().join(".git/HEAD"));
    laptop.sync().await;
    assert_eq!(laptop.read(&plan).await, None);
    assert!(!laptop.remembers("ferry").await);
    let desktop = world.computer("desktop").await;
    desktop.sync().await;
    assert_eq!(desktop.read(&plan).await, None);
    assert!(!desktop.remembers("ferry").await);
    assert_eq!(desktop.read(&other).await.as_deref(), Some("Flour."));
}

/// The library is looked through on its own clock, also without a network, so
/// it can meet the damaged file before the repair does.
#[tokio::test]
async fn ux_sign_4_a_damaged_delete_brings_nothing_back() {
    let world = World::new().await;
    let laptop = world.computer("laptop").await;
    let plan = laptop.write("Japan", "Tokyo first.").await;
    laptop
        .remember("ferry", "The ferry to Naxos leaves at seven.")
        .await;
    laptop.sync().await;
    let before = files(&laptop.folder().join(SYNC_DATA));
    laptop.delete_for_good(&plan).await;
    laptop.db.delete_memory_permanently("ferry").await.unwrap();
    laptop.library().await;
    let after = files(&laptop.folder().join(SYNC_DATA));
    let markers: Vec<_> = after.difference(&before).collect();
    assert_eq!(markers.len(), 2, "{markers:?}");
    markers.into_iter().for_each(|marker| cut(marker));

    laptop.library().await;
    assert_eq!(laptop.read(&plan).await, None);
    assert!(!laptop.remembers("ferry").await);
    laptop.sync().await;
    let desktop = world.computer("desktop").await;
    desktop.sync().await;
    assert_eq!(desktop.read(&plan).await, None);
    assert!(!desktop.remembers("ferry").await);
}

/// As when nothing broke: the later of the two wins.
#[tokio::test]
async fn ux_sign_4_an_edit_made_after_the_delete_wins_also_when_the_copy_breaks() {
    let world = World::new().await;
    let laptop = world.computer("laptop").await;
    let plan = laptop.write("Japan", "Tokyo first.").await;
    laptop.sync().await;
    let desktop = world.computer("desktop").await;
    desktop.sync().await;
    laptop.delete_for_good(&plan).await;
    laptop.library().await;
    // Versions carry whole seconds.
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    desktop.edit(&plan, "Kyoto first.").await;
    desktop.sync().await;

    cut(&laptop.folder().join(".git/HEAD"));
    laptop.sync().await;
    desktop.sync().await;
    assert_eq!(laptop.read(&plan).await.as_deref(), Some("Kyoto first."));
    assert_eq!(desktop.read(&plan).await.as_deref(), Some("Kyoto first."));
}

/// Git then says GitHub's newer commits do not come after the ones here, as
/// when someone took commits back there.
#[tokio::test]
async fn ux_sign_9_an_older_commit_that_broke_is_not_taken_for_commits_taken_back() {
    let world = World::new().await;
    let laptop = world.computer("laptop").await;
    let plan = laptop.write("Japan", "Day 0.").await;
    laptop.sync().await;
    laptop.edit(&plan, "Day 1.").await;
    laptop.sync().await;
    let desktop = world.computer("desktop").await;
    desktop.sync().await;
    desktop.edit(&plan, "Day 2.").await;
    desktop.sync().await;

    let older = git(&laptop.folder(), &["rev-parse", "HEAD~1"]);
    let object = format!(".git/objects/{}/{}", &older[..2], &older[2..]);
    cut(&laptop.folder().join(object));
    laptop.sync().await;
    assert_eq!(laptop.read(&plan).await.as_deref(), Some("Day 2."));
}

#[tokio::test]
async fn ux_sign_9_only_damage_makes_the_copy_again() {
    let world = World::new().await;
    let laptop = world.computer("laptop").await;
    laptop.write("Japan", "Tokyo first.").await;
    laptop.sync().await;
    let made_again = laptop.folder().with_file_name(".before-wenlan");

    // The person's own Git settings, as for two accounts on GitHub.
    let rule = "url.git@github-work:.insteadOf";
    git(&laptop.folder(), &["config", rule, "https://github.com/"]);
    git(
        &laptop.folder(),
        &["config", "branch.main.merge", "refs/heads/work"],
    );
    laptop.sync().await;
    assert!(!made_again.exists());

    // GitHub is away.
    let away = world.root.path().join("away.git");
    std::fs::rename(world.bare(), &away).unwrap();
    let pass = laptop.pass().await;
    assert!(matches!(pass, Pass::Failed(_) | Pass::Later(_)), "{pass:?}");
    assert!(!made_again.exists());
    std::fs::rename(&away, world.bare()).unwrap();

    // Taken back there, and what Wenlan saw there last is gone.
    let first = git(&world.bare(), &["rev-list", "--max-parents=0", "main"]);
    git(&world.bare(), &["update-ref", "refs/heads/main", &first]);
    let seen = laptop.folder().join(".git/refs/wenlan/github");
    for name in std::fs::read_dir(seen).unwrap() {
        cut(&name.unwrap().path());
    }
    assert_eq!(
        laptop.pass().await,
        Pass::Stopped(FolderSyncProblem::TakenBackOnGithub)
    );
    assert!(!made_again.exists());
}

/// To take something out of the history for good, the person deletes the
/// repository and makes it again.
#[tokio::test]
async fn ux_sign_9_a_repository_made_again_gets_the_library_once_the_person_says_so() {
    let world = World::new().await;
    let laptop = world.computer("laptop").await;
    let plan = laptop.write("Japan", "Tokyo first.").await;
    laptop.sync().await;
    std::fs::remove_dir_all(world.bare()).unwrap();
    git(
        world.root.path(),
        &["init", "-q", "--bare", "-b", "main", "github.git"],
    );
    assert_eq!(
        laptop.pass().await,
        Pass::Stopped(FolderSyncProblem::TakenBackOnGithub)
    );
    let pass = laptop.pass_over(Which::New).await;
    assert!(matches!(pass, Pass::Same { .. }), "{pass:?}");
    laptop.library().await;
    laptop.sync().await;
    assert_eq!(laptop.read(&plan).await.as_deref(), Some("Tokyo first."));
    assert!(world.text("Pages/Trips/Japan.md").contains("Tokyo first."));
    let author = git(&world.bare(), &["log", "-1", "--format=%ae", "main"]);
    assert_eq!(author, "wenlan@localhost");
}

#[test]
fn a_folder_the_person_chose_is_not_a_copy() {
    let root = Path::new("/data");
    let folder = folder_for(root, REPO).unwrap();
    assert_eq!(repository_of(&folder).as_deref(), Some(REPO));
    assert_eq!(
        repository_of(Path::new("/Users/alex/My Drive/Wenlan")),
        None
    );
    assert_eq!(repository_of(Path::new("/")), None);
    for wrong in ["alex", "../x", "alex/..", "alex/a/b"] {
        assert_eq!(folder_for(root, wrong), None, "{wrong}");
    }
}

/// A page never arrives with a hole where its picture was.
#[tokio::test]
async fn ux_sign_9_a_page_brings_its_pictures() {
    let world = World::new().await;
    let mut laptop = world.computer("laptop").await;
    let mut desktop = world.computer("desktop").await;
    for computer in [&mut laptop, &mut desktop] {
        let pages = computer.data.join("pages");
        std::fs::create_dir(&pages).unwrap();
        computer.pages = Some(pages);
    }
    let boat = b"\x89PNG\r\n\x1a\n\0\r\nthe boat";
    let file = world.root.path().join("boat.png");
    std::fs::write(&file, boat).unwrap();
    let root = laptop.pages.clone().unwrap();
    let stored = crate::attachments::store_attachment(&root, &file).unwrap();
    // Its page shows it, and nobody's page shows this one.
    let unused = root.join(crate::attachments::ATTACHMENTS_DIR);
    std::fs::write(unused.join("unused.png"), boat).unwrap();
    let text = format!("The boat.\n\n{}", stored.markdown(None));
    let plan = laptop.write("Naxos", &text).await;
    laptop.sync().await;
    desktop.sync().await;
    assert_eq!(desktop.read(&plan).await.as_deref(), Some(text.as_str()));
    let there = desktop.pages.clone().unwrap().join(&stored.path);
    assert_eq!(std::fs::read(&there).unwrap(), boat);
    assert_eq!(there.parent().unwrap().read_dir().unwrap().count(), 1);

    // One the power cut is neither sent nor taken, and comes back whole.
    let sent = |computer: &Computer| {
        let mut found = files(&computer.folder().join(SYNC_DATA).join("pictures"));
        assert_eq!(found.len(), 1);
        found.pop_first().unwrap()
    };
    std::fs::remove_file(&there).unwrap();
    cut(&sent(&desktop));
    desktop.library().await;
    assert!(!there.exists());
    desktop.sync().await;
    assert_eq!(std::fs::read(&there).unwrap(), boat);
    laptop.sync().await;
    assert_eq!(std::fs::read(sent(&laptop)).unwrap(), boat);
}

/// Nothing is sent before the person was asked, also when this computer kept
/// a copy of the repository, or another library took the place of this one.
#[tokio::test]
async fn ux_anywhere_14_nothing_is_sent_to_a_library_this_computer_does_not_belong_to() {
    let world = World::new().await;
    let laptop = world.computer("laptop").await;
    laptop.write("Japan", "Tokyo first.").await;
    laptop.sync().await;
    let settings = laptop.data.join(shared_space::SETTINGS_FILE);
    let folder = laptop.folder();
    let first = || which_at_first(&settings, &folder);
    assert_eq!(first().await, Which::Here, "its own library");
    // A power cut left its list empty: GitHub has the whole one.
    let list = folder.join(SYNC_DATA).join(SPACE_FILE);
    let whole = std::fs::read(&list).unwrap();
    std::fs::write(&list, "").unwrap();
    assert_eq!(first().await, Which::New);
    std::fs::write(&list, whole).unwrap();

    // Another library in the same repository, made by someone who emptied it.
    let elsewhere = World::new().await;
    let phone = elsewhere.computer("phone").await;
    phone.write("Chess", "Openings.").await;
    phone.sync().await;
    let hand = tempfile::tempdir().unwrap();
    git(hand.path(), &["clone", "-q", &world.url(), "one"]);
    git(hand.path(), &["clone", "-q", &elsewhere.url(), "two"]);
    let (one, two) = (hand.path().join("one"), hand.path().join("two"));
    std::fs::remove_dir_all(one.join(SYNC_DATA)).unwrap();
    std::fs::rename(two.join(SYNC_DATA), one.join(SYNC_DATA)).unwrap();
    git(&one, &["add", "-A"]);
    git(&one, &["commit", "-q", "-m", "another library"]);
    git(&one, &["push", "-q"]);
    let there = world.on_github();
    laptop.write("Private", "Only here.").await;
    laptop.library().await;
    assert_eq!(
        laptop.pass().await,
        Pass::Stopped(FolderSyncProblem::TakenBackOnGithub)
    );
    assert_eq!(world.on_github(), there);

    // What it kept and never sent stays here too, once it is not known any
    // more which library the copy was.
    std::fs::remove_file(&settings).unwrap();
    assert_eq!(first().await, Which::New);
    let pass = laptop.pass_over(Which::New).await;
    assert!(matches!(pass, Pass::Same { sent: 0, .. }), "{pass:?}");
    assert_eq!(world.on_github(), there);
}

/// Two computers with pages start in the same empty repository at once: the
/// second one has its library written here, and in no commit yet.
#[tokio::test]
async fn ux_anywhere_14_two_that_start_at_once_in_an_empty_repository_are_asked() {
    let world = World::new().await;
    let laptop = world.computer("laptop").await;
    let phone = world.computer("phone").await;
    for computer in [&laptop, &phone] {
        let pass = computer.pass().await;
        assert!(matches!(pass, Pass::Same { .. }), "{pass:?}");
    }
    laptop.write("Japan", "Tokyo first.").await;
    laptop.sync().await;
    let there = world.on_github();
    phone.write("Private", "Only here.").await;
    phone.library().await;
    assert_eq!(
        phone.pass().await,
        Pass::Stopped(FolderSyncProblem::TakenBackOnGithub)
    );
    assert_eq!(world.on_github(), there);
}

/// The first thing that goes to an empty repository is the list that names
/// this computer. A computer that is second by a moment sends nothing and
/// sees the other library.
#[tokio::test]
async fn ux_anywhere_14_github_takes_the_name_of_one_before_any_page_is_sent() {
    let world = World::new().await;
    let laptop = world.computer("laptop").await;
    let phone = world.computer("phone").await;
    laptop.write("Japan", "Tokyo first.").await;
    phone.write("Private", "Only here.").await;
    for computer in [&laptop, &phone] {
        let pass = computer.pass().await;
        assert!(matches!(pass, Pass::Same { .. }), "{pass:?}");
    }
    let begin = async |computer: &Computer| {
        let settings = computer.data.join(shared_space::SETTINGS_FILE);
        let (sign_in, url) = (&world.sign_in, world.url());
        ended(
            begin_from(
                &computer.data,
                REPO,
                &settings,
                "Alex",
                sign_in,
                url,
                // Asked before each step: no pass of the library can start yet.
                &|| {
                    let share = shared_space::share_settings_at(&settings, &Scope::Library);
                    assert!(
                        share.unwrap().is_none(),
                        "it is on before GitHub took its name"
                    );
                    true
                },
            )
            .await,
        )
    };
    let pass = begin(&laptop).await;
    assert!(matches!(pass, Pass::Same { .. }), "{pass:?}");
    let there = world.on_github();
    assert!(there.iter().any(|name| name.ends_with(SPACE_FILE)));
    assert!(!there.iter().any(|name| name.contains("/members/")));

    let taken = Pass::Stopped(FolderSyncProblem::TakenBackOnGithub);
    assert_eq!(begin(&phone).await, taken);
    assert_eq!(world.on_github(), there);
    let settings = phone.data.join(shared_space::SETTINGS_FILE);
    let library = Scope::Library;
    let share = || shared_space::share_settings_at(&settings, &library).unwrap();
    assert!(share().is_none(), "it is not on");

    // The laptop goes offline before it sent a page: its name is enough.
    let pass = phone.pass_over(Which::New).await;
    assert!(matches!(pass, Pass::Same { .. }), "{pass:?}");
    let two =
        shared_space::two_libraries(&phone.db, &settings, &phone.folder(), Default::default())
            .await;
    let two = two.unwrap().expect("another computer is in the list");
    assert!(two.there.arriving && two.there.pages == 0, "{two:?}");
    assert_eq!(world.on_github(), there);

    laptop.sync().await;
    phone.says_yes().await;
    phone.sync().await;
    laptop.sync().await;
    for computer in [&laptop, &phone] {
        let pages = computer.db.list_pages("active", 100, 0).await.unwrap();
        assert_eq!(pages.len(), 2);
    }
}
