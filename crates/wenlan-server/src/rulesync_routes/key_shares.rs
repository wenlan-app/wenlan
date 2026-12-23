// SPDX-License-Identifier: Apache-2.0
//! Earlier versions copied some MCP keys. Compare those copies with their
//! live sources for status, interrupted writes and restore. Settings files
//! holding secrets still need per-entry writes without whole-file backups.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use wenlan_core::rulesync_settings::personal::{same_key_server, Catalog, Entry, Key, Location};
use wenlan_types::rulesync::{RulesSetupCode as Code, RulesSyncReport};

use super::personal_settings;
use super::personal_settings::{
    forget_restore, read, restore_changes, snapshot_bytes, tool_name, LiveFile,
};
use super::{with_bytes, Kind, Manifest, Setup};
use crate::rulesync_apply::{ApplyOutcome, FileRoot, Snapshot};

/// Where one shared copy went. An intent is saved before the write and
/// becomes a receipt once the write is known to have landed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct KeyShare {
    pub(super) destination: PathBuf,
    /// The sibling name used for an atomic rewrite. It is saved with the
    /// intent before the file is created so an interrupted write is recoverable.
    #[serde(default)]
    pub(super) temp: PathBuf,
    pub(super) key: Key,
    /// The source tool id, file and server key.
    pub(super) tool: String,
    pub(super) source: PathBuf,
    pub(super) source_key: Key,
    /// When it was shared.
    pub(super) at: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(super) struct KeyState {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) shares: Vec<KeyShare>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) intents: Vec<KeyShare>,
    /// Pending settings writes that are not represented by a key-share
    /// receipt (for example a reviewed personal setting or its restore).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) writes: Vec<KeyWrite>,
    /// Plain lines for status about copies left as they are.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) notes: Vec<String>,
}

impl KeyState {
    pub(super) fn is_empty(&self) -> bool {
        self.shares.is_empty()
            && self.intents.is_empty()
            && self.writes.is_empty()
            && self.notes.is_empty()
    }

    /// Whether a file holds, or is about to hold, a shared copy.
    pub(super) fn targets(&self, path: &Path) -> bool {
        self.shares
            .iter()
            .chain(&self.intents)
            .any(|share| share.destination == path)
            || self.writes.iter().any(|write| write.destination == path)
    }

    /// Whether an entry is a shared copy or the source of one.
    pub(super) fn covers(&self, path: &Path, key: &Key) -> bool {
        self.shares.iter().any(|share| {
            (share.destination == path && share.key == *key)
                || (share.source == path && share.source_key == *key)
        })
    }

