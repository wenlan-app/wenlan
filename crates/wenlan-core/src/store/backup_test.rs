// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::store::export::tests::fixture;

/// A tool's own settings, as the rules store keeps them.
const SIGN_IN: &str = r#"{"sessionToken":"fixture-live-value"}"#;
/// A stored skill's script with a commit id, which is no key.
const SKILL: &str = "// From 3f2a9c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b.";
/// Where these are stored.
const SKILL_FILE: &str =
    "personal-blobs/a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1";
const OLD_SKILL_FILE: &str =
    "personal-blobs/c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3";
const UNFINISHED_SKILL_FILE: &str =
    "personal-blobs/d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4";
const SIGN_IN_FILE: &str =
    "personal-blobs/b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2";
const DAY: i64 = 24 * 60 * 60;
const NOON: i64 = 1_700_000_000;

/// The export fixture's library in its data folder, with rules, skills, a
/// key and settings around it.
struct Library {
    db: Option<MemoryDB>,
    places: Places,
    _root: tempfile::TempDir,
}

fn put(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

impl Library {
    async fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let places = Places {
            data: root.path().join("wenlan"),
            home: root.path().join("home"),
            pages: root.path().join("home/pages"),
            backups: root.path().join("wenlan-backups"),
        };
        let (source, _dir) = fixture().await;
        std::fs::create_dir_all(places.data.join("memorydb")).unwrap();
        source
            .online_backup(&places.data.join(DATABASE))
            .await
            .unwrap();
        put(&places.pages.join("a-page.md"), "as it was");
        put(&places.pages.join(".git/HEAD"), "their own history");
        put(&places.home.join("rules/rules.md"), "Reply in English.");
        put(&places.home.join("skills/review/SKILL.md"), "Review it.");
        put(&places.home.join("sources/Lease.md"), "Two years.");
        put(&places.home.join("sources/notes.lock/Plan.md"), "Move.");
        put(&places.data.join("originals/chat.json"), "{}");
        put(
            &places.data.join("rulesync/personal.json"),
            &serde_json::json!({"format": 3, "state": {
                "master": {"skills": {"review": {"run.js": SKILL_FILE.split_once('/').unwrap().1}}},
                "backup": {
                    "settings.json": SIGN_IN_FILE.split_once('/').unwrap().1,
                    ".claude/skills\\review\\old.js": OLD_SKILL_FILE.split_once('/').unwrap().1,
                },
                "recovery_issues": {".codex/skills/review/run.js": "changed"},
                "pending": [{
                    "path": ".codex/skills/review/run.js",
                    "seen": UNFINISHED_SKILL_FILE.split_once('/').unwrap().1,
                }],
            }})
            .to_string(),
        );
        put(&places.data.join("rulesync").join(SKILL_FILE), SKILL);
        put(&places.data.join("rulesync").join(OLD_SKILL_FILE), SKILL);
        put(
            &places.data.join("rulesync").join(UNFINISHED_SKILL_FILE),
            SKILL,
        );
        put(&places.data.join("rulesync").join(SIGN_IN_FILE), SIGN_IN);
        put(
            &places.data.join("rulesync/personal-displaced/1/0.previous"),
            SIGN_IN,
        );
        put(
            &places.data.join("rulesync/skills-removed/1/files/.env"),
            SIGN_IN,
        );
        put(&places.data.join("rulesync/settings-hmac.key"), "secret");
        put(&places.data.join("config.json"), "secret");
        put(&places.data.join("rulesync.on"), "on");
        put(&places.data.join("intelligence.toml"), "as it was");
        put(&places.data.join("person.key"), "secret");
        let mut library = Self {
            db: None,
            places,
            _root: root,
        };
        library.open().await;
        library
    }

    async fn open(&mut self) {
        self.db = Some(
            MemoryDB::new_with_embedding_recovery(
                &self.places.data.join("memorydb"),
                std::sync::Arc::new(crate::events::NoopEmitter),
                crate::db::MemoryEmbeddingRecovery::Deferred,
            )
            .await
            .unwrap(),
        );
    }

    async fn take(&self, now: i64) -> Result<Backup, WenlanError> {
        take(self.db.as_ref().unwrap(), &self.places, now).await
    }

    async fn counts(&self) -> (usize, usize) {
        let (pages, heads) = self
            .db
            .as_ref()
            .unwrap()
            .export_content_heads()
            .await
            .unwrap();
        (pages, heads.len())
    }

    /// What the damage in these tests looks like: the database is not a
    /// database, and files around it changed, went or came.
    fn damage(&mut self) {
        self.db = None;
        put(&self.places.data.join(DATABASE), "not a database");
        put(&self.places.pages.join("a-page.md"), "scrambled");
        put(&self.places.data.join("files-mirror/log/1"), "later writes");
        put(&self.places.home.join("skills/later/SKILL.md"), "Later.");
        std::fs::remove_dir_all(self.places.home.join("rules")).unwrap();
        put(&self.places.data.join("config.json"), "newer secret");
        std::fs::remove_file(self.places.data.join("rulesync.on")).unwrap();
        put(&self.places.data.join("intelligence.toml"), "changed");
    }
}

