// SPDX-License-Identifier: Apache-2.0
//! Recover the native rule text while undoing Wenlan's projections.

use super::*;
use std::ops::Range;

pub(super) fn unknown_shared_origins(manifest: &Manifest) -> bool {
    if manifest.rule_origins_tracked || manifest.master.shared.trim().is_empty() {
        return false;
    }
    // Old backups may still preserve an original copy. Use saved rule files
    // and known donors so restore does not need the imported source.
    let recoverable: BTreeSet<_> = manifest
        .backup
        .iter()
        .filter(|(path, _)| {
            manifest
                .delivered
                .get(*path)
                .is_some_and(|receipt| matches!(receipt.kind, Kind::Rule { .. }))
        })
        .filter_map(|(_, snapshot)| text(snapshot).ok())
        .flat_map(str::lines)
        .chain(manifest.authored_rules.values().flat_map(|authored| {
            authored
                .lines
                .iter()
                .filter(|line| line.shared)
                .map(|line| line_key(&line.text))
        }))
        .collect();
    manifest
        .master
        .shared
        .lines()
        .any(|line| !line.trim().is_empty() && !recoverable.contains(line))
}

/// A shared rule reworded or removed since `before` is in no tool's record as
/// a rule its file gave to every tool. One that moved into the tool's own
/// rules with this change stays recorded.
pub(super) fn forget_replaced_shared(manifest: &mut Manifest, before: &PersonalMaster) {
    let after = manifest.master.overlays.clone();
    let own = |overlays: &BTreeMap<String, String>, tool: &str, line: &str| {
        overlays.get(tool).is_some_and(|text| holds(text, line))
    };
    forget_shared(manifest, |tool, _, line| {
        holds(&before.shared, line)
            && (own(&before.overlays, tool, line) || !own(&after, tool, line))
    });
}

/// Up to 0.24.6, "Use in all tools" on a reworded rule left the old wording
/// in the record of the tool that had added it, and every later change to the
/// shared rules was refused. Such a leftover is no longer in what Wenlan last
/// wrote to that tool. Anything less clear is kept, and refused as before.
pub(super) fn forget_leftover_shared(manifest: &mut Manifest) {
    forget_shared(manifest, |_, written, line| !holds(written, line));
}

/// Takes out of each tool's record the shared rules that the shared text no
/// longer holds and `gone` (tool, what Wenlan last wrote there, line) says are
/// gone, with the spacing above them.
fn forget_shared(manifest: &mut Manifest, gone: impl Fn(&str, &str, &str) -> bool) {
    let shared = &manifest.master.shared;
    for (path, authored) in &mut manifest.authored_rules {
        let Some(Kind::Rule { target, source, .. }) =
            manifest.delivered.get(path).map(|receipt| &receipt.kind)
        else {
            continue;
        };
        let recorded_as_own: BTreeSet<_> = authored
            .lines
            .iter()
            .filter(|line| !line.shared)
            .map(|line| line_key(&line.text).to_owned())
            .collect();
        let mut kept: Vec<AuthoredLine> = Vec::new();
        for line in std::mem::take(&mut authored.lines) {
            let key = line_key(&line.text);
            // The tool's own copy is recorded beside it, so this one is only
            // the shared rule's.
            if !line.shared_rule()
                || holds(shared, key)
                || !(recorded_as_own.contains(key) || gone(target, source, key))
            {
                kept.push(line);
                continue;
            }
            while kept
                .last()
                .is_some_and(|above| above.shared && is_blank(&above.text))
            {
                kept.pop();
            }
        }
        authored.lines = kept;
    }
}

