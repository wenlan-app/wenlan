// SPDX-License-Identifier: Apache-2.0
//! One-time copy of the old `~/.origin` folder, with its pages, to
//! `~/.wenlan`.
//!
//! COPIES (never moves) the legacy folder so it is retained until the person
//! removes it. A no-op once the new folder exists.
use std::path::Path;

#[derive(Debug, PartialEq, Eq)]
pub enum MigrationOutcome {
    NotNeeded,
    Migrated,
}

/// Copy `old_root` -> `new_root` unless it is there. See module docs.
pub fn migrate_dir(old_root: &Path, new_root: &Path) -> std::io::Result<MigrationOutcome> {
    if new_root.exists() {
        return Ok(MigrationOutcome::NotNeeded); // already migrated, or a fresh install
    }
    if !old_root.exists() {
        return Ok(MigrationOutcome::NotNeeded); // nothing to migrate
    }
    copy_dir_recursive(old_root, new_root)?;

    std::fs::write(new_root.join(".migrated-from-origin"), b"")?;
    Ok(MigrationOutcome::Migrated)
}

/// Run the migration and log/exit on failure. Convenience for the daemon's
/// startup path.
pub fn migrate_and_log(old_root: &Path, new_root: &Path) {
    match migrate_dir(old_root, new_root) {
        Ok(MigrationOutcome::Migrated) => log::warn!(
            "[migrate] copied legacy {} -> {} (legacy dir retained; remove after verifying)",
            old_root.display(),
            new_root.display()
        ),
        Ok(MigrationOutcome::NotNeeded) => {}
        Err(e) => {
            log::error!("[migrate] io error migrating {}: {}", old_root.display(), e);
            std::process::exit(1);
        }
    }
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if ty.is_symlink() {
            continue; // e.g. ~/.origin/db — the daemon recreates it post-migration
        } else if ty.is_dir() {
            copy_dir_recursive(&from, &to)?;
        } else {
            std::fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrates_then_idempotent_and_non_destructive() {
        let tmp = tempfile::tempdir().unwrap();
        let old = tmp.path().join(".origin");
        let new = tmp.path().join(".wenlan");
        std::fs::create_dir_all(old.join("pages")).unwrap();
        std::fs::write(old.join("pages/old.md"), "# Old").unwrap();

        assert_eq!(migrate_dir(&old, &new).unwrap(), MigrationOutcome::Migrated);
        assert!(new.join(".migrated-from-origin").exists());
        assert!(old.exists(), "legacy dir must be retained");
        assert_eq!(
            std::fs::read_to_string(new.join("pages/old.md")).unwrap(),
            "# Old"
        );

        // Second run is a no-op (new dir present).
        assert_eq!(
            migrate_dir(&old, &new).unwrap(),
            MigrationOutcome::NotNeeded
        );
    }

    #[test]
    fn nothing_to_migrate() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(
            migrate_dir(&tmp.path().join("origin"), &tmp.path().join("wenlan")).unwrap(),
            MigrationOutcome::NotNeeded
        );
    }
}