fn no_secret_in(dir: &Path) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        if entry.file_type().unwrap().is_dir() {
            no_secret_in(&entry.path());
        } else if entry.metadata().unwrap().len() < 100 {
            let text = std::fs::read(entry.path()).unwrap();
            for secret in ["secret", SIGN_IN] {
                assert_ne!(text, secret.as_bytes(), "{}", entry.path().display());
            }
        }
    }
}

#[tokio::test]
async fn ux_cli_22_a_damaged_library_comes_back_whole_and_the_restore_can_be_undone() {
    let mut library = Library::new().await;
    let whole = library.counts().await;
    assert!(whole.0 > 0 && whole.1 > 0);
    let backup = library.take(NOON).await.unwrap();
    assert_eq!((backup.pages, backup.memories), whole);
    no_secret_in(&backup.dir);

    // A backup from before settings were left out holds the switch.
    put(&backup.dir.join("data/rulesync.on"), "on");
    let record = backup.dir.join(RECORD_FILE);
    let mut older: serde_json::Value = serde_json::from_str(&read(&record)).unwrap();
    let parts = older["parts"].as_array_mut().unwrap();
    parts.push("data/rulesync.on".into());
    put(&record, &older.to_string());

    library.damage();
    let places = library.places.clone();
    let done = restore(&places, &backup, NOON + DAY).await.unwrap();

    library.open().await;
    assert_eq!(library.counts().await, whole);
    assert_eq!(read(&places.pages.join("a-page.md")), "as it was");
    assert_eq!(
        read(&places.home.join("rules/rules.md")),
        "Reply in English."
    );
    assert!(!places.home.join("skills/later").exists());
    // Its log would put the later writes back.
    assert!(!places.data.join("files-mirror").exists());
    assert_eq!(read(&places.pages.join(".git/HEAD")), "their own history");
    assert!(!backup.dir.join("pages/.git").exists());
    // This computer's own key and settings are not part of a backup.
    assert_eq!(
        read(&places.data.join("rulesync/settings-hmac.key")),
        "secret"
    );
    assert_eq!(read(&places.data.join("config.json")), "newer secret");
    assert!(!places.data.join("rulesync.on").exists());
    assert_eq!(read(&places.data.join("intelligence.toml")), "changed");
    assert!(!done.rules_need_a_new_start);
    assert!(!done.settings_kept);
    for kept in [
        SIGN_IN_FILE,
        "personal-displaced/1/0.previous",
        "skills-removed/1/files/.env",
    ] {
        assert_eq!(read(&places.data.join("rulesync").join(kept)), SIGN_IN);
    }
    assert!(unfinished(&places.data).is_none());

    // What was there is kept, in a folder that is itself offered.
    let kept = list(&places.backups)
        .into_iter()
        .find(|backup| backup.before_restore)
        .unwrap();
    assert_eq!(kept.dir, done.before_restore);
    assert_eq!(read(&kept.dir.join("pages/a-page.md")), "scrambled");
    assert_eq!(read(&kept.dir.join("home/skills/later/SKILL.md")), "Later.");

    // Undone as it was, the damage included.
    library.db = None;
    restore(&places, &kept, NOON + 2 * DAY).await.unwrap();
    assert_eq!(read(&places.data.join(DATABASE)), "not a database");
    assert_eq!(read(&places.pages.join("a-page.md")), "scrambled");
}

