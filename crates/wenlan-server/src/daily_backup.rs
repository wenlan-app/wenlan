// SPDX-License-Identifier: Apache-2.0
//! One dated copy of the library, the rules and the skills a day
//! (`wenlan_core::store::backup`), and only after a change.

use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use wenlan_core::store::backup::{self, Backup, Places};

use crate::state::SharedState;

/// Never in a daemon's first minutes, like the file copy's check.
const FIRST_AFTER: Duration = Duration::from_secs(10 * 60);
const EVERY: i64 = 24 * 60 * 60;
/// The database copy waits for no reader, so one that meets the file copy
/// reading is tried again soon; a failure that lasts is tried less often.
const TICK: Duration = Duration::from_secs(60);
const LONGEST_WAIT: Duration = Duration::from_secs(60 * 60);
/// A reader is done soon: the file copy's check, which starts at the same
/// minute as the first backup, takes some minutes on a large library.
const LONGEST_WAIT_FOR_A_READER: Duration = Duration::from_secs(5 * 60);
/// Free space left after a backup.
const SPARE_BYTES: u64 = 512 * 1024 * 1024;

/// `WENLAN_DAILY_BACKUP_FIRST_SECS` lets a check see a backup without
/// waiting ten minutes.
fn first_after() -> Duration {
    std::env::var("WENLAN_DAILY_BACKUP_FIRST_SECS")
        .ok()
        .and_then(|value| value.trim().parse().ok())
        .map(Duration::from_secs)
        .unwrap_or(FIRST_AFTER)
}

pub fn start(shared: SharedState, shutdown: tokio::sync::watch::Receiver<bool>) {
    tokio::spawn(run(shared, shutdown));
}

async fn run(shared: SharedState, mut shutdown: tokio::sync::watch::Receiver<bool>) {
    let mut wait = first_after();
    let mut after_failure = TICK;
    loop {
        tokio::select! {
            _ = tokio::time::sleep(wait) => {}
            _ = shutdown.changed() => {}
        }
        if *shutdown.borrow() {
            return;
        }
        match tick(&shared).await {
            Ok(()) => {
                wait = TICK;
                after_failure = TICK;
            }
            Err(error) => {
                tracing::warn!("[daily_backup] no backup yet: {error}");
                let met_a_reader = error.to_string().contains(wenlan_core::db::BACKUP_BUSY);
                wait = if met_a_reader {
                    after_failure.min(LONGEST_WAIT_FOR_A_READER)
                } else {
                    after_failure
                };
                after_failure = (after_failure * 2).min(LONGEST_WAIT);
            }
        }
    }
}

fn seconds(time: SystemTime) -> i64 {
    time.duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or(0)
}

/// Whether a day passed since the newest daily copy and something in the
/// library changed after it.
fn due(newest: Option<&Backup>, changed_at: i64, now: i64) -> bool {
    newest.is_none_or(|newest| now - newest.taken_at >= EVERY && changed_at > newest.taken_at)
}

/// The latest write to the database, the pages folder's record, the saved
/// rules or what a team has here.
fn changed_at(places: &Places) -> i64 {
    [
        places.data.join("memorydb/origin_memory.db"),
        places.data.join("memorydb/origin_memory.db-wal"),
        places.data.join("rulesync/personal.json"),
        places.pages.join(".wenlan/state.json"),
    ]
    .into_iter()
    .chain(backup::team_files(places))
    .filter_map(|file| std::fs::metadata(file).ok()?.modified().ok())
    .map(seconds)
    .max()
    .unwrap_or(0)
}

fn room_for(places: &Places) -> anyhow::Result<()> {
    let nearest = places
        .backups
        .ancestors()
        .find(|dir| dir.is_dir())
        .unwrap_or(Path::new("."));
    let free = fs2::available_space(nearest)?;
    anyhow::ensure!(
        free >= backup::size_now(places).saturating_add(SPARE_BYTES),
        "not enough free disk space"
    );
    Ok(())
}

