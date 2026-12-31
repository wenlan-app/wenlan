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

async fn run_seed(seed: u64, step: &mut usize, steps: &mut Vec<String>) {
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

    for n in 1..=60 {
        *step = n;
        let copy = rng.pick(3);
        let action = rng.pick(13);
        let label = [
            "create",
            "person edit",
            "person add",
            "AI edit",
            "rename",
            "archive",
            "restore",
            "delete",
            "delete for good",
            "sync",
            "restart",
            "power cut",
            "rebuild",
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
                    all_lines,
                    ..Default::default()
                },
            );
            steps
                .last_mut()
                .unwrap()
                .push_str(&format!(" {id} {title}"));
        } else if action == 9 {
            sync_one(&members[copy], folder.path(), Some(&person), &mut writers).await;
        } else if action == 10 || action == 12 {
            if action == 12 && rebuilt {
                steps.last_mut().unwrap().push_str(" (already rebuilt)");
                continue;
            }
            if action == 12 {
                files[copy] = "rebuilt.db";
                rebuilt = true;
            }
            // Remove the handle from the array before reopening the same database.
            let member = members.remove(copy);
            let member = reopen(member, files[copy], action == 12).await;
            members.insert(copy, member);
            if action == 12 {
                sync_one(&members[copy], folder.path(), Some(&person), &mut writers).await;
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
                    if action == 2 || action == 11 {
                        lines.push(text.clone());
                    } else if !lines.is_empty() {
                        let index = rng.pick(lines.len());
                        steps
                            .last_mut()
                            .unwrap()
                            .push_str(&format!(" line {index} {:?}", lines[index]));
                        if action == 1 {
                            record.person_lines.remove(&lines[index]);
                        }
                        lines[index] = text.clone();
                    } else {
                        lines.push(text.clone());
                    }
                    if action != 3 {
                        record.person_lines.insert(text);
                    }
                    if action == 3 {
                        members[copy].ai_edit(&id, &lines.join("\n")).await;
                    } else {
                        members[copy].edit(&id, &lines.join("\n")).await;
                    }
                    if action == 11 {
                        let member = members.remove(copy);
                        let member = reopen(member, files[copy], false).await;
                        members.insert(copy, member);
                    }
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
                7 => {
                    members[copy].db.delete_page(&id).await.unwrap();
                    model.get_mut(&record_id).unwrap().deleted = true;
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
                    record.permanent.insert(device);
                    record.permanently_deleted_ids.insert(id.clone());
                }
                _ => unreachable!(),
            }
        }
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
async fn three_copies_random_steps() {
    let mut failures = Vec::new();
    for seed in 1..=40 {
        let mut step = 0;
        let mut steps = Vec::new();
        let result = AssertUnwindSafe(run_seed(seed, &mut step, &mut steps))
            .catch_unwind()
            .await;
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
