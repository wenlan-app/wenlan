// SPDX-License-Identifier: Apache-2.0
//! Three independently changing databases sharing one library folder.

use std::collections::{BTreeMap, BTreeSet};
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures::FutureExt;
use wenlan_types::WriteSpaceTarget;

use super::sync_tests::{folder_files, Member};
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
    had_delete_ids: BTreeSet<String>,
    edited_on: BTreeSet<usize>,
    deletion_safe: bool,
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
        let read = version::read_folder(&super::library::engine_folder(folder));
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

fn check(failures: &mut Vec<String>, name: &str, run: impl FnOnce()) {
    if let Err(error) = std::panic::catch_unwind(AssertUnwindSafe(run)) {
        let message = error
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| error.downcast_ref::<&str>().copied())
            .unwrap_or("non-string panic");
        failures.push(format!("{name}: {}", message.replace('\n', " ")));
    }
}

async fn run_seed(
    seed: u64,
    step: &mut usize,
    steps: &mut Vec<String>,
    progress: &mut Progress,
) -> Vec<String> {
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
        let action = rng.pick(18);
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
            "person add",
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
            let mut candidates = pages(&members[copy], status).await;
            candidates.sort_by(|a, b| (&a.1, &a.2).cmp(&(&b.1, &b.2)));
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
                    .filter(|(_, record)| {
                        content.lines().any(|line| record.all_lines.contains(line))
                    })
                    .min_by(|(_, a), (_, b)| a.all_lines.cmp(&b.all_lines))
                    .map(|(original, _)| original.clone())
                    .unwrap_or_else(|| id.clone())
            };
            model.entry(record_id.clone()).or_default();
            if matches!(action, 1..=6 | 11 | 17) {
                let record = model.get_mut(&record_id).unwrap();
                if record.deleted {
                    record.deletion_safe = false;
                }
                if matches!(action, 1..=4 | 11 | 17) {
                    record.edited_on.insert(copy);
                }
            }
            match action {
                1 | 2 | 3 | 11 | 17 => {
                    let mut lines: Vec<String> = content.lines().map(str::to_owned).collect();
                    let text = format!(
                        "{} {seed}-{n}-0.",
                        if action == 3 { "AI" } else { "person" }
                    );
                    let record = model.get_mut(&record_id).unwrap();
                    record.all_lines.insert(text.clone());
                    if matches!(action, 2 | 3 | 11 | 17) {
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
                    let record = model.get_mut(&record_id).unwrap();
                    record.deleted = false;
                    record.permanent.clear();
                    record.permanently_deleted_ids.clear();
                    for pending in &mut progress.pending_deletes {
                        pending.retain(|(pending_id, _, _)| pending_id != &record_id);
                    }
                }
                8 => {
                    let device = share_settings_at(&members[copy].settings(), &Scope::Library)
                        .unwrap()
                        .unwrap()
                        .device_id;
                    assert!(!device.is_empty(), "library copy has no device ID");
                    // Only assert deletion when no other copy has made an edit
                    // that this copy might not have seen, and their bodies agree.
                    let mut deletion_safe = model[&record_id].permanent.is_empty()
                        && model[&record_id]
                            .edited_on
                            .iter()
                            .all(|other| *other == copy);
                    for (other, member) in members.iter().enumerate() {
                        if other != copy {
                            deletion_safe &= member
                                .page(&id)
                                .await
                                .is_some_and(|page| page.content == content);
                        }
                    }
                    members[copy].delete_for_good(&id).await;
                    let record = model.get_mut(&record_id).unwrap();
                    record.deleted = true;
                    record.deletion_safe = deletion_safe;
                    record.had_delete_ids.insert(id.clone());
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
    let mut failures = Vec::new();
    if !settled {
        failures.push("settle: did not settle in 12 rounds".to_string());
    }
    let states = snapshot(&members).await;
    let deleted_ids: BTreeSet<_> = model
        .values()
        .flat_map(|record| record.had_delete_ids.iter().cloned())
        .collect();
    let devices: Vec<_> = members
        .iter()
        .map(|member| {
            share_settings_at(&member.settings(), &Scope::Library)
                .unwrap()
                .unwrap()
                .device_id
        })
        .collect();
    let files = folder_files(folder.path());

    check(&mut failures, "active pages", || {
        for state in &states[1..] {
            assert_eq!(state.0, states[0].0, "active pages differ");
        }
    });
    check(&mut failures, "archived pages", || {
        let comparable = |pages: &Pages| -> Pages {
            pages
                .iter()
                .filter(|(id, _, _)| !deleted_ids.contains(id))
                .cloned()
                .collect()
        };
        for state in &states[1..] {
            assert_eq!(
                comparable(&state.1),
                comparable(&states[0].1),
                "archived pages differ"
            );
        }
    });
    check(&mut failures, "titles", || {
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
        }
    });
    check(&mut failures, "person lines", || {
        for (copy, (active, archived)) in states.iter().enumerate() {
            for (id, record) in &model {
                if record.deleted {
                    continue;
                }
                for line in &record.person_lines {
                    assert!(
                        active
                            .iter()
                            .chain(archived)
                            .any(|(_, _, text)| text.lines().any(|got| got == line)),
                        "copy {} page {id} missing person line {line:?}",
                        copy + 1
                    );
                }
            }
        }
    });
    check(&mut failures, "permanent deletion", || {
        for (copy, (active, archived)) in states.iter().enumerate() {
            for record in model.values().filter(|record| {
                record.deleted && record.deletion_safe && record.permanent.contains(&devices[copy])
            }) {
                for id in &record.permanently_deleted_ids {
                    assert!(
                        !active
                            .iter()
                            .chain(archived)
                            .any(|(page_id, _, _)| page_id == id),
                        "copy {} has permanently deleted page {id}",
                        copy + 1
                    );
                }
                for line in &record.all_lines {
                    assert!(
                        !active
                            .iter()
                            .chain(archived)
                            .any(|(_, _, text)| text.lines().any(|got| got == line)),
                        "copy {} has permanently deleted text {line:?}",
                        copy + 1
                    );
                }
            }
        }
        // A deleting copy removes its own files, not the other copies' files.
        for (path, bytes) in &files {
            let mut file_devices = writers.get(path).cloned().unwrap_or_default();
            if path
                .components()
                .any(|part| part.as_os_str() == version::PAGES_DIR)
            {
                if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
                    if version::version_sha(name).is_some() {
                        if let Some(device) = version::parse(name, bytes).unwrap().meta.device {
                            file_devices.insert(device);
                        }
                    }
                }
            }
            for record in model.values().filter(|record| {
                record.deleted
                    && record.deletion_safe
                    && !record.permanent.is_disjoint(&file_devices)
            }) {
                for line in &record.all_lines {
                    assert!(
                        !String::from_utf8_lossy(bytes).contains(line),
                        "deleted text {line:?} remains in {}",
                        path.display()
                    );
                }
            }
        }
    });
    let result = AssertUnwindSafe(round(&members, folder.path(), &person, &mut writers))
        .catch_unwind()
        .await;
    check(&mut failures, "another sync", || {
        assert!(result.is_ok(), "sync panicked");
        assert_eq!(
            files,
            folder_files(folder.path()),
            "another round changed the folder"
        );
    });
    failures
}