fn holds(text: &str, line: &str) -> bool {
    text.lines().any(|item| item == line)
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct AuthoredRules {
    lines: Vec<AuthoredLine>,
    original_edited: bool,
    // The personal text against which the unshared line positions were saved.
    // Delivery receipts advance as overlays change, so they cannot serve as
    // the ownership baseline for a reviewed addition.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reference: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct AuthoredLine {
    text: String,
    shared: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    position: Option<usize>,
}

impl AuthoredLine {
    /// A blank line keeps the person's spacing for a restore. It is never a
    /// rule, shared or not, so its many copies are never counted as repeats.
    fn shared_rule(&self) -> bool {
        self.shared && !is_blank(&self.text)
    }
}

type PositionedLine = (usize, AuthoredLine);

impl AuthoredRules {
    pub(super) fn text(&self) -> impl Iterator<Item = &String> {
        self.lines
            .iter()
            .map(|line| &line.text)
            .chain(self.reference.iter())
    }

    pub(super) fn line_keys(&self) -> impl Iterator<Item = &str> {
        self.lines.iter().map(|line| line_key(&line.text))
    }

    fn check_shared_known(&self, shared: &str) -> Result<()> {
        ensure!(
            self.lines
                .iter()
                .filter(|line| line.shared_rule())
                .all(|line| shared.lines().any(|item| item == line_key(&line.text))),
            "A previously shared rule has an unclear origin. The current file was left in place."
        );
        Ok(())
    }

    pub(super) fn remove_deleted_shared(&mut self, before: &str, after: &str) -> Result<()> {
        self.check_shared_known(before)?;
        for line in self.lines.iter().filter(|line| line.shared_rule()) {
            let key = line_key(&line.text);
            let old_count = before.lines().filter(|item| *item == key).count();
            let new_count = after.lines().filter(|item| *item == key).count();
            ensure!(
                new_count == 0 || old_count <= 1 || old_count == new_count,
                "A shared rule appears more than once and its origin is unclear. The rules were left unchanged."
            );
        }
        self.lines.retain(|line| {
            !line.shared_rule()
                || !before.lines().any(|item| item == line_key(&line.text))
                || after.lines().any(|item| item == line_key(&line.text))
        });
        Ok(())
    }

    pub(super) fn for_tool_edit(
        manifest: &Manifest,
        path: &Path,
        seen: &Snapshot,
    ) -> Result<Option<Self>> {
        Self::capture_promotion(manifest, path, seen, |_, _| Ok(()))
    }

    // A confirmed plan can delete a previously accepted addition. Rebase its
    // occurrence onto the planned source before any destination is written.
    pub(super) fn for_plan(
        &self,
        source: &str,
        shared_before: &str,
        shared_after: &str,
        overlay_before: &str,
        overlay_after: &str,
    ) -> Result<Self> {
        let mut local: BTreeMap<_, _> = retained_local_lines(self, source, shared_before)?
            .into_iter()
            .collect();
        let mut previous = self.clone();
        previous.remove_deleted_shared(shared_before, shared_after)?;
        let mut reconciled = Vec::new();
        for line in &self.lines {
            if !line.shared_rule() {
                reconciled.push(line.clone());
                continue;
            }
            let key = line_key(&line.text);
            let removed_from_shared = shared_before.lines().any(|item| item == key)
                && !shared_after.lines().any(|item| item == key);
            if !removed_from_shared {
                reconciled.push(line.clone());
                continue;
            }
            let old_overlay = overlay_before.lines().filter(|item| *item == key).count();
            let new_overlay = overlay_after.lines().filter(|item| *item == key).count();
            if new_overlay <= old_overlay {
                ensure!(
                    new_overlay == 0,
                    "A shared rule and a tool rule have an unclear origin. The rules were left unchanged."
                );
                // The blank lines saved directly above it were only its
                // spacing, so they go with it.
                while reconciled
                    .last()
                    .is_some_and(|above: &AuthoredLine| above.shared && is_blank(&above.text))
                {
                    reconciled.pop();
                }
                continue;
            }
            let positions: Vec<_> = source
                .split_inclusive('\n')
                .enumerate()
                .filter_map(|(index, item)| (line_key(item) == key).then_some(index))
                .collect();
            ensure!(
                old_overlay == 0
                    && new_overlay == 1
                    && positions.len() == 1
                    && self
                        .lines
                        .iter()
                        .filter(|item| item.shared && line_key(&item.text) == key)
                        .count()
                        == 1,
                "A moved shared rule has an unclear origin. The rules were left unchanged."
            );
            let mut moved = line.clone();
            moved.shared = false;
            moved.position = Some(positions[0]);
            local.insert(positions[0], moved.clone());
            reconciled.push(moved);
        }
        previous.lines = reconciled;
        let local = local.into_values().collect();
        let lines = keep_shared_in_order(previous.lines, local)?;
        Ok(Self {
            lines,
            original_edited: previous.original_edited,
            reference: Some(source.to_owned()),
        })
    }

    // Promotion changes the master and moves the donor's lines out of its
    // overlay. Save their ownership and order along with that transaction.
    pub(super) fn for_promotion(
        manifest: &Manifest,
        path: &Path,
        seen: &Snapshot,
        moving: &BTreeSet<&str>,
    ) -> Result<Option<Self>> {
        Self::capture_promotion(manifest, path, seen, |_, additions| {
            for (_, line) in additions {
                line.shared = moving.contains(line_key(&line.text));
            }
            Ok(())
        })
    }

    pub(super) fn for_review(
        manifest: &Manifest,
        path: &Path,
        seen: &Snapshot,
        before: &str,
        after: &str,
    ) -> Result<Option<Self>> {
        let added: BTreeSet<_> = edit_ranges(before, after)?
            .into_iter()
            .flat_map(|(_, added)| added)
            .collect();
        Self::capture_promotion(manifest, path, seen, |live, additions| {
            // Review shares changed occurrences, even when another copy of
            // the same text was previously kept in the tool.
            let mut changes = edit_ranges(after, live)?.into_iter().peekable();
            let (mut old_end, mut live_end) = (0, 0);
            for (index, line) in additions {
                while let Some((old, new)) = changes.next_if(|(_, new)| new.end <= *index) {
                    old_end = old.end;
                    live_end = new.end;
                }
                if changes.peek().is_none_or(|(_, new)| *index < new.start) {
                    line.shared = added.contains(&(old_end + *index - live_end));
                }
            }
            Ok(())
        })
    }

    fn capture_promotion(
        manifest: &Manifest,
        path: &Path,
        seen: &Snapshot,
        mark_shared: impl FnOnce(&str, &mut [PositionedLine]) -> Result<()>,
    ) -> Result<Option<Self>> {
        let authored = Self::from_file(manifest, path, seen, mark_shared)?;
        Ok((authored.original_edited || !authored.lines.is_empty()).then_some(authored))
    }

    fn from_file(
        manifest: &Manifest,
        path: &Path,
        seen: &Snapshot,
        mark_shared: impl FnOnce(&str, &mut [PositionedLine]) -> Result<()>,
    ) -> Result<Self> {
        let receipt = &manifest.delivered[path];
        let Kind::Rule { base, source, .. } = &receipt.kind else {
            unreachable!("only rule files have authored rule text");
        };
        let live = if *seen == receipt.delivered {
            source.clone()
        } else {
            let delivered = text(&receipt.delivered)?;
            let current = text(seen)?;
            ensure!(
                rulesync_layers::edits(delivered, current)?.is_empty(),
                "A shared rules section was edited. Copy the edits you want to keep out of that section before restoring."
            );
            ensure!(
                same_rule_lines(&rulesync_layers::only_personal(delivered)?, source),
                "The current file cannot be compared safely with the delivered rules."
            );
            rulesync_layers::only_personal(current)?
        };
        let previous = manifest
            .authored_rules
            .get(path)
            .cloned()
            .unwrap_or_default();
        previous.check_shared_known(&manifest.master.shared)?;
        let original = match manifest
            .backup
            .get(path)
            .context("the backup is incomplete")?
        {
            Snapshot::Symlink { .. } => base,
            snapshot => text(snapshot)?,
        };
        let protected: BTreeSet<_> = original
            .lines()
            .chain(
                previous
                    .lines
                    .iter()
                    .filter(|line| line.shared)
                    .map(|line| line_key(&line.text)),
            )
            .collect();
        let (additions, original_edited) = local_additions(base, &live, &protected)?;
        if previous.reference.is_none() {
            let mut current = additions.iter();
            for old in previous.lines.iter().filter(|line| !line.shared) {
                ensure!(
                    current.any(|(_, line)| line_key(&line.text) == line_key(&old.text)),
                    "An older saved rule has an unclear origin. The current file was left in place."
                );
            }
        }
        let mut combined: BTreeMap<_, _> = additions.into_iter().collect();
        // Prefer the originally accepted bytes to renderer-normalized output.
        combined.extend(retained_local_lines(
            &previous,
            &live,
            &manifest.master.shared,
        )?);
        let mut additions: Vec<_> = combined.into_iter().collect();
        mark_shared(&live, &mut additions)?;
        for (_, line) in &mut additions {
            if line.shared {
                line.position = None;
            }
        }
        let lines = keep_shared_in_order(
            previous.lines,
            additions.into_iter().map(|(_, line)| line).collect(),
        )?;
        Ok(Self {
            lines,
            original_edited: original_edited || previous.original_edited,
            reference: Some(live),
        })
    }
}

/// What restore writes for a rule file, or nothing when the person changed or
/// removed a line from before Wenlan: that file stays as it is.
pub(super) fn restored_rule(
    manifest: &Manifest,
    path: &Path,
    seen: &Snapshot,
) -> Result<Option<Snapshot>> {
    let original = manifest
        .backup
        .get(path)
        .context("the backup is incomplete")?;
    if seen == original {
        return Ok(Some(original.clone()));
    }
    let delivery = &manifest.delivered[path];
    let latest = &delivery.delivered;
    if *seen == Snapshot::Absent && *latest != Snapshot::Absent {
        // After Keep it removed, the file from before Wenlan still comes back.
        // A Put it back that sync could not deliver is not done yet.
        ensure!(
            delivery.observed.as_ref() == Some(seen)
                && !manifest.delivery_issues.contains_key(path),
            "The file was removed."
        );
        return Ok(Some(original.clone()));
    }
    ensure!(
        match (latest, seen) {
            (Snapshot::File { mode: before, .. }, Snapshot::File { mode: after, .. }) =>
                before == after,
            (Snapshot::Absent, Snapshot::File { .. } | Snapshot::Absent) => true,
            _ => false,
        },
        "The file type or permissions changed since delivery."
    );
    let authored = AuthoredRules::from_file(manifest, path, seen, |_, _| Ok(()))?;
    if authored.original_edited {
        return Ok(None);
    }
    if authored.lines.is_empty() {
        return Ok(Some(original.clone()));
    }
    ensure!(
        !matches!(original, Snapshot::Symlink { .. }),
        "Restoring the original link would remove rules added to this file."
    );
    let original_raw = raw_text(original)?;
    let has_cursor_header =
        wenlan_core::rulesync_personal::cursor_rule_body(original_raw).is_some();
    let mut restored = text(original)?.to_owned();
    for line in authored.lines {
        if !restored.is_empty() && !restored.ends_with('\n') {
            if line.text.ends_with("\r\n") {
                restored.push('\r');
            }
            restored.push('\n');
        }
        restored.push_str(&line.text);
    }
    if has_cursor_header {
        restored.insert_str(0, wenlan_core::rulesync_personal::CURSOR_RULE_HEADER);
    }
    let mode_from = if *original == Snapshot::Absent {
        seen
    } else {
        original
    };
    let restored = with_bytes(mode_from, restored.into_bytes());
    ensure!(
        !snapshot_has_credentials(&restored),
        "{CREDENTIAL_FILE_REASON}"
    );
    Ok(Some(restored))
}

fn is_blank(raw: &str) -> bool {
    raw.trim().is_empty()
}

fn line_key(raw: &str) -> &str {
    raw.strip_suffix("\r\n")
        .or_else(|| raw.strip_suffix('\n'))
        .unwrap_or(raw)
}

fn normalized<'a>(lines: impl Iterator<Item = &'a str>) -> String {
    lines.flat_map(|line| [line_key(line), "\n"]).collect()
}

