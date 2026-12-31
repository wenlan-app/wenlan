// SPDX-License-Identifier: Apache-2.0
//! Three independently changing databases sharing one library folder.

use std::collections::{BTreeMap, BTreeSet};
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures::FutureExt;
use wenlan_types::WriteSpaceTarget;

use super::sync_tests::helpers::{folder_files, Member};
use super::{share_settings_at, version, MemoryDB, Scope};
use crate::events::NoopEmitter;

#[derive(Default)]
struct ModelPage {
    person_lines: BTreeSet<String>,
    all_lines: BTreeSet<String>,
    line_copy: BTreeMap<String, usize>,
    created_on: Option<usize>,
    deleted: bool,
    // Device IDs of copies that deleted this page for good.
    permanent: BTreeSet<String>,
    permanently_deleted_ids: BTreeSet<String>,
}

struct Random(u64);
impl Random {
    fn pick(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 32) as usize) % n
    }
}

async fn reopen(member: Member, file: &str, rebuilt: bool) -> Member {
    let Member { name, db, dir } = member;
    drop(db);
    let db = if rebuilt {
        Member::open(dir.path(), file).await
    } else {
        MemoryDB::new(&dir.path().join(file), Arc::new(NoopEmitter))
            .await
            .unwrap()
    };
    Member { name, db, dir }
}

type Writers = BTreeMap<PathBuf, BTreeSet<String>>;

#[derive(Default)]
struct Progress {
    done: usize,
    clashes: usize,
    edits: Vec<(String, usize)>,
    synced_pages: BTreeSet<String>,
    synced_lines: BTreeSet<String>,
    pending_deletes: [Vec<(String, String, String)>; 3],
    pending_replaced: [Vec<(String, String)>; 3],
}

impl Progress {
    fn synced(&mut self, folder: &Path, copy: usize) {
        self.edits.clear();
        self.pending_deletes[copy].clear();
        self.pending_replaced[copy].clear();
        let read = version::read_folder(folder);
        for (id, versions) in read.pages {
            self.synced_pages.insert(id);
            for version in versions {
                self.synced_lines
                    .extend(version.page.body.lines().map(str::to_owned));
            }
        }
    }

    fn edited(&mut self, id: &str, copy: usize) {
        self.clashes += self
            .edits
            .iter()
            .filter(|(page, other)| page == id && *other != copy)
            .count();
        self.edits.push((id.to_owned(), copy));
    }
}

async fn sync_one(member: &Member, folder: &Path, person: Option<&str>, writers: &mut Writers) {
    let before: BTreeMap<_, _> = folder_files(folder).into_iter().collect();
    member.lib_sync(folder, person).await.unwrap();
    let device = share_settings_at(&member.settings(), &Scope::Library)
        .unwrap()
        .unwrap()
        .device_id;
    assert!(!device.is_empty(), "library copy has no device ID");
    for (path, bytes) in folder_files(folder) {
        if before.get(&path) != Some(&bytes) {
            writers.entry(path).or_default().insert(device.clone());
        }
    }
}

async fn round(members: &[Member], folder: &Path, person: &str, writers: &mut Writers) {
    for member in members {
        sync_one(member, folder, Some(person), writers).await;
    }
}

type Pages = Vec<(String, String, String)>;
async fn pages(member: &Member, status: &str) -> Pages {
    let mut result: Pages = member
        .db
        .list_pages_by_space(status, None, 1_000_000, 0)
        .await
        .unwrap()
        .into_iter()
        .map(|page| (page.id, page.title, page.content))
        .collect();
    result.sort();
    result
}

async fn snapshot(members: &[Member]) -> Vec<(Pages, Pages)> {
    let mut result = Vec::new();
    for member in members {
        result.push((
            pages(member, "active").await,
            pages(member, "archived").await,
        ));
    }
    result
}