async fn fixed_copies(count: usize, folder: &Path) -> (Vec<Member>, String, Writers, String) {
    let mut members = Vec::new();
    for name in ["One", "Two", "Three"].into_iter().take(count) {
        members.push(Member::new(name).await);
    }
    let mut writers = Writers::new();
    sync_one(&members[0], folder, None, &mut writers).await;
    let person = members[0].library_member_id();
    for member in &members[1..] {
        sync_one(member, folder, Some(&person), &mut writers).await;
    }
    let id = members[0]
        .write(
            "Page",
            "First line.\nSecond line.",
            WriteSpaceTarget::Uncategorized,
        )
        .await;
    settle(&members, folder, &person, &mut writers).await;
    (members, person, writers, id)
}

async fn settle(members: &[Member], folder: &Path, person: &str, writers: &mut Writers) {
    for _ in 0..12 {
        let before_files = folder_files(folder);
        let before_pages = snapshot(members).await;
        round(members, folder, person, writers).await;
        if before_files == folder_files(folder) && before_pages == snapshot(members).await {
            return;
        }
    }
    panic!("did not settle in 12 rounds");
}

async fn assert_line_on_every_copy(members: &[Member], line: &str) {
    for (copy, member) in members.iter().enumerate() {
        let active = pages(member, "active").await;
        let archived = pages(member, "archived").await;
        assert!(
            active
                .iter()
                .chain(&archived)
                .any(|(_, _, body)| body.lines().any(|got| got == line)),
            "copy {} lost {line:?}",
            copy + 1
        );
    }
}