fn edit_ranges(before: &str, after: &str) -> Result<Vec<(Range<usize>, Range<usize>)>> {
    let (mut old_end, mut new_end) = (0, 0);
    let changes = line_changes(
        &normalized(before.split_inclusive('\n')),
        &normalized(after.split_inclusive('\n')),
    )?;
    Ok(changes
        .into_iter()
        .map(|change| {
            let new_start = new_end + change.start - old_end;
            old_end = change.start + change.removed.len();
            new_end = new_start + change.added.len();
            (change.start..old_end, new_start..new_end)
        })
        .collect())
}

fn local_additions(
    base: &str,
    live: &str,
    original: &BTreeSet<&str>,
) -> Result<(Vec<PositionedLine>, bool)> {
    // Align line contents through renderer newline normalization. Take the
    // added bytes from the source, including whitespace and line endings.
    let before: Vec<_> = base.split_inclusive('\n').collect();
    let after: Vec<_> = live.split_inclusive('\n').collect();
    let mut additions = Vec::new();
    let mut removed_lines = BTreeSet::new();
    let mut original_edited = false;
    for (removed, added) in edit_ranges(base, live)? {
        let removed = before[removed].iter().map(|line| line_key(line));
        original_edited |= removed
            .clone()
            .any(|line| !line.trim().is_empty() && original.contains(line));
        removed_lines.extend(removed.filter(|line| !line.trim().is_empty()));
        additions.extend(added.map(|at| {
            (
                at,
                AuthoredLine {
                    text: after[at].to_owned(),
                    shared: false,
                    position: Some(at),
                },
            )
        }));
    }
    ensure!(
        !additions.iter().any(|(_, line)| removed_lines.contains(line_key(&line.text))),
        "Rules were rearranged and their origin is unclear. The current file has been left in place."
    );
    Ok((additions, original_edited))
}