async fn run_seed(seed: u64, step: &mut usize, steps: &mut Vec<String>, progress: &mut Progress) {
    let folder = tempfile::tempdir().unwrap();
    let mut members = vec![
        Member::new("One").await,
        Member::new("Two").await,
        Member::new("Three").await,
    ];
    let mut writers = Writers::new();
    sync_one(&members[0], folder.path(), None, &mut writers).await;
    let person = members[0].library_member_id();
    sync_one(&members[1], folder.path(), Some(&person), &mut writers).await;
    sync_one(&members[2], folder.path(), Some(&person), &mut writers).await;
    let mut files = ["wenlan.db", "wenlan.db", "wenlan.db"];
    let mut rng = Random(seed);
    let mut model: BTreeMap<String, ModelPage> = BTreeMap::new();
    let mut rebuilt = false;

    for n in 0..3 {
        let title = format!("Starting page {seed}-{n}");
        let lines: BTreeSet<_> = (0..3)
            .map(|i| format!("person {seed}-start-{n}-{i}."))
            .collect();
        let id = members[0]
            .write(
                &title,
                &lines.iter().cloned().collect::<Vec<_>>().join("\n"),
                WriteSpaceTarget::Uncategorized,
            )
            .await;
        model.insert(
            id,
            ModelPage {
                person_lines: lines.clone(),
                line_copy: lines.iter().map(|line| (line.clone(), 0)).collect(),
                all_lines: lines,
                created_on: Some(0),
                ..Default::default()
            },
        );
    }
    round(&members, folder.path(), &person, &mut writers).await;
    progress.synced(folder.path(), 0);

    for n in 1..=60 {
        *step = n;
        let copy = rng.pick(3);
        let action = rng.pick(17);
        let mut did_something = true;
        let label = [
            "create",
            "person edit",
            "person add",
            "AI edit",
            "rename",
            "archive",
            "restore",
            "sync",
            "delete for good",
            "sync",
            "restart",
            "power cut",
            "rebuild",
            "sync",
            "sync",
            "sync",
            "sync",
        ][action];
        // Log before calling any helper, including helpers that panic.
        steps.push(format!("{n}: copy {} {label}", copy + 1));
        if action == 0 {
            let title = format!("Page {seed}-{n}");
            let count = 3 + rng.pick(4);
            let lines: Vec<_> = (0..count)
                .map(|i| format!("person {seed}-{n}-{i}."))
                .collect();
            let id = members[copy]
                .write(&title, &lines.join("\n"), WriteSpaceTarget::Uncategorized)
                .await;
            let all_lines = lines.into_iter().collect::<BTreeSet<_>>();
            model.insert(
                id.clone(),
                ModelPage {
                    person_lines: all_lines.clone(),
                    line_copy: all_lines.iter().map(|line| (line.clone(), copy)).collect(),
                    all_lines,
                    created_on: Some(copy),
                    ..Default::default()
                },
            );
            steps
                .last_mut()
                .unwrap()
                .push_str(&format!(" {id} {title}"));
        } else if matches!(action, 7 | 9 | 13..=16) {
            let before_files = folder_files(folder.path());
            let before_pages = (
                pages(&members[copy], "active").await,
                pages(&members[copy], "archived").await,
            );
            sync_one(&members[copy], folder.path(), Some(&person), &mut writers).await;
            progress.synced(folder.path(), copy);
            did_something = before_files != folder_files(folder.path())
                || before_pages
                    != (
                        pages(&members[copy], "active").await,
                        pages(&members[copy], "archived").await,
                    );
        } else if action == 10 || action == 12 {
            if action == 12 && rebuilt {
                steps.last_mut().unwrap().push_str(" (already rebuilt)");
                continue;
            }
            if action == 12 {
                let mut elsewhere_pages = BTreeSet::new();
                let mut elsewhere_lines = BTreeSet::new();
                for (other, member) in members.iter().enumerate() {
                    if other != copy {
                        for (id, _, content) in pages(member, "active")
                            .await
                            .into_iter()
                            .chain(pages(member, "archived").await)
                        {
                            elsewhere_pages.insert(id);
                            elsewhere_lines.extend(content.lines().map(str::to_owned));
                        }
                    }
                }
                for (record_id, page_id, device) in progress.pending_deletes[copy].drain(..) {
                    if let Some(record) = model.get_mut(&record_id) {
                        record.permanent.remove(&device);
                        record.permanently_deleted_ids.remove(&page_id);
                        record.deleted = !record.permanent.is_empty();
                    }
                }
                for (record_id, line) in progress.pending_replaced[copy].drain(..) {
                    if progress.synced_lines.contains(&line) || elsewhere_lines.contains(&line) {
                        if let Some(record) = model.get_mut(&record_id) {
                            record.person_lines.insert(line);
                        }
                    }
                }
                model.retain(|id, record| {
                    if record.created_on == Some(copy)
                        && !progress.synced_pages.contains(id)
                        && !elsewhere_pages.contains(id)
                    {
                        return false;
                    }
                    record.person_lines.retain(|line| {
                        record.line_copy.get(line) != Some(&copy)
                            || progress.synced_lines.contains(line)
                            || elsewhere_lines.contains(line)
                    });
                    true
                });
                files[copy] = "rebuilt.db";
                rebuilt = true;
            }
            // Remove the handle from the array before reopening the same database.
            let member = members.remove(copy);
            let member = reopen(member, files[copy], action == 12).await;
            members.insert(copy, member);
            if action == 12 {
                sync_one(&members[copy], folder.path(), Some(&person), &mut writers).await;
                progress.synced(folder.path(), copy);
            }
        } else {
            let status = if action == 6 { "archived" } else { "active" };
            let candidates = pages(&members[copy], status).await;
            if candidates.is_empty() {
                steps.last_mut().unwrap().push_str(" (no eligible page)");
                continue;
            }
            let (id, _, content) = &candidates[rng.pick(candidates.len())];
            let id = id.clone();
            let content = content.clone();
            steps.last_mut().unwrap().push_str(&format!(" {id}"));
            // A conflict can create a second page ID with the same lines.
            // Keep its lines in the original page's model.
            let record_id = if model.contains_key(&id) {
                id.clone()
            } else {
                model
                    .iter()
                    .find(|(_, record)| content.lines().any(|line| record.all_lines.contains(line)))
                    .map(|(original, _)| original.clone())
                    .unwrap_or_else(|| id.clone())
            };
            model.entry(record_id.clone()).or_default();
            match action {
                1 | 2 | 3 | 11 => {
                    let mut lines: Vec<String> = content.lines().map(str::to_owned).collect();
                    let text = format!(
                        "{} {seed}-{n}-0.",
                        if action == 3 { "AI" } else { "person" }
                    );
                    let record = model.get_mut(&record_id).unwrap();
                    record.all_lines.insert(text.clone());
                    if action == 2 || action == 3 || action == 11 {
                        lines.push(text.clone());
                    } else if !lines.is_empty() {
                        let index = rng.pick(lines.len());
                        steps
                            .last_mut()
                            .unwrap()
                            .push_str(&format!(" line {index} {:?}", lines[index]));
                        if action == 1 && record.person_lines.remove(&lines[index]) {
                            progress.pending_replaced[copy]
                                .push((record_id.clone(), lines[index].clone()));
                        }
                        lines[index] = text.clone();
                    } else {
                        lines.push(text.clone());
                    }
                    if action != 3 {
                        record.line_copy.insert(text.clone(), copy);
                        record.person_lines.insert(text.clone());
                    }
                    if action == 3 {
                        members[copy].ai_edit(&id, &lines.join("\n")).await;
                        assert!(
                            members[copy]
                                .content(&id)
                                .await
                                .lines()
                                .any(|line| line == text),
                            "AI edit did not land"
                        );
                    } else {
                        members[copy].edit(&id, &lines.join("\n")).await;
                    }
                    if action == 11 {
                        let member = members.remove(copy);
                        let member = reopen(member, files[copy], false).await;
                        members.insert(copy, member);
                    }
                    progress.edited(&record_id, copy);
                }
                4 => {
                    members[copy]
                        .rename(&id, &format!("Renamed {seed}-{n}"))
                        .await
                }
                5 => members[copy].archive(&id).await,
                6 => {
                    members[copy].restore(&id).await;
                    model.get_mut(&record_id).unwrap().deleted = false;
                }
                8 => {
                    let device = share_settings_at(&members[copy].settings(), &Scope::Library)
                        .unwrap()
                        .unwrap()
                        .device_id;
                    assert!(!device.is_empty(), "library copy has no device ID");
                    members[copy].delete_for_good(&id).await;
                    let record = model.get_mut(&record_id).unwrap();
                    record.deleted = true;
                    record.permanent.insert(device.clone());
                    record.permanently_deleted_ids.insert(id.clone());
                    progress.pending_deletes[copy].push((record_id, id, device));
                }
                _ => unreachable!(),
            }
        }
        progress.done += usize::from(did_something);
    }

    *step = 61;
    steps.push("61: settle and check".into());
    let mut settled = false;
    for _ in 0..12 {
        let before_files = folder_files(folder.path());
        let before_pages = snapshot(&members).await;
        round(&members, folder.path(), &person, &mut writers).await;
        if before_files == folder_files(folder.path()) && before_pages == snapshot(&members).await {
            settled = true;
            break;
        }
    }
    assert!(settled, "did not settle in 12 rounds");
    let states = snapshot(&members).await;
    for state in &states[1..] {
        assert_eq!(state.0, states[0].0, "active pages differ");
        assert_eq!(state.1, states[0].1, "archived pages differ");
    }
    for (copy, (active, archived)) in states.iter().enumerate() {
        let mut titles = BTreeSet::new();
        for (_, title, _) in active.iter().chain(archived) {
            assert!(
                !title.trim().is_empty(),
                "copy {} has an empty title",
                copy + 1
            );
        }
        for (_, title, _) in active {
            assert!(
                titles.insert(title),
                "copy {} repeats title {title:?}",
                copy + 1
            );
        }
        for (id, record) in &model {
            let contents = active.iter().chain(archived).map(|(_, _, text)| text);
            for line in &record.person_lines {
                let found = contents
                    .clone()
                    .any(|text| text.lines().any(|got| got == line));
                assert_eq!(
                    found,
                    !record.deleted,
                    "copy {} page {id} person line {line:?}",
                    copy + 1
                );
            }
            if !record.permanent.is_empty() {
                for deleted_id in &record.permanently_deleted_ids {
                    assert!(
                        !active
                            .iter()
                            .chain(archived)
                            .any(|(page_id, _, _)| page_id == deleted_id),
                        "copy {} has permanently deleted page {deleted_id}",
                        copy + 1
                    );
                }
                for line in &record.all_lines {
                    assert!(
                        !contents
                            .clone()
                            .any(|text| text.lines().any(|got| got == line)),
                        "copy {} has permanently deleted text {line:?}",
                        copy + 1
                    );
                }
            }
        }
    }
    // Library page versions record the writing device. Track other changed
    // folder files at each sync as well, so they are checked too.
    for (path, bytes) in folder_files(folder.path()) {
        let mut devices = writers.get(&path).cloned().unwrap_or_default();
        if path
            .components()
            .any(|part| part.as_os_str() == version::PAGES_DIR)
        {
            if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
                if version::version_sha(name).is_some() {
                    if let Some(device) = version::parse(name, &bytes).unwrap().meta.device {
                        devices.insert(device);
                    }
                }
            }
        }
        for record in model
            .values()
            .filter(|record| !record.permanent.is_disjoint(&devices))
        {
            for line in &record.all_lines {
                assert!(
                    !String::from_utf8_lossy(&bytes).contains(line),
                    "deleted text {line:?} remains in {}",
                    path.display()
                );
            }
        }
    }
    let before = folder_files(folder.path());
    round(&members, folder.path(), &person, &mut writers).await;
    assert_eq!(
        before,
        folder_files(folder.path()),
        "another round changed the folder"
    );
}