#[tokio::test]
#[ignore = "UX-ANYWHERE-12: the line stays only in the page's history until the losing side becomes a suggestion"]
async fn person_line_under_a_later_ai_edit_is_not_lost() {
    let folder = tempfile::tempdir().unwrap();
    let (members, person, mut writers, id) = fixed_copies(2, folder.path()).await;
    let line = "A person's new line.";
    members[0]
        .edit(&id, "First line.\nSecond line.\nA person's new line.")
        .await;
    sync_one(&members[0], folder.path(), Some(&person), &mut writers).await;
    members[0]
        .ai_edit(
            &id,
            "First line.\nSecond line.\nA person's new line.\nAI line.",
        )
        .await;
    members[1]
        .edit(&id, "First line.\nSecond line edited by a person.")
        .await;
    settle(&members, folder.path(), &person, &mut writers).await;
    let mut line_on_copies = Vec::new();
    for member in &members {
        line_on_copies.push(
            pages(member, "active")
                .await
                .iter()
                .chain(&pages(member, "archived").await)
                .any(|(_, _, body)| body.lines().any(|got| got == line)),
        );
    }
    let line_in_a_history = members[0]
        .history(&id)
        .await
        .iter()
        .any(|entry| entry.content.lines().any(|got| got == line));
    println!("line on copies: {line_on_copies:?}; in copy A history: {line_in_a_history}");
    assert_line_on_every_copy(&members, line).await;
    assert!(line_in_a_history, "copy A's page history lost {line:?}");
}

#[tokio::test]
#[ignore = "UX-ANYWHERE-12: the line stays only in the page's history until the losing side becomes a suggestion"]
async fn person_line_under_a_later_ai_edit_survives_delete_and_restore() {
    let folder = tempfile::tempdir().unwrap();
    let (members, person, mut writers, id) = fixed_copies(3, folder.path()).await;
    let line = "A person's new line.";
    members[0]
        .edit(&id, "First line.\nSecond line.\nA person's new line.")
        .await;
    sync_one(&members[0], folder.path(), Some(&person), &mut writers).await;
    members[0]
        .ai_edit(
            &id,
            "First line.\nSecond line.\nA person's new line.\nAI line.",
        )
        .await;
    members[2].delete_for_good(&id).await;
    sync_one(&members[2], folder.path(), Some(&person), &mut writers).await;
    members[1]
        .edit(&id, "First line.\nSecond line edited by a person.")
        .await;
    sync_one(&members[1], folder.path(), Some(&person), &mut writers).await;
    members[1].restore(&id).await;
    settle(&members, folder.path(), &person, &mut writers).await;
    assert_line_on_every_copy(&members, line).await;
}

#[tokio::test]
async fn rename_reaches_a_copy_where_the_page_is_archived() {
    let folder = tempfile::tempdir().unwrap();
    let (members, person, mut writers, id) = fixed_copies(2, folder.path()).await;
    members[1].rename(&id, "Renamed page").await;
    sync_one(&members[1], folder.path(), Some(&person), &mut writers).await;
    members[0].archive(&id).await;
    settle(&members, folder.path(), &person, &mut writers).await;
    let title = members[0].page(&id).await.unwrap().title;
    for member in &members {
        assert_eq!(member.page(&id).await.unwrap().title, title);
    }
    assert_eq!(members[0].page(&id).await.unwrap().status, "archived");
    members[0].restore(&id).await;
    settle(&members, folder.path(), &person, &mut writers).await;
    for member in &members {
        assert_eq!(member.page(&id).await.unwrap().title, "Renamed page");
    }
}

