// SPDX-License-Identifier: Apache-2.0
//! Deliver the body files that read-when-needed pointers lead to.

use super::*;

/// What bringing the body files up to date takes, in the order to apply it:
/// writes, then the tool rule files that point to them, then removals.
#[derive(Default)]
pub(super) struct Bodies {
    pub writes: Vec<Pending>,
    pub removals: Vec<Pending>,
    /// Item name and why its body file cannot be delivered. Only that item's
    /// pointer is held back; the tool files and other items carry on.
    pub refused: Vec<(String, String)>,
}

impl Bodies {
    /// The items whose body is not in place as Wenlan delivered it.
    pub fn refused_names(&self) -> BTreeSet<String> {
        self.refused.iter().map(|(name, _)| name.clone()).collect()
    }

    /// Items that are refused or still waiting for a write.
    fn not_in_place(&self) -> BTreeSet<String> {
        let mut names = self.refused_names();
        names.extend(self.writes.iter().filter_map(|write| match &write.kind {
            Some(Kind::ReadWhenNeeded { name }) => Some(name.clone()),
            _ => None,
        }));
        names
    }
}

/// Whether a hand edit reaches the generated pointer lines. `before` is the
/// delivered personal text and `delivered_base` what Wenlan generated it from;
/// an authored heading of the same name with no generated section is not one.
pub(super) fn edits_pointers(delivered_base: &str, before: &str, changes: &[LineChange]) -> bool {
    const HEADING: &str = "## Read when needed";
    if !delivered_base.lines().any(|line| line == HEADING) {
        return false;
    }
    let lines: Vec<_> = before.lines().collect();
    let Some(first) = lines.iter().position(|line| *line == HEADING) else {
        return false;
    };
    let mut end = first + 1;
    while lines.get(end).is_some_and(|line| !line.starts_with("## ")) {
        end += 1;
    }
    while end > first + 1 && lines[end - 1].trim().is_empty() {
        end -= 1;
    }
    changes.iter().any(|change| {
        if change.removed.is_empty() {
            first < change.start && change.start < end
        } else {
            change.start < end && first < change.start + change.removed.len()
        }
    })
}

/// The master as tool rule files render it: a pointer only for an item whose
/// body is in place.
pub(super) fn pointing_to_bodies<'a>(
    master: &'a PersonalMaster,
    held: &BTreeSet<String>,
) -> std::borrow::Cow<'a, PersonalMaster> {
    if held
        .iter()
        .all(|name| !master.read_when_needed.contains_key(name))
    {
        return std::borrow::Cow::Borrowed(master);
    }
    let mut view = master.clone();
    view.read_when_needed.retain(|name, _| !held.contains(name));
    std::borrow::Cow::Owned(view)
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
        let live = match root.read(&path, false) {
            Ok(live) => live,
            Err(error) => {
                bodies.refused.push((
                    name.clone(),
                    format!(
                        "{}: left unchanged because it cannot be read ({error:#}). Remove the link or odd entry there and sync again.",
                        path.display()
                    ),
                ));
                continue;
            }
        };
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
                Some("left absent because it was removed outside Wenlan after it was delivered.")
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
                    .push((name.clone(), format!("{}: {reason}", path.display())));
                continue;
            }
        } else if live != Snapshot::Absent {
            bodies.refused.push((
                name.clone(),
                format!(
                    "{}: left unchanged because a file Wenlan did not deliver is already there.",
                    path.display()
                ),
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
        let Ok(live) = root.read(path, false) else {
            bodies.refused.push((
                name.clone(),
                format!(
                    "{}: left in place because it cannot be read. Remove the link or odd entry there and sync again.",
                    path.display()
                ),
            ));
            continue;
        };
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
    /// items whose body is not in place, so no tool file points to them.
    pub(super) fn deliver_read_when_needed(
        &self,
        root: &FileRoot,
        manifest: &mut Manifest,
        result: &mut RulesSyncReport,
    ) -> Result<(BTreeSet<String>, Vec<Pending>)> {
        let bodies = plan(root, manifest, &manifest.master, None)?;
        let mut held = bodies.refused_names();
        for (name, reason) in &bodies.refused {
            block_path(
                result,
                &read_when_needed_path(name),
                Code::ChangedSinceDelivery,
                reason.clone(),
            );
        }
        let writes: BTreeMap<PathBuf, String> = bodies
            .writes
            .iter()
            .filter_map(|write| match &write.kind {
                Some(Kind::ReadWhenNeeded { name }) => Some((write.path.clone(), name.clone())),
                _ => None,
            })
            .collect();
        let mut applied = BTreeSet::new();
        for (path, status) in self.sync_batch(root, manifest, bodies.writes, result)? {
            if status == ApplyOutcome::Applied {
                result.written.push(path.display().to_string());
                applied.insert(path);
            } else {
                block_path(
                    result,
                    &path,
                    Code::ChangedDuringSync,
                    format!("{} changed during sync", path.display()),
                );
            }
        }
        // A write that did not land (changed, held back, or failed) leaves no
        // body to point to. The next sync tries again.
        held.extend(
            writes
                .into_iter()
                .filter(|(path, _)| !applied.contains(path))
                .map(|(_, name)| name),
        );
        Ok((held, bodies.removals))
    }

    /// The items whose body is not in place, for a delivery that does not
    /// write bodies itself.
    pub(super) fn held_bodies(
        &self,
        root: &FileRoot,
        manifest: &Manifest,
    ) -> Result<BTreeSet<String>> {
        Ok(plan(root, manifest, &manifest.master, None)?.not_in_place())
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
            leaves_shared: Vec::new(),
            empties_shared: Vec::new(),
            changes_own_lines: Vec::new(),
            only_in_its_tool: Vec::new(),
            cannot_put_back: false,
            setting: None,
            removed: Vec::new(),
        },
        paths: BTreeSet::from([path.to_path_buf()]),
        share_plans: BTreeMap::new(),
        same_edit: false,
    }))
}

#[cfg(test)]
#[path = "read_when_needed_import_tests.rs"]
mod import_tests;