/// The app copies an added file to `sources`, and that copy may be the only
/// one.
#[tokio::test]
async fn ux_cli_22_a_file_added_in_the_app_comes_back() {
    let mut library = Library::new().await;
    let backup = library.take(NOON).await.unwrap();
    library.db = None;
    let places = library.places.clone();
    let added = places.home.join("sources");
    std::fs::remove_dir_all(&added).unwrap();
    put(&added.join("Later.md"), "Added after the backup.");

    let done = restore(&places, &backup, NOON + DAY).await.unwrap();

    assert_eq!(read(&added.join("Lease.md")), "Two years.");
    assert_eq!(read(&added.join("notes.lock/Plan.md")), "Move.");
    let later = done.before_restore.join("home/sources/Later.md");
    assert_eq!(read(&later), "Added after the backup.");
}

/// A file added while the backup runs may miss from it, but then the saved
/// database doesn't name it either.
#[test]
fn ux_cli_22_added_files_are_copied_after_the_database() {
    let place = |path| PARTS.iter().position(|part| part.path == path).unwrap();
    assert!(place(DATABASE) < place("sources"));
}

#[cfg(unix)]
#[tokio::test]
async fn a_linked_pages_folder_is_copied_and_put_back_behind_its_link() {
    let mut library = Library::new().await;
    let places = library.places.clone();
    let vault = places.home.join("vault");
    std::fs::rename(&places.pages, &vault).unwrap();
    std::os::unix::fs::symlink("vault", &places.pages).unwrap();
    let backup = library.take(NOON).await.unwrap();
    assert_eq!(read(&backup.dir.join("pages/a-page.md")), "as it was");
    library.damage();
    restore(&places, &backup, NOON + DAY).await.unwrap();
    assert!(places.pages.is_symlink());
    assert_eq!(read(&vault.join("a-page.md")), "as it was");
}

#[tokio::test]
async fn going_back_keeps_which_tools_are_on_and_can_be_undone() {
    let mut library = Library::new().await;
    let db = library.db.as_ref().unwrap();
    db.register_agent("codex").await.unwrap();
    let team = "rulesync.project.team:here";
    db.set_app_metadata(team, "ours").await.unwrap();
    let backup = library.take(NOON).await.unwrap();
    // Turned off since, and one that came since and is off too.
    let db = library.db.as_ref().unwrap();
    db.register_agent("cursor").await.unwrap();
    for tool in ["codex", "cursor"] {
        db.update_agent(tool, None, None, Some(false), None, None)
            .await
            .unwrap();
    }
    db.set_app_metadata(team, "").await.unwrap();
    library.db = None;
    let places = library.places.clone();
    put(&places.pages.join("a-page.md"), "a later edit");
    let done = restore(&places, &backup, NOON + DAY).await.unwrap();
    assert_eq!(read(&places.pages.join("a-page.md")), "as it was");
    assert!(done.settings_kept);
    library.open().await;
    let db = library.db.as_ref().unwrap();
    assert_eq!(db.get_app_metadata(team).await.unwrap().unwrap(), "");
    let tools = db.list_agents().await.unwrap();
    // The mark that a person chose this, or a first write would raise its trust.
    assert!(tools.iter().all(|tool| tool.updated_at > tool.created_at));
    for name in ["codex", "cursor"] {
        assert!(tools.iter().any(|tool| tool.name == name && !tool.enabled));
    }
    library.db = None;

    let kept = list(&places.backups)
        .into_iter()
        .find(|backup| backup.before_restore)
        .unwrap();
    // In the same second it would write over what the first one set aside.
    let error = restore(&places, &kept, NOON + DAY).await.unwrap_err();
    assert!(error.to_string().contains("nothing was changed"), "{error}");
    assert_eq!(read(&kept.dir.join("pages/a-page.md")), "a later edit");
    let second = restore(&places, &kept, NOON + DAY + 1).await.unwrap();
    assert_eq!(read(&places.pages.join("a-page.md")), "a later edit");

    // Nor is a folder whose record can't be read taken for a free one.
    let aside = second.before_restore;
    put(&aside.join(RECORD_FILE), "cut of");
    let error = restore(&places, &kept, NOON + DAY + 1).await.unwrap_err();
    assert!(error.to_string().contains("nothing was changed"), "{error}");
    assert_eq!(read(&aside.join("pages/a-page.md")), "as it was");
}