/// `shared`: the rules every tool uses; a tool's own copy of one of them
/// that the person deletes is taken, whichever record holds the shared one.
fn retained_local_lines(
    previous: &AuthoredRules,
    live: &str,
    shared: &str,
) -> Result<Vec<PositionedLine>> {
    let Some(reference) = &previous.reference else {
        // Old receipts did not persist local positions. Their local lines are
        // still recovered from the delivery baseline by local_additions.
        return Ok(Vec::new());
    };
    let before: Vec<_> = reference.split_inclusive('\n').collect();
    let after: Vec<_> = live.split_inclusive('\n').collect();
    let changes = edit_ranges(reference, live)?;
    let mut retained = Vec::new();
    for line in previous.lines.iter().filter(|line| !line.shared) {
        let Some(position) = line.position else {
            continue;
        };
        ensure!(
            before
                .get(position)
                .is_some_and(|item| line_key(item) == line_key(&line.text)),
            "The saved rule origin cannot be verified. The current file was left in place."
        );
        let key = line_key(&line.text);
        let count = before.iter().filter(|item| line_key(item) == key).count();
        let matching_after: Vec<_> = after
            .iter()
            .enumerate()
            .filter_map(|(index, item)| (line_key(item) == key).then_some(index))
            .collect();
        let changed_occurrence = changes.iter().any(|(old, new)| {
            before[old.clone()].iter().any(|item| line_key(item) == key)
                || after[new.clone()].iter().any(|item| line_key(item) == key)
        });
        // A blank line is spacing, never a repeated rule (see shared_rule).
        let blank = is_blank(key);
        // The tool's own copy of a shared rule, deleted from the file while
        // the shared rule stays: the deletion is taken, but only when this
        // line's own place is what the person deleted. A deleted shared copy
        // elsewhere leaves the tool's own line (under its heading) where it is.
        let repeats_shared = previous
            .lines
            .iter()
            .any(|other| other.shared_rule() && line_key(&other.text) == key)
            || shared.lines().any(|item| item == key);
        let own_place_deleted = changes.iter().any(|(old, _)| old.contains(&position));
        if !blank
            && changed_occurrence
            && repeats_shared
            && own_place_deleted
            && matching_after.len() < count
        {
            tracing::info!(
                "[rules] a tool's own copy of a shared rule was deleted; the shared rule stays"
            );
            continue;
        }
        // The shared copy was deleted, or reworded for every tool, and this
        // line's own place was not: the line is followed by its place, so
        // its origin is clear.
        let only_own_copy = previous
            .lines
            .iter()
            .filter(|other| !other.shared && line_key(&other.text) == key)
            .count()
            == 1;
        let own_place_kept = (repeats_shared || only_own_copy) && !own_place_deleted;
        if !(blank
            || own_place_kept
            || !changed_occurrence
            || matching_after.is_empty()
            || (count == 1 && matching_after.len() == 1))
        {
            tracing::warn!(
                "[rules] a rule written more than once in a tool's file changed and its copies cannot be told apart"
            );
        }
        ensure!(
            blank
                || own_place_kept
                || !changed_occurrence
                || matching_after.is_empty()
                || (count == 1 && matching_after.len() == 1),
            "A repeated rule has an unclear origin: a line written more than once in a tool's rules file changed. The rules were left unchanged. Keep one copy of that line in the file, then sync your tools again."
        );
        let mut old_end = 0;
        let mut new_end = 0;
        let mut mapped = None;
        let mut removed = false;
        for (old, new) in &changes {
            if old.contains(&position) {
                // Sharing another line can move this unique occurrence in
                // the projection. Keep it if it is still present exactly once.
                // A blank line inside the change has no one place to follow.
                mapped = matching_after.first().copied().filter(|_| !blank);
                removed = mapped.is_none();
                break;
            }
            if position < old.start {
                mapped = Some(new_end + position - old_end);
                break;
            }
            old_end = old.end;
            new_end = new.end;
        }
        if removed {
            continue;
        }
        let position = mapped.unwrap_or(new_end + position - old_end);
        ensure!(
            after
                .get(position)
                .is_some_and(|item| line_key(item) == key),
            "The saved rule origin cannot be verified. The current file was left in place."
        );
        let mut line = line.clone();
        line.position = Some(position);
        retained.push((position, line));
    }
    Ok(retained)
}

