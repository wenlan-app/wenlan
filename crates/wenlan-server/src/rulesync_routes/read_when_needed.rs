// SPDX-License-Identifier: Apache-2.0
//! Deliver the body files that read-when-needed pointers lead to.

use super::*;

/// What bringing the body files up to date takes, in the order to apply it:
/// writes, then the tool rule files that point to them, then removals.
#[derive(Default)]
pub(super) struct Bodies {
    pub writes: Vec<Pending>,
    pub removals: Vec<Pending>,
    /// Item name and why its body file cannot be delivered.
    pub refused: Vec<(String, String)>,
}

/// The tools whose rule files Wenlan delivers.
fn delivered_tools(manifest: &Manifest) -> BTreeSet<&str> {
    manifest
        .active_deliveries()
        .filter_map(|(_, delivery)| match &delivery.kind {
            Kind::Rule { target, .. } => Some(target.as_str()),
            _ => None,
        })
        .collect()
}

/// A body file exists only while a tool that reads it is delivered. `only`
/// limits the work to those item names; a refusal never reaches other items.
pub(super) fn plan(
    root: &FileRoot,
    manifest: &Manifest,
    master: &PersonalMaster,
    only: Option<&BTreeSet<String>>,
) -> Result<Bodies> {
    let tools = delivered_tools(manifest);
    let in_scope = |name: &String| only.is_none_or(|names| names.contains(name));
    let mut bodies = Bodies::default();
    let mut wanted = BTreeSet::new();
    for (name, item) in &master.read_when_needed {
        if !tools.iter().any(|tool| item.applies_to(tool)) {
            continue;
        }
        let path = read_when_needed_path(name);
        wanted.insert(path.clone());
        if !in_scope(name) {
            continue;
        }
        let live = root.read(&path, false)?;
        let ours = matches!(
            manifest.delivered.get(&path),
            Some(Delivery { kind: Kind::ReadWhenNeeded { .. }, delivered, .. })
                if *delivered == live
        );
        if !ours && live != Snapshot::Absent {
            let reason = if manifest.delivered.contains_key(&path) {
                "it was changed after Wenlan delivered it"
            } else {
                "a file Wenlan did not deliver is already there"
            };
            bodies.refused.push((
                name.clone(),
                format!("{}: left unchanged because {reason}.", path.display()),
            ));
            continue;
        }
        let desired = with_bytes(&live, read_when_needed_file(&item.body).into_bytes());
        if desired != live {
            bodies.writes.push(Pending {
                path,
                seen: live,
                desired,
                kind: Some(Kind::ReadWhenNeeded { name: name.clone() }),
                allow_link: false,
            });
        }
    }
    for (path, delivery) in manifest.active_deliveries() {
        let Kind::ReadWhenNeeded { name } = &delivery.kind else {
            continue;
        };
        if wanted.contains(path) || !in_scope(name) {
            continue;
        }
        let live = root.read(path, false)?;
        // A body someone edited stays until the person decides about it.
        if live == delivery.delivered || live == Snapshot::Absent {
            bodies.removals.push(Pending {
                path: path.clone(),
                seen: live,
                desired: Snapshot::Absent,
                kind: None,
                allow_link: false,
            });
        }
    }
    Ok(bodies)
}

impl Setup {
    /// Write the bodies a sync needs before any pointer to them. Returns the
    /// rule files that must wait because one of their bodies was refused.
    pub(super) fn deliver_read_when_needed(
        &self,
        root: &FileRoot,
        manifest: &mut Manifest,
        result: &mut RulesSyncReport,
    ) -> Result<(BTreeSet<PathBuf>, Vec<Pending>)> {
        let bodies = plan(root, manifest, &manifest.master, None)?;
        let mut waiting = BTreeSet::new();
        for (name, reason) in &bodies.refused {
            let applies = &manifest.master.read_when_needed[name];
            waiting.extend(
                manifest
                    .active_deliveries()
                    .filter(|(_, delivery)| {
                        matches!(&delivery.kind, Kind::Rule { target, .. } if applies.applies_to(target))
                    })
                    .map(|(path, _)| path.clone()),
            );
            block_path(
                result,
                &read_when_needed_path(name),
                Code::ChangedSinceDelivery,
                reason.clone(),
            );
        }
        for (path, status) in self.sync_batch(root, manifest, bodies.writes, result)? {
            if status == ApplyOutcome::Applied {
                result.written.push(path.display().to_string());
            } else {
                block_path(
                    result,
                    &path,
                    Code::ChangedDuringSync,
                    format!("{} changed during sync", path.display()),
                );
            }
        }
        Ok((waiting, bodies.removals))
    }

    /// Remove the bodies no delivered tool reads, once no pointer is left.
    pub(super) fn remove_read_when_needed(
        &self,
        root: &FileRoot,
        manifest: &mut Manifest,
        removals: Vec<Pending>,
        result: &mut RulesSyncReport,
    ) -> Result<()> {
        for (path, status) in self.sync_batch(root, manifest, removals, result)? {
            if status == ApplyOutcome::Applied {
                result.written.push(path.display().to_string());
            } else {
                block_path(
                    result,
                    &path,
                    Code::ChangedDuringSync,
                    format!("{} changed during sync", path.display()),
                );
            }
        }
        Ok(())
    }
}