#[tokio::test]
async fn archived_page_with_a_taken_title_does_not_change_again() {
    let folder = tempfile::tempdir().unwrap();
    let (members, person, mut writers, id) = fixed_copies(2, folder.path()).await;
    members[0].archive(&id).await;
    sync_one(&members[0], folder.path(), Some(&person), &mut writers).await;
    sync_one(&members[1], folder.path(), Some(&person), &mut writers).await;
    members[1].restore(&id).await;
    members[1].rename(&id, "Renamed page").await;
    members[1].archive(&id).await;
    sync_one(&members[1], folder.path(), Some(&person), &mut writers).await;
    members[0]
        .write(
            "Renamed page",
            "Another page.",
            WriteSpaceTarget::Uncategorized,
        )
        .await;
    sync_one(&members[0], folder.path(), Some(&person), &mut writers).await;
    sync_one(&members[0], folder.path(), Some(&person), &mut writers).await;
    let page = members[0].page(&id).await.unwrap();
    assert_eq!(page.status, "archived");
    assert_ne!(page.title, "Renamed page");
    assert_ne!(page.title, "Page");
    sync_one(&members[0], folder.path(), Some(&person), &mut writers).await;
    assert_eq!(members[0].page(&id).await.unwrap().version, page.version);
}

#[tokio::test]
async fn restore_made_after_a_delete_wins_even_if_the_deleting_copy_syncs_late() {
    let folder = tempfile::tempdir().unwrap();
    let (members, person, mut writers, id) = fixed_copies(3, folder.path()).await;
    members[0].archive(&id).await;
    sync_one(&members[0], folder.path(), Some(&person), &mut writers).await;
    members[2].delete_for_good(&id).await;
    members[0].restore(&id).await;
    sync_one(&members[0], folder.path(), Some(&person), &mut writers).await;
    sync_one(&members[2], folder.path(), Some(&person), &mut writers).await;
    settle(&members, folder.path(), &person, &mut writers).await;
    for (copy, member) in members[..2].iter().enumerate() {
        assert_eq!(
            member.page(&id).await.unwrap().status,
            "active",
            "copy {} should have the restored page active",
            copy + 1
        );
    }
}

#[tokio::test]
async fn person_line_on_a_page_archived_before_sync_is_not_lost() {
    let folder = tempfile::tempdir().unwrap();
    let (members, person, mut writers, id) = fixed_copies(3, folder.path()).await;
    let line = "A person's new line.";
    members[0]
        .edit(&id, "First line.\nSecond line.\nA person's new line.")
        .await;
    members[0].archive(&id).await;
    members[1]
        .edit(&id, "First line.\nSecond line edited by a person.")
        .await;
    sync_one(&members[1], folder.path(), Some(&person), &mut writers).await;
    sync_one(&members[0], folder.path(), Some(&person), &mut writers).await;
    settle(&members, folder.path(), &person, &mut writers).await;
    assert_line_on_every_copy(&members, line).await;
}

#[tokio::test]
async fn person_line_survives_archives_on_both_copies_and_restore() {
    let folder = tempfile::tempdir().unwrap();
    let (members, person, mut writers, id) = fixed_copies(3, folder.path()).await;
    let line = "A person's new line.";
    members[0]
        .edit(&id, "First line.\nSecond line.\nA person's new line.")
        .await;
    members[0].archive(&id).await;
    sync_one(&members[0], folder.path(), Some(&person), &mut writers).await;
    members[1].archive(&id).await;
    sync_one(&members[1], folder.path(), Some(&person), &mut writers).await;
    let read = version::read_folder(&super::library::engine_folder(folder.path()));
    let winner = version::head(&read.pages[&id]).unwrap().winner;
    let other_device = share_settings_at(&members[1].settings(), &Scope::Library)
        .unwrap()
        .unwrap()
        .device_id;
    assert_eq!(winner.meta.device.as_deref(), Some(other_device.as_str()));
    sync_one(&members[0], folder.path(), Some(&person), &mut writers).await;
    let before_share = folder_files(folder.path());
    sync_one(&members[0], folder.path(), Some(&person), &mut writers).await;
    let after_share = folder_files(folder.path());
    assert_ne!(before_share, after_share);
    sync_one(&members[0], folder.path(), Some(&person), &mut writers).await;
    assert_eq!(after_share, folder_files(folder.path()));
    members[1].restore(&id).await;
    settle(&members, folder.path(), &person, &mut writers).await;
    assert_line_on_every_copy(&members, line).await;
}

