// SPDX-License-Identifier: Apache-2.0
//! Deliver the body files that read-when-needed pointers lead to.

use super::*;

/// What bringing the body files up to date takes, in the order to apply it:
/// writes, then the tool rule files that point to them, then removals.
#[derive(Default)]
pub(super) struct Bodies {
    pub writes: Vec<Pending>,
    pub removals: Vec<Pending>,
    /// Item name, why its body file cannot be delivered, and whether the tool
    /// files must wait (no body to point to) rather than keep their pointers.
    pub refused: Vec<(String, String, bool)>,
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

/// Whether a hand edit changed the file since `baseline`. Line endings alone
/// are not an edit.
pub(super) fn edited(live: &Snapshot, baseline: &Snapshot) -> bool {
    match (text(live), text(baseline)) {
        (Ok(live), Ok(baseline)) => live.replace("\r\n", "\n") != baseline.replace("\r\n", "\n"),
        _ => live != baseline,
    }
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
        let wanted_text = read_when_needed_file(&item.body);
        let desired = with_bytes(&live, wanted_text.clone().into_bytes());
        let delivery = manifest.delivered.get(&path);
        if let Some(Delivery {
            kind: Kind::ReadWhenNeeded { .. },
            delivered,
            observed,
            ..
        }) = delivery
        {
            let refusal = if live == Snapshot::Absent {
                // Like a rule file deleted by hand: left absent, with a notice.
                Some("left absent because it was deleted after Wenlan delivered it.")
            } else if !edited(&live, observed.as_ref().unwrap_or(delivered)) {
                None
            } else if text(delivered).ok() != Some(wanted_text.as_str()) {
                // Newer text from Wenlan on top of an unsettled edit.
                Some("left unchanged because it was edited after Wenlan delivered it and Wenlan has newer text for it. Settle the edit on the Rules page first.")
            } else {
                // Only the edit: its own review asks the person.
                continue;
            };
            if let Some(reason) = refusal {
                bodies
                    .refused
                    .push((name.clone(), format!("{}: {reason}", path.display()), false));
                continue;
            }
        } else if live != Snapshot::Absent {
            bodies.refused.push((
                name.clone(),
                format!(
                    "{}: left unchanged because a file Wenlan did not deliver is already there.",
                    path.display()
                ),
                true,
            ));
            continue;
        }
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
        let baseline = delivery.observed.as_ref().unwrap_or(&delivery.delivered);
        if !edited(&live, baseline) || live == Snapshot::Absent {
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
    /// Answer an edited body file's card. The caller then syncs, which writes
    /// the master's text over the file the person has now decided about.
    pub(super) fn review_read_when_needed(
        &self,
        root: &FileRoot,
        manifest: &mut Manifest,
        before_review: Manifest,
        path: &Path,
        action: PullbackAction,
    ) -> Result<()> {
        let delivery = manifest
            .delivered
            .get(path)
            .context("file is no longer managed")?;
        let Kind::ReadWhenNeeded { name } = &delivery.kind else {
            bail!("the proposal no longer belongs to a read-when-needed rule");
        };
        let name = name.clone();
        let current = root.read(path, false)?;
        match action {
            PullbackAction::AllTools => {
                let body = read_when_needed_body_from_file(text(&current)?)?;
                ensure!(
                    credential_line_numbers(&body).is_empty(),
                    CREDENTIAL_FILE_REASON
                );
                manifest
                    .master
                    .read_when_needed
                    .get_mut(&name)
                    .context("this rule was removed; there is no text to keep the edit in")?
                    .body = body;
            }
            PullbackAction::Revert => {}
            PullbackAction::ToolOnly | PullbackAction::Dismiss => {
                bail!("This rule has one text for every tool. Use `all-tools` to keep the edit or `revert` to put Wenlan's text back.")
            }
        }
        let delivery = manifest.delivered.get_mut(path).expect("managed body");
        delivery.observe(current);
        delivery.reviewed = true;
        personal_rules::checkpoint_master_change(self, manifest, before_review, true)
    }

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
        for (name, reason, hold) in &bodies.refused {
            let applies = &manifest.master.read_when_needed[name];
            if *hold {
                waiting.extend(
                    manifest
                        .active_deliveries()
                        .filter(|(_, delivery)| {
                            matches!(&delivery.kind, Kind::Rule { target, .. } if applies.applies_to(target))
                        })
                        .map(|(path, _)| path.clone()),
                );
            }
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

/// A hand-edited body file becomes a card like an edited rule file: sharing
/// it stores the new text in the master, reverting puts Wenlan's text back.
pub(super) fn edit_card(
    root: &FileRoot,
    manifest: &Manifest,
    path: &Path,
    name: &str,
    delivery: &Delivery,
) -> Result<Option<Card>> {
    // A removed item has no master text to answer for; its file just stays.
    if !manifest.master.read_when_needed.contains_key(name) {
        return Ok(None);
    }
    let current = root.read(path, false)?;
    let baseline = delivery.observed.as_ref().unwrap_or(&delivery.delivered);
    if current == Snapshot::Absent || !edited(&current, baseline) {
        return Ok(None);
    }
    let (Ok(before), Ok(after)) = (text(baseline), text(&current)) else {
        return Ok(None);
    };
    if snapshot_has_credentials(&current) {
        return Ok(None);
    }
    let (_, _, diff) = describe_change(&path.display().to_string(), before, after);
    let entries = [(path.to_path_buf(), &current, &diff)];
    Ok(Some(Card {
        wire: PullbackCard {
            id: fingerprint(&entries)?,
            files: vec![path.display().to_string()],
            diff: diff.clone(),
            reason: "This rule's text was edited in its file. Keep the edit as the new text, or put Wenlan's text back.".into(),
            reason_code: Some(Code::ReadWhenNeededEdit),
            diff_codes: Vec::new(),
            kind: PullbackKind::Conflict,
        },
        paths: BTreeSet::from([path.to_path_buf()]),
        share_plans: BTreeMap::new(),
    }))
}