#[tokio::test]
async fn going_back_keeps_what_the_person_stopped_wenlan_from_reading() {
    use crate::db::ai_memory_import::{AiMemoryImport, Following};
    let mut library = Library::new().await;
    let places = library.places.clone();
    let db = library.db.as_ref().unwrap();
    let then = AiMemoryImport {
        at: 1,
        by_tool: vec![("codex".into(), 3)],
        ..Default::default()
    };
    db.record_ai_memory_import(&then).await.unwrap();
    let backup = library.take(NOON).await.unwrap();

    // One tool stopped since: it stays stopped, and the counts are the old ones.
    let stopped = AiMemoryImport {
        by_tool: Vec::new(),
        stopped: vec!["codex".into()],
        ..then.clone()
    };
    let db = library.db.as_ref().unwrap();
    db.record_ai_memory_import(&stopped).await.unwrap();
    library.db = None;
    restore(&places, &backup, NOON + DAY).await.unwrap();
    library.open().await;
    let db = library.db.as_ref().unwrap();
    let expected = AiMemoryImport {
        stopped: stopped.stopped,
        ..then
    };
    assert_eq!(
        db.ai_memory_following().await.unwrap(),
        Following::On(expected)
    );

    // All of it turned off since: it stays off.
    db.undo_ai_memory_import().await.unwrap();
    library.db = None;
    restore(&places, &backup, NOON + 2 * DAY).await.unwrap();
    library.open().await;
    let db = library.db.as_ref().unwrap();
    assert_eq!(db.ai_memory_following().await.unwrap(), Following::Off);
}

#[tokio::test]
async fn lost_rules_come_back_and_a_file_that_is_in_no_backup_is_said() {
    let mut library = Library::new().await;
    let backup = library.take(NOON).await.unwrap();
    library.db = None;
    let places = library.places.clone();
    let rules = places.data.join("rulesync");
    let elsewhere = places.data.join("moved-away");
    std::fs::rename(&rules, &elsewhere).unwrap();
    let done = restore(&places, &backup, NOON + DAY).await.unwrap();
    assert_eq!(read(&rules.join(SKILL_FILE)), SKILL);
    assert_eq!(read(&rules.join(OLD_SKILL_FILE)), SKILL);
    assert_eq!(read(&rules.join(UNFINISHED_SKILL_FILE)), SKILL);
    assert!(!rules.join(SIGN_IN_FILE).exists());
    assert!(done.rules_need_a_new_start);
    assert!(rules.join(SKILLS_GO_BACK).is_file());

    // A backup from before there were rules moves them aside with their key;
    // the undo brings both back.
    std::fs::remove_dir_all(&rules).unwrap();
    std::fs::rename(&elsewhere, &rules).unwrap();
    std::fs::remove_dir_all(backup.dir.join("data/rulesync")).unwrap();
    restore(&places, &backup, NOON + 2 * DAY).await.unwrap();
    assert!(!rules.exists());
    // Rules set up anew get a key of their own.
    put(&rules.join("settings-hmac.key"), "newer secret");
    let kept = list(&places.backups)
        .into_iter()
        .find(|backup| backup.before_restore)
        .unwrap();
    restore(&places, &kept, NOON + 3 * DAY).await.unwrap();
    assert_eq!(read(&rules.join("settings-hmac.key")), "secret");
    assert_eq!(read(&rules.join(SIGN_IN_FILE)), SIGN_IN);
    // An undo puts back what was there, so it asks for no copies.
    assert!(!rules.join(SKILLS_GO_BACK).exists());
}