#[tokio::test]
async fn conflicting_person_line_on_a_page_archived_before_sync_is_not_lost() {
    let folder = tempfile::tempdir().unwrap();
    let (members, person, mut writers, id) = fixed_copies(3, folder.path()).await;
    let line = "The archived person's line.";
    members[0]
        .edit(&id, "First line.\nThe archived person's line.")
        .await;
    members[0].archive(&id).await;
    members[1]
        .edit(&id, "First line.\nThe other person's line.")
        .await;
    sync_one(&members[1], folder.path(), Some(&person), &mut writers).await;
    sync_one(&members[0], folder.path(), Some(&person), &mut writers).await;
    let read = version::read_folder(&super::library::engine_folder(folder.path()));
    let winner = version::head(&read.pages[&id]).unwrap().winner;
    let other_device = share_settings_at(&members[1].settings(), &Scope::Library)
        .unwrap()
        .unwrap()
        .device_id;
    assert_eq!(winner.meta.device.as_deref(), Some(other_device.as_str()));
    settle(&members, folder.path(), &person, &mut writers).await;
    assert_line_on_every_copy(&members, line).await;
}

/// Both archived it, and the one that wins locked it too.
#[tokio::test]
async fn person_line_is_not_lost_when_the_other_copy_locks_and_archives_the_page() {
    let folder = tempfile::tempdir().unwrap();
    let (members, person, mut writers, id) = fixed_copies(3, folder.path()).await;
    let line = "A person's new line.";
    members[0]
        .edit(&id, "First line.\nSecond line.\nA person's new line.")
        .await;
    members[0].archive(&id).await;
    members[1]
        .db
        .set_page_review_required(&id, true)
        .await
        .unwrap();
    members[1].archive(&id).await;
    sync_one(&members[1], folder.path(), Some(&person), &mut writers).await;
    sync_one(&members[0], folder.path(), Some(&person), &mut writers).await;
    settle(&members, folder.path(), &person, &mut writers).await;
    members[1].restore(&id).await;
    settle(&members, folder.path(), &person, &mut writers).await;
    assert_line_on_every_copy(&members, line).await;
}

/// The copy that archived it offline never makes a second page of the text
/// that was deleted for good.
#[tokio::test]
async fn a_page_deleted_for_good_does_not_come_back_as_a_page_of_its_own() {
    let folder = tempfile::tempdir().unwrap();
    let (members, person, mut writers, id) = fixed_copies(3, folder.path()).await;
    members[0].archive(&id).await;
    members[2].delete_for_good(&id).await;
    for _ in 0..2 {
        sync_one(&members[2], folder.path(), Some(&person), &mut writers).await;
    }
    members[1]
        .edit(&id, "Written by a person who did not see the delete.")
        .await;
    sync_one(&members[1], folder.path(), Some(&person), &mut writers).await;
    for _ in 0..3 {
        sync_one(&members[0], folder.path(), Some(&person), &mut writers).await;
    }
    settle(&members, folder.path(), &person, &mut writers).await;
    for member in &members {
        let pages = member.db.list_pages("active", 100, 0).await.unwrap();
        let others: Vec<_> = pages.iter().filter(|page| page.id != id).collect();
        assert!(others.is_empty(), "{}: {others:?}", member.name);
    }
}