fn keep_shared_in_order(
    previous: Vec<AuthoredLine>,
    local: Vec<AuthoredLine>,
) -> Result<Vec<AuthoredLine>> {
    if previous.is_empty() {
        return Ok(local);
    }
    let mut edits = line_changes(
        &normalized(
            previous
                .iter()
                .filter(|line| !line.shared)
                .map(|line| line.text.as_str()),
        ),
        &normalized(local.iter().map(|line| line.text.as_str())),
    )?
    .into_iter()
    .peekable();
    let mut current = local.into_iter();
    let mut ordered = Vec::new();
    let (mut slot, mut old_end, mut new_end, mut consumed) = (0, 0, 0, 0);
    for line in previous {
        if !line.shared {
            slot += 1;
            continue;
        }
        while let Some(edit) = edits.next_if(|edit| edit.start + edit.removed.len() < slot) {
            new_end += edit.start - old_end + edit.added.len();
            old_end = edit.start + edit.removed.len();
        }
        // If an edit spans the old slot, keep the already-authored shared line
        // ahead of the new text at that slot.
        let anchor = edits.peek().map_or(slot, |edit| slot.min(edit.start));
        let next = new_end + anchor - old_end;
        ordered.extend(current.by_ref().take(next - consumed));
        ordered.push(line);
        consumed = next;
    }
    ordered.extend(current);
    Ok(ordered)
}