#[tokio::test]
async fn ai_change_to_person_line_preserves_it_on_all_copies() {
    use wenlan_types::requests::UpdatePageRequest;

    let folder = tempfile::tempdir().unwrap();
    let members = vec![
        Member::new("One").await,
        Member::new("Two").await,
        Member::new("Three").await,
    ];
    let mut writers = Writers::new();
    sync_one(&members[0], folder.path(), None, &mut writers).await;
    let person = members[0].library_member_id();
    sync_one(&members[1], folder.path(), Some(&person), &mut writers).await;
    sync_one(&members[2], folder.path(), Some(&person), &mut writers).await;
    let original = "The person wrote this sentence.";
    let id = members[0]
        .write("Person's page", original, WriteSpaceTarget::Uncategorized)
        .await;
    round(&members, folder.path(), &person, &mut writers).await;

    let page = members[1].page(&id).await.unwrap();
    crate::post_write::update_page(
        &members[1].db,
        &id,
        UpdatePageRequest {
            content: "The AI changed this sentence.".to_string(),
            source_memory_ids: Vec::new(),
            expected_version: Some(page.version),
            caller_id: None,
            operation_id: None,
        },
        "agent_refresh",
        false,
        None,
        None,
    )
    .await
    .unwrap();

    let mut settled = false;
    for _ in 0..12 {
        let before_files = folder_files(folder.path());
        let before_pages = snapshot(&members).await;
        round(&members, folder.path(), &person, &mut writers).await;
        if before_files == folder_files(folder.path()) && before_pages == snapshot(&members).await {
            settled = true;
            break;
        }
    }
    assert!(settled, "did not settle in 12 rounds");
    for member in &members {
        assert_eq!(member.content(&id).await, original);
    }
}

#[tokio::test]
async fn three_copies_random_steps() {
    let mut failures = Vec::new();
    for seed in 1..=40 {
        let mut step = 0;
        let mut steps = Vec::new();
        let mut progress = Progress::default();
        let result = AssertUnwindSafe(run_seed(seed, &mut step, &mut steps, &mut progress))
            .catch_unwind()
            .await;
        println!(
            "seed {seed}: {} steps did something, {} pairs of edits on the same page across copies between syncs",
            progress.done, progress.clashes
        );
        if let Err(error) = result {
            let message = error
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| error.downcast_ref::<&str>().copied())
                .unwrap_or("non-string panic");
            failures.push(format!(
                "seed {seed}, step {step}: {}\nsteps: {}",
                message.replace('\n', " "),
                steps.join(" | ")
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} seed(s) failed:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