#[tokio::test]
async fn a_restore_that_stopped_part_way_is_finished_by_running_it_again() {
    let mut library = Library::new().await;
    let whole = library.counts().await;
    let backup = library.take(NOON).await.unwrap();
    library.damage();
    let places = library.places.clone();
    // As if the computer went off after the pages moved: today's are kept
    // already, the backup's are in place, and the rest is untouched.
    let before = "before-restore-then";
    let kept = places.backups.join(before);
    std::fs::create_dir_all(&kept).unwrap();
    std::fs::rename(&places.pages, kept.join("pages")).unwrap();
    // The database moved too, its log not yet.
    std::fs::create_dir_all(kept.join("data/memorydb")).unwrap();
    std::fs::rename(places.data.join(DATABASE), kept.join("data").join(DATABASE)).unwrap();
    put(&places.data.join(format!("{DATABASE}-wal")), "today's log");
    let wal = format!("data/{DATABASE}-wal");
    put(&places.pages.join("a-page.md"), "half of the backup");
    put(&places.home.join("rules/rules.md"), "from the backup");
    put(
        &places.data.join(UNFINISHED_FILE),
        &serde_json::to_string(&Unfinished {
            backup: backup.name.clone(),
            before_restore: before.into(),
            absent: vec!["home/rules".into()],
        })
        .unwrap(),
    );
    assert_eq!(unfinished(&places.data).unwrap().backup, backup.name);

    let done = restore(&places, &backup, NOON + DAY).await.unwrap();
    assert_eq!(done.before_restore, kept);
    assert_eq!(read(&kept.join(&wal)), "today's log");
    assert!(!done.settings_kept);
    assert_eq!(read(&kept.join("pages/a-page.md")), "scrambled");
    assert!(!kept.join("home/rules").exists());
    assert_eq!(read(&places.pages.join("a-page.md")), "as it was");
    assert_eq!(read(&places.pages.join(".git/HEAD")), "their own history");
    assert!(unfinished(&places.data).is_none());
    library.open().await;
    assert_eq!(library.counts().await, whole);
}

#[tokio::test]
async fn ux_cli_22_the_backup_holds_the_teams_pages() {
    let library = Library::new().await;
    let places = library.places.clone();
    let pages = places.data.join("teams/acme/library.json");
    put(&pages, "with the page");
    put(&places.data.join("teams/acme/rules/tone.md"), "Short.");
    let space = "team-spaces/wedding/space.json";
    put(&places.data.join(space), "who is in it");
    put(&places.data.join("team.json"), "secret");
    let backup = library.take(NOON).await.unwrap();
    no_secret_in(&backup.dir);
    let copy = backup.dir.join("data/teams/acme/library.json");
    assert_eq!(read(&copy), "with the page");
    assert!(backup.dir.join("data/teams/acme/rules/tone.md").exists());
    // Who may read is in no backup.
    assert!(!backup.dir.join("data/team.json").exists());
    assert!(!backup.dir.join("data").join(space).exists());

    // The page was taken back since: going back does not show it again, and
    // what the team has today is kept too.
    put(&pages, "the page was taken back");
    let done = restore(&places, &backup, NOON + DAY).await.unwrap();
    assert_eq!(done.team_copy, Some(backup.dir.join("data/teams")));
    assert_eq!(read(&pages), "the page was taken back");
    let kept = done.before_restore.join("data/teams/acme/library.json");
    assert_eq!(read(&kept), "the page was taken back");
    assert_eq!(read(&places.data.join(space)), "who is in it");

    // Gone here, where nothing says any more that it was taken back.
    std::fs::remove_dir_all(places.data.join("teams")).unwrap();
    let done = restore(&places, &backup, NOON + 2 * DAY).await.unwrap();
    assert!(done.team_copy.is_some());
    assert!(!places.data.join("teams").exists());
}