#[cfg(test)]
mod repeat_tests {
    use super::*;

    fn line(text: &str, shared: bool, position: Option<usize>) -> AuthoredLine {
        AuthoredLine {
            text: text.into(),
            shared,
            position,
        }
    }

    /// The person deletes a tool's own copy of a shared rule from the file:
    /// it is taken, and never stops the sync with "unclear origin".
    #[test]
    fn ux_skill_56_a_deleted_copy_of_a_shared_rule_is_taken() {
        let reference = "- Reply in English.\n- Be brief.\n# Codex\n- Reply in English.\n";
        let previous = AuthoredRules {
            lines: vec![
                line("- Reply in English.\n", true, None),
                line("- Be brief.\n", true, None),
                line("# Codex\n", false, Some(2)),
                line("- Reply in English.\n", false, Some(3)),
            ],
            original_edited: false,
            reference: Some(reference.into()),
        };
        let live = "- Reply in English.\n- Be brief.\n# Codex\n";
        let kept = retained_local_lines(&previous, live, "").unwrap();
        let texts: Vec<_> = kept.iter().map(|(_, line)| line.text.as_str()).collect();
        assert_eq!(texts, ["# Codex\n"]);
        // Two of the tool's own copies, one deleted: still a refusal, which
        // says what to do next.
        let previous = AuthoredRules {
            lines: vec![
                line("- Mine.\n", false, Some(0)),
                line("- Mine.\n", false, Some(1)),
            ],
            original_edited: false,
            reference: Some("- Mine.\n- Mine.\n".into()),
        };
        let error = retained_local_lines(&previous, "- Mine.\n", "").unwrap_err();
        assert!(
            error.to_string().contains("Keep one copy of that line"),
            "{error:#}"
        );
    }