    fn note(&mut self, line: String) {
        if !self.notes.contains(&line) {
            self.notes.push(line);
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct KeyWrite {
    pub(super) destination: PathBuf,
    pub(super) temp: PathBuf,
    /// Per-entry restore fragments that were checked with `receipt_clear`
    /// before a direct personal-settings write.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) updates: Vec<super::personal_settings::Update>,
    #[serde(default)]
    pub(super) restore: bool,
    /// SHA-256 of the file being written; none when it is being removed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) wanted: Option<String>,
    /// SHA-256 of the settings file this write replaces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) seen: Option<String>,
    /// The write failed and left no settings file, only the temp.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) lost: bool,
}

fn temp_path(destination: &Path, identity: &[u8]) -> Result<PathBuf> {
    let parent = destination
        .parent()
        .context("settings file has no parent")?;
    let name = destination
        .file_name()
        .context("settings file has no name")?
        .to_string_lossy();
    let digest = Sha256::digest(identity);
    let suffix = digest[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    Ok(parent.join(format!(".{name}.wenlan-key-{suffix}.tmp")))
}

fn key_share_temp(share: &KeyShare) -> Result<PathBuf> {
    let identity = serde_json::to_vec(&(
        &share.destination,
        &share.tool,
        &share.source,
        &share.key,
        &share.source_key,
    ))?;
    temp_path(&share.destination, &identity)
}

pub(super) fn settings_temp(destination: &Path) -> Result<PathBuf> {
    let identity = serde_json::to_vec(&("personal-settings-write", destination))?;
    temp_path(destination, &identity)
}

/// Persist the cleanup pathname before FileRoot creates the temporary file.
pub(super) fn begin_write(
    setup: &Setup,
    manifest: &mut Manifest,
    destination: &Path,
    updates: Vec<super::personal_settings::Update>,
    desired: &Snapshot,
) -> Result<PathBuf> {
    begin_write_kind(setup, manifest, destination, updates, false, desired)
}

pub(super) fn begin_restore_write(
    setup: &Setup,
    manifest: &mut Manifest,
    destination: &Path,
    desired: &Snapshot,
) -> Result<PathBuf> {
    if let Some(write) = manifest
        .keys
        .writes
        .iter_mut()
        .find(|write| write.destination == destination && write.restore)
    {
        anyhow::ensure!(
            write.temp == settings_temp(destination)?,
            "the restore cleanup path does not match its destination"
        );
        let temp = write.temp.clone();
        let wanted = wanted_digest(desired);
        if write.wanted != wanted {
            write.wanted = wanted;
            setup.save(manifest)?;
        }
        return Ok(temp);
    }
    begin_write_kind(setup, manifest, destination, Vec::new(), true, desired)
}

fn wanted_digest(desired: &Snapshot) -> Option<String> {
    match desired {
        Snapshot::File { bytes, .. } => Some(crate::rulesync_apply::key_digest(bytes)),
        _ => None,
    }
}

fn begin_write_kind(
    setup: &Setup,
    manifest: &mut Manifest,
    destination: &Path,
    updates: Vec<super::personal_settings::Update>,
    restore: bool,
    desired: &Snapshot,
) -> Result<PathBuf> {
    anyhow::ensure!(
        !manifest
            .keys
            .writes
            .iter()
            .any(|write| write.destination == destination),
        "a settings write for this file is still being recovered"
    );
    let write = KeyWrite {
        destination: destination.to_owned(),
        temp: settings_temp(destination)?,
        updates,
        restore,
        wanted: wanted_digest(desired),
        seen: None,
        lost: false,
    };
    manifest.keys.writes.push(write.clone());
    setup.save(manifest)?;
    Ok(write.temp)
}

/// Writes the settings file whose write `temp` records, and remembers when
/// that failed with the file gone, so its only copy is not cleaned away.
pub(super) fn apply_write(
    setup: &Setup,
    root: &FileRoot,
    manifest: &mut Manifest,
    temp: &Path,
    seen: &Snapshot,
    desired: &Snapshot,
) -> Result<ApplyOutcome> {
    let write = manifest
        .keys
        .writes
        .iter_mut()
        .find(|write| write.temp == temp)
        .context("the settings cleanup record disappeared")?;
    let destination = write.destination.clone();
    write.seen = wanted_digest(seen);
    write.lost = false;
    setup.save(manifest)?;
    match root.apply_key_file(&destination, temp, seen, desired) {
        Ok(outcome) => Ok(outcome),
        Err(error) => {
            let gone = |path: &Path| {
                std::fs::symlink_metadata(setup.home.join(path))
                    .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
            };
            if crate::rulesync_apply::key_file_lost(&error) || gone(&destination) && !gone(temp) {
                for write in &mut manifest.keys.writes {
                    if write.temp == temp {
                        write.lost = true;
                    }
                }
                setup.save(manifest)?;
            }
            Err(error.into())
        }
    }
}

pub(super) fn finish_write(
    setup: &Setup,
    root: &FileRoot,
    manifest: &mut Manifest,
    temp: &Path,
) -> Result<()> {
    let write = manifest
        .keys
        .writes
        .iter()
        .find(|write| write.temp == temp)
        .context("the settings cleanup record disappeared")?;
    anyhow::ensure!(
        write.temp == settings_temp(&write.destination)?,
        "the settings cleanup path does not match its recorded destination"
    );
    root.recover_key_temp(
        &write.destination,
        temp,
        write.wanted.as_deref(),
        write.seen.as_deref(),
        write.lost,
    )?;
    manifest.keys.writes.retain(|write| write.temp != temp);
    setup.save(manifest)
}

fn cleanup_share_temp(root: &FileRoot, share: &KeyShare) -> Result<()> {
    anyhow::ensure!(
        share.temp == key_share_temp(share)?,
        "the key-share cleanup path does not match its recorded intent"
    );
    root.cleanup_key_temp(&share.destination, &share.temp)?;
    Ok(())
}

fn server_name(share: &KeyShare) -> String {
    share.key.name.last().cloned().unwrap_or_default()
}

/// The live source, its location and the destination location of a share.
struct Live {
    from: Location,
    to: Location,
    source: Option<Entry>,
    destination: Result<LiveFile, &'static str>,
}

impl Live {
    fn read(home: &Path, root: &FileRoot, share: &KeyShare) -> Result<Self> {
        let catalog = Catalog::read(home)?;
        let find = |path: &Path| {
            catalog
                .locations
                .iter()
                .find(|location| location.path == path)
                .cloned()
                .context("the settings path is no longer recognized")
        };
        let (from, to) = (find(&share.source)?, find(&share.destination)?);
        let source = read(home, root, &from)
            .ok()
            .and_then(|file| file.doc.entry(&share.source_key).cloned());
        let destination = read(home, root, &to);
        Ok(Self {
            from,
            to,
            source,
            destination,
        })
    }

    /// Whether the destination holds the server exactly as the live source.
    fn matches(&self, share: &KeyShare) -> bool {
        let (Some(source), Ok(destination)) = (&self.source, &self.destination) else {
            return false;
        };
        destination
            .doc
            .entry(&share.key)
            .is_some_and(|copy| same_key_server(self.from.tool, source, self.to.tool, copy))
    }
}

impl Setup {
    /// Run before any rules operation takes its own setup lock. This is the
    /// common startup/entry cleanup hook; it intentionally does not call
    /// Setup::system or load recursively. Semantic recovery remains with the
    /// locked operation that can finish or refuse the recorded intent.
    pub(super) fn cleanup_key_temps_on_entry(&self) -> Result<()> {
        match std::fs::symlink_metadata(self.data.join(super::storage::MANIFEST)) {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error).context("check for a local setup backup"),
        }
        // Every rules step begins here, so this never waits: when another
        // step holds the rules, that step began with this same cleanup, and
        // this one goes on to its own wait (short or long) for the rules.
        let _lock = match self.lock_for(std::time::Duration::ZERO) {
            Ok(lock) => lock,
            Err(error) if error.is::<super::RulesBusy>() => return Ok(()),
            Err(error) => return Err(error),
        };
        let Some(manifest) = self.load_if_present()? else {
            return Ok(());
        };
        let root = self.home_files()?;
        for write in &manifest.keys.writes {
            anyhow::ensure!(
                write.temp == settings_temp(&write.destination)?,
                "the settings cleanup path does not match its recorded destination"
            );
            root.recover_key_temp(
                &write.destination,
                &write.temp,
                write.wanted.as_deref(),
                write.seen.as_deref(),
                write.lost,
            )?;
        }
        for intent in &manifest.keys.intents {
            if !intent.temp.as_os_str().is_empty() {
                cleanup_share_temp(&root, intent)?;
            }
        }
        // FileRoot cleanup is idempotent; records remain so a mutating route
        // can reconcile the write under its own operation semantics.
        Ok(())
    }

    /// [`Self::reconcile_key_intents`], refusing when a write is unresolved.
    pub(super) fn claim_key_intents(&self, root: &FileRoot, manifest: &mut Manifest) -> Result<()> {
        let unresolved_writes = self.reconcile_key_intents(root, manifest)?;
        anyhow::ensure!(
            unresolved_writes.is_empty(),
            "An interrupted personal settings write at {} no longer matches its recorded before or wanted entries. Its temp was cleaned and its intent was retained. Restore those entries to either recorded value, then retry rules sync or restore.",
            unresolved_writes
                .iter()
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        );
        Ok(())
    }

    /// Reconcile interrupted key shares. Generic settings writes have no
    /// byte-safe restore receipt after an ambiguous replacement, so their
    /// cleanup temp is removed while the durable intent remains for review.
    /// Returns the files whose earlier write is unresolved, so sync can
    /// report them and carry on with the rest.
    pub(super) fn reconcile_key_intents(
        &self,
        root: &FileRoot,
        manifest: &mut Manifest,
    ) -> Result<Vec<PathBuf>> {
        if manifest.keys.intents.is_empty() && manifest.keys.writes.is_empty() {
            return Ok(Vec::new());
        }
        let mut unresolved_writes = Vec::new();
        for write in manifest.keys.writes.clone() {
            anyhow::ensure!(
                write.temp == settings_temp(&write.destination)?,
                "the settings cleanup path does not match its recorded destination"
            );
            root.recover_key_temp(
                &write.destination,
                &write.temp,
                write.wanted.as_deref(),
                write.seen.as_deref(),
                write.lost,
            )?;
            if write.restore {
                continue;
            }
            if write.updates.is_empty() {
                unresolved_writes.push(write.destination.clone());
                continue;
            }
            let catalog = Catalog::read(&self.home)?;
            let Some(location) = catalog
                .locations
                .iter()
                .find(|loc| loc.path == write.destination)
            else {
                unresolved_writes.push(write.destination.clone());
                continue;
            };
            let Ok(file) = read(&self.home, root, location) else {
                unresolved_writes.push(write.destination.clone());
                continue;
            };
            let Some(states) = manifest.personal_settings.get(&write.destination) else {
                unresolved_writes.push(write.destination.clone());
                continue;
            };
            let current_is_wanted = write.updates.iter().all(|update| {
                states
                    .iter()
                    .find(|state| state.key == update.key)
                    .is_some_and(|state| file.doc.entry(&state.key) == state.wanted.as_ref())
            });
            let current_is_before = write.updates.iter().all(|update| {
                states
                    .iter()
                    .find(|state| state.key == update.key)
                    .is_some_and(|state| file.doc.entry(&state.key) == state.before.as_ref())
            });
            if current_is_wanted {
                personal_settings::settle(manifest, &write.destination, write.updates.clone());
            } else if !current_is_before {
                unresolved_writes.push(write.destination.clone());
                continue;
            }
            manifest
                .keys
                .writes
                .retain(|pending| pending.temp != write.temp);
        }
        for mut intent in manifest.keys.intents.clone() {
            if !intent.temp.as_os_str().is_empty() {
                cleanup_share_temp(root, &intent)?;
            }
            let live = Live::read(&self.home, root, &intent)?;
            if live.matches(&intent) {
                if intent.temp.as_os_str().is_empty() {
                    intent.temp = key_share_temp(&intent)?;
                }
                if !manifest
                    .keys
                    .shares
                    .iter()
                    .any(|share| share.destination == intent.destination && share.key == intent.key)
                {
                    manifest.keys.shares.push(intent.clone());
                }
            } else {
                manifest.keys.note(format!(
                    "Left {} in {} as it is: an earlier share was interrupted.",
                    server_name(&intent),
                    tool_name(live.to.tool)
                ));
            }
            manifest.keys.intents.retain(|pending| {
                pending.destination != intent.destination || pending.key != intent.key
            });
        }
        self.save(manifest)?;
        Ok(unresolved_writes)
    }

    /// The files that hold a key, which restore puts back one entry at a
    /// time instead of through the journaled restore.
    fn key_file_locations(&self, root: &FileRoot, manifest: &Manifest) -> Result<Vec<Location>> {
        let mut paths: BTreeSet<PathBuf> = manifest
            .keys
            .shares
            .iter()
            .map(|share| share.destination.clone())
            .collect();
        let mut catalog = Catalog::read(&self.home)?;
        catalog.retain_managed_locations(manifest.personal_settings.keys().map(PathBuf::as_path));
        let other_delivery = |path: &Path| {
            manifest
                .delivered
                .get(path)
                .is_some_and(|delivery| !matches!(delivery.kind, Kind::PersonalSettings { .. }))
        };
        paths.retain(|path| !other_delivery(path));
        for path in manifest.personal_settings.keys() {
            if other_delivery(path) {
                continue;
            }
            let Some(location) = catalog
                .locations
                .iter()
                .find(|location| location.path == *path)
            else {
                continue;
            };
            if !manifest.backup.contains_key(path)
                || read(&self.home, root, location).is_ok_and(|file| !file.safe)
            {
                paths.insert(path.clone());
            }
        }
        Ok(paths
            .into_iter()
            .filter_map(|path| {
                catalog
                    .locations
                    .iter()
                    .find(|location| location.path == path)
                    .cloned()
            })
            .collect())
    }

    /// The key files restore would handle, with what would stop it and the
    /// copies it would keep, without writing anything.
    pub(super) fn plan_key_files(
        &self,
        root: &FileRoot,
        manifest: &Manifest,
        result: &mut RulesSyncReport,
    ) -> Result<(BTreeSet<PathBuf>, Vec<String>)> {
        let mut handled = BTreeSet::new();
        let mut kept = Vec::new();
        for location in self.key_file_locations(root, manifest)? {
            let shares = shares_into(manifest, &location.path);
            self.key_file_text(root, manifest, &location, &shares, result, &mut kept)?;
            handled.insert(location.path);
        }
        Ok((handled, kept))
    }

    /// Take shared copies out, and restore safe entries in files that hold a
    /// key, one entry at a time and without a whole-file copy. Returns the
    /// paths handled here so the journaled restore leaves them alone, and a
    /// line for each copy kept because it changed since sharing.
    pub(super) fn restore_key_files(
        &self,
        root: &FileRoot,
        manifest: &mut Manifest,
        result: &mut RulesSyncReport,
    ) -> Result<(BTreeSet<PathBuf>, Vec<String>)> {
        let mut handled = BTreeSet::new();
        let mut kept = Vec::new();
        for location in self.key_file_locations(root, manifest)? {
            handled.insert(location.path.clone());
            self.restore_key_file(root, manifest, &location, result, &mut kept)?;
            self.save(manifest)?;
        }
        Ok((handled, kept))
    }

    /// The text restore gives a key file, or why it cannot. Writes nothing.
    fn key_file_text(
        &self,
        root: &FileRoot,
        manifest: &Manifest,
        location: &Location,
        shares: &[KeyShare],
        result: &mut RulesSyncReport,
        kept: &mut Vec<String>,
    ) -> Result<KeyFileText> {
        let path = &location.path;
        let display = location.display();
        let changes = restore_changes(manifest, path);
        if shares.is_empty() && changes.is_empty() {
            return Ok(KeyFileText::Nothing);
        }
        if root.restore_leaf_alias(path, |_| false)?.is_some() {
            result.block(
                Code::RestoreBlocked,
                format!("{display} could not be restored. The settings path changed spelling."),
            );
            return Ok(KeyFileText::Blocked);
        }
        let live = match read(&self.home, root, location) {
            Ok(live) => live,
            Err(reason) => {
                result.block(
                    Code::RestoreBlocked,
                    format!("{display} could not be restored. {reason}."),
                );
                return Ok(KeyFileText::Blocked);
            }
        };
        let Some(bytes) = snapshot_bytes(&live.snapshot) else {
            // The person removed the file; nothing of Wenlan's is left in it.
            return Ok(KeyFileText::Removed);
        };
        let mut next = bytes.to_vec();
        // Shared copies come out first, newest first, and only while each
        // still matches the live source.
        for share in shares.iter().rev() {
            let current = Live::read(&self.home, root, share)?;
            let present = live.doc.has(&share.key);
            if !present {
                continue;
            }
            let removed = current
                .matches(share)
                .then(|| location.remove_key(&next, &share.key).ok())
                .flatten();
            match removed {
                Some(bytes) => next = bytes,
                None => kept.push(format!(
                    "kept {} in {}: changed since sharing; remove it by hand if you don't want it",
                    server_name(share),
                    tool_name(location.tool)
                )),
            }
        }
        let keys_only = next.clone();
        let mut safe_restored = true;
        for (key, receipt) in &changes {
            if let Err(error) = location.restore_entry(&mut next, key, receipt) {
                result.block(
                    Code::RestoreBlocked,
                    format!("{display} could not be restored. {error}."),
                );
                safe_restored = false;
                break;
            }
        }
        if !safe_restored {
            next = keys_only;
        }
        Ok(KeyFileText::Write {
            live: Box::new(live),
            next,
            safe_restored,
        })
    }

    fn restore_key_file(
        &self,
        root: &FileRoot,
        manifest: &mut Manifest,
        location: &Location,
        result: &mut RulesSyncReport,
        kept: &mut Vec<String>,
    ) -> Result<()> {
        let path = location.path.clone();
        let display = location.display();
        let mut shares = shares_into(manifest, &path);
        let mut assigned_temp = false;
        for share in &mut shares {
            if share.temp.as_os_str().is_empty() {
                share.temp = key_share_temp(share)?;
                if let Some(recorded) = manifest.keys.shares.iter_mut().find(|recorded| {
                    recorded.destination == share.destination && recorded.key == share.key
                }) {
                    recorded.temp.clone_from(&share.temp);
                    assigned_temp = true;
                }
            }
        }
        if assigned_temp {
            self.save(manifest)?;
        }
        let (live, next, safe_restored) =
            match self.key_file_text(root, manifest, location, &shares, result, kept)? {
                KeyFileText::Nothing => {
                    forget_restore(manifest, &path);
                    return Ok(());
                }
                KeyFileText::Blocked => return Ok(()),
                KeyFileText::Removed => {
                    manifest
                        .keys
                        .shares
                        .retain(|share| share.destination != path);
                    forget_restore(manifest, &path);
                    return Ok(());
                }
                KeyFileText::Write {
                    live,
                    next,
                    safe_restored,
                } => (*live, next, safe_restored),
            };
        let original = manifest.backup.get(&path).cloned();
        let desired =
            if safe_restored && original == Some(Snapshot::Absent) && location.is_initial(&next) {
                Snapshot::Absent
            } else {
                with_bytes(&live.snapshot, next)
            };
        let temp = begin_restore_write(self, manifest, &path, &desired)?;
        let outcome = apply_write(self, root, manifest, &temp, &live.snapshot, &desired)?;
        let mut finish_generic_write = false;
        match outcome {
            ApplyOutcome::Applied => {
                if !shares.is_empty() {
                    for share in &shares {
                        cleanup_share_temp(root, share)?;
                    }
                }
                finish_generic_write = true;
                if desired != live.snapshot {
                    result.written.push(path.display().to_string());
                }
                manifest
                    .keys
                    .shares
                    .retain(|share| share.destination != path);
                if safe_restored {
                    forget_restore(manifest, &path);
                }
            }
            ApplyOutcome::ChangedSincePlan => {
                for share in &shares {
                    cleanup_share_temp(root, share)?;
                }
                finish_write(self, root, manifest, &temp)?;
                result.block(
                    Code::RestoreBlocked,
                    format!("{display} changed while restoring."),
                );
            }
        }
        if finish_generic_write {
            finish_write(self, root, manifest, &temp)?;
        }
        Ok(())
    }
}

/// What restore does with one key file.
enum KeyFileText {
    Nothing,
    Blocked,
    Removed,
    Write {
        live: Box<LiveFile>,
        next: Vec<u8>,
        safe_restored: bool,
    },
}

/// The shared copies Wenlan put into the file at `path`.
fn shares_into(manifest: &Manifest, path: &Path) -> Vec<KeyShare> {
    manifest
        .keys
        .shares
        .iter()
        .filter(|share| share.destination == path)
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_temp_path_is_deterministic_for_the_same_intent() {
        let destination = Path::new(".config/tool/settings.json");
        let first = temp_path(destination, b"stable share identity").unwrap();
        let second = temp_path(destination, b"stable share identity").unwrap();
        let other = temp_path(destination, b"different share identity").unwrap();

        assert_eq!(first, second);
        assert_ne!(first, other);
        assert_eq!(first.parent(), destination.parent());
    }
}