/// Nor does a copy that only holds the deleted text, in step with the version
/// the delete took.
#[tokio::test]
async fn ux_anywhere_12_text_deleted_for_good_stays_gone_when_a_later_edit_wins() {
    let folder = tempfile::tempdir().unwrap();
    let (members, person, mut writers, id) = fixed_copies(3, folder.path()).await;
    members[0].edit(&id, "First line.\nDeleted words.").await;
    for at in [0, 2] {
        sync_one(&members[at], folder.path(), Some(&person), &mut writers).await;
    }
    members[2].delete_for_good(&id).await;
    for _ in 0..2 {
        sync_one(&members[2], folder.path(), Some(&person), &mut writers).await;
    }
    let line = "Written by a person who did not see the delete.";
    members[1].edit(&id, line).await;
    sync_one(&members[1], folder.path(), Some(&person), &mut writers).await;
    for _ in 0..3 {
        sync_one(&members[0], folder.path(), Some(&person), &mut writers).await;
    }
    settle(&members, folder.path(), &person, &mut writers).await;
    for member in &members {
        for status in ["active", "archived"] {
            for page in member.db.list_pages(status, 100, 0).await.unwrap() {
                let shown = (member.name, page.content);
                assert!(!shown.1.contains("Deleted words"), "{status}: {shown:?}");
            }
        }
        assert_eq!(member.content(&id).await, line);
    }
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

const SEEDS: &[u64] = &[1, 9, 11];
const AI_EDIT: &str = "UX-ANYWHERE-12, an AI edit on top of the person's line lost";
const DELETED: &str = "D150, deleted for good elsewhere";
const REBUILT: &str = "the computer that wrote the line was rebuilt before it could join it";
const JOINED: &str = "another computer that once held the line marks it as joined";
const KNOWN: &[(u64, &str, &str)] = &[
    (2, AI_EDIT, "person lines"),
    (10, AI_EDIT, "person lines"),
    (12, DELETED, "person lines"),
    (14, AI_EDIT, "person lines"),
    (17, AI_EDIT, "person lines"),
    (18, REBUILT, "person lines"),
    (20, JOINED, "person lines"),
    (25, AI_EDIT, "person lines"),
    (26, AI_EDIT, "person lines"),
    (27, DELETED, "person lines"),
    (28, AI_EDIT, "person lines"),
    (29, AI_EDIT, "person lines"),
    (32, DELETED, "person lines"),
    (34, AI_EDIT, "person lines"),
    (35, DELETED, "person lines"),
    (39, DELETED, "person lines"),
];

async fn random_steps(seeds: impl IntoIterator<Item = u64>) {
    let mut failures = Vec::new();
    for seed in seeds {
        let started = std::time::Instant::now();
        if let Some((_, finding, check)) =
            KNOWN.iter().find(|(known_seed, _, _)| *known_seed == seed)
        {
            println!("seed {seed}: known {finding} ({check})");
        }
        let mut step = 0;
        let mut steps = Vec::new();
        let mut progress = Progress::default();
        let result = AssertUnwindSafe(run_seed(seed, &mut step, &mut steps, &mut progress))
            .catch_unwind()
            .await;
        println!(
            "seed {seed}: {:?}, {} steps did something, {} pairs of edits on the same page across copies between syncs",
            started.elapsed(), progress.done, progress.clashes
        );
        if let Ok(check_failures) = &result {
            let known = KNOWN.iter().find(|(known_seed, _, _)| *known_seed == seed);
            if let Some((_, finding, check)) = known {
                if check_failures.iter().any(|failure| {
                    failure
                        .split_once(": ")
                        .is_some_and(|(name, _)| name == *check)
                }) {
                    println!("seed {seed}: {finding} still fails ({check})");
                } else {
                    println!("seed {seed}: {finding} now passes ({check})");
                }
            }
            let unexpected: Vec<_> = check_failures
                .iter()
                .filter(|failure| {
                    !known.is_some_and(|(_, _, check)| {
                        failure
                            .split_once(": ")
                            .is_some_and(|(name, _)| name == *check)
                    })
                })
                .cloned()
                .collect();
            if !unexpected.is_empty() {
                failures.push(format!(
                    "seed {seed}, step {step}: {}\nsteps: {}",
                    unexpected.join(" | "),
                    steps.join(" | ")
                ));
            }
        }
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

#[tokio::test]
async fn three_copies_random_steps() {
    random_steps(SEEDS.iter().copied()).await;
}

#[tokio::test]
#[ignore]
async fn three_copies_random_steps_long() {
    random_steps(1..=40).await;
}