    /// The walk's shape: the planted copy was saved as the tool's own line,
    /// and no saved line marks the shared one. The shared rules still hold
    /// it, so deleting the copy is taken, not refused.
    #[test]
    fn ux_skill_56_a_deleted_copy_is_taken_when_only_the_shared_rules_hold_it() {
        let reference = "- Reply in English.\n- Be brief.\n# Codex\n- Reply in English.\n";
        let previous = AuthoredRules {
            lines: vec![
                line("# Codex\n", false, Some(2)),
                line("- Reply in English.\n", false, Some(3)),
            ],
            original_edited: false,
            reference: Some(reference.into()),
        };
        let live = "- Reply in English.\n- Be brief.\n# Codex\n";
        assert!(retained_local_lines(&previous, live, "").is_err());
        let kept =
            retained_local_lines(&previous, live, "- Reply in English.\n- Be brief.\n").unwrap();
        let texts: Vec<_> = kept.iter().map(|(_, line)| line.text.as_str()).collect();
        assert_eq!(texts, ["# Codex\n"]);
    }

    /// The person deletes the shared copy, not the tool's own line under
    /// its heading: the tool's own line stays, at its place.
    #[test]
    fn ux_skill_56_deleting_the_shared_copy_keeps_the_tool_own_line() {
        let reference = "- Reply in English.\n- Be brief.\n# Codex\n- Reply in English.\n";
        let previous = AuthoredRules {
            lines: vec![
                line("- Reply in English.\n", true, None),
                line("- Be brief.\n", true, None),
                line("# Codex\n", false, Some(2)),
                line("- Reply in English.\n", false, Some(3)),
            ],
            original_edited: false,
            reference: Some(reference.into()),
        };
        let live = "- Be brief.\n# Codex\n- Reply in English.\n";
        let kept = retained_local_lines(&previous, live, "").unwrap();
        let placed: Vec<_> = kept
            .iter()
            .map(|(at, line)| (*at, line.text.as_str()))
            .collect();
        assert_eq!(placed, [(1, "# Codex\n"), (2, "- Reply in English.\n")]);

        // Reworded for every tool: the record no longer names the shared one.
        let mut reworded = previous;
        reworded.lines.remove(0);
        let live = "- Reply in plain English.\n- Be brief.\n# Codex\n- Reply in English.\n";
        let kept = retained_local_lines(&reworded, live, "").unwrap();
        let placed: Vec<_> = kept
            .iter()
            .map(|(at, line)| (*at, line.text.as_str()))
            .collect();
        assert_eq!(placed, [(2, "# Codex\n"), (3, "- Reply in English.\n")]);
    }
}