#[tokio::test]
async fn a_backup_that_cannot_be_restored_changes_nothing() {
    let mut library = Library::new().await;
    let backup = library.take(NOON).await.unwrap();
    library.damage();
    let places = library.places.clone();

    put(&backup.dir.join("data").join(DATABASE), "damaged too");
    let error = restore(&places, &backup, NOON + DAY).await.unwrap_err();
    assert!(error.to_string().contains("nothing was changed"), "{error}");

    let mut newer = read_record(&backup.dir).unwrap();
    newer.schema += 1;
    write_record(&backup.dir, &newer).unwrap();
    let error = restore(&places, &backup, NOON + DAY).await.unwrap_err();
    assert!(error.to_string().contains("newer Wenlan"), "{error}");

    assert_eq!(read(&places.pages.join("a-page.md")), "scrambled");
    assert_eq!(read(&places.data.join(DATABASE)), "not a database");
    assert!(unfinished(&places.data).is_none());
    let names: Vec<_> = std::fs::read_dir(&places.home)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().into_string().unwrap())
        .filter(|name| name.ends_with(STAGED))
        .collect();
    assert!(names.is_empty(), "{names:?}");
}

#[cfg(unix)]
#[tokio::test]
async fn a_failed_swap_puts_every_part_back() {
    let mut library = Library::new().await;
    let backup = library.take(NOON).await.unwrap();
    library.damage();
    // No folder can be moved into itself, and this one is the last to go.
    let places = Places {
        backups: library.places.data.join("files-mirror/backups"),
        ..library.places.clone()
    };
    let error = restore(&places, &backup, NOON + DAY).await.unwrap_err();
    assert!(error.to_string().contains("as it was"), "{error}");
    assert_eq!(read(&places.pages.join("a-page.md")), "scrambled");
    assert_eq!(read(&places.data.join(DATABASE)), "not a database");
    assert_eq!(read(&places.home.join("skills/later/SKILL.md")), "Later.");
    assert!(!places.home.join("rules").exists());
    assert!(unfinished(&places.data).is_none());
}

#[tokio::test]
async fn an_unfinished_rules_change_is_not_backed_up() {
    let library = Library::new().await;
    put(
        &library.places.data.join("rulesync/personal.json"),
        r#"{"format":3,"state":{"pending":[{"path":"x"}],"recovery_issues":{}}}"#,
    );
    let error = library.take(NOON).await.unwrap_err();
    assert!(error.to_string().contains("still running"), "{error}");
    assert!(list(&library.places.backups).is_empty());
    assert_eq!(
        std::fs::read_dir(&library.places.backups).unwrap().count(),
        0
    );
    // One that already failed waits for the person, not for a backup.
    put(
        &library.places.data.join("rulesync/personal.json"),
        r#"{"format":3,"state":{"pending":[{"path":"x"}],"recovery_issues":{"x":"no"}}}"#,
    );
    library.take(NOON).await.unwrap();
}

#[test]
fn a_week_is_kept_and_a_shrunken_library_pushes_nothing_out() {
    let root = tempfile::tempdir().unwrap();
    let write = |name: &str, day: i64, pages: usize| {
        let dir = root.path().join(name);
        std::fs::create_dir(&dir).unwrap();
        let record = Record {
            format: FORMAT,
            taken_at: NOON + day * DAY,
            schema: 1,
            pages,
            memories: 0,
            bytes: 0,
            parts: Vec::new(),
            left_out: Vec::new(),
        };
        write_record(&dir, &record).unwrap();
    };
    write("before-restore-old", -30, 0);
    for day in 0..9 {
        write(&format!("day-{day}"), day, 100);
    }
    std::fs::create_dir(root.path().join("unfinished")).unwrap();
    assert_eq!(prune(root.path()).unwrap(), 2);
    let names = |backups: Vec<Backup>| -> Vec<String> {
        backups.into_iter().map(|backup| backup.name).collect()
    };
    let left = names(list(root.path()));
    assert_eq!(left.first().unwrap(), "day-8");
    assert_eq!(left[KEEP - 1], "day-2");
    assert_eq!(left.last().unwrap(), "before-restore-old");

    // The library comes back nearly empty: the whole ones stay.
    for day in 9..20 {
        write(&format!("day-{day}"), day, 3);
    }
    prune(root.path()).unwrap();
    let left = names(list(root.path()));
    assert_eq!(left.len(), 1 + KEEP + KEEP);
    assert!(left.contains(&"day-2".to_string()));
    assert!(!left.contains(&"day-9".to_string()));
}