/// The reason as `wenlan backup` shows it; the log has the rest.
fn plain(error: &anyhow::Error) -> String {
    use wenlan_core::error::WenlanError;
    match error.downcast_ref::<WenlanError>() {
        Some(WenlanError::Validation(reason)) => reason.clone(),
        Some(WenlanError::Io(error)) => format!("a file could not be copied ({error})"),
        Some(_) => "the library was busy".into(),
        None => error.to_string(),
    }
}

fn finish_backup(
    data: &Path,
    result: anyhow::Result<Backup>,
    clean_up: impl FnOnce() -> anyhow::Result<usize>,
) -> anyhow::Result<()> {
    backup::note_failure(data, result.as_ref().err().map(plain));
    let taken = result?;
    tracing::info!(
        "[daily_backup] {} pages, {} memories, {} bytes in {}",
        taken.pages,
        taken.memories,
        taken.bytes,
        taken.dir.display()
    );
    // After the note: an old copy that stays is no failed backup.
    let removed = clean_up()?;
    tracing::info!("[daily_backup] {removed} older removed");
    Ok(())
}

async fn tick(shared: &SharedState) -> anyhow::Result<()> {
    let Some(db) = ({ shared.read().await.db.clone() }) else {
        return Ok(());
    };
    // Reading and copying files, and libsql, run on the calling thread.
    let handle = tokio::runtime::Handle::current();
    tokio::task::spawn_blocking(move || {
        let places = Places::current();
        let now = seconds(SystemTime::now());
        let daily = backup::list(&places.backups)
            .into_iter()
            .find(|backup| !backup.before_restore);
        if !due(daily.as_ref(), changed_at(&places), now) {
            return Ok(());
        }
        let result =
            room_for(&places).and_then(|()| Ok(handle.block_on(backup::take(&db, &places, now))?));
        finish_backup(&places.data, result, || Ok(backup::prune(&places.backups)?))
    })
    .await?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleanup_failure_does_not_note_a_failed_backup() {
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join("data");
        let backups = root.path().join("backups");
        let dir = backups.join("newest");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(backup::RECORD_FILE),
            r#"{"format":1,"taken_at":1000,"schema":1,"pages":1,"memories":1,"bytes":1,"parts":[]}"#,
        )
        .unwrap();
        let newest = backup::list(&backups).into_iter().next().unwrap();
        backup::note_failure(&data, Some("earlier failure".into()));

        let result = finish_backup(&data, Ok(newest.clone()), || {
            assert_eq!(backup::last_failure(&data), None);
            Err(anyhow::anyhow!("cleanup failed"))
        });

        assert_eq!(result.unwrap_err().to_string(), "cleanup failed");
        assert_eq!(backup::last_failure(&data), None);
        assert_eq!(backup::list(&backups), vec![newest]);
    }

    #[test]
    fn a_backup_is_due_a_day_after_the_last_and_only_after_a_change() {
        let newest = Backup {
            name: "then".into(),
            dir: "then".into(),
            taken_at: 1_000,
            pages: 1,
            memories: 1,
            bytes: 1,
            before_restore: false,
        };
        assert!(due(None, 0, 1));
        assert!(!due(Some(&newest), 2_000, 1_000 + EVERY - 1));
        assert!(due(Some(&newest), 2_000, 1_000 + EVERY));
        assert!(!due(Some(&newest), 1_000, 1_000 + 2 * EVERY));
    }

    #[test]
    fn a_change_to_what_a_team_has_makes_a_backup_due() {
        let root = tempfile::tempdir().unwrap();
        let places = Places {
            data: root.path().join("wenlan"),
            home: root.path().join("home"),
            pages: root.path().join("home/pages"),
            backups: root.path().join("backups"),
        };
        assert_eq!(changed_at(&places), 0);
        let rules = places.data.join("teams/acme/rules");
        std::fs::create_dir_all(&rules).unwrap();
        let rule = rules.join("tone.md");
        std::fs::write(&rule, "Short.").unwrap();
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(1_000);
        let file = std::fs::File::options().write(true).open(&rule).unwrap();
        file.set_modified(later).unwrap();
        assert_eq!(changed_at(&places), seconds(later));
    }
}