/// The pages stay as many and every skill vanishes: the newest copy that has
/// them stays, and only that one.
#[test]
fn ux_cli_22_the_last_copy_of_skills_that_vanished_is_kept() {
    let root = tempfile::tempdir().unwrap();
    for day in 0..12 {
        let dir = root.path().join(format!("day-{day:02}"));
        std::fs::create_dir(&dir).unwrap();
        let record = Record {
            format: FORMAT,
            taken_at: NOON + day * DAY,
            schema: 1,
            pages: 100,
            memories: 100,
            bytes: 0,
            parts: Vec::new(),
            left_out: Vec::new(),
        };
        write_record(&dir, &record).unwrap();
        put(&dir.join("home/rules/tone.md"), "Short.");
        if day < 4 {
            put(&dir.join("home/skills/plan/SKILL.md"), "Plan.");
        } else {
            std::fs::create_dir_all(dir.join("home/skills")).unwrap();
        }
    }
    assert_eq!(prune(root.path()).unwrap(), 12 - KEEP - 1);
    let left = list(root.path());
    assert_eq!(left.last().unwrap().name, "day-03");
    assert_eq!(prune(root.path()).unwrap(), 0);
}

/// What a team has here, in any layout: on another disk it is copied and seen
/// from there, and a pages folder that overlaps it is refused.
#[cfg(unix)]
#[tokio::test]
async fn ux_cli_22_a_teams_folders_never_come_in_through_the_pages() {
    let mut library = Library::new().await;
    let (data, home) = (library.places.data.clone(), library.places.home.clone());
    let teams = data.join("teams");
    let disk = home.join("disk");
    std::fs::create_dir_all(teams.join("acme/pages")).unwrap();
    std::fs::write(teams.join("acme/pages/one.md"), "Ours.").unwrap();
    std::fs::rename(&teams, &disk).unwrap();
    std::os::unix::fs::symlink(&disk, &teams).unwrap();
    assert!(team_files(&library.places).contains(&disk.join("acme/pages/one.md")));
    let backup = library.take(NOON).await.unwrap();
    assert!(backup.dir.join("data/teams/acme/pages/one.md").is_file());

    let pages = library.places.pages.clone();
    for folder in [&teams, &teams.join("acme"), &disk] {
        library.places.pages = folder.clone();
        let error = library.take(NOON).await.unwrap_err().to_string();
        assert!(error.contains("your pages folder"), "{error}");
    }
    // Nothing of a team is in the other places of Wenlan, so a pages folder
    // someone picked there keeps its backup.
    library.places.pages = library.places.home.join("spaces/Notes");
    std::fs::create_dir_all(&library.places.pages).unwrap();
    std::fs::write(library.places.pages.join("mine.md"), "Mine.").unwrap();
    let backup = library.take(NOON + 2 * DAY).await.unwrap();
    assert!(backup.dir.join("pages/mine.md").is_file());
    // The older kind of shared Space, moved into the pages behind a link.
    library.places.pages = pages.clone();
    std::fs::create_dir_all(pages.join("old/spaces")).unwrap();
    std::os::unix::fs::symlink(pages.join("old/spaces"), data.join("team-spaces")).unwrap();
    let error = library.take(NOON).await.unwrap_err().to_string();
    assert!(error.contains("your pages folder"), "{error}");
}

/// The reason is kept in the data folder, so a backup folder that cannot
/// even be made, the failure a person can best repair, still says why.
#[test]
fn ux_cli_22_a_backup_folder_that_cannot_be_made_still_says_why() {
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("wenlan");
    let backups = root.path().join("wenlan-backups");
    std::fs::write(&backups, "a plain file, not a folder").unwrap();

    note_failure(
        &data,
        Some("the backup folder could not be made".to_string()),
    );
    assert_eq!(
        last_failure(&data).as_deref(),
        Some("the backup folder could not be made")
    );

    note_failure(&data, None);
    assert_eq!(last_failure(&data), None);
}
